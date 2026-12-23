//! Remote images (spec §10.5): fetched through the [`Fetcher`] like a plugin's own `fetch`,
//! recognised by their bytes, never their `Content-Type`, decoded to RGBA with each side capped,
//! and cached per plugin. The renderer only ever gets decoded pixels.

use std::fmt;
use std::io::Cursor;
use std::sync::Arc;

use image::{ImageFormat, ImageReader, Limits};
use notcho_protocol::bridge::HostError;
use notcho_protocol::event::RequestId;

use super::{Caller, FetchRequest, FetchResponse, Fetcher};
use crate::permissions::Permissions;

/// The most pixels an image may have a side.
pub const MAX_IMAGE_SIDE: u32 = 4096;
/// The cache's budget in decoded bytes: two images of the largest size.
pub const IMAGE_CACHE_BYTES: usize = 2 * 4096 * 4096 * 4;

const FORMATS: [ImageFormat; 4] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::Gif,
    ImageFormat::WebP,
];
const ACCEPT: &str = "image/png,image/jpeg,image/gif,image/webp";

/// Decoded pixels: 8-bit RGBA, row by row. Clones share the pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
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
        }
    }
}

impl std::error::Error for ImageError {}

/// Decodes `bytes` by what they are, a GIF to its first frame. A header claiming a side over
/// [`MAX_IMAGE_SIDE`] is refused before any pixel is decoded.
pub fn decode_image(bytes: &[u8]) -> Result<Image, ImageError> {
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
    let rgba = decoded.into_rgba8();
    Ok(Image {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw().into(),
    })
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
        while self.used + size > self.budget {
            let evicted = self.entries.remove(0);
            self.used -= evicted.2.rgba.len();
        }
        self.used += size;
        self.entries
            .push((plugin.to_owned(), url.to_owned(), image));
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

/// Loads remote images through the network service and caches them.
#[derive(Debug)]
pub struct Images {
    cache: ImageCache,
    /// Plugin and URL of every image being fetched.
    loading: Vec<(String, String)>,
}

impl Images {
    #[must_use]
    pub const fn new(cache_bytes: usize) -> Self {
        Self {
            cache: ImageCache::new(cache_bytes),
            loading: Vec::new(),
        }
    }

    /// The image at `url` for `caller`: `Some` from the cache, or `None` while it loads, which
    /// [`Images::on_finished`] completes. It is fetched as the plugin's own `fetch` would be,
    /// under the same permission, allowlist and limits.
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
        if self.loading.contains(&key) {
            return Ok(None);
        }
        let request = FetchRequest {
            method: "GET".into(),
            url: url.to_owned(),
            headers: vec![("accept".into(), ACCEPT.into())],
            body: Vec::new(),
        };
        fetcher
            .fetch(caller, grants, Purpose::Image(key.1.clone()), request)
            .map_err(ImageError::Fetch)?;
        self.loading.push(key);
        Ok(None)
    }

    /// Takes the fetch of `plugin`'s image from `url`, decodes it and caches it. A failure isn't
    /// cached, so the next load tries again.
    // shortcut: decodes on the caller's thread (tens of ms for a large image); move it to a
    // worker when the fetcher is wired into the actor (NOT-231).
    pub fn on_finished(
        &mut self,
        plugin: &str,
        url: String,
        result: Result<FetchResponse, HostError>,
    ) -> Result<Image, ImageError> {
        self.loading
            .retain(|(owner, at)| owner != plugin || *at != url);
        let response = result.map_err(ImageError::Fetch)?;
        if !(200..300).contains(&response.status) {
            return Err(ImageError::Status(response.status));
        }
        let image = decode_image(&response.body)?;
        self.cache.insert(plugin, &url, image.clone());
        Ok(image)
    }

    /// Forgets `plugin`'s images and loads; the fetcher's own `unload` aborts the fetches.
    pub fn unload(&mut self, plugin: &str) {
        self.cache.remove_plugin(plugin);
        self.loading.retain(|(owner, _)| owner != plugin);
    }
}
