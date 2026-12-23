//! Remote images (spec §10.5, §13.3): fetched through the network service, recognised by their
//! bytes (PNG, JPEG, GIF's first frame, WebP; never SVG), at most 4096 px a side, and cached per
//! plugin with the least recently used evicted first.

use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use image::{Delay, Frame, ImageFormat, Rgba, RgbaImage};
use notcho_core::clock::VirtualClock;
use notcho_core::network::{
    Caller, Exchange, FetchResponse, Fetcher, HttpError, HttpResponse, IMAGE_CACHE_BYTES, Image,
    ImageCache, ImageError, Images, MAX_IMAGE_SIDE, MemoryHttpClient, Purpose, Scope, decode_image,
};
use notcho_core::permissions::Permissions;
use notcho_protocol::bridge::{HostError, HostErrorName};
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
        let image = decode_image(&encoded(3, 2, format)).unwrap();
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
    let image = decode_image(&bytes).unwrap();
    assert_eq!(&image.rgba[..4], &RED.0);
}

#[test]
fn an_svg_is_refused_even_when_it_claims_to_be_a_png() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    assert_eq!(decode_image(svg), Err(ImageError::Unsupported));
    let xml = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"/>"#;
    assert_eq!(decode_image(xml), Err(ImageError::Unsupported));
}

#[test]
fn other_formats_and_garbage_are_refused() {
    let bmp = [b"BM".as_slice(), &[0; 60]].concat();
    assert_eq!(decode_image(&bmp), Err(ImageError::Unsupported));
    assert_eq!(decode_image(b""), Err(ImageError::Unsupported));
    assert_eq!(decode_image(b"hello, world"), Err(ImageError::Unsupported));
}

#[test]
fn each_side_is_capped_at_4096_pixels() {
    assert_eq!(MAX_IMAGE_SIDE, 4096);
    assert_eq!(decode_image(&png(4096, 1)).unwrap().width, 4096);
    assert_eq!(decode_image(&png(1, 4096)).unwrap().height, 4096);
    assert_eq!(decode_image(&png(4097, 1)), Err(ImageError::TooLarge));
    assert_eq!(decode_image(&png(1, 4097)), Err(ImageError::TooLarge));
}

#[test]
fn a_huge_image_is_refused_from_its_header_before_any_pixel_is_read() {
    assert_eq!(
        decode_image(&png_header(10_000, 10_000)),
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
            matches!(decode_image(truncated), Err(ImageError::Malformed(_))),
            "{format:?}: {:?}",
            decode_image(truncated).map(|i| (i.width, i.height))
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
fn the_default_cache_holds_two_of_the_largest_images() {
    assert_eq!(IMAGE_CACHE_BYTES, 2 * 4096 * 4096 * 4);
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

struct Setup {
    client: Arc<MemoryHttpClient>,
    delivered: Delivered,
    fetcher: Fetcher<Purpose>,
    images: Images,
    grants: Permissions,
    manifest: Manifest,
}

fn setup() -> Setup {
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
        fetcher,
        images: Images::new(IMAGE_CACHE_BYTES),
        grants,
        manifest: Manifest::parse(&manifest.to_string()).unwrap().0,
    }
}

impl Setup {
    fn load(&mut self, url: &str) -> Result<Option<Image>, ImageError> {
        let scope = Scope {
            hosts: self.manifest.network_hosts().to_vec(),
            developer: false,
        };
        let caller = Caller {
            plugin: PLUGIN,
            declared: self.manifest.permissions(),
            scope: &scope,
        };
        self.images
            .load(&mut self.fetcher, &caller, &self.grants, url)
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
        self.images
            .on_finished(&finished.plugin, url, finished.result)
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
fn a_failed_image_is_not_cached_so_the_next_load_tries_again() {
    let mut s = setup();
    s.load("https://img.example.com/a.png").unwrap();
    assert_eq!(
        s.serve(0, 200, "image/png", png_header(10_000, 10_000)),
        Err(ImageError::TooLarge)
    );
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
    let Err(ImageError::Fetch(error)) = s.images.on_finished(PLUGIN, url, finished.result) else {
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
    let other = s.images.on_finished(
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
