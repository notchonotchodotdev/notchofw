//! One connection: reads envelopes, runs plugins on the core's [`Driver`] (state machines,
//! presentation, plugin manager) in the real sandbox, and writes back what it sends hosts.
//!
//! Everything arrives on one channel, in order: lines from the input (read on a thread of their
//! own), what each sandbox posts the core, settles and logs. What one sandbox posts keeps its
//! order, so a settle's answer comes after everything the plugin sent before it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::actor::{Input, Logic};
use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::driver::Driver;
use notcho_core::host::{HostCall, RecordingHost};
use notcho_core::installer::{Code, InstallError, Installer, MemoryPluginFiles, PluginFiles};
use notcho_core::kv::MemoryKvStore;
use notcho_core::lifecycle::{Job, Lifecycle, PluginEvent, Sent};
use notcho_core::log::{Level, Logger, Record};
use notcho_core::manager::{HostContext, Manager, SideLoadError};
use notcho_core::network::{Decoded, Decoder, InlineDecoder, Read};
use notcho_core::permissions::Permissions;
use notcho_core::presentation::Sequence;
use notcho_core::registry::Registry;
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::{Setting, SettingsService, UserSettings};
use notcho_core::settings::{MemorySettingsRepo, Settings, SettingsRepo};
use notcho_protocol::bridge::{
    Environment, FEATURES, HostApi, LayoutDirection, Platform, Preferences,
};
use notcho_protocol::event::{Appearance, HostEvent, SystemEvent};
use notcho_protocol::frame::{RenderFrame, Seq, Sequencer};
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::permission::Permission;
use notcho_protocol::state::PublicState;
use notcho_protocol::tree::Mode;
use notcho_protocol::wire::{
    DevLoad, Envelope, Hello, Incoming, MessageType, PROTOCOL_VERSIONS, PlatformSet, PluginError,
    PluginLoaded, PluginLog, WireError, host_event, negotiate, request_id, unserved,
};
use notcho_sandbox::{JobError, Outbound, ScriptEngine};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};

use crate::mocks::{FetchMock, FetchMocks, lock};
use crate::out::Out;
use crate::watch::Watch;

/// The host version plugins see, and which their manifest's `engines` must allow.
const HOST_VERSION: &str = "1.0.0";

/// The display plugins are told they are on: a 14" MacBook Pro.
fn default_display() -> DisplayInfo {
    serde_json::from_value(json!({
        "id": "built-in",
        "bounds": { "x": 0, "y": 0, "width": 1512, "height": 982 },
        "scale": 2,
        "notch": { "x": 662, "y": 0, "width": 188, "height": 32 },
        "menuBarHeight": 37,
        "isBuiltin": true,
    }))
    .expect("a valid display")
}

/// `test.setDisplays`: the displays, the main one first.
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

/// The core: a driver for the plugins the lifecycle runs. Nothing is installed in a test host,
/// so nothing prompts; settings start at their defaults.
fn core(
    lifecycle: Lifecycle,
    files: Arc<MemoryPluginFiles>,
    clock: Arc<VirtualClock>,
    logger: Arc<Kept>,
    timers: &dyn Scheduler,
) -> Driver {
    let mut permissions = Permissions::default();
    let registry = Arc::new(MemoryKvStore::default());
    let registry = Registry::load(registry, &*files, &*logger, &mut permissions)
        .expect("an empty registry loads");
    let nobody = Arc::new(RecordingHost::new());
    let installer = Installer::new(HOST_VERSION, nobody.clone(), files.clone());
    let context = HostContext {
        // Fixed, so tests are deterministic on every OS; `test.setPlatform` picks another (§17).
        platform: Platform::Macos,
        environment: Environment::Test,
        preferences: Preferences::default(),
        features: FEATURES.iter().map(ToString::to_string).collect(),
        state: PublicState::Compact,
        display: default_display(),
    };
    let manager = Manager::new(
        files,
        registry,
        installer,
        lifecycle,
        context,
        logger.clone(),
    );
    let settings = SettingsService::load(Arc::new(MemorySettingsRepo::default()), nobody);
    Driver::new(
        manager,
        permissions,
        settings,
        clock,
        logger,
        timers,
        Sequence::default(),
    )
}

/// What the session reacts to.
enum Received {
    /// A line of input, or why it isn't text.
    Line(Result<String, String>),
    End,
    /// What a sandbox posted the core.
    Plugin(PluginEvent),
    /// The next timer deadline of the sandbox with this serial, asked when it had been sent this
    /// much.
    Settled(u64, u64, Option<Duration>),
    /// A record the core or a plugin logged.
    Log(Option<String>, Level, String),
}

/// Sends what plugins log to the session.
struct Forward(Sender<Received>);

impl Logger for Forward {
    fn log(&self, record: &Record<'_>) {
        let plugin = record.plugin.map(str::to_owned);
        let message = record.message.to_owned();
        _ = self.0.send(Received::Log(plugin, record.level, message));
    }
}

/// Decodes images at once, counting each as sent to the sandboxes: its outcome is posted behind any
/// settle already asked, so the busy request settles again and is answered after it.
struct Decode(Arc<Watch>);

impl Decoder for Decode {
    fn decode(&self, read: Read, side: u32, done: Decoded) {
        self.0.touch();
        InlineDecoder.decode(read, side, done);
    }
}

/// Keeps what the core logs, on the session's thread, until the session sends it on.
#[derive(Default)]
struct Kept(Mutex<Vec<(Option<String>, Level, String)>>);

impl Logger for Kept {
    fn log(&self, record: &Record<'_>) {
        let plugin = record.plugin.map(str::to_owned);
        let message = record.message.to_owned();
        lock(&self.0).push((plugin, record.level, message));
    }
}

/// The request being worked on: its id and type, and the sandboxes it waits on to settle.
struct Request {
    id: String,
    kind: MessageType,
    waiting: BTreeSet<u64>,
    /// For `test.advanceTime`, the monotonic time it moves the clock to, a step at a time.
    until: Option<Duration>,
    /// For `dev.load`, the plugin loading: its load failing answers the request.
    loading: Option<String>,
}

pub struct Session<W, L> {
    out: Out<W>,
    log: L,
    driver: Driver,
    sandboxes: Arc<Watch>,
    files: Arc<MemoryPluginFiles>,
    clock: Arc<VirtualClock>,
    timers: ClockScheduler,
    /// Between `willSleep` and `didWake`: time passes, but no plugin runs (ADR 0004).
    asleep: bool,
    /// The first `fetch` no mock matched since a request was last answered makes the next
    /// answer an `unmatched-fetch` error instead, so the test fails.
    fetches: Arc<FetchMocks>,
    clipboard: Option<String>,
    /// What the core logs, sent on with what it asks of hosts.
    core_log: Arc<Kept>,
    /// Each sandbox's last settle, by serial: how much it had been sent, and its next timer
    /// deadline. One sent more since must settle again.
    settled: BTreeMap<u64, (u64, Option<Duration>)>,
    /// Numbers the frames the test gets, render and state frames alike.
    sequencer: Sequencer,
    inputs: Sender<Received>,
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
        // Sandboxes log on their own threads, so through the channel, in order with what they post.
        let console = Arc::new(Forward(inputs.clone()));
        let sandboxes = Arc::new(Watch::new(engine(console, clock.clone())));
        let fetches = Arc::new(FetchMocks::default());
        let files = Arc::new(MemoryPluginFiles::default());
        let timers = ClockScheduler::new(clock.clone());
        let core_log = Arc::new(Kept::default());
        let post = {
            let inputs = inputs.clone();
            Arc::new(move |event| _ = inputs.send(Received::Plugin(event)))
        };
        let lifecycle = Lifecycle::new(sandboxes.clone(), post, clock.clone(), core_log.clone())
            .with_network(fetches.clone(), fetches.clone())
            .with_decoder(Arc::new(Decode(sandboxes.clone())));
        let driver = core(
            lifecycle,
            files.clone(),
            clock.clone(),
            core_log.clone(),
            &timers,
        );
        let mut session = Self {
            out: Out(output),
            log,
            driver,
            sandboxes,
            files,
            clock,
            timers,
            asleep: false,
            fetches,
            clipboard: None,
            core_log,
            settled: BTreeMap::new(),
            sequencer: Sequencer::default(),
            inputs,
            busy: None,
            backlog: VecDeque::new(),
            ended: false,
        };
        session.serve(&received)
    }

    fn serve(&mut self, received: &Receiver<Received>) -> Result<(), WireError> {
        // Whenever no request is busy, the backlog has just been worked through.
        while !(self.ended && self.busy.is_none()) {
            match received.recv().expect("the session holds a sender") {
                Received::Line(line) => self.backlog.push_back(line),
                Received::End => self.ended = true,
                Received::Plugin(event) => self.plugin_event(event),
                Received::Settled(serial, sent, next) => self.settled(serial, sent, next),
                Received::Log(plugin, level, message) => self.logged(plugin, level, message),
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
        let parsed = line
            .as_deref()
            .map_err(|why| WireError::Malformed(why.to_owned()))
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
                let id = line.as_deref().ok().and_then(request_id);
                self.out.error(&error, id.as_deref());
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
                // The host's displays arrive, and with them the notch's first state frame.
                self.input(Input::Host(HostEvent::DisplaysChanged(vec![
                    default_display(),
                ])));
            }
            MessageType::DevLoad => self.load(id.expect("a request has an id"), payload)?,
            MessageType::HostEvent => self.host_event(id, payload)?,
            MessageType::Test(command) => {
                self.command(&command, &id.expect("a request has an id"), payload)?;
            }
            // Requests are worked on one at a time, so none is in flight to cancel.
            MessageType::Cancel => {}
            other => {
                if let Some(error) = unserved(&other, id.as_deref()) {
                    return Err(error);
                }
                self.note(&format!(
                    "ignored a `{}` message: a test host doesn't take it",
                    other.name()
                ));
            }
        }
        Ok(())
    }

    /// A `test.*` command, answered once the plugins have settled.
    fn command(&mut self, command: &str, id: &str, payload: Json) -> Result<(), WireError> {
        let mut until = None;
        match command {
            "advanceTime" => {
                let AdvanceTime { ms } = parse(payload)?;
                until = Some(self.clock.monotonic() + Duration::from_millis(ms));
            }
            "setDisplays" => {
                let SetDisplays { displays } = parse(payload)?;
                if displays.is_empty() {
                    let message = "`displays` needs at least one display".to_owned();
                    return Err(WireError::InvalidPayload(message));
                }
                self.input(Input::Host(HostEvent::DisplaysChanged(displays)));
            }
            "setSettings" => {
                let settings = user_settings(parse(payload)?)?;
                for setting in fields(settings) {
                    let calls = self.driver.set(setting, &self.timers);
                    self.perform(calls.expect("the settings were checked"));
                }
            }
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
                let changed = HostEvent::System(SystemEvent::ClockChanged);
                self.input(Input::Host(changed));
            }
            "mockFetch" => self.fetches.add(parse::<FetchMock>(payload)?),
            "setPlatform" => {
                let PlatformSet { platform } = parse(payload)?;
                self.driver.set_platform(platform);
            }
            "setPreferences" => {
                // What the test names changes; the rest stay as they are.
                let changes: serde_json::Map<String, Json> = parse(payload)?;
                let mut current = serde_json::to_value(self.driver.manager().preferences())
                    .expect("preferences are JSON");
                current
                    .as_object_mut()
                    .expect("preferences are an object")
                    .extend(changes);
                let preferences: Preferences = parse(current)?;
                let appearance = Appearance {
                    reduce_motion: preferences.reduce_motion,
                    increase_contrast: preferences.increase_contrast,
                    locale: preferences.languages.first().cloned().unwrap_or_default(),
                    right_to_left: preferences.layout_direction == LayoutDirection::Rtl,
                    languages: preferences.languages,
                    color_scheme: preferences.color_scheme,
                };
                self.input(Input::Host(HostEvent::AppearanceChanged(appearance)));
            }
            "setClipboard" => self.clipboard = parse::<SetClipboard>(payload)?.text,
            "setStorage" => {
                let SetStorage { plugin, values } = parse(payload)?;
                let store = self.files.store(&plugin);
                store
                    .flush(&values.into_iter().collect())
                    .expect("memory flushes");
            }
            "grant" => {
                let Grant {
                    plugin,
                    permissions,
                } = parse(payload)?;
                let calls = self.driver.grant(&plugin, permissions, &self.timers);
                self.perform(calls.expect("only installed plugins' grants are stored"));
            }
            _ => {
                let message = format!("the test host has no `test.{command}` command");
                self.out.failed("unknown-command", &message, id);
                return Ok(());
            }
        }
        let kind = MessageType::Test(command.to_owned());
        self.wait(id.to_owned(), kind, until, None);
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

    /// Works on request `id` until every plugin it reached has settled, then answers it; a
    /// `test.advanceTime` moves time on to `until` first, a step at a time.
    fn wait(
        &mut self,
        id: String,
        kind: MessageType,
        until: Option<Duration>,
        loading: Option<String>,
    ) {
        self.busy = Some(Request {
            id,
            kind,
            waiting: BTreeSet::new(),
            until,
            loading,
        });
        self.settle_reached();
    }

    /// Moves the clock on for the busy `test.advanceTime` to the next deadline, the core's or a
    /// plugin's, and lets what fell due run; answers it once the clock is there and all has
    /// settled. Asleep, time jumps: nothing runs until `didWake`.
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
            let running = self.running();
            let plugins = self
                .settled
                .values()
                .filter_map(|&(_, next)| next.filter(|_| running));
            let next = plugins
                .chain(self.timers.next_deadline())
                .fold(until, Duration::min);
            self.clock.advance(next - now);
            self.fire_timers();
            if running {
                // Time moved, so any plugin may have timers due now.
                self.settled.clear();
                return self.settle_reached();
            }
        }
    }

    /// Whether plugins run: there are some, and the Mac is awake.
    fn running(&self) -> bool {
        !self.asleep && !self.sandboxes.running().is_empty()
    }

    /// Settles, for the busy request, every sandbox started or sent something since it last
    /// settled; once there are none, the request goes on.
    fn settle_reached(&mut self) {
        let running = self.sandboxes.running();
        self.settled
            .retain(|serial, _| running.iter().any(|(s, ..)| s == serial));
        let reached: BTreeSet<u64> = running
            .iter()
            .filter(|(serial, _, sandbox)| {
                self.settled
                    .get(serial)
                    .is_none_or(|&(sent, _)| sent != sandbox.sent())
            })
            .map(|&(serial, ..)| serial)
            .collect();
        if reached.is_empty() {
            return self.finish();
        }
        let request = self.busy.as_mut().expect("a request is busy");
        request.waiting.clone_from(&reached);
        for (serial, _, sandbox) in running {
            if reached.contains(&serial) {
                let (inputs, sent) = (self.inputs.clone(), sandbox.sent());
                sandbox.next_deadline(Box::new(move |next| {
                    _ = inputs.send(Received::Settled(serial, sent, next));
                }));
            }
        }
    }

    /// A sandbox answered a settle. Once none the busy request waits on is left, the sandboxes
    /// reached meanwhile settle; one sent something since it was asked counts as reached, as does
    /// one with a timer due now, such as the SDK's batched render after a timer set state. An
    /// answer to an earlier request's settle is late: the request now busy asked its own.
    fn settled(&mut self, serial: u64, sent: u64, next: Option<Duration>) {
        let now = self.clock.monotonic();
        let busy = self.busy.as_mut();
        if !busy.is_some_and(|request| request.waiting.remove(&serial)) {
            return;
        }
        self.settled
            .extend(quiet(next, now).then_some((serial, (sent, next))));
        let request = self.busy.as_ref().expect("checked above");
        if request.waiting.is_empty() {
            self.settle_reached();
        }
    }

    fn finish(&mut self) {
        let request = self.busy.as_ref().expect("a request is busy");
        if request.until.is_some() {
            return self.step();
        }
        self.answer_busy();
    }

    fn answer_busy(&mut self) {
        let request = self.busy.take().expect("a request is busy");
        self.answer_request(&request.kind, &request.id);
    }

    /// Feeds the core's timers that fell due back to it.
    fn fire_timers(&mut self) {
        let mut calls = Vec::new();
        let (driver, timers) = (&mut self.driver, &self.timers);
        timers.fire_due(&mut |timer| calls.extend(driver.handle(Input::Timer(timer), timers)));
        self.perform(calls);
    }

    fn load(&mut self, id: String, payload: Json) -> Result<(), WireError> {
        let load: DevLoad = parse(payload)?;
        let assets = load.images().map_err(WireError::InvalidPayload)?;
        // The side-load checks the manifest, so it has an id once loaded.
        let plugin = load.manifest.get("id").and_then(Json::as_str);
        let plugin = plugin.unwrap_or_default().to_owned();
        let code = Code {
            manifest: Json::Object(load.manifest).to_string(),
            bundle: load.bundle,
            source_map: load.source_map,
        };
        let calls = match self.driver.side_load(code, assets, &self.timers) {
            Ok(calls) => calls,
            // Its images break the package rules: the payload's shape is fine, the load isn't.
            Err(e @ SideLoadError::Invalid(InstallError::Package(_))) => {
                self.out.failed("load-refused", &e.to_string(), &id);
                return Ok(());
            }
            Err(e) => return Err(WireError::InvalidPayload(e.to_string())),
        };
        self.perform(calls);
        self.wait(id, MessageType::DevLoad, None, Some(plugin));
        Ok(())
    }

    fn host_event(&mut self, id: Option<String>, payload: Json) -> Result<(), WireError> {
        // An event a newer protocol added is answered, and changes nothing.
        if let Some(event) = host_event(payload)? {
            if let HostEvent::System(system) = &event {
                match system {
                    SystemEvent::WillSleep => self.asleep = true,
                    SystemEvent::DidWake => self.asleep = false,
                    _ => {}
                }
            }
            self.input(Input::Host(event));
        }
        if let Some(id) = id {
            self.wait(id, MessageType::HostEvent, None, None);
        }
        Ok(())
    }

    /// What a sandbox posted: reported to the test as it arrives, then handled by the core.
    fn plugin_event(&mut self, event: PluginEvent) {
        let plugin = event.plugin.clone();
        let failed = match &event.sent {
            Sent::Loaded(Ok(())) => {
                let manifest = self.driver.manager().manifest(&plugin);
                let version = manifest
                    .expect("a plugin loads from its manifest")
                    .version();
                let version = version.to_string();
                let loaded = PluginLoaded {
                    plugin: plugin.clone(),
                    version,
                };
                self.out.send("plugin.loaded", None, loaded);
                None
            }
            Sent::Loaded(Err(error)) | Sent::Answered(Job::OnLoad, Err(error)) => {
                Some(error.clone())
            }
            Sent::Outbound(Outbound::Render { frame, .. }) => {
                self.render(&plugin, frame);
                None
            }
            // A call's answer, or a fetch's next exchange (a redirect's), may come back through the
            // channel after a settle; an exchange names no plugin, so every plugin settles again.
            Sent::Outbound(Outbound::Call { api, args, .. }) => {
                // Every alert asked for counts for `toHaveAlerted`, shown, queued or refused.
                if *api == HostApi::NotchExpand {
                    let duration = args.get("duration").cloned().unwrap_or_default();
                    let alert = json!({ "plugin": plugin, "duration": duration });
                    self.out.send("test.alert", None, alert);
                }
                self.sandboxes.touch();
                None
            }
            Sent::Fetched(..) => {
                self.sandboxes.touch();
                None
            }
            _ => None,
        };
        self.input(Input::Plugin(event));
        if let Some(error) = failed {
            self.load_failed(&plugin, &error);
        }
    }

    /// Sends the test a frame a running plugin rendered, as the core checks it: the test sees
    /// every slot, visible or not, at once. One the core refuses is its plugin error instead.
    fn render(&mut self, plugin: &str, frame: &Json) {
        if !self.sandboxes.runs(plugin) {
            return; // sent before its plugin failed
        }
        if let Ok((mut frame, _)) =
            RenderFrame::parse(Seq::new(0), plugin, &frame.to_string(), Mode::Dev)
        {
            frame.seq = self.sequencer.stamp();
            self.out.send("render.frame", None, frame);
        }
    }

    /// A plugin's load failed: the core reported it; it is unloaded, so its id can load again,
    /// and its load is answered with an error.
    fn load_failed(&mut self, plugin: &str, error: &JobError) {
        let loading = self.busy.as_ref().and_then(|r| r.loading.as_deref());
        if loading != Some(plugin) {
            return;
        }
        let calls = self.driver.unload(plugin, &self.timers);
        self.perform(calls.expect("the plugin loading was side-loaded"));
        let request = self.busy.take().expect("a load is busy");
        self.out
            .failed("load-failed", &error.to_string(), &request.id);
    }

    /// Hands the core an input and performs what it asks of hosts.
    fn input(&mut self, input: Input) {
        let calls = self.driver.handle(input, &self.timers);
        self.perform(calls);
    }

    /// Does what the core asks of hosts, as the test's host, after sending on what it logged.
    fn perform(&mut self, calls: Vec<HostCall>) {
        let records = std::mem::take(&mut *lock(&self.core_log.0));
        for (plugin, level, message) in records {
            self.logged(plugin, level, message);
        }
        for call in calls {
            match call {
                HostCall::ApplyState(mut frame) => {
                    frame.seq = self.sequencer.stamp();
                    self.out.send("state.frame", None, frame);
                }
                // The test got every frame as its plugin rendered it, and draws no images.
                HostCall::Render(_)
                | HostCall::Image { .. }
                | HostCall::ForgetImages(_)
                | HostCall::Exchange(_)
                | HostCall::Arbitration(_) => {}
                HostCall::ReadText(request_id) => {
                    let text = self.clipboard.clone();
                    self.input(Input::Host(HostEvent::ClipboardText { request_id, text }));
                }
                HostCall::WriteText(text) => {
                    let written = json!({ "text": text });
                    self.out.send("test.clipboard", None, written);
                    self.clipboard = Some(text);
                }
                HostCall::Notify(notice) => {
                    let error = PluginError {
                        // The notices a test host gets are its plugins' crashes and failures.
                        plugin: notice.plugin.unwrap_or_default(),
                        message: notice.message,
                    };
                    self.out.send("plugin.error", None, error);
                }
                // shortcut: a URL opened (or a prompt, which side-loads never ask) is only logged;
                // give tests a message for it when one needs to see it.
                other => self.note(&format!("{other:?}")),
            }
        }
    }

    /// A record about a plugin is its `plugin.log`; the rest go to the session's own log.
    fn logged(&mut self, plugin: Option<String>, level: Level, message: String) {
        match plugin {
            Some(plugin) => {
                let log = PluginLog {
                    plugin,
                    level,
                    message,
                };
                self.out.send("plugin.log", None, log);
            }
            None => self.note(&message),
        }
    }

    /// Writes a line to the session's own log.
    fn note(&mut self, line: &str) {
        _ = writeln!(self.log, "notcho-test-host: {line}");
    }
}

/// Reads `input` line by line on a thread of its own, then reports its end.
fn read_lines(input: impl BufRead + Send + 'static, inputs: Sender<Received>) {
    thread::Builder::new()
        .name("notcho-test-host-input".to_owned())
        .spawn(move || {
            for bytes in input.split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8(bytes).map_err(|e| e.to_string());
                _ = inputs.send(Received::Line(line));
            }
            _ = inputs.send(Received::End);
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

/// Each stored setting of `settings`, for the core to set one by one.
fn fields(settings: UserSettings) -> [Setting; 7] {
    [
        Setting::Display(settings.display),
        Setting::Hotkey(settings.hotkey),
        Setting::CompactWidth(settings.compact_width),
        Setting::HideInFullScreen(settings.hide_in_full_screen),
        Setting::HideFromSharing(settings.hide_from_sharing),
        Setting::PriorityOrder(settings.priority_order),
        Setting::Appearance(settings.appearance),
    ]
}

/// A sandbox has settled unless a timer of its is already due: its next pass will run that.
fn quiet(next: Option<Duration>, now: Duration) -> bool {
    next.is_none_or(|due| due > now)
}

fn parse<T: for<'de> Deserialize<'de>>(payload: Json) -> Result<T, WireError> {
    serde_json::from_value(payload).map_err(|e| WireError::InvalidPayload(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{HOST_VERSION, quiet};
    use std::time::Duration;

    // Whether a sandbox answers with a timer due now depends on thread timing, so the rule is
    // tested here rather than left to whichever case a run happens to hit.
    #[test]
    fn only_a_sandbox_with_no_timer_due_yet_has_settled() {
        let now = Duration::from_millis(10);
        assert!(quiet(None, now));
        assert!(quiet(Some(Duration::from_millis(11)), now));
        assert!(!quiet(Some(now), now));
        assert!(!quiet(Some(Duration::from_millis(9)), now));
    }

    /// ADR 0013: the test host checks `engines` against the app's version too, so a bump of the
    /// app's `MARKETING_VERSION` can't leave it behind.
    #[test]
    fn the_host_version_is_the_apps_marketing_version() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../hosts/macos/project.yml");
        let yml = std::fs::read_to_string(path).expect("the macOS host's project.yml");
        let versions: Vec<&str> = yml
            .lines()
            .filter_map(|line| line.trim().strip_prefix("MARKETING_VERSION:"))
            .map(|value| value.trim().trim_matches('"'))
            .collect();
        assert_eq!(versions, [HOST_VERSION]);
    }
}
