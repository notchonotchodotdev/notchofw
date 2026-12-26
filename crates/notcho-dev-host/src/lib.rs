//! notcho-dev-host — what `notcho dev` runs (spec §16, §18): the real core and sandbox behind the
//! simulator's devserver. The CLI sends `dev.load` envelopes (§14.2), one per line on stdin, each
//! side-loading a plugin with every permission its manifest declares granted (the simulator may
//! auto-grant, §13.4), or hot-reloading it when its id is loaded already. Each is answered on
//! stdout with a `dev.load` of the same id, or an `error` naming it. A `host.notice` line (a save's
//! failed build) goes to the tab unanswered. Logs go to stderr, and those about a plugin to the tab too.

mod tab_log;

pub use tab_log::TabLogger;

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use notcho_core::actor::{Core, Input, Logic, Mailbox, Ports};
use notcho_core::clock::{Clock, SystemClock};
use notcho_core::driver::Driver;
use notcho_core::host::{HostCall, HostNotice, Notifier};
use notcho_core::installer::{Installer, MemoryPluginFiles, parse_for_host};
use notcho_core::kv::MemoryKvStore;
use notcho_core::lifecycle::Lifecycle;
use notcho_core::log::{Level, Logger, Record};
use notcho_core::manager::{HostContext, Manager, SideLoadError};
use notcho_core::network::HttpClient;
use notcho_core::permissions::Permissions;
use notcho_core::presentation::{Copies, Sequence, left_and_joined};
use notcho_core::registry::Registry;
use notcho_core::sandbox::ScriptEngine;
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::SettingsService;
use notcho_core::settings::MemorySettingsRepo;
use notcho_devserver::developer::{Dev, dev_load};
use notcho_devserver::gate::random_token;
use notcho_devserver::inbound::Inbound;
use notcho_devserver::server::{Config, DevServer};
use notcho_protocol::bridge::{Environment, FEATURES, Platform, Preferences, StorageEntry};
use notcho_protocol::event::HostEvent;
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::manifest::Manifest;
use notcho_protocol::state::PublicState;
use notcho_protocol::wire::{
    DevReload, Envelope, Incoming, MessageType, PROTOCOL_VERSIONS, PermissionSet, PluginLoaded,
    PluginPermissions, PluginStorage, PluginUnloaded, StorageSet, WireError, request_id, unserved,
};
use serde_json::{Value as Json, json};

/// The host version plugins see, as in the test host. `engines` ranges are checked against it.
/// It is the macOS app's `MARKETING_VERSION` (ADR 0013); a test holds the two equal.
const HOST_VERSION: &str = "1.0.0";
/// The core's inbox capacity.
const INBOX: usize = 256;

/// The OS plugins run as until the tab picks one (§16): this machine's.
#[cfg(target_os = "windows")]
const OWN_OS: Platform = Platform::Windows;
#[cfg(target_os = "linux")]
const OWN_OS: Platform = Platform::Linux;
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
const OWN_OS: Platform = Platform::Macos;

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
    core: Core<DevLogic>,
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
        tab_logger: Arc<TabLogger>,
    ) -> io::Result<Self> {
        let logger: Arc<dyn Logger> = tab_logger.clone();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let timers = Arc::new(ClockScheduler::new(Arc::clone(&clock)));
        // Messages reach the core once it runs; the devserver starts first, for the tab's link.
        let core_slot: Arc<OnceLock<Core<DevLogic>>> = Arc::default();
        let events = Arc::clone(&core_slot);
        let settings = Arc::clone(&core_slot);
        let grants = Arc::clone(&core_slot);
        let edits = Arc::clone(&core_slot);
        let platforms = Arc::clone(&core_slot);
        let reloads = Arc::clone(&core_slot);
        let inbound = Inbound::new(
            // A full inbox drops the event, as the core's own hosts do.
            Arc::new(move |event| _ = events.wait().send(event)),
            Arc::clone(&logger),
        )
        // The simulator's display choice (§16); a value out of range changes nothing, and a
        // stopped core takes nothing.
        .with_settings(Arc::new(move |setting| {
            _ = settings.wait().run(move |dev, timers| {
                let calls = dev.driver.set(setting, timers).unwrap_or_default();
                dev.pruned(calls)
            });
        }))
        // The simulator's permission toggles (§16).
        .with_grants(Arc::new(move |set| {
            _ = grants.wait().run(move |dev, timers| {
                let calls = dev.toggled(set, timers);
                dev.pruned(calls)
            });
        }))
        // The simulator's storage editor (§16).
        .with_storage(Arc::new(move |edit| {
            _ = edits.wait().run(move |dev, timers| {
                let calls = dev.edited(edit, timers);
                dev.pruned(calls)
            });
        }))
        // The simulator's emulated OS (§16).
        .with_platforms(Arc::new(move |platform| {
            _ = platforms.wait().run(move |dev, timers| {
                let calls = dev.emulated(platform, timers);
                dev.pruned(calls)
            });
        }))
        // The simulator's Hot reload and Hot restart buttons (§16).
        .with_reloads(Arc::new(move |reload: DevReload| {
            _ = reloads.wait().run(move |dev, timers| {
                let calls = dev.reloaded(reload.restart, timers);
                dev.pruned(calls)
            });
        }));
        let config = Config {
            port: options.port,
            token: options.token.clone(),
            ui: options.ui,
        };
        let server = DevServer::start(config, inbound)?;
        let link = server.link();
        tab_logger.attach(link.clone());
        let ports = Ports {
            presenter: link.clone(),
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
            tab_logger,
            link,
            announced: Arc::default(),
            codes: Arc::default(),
            files: Arc::default(),
            registry: Arc::default(),
            settings: Arc::default(),
            frames: Sequence::default(),
            generations: Arc::default(),
            platform: Arc::new(Mutex::new(OWN_OS)),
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
        Ok(Self {
            core,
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
    /// Fails, without waiting for the input to end, once the core has stopped for good (crashed
    /// too often), so `notcho dev` can start the dev host again.
    pub fn serve(self, input: impl BufRead) -> ExitCode {
        let mut code = ExitCode::SUCCESS;
        for line in input.lines().map_while(Result::ok) {
            match read(&line) {
                Ok(Some(Line::Notice(notice))) => self.server.link().notify(notice),
                Ok(Some(Line::Load(load))) => {
                    let answers = Arc::clone(&self.answers);
                    let queued = self.core.run(move |dev, timers| {
                        let calls = dev.loaded(load, &*answers, timers);
                        dev.pruned(calls)
                    });
                    // Only a core that has stopped refuses work, and only a crash stops it here.
                    if queued.is_err() {
                        code = ExitCode::FAILURE;
                        break;
                    }
                }
                Ok(None) => {}
                Err(answer) => (self.answers)(answer),
            }
        }
        // Every load is queued by now, and the core handles what is queued before it stops.
        self.core.shutdown();
        self.core.join();
        code
    }
}

/// What builds the core's logic, at start and again after a crash.
struct Build {
    engine: Arc<dyn ScriptEngine>,
    network: Option<Network>,
    clock: Arc<dyn Clock>,
    timers: Arc<ClockScheduler>,
    logger: Arc<dyn Logger>,
    tab_logger: Arc<TabLogger>,
    link: Arc<notcho_devserver::link::Link>,
    /// The plugins the tab was told are loaded; outlives a rebuild, so the tab hears they left.
    announced: Arc<Mutex<Copies>>,
    /// The latest code side-loaded for each id, loaded again after a crash.
    codes: Arc<Mutex<BTreeMap<String, Dev>>>,
    files: Arc<MemoryPluginFiles>,
    registry: Arc<MemoryKvStore>,
    settings: Arc<MemorySettingsRepo>,
    /// Outlive every rebuild, so frame numbers and plugin generations never go back.
    frames: Sequence,
    generations: Arc<AtomicU32>,
    /// The OS plugins run as; outlives a rebuild, so the tab's choice holds.
    platform: Arc<Mutex<Platform>>,
}

impl Build {
    /// The logic, with the plugins side-loaded so far to load again: after a crash it starts
    /// afresh, and `notcho dev` sends a plugin again only on its next save.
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
            platform: *lock(&self.platform),
            environment: Environment::Simulator,
            preferences: Preferences::default(),
            features: FEATURES.iter().map(ToString::to_string).collect(),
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
        let mut driver = Driver::new(
            manager,
            permissions,
            settings,
            Arc::clone(&self.clock),
            logger,
            &*self.timers,
            self.frames.clone(),
        );
        // For the simulator's arbitration panel (§16).
        driver.arbitrate();
        DevLogic {
            driver,
            link: self.link.clone(),
            tab_logger: Arc::clone(&self.tab_logger),
            announced: Arc::clone(&self.announced),
            replay: lock(&self.codes).values().cloned().collect(),
            codes: Arc::clone(&self.codes),
            told: BTreeMap::new(),
            platform: Arc::clone(&self.platform),
        }
    }
}

/// A `dev.load` waiting for the core.
struct Load {
    id: String,
    dev: Dev,
}

/// The driver, and the tab that hears when plugins join or leave the stage.
struct DevLogic {
    driver: Driver,
    link: Arc<notcho_devserver::link::Link>,
    /// Flushes a plugin's dropped log lines when it leaves the stage.
    tab_logger: Arc<TabLogger>,
    announced: Arc<Mutex<Copies>>,
    codes: Arc<Mutex<BTreeMap<String, Dev>>>,
    /// What a rebuilt logic loads again on its first input. The core hands it the displays it
    /// was told of first, so that input comes before any `dev.load`.
    replay: Vec<Dev>,
    /// The revision of each running plugin's store the tab last saw, for its storage editor.
    told: BTreeMap<String, u64>,
    platform: Arc<Mutex<Platform>>,
}

impl DevLogic {
    /// Runs a `dev.load` and answers it; the code is kept for a rebuild once it side-loads, so
    /// one that crashes the core while loading isn't loaded again.
    fn loaded(
        &mut self,
        load: Load,
        answers: &dyn Fn(String),
        timers: &dyn Scheduler,
    ) -> Vec<HostCall> {
        match side_load(&mut self.driver, load.dev.clone(), timers) {
            Ok(calls) => {
                let (manifest, _) = Manifest::parse(&load.dev.code.manifest)
                    .expect("a side-loaded plugin's manifest is valid");
                // Loaded again later, a restart asked for now changes nothing: a crash's rebuilt core
                // kept nothing, and an edit, an OS or a button says how it loads.
                lock(&self.codes).insert(manifest.id().to_owned(), load.dev);
                answers(envelope("dev.load", Some(&load.id), &Json::Null));
                calls
            }
            Err(why) => {
                let payload =
                    json!({ "code": "load-refused", "message": why, "requestId": load.id });
                answers(envelope("error", None, &payload));
                Vec::new()
            }
        }
    }

    /// A permission toggle: grants the running plugin what it asks of what it declares, and tells
    /// the tab. A plugin that isn't running is left alone.
    fn toggled(&mut self, set: PermissionSet, timers: &dyn Scheduler) -> Vec<HostCall> {
        if !lock(&self.announced).contains_key(&set.plugin) {
            return Vec::new();
        }
        let manifest = self.driver.manager().manifest(&set.plugin);
        let declared = manifest
            .expect("a running plugin has a manifest")
            .permissions();
        let granted = declared.iter().filter(|p| set.granted.contains(p));
        let granted = granted.copied().collect();
        let calls = self.driver.grant(&set.plugin, granted, timers);
        self.tell_permissions(&set.plugin);
        calls.expect("grants are kept in memory, which can't fail")
    }

    /// Tells the tab what `plugin` declares and is granted.
    fn tell_permissions(&self, plugin: &str) {
        let manifest = self.driver.manager().manifest(plugin);
        let declared = manifest
            .expect("a running plugin has a manifest")
            .permissions();
        self.link.permissions(PluginPermissions {
            plugin: plugin.to_owned(),
            declared: declared.to_vec(),
            granted: self.driver.granted(plugin).to_vec(),
        });
    }

    /// A storage edit: writes it into the running plugin's store, then reloads the plugin, whose
    /// sandbox holds its own snapshot (§11.5), so its next copy loads with the edit. One that isn't
    /// JSON, or that the store refuses (the quota, the key's length), changes nothing and tells
    /// the tab why. A plugin that isn't running, or has no store, is left alone.
    fn edited(&mut self, edit: StorageSet, timers: &dyn Scheduler) -> Vec<HostCall> {
        let Some(storage) = self.driver.storage(&edit.plugin) else {
            return Vec::new();
        };
        let written = match edit.value {
            None => storage.delete(&edit.key, timers).map_err(|e| e.message),
            Some(text) => match serde_json::from_str(&text) {
                Ok(value) => {
                    let entry = StorageEntry {
                        key: edit.key,
                        value,
                    };
                    storage.set(entry, timers).map_err(|e| e.message)
                }
                Err(e) => Err(format!("not JSON: {e}")),
            },
        };
        if let Err(why) = written {
            self.tell_storage(&edit.plugin, Some(why));
            return Vec::new();
        }
        let Dev { code, assets, .. } = lock(&self.codes)[&edit.plugin].clone();
        let reloaded = self.driver.load_dev(code, assets, timers);
        reloaded.expect("it side-loaded with this code before")
    }

    /// The tab picked the OS plugins run as: each running plugin reloads as it, with its latest
    /// code. The OS they already run as changes nothing.
    fn emulated(&mut self, platform: Platform, timers: &dyn Scheduler) -> Vec<HostCall> {
        if std::mem::replace(&mut *lock(&self.platform), platform) == platform {
            return Vec::new();
        }
        self.driver.set_platform(platform);
        let running: Vec<String> = lock(&self.announced).keys().cloned().collect();
        let codes = lock(&self.codes).clone();
        let mut calls = Vec::new();
        for Dev { code, assets, .. } in running.iter().filter_map(|id| codes.get(id).cloned()) {
            let reloaded = self.driver.load_dev(code, assets, timers);
            calls.extend(reloaded.expect("it side-loaded with this code before"));
        }
        calls
    }

    /// Hot reload (or, with `restart`, hot restart) pressed in the simulator: each running plugin
    /// loads again with its latest code, keeping its state or not (ADR 0029).
    fn reloaded(&mut self, restart: bool, timers: &dyn Scheduler) -> Vec<HostCall> {
        let running: Vec<String> = lock(&self.announced).keys().cloned().collect();
        let codes = lock(&self.codes).clone();
        let mut calls = Vec::new();
        for dev in running.iter().filter_map(|id| codes.get(id).cloned()) {
            let reloaded = load(&mut self.driver, Dev { restart, ..dev }, timers);
            calls.extend(reloaded.expect("it side-loaded with this code before"));
        }
        calls
    }

    /// Tells the tab what `plugin` stores, and why an edit was refused if one was.
    fn tell_storage(&mut self, plugin: &str, refused: Option<String>) {
        let storage = self.driver.storage(plugin).expect("told only of a store");
        let values = storage.snapshot().values;
        self.told.insert(plugin.to_owned(), storage.revision());
        let plugin = plugin.to_owned();
        self.link.storage(PluginStorage {
            plugin,
            values,
            refused,
        });
    }

    /// Tells the tab each running plugin's stored values that changed since it last saw them.
    fn tell_stores(&mut self) {
        let running: Vec<String> = lock(&self.announced).keys().cloned().collect();
        self.told.retain(|plugin, _| running.contains(plugin));
        for plugin in running {
            let revision = self.driver.storage(&plugin).map(|s| s.revision());
            if revision.is_some() && self.told.get(&plugin) != revision.as_ref() {
                self.tell_storage(&plugin, None);
            }
        }
    }

    /// After an input or a command, tells the tab which plugins left the stage and
    /// which joined it, then passes on its host calls. Told before those calls are made, so the
    /// tab hears of a load before the plugin's first frame.
    fn pruned(&mut self, calls: Vec<HostCall>) -> Vec<HostCall> {
        let on_stage = self.driver.stage().registry().copies();
        let mut announced = lock(&self.announced);
        let (left, joined) = left_and_joined(&announced, &on_stage);
        for plugin in left {
            self.tab_logger.unloaded(plugin);
            let plugin = plugin.to_owned();
            self.link.plugin_unloaded(PluginUnloaded { plugin });
        }
        // A reload's new copy takes the old one's place: the old one left, then the new one joined.
        for plugin in joined {
            let manifest = self.driver.manager().manifest(plugin);
            let version = manifest
                .expect("a plugin on the stage has a manifest")
                .version();
            let (plugin, version) = (plugin.to_owned(), version.to_string());
            self.link.plugin_loaded(PluginLoaded {
                plugin: plugin.clone(),
                version,
            });
            self.tell_permissions(&plugin);
        }
        *announced = on_stage;
        drop(announced);
        self.tell_stores();
        calls
    }
}

impl Logic for DevLogic {
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall> {
        let mut calls = self.driver.handle(input, timers);
        for dev in std::mem::take(&mut self.replay) {
            // It side-loaded before, so only its bundle can fail now, which the core reports.
            calls.extend(side_load(&mut self.driver, dev, timers).unwrap_or_default());
        }
        self.pruned(calls)
    }
}

/// Grants what the manifest declares, then side-loads the plugin, or reloads it if it runs.
fn side_load(
    driver: &mut Driver,
    dev: Dev,
    timers: &dyn Scheduler,
) -> Result<Vec<HostCall>, String> {
    let code = &dev.code;
    let mut calls = Vec::new();
    // A manifest the core would refuse (invalid, or for another notcho) grants nothing; the side-load
    // says what is wrong with it.
    if let Ok((manifest, _)) = parse_for_host(&code.manifest, HOST_VERSION) {
        let granted = manifest.permissions().to_vec();
        let granted = driver.grant(manifest.id(), granted, timers);
        calls.extend(granted.expect("grants are kept in memory, which can't fail"));
    }
    calls.extend(load(driver, dev, timers).map_err(|e| e.to_string())?);
    Ok(calls)
}

/// Side-loads `dev`, or reloads it, as a hot restart when it asks for one.
fn load(
    driver: &mut Driver,
    dev: Dev,
    timers: &dyn Scheduler,
) -> Result<Vec<HostCall>, SideLoadError> {
    let Dev {
        code,
        assets,
        restart,
    } = dev;
    if restart {
        driver.restart_dev(code, assets, timers)
    } else {
        driver.load_dev(code, assets, timers)
    }
}

/// What the CLI sends.
enum Line {
    Load(Load),
    /// For the tab, as the core's notices are.
    Notice(HostNotice),
}

/// One input line: a load or a notice, nothing (a blank line), or the `error` to answer it with.
fn read(line: &str) -> Result<Option<Line>, String> {
    let line = line.trim_end_matches('\r');
    if line.is_empty() {
        return Ok(None);
    }
    let refused =
        |error: &WireError, id: Option<String>| envelope("error", None, &json!(error.payload(id)));
    let envelope = match Envelope::parse(line) {
        Ok(Incoming::Message(envelope)) if envelope.kind == MessageType::DevLoad => envelope,
        Ok(Incoming::Message(envelope)) if envelope.kind == MessageType::HostNotice => {
            return serde_json::from_value(envelope.payload)
                .map(|notice| Some(Line::Notice(notice)))
                .map_err(|e| refused(&WireError::InvalidPayload(e.to_string()), envelope.id));
        }
        // Only a request (not `cancel`) waits for an answer; the rest are ignored (§14.2).
        Ok(Incoming::Message(Envelope { kind, id, .. })) => {
            return unserved(&kind, id.as_deref())
                .map_or(Ok(None), |error| Err(refused(&error, id)));
        }
        Ok(Incoming::Ignored(_)) => return Ok(None),
        Err(error) => return Err(refused(&error, request_id(line))),
    };
    // `dev.load` needs an id, so `Envelope::parse` has checked there is one.
    let id = envelope.id.unwrap_or_default();
    match dev_load(envelope.payload) {
        Ok(dev) => Ok(Some(Line::Load(Load { id, dev }))),
        Err(why) => Err(refused(&WireError::InvalidPayload(why), Some(id))),
    }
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

#[cfg(test)]
mod tests {
    use super::HOST_VERSION;

    /// ADR 0013: `notcho dev` and the app check `engines` against the same version, so a bump
    /// of the app's `MARKETING_VERSION` can't leave the dev host behind.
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

    /// ADR 0013: the Windows and Linux apps and the core report the workspace's version, so a
    /// build from the repository is the version in development too, not an unstamped 0.0.0.
    #[test]
    fn the_workspace_version_is_the_host_version() {
        assert_eq!(env!("CARGO_PKG_VERSION"), HOST_VERSION);
    }
}
