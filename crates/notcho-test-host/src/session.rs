//! One connection: reads envelopes, runs plugins in sandboxes, and writes back what they send.
//!
//! Everything arrives on one channel, in order: lines from the input (read on a thread of their
//! own), and each sandbox's load outcome, messages, logs and answers. Messages from one sandbox
//! keep its order, so a call's answer comes after everything the plugin sent before it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::geometry::{Frames, appearance, panel_size};
use notcho_core::host::{HostCall, RecordingHost};
use notcho_core::kv::{KvStore, MemoryKvStore};
use notcho_core::log::{Level, Logger, Record};
use notcho_core::network::{Caller, Exchange, Fetcher, HttpError, HttpResponse, Scope};
use notcho_core::permissions::Permissions;
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::{SettingsService, UserSettings};
use notcho_core::services::storage::Storage;
use notcho_core::settings::{MemorySettingsRepo, Settings, SettingsRepo};
use notcho_core::state::{Context, Event, Machine};
use notcho_protocol::bridge::{
    HostApi, HostError, HostErrorName, LoadInfo, Platform, PluginIdentity,
};
use notcho_protocol::component::HandlerId;
use notcho_protocol::event::{HostEvent, RequestId, SystemEvent, UiEvent};
use notcho_protocol::frame::{Animation, RenderFrame, Seq, Sequencer, StateFrame};
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::manifest::Manifest;
use notcho_protocol::permission::Permission;
use notcho_protocol::state::PublicState;
use notcho_protocol::tree::{Mode, Node, Slot};
use notcho_protocol::wire::{
    Envelope, Hello, Incoming, MessageType, PROTOCOL_VERSIONS, PluginError, PluginLoaded,
    PluginLog, WireError, host_event, negotiate,
};
use notcho_sandbox::{JobError, Load, Outbound, Sandbox, ScriptEngine};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::mocks::{FetchMock, FetchMocks, lock};
use crate::out::Out;

/// The host version plugins see. Load-time `engines` checks are the core's (T-808), not run here.
const HOST_VERSION: &str = "1.0.0";

/// A method no plugin defines: the sandbox answers it `null` after the jobs queued before it, and
/// after the timers that fell due before it ran, such as the SDK's batched render. The session
/// settles again while the plugin sent anything meanwhile.
// shortcut: a chain of two or more 0 ms timers that send nothing can outlast a settle (its two wakes
// cover one); ask the sandbox whether timers are due (NOT-236).
const SETTLE: &str = "__notchoTestHostSettle";

/// How far `test.advanceTime` moves the clock between settles while plugins run: their timers are
/// whole ms, so each fires at its own time, and what it arms counts from then.
// shortcut: settles every ms, as the session can't see plugins' deadlines; ask the sandbox for its
// next deadline (NOT-236) when long advances get slow.
const TICK: Duration = Duration::from_millis(1);

/// The display plugins are told they are on: a 14" MacBook Pro.
fn default_display() -> DisplayInfo {
    serde_json::from_value(serde_json::json!({
        "id": "built-in",
        "bounds": { "x": 0, "y": 0, "width": 1512, "height": 982 },
        "scale": 2,
        "notch": { "x": 662, "y": 0, "width": 188, "height": 32 },
        "menuBarHeight": 37,
        "isBuiltin": true,
    }))
    .expect("a valid display")
}

/// `dev.load`: a plugin's manifest (`notcho.json`) and its bundle.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DevLoad {
    manifest: Json,
    bundle: String,
    #[serde(default)]
    source_map: Option<String>,
}

/// `test.setDisplays`: the displays, the one plugins are on first.
#[derive(Deserialize)]
struct SetDisplays {
    displays: Vec<DisplayInfo>,
}

/// `test.advanceTime`: how long to let pass.
#[derive(Deserialize)]
struct AdvanceTime {
    ms: u64,
}

/// `test.setClock`: the wall time, in ms since 1970 as `Date` counts it.
#[derive(Deserialize)]
struct SetClock {
    wall: i64,
}

/// `test.setClipboard`: the text on the clipboard.
#[derive(Deserialize)]
struct SetClipboard {
    text: Option<String>,
}

/// `test.setStorage`: what a plugin's store holds when it loads.
#[derive(Deserialize)]
struct SetStorage {
    plugin: String,
    values: Map<String, Json>,
}

/// `test.grant`: what the user granted a plugin, replacing earlier grants.
#[derive(Deserialize)]
struct Grant {
    plugin: String,
    permissions: Vec<Permission>,
}

/// A sandbox job whose answer the session waits for.
#[derive(Debug)]
enum Job {
    OnLoad,
    /// A call whose effects a settle call sent right after it waits for.
    Call,
    /// A settle call, sent when the plugin had sent this many messages.
    Settle(u64),
}

/// What the session reacts to. Plugins are named by their load's generation.
enum Input {
    /// A line of input, or why it isn't text.
    Line(Result<String, String>),
    End,
    Loaded(u32, Result<(), JobError>),
    Sent(u32, Outbound),
    Answered(u32, Job, Result<Json, JobError>),
    Log(String, Level, String),
}

/// Sends what plugins log to the session as `plugin.log`.
struct Forward(Sender<Input>);

impl Logger for Forward {
    fn log(&self, record: &Record<'_>) {
        let plugin = record.plugin.unwrap_or_default().to_owned();
        _ = self
            .0
            .send(Input::Log(plugin, record.level, record.message.to_owned()));
    }
}

/// A loaded plugin.
struct Plugin {
    id: String,
    version: String,
    declared: Vec<Permission>,
    sandbox: Box<dyn Sandbox>,
    /// The last good tree of each slot it rendered.
    trees: BTreeMap<Slot, Option<Node>>,
    /// How many messages it has sent; a settle that saw more come in meanwhile goes again.
    sent: u64,
    /// Its store, when it declares `storage`.
    storage: Option<Storage>,
    /// Where its `fetch` may reach.
    network: Scope,
}

/// The request being worked on: its id and type, and the plugins it waits on to settle.
struct Request {
    id: String,
    kind: MessageType,
    waiting: BTreeSet<u32>,
    /// For `test.advanceTime`, the monotonic time it moves the clock to, a step at a time.
    until: Option<Duration>,
}

/// An exchange and its outcome.
type Answer = (Exchange, Result<HttpResponse, HttpError>);

pub struct Session<W, L> {
    out: Out<W>,
    log: L,
    inputs: Sender<Input>,
    engine: Box<dyn ScriptEngine>,
    clock: Arc<VirtualClock>,
    display: DisplayInfo,
    permissions: Permissions,
    settings: UserSettings,
    /// Between `willSleep` and `didWake`: time passes, but no plugin runs (ADR 0004).
    asleep: bool,
    /// The first `fetch` no mock matched since a request was last answered makes the next
    /// answer an `unmatched-fetch` error instead, so the test fails.
    fetches: Arc<FetchMocks>,
    fetcher: Fetcher<RequestId>,
    /// The exchanges the mocks answered, for the fetcher, which may send more as it takes them.
    exchanges: Arc<Mutex<VecDeque<Answer>>>,
    clipboard: Option<String>,
    /// What each plugin's store holds when it loads, by plugin id.
    stores: BTreeMap<String, Map<String, Json>>,
    /// Stores flush to memory no test reads, so their flush timers are armed here and never fire.
    flushes: ClockScheduler,
    // shortcut: one notch, on the first display; the core's `Notches` (one per display) with NOT-230.
    machine: Machine,
    timers: ClockScheduler,
    plugins: BTreeMap<u32, Plugin>,
    generation: u32,
    sequencer: Sequencer,
    busy: Option<Request>,
    /// Lines read while a request was being worked on.
    backlog: VecDeque<Result<String, String>>,
    ended: bool,
}

impl<W: Write, L: Write> Session<W, L> {
    pub fn run(
        input: impl BufRead + Send + 'static,
        output: W,
        log: L,
        clock: Arc<VirtualClock>,
        engine: impl FnOnce(Arc<dyn Logger>, Arc<dyn Clock>) -> Box<dyn ScriptEngine>,
    ) -> Result<(), WireError> {
        let (inputs, received) = mpsc::channel();
        read_lines(input, inputs.clone());
        let fetches = Arc::new(FetchMocks::default());
        let exchanges = Arc::new(Mutex::new(VecDeque::new()));
        let answers = exchanges.clone();
        let fetcher = Fetcher::new(
            fetches.clone(),
            fetches.clone(),
            clock.clone(),
            Arc::new(move |exchange, result| {
                lock(&answers).push_back((exchange, result));
            }),
        );
        let mut session = Self {
            out: Out(output),
            log,
            engine: engine(Arc::new(Forward(inputs.clone())), clock.clone()),
            inputs,
            machine: Machine::default(),
            timers: ClockScheduler::new(clock.clone()),
            flushes: ClockScheduler::new(clock.clone()),
            clock,
            display: default_display(),
            permissions: Permissions::default(),
            settings: UserSettings::default(),
            asleep: false,
            fetches,
            fetcher,
            exchanges,
            clipboard: None,
            stores: BTreeMap::new(),
            plugins: BTreeMap::new(),
            generation: 0,
            sequencer: Sequencer::default(),
            busy: None,
            backlog: VecDeque::new(),
            ended: false,
        };
        session.serve(&received)
    }

    fn serve(&mut self, received: &Receiver<Input>) -> Result<(), WireError> {
        // Whenever no request is busy, the backlog has just been worked through.
        while !(self.ended && self.busy.is_none()) {
            match received.recv().expect("the session holds a sender") {
                Input::Line(line) => self.backlog.push_back(line),
                Input::End => self.ended = true,
                Input::Loaded(plugin, outcome) => self.loaded(plugin, outcome),
                Input::Sent(plugin, message) => self.sent(plugin, message),
                Input::Answered(plugin, job, outcome) => self.answered(plugin, job, outcome),
                Input::Log(plugin, level, message) => self.plugin_log(plugin, level, message),
            }
            while self.busy.is_none()
                && let Some(line) = self.backlog.pop_front()
            {
                self.line(line)?;
            }
        }
        Ok(())
    }

    /// Handles one line; an error that closes the connection is sent, then returned.
    fn line(&mut self, line: Result<String, String>) -> Result<(), WireError> {
        let parsed =
            line.map_err(WireError::Malformed)
                .and_then(|line| match line.trim_end_matches('\r') {
                    "" => Ok(None),
                    text => Envelope::parse(text).map(Some),
                });
        let envelope = match parsed {
            Ok(Some(Incoming::Message(envelope))) => envelope,
            Ok(Some(Incoming::Ignored(kind))) => {
                self.note(&format!("ignored a `{kind}` message: unknown type"));
                return Ok(());
            }
            Ok(None) => return Ok(()),
            Err(error) => {
                self.out.error(&error, None);
                return if error.closes_connection() {
                    Err(error)
                } else {
                    Ok(())
                };
            }
        };
        let id = envelope.id.clone();
        match self.message(envelope) {
            Err(error) if error.closes_connection() => {
                self.out.error(&error, id.as_deref());
                Err(error)
            }
            Err(error) => {
                self.out.error(&error, id.as_deref());
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }

    fn message(&mut self, envelope: Envelope) -> Result<(), WireError> {
        let Envelope {
            id, kind, payload, ..
        } = envelope;
        match kind {
            MessageType::Hello => {
                let hello: Hello = parse(payload)?;
                negotiate(PROTOCOL_VERSIONS, &hello.versions)?;
                let versions = PROTOCOL_VERSIONS.to_vec();
                self.out.send("hello", id.as_deref(), Hello { versions });
            }
            MessageType::DevLoad => self.load(id.expect("a request has an id"), payload)?,
            MessageType::HostEvent => self.host_event(id, payload)?,
            MessageType::Test(command) => {
                self.command(&command, &id.expect("a request has an id"), payload)?;
            }
            // Requests are worked on one at a time, so none is in flight to cancel.
            MessageType::Cancel => {}
            other => {
                return Err(WireError::InvalidPayload(format!(
                    "a test host doesn't take `{}` messages",
                    other.name()
                )));
            }
        }
        Ok(())
    }

    /// A `test.*` command, answered once the plugins it reached have settled.
    fn command(&mut self, command: &str, id: &str, payload: Json) -> Result<(), WireError> {
        let kind = MessageType::Test(command.to_owned());
        match command {
            "advanceTime" => {
                let AdvanceTime { ms } = parse(payload)?;
                let until = self.clock.monotonic() + Duration::from_millis(ms);
                self.busy = Some(Request {
                    id: id.to_owned(),
                    kind,
                    waiting: BTreeSet::new(),
                    until: Some(until),
                });
                self.step();
                return Ok(());
            }
            "setDisplays" => {
                let SetDisplays { displays } = parse(payload)?;
                self.display = displays.into_iter().next().ok_or_else(|| {
                    WireError::InvalidPayload("`displays` needs at least one display".into())
                })?;
                let display = serde_json::to_value(&self.display).expect("a display is JSON");
                for &generation in self.plugins.keys() {
                    self.call(generation, "onDisplayChange", vec![display.clone()]);
                }
                let reached = self.plugins.keys().copied().collect();
                self.wait(id.to_owned(), kind, reached);
                return Ok(());
            }
            "setSettings" => self.settings = user_settings(parse(payload)?)?,
            "setClock" => {
                let SetClock { wall } = parse(payload)?;
                let from_1970 = Duration::from_millis(wall.unsigned_abs());
                let wall = if wall < 0 {
                    UNIX_EPOCH - from_1970
                } else {
                    UNIX_EPOCH + from_1970
                };
                self.clock.set_wall(wall);
                // As when the user or NTP sets the clock: the state machine hears of it.
                self.notch(&Event::System(SystemEvent::ClockChanged));
            }
            "mockFetch" => self.fetches.add(parse::<FetchMock>(payload)?),
            "setClipboard" => self.clipboard = parse::<SetClipboard>(payload)?.text,
            "setStorage" => {
                let SetStorage { plugin, values } = parse(payload)?;
                self.stores.insert(plugin, values);
            }
            "grant" => {
                let Grant {
                    plugin,
                    permissions,
                } = parse(payload)?;
                self.permissions.set_grants(&plugin, permissions);
            }
            _ => {
                let message = format!("the test host has no `test.{command}` command");
                self.out.failed("unknown-command", &message, id);
                return Ok(());
            }
        }
        self.answer_request(&kind, id);
        Ok(())
    }

    /// Answers request `id`; with an `unmatched-fetch` error if a fetch went unmatched since the
    /// last answer.
    fn answer_request(&mut self, kind: &MessageType, id: &str) {
        match self.fetches.take_unmatched() {
            Some(message) => self.out.failed("unmatched-fetch", &message, id),
            None => self.out.send(&kind.name(), Some(id), Json::Null),
        }
    }

    /// Answers the request once every plugin in `reached` has settled; at once if there are none.
    fn wait(&mut self, id: String, kind: MessageType, reached: Vec<u32>) {
        if reached.is_empty() {
            return self.answer_request(&kind, &id);
        }
        self.busy = Some(Request {
            id,
            kind,
            waiting: reached.iter().copied().collect(),
            until: None,
        });
        for plugin in reached {
            self.settle(plugin);
        }
    }

    /// Moves the clock on for the busy `test.advanceTime`, to the next instant something may fall
    /// due, and lets what fell due run; answers it once the clock is there and all has settled.
    /// Asleep, time jumps: nothing runs until `didWake`.
    fn step(&mut self) {
        let until = self
            .busy
            .as_ref()
            .and_then(|request| request.until)
            .expect("advancing time is busy");
        loop {
            let now = self.clock.monotonic();
            if now >= until {
                return self.answer_busy();
            }
            // Asleep, the machine's timers are stopped and no plugin runs.
            let running = !self.asleep && !self.plugins.is_empty();
            let tick = if running {
                (now + TICK).min(until)
            } else {
                until
            };
            let next = self
                .timers
                .next_deadline()
                .map_or(tick, |due| due.min(tick));
            self.clock.advance(next - now);
            self.fire_timers();
            if running {
                break;
            }
        }
        let request = self.busy.as_mut().expect("checked above");
        request.waiting = self.plugins.keys().copied().collect();
        for &plugin in self.plugins.keys() {
            self.settle(plugin);
        }
    }

    /// Feeds the state machine's timers that fell due back to it.
    fn fire_timers(&mut self) {
        let mut due = Vec::new();
        self.timers.fire_due(&mut |id| due.push(id));
        for id in due {
            self.transition(|machine, context, timers| machine.fire(id, context, timers));
        }
    }

    fn load(&mut self, id: String, payload: Json) -> Result<(), WireError> {
        let load: DevLoad = parse(payload)?;
        let (manifest, _) = Manifest::parse(&load.manifest.to_string())
            .map_err(|e| WireError::InvalidPayload(format!("manifest: {e}")))?;
        if self.plugins.values().any(|p| p.id == manifest.id()) {
            return Err(WireError::InvalidPayload(format!(
                "`{}` is loaded already",
                manifest.id()
            )));
        }
        // Each load has its own generation, so handler ids never repeat across plugins or loads.
        self.generation += 1;
        let generation = self.generation;
        let inputs = self.inputs.clone();
        let outbox = self.inputs.clone();
        let sandbox = self.engine.start(
            Load {
                plugin: manifest.id().to_owned(),
                bundle: load.bundle,
                declared: manifest.permissions().to_vec(),
                source_map: load.source_map,
            },
            Box::new(move |outcome| _ = inputs.send(Input::Loaded(generation, outcome))),
            Box::new(move |message| _ = outbox.send(Input::Sent(generation, message))),
        );
        let storage = manifest
            .permissions()
            .contains(&Permission::Storage)
            .then(|| self.store(manifest.id()));
        let info = LoadInfo {
            plugin: PluginIdentity {
                id: manifest.id().to_owned(),
                version: manifest.version().to_string(),
            },
            host_version: HOST_VERSION.to_owned(),
            platform: Platform::Test,
            features: Vec::new(),
            generation,
            storage: storage.as_ref().map(Storage::snapshot),
            state: PublicState::Compact,
            display: self.display.clone(),
        };
        sandbox.on_load(&info, self.answer(generation, Job::OnLoad));
        self.plugins.insert(
            generation,
            Plugin {
                id: info.plugin.id,
                version: info.plugin.version,
                declared: manifest.permissions().to_vec(),
                sandbox,
                trees: BTreeMap::new(),
                sent: 0,
                storage,
                // Test-host plugins are side-loaded in developer mode, so they may reach localhost.
                network: Scope {
                    hosts: manifest.network_hosts().to_vec(),
                    developer: true,
                },
            },
        );
        self.busy = Some(Request {
            id,
            kind: MessageType::DevLoad,
            waiting: BTreeSet::from([generation]),
            until: None,
        });
        Ok(())
    }

    fn host_event(&mut self, id: Option<String>, payload: Json) -> Result<(), WireError> {
        let reached = match host_event(payload)? {
            Some(HostEvent::UiEvent(event)) => self.dispatch(event).into_iter().collect(),
            Some(HostEvent::Pointer(pointer)) => self.notch(&Event::Pointer(pointer.kind)),
            Some(HostEvent::Key(key)) => self.notch(&Event::Key(key.key)),
            Some(HostEvent::Hotkey { .. }) => self.notch(&Event::Hotkey),
            Some(HostEvent::Focus(focused)) => self.notch(&Event::Focus(focused)),
            Some(HostEvent::System(system)) => self.system(system),
            // shortcut: displays come as `test.setDisplays`; appearance (Reduce Motion) with NOT-230,
            // replies with the mocks (T-1005).
            _ => Vec::new(),
        };
        if let Some(id) = id {
            self.wait(id, MessageType::HostEvent, reached);
        }
        Ok(())
    }

    /// A system event: through the state machine, and on wake every plugin runs the timers that
    /// fell due while asleep (ADR 0004).
    fn system(&mut self, event: SystemEvent) -> Vec<u32> {
        let woke = event == SystemEvent::DidWake;
        if event == SystemEvent::WillSleep {
            self.asleep = true;
        } else if woke {
            self.asleep = false;
        }
        let reached = self.notch(&Event::System(event));
        if woke {
            return self.plugins.keys().copied().collect();
        }
        reached
    }

    /// Runs `event` through the state machine. A new state is sent to hosts, and a new public
    /// state to every plugin, with `onExpand` or `onCollapse` for the visible page. Returns the
    /// plugins told.
    fn notch(&mut self, event: &Event) -> Vec<u32> {
        self.transition(|machine, context, timers| machine.handle(event, context, timers))
    }

    /// Runs one step of the state machine, as [`Self::notch`] describes.
    fn transition(
        &mut self,
        run: impl FnOnce(&mut Machine, &Context, &ClockScheduler) -> Option<Animation>,
    ) -> Vec<u32> {
        // shortcut: the visible page is the first plugin with an expanded tree, until the core's
        // presentation manager (T-1007's routing and pages) runs here.
        let page = self
            .plugins
            .iter()
            .find(|(_, p)| p.trees.get(&Slot::Expanded).is_some_and(Option::is_some))
            .map(|(&generation, _)| generation);
        // No `visible_plugin`: it only gates `notch.collapse()`, which host calls can't reach yet.
        let context = Context {
            has_pages: page.is_some(),
            display: Some(self.display.id()),
            hide_in_full_screen: self.settings.hide_in_full_screen,
            ..Context::default()
        };
        let before = self.machine.notch().state.public();
        let Some(animation) = run(&mut self.machine, &context, &self.timers) else {
            return Vec::new();
        };
        let state = self.machine.notch().state;
        // shortcut: the default look and panel size; plugin and user appearance come with NOT-230.
        let panel = panel_size(None);
        let look = appearance(&Default::default(), &Default::default(), panel.height());
        let frames = Frames::new(&self.display, None, panel, &look);
        let frame = StateFrame {
            seq: self.sequencer.stamp(),
            state,
            display: self.display.id().clone(),
            frame: frames.of(state),
            animation,
            appearance: look,
        };
        self.out.send("state.frame", None, frame);
        let after = state.public();
        if after == before {
            return Vec::new();
        }
        let public = serde_json::to_value(after).expect("a state is JSON");
        for &generation in self.plugins.keys() {
            self.call(generation, "onStateChange", vec![public.clone()]);
        }
        if let Some(generation) = page {
            if after == PublicState::Expanded {
                self.call(generation, "onExpand", Vec::new());
            } else if before == PublicState::Expanded {
                self.call(generation, "onCollapse", Vec::new());
            }
        }
        self.plugins.keys().copied().collect()
    }

    fn call(&self, generation: u32, method: &str, args: Vec<Json>) {
        let job = self.answer(generation, Job::Call);
        self.plugins[&generation]
            .sandbox
            .call(method.to_owned(), args, job);
    }

    /// Sends `event` to the plugin that rendered its handler; returns that plugin.
    fn dispatch(&mut self, event: UiEvent) -> Option<u32> {
        let found = self.plugins.iter().find(|(_, plugin)| {
            plugin
                .trees
                .values()
                .flatten()
                .any(|tree| has_handler(tree, &event.handler))
        });
        let Some((&generation, plugin)) = found else {
            self.note(&format!(
                "no plugin rendered handler `{}`",
                event.handler.as_str()
            ));
            return None;
        };
        // A handler running is a user gesture (spec §10.3).
        self.permissions
            .user_gesture(&plugin.id, self.clock.monotonic());
        let event = serde_json::to_value(&event).expect("a UI event is JSON");
        self.call(generation, "dispatch", vec![event]);
        Some(generation)
    }

    fn loaded(&mut self, generation: u32, outcome: Result<(), JobError>) {
        match outcome {
            Ok(()) => {
                let plugin = &self.plugins[&generation];
                let loaded = PluginLoaded {
                    plugin: plugin.id.clone(),
                    version: plugin.version.clone(),
                };
                self.out.send("plugin.loaded", None, loaded);
            }
            Err(error) => self.load_failed(generation, &error),
        }
    }

    fn sent(&mut self, generation: u32, message: Outbound) {
        let Some(plugin) = self.plugins.get_mut(&generation) else {
            return; // from a plugin whose load failed
        };
        plugin.sent += 1;
        match message {
            Outbound::Render(frame) => self.render(generation, &frame),
            Outbound::Call {
                id,
                api: api @ (HostApi::Fetch | HostApi::FetchAbort),
                args,
            } => self.fetch(generation, id, api, args),
            Outbound::Call { id, api, args } => {
                let now = self.clock.monotonic();
                let outcome = self
                    .permissions
                    .check(&plugin.id, &plugin.declared, api, now)
                    .and_then(|()| self.host_call(generation, api, args));
                self.plugins[&generation].sandbox.reply(id, outcome);
            }
            Outbound::Failed(error) => self.plugin_error(generation, &error),
        }
    }

    /// Answers a host call that passed the permission check, from the mocks and the plugin's store.
    fn host_call(&mut self, generation: u32, api: HostApi, args: Json) -> Result<Json, HostError> {
        // The check passed, so a plugin calling storage APIs declared `storage` and has a store.
        let storage = self
            .plugins
            .get_mut(&generation)
            .and_then(|p| p.storage.as_mut());
        match api {
            HostApi::StorageSet => {
                let store = storage.expect("storage is declared");
                store.set(call_args(args)?, &self.flushes)
            }
            HostApi::StorageDelete => {
                let store = storage.expect("storage is declared");
                store.delete(&call_args::<String>(args)?, &self.flushes)
            }
            HostApi::ClipboardReadText => {
                return Ok(Json::from(self.clipboard.clone().unwrap_or_default()));
            }
            HostApi::ClipboardWriteText => {
                let text: String = call_args(args)?;
                self.out
                    .send("test.clipboard", None, serde_json::json!({ "text": text }));
                self.clipboard = Some(text);
                Ok(())
            }
            // shortcut: the notch APIs and openUrl are refused until the core's services run here (NOT-230).
            _ => Err(type_error(format!(
                "{} is not available in the test host yet",
                api.name()
            ))),
        }
        .map(|()| Json::Null)
    }

    /// Serves `fetch` and `fetch.abort` as the core does: the fetcher checks the call and sends
    /// its exchanges to the mocks, which answer at once, so the call is answered before the next
    /// message from the plugin.
    fn fetch(&mut self, generation: u32, id: RequestId, api: HostApi, args: Json) {
        let plugin = &self.plugins[&generation];
        let outcome = if api == HostApi::FetchAbort {
            // `fetch.abort`'s argument is the id of the `fetch` call to stop.
            call_args::<RequestId>(args).map(|fetch| {
                self.fetcher.abort(&plugin.id, &fetch);
                Json::Null
            })
        } else {
            let caller = Caller {
                plugin: &plugin.id,
                declared: &plugin.declared,
                scope: &plugin.network,
            };
            match call_args(args)
                .and_then(|request| self.fetcher.fetch(&caller, &self.permissions, id, request))
            {
                Ok(()) => return self.take_exchanges(),
                Err(error) => Err(error),
            }
        };
        plugin.sandbox.reply(id, outcome);
    }

    /// Hands the mocks' answers to the fetcher; each fetch that finished answers its call.
    fn take_exchanges(&mut self) {
        loop {
            // Popped on its own line, so the lock is free while the fetcher sends redirects.
            let next = lock(&self.exchanges).pop_front();
            let Some((exchange, result)) = next else {
                return;
            };
            if let Some(finished) = self.fetcher.on_response(exchange, result) {
                let plugin = self
                    .plugins
                    .values()
                    .find(|p| p.id == finished.plugin)
                    .expect("fetches finish while their plugin's call is served");
                let reply = finished
                    .result
                    .map(|r| serde_json::to_value(r).expect("JSON"));
                plugin.sandbox.reply(finished.tag, reply);
            }
        }
    }

    /// The store `plugin` loads with: what the test set, else empty.
    fn store(&self, plugin: &str) -> Storage {
        let kv = MemoryKvStore::default();
        let seed = self.stores.get(plugin).cloned().unwrap_or_default();
        kv.flush(&seed.into_iter().collect())
            .expect("memory flushes");
        Storage::load(plugin, Arc::new(kv), Arc::new(Forward(self.inputs.clone())))
            .expect("memory loads")
    }

    /// Validates a frame as the core does and forwards it; an invalid one is a plugin error.
    fn render(&mut self, generation: u32, frame: &Json) {
        let plugin = self
            .plugins
            .get_mut(&generation)
            .expect("checked by caller");
        match RenderFrame::parse(Seq::new(0), &plugin.id, &frame.to_string(), Mode::Dev) {
            Ok((mut frame, warnings)) => {
                frame.seq = self.sequencer.stamp();
                plugin.trees.extend(frame.slots.clone());
                let id = plugin.id.clone();
                for warning in warnings {
                    self.plugin_log(id.clone(), Level::Warn, warning);
                }
                self.out.send("render.frame", None, frame);
            }
            Err(error) => {
                let error = PluginError {
                    plugin: plugin.id.clone(),
                    message: error.to_string(),
                };
                self.out.send("plugin.error", None, error);
            }
        }
    }

    fn answered(&mut self, generation: u32, job: Job, outcome: Result<Json, JobError>) {
        if !self.plugins.contains_key(&generation) {
            return; // the onLoad of a plugin whose bundle failed, answered as crashed
        }
        match (job, outcome) {
            (Job::OnLoad, Err(error)) => self.load_failed(generation, &error),
            (Job::OnLoad, Ok(_)) => self.settle(generation),
            (Job::Settle(sent), Ok(_)) if self.plugins[&generation].sent != sent => {
                self.settle(generation);
            }
            // The settle call sent after it answers the request.
            (Job::Call, Ok(_)) => {}
            (Job::Call, Err(error)) => self.plugin_error(generation, &error),
            (Job::Settle(_), Err(error)) => {
                self.plugin_error(generation, &error);
                self.finish(generation);
            }
            (Job::Settle(_), Ok(_)) => self.finish(generation),
        }
    }

    /// Waits for the plugin to settle, for the busy request. Only requests send settle calls, one
    /// at a time per plugin, so their answers always belong to the busy request.
    fn settle(&self, generation: u32) {
        let plugin = &self.plugins[&generation];
        let job = Job::Settle(plugin.sent);
        // A sandbox waiting for a message checked its timers before the clock last moved: the
        // first wake runs those due now, the second what they armed for 0 ms, such as the SDK's
        // batched render after a timer set state.
        plugin.sandbox.wake();
        plugin.sandbox.wake();
        plugin
            .sandbox
            .call(SETTLE.to_owned(), Vec::new(), self.answer(generation, job));
    }

    /// `generation` has settled: once nothing else the busy request waits on is left, it is
    /// answered, or time advances another step.
    fn finish(&mut self, generation: u32) {
        let request = self
            .busy
            .as_mut()
            .expect("a settle answers the busy request");
        request.waiting.remove(&generation);
        if !request.waiting.is_empty() {
            return;
        }
        if request.until.is_some() {
            return self.step();
        }
        self.answer_busy();
    }

    fn answer_busy(&mut self) {
        let request = self.busy.take().expect("a request is busy");
        self.answer_request(&request.kind, &request.id);
    }

    /// The plugin's load failed: it is reported, dropped, and the load answered with an error.
    fn load_failed(&mut self, generation: u32, error: &JobError) {
        self.plugin_error(generation, error);
        self.plugins.remove(&generation);
        // Loads are requests, worked on one at a time, so the busy request is this load.
        let request = self.busy.take().expect("a load is busy");
        self.out
            .failed("load-failed", &describe(error), &request.id);
    }

    fn plugin_error(&mut self, generation: u32, error: &JobError) {
        let error = PluginError {
            plugin: self.plugins[&generation].id.clone(),
            message: describe(error),
        };
        self.out.send("plugin.error", None, error);
    }

    fn plugin_log(&mut self, plugin: String, level: Level, message: String) {
        let log = PluginLog {
            plugin,
            level,
            message,
        };
        self.out.send("plugin.log", None, log);
    }

    fn answer(&self, generation: u32, job: Job) -> notcho_sandbox::Answered {
        let inputs = self.inputs.clone();
        Box::new(move |outcome| _ = inputs.send(Input::Answered(generation, job, outcome)))
    }

    /// Writes a line to the session's own log.
    fn note(&mut self, line: &str) {
        _ = writeln!(self.log, "notcho-test-host: {line}");
    }
}

/// Reads `input` line by line on a thread of its own, then reports its end.
fn read_lines(input: impl BufRead + Send + 'static, inputs: Sender<Input>) {
    thread::Builder::new()
        .name("notcho-test-host-input".to_owned())
        .spawn(move || {
            for bytes in input.split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8(bytes).map_err(|e| e.to_string());
                _ = inputs.send(Input::Line(line));
            }
            _ = inputs.send(Input::End);
        })
        .expect("the OS starts the input thread");
}

/// The user's settings from a settings document, checked as the settings service checks a file;
/// a field the service would warn about and reset is refused.
fn user_settings(document: Settings) -> Result<UserSettings, WireError> {
    let repo = MemorySettingsRepo::default();
    repo.save(&document).expect("memory saves");
    let notices = Arc::new(RecordingHost::new());
    let service = SettingsService::load(Arc::new(repo), notices.clone());
    if let Some(HostCall::Notify(notice)) = notices.calls().first() {
        return Err(WireError::InvalidPayload(notice.message.clone()));
    }
    Ok(service.current().clone())
}

fn type_error(message: String) -> HostError {
    HostError {
        name: HostErrorName::TypeError,
        message,
    }
}

/// A host call's arguments as `T`; anything else is a `TypeError`, as in the core.
fn call_args<T: for<'de> Deserialize<'de>>(args: Json) -> Result<T, HostError> {
    serde_json::from_value(args).map_err(|e| type_error(e.to_string()))
}

fn parse<T: for<'de> Deserialize<'de>>(payload: Json) -> Result<T, WireError> {
    serde_json::from_value(payload).map_err(|e| WireError::InvalidPayload(e.to_string()))
}

fn has_handler(node: &Node, handler: &HandlerId) -> bool {
    node.handlers.values().any(|h| h == handler)
        || node
            .children
            .iter()
            .any(|child| has_handler(child, handler))
}

/// A job error as a plugin error's message.
fn describe(error: &JobError) -> String {
    match error {
        JobError::Threw(exception) => exception.clone(),
        JobError::NoDefaultExport => "the bundle has no default export".to_owned(),
        JobError::NotAPluginDefinition => {
            "the bundle's default export isn't a plugin definition".to_owned()
        }
        JobError::Unsettled => "the bundle's top-level await never settled".to_owned(),
        JobError::Interrupted => "a job ran over its 50 ms of CPU time and was stopped".to_owned(),
        JobError::OutOfMemory => "the plugin ran out of memory (64 MB) and stopped".to_owned(),
        JobError::Panicked => "the sandbox crashed (a bug in Notcho)".to_owned(),
        JobError::Crashed => "the sandbox has stopped".to_owned(),
    }
}
