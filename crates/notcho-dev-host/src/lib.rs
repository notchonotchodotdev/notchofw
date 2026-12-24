//! notcho-dev-host — what `notcho dev` runs (spec §16, §18): the real core and sandbox behind the
//! simulator's devserver. The CLI sends `dev.load` envelopes (§14.2), one per line on stdin, each
//! side-loading a plugin with every permission its manifest declares granted (the simulator may
//! auto-grant, §13.4), or hot-reloading it when its id is loaded already. Each is answered on
//! stdout with a `dev.load` of the same id, or an `error` naming it. Logs go to stderr.

pub mod mirror;

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use notcho_core::actor::{Core, Input, Logic, Mailbox, Ports};
use notcho_core::clock::{Clock, SystemClock};
use notcho_core::driver::Driver;
use notcho_core::host::HostCall;
use notcho_core::installer::{Code, Installer, MemoryPluginFiles};
use notcho_core::kv::MemoryKvStore;
use notcho_core::lifecycle::{Lifecycle, PluginEvent, Sent};
use notcho_core::log::{Level, Logger, Record};
use notcho_core::manager::{HostContext, Manager, SideLoadError};
use notcho_core::network::HttpClient;
use notcho_core::permissions::Permissions;
use notcho_core::presentation::Sequence;
use notcho_core::registry::Registry;
use notcho_core::sandbox::ScriptEngine;
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::SettingsService;
use notcho_core::settings::MemorySettingsRepo;
use notcho_devserver::gate::random_token;
use notcho_devserver::inbound::Inbound;
use notcho_devserver::server::{Config, DevServer};
use notcho_protocol::bridge::Platform;
use notcho_protocol::event::HostEvent;
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::manifest::Manifest;
use notcho_protocol::state::PublicState;
use notcho_protocol::wire::{Envelope, Incoming, MessageType, PROTOCOL_VERSIONS, WireError};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::mirror::Mirror;

/// The host version plugins see, as in the test host. `engines` ranges are checked against it.
const HOST_VERSION: &str = "1.0.0";
/// How often the current picture is sent again, for a tab that has just connected.
// shortcut: a new tab waits up to this long for its picture; replay on attach instead once the
// devserver tells its host when a tab attaches (NOT-110 gap review).
const REPLAY_EVERY: Duration = Duration::from_secs(1);
/// The core's inbox capacity.
const INBOX: usize = 256;

/// Where answers go: one line each, without the newline.
pub type Answers = Arc<dyn Fn(String) + Send + Sync>;

/// The environment variable that carries the token: on the command line, other users of the
/// machine could read it from the process list.
pub const TOKEN_VAR: &str = "NOTCHO_DEV_TOKEN";

/// The command line, `--ui <folder> [--port <n>]`, and the token from [`TOKEN_VAR`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// The built simulator UI the devserver serves.
    pub ui: PathBuf,
    /// The port to ask for first; 0 lets the OS choose.
    pub port: u16,
    /// The token tabs must present. `notcho dev` passes the first run's again after a restart, so
    /// an open tab reconnects (§16).
    pub token: String,
}

impl Options {
    /// Reads the arguments after the program name and [`TOKEN_VAR`]'s value; a fresh token is
    /// made when none is given.
    pub fn parse(
        args: impl IntoIterator<Item = String>,
        token: Option<String>,
    ) -> Result<Self, String> {
        let (mut ui, mut port) = (None, 0);
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            let value = args.next();
            match (flag.as_str(), value) {
                ("--ui", Some(value)) => ui = Some(PathBuf::from(value)),
                ("--port", Some(value)) => {
                    port = value
                        .parse()
                        .map_err(|_| format!("--port takes a port number, not {value:?}"))?;
                }
                ("--ui" | "--port", None) => {
                    return Err(format!("{flag} needs a value"));
                }
                _ => return Err(format!("unknown argument {flag:?}")),
            }
        }
        let ui = ui.ok_or("--ui <folder> is needed: the built simulator UI")?;
        let token = match token {
            Some(token) if is_token(&token) => token,
            Some(_) => return Err(format!("{TOKEN_VAR} takes 32 hex digits")),
            None => random_token().map_err(|e| format!("no random token: {e}"))?,
        };
        Ok(Self { ui, port, token })
    }
}

fn is_token(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The two clients `fetch` goes through: every request, and developer-mode ones to this machine.
pub struct Network {
    pub public: Arc<dyn HttpClient>,
    pub localhost: Arc<dyn HttpClient>,
}

/// The core and the devserver, running.
pub struct DevHost {
    core: Core,
    requests: Arc<Requests>,
    server: DevServer,
    token: String,
    answers: Answers,
}

impl DevHost {
    /// Starts the devserver and the core, on a 14" MacBook Pro display until the simulator says
    /// otherwise. `fetch` is refused without a `network`.
    pub fn start(
        options: Options,
        engine: Arc<dyn ScriptEngine>,
        network: Option<Network>,
        answers: Answers,
        logger: Arc<dyn Logger>,
    ) -> io::Result<Self> {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let timers = Arc::new(ClockScheduler::new(Arc::clone(&clock)));
        let requests = Arc::new(Requests::default());
        // Messages reach the core once it runs; the devserver starts first, for the tab's link.
        let core_slot: Arc<OnceLock<Core>> = Arc::default();
        let events = Arc::clone(&core_slot);
        let inbound = Inbound::new(
            // A full inbox drops the event, as the core's own hosts do.
            Arc::new(move |event| _ = events.wait().send(event)),
            Arc::clone(&logger),
        );
        let config = Config {
            port: options.port,
            token: options.token.clone(),
            ui: options.ui,
        };
        let server = DevServer::start(config, inbound)?;
        let link = server.link();
        let mirror = Arc::new(Mirror::new(link.clone()));
        let ports = Ports {
            presenter: mirror.clone(),
            clipboard: link.clone(),
            urls: link.clone(),
            prompter: link.clone(),
            notifier: link.clone(),
        };
        let build = Build {
            engine,
            network,
            clock: Arc::clone(&clock),
            timers: timers.clone(),
            logger: Arc::clone(&logger),
            link,
            mirror: mirror.clone(),
            files: Arc::default(),
            registry: Arc::default(),
            settings: Arc::default(),
            requests: Arc::clone(&requests),
            answers: Arc::clone(&answers),
            frames: Sequence::default(),
            generations: Arc::default(),
        };
        let core = Core::start(
            move |mailbox: &Mailbox| build.logic(mailbox),
            ports,
            timers,
            clock,
            logger,
            INBOX,
        );
        // The simulator has no display controls yet, so the core is told of one display.
        _ = core.send(HostEvent::DisplaysChanged(vec![default_display()]));
        _ = core_slot.set(core.clone());
        thread::spawn(move || {
            loop {
                thread::sleep(REPLAY_EVERY);
                mirror.replay();
            }
        });
        Ok(Self {
            core,
            requests,
            server,
            token: options.token,
            answers,
        })
    }

    /// The line `notcho dev` waits for: `dev.ready` with the simulator's URL, port and token.
    pub fn ready(&self) -> String {
        let payload = json!({
            "url": self.server.url(),
            "port": self.server.address().port(),
            "token": self.token,
        });
        envelope("dev.ready", None, &payload)
    }

    /// Reads requests from `input` until it ends, then stops the core once it has handled them.
    pub fn serve(self, input: impl BufRead) {
        for line in input.lines().map_while(Result::ok) {
            match read(&line) {
                Ok(Some(load)) => self.requests.push(load),
                Ok(None) => {}
                Err(answer) => (self.answers)(answer),
            }
        }
        // Every load's wake is queued by now, and the core handles what is queued before it stops.
        self.core.shutdown();
        self.core.join();
    }
}

/// What builds the core's logic, at start and again after a crash.
struct Build {
    engine: Arc<dyn ScriptEngine>,
    network: Option<Network>,
    clock: Arc<dyn Clock>,
    timers: Arc<ClockScheduler>,
    logger: Arc<dyn Logger>,
    link: Arc<notcho_devserver::link::Link>,
    mirror: Arc<Mirror>,
    files: Arc<MemoryPluginFiles>,
    registry: Arc<MemoryKvStore>,
    settings: Arc<MemorySettingsRepo>,
    requests: Arc<Requests>,
    answers: Answers,
    /// Outlive every rebuild, so frame numbers and plugin generations never go back.
    frames: Sequence,
    generations: Arc<AtomicU32>,
}

impl Build {
    // shortcut: after a core crash the logic starts afresh, without the side-loaded plugins or the
    // display; `notcho dev` reloads a plugin on its next save. Replay them here if crashes show.
    fn logic(&self, mailbox: &Mailbox) -> DevLogic {
        let logger = Arc::clone(&self.logger);
        let mut permissions = Permissions::default();
        // In memory, nothing is installed and nothing can fail to load.
        let registry = Registry::load(
            self.registry.clone(),
            &*self.files,
            &*logger,
            &mut permissions,
        )
        .expect("an empty in-memory registry loads");
        let post = mailbox.clone();
        let mut lifecycle = Lifecycle::new(
            Arc::clone(&self.engine),
            Arc::new(move |event| post.post(event)),
            Arc::clone(&self.clock),
            Arc::clone(&logger),
        )
        .with_generations(Arc::clone(&self.generations));
        if let Some(network) = &self.network {
            lifecycle = lifecycle.with_network(network.public.clone(), network.localhost.clone());
        }
        let context = HostContext {
            host_version: HOST_VERSION.to_owned(),
            platform: Platform::Simulator,
            features: Vec::new(),
            state: PublicState::Compact,
            display: default_display(),
        };
        let installer = Installer::new(HOST_VERSION, self.link.clone(), self.files.clone());
        let manager = Manager::new(
            self.files.clone(),
            registry,
            installer,
            lifecycle,
            context,
            Arc::clone(&logger),
        );
        let settings = SettingsService::load(self.settings.clone(), self.link.clone());
        let driver = Driver::new(
            manager,
            permissions,
            settings,
            Arc::clone(&self.clock),
            logger,
            &*self.timers,
            self.frames.clone(),
        );
        self.requests.attach(mailbox.clone());
        DevLogic {
            driver,
            requests: Arc::clone(&self.requests),
            answers: Arc::clone(&self.answers),
            mirror: Arc::clone(&self.mirror),
        }
    }
}

/// A `dev.load` waiting for the core.
struct Load {
    id: String,
    code: Code,
}

/// The loads queued for the core, and how to wake it for them.
#[derive(Default)]
struct Requests {
    queue: Mutex<VecDeque<Load>>,
    /// The core's mailbox: the same one for every logic it builds.
    mailbox: OnceLock<Mailbox>,
}

impl Requests {
    fn push(&self, load: Load) {
        lock(&self.queue).push_back(load);
        // The first logic is built moments after the core starts; until then, wait for its mailbox.
        self.mailbox.wait().post(wake());
    }

    /// The core built its logic, which takes loads through `mailbox`.
    fn attach(&self, mailbox: Mailbox) {
        _ = self.mailbox.set(mailbox);
    }

    fn pop(&self) -> Option<Load> {
        lock(&self.queue).pop_front()
    }
}

/// Wakes the actor for the queued loads.
// shortcut: the actor only takes host and plugin events, so loads ride on a plugin event no plugin
// sends (an empty id); give `Core` a way to run work on the logic once a second host needs it.
fn wake() -> PluginEvent {
    PluginEvent {
        plugin: String::new(),
        generation: 0,
        sent: Sent::Loaded(Ok(())),
    }
}

/// The driver, plus the loads the CLI asked for.
struct DevLogic {
    driver: Driver,
    requests: Arc<Requests>,
    answers: Answers,
    mirror: Arc<Mirror>,
}

impl DevLogic {
    fn loads(&mut self, timers: &dyn Scheduler) -> Vec<HostCall> {
        let mut calls = Vec::new();
        while let Some(Load { id, code }) = self.requests.pop() {
            match self.load(code, timers) {
                Ok(done) => {
                    calls.extend(done);
                    (self.answers)(envelope("dev.load", Some(&id), &Json::Null));
                }
                Err(why) => {
                    let payload =
                        json!({ "code": "load-refused", "message": why, "requestId": id });
                    (self.answers)(envelope("error", None, &payload));
                }
            }
        }
        calls
    }

    /// Grants what the manifest declares, then side-loads the plugin, or reloads it if it runs.
    fn load(&mut self, code: Code, timers: &dyn Scheduler) -> Result<Vec<HostCall>, String> {
        let mut calls = Vec::new();
        // An invalid manifest grants nothing; the side-load says what is wrong with it.
        if let Ok((manifest, _)) = Manifest::parse(&code.manifest) {
            let granted = manifest.permissions().to_vec();
            let granted = self.driver.grant(manifest.id(), granted, timers);
            calls.extend(granted.expect("grants are kept in memory, which can't fail"));
        }
        let loaded = match self.driver.side_load(code.clone(), timers) {
            Err(SideLoadError::AlreadyLoaded(_)) => self.driver.reload(code, timers),
            other => other,
        };
        calls.extend(loaded.map_err(|e| e.to_string())?);
        Ok(calls)
    }
}

impl Logic for DevLogic {
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall> {
        let calls = if input == Input::Plugin(wake()) {
            self.loads(timers)
        } else {
            self.driver.handle(input, timers)
        };
        // An unloaded plugin left the stage, and its frames sent from here on are of a new start.
        let stage = self.driver.stage().registry();
        self.mirror
            .keep_plugins(|plugin| stage.plugin(plugin).is_some());
        calls
    }
}

/// `dev.load`'s payload: the manifest (`notcho.json`) and the bundle, as the test host takes it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DevLoad {
    manifest: Json,
    bundle: String,
    #[serde(default)]
    source_map: Option<String>,
}

/// One input line: a load, nothing (a blank line), or the `error` to answer it with.
fn read(line: &str) -> Result<Option<Load>, String> {
    let line = line.trim_end_matches('\r');
    if line.is_empty() {
        return Ok(None);
    }
    let refused =
        |error: &WireError, id: Option<String>| envelope("error", None, &json!(error.payload(id)));
    let envelope = match Envelope::parse(line) {
        Ok(Incoming::Message(envelope)) if envelope.kind == MessageType::DevLoad => envelope,
        Ok(Incoming::Message(Envelope { kind, id, .. })) => {
            let why = format!("the dev host takes only `dev.load`, not `{}`", kind.name());
            return Err(refused(&WireError::InvalidPayload(why), id));
        }
        Ok(Incoming::Ignored(kind)) => {
            let why = format!("the dev host takes only `dev.load`, not `{kind}`");
            return Err(refused(&WireError::InvalidPayload(why), None));
        }
        Err(error) => return Err(refused(&error, None)),
    };
    // `dev.load` needs an id, so `Envelope::parse` has checked there is one.
    let id = envelope.id.unwrap_or_default();
    let load: DevLoad = serde_json::from_value(envelope.payload)
        .map_err(|e| refused(&WireError::InvalidPayload(e.to_string()), Some(id.clone())))?;
    let code = Code {
        manifest: load.manifest.to_string(),
        bundle: load.bundle,
        source_map: load.source_map,
    };
    Ok(Some(Load { id, code }))
}

/// A §14.2 envelope, as one line of text.
fn envelope(kind: &str, id: Option<&str>, payload: &Json) -> String {
    let mut envelope = json!({ "v": PROTOCOL_VERSIONS[0], "type": kind, "payload": payload });
    if let Some(id) = id {
        envelope["id"] = Json::from(id);
    }
    envelope.to_string()
}

/// The display plugins are on until the simulator sends its own: a 14" MacBook Pro, as in the
/// test host.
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

/// Writes log records at `info` and above, one line each, for the developer's terminal.
pub struct LineLogger<W>(Mutex<W>);

impl<W: Write + Send> LineLogger<W> {
    pub fn new(out: W) -> Self {
        Self(Mutex::new(out))
    }

    /// What it wrote to.
    pub fn into_inner(self) -> W {
        self.0.into_inner().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<W: Write + Send> Logger for LineLogger<W> {
    fn log(&self, record: &Record<'_>) {
        let level = match record.level {
            Level::Debug => return,
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        };
        let source = record.plugin.map(|p| format!(" [{p}]")).unwrap_or_default();
        // A terminal that has gone takes no more logs; nothing else depends on them.
        _ = writeln!(lock(&self.0), "{level}{source}: {}", record.message);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
