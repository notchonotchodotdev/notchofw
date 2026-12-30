//! The framework end to end, as far as it is built: the actor with real files, the real clock and
//! timers, events decoded from wire JSON, and a recording host. Two launches share one data
//! directory, so a restart must keep settings and storage. The frames sent are written to
//! `tests/generated/frames.ts`, which `bun run check` type-checks against the generated protocol
//! types; `NOTCHO_REGENERATE=1 cargo test -p notcho-core --test end_to_end` rewrites it. The real
//! logic, the [`Driver`], runs an installed plugin through the actor too, on the fake engine, its
//! messages coming from another thread as a sandbox's would.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use notcho_core::actor::{Core, Input, Logic, Mailbox, Ports};
use notcho_core::clock::{Clock, SystemClock};
use notcho_core::driver::Driver;
use notcho_core::host::{HostCall, HostNotice, RecordingHost, Severity};
use notcho_core::installer::{DirPluginFiles, Installer, PluginFiles};
use notcho_core::kv::{FileKvStore, KvStore};
use notcho_core::lifecycle::Lifecycle;
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::manager::{HostContext, Manager};
use notcho_core::network::{HttpResponse, MemoryHttpClient};
use notcho_core::package::Package;
use notcho_core::permissions::Permissions;
use notcho_core::presentation::Sequence;
use notcho_core::registry::Registry;
use notcho_core::sandbox::{FakeEngine, FakeJob, Outbound};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::SettingsService;
use notcho_core::settings::{FileSettingsRepo, SettingsRepo};
use notcho_protocol::bridge::{Environment, HostApi, Platform, Preferences};
use notcho_protocol::event::{HostEvent, PointerKind, RequestId, SystemEvent};
use notcho_protocol::frame::{Animation, RenderFrame, Seq, StateFrame};
use notcho_protocol::geometry::{DisplayInfo, Rect};
use notcho_protocol::state::{NotchState, PublicState};
use notcho_protocol::tree::{self, Mode, Slot};
use notcho_protocol::wire::{self, Envelope, Incoming};
use serde_json::{Value as Json, json};
use tempfile::TempDir;

const PLUGIN: &str = "com.example.counter";

/// A stand-in for the real logic: counts launches in settings and clicks in plugin storage, shows
/// the count on the display it is told about, and says "ready" 20 ms later.
struct Counter {
    settings: FileSettingsRepo,
    store: FileKvStore,
    seq: u64,
    done: Sender<()>,
}

impl Counter {
    fn seq(&mut self) -> Seq {
        self.seq += 1;
        Seq::new(self.seq)
    }

    fn render(&mut self, clicks: u64) -> HostCall {
        let tree = json!({ "type": "Stack", "children": [
            { "type": "Text", "props": { "value": format!("{clicks} clicks") } },
            { "type": "Button", "props": { "label": "Count" }, "handlers": { "onPress": "h1" } },
        ]});
        let node = tree::validate(Slot::Expanded, &tree.to_string(), Mode::Production)
            .unwrap()
            .root;
        HostCall::Render(RenderFrame {
            seq: self.seq(),
            plugin: PLUGIN.to_owned(),
            revision: clicks,
            slots: BTreeMap::from([(Slot::Expanded, node)]),
        })
    }
}

impl Logic for Counter {
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall> {
        match input {
            Input::Host(HostEvent::DisplaysChanged(displays)) => {
                let mut loaded = self.settings.load().unwrap();
                let launches = loaded.settings.get("launches").and_then(|v| v.as_u64());
                let launches = launches.unwrap_or(0) + 1;
                loaded
                    .settings
                    .insert("launches".to_owned(), json!(launches));
                self.settings.save(&loaded.settings).unwrap();
                timers.set_timeout(Duration::from_millis(20));

                let display = &displays[0];
                let notch = display.notch().unwrap();
                let state = HostCall::ApplyState(StateFrame {
                    seq: self.seq(),
                    state: NotchState::Idle,
                    display: display.id().clone(),
                    frame: Rect::new(notch.x(), 0.0, notch.width(), notch.height()).unwrap(),
                    animation: Animation::None,
                    appearance: notcho_protocol::bridge::NotchAppearance::default(),
                    visible: Default::default(),
                });
                let clicks = self
                    .store
                    .load()
                    .unwrap()
                    .get("clicks")
                    .and_then(|v| v.as_u64());
                vec![state, self.render(clicks.unwrap_or(0))]
            }
            Input::Host(HostEvent::Pointer(p)) if matches!(p.kind, PointerKind::Click(_)) => {
                let mut entries = self.store.load().unwrap();
                let clicks = entries.get("clicks").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
                entries.insert("clicks".to_owned(), json!(clicks));
                self.store.flush(&entries).unwrap();
                vec![self.render(clicks)]
            }
            Input::Timer(_) => {
                self.done.send(()).unwrap();
                vec![HostCall::Notify(HostNotice {
                    severity: Severity::Info,
                    plugin: Some(PLUGIN.to_owned()),
                    message: "ready".to_owned(),
                })]
            }
            Input::Host(_) | Input::Plugin(_) => vec![],
        }
    }
}

/// Decodes one `host.event` message the way a host connection would.
fn from_wire(text: &str) -> HostEvent {
    match Envelope::parse(text).unwrap() {
        Incoming::Message(envelope) => wire::host_event(envelope.payload).unwrap().unwrap(),
        Incoming::Ignored(kind) => panic!("ignored {kind}"),
    }
}

const DISPLAYS: &str = r#"{"v": 1, "type": "host.event", "payload": {"type": "displaysChanged",
    "value": [{"id": "37D8832A-2D66-02CA-B9F7-8F30A301B230",
               "bounds": {"x": 0, "y": 0, "width": 1512, "height": 982}, "scale": 2,
               "notch": {"x": 653, "y": 0, "width": 206, "height": 32},
               "menuBarHeight": 37, "isBuiltin": true}]}}"#;

fn click(x: f64) -> String {
    json!({ "v": 1, "type": "host.event", "payload": { "type": "pointer", "value": {
        "display": "37D8832A-2D66-02CA-B9F7-8F30A301B230",
        "kind": { "type": "click", "value": { "x": x, "y": 10 } } } } })
    .to_string()
}

/// One launch of the app: start, feed the events, wait for the timer, shut down.
fn launch(data: &Path, clicks: usize) -> Vec<HostCall> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let host = Arc::new(RecordingHost::new());
    let (done, ready): (Sender<()>, Receiver<()>) = mpsc::channel();
    let core = Core::start(
        once(Counter {
            settings: FileSettingsRepo::new(data.join("settings.json")),
            store: FileKvStore::new(data.join("plugins").join(PLUGIN).join("store.json")),
            seq: 0,
            done,
        }),
        Ports::all(host.clone()),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock,
        Arc::new(CapturingLogger::new(Level::Debug)),
        64,
    );
    core.send(from_wire(DISPLAYS)).unwrap();
    for n in 0..clicks {
        core.send(from_wire(&click(700.0 + n as f64))).unwrap();
    }
    ready
        .recv_timeout(Duration::from_secs(5))
        .expect("the timer fired on the real clock");
    core.shutdown();
    core.join();
    host.calls()
}

fn texts(calls: &[HostCall]) -> Vec<String> {
    calls
        .iter()
        .filter(|c| matches!(c, HostCall::Render(_)))
        .map(rendered_text)
        .collect()
}

fn readies(calls: &[HostCall]) -> usize {
    calls
        .iter()
        .filter(|c| matches!(c, HostCall::Notify(n) if n.message == "ready"))
        .count()
}

fn rendered_text(call: &HostCall) -> String {
    let HostCall::Render(frame) = call else {
        panic!("not a render: {call:?}");
    };
    let json = serde_json::to_value(frame).unwrap();
    json["slots"]["expanded"]["children"][0]["props"]["value"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn two_launches_keep_settings_and_storage_and_send_frames_in_order() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("Application Support").join("notcho");

    let first = launch(&data, 2);
    assert!(matches!(first[0], HostCall::ApplyState(_)), "{first:?}");
    // The 20 ms timer may fire between the clicks on a slow machine, so it is checked apart.
    assert_eq!(texts(&first), ["0 clicks", "1 clicks", "2 clicks"]);
    assert_eq!(readies(&first), 1);
    assert_eq!(first.len(), 5);

    let second = launch(&data, 1);
    assert_eq!(
        texts(&second),
        ["2 clicks", "3 clicks"],
        "storage survived the restart"
    );
    assert_eq!(readies(&second), 1);
    let settings = FileSettingsRepo::new(data.join("settings.json"))
        .load()
        .unwrap();
    assert_eq!(
        settings.settings["launches"], 2,
        "settings survived the restart"
    );

    let last_render = first
        .iter()
        .rfind(|c| matches!(c, HostCall::Render(_)))
        .unwrap();
    write_or_check_fixture(&first[0], last_render);
}

/// The frames as the host receives them, typed against `generated/ts/protocol.ts`.
fn write_or_check_fixture(state: &HostCall, render: &HostCall) {
    let (HostCall::ApplyState(state), HostCall::Render(render)) = (state, render) else {
        panic!("expected a state frame and a render frame");
    };
    let pretty = |v| serde_json::to_string_pretty(&v).unwrap();
    let text = format!(
        "// Written by tests/end_to_end.rs; don't edit. `bun run check` type-checks it.\n\
         import type {{ RenderFrame, StateFrame }} from \"../../../notcho-protocol/generated/ts/protocol.ts\";\n\n\
         export const state: StateFrame = {};\n\n\
         export const render: RenderFrame = {};\n",
        pretty(serde_json::to_value(state).unwrap()),
        pretty(serde_json::to_value(render).unwrap()),
    );
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/generated/frames.ts");
    if std::env::var_os("NOTCHO_REGENERATE").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        return;
    }
    assert_eq!(
        fs::read_to_string(&path).ok().as_deref(),
        Some(text.as_str()),
        "{} is stale; run `NOTCHO_REGENERATE=1 cargo test -p notcho-core --test end_to_end`",
        path.display()
    );
}

/// Hands out `logic` once; these tests never crash, so the core never builds it again.
fn once<L>(logic: L) -> impl FnMut(&Mailbox) -> L + Send + 'static
where
    L: Send + 'static,
{
    let mut logic = Some(logic);
    move |_: &Mailbox| logic.take().expect("built once")
}

/// Waits until the recorded calls satisfy `done`.
fn wait_until<T>(what: &str, mut done: impl FnMut() -> Option<T>) -> T {
    // Generous: Windows CI under coverage runs several times slower.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(value) = done() {
            return value;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The real logic over a data directory where `PLUGIN` is already installed and enabled.
fn driver(
    data: &Path,
    engine: &FakeEngine,
    clock: &Arc<dyn Clock>,
    timers: &Arc<ClockScheduler>,
) -> impl FnMut(&Mailbox) -> Driver + Send + 'static {
    driver_with(data, engine, clock, timers, Installed::default(), None)
}

/// What `PLUGIN` is installed with: the permissions it declares and is granted, and its package
/// images.
#[derive(Default)]
struct Installed {
    network: Option<Json>,
    assets: BTreeMap<String, Vec<u8>>,
}

/// [`driver`] with `PLUGIN` installed as `installed` says, and its `fetch` going to `public`.
fn driver_with(
    data: &Path,
    engine: &FakeEngine,
    clock: &Arc<dyn Clock>,
    timers: &Arc<ClockScheduler>,
    installed: Installed,
    public: Option<Arc<MemoryHttpClient>>,
) -> impl FnMut(&Mailbox) -> Driver + Send + 'static {
    let files = Arc::new(DirPluginFiles::new(data.join("plugins")));
    let permissions = if installed.network.is_some() {
        json!(["network"])
    } else {
        json!([])
    };
    let mut manifest = json!({
        "schemaVersion": 1, "id": PLUGIN, "name": "Counter", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" }, "permissions": permissions,
        "build": { "sdk": "1.0.0", "abi": 1 }
    });
    if let Some(network) = &installed.network {
        manifest["network"] = network.clone();
    }
    let package = Package {
        manifest: manifest.to_string(),
        code: "export default {}".to_owned(),
        source_map: None,
        assets: installed.assets,
    };
    files.replace(PLUGIN, &package).unwrap();
    let registry = Arc::new(FileKvStore::new(data.join("registry.json")));
    registry
        .flush(&BTreeMap::from([(
            PLUGIN.to_owned(),
            json!({ "enabled": true, "granted": permissions }),
        )]))
        .unwrap();
    let settings: Arc<dyn SettingsRepo> =
        Arc::new(FileSettingsRepo::new(data.join("settings.json")));
    let (engine, clock, timers) = (engine.clone(), clock.clone(), timers.clone());
    let frames = Sequence::default();
    move |mailbox: &Mailbox| {
        let logger = Arc::new(CapturingLogger::new(Level::Debug));
        let host = Arc::new(RecordingHost::new());
        let mut permissions = Permissions::default();
        let registry =
            Registry::load(registry.clone(), &*files, &*logger, &mut permissions).unwrap();
        let mailbox = mailbox.clone();
        let mut lifecycle = Lifecycle::new(
            Arc::new(engine.clone()),
            Arc::new(move |event| mailbox.post(event)),
            clock.clone(),
            logger.clone(),
        );
        if let Some(public) = &public {
            let localhost = Arc::new(MemoryHttpClient::default());
            lifecycle = lifecycle.with_network(public.clone(), localhost);
        }
        let context = HostContext {
            platform: Platform::Macos,
            environment: Environment::Test,
            preferences: Preferences::default(),
            features: Vec::new(),
            state: PublicState::Compact,
            display: wire_display(),
        };
        let installer = Installer::new("1.0.0", host.clone(), files.clone());
        let manager = Manager::new(
            files.clone(),
            registry,
            installer,
            lifecycle,
            context,
            logger.clone(),
        );
        let settings = SettingsService::load(settings.clone(), host);
        // Launch deadlines go on the actor's own scheduler, which fires them.
        Driver::new(
            manager,
            permissions,
            settings,
            clock.clone(),
            logger,
            &*timers,
            frames.clone(),
        )
    }
}

fn wire_display() -> DisplayInfo {
    let displays: Json = serde_json::from_str(DISPLAYS).unwrap();
    serde_json::from_value(displays["payload"]["value"][0].clone()).unwrap()
}

#[test]
fn a_plugin_renders_expands_takes_a_press_and_collapses_through_the_actor() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("Application Support").join("notcho");
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let host = Arc::new(RecordingHost::new());
    let engine = FakeEngine::default();
    let timers = Arc::new(ClockScheduler::new(clock.clone()));
    let core = Core::start(
        driver(&data, &engine, &clock, &timers),
        Ports::all(host.clone()),
        timers,
        clock,
        Arc::new(CapturingLogger::new(Level::Debug)),
        64,
    );
    let called = |wanted: &str| {
        let (wanted, engine) = (wanted.to_owned(), engine.clone());
        move || {
            let jobs = engine.jobs();
            jobs.iter()
                .any(|j| matches!(j, FakeJob::Call(m, _) if *m == wanted))
                .then_some(())
        }
    };
    let state = |wanted: fn(NotchState) -> bool| {
        let host = host.clone();
        move || {
            host.calls()
                .iter()
                .any(|c| matches!(c, HostCall::ApplyState(f) if wanted(f.state)))
                .then_some(())
        }
    };

    // Nothing to install: the enabled plugin starts with the core, at the host's first message.
    core.send(from_wire(DISPLAYS)).unwrap();
    wait_until("onLoad", called("onLoad"));
    wait_until("the idle notch", state(|s| s == NotchState::Idle));

    // What the plugin sends comes from this thread, as from its sandbox's. Active, it owns the
    // compact slots, so its compact frame goes; its page isn't visible while the notch is idle.
    engine.send(Outbound::Call {
        id: RequestId(1),
        api: HostApi::NotchSetActive,
        args: json!(true),
    });
    engine.send(Outbound::render(json!({ "revision": 1, "slots": {
        "compactLeading": { "type": "Text", "props": { "value": "0 clicks" } },
        "expanded": { "type": "Text", "props": { "value": "hidden" } },
    }})));
    let rendered = wait_until("the compact frame", || {
        host.calls().into_iter().find_map(|c| match c {
            HostCall::Render(frame) => Some(frame),
            _ => None,
        })
    });
    assert_eq!(
        rendered.slots.keys().copied().collect::<Vec<_>>(),
        [Slot::CompactLeading]
    );

    // Hovering opens its page, which mounts; the plugin renders it afresh.
    let pointer = |kind: &str| {
        from_wire(
            &json!({ "v": 1, "type": "host.event", "payload": { "type": "pointer", "value": {
                "display": "37D8832A-2D66-02CA-B9F7-8F30A301B230", "kind": { "type": kind } } } })
            .to_string(),
        )
    };
    core.send(pointer("enter")).unwrap();
    wait_until("onExpand", called("onExpand"));
    engine.send(Outbound::render(json!({ "revision": 2, "slots": {
        "expanded": { "type": "Button", "props": { "label": "Count" },
                      "handlers": { "onPress": "1.1" } },
    }})));
    wait_until("the page", || {
        host.calls()
            .iter()
            .any(|c| matches!(c, HostCall::Render(f) if f.slots.contains_key(&Slot::Expanded)))
            .then_some(())
    });
    wait_until(
        "the expanded panel",
        state(|s| matches!(s, NotchState::Expanded { .. })),
    );

    // The host names only the handler; the core finds the plugin whose tree has it.
    let press = json!({ "v": 1, "type": "host.event", "payload": { "type": "uiEvent",
        "value": { "revision": 2, "handler": "1.1" } } });
    core.send(from_wire(&press.to_string())).unwrap();
    wait_until("the dispatch", called("dispatch"));

    // Leaving collapses it after the collapse delay; the page collapses with it.
    core.send(pointer("exit")).unwrap();
    wait_until("onCollapse", called("onCollapse"));
    let idle_again = {
        let host = host.clone();
        move || {
            let states: Vec<NotchState> = host
                .calls()
                .iter()
                .filter_map(|c| match c {
                    HostCall::ApplyState(f) => Some(f.state),
                    _ => None,
                })
                .collect();
            (states.last() == Some(&NotchState::Idle) && states.len() > 3).then_some(())
        }
    };
    wait_until("the idle notch again", idle_again);

    core.send(HostEvent::System(SystemEvent::DidWake)).unwrap();
    wait_until("the wake", || {
        engine.jobs().contains(&FakeJob::Wake).then_some(())
    });
    core.shutdown();
    core.join();
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(width, height, image::Rgba([255, 0, 0, 255]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn a_plugins_package_and_remote_images_reach_the_presenter_and_are_forgotten_when_it_stops() {
    const COVER: &str = "assets/cover.png";
    const PHOTO: &str = "https://img.example.com/photo.png";
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("Application Support").join("notcho");
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let host = Arc::new(RecordingHost::new());
    let engine = FakeEngine::default();
    let public = Arc::new(MemoryHttpClient::default());
    let timers = Arc::new(ClockScheduler::new(clock.clone()));
    let installed = Installed {
        network: Some(json!({ "hosts": ["img.example.com"] })),
        // Wider than the panel at 3×, so it is kept at 1920 px on the 3× display below.
        assets: BTreeMap::from([(COVER.to_owned(), png(2000, 1000))]),
    };
    let make = driver_with(
        &data,
        &engine,
        &clock,
        &timers,
        installed,
        Some(public.clone()),
    );
    let core = Core::start(
        make,
        Ports::all(host.clone()),
        timers,
        clock,
        Arc::new(CapturingLogger::new(Level::Debug)),
        64,
    );
    let at_3x = DISPLAYS.replace(r#""scale": 2"#, r#""scale": 3"#);
    core.send(from_wire(&at_3x)).unwrap();
    wait_until("onLoad", || {
        let jobs = engine.jobs();
        jobs.iter()
            .any(|j| matches!(j, FakeJob::Call(m, _) if m == "onLoad"))
            .then_some(())
    });

    // The package image is read and decoded off the actor; the remote one is fetched first.
    engine.send(Outbound::render(json!({ "revision": 1, "slots": {
        "expanded": { "type": "Stack", "props": {}, "children": [
            { "type": "Image", "props": { "src": COVER } },
            { "type": "Image", "props": { "src": PHOTO } },
        ] },
    }})));
    wait_until("the photo's fetch", || {
        (public.requests().first().map(|r| r.url.to_string()) == Some(PHOTO.to_owned()))
            .then_some(())
    });
    let photo = HttpResponse {
        status: 200,
        headers: Vec::new(),
        body: png(4, 5),
    };
    assert!(public.respond(0, Ok(photo)));
    let images = wait_until("both images", || {
        let images: Vec<(String, String, u32, u32)> = host
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                HostCall::Image { plugin, src, image } => {
                    Some((plugin, src, image.width, image.height))
                }
                _ => None,
            })
            .collect();
        (images.len() == 2).then_some(images)
    });
    let mut images = images;
    images.sort();
    assert_eq!(
        images,
        [
            (PLUGIN.to_owned(), COVER.to_owned(), 1920, 960),
            (PLUGIN.to_owned(), PHOTO.to_owned(), 4, 5),
        ]
    );

    // Disabling stops it; the presenter is told to forget its images.
    core.run(|driver: &mut Driver, timers| driver.disable(PLUGIN, timers).unwrap())
        .unwrap();
    wait_until("the forgotten images", || {
        let forget = HostCall::ForgetImages(PLUGIN.to_owned());
        host.calls().contains(&forget).then_some(())
    });
    core.shutdown();
    core.join();
}
