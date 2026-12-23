//! The framework end to end, as far as it is built: the actor with real files, the real clock and
//! timers, events decoded from wire JSON, and a recording host. Two launches share one data
//! directory, so a restart must keep settings and storage. The frames sent are written to
//! `tests/generated/frames.ts`, which `bun run check` type-checks against the generated protocol
//! types; `NOTCHO_REGENERATE=1 cargo test -p notcho-core --test end_to_end` rewrites it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use notcho_core::actor::{Core, Input, Logic, Mailbox, Ports};
use notcho_core::clock::{Clock, SystemClock};
use notcho_core::host::{HostCall, HostNotice, RecordingHost, Severity};
use notcho_core::kv::{FileKvStore, KvStore};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::settings::{FileSettingsRepo, SettingsRepo};
use notcho_protocol::event::{HostEvent, PointerKind};
use notcho_protocol::frame::{Animation, RenderFrame, Seq, StateFrame};
use notcho_protocol::geometry::Rect;
use notcho_protocol::state::NotchState;
use notcho_protocol::tree::{self, Mode, Slot};
use notcho_protocol::wire::{self, Envelope, Incoming};
use serde_json::json;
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
    let data = dir.path().join("Application Support").join("Notcho");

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
