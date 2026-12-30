//! Images in a plugin's tree (spec §10.5, NOT-250, NOT-288): each remote `Image` src of a
//! rendered frame is fetched as the plugin's own `fetch`, each package src read from the installed
//! plugin's files; both are decoded off the actor through the decoder port, and their pixels
//! handed to hosts as a host call; a failure sends nothing.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use image::{ImageFormat, Rgba, RgbaImage};
use notcho_core::clock::VirtualClock;
use notcho_core::host::HostCall;
use notcho_core::installer::{DirPluginFiles, MemoryPluginFiles, PluginFiles};
use notcho_core::lifecycle::{Effect, Lifecycle, PluginEvent, Sent, Start};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::network::{
    Decoded, Decoder, HttpResponse, Image, InlineDecoder, MemoryHttpClient, Read, Scope,
    decode_image,
};
use notcho_core::package::Package;
use notcho_core::permissions::Permissions;
use notcho_core::sandbox::{FakeEngine, JobError, Load, Outbound};
use notcho_core::scheduler::ClockScheduler;
use notcho_protocol::bridge::LoadInfo;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect};
use notcho_protocol::permission::Permission;
use notcho_protocol::tree::Mode;
use serde_json::{Value as Json, json};

const PLUGIN: &str = "com.example.album";
const A: &str = "https://img.example.com/a.png";
const B: &str = "https://img.example.com/b.png";
const COVER: &str = "assets/cover.png";

/// An installed plugin's start, reading its package images from `assets`.
fn start(assets: Option<Arc<dyn PluginFiles>>) -> Start {
    let info: LoadInfo = serde_json::from_value(json!({
        "plugin": { "id": PLUGIN, "version": "1.0.0" },
        "hostVersion": "1.0.0", "platform": "macos", "environment": "test", "features": [], "generation": 0,
        "storage": null, "granted": [], "preferences": {}, "state": "compact",
        "display": {
            "id": "built-in", "bounds": { "x": 0.0, "y": 0.0, "width": 1512.0, "height": 982.0 },
            "scale": 2.0, "notch": null, "menuBarHeight": 32.0, "isBuiltin": true,
        },
    }))
    .unwrap();
    Start {
        load: Load {
            plugin: PLUGIN.to_owned(),
            bundle: "export default {}".to_owned(),
            declared: vec![Permission::Network],
            source_map: None,
        },
        store: None,
        assets,
        info,
        mode: Mode::Production,
        network: Scope {
            hosts: vec!["img.example.com".to_owned()],
            developer: false,
        },
    }
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    RgbaImage::from_pixel(width, height, Rgba([255, 0, 0, 255]))
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn image(src: &str) -> Json {
    json!({ "type": "Image", "props": { "src": src } })
}

fn stack(children: Vec<Json>) -> Json {
    json!({ "type": "Stack", "props": {}, "children": children })
}

/// A decoder that keeps each job until the test runs it, as a worker thread would later.
#[derive(Default)]
struct HeldDecoder(Mutex<Vec<(Read, u32, Decoded)>>);

impl Decoder for HeldDecoder {
    fn decode(&self, read: Read, side: u32, done: Decoded) {
        lock(&self.0).push((read, side, done));
    }
}

impl HeldDecoder {
    fn run_all(&self) {
        let jobs = std::mem::take(&mut *lock(&self.0));
        for (read, side, done) in jobs {
            done(read().and_then(|bytes| decode_image(&bytes, side)));
        }
    }
}

type Posted = Arc<Mutex<Vec<PluginEvent>>>;

struct Rig {
    life: Lifecycle,
    /// The installed files the plugin's package images are read from.
    files: Arc<MemoryPluginFiles>,
    engine: FakeEngine,
    posted: Posted,
    public: Arc<MemoryHttpClient>,
    logger: Arc<CapturingLogger>,
    timers: Arc<ClockScheduler>,
    permissions: Permissions,
    /// Every effect the lifecycle returned so far.
    effects: Vec<Effect>,
    /// The last frame revision `render` sent; each frame's must be above it.
    revision: u64,
}

impl Rig {
    fn new(decoder: Arc<dyn Decoder>) -> Self {
        Self::built(|life, public| {
            life.with_network(
                Arc::clone(public) as _,
                Arc::new(MemoryHttpClient::default()),
            )
            .with_decoder(decoder)
        })
    }

    fn built(wire: impl FnOnce(Lifecycle, &Arc<MemoryHttpClient>) -> Lifecycle) -> Self {
        let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
        let posted = Posted::default();
        let engine = FakeEngine::default();
        let public = Arc::new(MemoryHttpClient::default());
        let logger = Arc::new(CapturingLogger::new(Level::Debug));
        let life = Lifecycle::new(
            Arc::new(engine.clone()),
            {
                let posted = posted.clone();
                Arc::new(move |event| lock(&posted).push(event))
            },
            clock.clone(),
            logger.clone(),
        );
        let life = wire(life, &public);
        let mut permissions = Permissions::default();
        permissions.set_grants(PLUGIN, vec![Permission::Network]);
        let files = Arc::new(MemoryPluginFiles::default());
        let mut rig = Self {
            life,
            files,
            engine,
            posted,
            public,
            logger,
            timers: Arc::new(ClockScheduler::new(clock)),
            permissions,
            effects: Vec::new(),
            revision: 0,
        };
        rig.start(Some(rig.files.clone()));
        rig
    }

    fn start(&mut self, assets: Option<Arc<dyn PluginFiles>>) {
        let started = self.life.start(start(assets), &*self.timers);
        self.effects.extend(started);
        self.pump();
    }

    fn stop(&mut self) {
        let stopped = self.life.stop(PLUGIN, &*self.timers);
        self.effects.extend(stopped);
        self.pump();
    }

    fn pump(&mut self) {
        loop {
            let events: Vec<_> = lock(&self.posted).drain(..).collect();
            if events.is_empty() {
                return;
            }
            for event in events {
                let effects = self.life.on_event(event, &self.permissions, &*self.timers);
                self.effects.extend(effects);
            }
        }
    }

    fn render(&mut self, slots: Json) {
        self.revision += 1;
        let frame = json!({ "revision": self.revision, "slots": slots });
        self.engine.send(Outbound::render(frame));
        self.pump();
    }

    fn requested(&self) -> Vec<String> {
        let requests = self.public.requests();
        requests.iter().map(|r| r.url.to_string()).collect()
    }

    fn serve(&mut self, index: usize, status: u16, body: Vec<u8>) {
        let response = HttpResponse {
            status,
            headers: Vec::new(),
            body,
        };
        assert!(self.public.respond(index, Ok(response)));
        self.pump();
    }

    /// The images handed to hosts so far, by plugin and src.
    fn images(&self) -> Vec<(String, String, Image)> {
        self.effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Port(HostCall::Image { plugin, src, image }) => {
                    Some((plugin.clone(), src.clone(), image.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// How many times hosts were told to forget the plugin's images so far.
    fn forgotten(&self) -> usize {
        let forget = Effect::Port(HostCall::ForgetImages(PLUGIN.to_owned()));
        self.effects.iter().filter(|e| **e == forget).count()
    }

    fn warnings(&self) -> Vec<String> {
        let records = self.logger.records().into_iter();
        let warnings =
            records.filter(|r| r.level == Level::Warn && r.plugin.as_deref() == Some(PLUGIN));
        warnings.map(|r| r.message).collect()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn a_remote_image_in_a_frame_is_fetched_decoded_and_handed_to_hosts() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    assert_eq!(rig.requested(), [A]);
    assert!(rig.images().is_empty(), "nothing until it is decoded");

    rig.serve(0, 200, png(3, 2));
    let [(plugin, src, image)] = rig.images().try_into().unwrap();
    assert_eq!((plugin.as_str(), src.as_str()), (PLUGIN, A));
    assert_eq!((image.width, image.height), (3, 2));
}

#[test]
fn the_decode_comes_back_through_the_inbox_not_inline() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut rig = Rig::new(decoder.clone());
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(1, 1));
    assert!(rig.images().is_empty());
    assert!(lock(&rig.posted).is_empty());

    decoder.run_all();
    let posted = lock(&rig.posted).clone();
    let [
        PluginEvent {
            plugin,
            sent: Sent::Decoded(src, Ok(_)),
            ..
        },
    ] = posted.as_slice()
    else {
        panic!("one decoded image posted: {posted:?}");
    };
    assert_eq!((plugin.as_str(), src.as_str()), (PLUGIN, A));
    rig.pump();
    assert_eq!(rig.images().len(), 1);
}

#[test]
fn the_same_src_in_two_nodes_and_two_slots_loads_once() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({
        "expanded": stack(vec![image(A), stack(vec![image(A)])]),
        "compactLeading": image(A),
    }));
    assert_eq!(rig.requested(), [A]);
    rig.serve(0, 200, png(1, 1));
    assert_eq!(rig.images().len(), 1);
}

#[test]
fn a_cached_image_is_neither_fetched_nor_sent_again() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(1, 1));
    rig.render(json!({ "expanded": image(A) }));
    assert_eq!(rig.requested(), [A]);
    assert_eq!(rig.images().len(), 1);
}

#[test]
fn a_src_that_changes_between_frames_loads_the_new_one() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.render(json!({ "expanded": image(B) }));
    assert_eq!(rig.requested(), [A, B]);
    rig.serve(1, 200, png(1, 1));
    rig.serve(0, 200, png(2, 2));
    let srcs: Vec<String> = rig.images().into_iter().map(|(_, src, _)| src).collect();
    assert_eq!(srcs, [B, A]);
}

#[test]
fn a_plugin_without_the_network_permission_gets_no_image_and_a_warning() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.permissions.set_grants(PLUGIN, Vec::new());
    rig.render(json!({ "expanded": image(A) }));
    rig.render(json!({ "expanded": image(A) }));
    assert!(rig.requested().is_empty());
    assert!(rig.images().is_empty());
    let warnings = rig.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with(&format!("image `{A}` not shown: ")),
        "{warnings:?}"
    );
}

#[test]
fn an_image_over_4096_pixels_a_side_is_not_sent() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(4097, 1));
    assert!(rig.images().is_empty());
    assert_eq!(
        rig.warnings(),
        [format!(
            "image `{A}` not shown: the image is larger than 4096 × 4096 px"
        )]
    );
}

#[test]
fn an_error_status_sends_nothing_warns_once_and_waits_for_a_restart_to_try_again() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 404, Vec::new());
    assert!(rig.images().is_empty());
    rig.render(json!({ "expanded": image(A) }));
    rig.render(json!({ "expanded": image(A) }));
    assert_eq!(rig.requested(), [A]);
    assert_eq!(
        rig.warnings(),
        [format!("image `{A}` not shown: the server answered 404")]
    );
    rig.stop();
    rig.start(Some(rig.files.clone()));
    rig.render(json!({ "expanded": image(A) }));
    assert_eq!(rig.requested(), [A, A]);
}

#[test]
fn an_undecodable_image_is_not_fetched_again() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, b"junk".to_vec());
    rig.render(json!({ "expanded": image(A) }));
    assert_eq!(rig.requested(), [A]);
    assert_eq!(rig.warnings().len(), 1);
}

#[test]
fn without_the_network_images_are_not_loaded() {
    let mut rig = Rig::built(|life, _| life);
    rig.render(json!({ "expanded": image(A) }));
    assert!(rig.requested().is_empty());
    assert!(rig.images().is_empty());
}

#[test]
fn a_decode_that_finishes_after_the_plugin_stopped_is_dropped() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut rig = Rig::new(decoder.clone());
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(1, 1));
    let stopped = rig.life.stop(PLUGIN, &*rig.timers);
    rig.effects.extend(stopped);
    rig.pump();
    decoder.run_all();
    rig.pump();
    assert!(rig.images().is_empty());
}

#[test]
fn a_decode_from_before_an_update_is_not_the_new_versions_image() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut rig = Rig::new(decoder.clone());
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(1, 1));
    rig.stop();
    rig.start(Some(rig.files.clone()));
    rig.render(json!({ "expanded": image(A) }));
    decoder.run_all();
    rig.pump();
    assert!(rig.images().is_empty(), "the old start's decode is dropped");

    rig.serve(1, 200, png(2, 2));
    decoder.run_all();
    rig.pump();
    let sizes: Vec<_> = rig
        .images()
        .iter()
        .map(|(_, _, i)| (i.width, i.height))
        .collect();
    assert_eq!(sizes, [(2, 2)]);
}

#[test]
fn a_restarted_plugin_loads_its_images_afresh() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(1, 1));
    let stopped = rig.life.stop(PLUGIN, &*rig.timers);
    rig.effects.extend(stopped);
    rig.pump();
    rig.start(Some(rig.files.clone()));
    rig.render(json!({ "expanded": image(A) }));
    assert_eq!(rig.requested(), [A, A]);
    rig.serve(1, 200, png(1, 1));
    assert_eq!(rig.images().len(), 2);
}

#[test]
fn a_gallery_loads_8_images_at_once_and_the_rest_as_those_finish() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    let urls: Vec<String> = (0..10)
        .map(|i| format!("https://img.example.com/{i}.png"))
        .collect();
    rig.render(json!({ "expanded": stack(urls.iter().map(|u| image(u)).collect()) }));
    for i in 0..10 {
        rig.serve(i, 200, png(1, 1));
    }
    assert_eq!(rig.requested(), urls);
    assert_eq!(rig.images().len(), 10);
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_queued_image_refused_when_it_starts_is_warned_about() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    let mut nodes: Vec<Json> = (0..8)
        .map(|i| image(&format!("https://img.example.com/{i}.png")))
        .collect();
    nodes.push(image("https://evil.example/a.png"));
    rig.render(json!({ "expanded": stack(nodes) }));
    assert!(rig.warnings().is_empty());
    rig.serve(0, 200, png(1, 1));
    assert_eq!(rig.warnings().len(), 1, "{:?}", rig.warnings());
}

// ---- package images (NOT-288) ------------------------------------------------------------------

/// Installs the plugin with `assets` into `files`.
fn install(files: &dyn PluginFiles, assets: &[(&str, Vec<u8>)]) {
    let package = Package {
        manifest: "{}".to_owned(),
        code: "export default {}".to_owned(),
        source_map: None,
        assets: assets
            .iter()
            .map(|(name, bytes)| ((*name).to_owned(), bytes.clone()))
            .collect::<BTreeMap<_, _>>(),
    };
    files.replace(PLUGIN, &package).unwrap();
}

fn sizes(rig: &Rig) -> Vec<(String, u32, u32)> {
    let images = rig.images().into_iter();
    images.map(|(_, src, i)| (src, i.width, i.height)).collect()
}

fn display(id: &str, scale: f64) -> DisplayInfo {
    let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0).unwrap();
    DisplayInfo::new(
        DisplayId::new(id).unwrap(),
        bounds,
        scale,
        None,
        30.0,
        false,
    )
    .unwrap()
}

#[test]
fn images_are_kept_at_the_largest_connected_displays_scale() {
    for displays in [
        [display("a", 2.0), display("b", 3.0)],
        [display("a", 3.0), display("b", 2.0)],
    ] {
        let mut rig = Rig::new(Arc::new(InlineDecoder));
        rig.life.displays_changed(&displays);
        install(&*rig.files, &[(COVER, png(2000, 1000))]);
        rig.render(json!({ "expanded": image(COVER) }));
        assert_eq!(sizes(&rig), [(COVER.to_owned(), 1920, 960)]);
    }
}

#[test]
fn without_a_display_images_are_kept_at_2x() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.life.displays_changed(&[display("a", 3.0)]);
    rig.life.displays_changed(&[]);
    install(&*rig.files, &[(COVER, png(2000, 1000))]);
    rig.render(json!({ "expanded": image(COVER) }));
    assert_eq!(sizes(&rig), [(COVER.to_owned(), 1280, 640)]);
}

#[test]
fn a_package_image_is_read_from_the_installed_files_not_fetched() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    install(&*rig.files, &[(COVER, png(3, 2))]);
    rig.render(json!({ "expanded": image(COVER) }));
    assert!(rig.requested().is_empty());
    assert_eq!(sizes(&rig), [(COVER.to_owned(), 3, 2)]);
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_package_image_loads_without_the_network() {
    let mut rig = Rig::built(|life, _| life.with_decoder(Arc::new(InlineDecoder)));
    install(&*rig.files, &[(COVER, png(1, 1))]);
    rig.render(json!({ "expanded": image(COVER) }));
    assert_eq!(sizes(&rig), [(COVER.to_owned(), 1, 1)]);
}

#[test]
fn the_same_asset_in_two_nodes_is_decoded_once_and_then_cached() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut rig = Rig::new(decoder.clone());
    install(&*rig.files, &[(COVER, png(1, 1))]);
    rig.render(json!({ "expanded": stack(vec![image(COVER), image(COVER)]) }));
    rig.render(json!({ "expanded": image(COVER) }));
    assert_eq!(lock(&decoder.0).len(), 1, "one decode while it loads");
    decoder.run_all();
    rig.pump();
    rig.render(json!({ "expanded": image(COVER) }));
    assert!(lock(&decoder.0).is_empty(), "cached, not decoded again");
    assert_eq!(rig.images().len(), 1);
}

#[test]
fn a_missing_asset_sends_nothing_and_warns() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    install(&*rig.files, &[]);
    rig.render(json!({ "expanded": image(COVER) }));
    assert!(rig.images().is_empty());
    assert_eq!(
        rig.warnings(),
        [format!(
            "image `{COVER}` not shown: the package has no {COVER}"
        )]
    );
}

#[test]
fn a_package_image_is_read_on_the_decoder_not_the_actor() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut rig = Rig::new(decoder.clone());
    install(&*rig.files, &[]);
    rig.render(json!({ "expanded": image(COVER) }));
    assert!(rig.warnings().is_empty(), "not read yet");
    decoder.run_all();
    rig.pump();
    assert_eq!(rig.warnings().len(), 1);
}

#[test]
fn a_corrupt_asset_is_read_and_decoded_once_until_a_reload() {
    let decoder = Arc::new(HeldDecoder::default());
    let mut rig = Rig::new(decoder.clone());
    install(&*rig.files, &[(COVER, b"junk".to_vec())]);
    rig.render(json!({ "expanded": image(COVER) }));
    decoder.run_all();
    rig.pump();
    rig.render(json!({ "expanded": image(COVER) }));
    assert!(lock(&decoder.0).is_empty(), "not decoded again");
    assert_eq!(rig.warnings().len(), 1);
    rig.stop();
    rig.start(Some(rig.files.clone()));
    rig.render(json!({ "expanded": image(COVER) }));
    assert_eq!(lock(&decoder.0).len(), 1, "tried again after the reload");
}

#[test]
fn an_asset_over_4096_pixels_a_side_is_not_sent() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    install(&*rig.files, &[(COVER, png(1, 4097))]);
    rig.render(json!({ "expanded": image(COVER) }));
    assert!(rig.images().is_empty());
    assert_eq!(
        rig.warnings(),
        [format!(
            "image `{COVER}` not shown: the image is larger than 4096 × 4096 px"
        )]
    );
}

#[test]
fn a_name_the_core_refuses_is_never_read() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    let refused = ["index.js", "assets/cover.txt", "assets/con.png", "assets"];
    // `assets/con.png` isn't installed: the files port itself refuses to write it.
    let files: Vec<_> = refused
        .iter()
        .filter(|name| **name != "assets/con.png")
        .map(|name| (*name, png(1, 1)))
        .collect();
    install(&*rig.files, &files);
    for name in refused {
        rig.render(json!({ "expanded": image(name) }));
    }
    assert!(rig.images().is_empty());
    let expected: Vec<String> = refused
        .iter()
        .map(|name| {
            format!(
                "image `{name}` not shown: only PNG, JPEG, GIF and WebP images under assets/ are shown"
            )
        })
        .collect();
    assert_eq!(rig.warnings(), expected);
}

#[test]
fn an_asset_that_cannot_be_read_sends_nothing_and_warns() {
    let dir = tempfile::TempDir::new().unwrap();
    let files = Arc::new(DirPluginFiles::new(dir.path()));
    install(&*files, &[(COVER, png(1, 1))]);
    // A folder where the file was fails the read on every platform.
    let code = dir.path().join(PLUGIN).join("code").join("1");
    std::fs::remove_file(code.join(COVER)).unwrap();
    std::fs::create_dir(code.join(COVER)).unwrap();
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.stop();
    rig.start(Some(files));
    rig.render(json!({ "expanded": image(COVER) }));
    assert!(rig.images().is_empty());
    let warnings = rig.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let prefix = format!("image `{COVER}` not shown: the package image couldn't be read: ");
    assert!(warnings[0].starts_with(&prefix), "{warnings:?}");
}

#[test]
fn a_start_without_package_files_shows_no_package_images() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    install(&*rig.files, &[(COVER, png(1, 1))]);
    rig.stop();
    rig.start(None);
    rig.render(json!({ "expanded": image(COVER) }));
    assert!(rig.images().is_empty());
    assert_eq!(
        rig.warnings(),
        [format!(
            "image `{COVER}` not shown: it has no package files to read"
        )]
    );
}

#[test]
fn a_reload_shows_the_changed_asset() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    install(&*rig.files, &[(COVER, png(1, 1))]);
    rig.render(json!({ "expanded": image(COVER) }));
    rig.stop();
    install(&*rig.files, &[(COVER, png(2, 2))]);
    rig.start(Some(rig.files.clone()));
    rig.render(json!({ "expanded": image(COVER) }));
    let cover = || COVER.to_owned();
    assert_eq!(sizes(&rig), [(cover(), 1, 1), (cover(), 2, 2)]);
}

#[test]
fn a_stopped_plugins_images_are_forgotten_by_hosts_once() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(1, 1));
    assert_eq!(rig.forgotten(), 0);
    rig.stop();
    assert_eq!(rig.forgotten(), 1);
    let at = |wanted: &Effect| rig.effects.iter().position(|e| e == wanted);
    let forget = at(&Effect::Port(HostCall::ForgetImages(PLUGIN.to_owned())));
    assert!(
        forget < at(&Effect::Stopped(PLUGIN.to_owned())),
        "told before it stops"
    );
    rig.start(Some(rig.files.clone()));
    rig.stop();
    assert_eq!(rig.forgotten(), 1, "the new start showed none");
}

#[test]
fn a_plugin_that_showed_no_image_has_none_forgotten() {
    let mut rig = Rig::new(Arc::new(HeldDecoder::default()));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(1, 1));
    rig.stop();
    assert_eq!(rig.forgotten(), 0, "its one image was still decoding");
}

#[test]
fn a_crashed_or_suspended_plugins_images_are_forgotten() {
    for fatal in [vec![JobError::OutOfMemory], vec![JobError::Interrupted; 3]] {
        let mut rig = Rig::new(Arc::new(InlineDecoder));
        rig.render(json!({ "expanded": image(A) }));
        rig.serve(0, 200, png(1, 1));
        for error in fatal {
            rig.engine.send(Outbound::Failed(error));
            rig.pump();
        }
        assert!(!rig.life.is_running(PLUGIN));
        assert_eq!(rig.forgotten(), 1);
    }
}
