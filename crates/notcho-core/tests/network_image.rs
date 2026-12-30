//! Remote images (spec §10.5, §13.3): fetched through the network service, recognised by their
//! bytes (PNG, JPEG, GIF's first frame, WebP; never SVG), at most 4096 px a side, and cached per
//! plugin with the least recently used evicted first.

use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use image::{Delay, Frame, ImageFormat, Rgba, RgbaImage};
use notcho_core::clock::VirtualClock;
use notcho_core::network::{
    Caller, Decoded, Decoder, Exchange, FetchRequest, FetchResponse, Fetcher, HttpError,
    HttpResponse, IMAGE_CACHE_BYTES, Image, ImageCache, ImageError, Images, InlineDecoder,
    MAX_CONCURRENT, MAX_IMAGE_CACHE_BYTES, MAX_IMAGE_FETCHES, MAX_IMAGE_SIDE, MAX_SHOWN_SIDE,
    MemoryHttpClient, Purpose, Read, Scope, ThreadDecoder, decode_image, image_cache_bytes,
    shown_side,
};
use notcho_core::permissions::Permissions;
use notcho_protocol::bridge::{HostError, HostErrorName};
use notcho_protocol::event::RequestId;
use notcho_protocol::manifest::Manifest;
use notcho_protocol::permission::Permission;
use serde_json::json;

const PLUGIN: &str = "com.example.focus";
const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);

fn encoded(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let pixels = RgbaImage::from_pixel(width, height, RED);
    match format {
        ImageFormat::Jpeg => image::DynamicImage::ImageRgba8(pixels)
            .to_rgb8()
            .write_to(&mut bytes, format),
        _ => pixels.write_to(&mut bytes, format),
    }
    .unwrap();
    bytes.into_inner()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    encoded(width, height, ImageFormat::Png)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A PNG whose header claims `width` × `height`, followed by no pixel data at all.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut chunk = b"IHDR".to_vec();
    chunk.extend_from_slice(&width.to_be_bytes());
    chunk.extend_from_slice(&height.to_be_bytes());
    chunk.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(&chunk);
    bytes.extend_from_slice(&crc32(&chunk).to_be_bytes());
    bytes
}

// ---- decoding -------------------------------------------------------------------------------------

#[test]
fn every_supported_format_decodes_to_rgba() {
    for format in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::WebP,
    ] {
        let image = decode_image(&encoded(3, 2, format), 1280).unwrap();
        assert_eq!((image.width, image.height), (3, 2), "{format:?}");
        assert_eq!(image.rgba.len(), 3 * 2 * 4, "{format:?}");
        assert!(
            image.rgba[0] > 200 && image.rgba[2] < 60,
            "{format:?} is red"
        );
        assert_eq!(image.rgba[3], 255, "{format:?} is opaque");
    }
}

#[test]
fn a_gif_shows_its_first_frame() {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for colour in [RED, BLUE] {
            let frame = Frame::from_parts(
                RgbaImage::from_pixel(2, 2, colour),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            encoder.encode_frame(frame).unwrap();
        }
    }
    let image = decode_image(&bytes, 1280).unwrap();
    assert_eq!(&image.rgba[..4], &RED.0);
}

#[test]
fn an_svg_is_refused_even_when_it_claims_to_be_a_png() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    assert_eq!(decode_image(svg, 1280), Err(ImageError::Unsupported));
    let xml = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"/>"#;
    assert_eq!(decode_image(xml, 1280), Err(ImageError::Unsupported));
}

#[test]
fn other_formats_and_garbage_are_refused() {
    let bmp = [b"BM".as_slice(), &[0; 60]].concat();
    assert_eq!(decode_image(&bmp, 1280), Err(ImageError::Unsupported));
    assert_eq!(decode_image(b"", 1280), Err(ImageError::Unsupported));
    assert_eq!(
        decode_image(b"hello, world", 1280),
        Err(ImageError::Unsupported)
    );
}

#[test]
fn each_side_is_capped_at_4096_pixels() {
    assert_eq!(MAX_IMAGE_SIDE, 4096);
    assert!(decode_image(&png(4096, 1), 1280).is_ok());
    assert!(decode_image(&png(1, 4096), 1280).is_ok());
    assert_eq!(decode_image(&png(4097, 1), 1280), Err(ImageError::TooLarge));
    assert_eq!(decode_image(&png(1, 4097), 1280), Err(ImageError::TooLarge));
}

#[test]
fn an_image_larger_than_the_panel_shows_is_scaled_down_keeping_its_aspect_ratio() {
    // The widest panel, 640 pt, at 2×.
    assert_eq!(shown_side(2.0), 1280);
    for ((width, height), shown) in [
        ((2560, 1280), (1280, 640)),
        ((1280, 2560), (640, 1280)),
        ((1281, 3), (1280, 2)),
        ((4096, 1), (1280, 1)),
        ((1, 4096), (1, 1280)),
        ((1280, 1280), (1280, 1280)),
        ((1280, 7), (1280, 7)),
    ] {
        let image = decode_image(&png(width, height), 1280).unwrap();
        assert_eq!((image.width, image.height), shown, "{width} × {height}");
        assert_eq!(
            image.rgba.len(),
            (shown.0 * shown.1 * 4) as usize,
            "{width} × {height}"
        );
        assert_eq!(
            &image.rgba[..4],
            &RED.0,
            "{width} × {height} keeps its pixels"
        );
    }
}

#[test]
fn an_image_is_scaled_down_to_the_side_it_is_decoded_for() {
    for ((width, height), side, shown) in [
        ((4096, 2048), 1920, (1920, 960)),
        ((1500, 3), 1920, (1500, 3)),
        ((1000, 10), 640, (640, 6)),
    ] {
        let image = decode_image(&png(width, height), side).unwrap();
        assert_eq!(
            (image.width, image.height),
            shown,
            "{width} × {height} at {side}"
        );
    }
}

#[test]
fn the_kept_side_is_the_widest_panel_at_the_display_scale() {
    for (scale, side) in [
        (1.0, 640),
        (1.25, 800),
        (1.5, 960),
        (1.75, 1120),
        (2.0, 1280),
        (2.5, 1600),
        (3.0, 1920),
    ] {
        assert_eq!(shown_side(scale), side, "{scale}×");
    }
}

#[test]
fn a_scale_outside_1_to_3_is_clamped_and_one_that_is_not_a_number_is_2x() {
    assert_eq!(MAX_SHOWN_SIDE, 1920);
    for (scale, side) in [
        (0.0, 640),
        (-2.0, 640),
        (0.5, 640),
        (f64::NEG_INFINITY, 640),
        (3.01, 1920),
        (4.0, 1920),
        (8.0, 1920),
        (f64::INFINITY, 1920),
        (f64::NAN, 1280),
    ] {
        assert_eq!(shown_side(scale), side, "{scale}×");
    }
}

#[test]
fn a_huge_image_is_refused_from_its_header_before_any_pixel_is_read() {
    assert_eq!(
        decode_image(&png_header(10_000, 10_000), 1280),
        Err(ImageError::TooLarge)
    );
}

#[test]
fn a_truncated_image_is_malformed() {
    for format in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::WebP,
    ] {
        let bytes = encoded(64, 64, format);
        let truncated = &bytes[..bytes.len() / 2];
        assert!(
            matches!(decode_image(truncated, 1280), Err(ImageError::Malformed(_))),
            "{format:?}: {:?}",
            decode_image(truncated, 1280).map(|i| (i.width, i.height))
        );
    }
}

#[test]
fn errors_explain_themselves() {
    let cases = [
        (
            ImageError::Fetch(HostError {
                name: HostErrorName::NetworkBlockedError,
                message: "blocked".into(),
            }),
            "blocked",
        ),
        (ImageError::Status(404), "the server answered 404"),
        (
            ImageError::Unsupported,
            "not a PNG, JPEG, GIF or WebP image (SVG is not supported)",
        ),
        (
            ImageError::TooLarge,
            "the image is larger than 4096 × 4096 px",
        ),
        (
            ImageError::Malformed("eof".into()),
            "the image is damaged: eof",
        ),
    ];
    for (error, text) in cases {
        assert_eq!(error.to_string(), text);
    }
}

// ---- the cache ------------------------------------------------------------------------------------

fn image(width: u32) -> Image {
    Image {
        width,
        height: 1,
        rgba: vec![0; width as usize * 4].into(),
    }
}

#[test]
fn the_default_cache_fits_the_host_memory_budget_and_three_of_the_largest_kept_images() {
    assert_eq!(IMAGE_CACHE_BYTES, 24 * 1024 * 1024);
    let largest = (1280 * 1280 * 4) as usize;
    assert!(IMAGE_CACHE_BYTES >= 3 * largest);
}

#[test]
fn the_cache_holds_three_full_size_images_at_every_scale_within_the_host_budget() {
    // 24 MiB up to 2×; above it, three full-size images.
    assert_eq!(image_cache_bytes(640), IMAGE_CACHE_BYTES);
    assert_eq!(image_cache_bytes(1280), IMAGE_CACHE_BYTES);
    assert_eq!(image_cache_bytes(1600), 3 * 1600 * 1600 * 4);
    assert_eq!(image_cache_bytes(1920), 3 * 1920 * 1920 * 4);
    for side in 640..=MAX_SHOWN_SIDE {
        let full = side as usize * side as usize * 4;
        assert!(image_cache_bytes(side) >= 3 * full, "{side} px");
    }
    assert_eq!(MAX_IMAGE_CACHE_BYTES, image_cache_bytes(MAX_SHOWN_SIDE));
    // §20: the host's whole memory budget is 60 MB.
    const { assert!(MAX_IMAGE_CACHE_BYTES < 60_000_000) };
}

#[test]
fn the_default_cache_evicts_the_least_recently_used_of_the_largest_kept_images() {
    let side = 1280;
    let largest = || Image {
        width: 1280,
        height: 1280,
        rgba: vec![0; side * side * 4].into(),
    };
    let mut cache = ImageCache::new(IMAGE_CACHE_BYTES);
    for url in ["a", "b", "c"] {
        cache.insert(PLUGIN, url, largest());
    }
    assert!(cache.get(PLUGIN, "a").is_some());
    cache.insert(PLUGIN, "d", largest());
    assert!(cache.get(PLUGIN, "b").is_none());
    for url in ["a", "c", "d"] {
        assert!(cache.get(PLUGIN, url).is_some(), "{url}");
    }
}

#[test]
fn a_smaller_budget_evicts_the_least_recently_used_until_it_fits_and_a_larger_one_keeps_more() {
    let mut cache = ImageCache::new(3 * 4);
    for url in ["a", "b", "c"] {
        cache.insert(PLUGIN, url, image(1));
    }
    assert!(cache.get(PLUGIN, "a").is_some());
    cache.set_budget(2 * 4);
    assert!(cache.get(PLUGIN, "b").is_none());
    assert!(cache.get(PLUGIN, "c").is_some());
    assert!(cache.get(PLUGIN, "a").is_some());
    cache.set_budget(3 * 4);
    cache.insert(PLUGIN, "d", image(1));
    for url in ["a", "c", "d"] {
        assert!(cache.get(PLUGIN, url).is_some(), "{url}");
    }
}

#[test]
fn the_least_recently_used_image_is_evicted_first() {
    let mut cache = ImageCache::new(3 * 4);
    cache.insert(PLUGIN, "a", image(1));
    cache.insert(PLUGIN, "b", image(1));
    cache.insert(PLUGIN, "c", image(1));
    assert!(cache.get(PLUGIN, "a").is_some());
    cache.insert(PLUGIN, "d", image(1));
    assert!(cache.get(PLUGIN, "b").is_none());
    for url in ["a", "c", "d"] {
        assert!(cache.get(PLUGIN, url).is_some(), "{url}");
    }
}

#[test]
fn a_large_image_evicts_as_many_as_it_needs() {
    let mut cache = ImageCache::new(4 * 4);
    cache.insert(PLUGIN, "a", image(1));
    cache.insert(PLUGIN, "b", image(1));
    cache.insert(PLUGIN, "c", image(1));
    cache.insert(PLUGIN, "big", image(3));
    assert!(cache.get(PLUGIN, "a").is_none());
    assert!(cache.get(PLUGIN, "b").is_none());
    assert!(cache.get(PLUGIN, "c").is_some());
    assert!(cache.get(PLUGIN, "big").is_some());
}

#[test]
fn an_image_larger_than_the_whole_cache_is_not_kept() {
    let mut cache = ImageCache::new(4);
    cache.insert(PLUGIN, "a", image(1));
    cache.insert(PLUGIN, "huge", image(2));
    assert!(cache.get(PLUGIN, "huge").is_none());
    assert!(cache.get(PLUGIN, "a").is_some());
}

#[test]
fn inserting_the_same_url_again_replaces_it() {
    let mut cache = ImageCache::new(3 * 4);
    cache.insert(PLUGIN, "a", image(1));
    cache.insert(PLUGIN, "a", image(2));
    assert_eq!(cache.get(PLUGIN, "a").unwrap().width, 2);
    // Only the new copy counts against the budget: one more pixel still fits.
    cache.insert(PLUGIN, "b", image(1));
    assert!(cache.get(PLUGIN, "a").is_some());
    assert!(cache.get(PLUGIN, "b").is_some());
}

#[test]
fn plugins_never_share_cached_images() {
    let mut cache = ImageCache::new(8 * 4);
    cache.insert(PLUGIN, "a", image(1));
    assert!(cache.get("com.example.other", "a").is_none());
    cache.insert("com.example.other", "a", image(1));
    cache.remove_plugin(PLUGIN);
    assert!(cache.get(PLUGIN, "a").is_none());
    assert!(cache.get("com.example.other", "a").is_some());
}

// ---- loading through the network service ----------------------------------------------------------

type Delivered = Arc<Mutex<Vec<(Exchange, Result<HttpResponse, HttpError>)>>>;
type Outcomes = Arc<Mutex<Vec<Result<Image, ImageError>>>>;

/// A decoder that keeps each job until the test decodes it, so nothing decodes on the caller's
/// thread.
#[derive(Default)]
struct HeldDecoder(Mutex<Vec<(Read, u32, Decoded)>>);

impl Decoder for HeldDecoder {
    fn decode(&self, read: Read, side: u32, done: Decoded) {
        self.0.lock().unwrap().push((read, side, done));
    }
}

impl HeldDecoder {
    fn run_all(&self) {
        let jobs = std::mem::take(&mut *self.0.lock().unwrap());
        for (read, side, done) in jobs {
            done(read().and_then(|bytes| decode_image(&bytes, side)));
        }
    }
}

/// Decodes any bytes, at once, to a blank square of the side asked: a full-size image without
/// encoding one.
struct FullSize;

impl Decoder for FullSize {
    fn decode(&self, _read: Read, side: u32, done: Decoded) {
        let bytes = side as usize * side as usize * 4;
        done(Ok(Image {
            width: side,
            height: side,
            rgba: vec![0; bytes].into(),
        }));
    }
}

struct Setup {
    client: Arc<MemoryHttpClient>,
    delivered: Delivered,
    decoded: Outcomes,
    fetcher: Fetcher<Purpose>,
    images: Images,
    grants: Permissions,
    manifest: Manifest,
}

fn setup() -> Setup {
    setup_with(Arc::new(InlineDecoder))
}

fn setup_with(decoder: Arc<dyn Decoder>) -> Setup {
    let client = Arc::new(MemoryHttpClient::default());
    let delivered = Delivered::default();
    let sink = Arc::clone(&delivered);
    let fetcher = Fetcher::new(
        client.clone(),
        Arc::new(MemoryHttpClient::default()),
        Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH)),
        Arc::new(move |exchange, result| sink.lock().unwrap().push((exchange, result))),
    );
    let mut grants = Permissions::default();
    grants.set_grants(PLUGIN, vec![Permission::Network]);
    let manifest = json!({
        "schemaVersion": 1,
        "id": PLUGIN,
        "name": "Focus",
        "version": "1.0.0",
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
        "permissions": ["network"],
        "network": { "hosts": ["img.example.com"] },
    });
    Setup {
        client,
        delivered,
        decoded: Outcomes::default(),
        fetcher,
        images: Images::new(IMAGE_CACHE_BYTES, decoder),
        grants,
        manifest: Manifest::parse(&manifest.to_string()).unwrap().0,
    }
}

impl Setup {
    fn scope(&self) -> Scope {
        Scope {
            hosts: self.manifest.network_hosts().to_vec(),
            developer: false,
        }
    }

    fn load(&mut self, url: &str) -> Result<Option<Image>, ImageError> {
        let scope = self.scope();
        let caller = Caller {
            plugin: PLUGIN,
            declared: self.manifest.permissions(),
            scope: &scope,
        };
        self.images
            .load(&mut self.fetcher, &caller, &self.grants, url)
    }

    /// Starts the images waiting for a fetch slot.
    fn load_queued(&mut self) -> Vec<(String, ImageError)> {
        let scope = self.scope();
        let caller = Caller {
            plugin: PLUGIN,
            declared: self.manifest.permissions(),
            scope: &scope,
        };
        self.images
            .load_queued(&mut self.fetcher, &caller, &self.grants)
    }

    /// The plugin's own `fetch`.
    fn own_fetch(&mut self, id: u64) -> Result<(), HostError> {
        let scope = self.scope();
        let caller = Caller {
            plugin: PLUGIN,
            declared: self.manifest.permissions(),
            scope: &scope,
        };
        let request = FetchRequest {
            method: "GET".into(),
            url: "https://img.example.com/data.json".into(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        let tag = Purpose::Call(RequestId(id));
        self.fetcher.fetch(&caller, &self.grants, tag, request)
    }

    /// Hands a finished fetch to the images; a decode it started comes back into them.
    fn finish(
        &mut self,
        plugin: &str,
        url: String,
        result: Result<FetchResponse, HostError>,
    ) -> Result<Image, ImageError> {
        let sink = Arc::clone(&self.decoded);
        let done: Decoded = Box::new(move |outcome| sink.lock().unwrap().push(outcome));
        self.images.on_finished(plugin, &url, result, done)?;
        let outcome = self.decoded.lock().unwrap().pop().expect("decoded inline");
        self.images
            .on_decoded(plugin, &url, outcome)
            .expect("awaited")
    }

    /// Serves request `index` with `status`, `content_type` and `body`, and hands the finished
    /// fetch to the images.
    fn serve(
        &mut self,
        index: usize,
        status: u16,
        content_type: &str,
        body: Vec<u8>,
    ) -> Result<Image, ImageError> {
        let response = HttpResponse {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            body,
        };
        assert!(self.client.respond(index, Ok(response)));
        let (exchange, result) = self.delivered.lock().unwrap().pop().unwrap();
        let finished = self.fetcher.on_response(exchange, result).unwrap();
        let Purpose::Image(url) = finished.tag else {
            panic!("not an image fetch");
        };
        self.finish(&finished.plugin.clone(), url, finished.result)
    }
}

#[test]
fn a_remote_image_is_fetched_once_then_served_from_the_cache() {
    let mut s = setup();
    assert_eq!(s.load("https://img.example.com/a.png"), Ok(None));
    let sent = s.client.requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "GET");
    assert_eq!(sent[0].url.as_str(), "https://img.example.com/a.png");
    assert_eq!(
        sent[0].headers,
        [(
            "accept".to_owned(),
            "image/png,image/jpeg,image/gif,image/webp".to_owned()
        )]
    );

    let image = s.serve(0, 200, "image/png", png(3, 2)).unwrap();
    assert_eq!((image.width, image.height), (3, 2));
    assert_eq!(s.load("https://img.example.com/a.png"), Ok(Some(image)));
    assert_eq!(s.client.requests().len(), 1);
}

#[test]
fn a_4096_pixel_image_is_cached_at_the_size_the_panel_shows() {
    let mut s = setup();
    s.load("https://img.example.com/a.png").unwrap();
    let image = s.serve(0, 200, "image/png", png(4096, 64)).unwrap();
    assert_eq!((image.width, image.height), (1280, 20));
    assert_eq!(image.rgba.len(), 1280 * 20 * 4);
    let cached = s.load("https://img.example.com/a.png").unwrap().unwrap();
    assert_eq!(cached.rgba.len(), 1280 * 20 * 4);
}

#[test]
fn an_image_still_loading_is_not_fetched_twice() {
    let mut s = setup();
    assert_eq!(s.load("https://img.example.com/a.png"), Ok(None));
    assert_eq!(s.load("https://img.example.com/b.png"), Ok(None));
    assert_eq!(s.load("https://img.example.com/a.png"), Ok(None));
    assert_eq!(s.client.requests().len(), 2);
    s.serve(0, 200, "image/png", png(1, 1)).unwrap();
    assert_eq!(s.load("https://img.example.com/b.png"), Ok(None));
    assert_eq!(s.client.requests().len(), 2);
}

#[test]
fn the_content_type_is_ignored_in_favour_of_the_bytes() {
    let mut s = setup();
    s.load("https://img.example.com/a").unwrap();
    assert!(s.serve(0, 200, "text/html", png(1, 1)).is_ok());
    s.load("https://img.example.com/b.png").unwrap();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#.to_vec();
    assert_eq!(
        s.serve(1, 200, "image/png", svg),
        Err(ImageError::Unsupported)
    );
}

#[test]
fn a_failed_image_is_not_loaded_again_until_the_plugin_unloads() {
    let mut s = setup();
    s.load("https://img.example.com/a.png").unwrap();
    assert_eq!(
        s.serve(0, 200, "image/png", png_header(10_000, 10_000)),
        Err(ImageError::TooLarge)
    );
    assert_eq!(s.load("https://img.example.com/a.png"), Ok(None));
    assert_eq!(s.client.requests().len(), 1);
    s.images.unload(PLUGIN);
    assert_eq!(s.load("https://img.example.com/a.png"), Ok(None));
    assert_eq!(s.client.requests().len(), 2);
}

#[test]
fn an_error_status_is_an_error() {
    let mut s = setup();
    s.load("https://img.example.com/a.png").unwrap();
    assert_eq!(
        s.serve(0, 404, "text/html", b"nope".to_vec()),
        Err(ImageError::Status(404))
    );
    s.load("https://img.example.com/b.png").unwrap();
    assert_eq!(
        s.serve(1, 199, "image/png", png(1, 1)),
        Err(ImageError::Status(199))
    );
    s.load("https://img.example.com/c.png").unwrap();
    assert!(s.serve(2, 299, "image/png", png(1, 1)).is_ok());
}

#[test]
fn a_failed_fetch_is_an_error() {
    let mut s = setup();
    s.load("https://img.example.com/a.png").unwrap();
    assert!(s.client.respond(0, Err(HttpError::TimedOut)));
    let (exchange, result) = s.delivered.lock().unwrap().pop().unwrap();
    let finished = s.fetcher.on_response(exchange, result).unwrap();
    let Purpose::Image(url) = finished.tag else {
        panic!("not an image fetch");
    };
    let Err(ImageError::Fetch(error)) = s.finish(PLUGIN, url, finished.result) else {
        panic!("expected a fetch error");
    };
    assert_eq!(error.name, HostErrorName::TypeError);
}

#[test]
fn an_image_the_network_policy_refuses_is_never_fetched() {
    let mut s = setup();
    let Err(ImageError::Fetch(error)) = s.load("https://evil.example/a.png") else {
        panic!("expected a refusal");
    };
    assert_eq!(error.name, HostErrorName::NetworkBlockedError);
    let Err(ImageError::Fetch(error)) = s.load("http://img.example.com/a.png") else {
        panic!("expected a refusal");
    };
    assert_eq!(error.name, HostErrorName::NetworkBlockedError);
    s.grants.set_grants(PLUGIN, vec![]);
    let Err(ImageError::Fetch(error)) = s.load("https://img.example.com/a.png") else {
        panic!("expected a refusal");
    };
    assert_eq!(error.name, HostErrorName::PermissionDeniedError);
    // Refused once, not again at every load.
    assert_eq!(s.load("https://evil.example/a.png"), Ok(None));
    assert!(s.client.requests().is_empty());
}

#[test]
fn unloading_forgets_the_plugins_images() {
    let mut s = setup();
    s.load("https://img.example.com/a.png").unwrap();
    s.serve(0, 200, "image/png", png(1, 1)).unwrap();
    s.load("https://img.example.com/b.png").unwrap();
    s.images.unload(PLUGIN);
    s.fetcher.unload(PLUGIN);
    assert_eq!(s.load("https://img.example.com/a.png"), Ok(None));
    assert_eq!(s.load("https://img.example.com/b.png"), Ok(None));
    assert_eq!(s.client.requests().len(), 4);
}

#[test]
fn another_plugins_image_finishing_leaves_this_ones_loading() {
    let mut s = setup();
    let url = "https://img.example.com/a.png";
    s.load(url).unwrap();
    let other = s.finish(
        "com.example.other",
        url.into(),
        Ok(FetchResponse {
            url: url.into(),
            redirected: false,
            status: 500,
            headers: Vec::new(),
            body: Vec::new(),
        }),
    );
    assert_eq!(other, Err(ImageError::Status(500)));
    assert_eq!(s.load(url), Ok(None));
    assert_eq!(s.client.requests().len(), 1);
}

// ---- images' own limit (T-1828) -----------------------------------------------------------------

fn numbered(i: usize) -> String {
    format!("https://img.example.com/{i}.png")
}

#[test]
fn at_most_8_images_fetch_at_once_so_the_plugins_own_fetches_keep_their_queue() {
    let mut s = setup();
    for i in 0..70 {
        assert_eq!(s.load(&numbered(i)), Ok(None));
    }
    assert!(s.load_queued().is_empty(), "no slot freed");
    // 4 images run and 4 wait, so the plugin's own fetches still have 60 waiting places.
    assert_eq!(s.client.requests().len(), MAX_CONCURRENT);
    for id in 0..60 {
        s.own_fetch(id).unwrap();
    }
    assert!(s.own_fetch(60).is_err());
}

#[test]
fn queued_images_start_as_image_fetches_finish() {
    let mut s = setup();
    for i in 0..10 {
        s.load(&numbered(i)).unwrap();
    }
    assert_eq!(MAX_IMAGE_FETCHES, 8);
    for i in 0..10 {
        s.serve(i, 200, "image/png", png(1, 1)).unwrap();
        assert!(s.load_queued().is_empty());
    }
    let requested: Vec<String> = s
        .client
        .requests()
        .iter()
        .map(|r| r.url.to_string())
        .collect();
    assert_eq!(requested, (0..10).map(numbered).collect::<Vec<_>>());
    assert!(s.load(&numbered(9)).unwrap().is_some());
}

#[test]
fn a_queued_image_refused_at_its_start_is_reported_and_the_next_one_starts() {
    let mut s = setup();
    for i in 0..8 {
        s.load(&numbered(i)).unwrap();
    }
    s.load("https://evil.example/a.png").unwrap();
    s.load(&numbered(8)).unwrap();
    s.serve(0, 200, "image/png", png(1, 1)).unwrap();
    let refused = s.load_queued();
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].0, "https://evil.example/a.png");
    // The refused one took no slot, so the next queued one started in its place.
    s.serve(1, 200, "image/png", png(1, 1)).unwrap();
    s.serve(2, 200, "image/png", png(1, 1)).unwrap();
    s.serve(3, 200, "image/png", png(1, 1)).unwrap();
    s.serve(4, 200, "image/png", png(1, 1)).unwrap();
    let last = s.client.requests().last().unwrap().url.to_string();
    assert_eq!(last, numbered(8));
}

#[test]
fn a_finished_image_frees_only_its_own_slot() {
    let mut s = setup();
    for i in 0..10 {
        s.load(&numbered(i)).unwrap();
    }
    s.serve(0, 200, "image/png", png(1, 1)).unwrap();
    s.load_queued();
    for i in 1..9 {
        s.serve(i, 200, "image/png", png(1, 1)).unwrap();
    }
    // Only image 8 took the freed slot; 9 waits for the next `load_queued`.
    assert_eq!(s.client.requests().len(), 9);
}

#[test]
fn an_image_queued_twice_is_fetched_once() {
    let mut s = setup();
    for i in 0..9 {
        s.load(&numbered(i)).unwrap();
    }
    s.load(&numbered(8)).unwrap();
    for i in 0..9 {
        s.serve(i, 200, "image/png", png(1, 1)).unwrap();
        s.load_queued();
    }
    assert_eq!(s.client.requests().len(), 9);
}

#[test]
fn a_new_frame_replaces_the_queue() {
    let mut s = setup();
    for i in 0..10 {
        s.load(&numbered(i)).unwrap();
    }
    s.images.clear_queue(PLUGIN);
    s.load(&numbered(8)).unwrap();
    for i in 0..9 {
        s.serve(i, 200, "image/png", png(1, 1)).unwrap();
        s.load_queued();
    }
    let requested = s.client.requests();
    assert_eq!(requested.len(), 9);
    assert!(requested.iter().all(|r| r.url.as_str() != numbered(9)));
}

#[test]
fn unloading_forgets_the_queue() {
    let mut s = setup();
    for i in 0..9 {
        s.load(&numbered(i)).unwrap();
    }
    s.images.unload(PLUGIN);
    s.fetcher.unload(PLUGIN);
    assert!(s.load_queued().is_empty());
    assert!(
        s.client
            .requests()
            .iter()
            .all(|r| r.url.as_str() != numbered(8))
    );
}

// ---- decoding off the caller's thread (NOT-282) ---------------------------------------------------

fn ok(body: Vec<u8>) -> Result<FetchResponse, HostError> {
    Ok(FetchResponse {
        url: "https://img.example.com/a.png".into(),
        redirected: false,
        status: 200,
        headers: Vec::new(),
        body,
    })
}

#[test]
fn a_finished_fetch_is_decoded_by_the_decoder_not_inline() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut s = setup_with(decoder.clone());
    let url = "https://img.example.com/a.png";
    s.load(url).unwrap();
    let sink = Arc::clone(&s.decoded);
    let done: Decoded = Box::new(move |outcome| sink.lock().unwrap().push(outcome));
    assert_eq!(
        s.images.on_finished(PLUGIN, url, ok(png(3, 2)), done),
        Ok(())
    );
    assert!(s.decoded.lock().unwrap().is_empty(), "nothing decoded yet");
    assert_eq!(decoder.0.lock().unwrap().len(), 1);
    // Still loading while it decodes: no second fetch.
    assert_eq!(s.load(url), Ok(None));
    assert_eq!(s.client.requests().len(), 1);

    decoder.run_all();
    let outcome = s.decoded.lock().unwrap().pop().unwrap();
    let image = s.images.on_decoded(PLUGIN, url, outcome).unwrap().unwrap();
    assert_eq!((image.width, image.height), (3, 2));
    assert_eq!(s.load(url), Ok(Some(image)));
}

#[test]
fn a_status_error_never_reaches_the_decoder() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut s = setup_with(decoder.clone());
    let url = "https://img.example.com/a.png";
    s.load(url).unwrap();
    let mut response = ok(png(1, 1)).unwrap();
    response.status = 404;
    let done: Decoded = Box::new(|_| panic!("not decoded"));
    assert_eq!(
        s.images.on_finished(PLUGIN, url, Ok(response), done),
        Err(ImageError::Status(404))
    );
    assert!(decoder.0.lock().unwrap().is_empty());
    assert_eq!(s.load(url), Ok(None));
    assert_eq!(s.client.requests().len(), 1, "failed, so not fetched again");
}

#[test]
fn a_decode_nobody_waits_for_any_more_is_ignored() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut s = setup_with(decoder.clone());
    let url = "https://img.example.com/a.png";
    s.load(url).unwrap();
    let sink = Arc::clone(&s.decoded);
    let done: Decoded = Box::new(move |outcome| sink.lock().unwrap().push(outcome));
    s.images
        .on_finished(PLUGIN, url, ok(png(1, 1)), done)
        .unwrap();
    s.images.unload(PLUGIN);
    decoder.run_all();
    let outcome = s.decoded.lock().unwrap().pop().unwrap();
    assert_eq!(s.images.on_decoded(PLUGIN, url, outcome), None);
    // Not cached: the next load fetches again.
    assert_eq!(s.load(url), Ok(None));
    assert_eq!(s.client.requests().len(), 2);
}

#[test]
fn a_failed_decode_is_reported_and_not_loaded_again() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut s = setup_with(decoder.clone());
    let url = "https://img.example.com/a.png";
    s.load(url).unwrap();
    let sink = Arc::clone(&s.decoded);
    let done: Decoded = Box::new(move |outcome| sink.lock().unwrap().push(outcome));
    s.images
        .on_finished(PLUGIN, url, ok(b"junk".to_vec()), done)
        .unwrap();
    decoder.run_all();
    let outcome = s.decoded.lock().unwrap().pop().unwrap();
    assert_eq!(
        s.images.on_decoded(PLUGIN, url, outcome),
        Some(Err(ImageError::Unsupported))
    );
    assert_eq!(s.load(url), Ok(None));
    assert_eq!(s.client.requests().len(), 1);
}

// ---- the display scale ------------------------------------------------------------------------------

impl Setup {
    /// Loads `url` and serves it with a 1 × 1 PNG, the last request the client got.
    fn fetch(&mut self, url: &str) -> Result<Image, ImageError> {
        assert_eq!(self.load(url), Ok(None));
        let index = self.client.requests().len() - 1;
        self.serve(index, 200, "image/png", png(1, 1))
    }
}

#[test]
fn images_are_kept_at_the_widest_panel_at_2x_until_a_scale_is_set() {
    let mut s = setup_with(Arc::new(FullSize));
    assert_eq!(
        s.fetch("https://img.example.com/a.png").unwrap().width,
        1280
    );
}

#[test]
fn at_3x_images_are_kept_at_1920_px_and_three_of_them_fit() {
    let mut s = setup_with(Arc::new(FullSize));
    s.images.set_scale(3.0);
    let urls = ["a", "b", "c"].map(|n| format!("https://img.example.com/{n}.png"));
    for url in &urls {
        assert_eq!(s.fetch(url).unwrap().width, 1920);
    }
    for url in &urls {
        assert_eq!(s.load(url).unwrap().map(|i| i.width), Some(1920), "{url}");
    }
}

#[test]
fn a_scale_outside_the_range_is_clamped_for_the_images_too() {
    let mut s = setup_with(Arc::new(FullSize));
    s.images.set_scale(8.0);
    assert_eq!(
        s.fetch("https://img.example.com/a.png").unwrap().width,
        1920
    );
    s.images.set_scale(0.0);
    assert_eq!(s.fetch("https://img.example.com/b.png").unwrap().width, 640);
}

#[test]
fn a_lower_scale_keeps_cached_images_as_decoded_and_evicts_down_to_its_budget() {
    let mut s = setup_with(Arc::new(FullSize));
    s.images.set_scale(3.0);
    let urls = ["a", "b", "c"].map(|n| format!("https://img.example.com/{n}.png"));
    for url in &urls {
        s.fetch(url).unwrap();
    }
    s.images.set_scale(2.0);
    // 24 MiB keeps one 1920 px square, the most recently used, as it was decoded.
    assert_eq!(s.load(&urls[2]).unwrap().map(|i| i.width), Some(1920));
    assert_eq!(s.load(&urls[0]), Ok(None), "evicted, so fetched again");
    assert_eq!(s.client.requests().len(), 4);
}

#[test]
fn a_higher_scale_keeps_cached_images_without_fetching_them_again() {
    let mut s = setup_with(Arc::new(FullSize));
    let url = "https://img.example.com/a.png";
    s.fetch(url).unwrap();
    s.images.set_scale(3.0);
    assert_eq!(s.load(url).unwrap().map(|i| i.width), Some(1280));
    assert_eq!(s.client.requests().len(), 1);
    assert_eq!(
        s.fetch("https://img.example.com/b.png").unwrap().width,
        1920
    );
}

#[test]
fn a_decode_started_before_the_scale_changed_keeps_its_side() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut s = setup_with(decoder.clone());
    let url = "https://img.example.com/a.png";
    assert_eq!(s.load(url), Ok(None));
    let response = HttpResponse {
        status: 200,
        headers: Vec::new(),
        body: png(2000, 1000),
    };
    assert!(s.client.respond(0, Ok(response)));
    let (exchange, result) = s.delivered.lock().unwrap().pop().unwrap();
    let finished = s.fetcher.on_response(exchange, result).unwrap();
    let sink = Arc::clone(&s.decoded);
    let done: Decoded = Box::new(move |outcome| sink.lock().unwrap().push(outcome));
    s.images
        .on_finished(PLUGIN, url, finished.result, done)
        .unwrap();
    s.images.set_scale(3.0);
    decoder.run_all();
    let image = s.decoded.lock().unwrap().pop().unwrap().unwrap();
    assert_eq!((image.width, image.height), (1280, 640));
}

/// A read that returns `bytes`, as for a fetched body.
fn bytes(bytes: Vec<u8>) -> Read {
    Box::new(move || Ok(bytes))
}

#[test]
fn the_thread_decoder_decodes_on_another_thread() {
    let (send, receive) = std::sync::mpsc::channel();
    ThreadDecoder::new(2).decode(
        bytes(png(3000, 2)),
        1920,
        Box::new(move |outcome| {
            send.send((std::thread::current().id(), outcome)).unwrap();
        }),
    );
    let (thread, outcome) = receive.recv().unwrap();
    assert_ne!(thread, std::thread::current().id());
    let image = outcome.unwrap();
    assert_eq!((image.width, image.height), (1920, 1), "at the side asked");
}

#[test]
fn the_thread_decoder_runs_at_most_its_workers_at_once_and_queues_the_rest() {
    use std::sync::mpsc::channel;
    let pool = ThreadDecoder::new(2);
    let (started, starts) = channel();
    let (release, released) = channel::<()>();
    let released = Arc::new(Mutex::new(released));
    let (finished, finishes) = channel();
    for _ in 0..6 {
        let started = started.clone();
        let released = Arc::clone(&released);
        let finished = finished.clone();
        pool.decode(
            Box::new(move || {
                started.send(std::thread::current().id()).unwrap();
                released.lock().unwrap().recv().unwrap();
                Ok(png(1, 1))
            }),
            1280,
            Box::new(move |outcome| finished.send(outcome).unwrap()),
        );
    }
    // Two block at once, each waiting for its release: both workers are busy.
    let mut threads = vec![starts.recv().unwrap(), starts.recv().unwrap()];
    for _ in 0..6 {
        release.send(()).unwrap();
    }
    for _ in 0..6 {
        assert!(finishes.recv().unwrap().is_ok());
    }
    threads.extend(starts.try_iter());
    assert_eq!(threads.len(), 6);
    // Thread ids are never reused, so a thread per image would show six.
    threads.sort_by_key(|id| format!("{id:?}"));
    threads.dedup();
    assert_eq!(threads.len(), 2);
}

#[test]
fn a_dropped_thread_decoder_still_finishes_its_queue() {
    let (send, receive) = std::sync::mpsc::channel();
    let pool = ThreadDecoder::new(1);
    for _ in 0..3 {
        let send = send.clone();
        pool.decode(
            bytes(png(1, 1)),
            1280,
            Box::new(move |o| send.send(o).unwrap()),
        );
    }
    drop(pool);
    drop(send);
    assert_eq!(receive.iter().filter(Result::is_ok).count(), 3);
}

#[test]
fn a_decode_that_panics_fails_its_image_and_the_worker_goes_on() {
    let (send, receive) = std::sync::mpsc::channel();
    let pool = ThreadDecoder::new(1);
    let first = send.clone();
    pool.decode(
        Box::new(|| panic!("a broken decoder")),
        1280,
        Box::new(move |o| first.send(o).unwrap()),
    );
    pool.decode(
        bytes(png(1, 1)),
        1280,
        Box::new(move |o| send.send(o).unwrap()),
    );
    assert_eq!(
        receive.recv().unwrap(),
        Err(ImageError::Malformed("the decoder crashed".into()))
    );
    assert!(receive.recv().unwrap().is_ok());
}

#[test]
fn every_lifecycle_shares_one_thread_decoder() {
    assert!(Arc::ptr_eq(
        &ThreadDecoder::shared(),
        &ThreadDecoder::shared()
    ));
    assert_eq!(notcho_core::network::DECODE_WORKERS, 2);
}

#[test]
fn the_inline_decoder_decodes_on_the_callers_thread() {
    let (send, receive) = std::sync::mpsc::channel();
    InlineDecoder.decode(
        bytes(b"junk".to_vec()),
        1280,
        Box::new(move |outcome| {
            send.send((std::thread::current().id(), outcome)).unwrap();
        }),
    );
    let (thread, outcome) = receive.try_recv().unwrap();
    assert_eq!(thread, std::thread::current().id());
    assert_eq!(outcome, Err(ImageError::Unsupported));
}

#[test]
fn the_inline_decoder_decodes_at_the_side_asked() {
    let (send, receive) = std::sync::mpsc::channel();
    InlineDecoder.decode(
        bytes(png(1000, 10)),
        640,
        Box::new(move |outcome| send.send(outcome).unwrap()),
    );
    let image = receive.recv().unwrap().unwrap();
    assert_eq!((image.width, image.height), (640, 6));
}

#[test]
fn a_failed_read_is_the_images_outcome() {
    let (send, receive) = std::sync::mpsc::channel();
    InlineDecoder.decode(
        Box::new(|| Err(ImageError::Package("gone".into()))),
        1280,
        Box::new(move |outcome| send.send(outcome).unwrap()),
    );
    assert_eq!(
        receive.recv().unwrap(),
        Err(ImageError::Package("gone".into()))
    );
}

#[test]
fn an_image_debugs_as_its_size_not_its_pixels() {
    assert_eq!(
        format!("{:?}", image(3)),
        "Image { width: 3, height: 1, bytes: 12 }"
    );
}
