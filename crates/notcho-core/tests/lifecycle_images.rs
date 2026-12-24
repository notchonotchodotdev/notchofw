//! Images in a plugin's tree (spec §10.5, NOT-250): each remote `Image` src of a rendered frame is
//! fetched as the plugin's own `fetch`, decoded off the actor through the decoder port, and its
//! pixels handed to hosts as a host call; a failure sends nothing.

use std::io::Cursor;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use image::{ImageFormat, Rgba, RgbaImage};
use notcho_core::clock::VirtualClock;
use notcho_core::host::HostCall;
use notcho_core::lifecycle::{Effect, Lifecycle, PluginEvent, Sent, Start};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::network::{
    Decoded, Decoder, HttpResponse, Image, InlineDecoder, MemoryHttpClient, Scope, decode_image,
};
use notcho_core::permissions::Permissions;
use notcho_core::sandbox::{FakeEngine, Load, Outbound};
use notcho_core::scheduler::ClockScheduler;
use notcho_protocol::bridge::LoadInfo;
use notcho_protocol::permission::Permission;
use notcho_protocol::tree::Mode;
use serde_json::{Value as Json, json};

const PLUGIN: &str = "com.example.album";
const A: &str = "https://img.example.com/a.png";
const B: &str = "https://img.example.com/b.png";

fn start() -> Start {
    let info: LoadInfo = serde_json::from_value(json!({
        "plugin": { "id": PLUGIN, "version": "1.0.0" },
        "hostVersion": "1.0.0", "platform": "test", "features": [], "generation": 0,
        "storage": null, "granted": [], "state": "compact",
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
struct HeldDecoder(Mutex<Vec<(Vec<u8>, Decoded)>>);

impl Decoder for HeldDecoder {
    fn decode(&self, bytes: Vec<u8>, done: Decoded) {
        lock(&self.0).push((bytes, done));
    }
}

impl HeldDecoder {
    fn run_all(&self) {
        let jobs = std::mem::take(&mut *lock(&self.0));
        for (bytes, done) in jobs {
            done(decode_image(&bytes));
        }
    }
}

type Posted = Arc<Mutex<Vec<PluginEvent>>>;

struct Rig {
    life: Lifecycle,
    engine: FakeEngine,
    posted: Posted,
    public: Arc<MemoryHttpClient>,
    logger: Arc<CapturingLogger>,
    timers: Arc<ClockScheduler>,
    permissions: Permissions,
    /// Every effect the lifecycle returned so far.
    effects: Vec<Effect>,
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
        let mut rig = Self {
            life,
            engine,
            posted,
            public,
            logger,
            timers: Arc::new(ClockScheduler::new(clock)),
            permissions,
            effects: Vec::new(),
        };
        rig.life.start(start(), &*rig.timers);
        rig.pump();
        rig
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
        let frame = json!({ "revision": 1, "slots": slots });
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
fn an_error_status_sends_nothing_and_the_next_frame_tries_again() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 404, Vec::new());
    assert!(rig.images().is_empty());
    assert_eq!(
        rig.warnings(),
        [format!("image `{A}` not shown: the server answered 404")]
    );
    rig.render(json!({ "expanded": image(A) }));
    assert_eq!(rig.requested(), [A, A]);
}

#[test]
fn a_package_image_is_not_fetched() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image("assets/cover.png") }));
    assert!(rig.requested().is_empty());
    assert!(rig.warnings().is_empty());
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
fn a_restarted_plugin_loads_its_images_afresh() {
    let mut rig = Rig::new(Arc::new(InlineDecoder));
    rig.render(json!({ "expanded": image(A) }));
    rig.serve(0, 200, png(1, 1));
    let stopped = rig.life.stop(PLUGIN, &*rig.timers);
    rig.effects.extend(stopped);
    rig.pump();
    let started = rig.life.start(start(), &*rig.timers);
    rig.effects.extend(started);
    rig.pump();
    rig.render(json!({ "expanded": image(A) }));
    assert_eq!(rig.requested(), [A, A]);
    rig.serve(1, 200, png(1, 1));
    assert_eq!(rig.images().len(), 2);
}
