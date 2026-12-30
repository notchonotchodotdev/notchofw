//! Remote images (spec §10.5): fetched through the [`Fetcher`] like a plugin's own `fetch`,
//! recognised by their bytes, never their `Content-Type`, decoded to RGBA with each side capped,
//! and cached per plugin. The renderer only ever gets decoded pixels. Decoding runs through the
//! [`Decoder`] port, off the core's actor thread.

use std::collections::BTreeSet;
use std::fmt;
use std::io::Cursor;
use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;

use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use notcho_protocol::bridge::HostError;
use notcho_protocol::event::RequestId;

use super::{Caller, FetchRequest, FetchResponse, Fetcher};
use crate::permissions::Permissions;

/// The most pixels an image may have a side.
pub const MAX_IMAGE_SIDE: u32 = 4096;
/// The widest panel in points (spec §9.1).
const PANEL_WIDTH: f64 = 640.0;
/// The densest display scale images are kept for (Windows' 300 %); a denser one draws them up.
const MAX_SCALE: f64 = 3.0;
/// The scale images are kept for until the host lists its displays, and for a scale that isn't
/// a number.
const DEFAULT_SCALE: f64 = 2.0;
/// The most pixels a decoded image keeps a side, at any scale: the widest panel at 3×.
pub const MAX_SHOWN_SIDE: u32 = 1920;
/// Remote images one plugin may have in the [`Fetcher`] at once; more wait in the images' own
/// queue, so they never fill the queue the plugin's own fetches use.
pub const MAX_IMAGE_FETCHES: usize = 8;
/// The cache's budget in decoded bytes up to 2×, a small share of the host's 60 MB (spec §20):
/// three images of the size kept at 2×, and change.
pub const IMAGE_CACHE_BYTES: usize = 24 * 1024 * 1024;
/// The cache's budget at the largest scale, three 1920 px squares: what a host that reaches 3×
/// keeps.
pub const MAX_IMAGE_CACHE_BYTES: usize = image_cache_bytes(MAX_SHOWN_SIDE);

/// The longest side a decoded image keeps on displays as dense as `scale`: the widest panel in
/// pixels, with `scale` held to 1×–3× and one that isn't a number taken as 2×.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the side is between 640 and 1920"
)]
pub fn shown_side(scale: f64) -> u32 {
    let scale = if scale.is_nan() {
        DEFAULT_SCALE
    } else {
        scale.clamp(1.0, MAX_SCALE)
    };
    (PANEL_WIDTH * scale).round() as u32
}

/// The cache's budget when images keep `side` px: [`IMAGE_CACHE_BYTES`], or three full-size
/// images where that is more.
#[must_use]
pub const fn image_cache_bytes(side: u32) -> usize {
    let three = 3 * side as usize * side as usize * 4;
    if three > IMAGE_CACHE_BYTES {
        three
    } else {
        IMAGE_CACHE_BYTES
    }
}

const FORMATS: [ImageFormat; 4] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::Gif,
    ImageFormat::WebP,
];
const ACCEPT: &str = "image/png,image/jpeg,image/gif,image/webp";

/// Decoded pixels: 8-bit RGBA, row by row. Clones share the pixels.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// Its size, not its megabytes of pixels, so logged host calls stay short.
impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Image")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgba.len())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    /// The fetch was refused or failed.
    Fetch(HostError),
    /// The server answered with a status outside 200–299.
    Status(u16),
    /// The bytes are not PNG, JPEG, GIF or WebP.
    Unsupported,
    /// A side is over [`MAX_IMAGE_SIDE`].
    TooLarge,
    /// Truncated or corrupt; the text says how.
    Malformed(String),
    /// A package image that can't be read; the text says why.
    Package(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fetch(error) => f.write_str(&error.message),
            Self::Status(status) => write!(f, "the server answered {status}"),
            Self::Unsupported => {
                f.write_str("not a PNG, JPEG, GIF or WebP image (SVG is not supported)")
            }
            Self::TooLarge => write!(
                f,
                "the image is larger than {MAX_IMAGE_SIDE} × {MAX_IMAGE_SIDE} px"
            ),
            Self::Malformed(why) => write!(f, "the image is damaged: {why}"),
            Self::Package(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ImageError {}

/// Decodes `bytes` by what they are, a GIF to its first frame, scaled down to at most `side` px
/// a side. A header claiming a side over [`MAX_IMAGE_SIDE`] is refused before any pixel is
/// decoded.
pub fn decode_image(bytes: &[u8], side: u32) -> Result<Image, ImageError> {
    let format = image::guess_format(bytes)
        .ok()
        .filter(|format| FORMATS.contains(format))
        .ok_or(ImageError::Unsupported)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|error| match error {
        image::ImageError::Limits(_) => ImageError::TooLarge,
        other => ImageError::Malformed(other.to_string()),
    })?;
    let rgba = shown(decoded.into_rgba8(), side);
    Ok(Image {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw().into(),
    })
}

/// `rgba` scaled down so its longer side is at most `most` px; each side at least 1 px.
fn shown(rgba: RgbaImage, most: u32) -> RgbaImage {
    let longest = rgba.width().max(rgba.height());
    if longest <= most {
        return rgba;
    }
    // Sides are at most MAX_IMAGE_SIDE and `most` below it, so the product fits in a u32.
    let scale = |side: u32| (side * most / longest).max(1);
    image::imageops::thumbnail(&rgba, scale(rgba.width()), scale(rgba.height()))
}

/// Receives a decode's outcome, once, on any thread.
pub type Decoded = Box<dyn FnOnce(Result<Image, ImageError>) + Send>;
/// Gives an image's bytes, on the decoder's thread: a fetched body, or a package file read.
pub type Read = Box<dyn FnOnce() -> Result<Vec<u8>, ImageError> + Send>;

/// Reads images' bytes and decodes them with [`decode_image`], away from the caller when it can.
pub trait Decoder: Send + Sync {
    /// Starts reading and decoding an image, kept at most `side` px a side; `done` gets the
    /// outcome.
    fn decode(&self, read: Read, side: u32, done: Decoded);
}

/// The worker threads of the [`ThreadDecoder`] every plugin shares.
pub const DECODE_WORKERS: usize = 2;

/// Decodes on a fixed pool of worker threads, taking images in the order they come. A large image
/// never stalls the actor, and however many wait, at most `workers` are decoded at once (each up
/// to 64 MiB of pixels before it is scaled down).
#[derive(Debug)]
pub struct ThreadDecoder {
    jobs: mpsc::Sender<(Read, u32, Decoded)>,
}

impl ThreadDecoder {
    /// A pool of `workers` threads, which end once the pool is dropped and its queue is done.
    #[must_use]
    pub fn new(workers: usize) -> Self {
        let (jobs, queue) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));
        for _ in 0..workers {
            let queue = Arc::clone(&queue);
            thread::spawn(move || work(&queue));
        }
        Self { jobs }
    }

    /// The pool of [`DECODE_WORKERS`] threads every plugin and every rebuilt core shares, started
    /// on first use.
    #[must_use]
    pub fn shared() -> Arc<Self> {
        static SHARED: OnceLock<Arc<ThreadDecoder>> = OnceLock::new();
        Arc::clone(SHARED.get_or_init(|| Arc::new(Self::new(DECODE_WORKERS))))
    }
}

impl Decoder for ThreadDecoder {
    fn decode(&self, read: Read, side: u32, done: Decoded) {
        // The workers end only when `self` drops, so the queue is always open here.
        let _sent = self.jobs.send((read, side, done));
    }
}

/// A worker: takes jobs from `queue` until the pool drops. The lock is held only to take a job.
fn work(queue: &Mutex<Receiver<(Read, u32, Decoded)>>) {
    loop {
        let job = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok((read, side, done)) = job else {
            return;
        };
        done(read_and_decode(read, side));
    }
}

/// Reads and decodes an image. A read or decode that panics fails the image, not the worker.
fn read_and_decode(read: Read, side: u32) -> Result<Image, ImageError> {
    panic::catch_unwind(AssertUnwindSafe(|| decode_image(&read()?, side)))
        .unwrap_or_else(|_| Err(ImageError::Malformed("the decoder crashed".into())))
}

/// Decodes on the caller's thread before returning: the fake for tests and benches.
#[derive(Debug, Clone, Copy, Default)]
pub struct InlineDecoder;

impl Decoder for InlineDecoder {
    fn decode(&self, read: Read, side: u32, done: Decoded) {
        done(read_and_decode(read, side));
    }
}

/// Decoded images by plugin and URL, within a budget of decoded bytes; the least recently used
/// go first. Plugins never see each other's entries.
#[derive(Debug)]
pub struct ImageCache {
    budget: usize,
    used: usize,
    /// Least recently used first.
    entries: Vec<(String, String, Image)>,
}

impl ImageCache {
    #[must_use]
    pub const fn new(budget: usize) -> Self {
        Self {
            budget,
            used: 0,
            entries: Vec::new(),
        }
    }

    /// `plugin`'s image from `url`, now the most recently used.
    pub fn get(&mut self, plugin: &str, url: &str) -> Option<Image> {
        let index = self.position(plugin, url)?;
        let entry = self.entries.remove(index);
        let image = entry.2.clone();
        self.entries.push(entry);
        Some(image)
    }

    /// Keeps `image` as `plugin`'s from `url`, evicting the least recently used until it fits.
    /// An image larger than the whole budget isn't kept.
    pub fn insert(&mut self, plugin: &str, url: &str, image: Image) {
        let _replaced = self.take(plugin, url);
        let size = image.rgba.len();
        if size > self.budget {
            return;
        }
        self.evict(size);
        self.used += size;
        self.entries
            .push((plugin.to_owned(), url.to_owned(), image));
    }

    /// Keeps at most `budget` bytes from now on, evicting the least recently used until they fit.
    pub fn set_budget(&mut self, budget: usize) {
        self.budget = budget;
        self.evict(0);
    }

    /// Evicts the least recently used until `room` more bytes fit.
    fn evict(&mut self, room: usize) {
        while self.used + room > self.budget {
            let evicted = self.entries.remove(0);
            self.used -= evicted.2.rgba.len();
        }
    }

    /// Forgets every image of `plugin`.
    pub fn remove_plugin(&mut self, plugin: &str) {
        self.entries.retain(|(owner, _, _)| owner != plugin);
        self.used = self.entries.iter().map(|(_, _, i)| i.rgba.len()).sum();
    }

    fn position(&self, plugin: &str, url: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|(owner, at, _)| owner == plugin && at == url)
    }

    fn take(&mut self, plugin: &str, url: &str) -> Option<(String, String, Image)> {
        let index = self.position(plugin, url)?;
        let entry = self.entries.remove(index);
        self.used -= entry.2.rgba.len();
        Some(entry)
    }
}

/// Why the [`Fetcher`] runs a fetch: a plugin's own call, or an image for its tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    Call(RequestId),
    Image(String),
}

/// Loads remote images through the network service, decodes them through a [`Decoder`] and
/// caches them.
pub struct Images {
    cache: ImageCache,
    decoder: Arc<dyn Decoder>,
    /// The longest side the images decoded from now on keep.
    side: u32,
    /// Plugin and URL of every image being fetched or decoded.
    loading: Vec<(String, String)>,
    /// Plugin and URL of every image in the fetcher.
    fetching: Vec<(String, String)>,
    /// Plugin and URL of every remote image waiting for one of its plugin's image fetches to
    /// finish, in the order they were asked for.
    queued: Vec<(String, String)>,
    /// Plugin and URL of every image that failed, not loaded again until the plugin unloads.
    failed: Vec<(String, String)>,
    /// Plugins with an image handed to hosts since they last unloaded.
    shown: BTreeSet<String>,
}

impl Images {
    #[must_use]
    pub fn new(cache_bytes: usize, decoder: Arc<dyn Decoder>) -> Self {
        Self {
            cache: ImageCache::new(cache_bytes),
            decoder,
            side: shown_side(DEFAULT_SCALE),
            loading: Vec::new(),
            fetching: Vec::new(),
            queued: Vec::new(),
            failed: Vec::new(),
            shown: BTreeSet::new(),
        }
    }

    /// Keeps the images decoded from now on for displays as dense as `scale`, and sizes the cache
    /// for three of them (see [`shown_side`], [`image_cache_bytes`]). Cached images stay as they
    /// were decoded, since decoding again would mean fetching again; a smaller budget evicts the
    /// least recently used.
    pub fn set_scale(&mut self, scale: f64) {
        self.side = shown_side(scale);
        self.cache.set_budget(image_cache_bytes(self.side));
    }

    /// The image at `url` for `caller`: `Some` from the cache, or `None` while it loads, which
    /// [`Images::on_finished`] completes, or once it failed. It is fetched as the plugin's own
    /// `fetch` would be, under the same permission, allowlist and limits; past
    /// [`MAX_IMAGE_FETCHES`] it is queued for [`Images::load_queued`].
    pub fn load(
        &mut self,
        fetcher: &mut Fetcher<Purpose>,
        caller: &Caller<'_>,
        grants: &Permissions,
        url: &str,
    ) -> Result<Option<Image>, ImageError> {
        if let Some(image) = self.cache.get(caller.plugin, url) {
            return Ok(Some(image));
        }
        let key = (caller.plugin.to_owned(), url.to_owned());
        if self.loading.contains(&key) || self.failed.contains(&key) {
            return Ok(None);
        }
        if self.fetches(caller.plugin) == MAX_IMAGE_FETCHES {
            if !self.queued.contains(&key) {
                self.queued.push(key);
            }
            return Ok(None);
        }
        let request = FetchRequest {
            method: "GET".into(),
            url: url.to_owned(),
            headers: vec![("accept".into(), ACCEPT.into())],
            body: Vec::new(),
        };
        if let Err(error) = fetcher.fetch(caller, grants, Purpose::Image(key.1.clone()), request) {
            self.failed.push(key);
            return Err(ImageError::Fetch(error));
        }
        self.loading.push(key.clone());
        self.fetching.push(key);
        Ok(None)
    }

    /// Loads `caller`'s queued images while it has image fetches to spare; returns each that
    /// failed to start, with why.
    pub fn load_queued(
        &mut self,
        fetcher: &mut Fetcher<Purpose>,
        caller: &Caller<'_>,
        grants: &Permissions,
    ) -> Vec<(String, ImageError)> {
        let mut refused = Vec::new();
        while self.fetches(caller.plugin) < MAX_IMAGE_FETCHES {
            let Some(index) = self.queued.iter().position(|(o, _)| o == caller.plugin) else {
                break;
            };
            let (_, url) = self.queued.remove(index);
            if let Err(error) = self.load(fetcher, caller, grants, &url) {
                refused.push((url, error));
            }
        }
        refused
    }

    /// Forgets `plugin`'s queued images, as a new frame lists the ones it shows.
    pub fn clear_queue(&mut self, plugin: &str) {
        self.queued.retain(|(owner, _)| owner != plugin);
    }

    fn fetches(&self, plugin: &str) -> usize {
        self.fetching.iter().filter(|(o, _)| o == plugin).count()
    }

    /// Reads and decodes `plugin`'s package image `path` on the decoder, unless it is cached,
    /// loading or failed; `done` gets the outcome, a failed read included, for
    /// [`Images::on_decoded`].
    pub fn decode(&mut self, plugin: &str, path: &str, read: Read, done: Decoded) {
        let key = (plugin.to_owned(), path.to_owned());
        if self.loading.contains(&key)
            || self.failed.contains(&key)
            || self.cache.get(plugin, path).is_some()
        {
            return;
        }
        self.loading.push(key);
        self.decoder.decode(read, self.side, done);
    }

    /// Takes the fetch of `plugin`'s image from `url` and hands its bytes to the decoder, whose
    /// `done` gets the outcome for [`Images::on_decoded`]. A failed fetch or an error status is
    /// returned at once.
    pub fn on_finished(
        &mut self,
        plugin: &str,
        url: &str,
        result: Result<FetchResponse, HostError>,
        done: Decoded,
    ) -> Result<(), ImageError> {
        self.fetching
            .retain(|(owner, at)| owner != plugin || at != url);
        let body = match result {
            Ok(response) if (200..300).contains(&response.status) => response.body,
            failed => {
                self.stop_loading(plugin, url, true);
                return Err(failed.map_or_else(ImageError::Fetch, |r| ImageError::Status(r.status)));
            }
        };
        self.decoder
            .decode(Box::new(move || Ok(body)), self.side, done);
        Ok(())
    }

    /// Takes the decode of `plugin`'s image from `url`, caching the image. `None` when nobody
    /// waits for it any more (the plugin unloaded).
    pub fn on_decoded(
        &mut self,
        plugin: &str,
        url: &str,
        result: Result<Image, ImageError>,
    ) -> Option<Result<Image, ImageError>> {
        if !self.stop_loading(plugin, url, result.is_err()) {
            return None;
        }
        if let Ok(image) = &result {
            self.cache.insert(plugin, url, image.clone());
            self.shown.insert(plugin.to_owned());
        }
        Some(result)
    }

    /// Stops waiting for `plugin`'s image from `url`, remembering it `failed`; returns whether it
    /// was waited for.
    fn stop_loading(&mut self, plugin: &str, url: &str, failed: bool) -> bool {
        let key = (plugin.to_owned(), url.to_owned());
        let Some(index) = self.loading.iter().position(|k| *k == key) else {
            return false;
        };
        self.loading.swap_remove(index);
        if failed {
            self.failed.push(key);
        }
        true
    }

    /// Forgets `plugin`'s images, loads, queue and failures; the fetcher's own `unload` aborts the
    /// fetches. Returns whether hosts were handed any of its images, which they should forget too.
    pub fn unload(&mut self, plugin: &str) -> bool {
        self.cache.remove_plugin(plugin);
        for keys in [
            &mut self.loading,
            &mut self.fetching,
            &mut self.queued,
            &mut self.failed,
        ] {
            keys.retain(|(owner, _)| owner != plugin);
        }
        self.shown.remove(plugin)
    }
}
