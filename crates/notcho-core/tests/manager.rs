//! The plugin manager (spec §12.3, §13.2): the registry, the installer, the uninstaller and the
//! lifecycle composed, on fakes: what starts at launch, what a crash, an enable, a disable, an
//! install, an update and an uninstall do to the persisted side and to the running plugins.

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::host::{HostCall, HostNotice, RecordingHost, Severity};
use notcho_core::installer::{
    BRIDGE_ABI, Code, InstallError, Installer, MemoryPluginFiles, PROMPT_TIMEOUT, PluginFiles,
};
use notcho_core::kv::{Entries, KvError, KvStore, MemoryKvStore};
use notcho_core::lifecycle::{BACKOFF, Effect, Lifecycle, PluginEvent, UNLOAD_TIMEOUT};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::manager::{
    Guest, HostContext, InstalledPlugin, Manager, ManagerError, SideLoadError,
};
use notcho_core::network::{InlineDecoder, MemoryHttpClient};
use notcho_core::package::{Package, PackageError};
use notcho_core::permissions::Permissions;
use notcho_core::registry::{MAX_ENABLED, Registry, RegistryError};
use notcho_core::sandbox::{FakeEngine, FakeJob, JobError, Load, Outbound};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_protocol::bridge::{Environment, LoadInfo, Platform, Preferences};
use notcho_protocol::event::RequestId;
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::manifest::{Category, Presentation};
use notcho_protocol::permission::Permission::{self, *};
use notcho_protocol::permission::PermissionDecision;
use notcho_protocol::state::PublicState;
use serde_json::{Value as Json, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const ID: &str = "com.example.focus";
const OTHER: &str = "com.example.other";
const HOST: &str = "1.2.0";

fn manifest(id: &str, version: &str, permissions: &[&str]) -> Json {
    json!({
        "schemaVersion": 1,
        "id": id,
        "name": "Focus",
        "version": version,
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
        "permissions": permissions,
        "build": { "sdk": "1.0.0", "abi": 1 }
    })
}

fn bundle(version: &str) -> String {
    format!("export default {{}}; // {version}")
}

fn package(id: &str, version: &str, permissions: &[&str]) -> Package {
    Package {
        manifest: manifest(id, version, permissions).to_string(),
        code: bundle(version),
        source_map: Some(format!("{{\"version\":3}} // {version}")),
        assets: BTreeMap::new(),
    }
}

fn zip(manifest: &Json) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let files = [
        ("notcho.json", manifest.to_string()),
        ("index.js", bundle(manifest["version"].as_str().unwrap())),
    ];
    for (name, data) in files {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn display(width: f64) -> DisplayInfo {
    serde_json::from_value(json!({
        "id": "built-in",
        "bounds": { "x": 0.0, "y": 0.0, "width": width, "height": 982.0 },
        "scale": 2.0,
        "notch": null,
        "menuBarHeight": 32.0,
        "isBuiltin": true,
    }))
    .unwrap()
}

fn context() -> HostContext {
    HostContext {
        platform: Platform::Macos,
        environment: Environment::Test,
        preferences: Preferences::default(),
        features: vec!["haptics".to_owned()],
        state: PublicState::Compact,
        display: display(1512.0),
    }
}

/// A registry entry as stored.
fn entry(enabled: bool, granted: &[&str]) -> Json {
    json!({ "enabled": enabled, "granted": granted })
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A store whose reads, or writes, can be made to fail.
#[derive(Default)]
struct FlakyStore {
    inner: MemoryKvStore,
    unreadable: Mutex<bool>,
    unwritable: Mutex<bool>,
    /// Saves left before one save fails, once.
    fails_after: Mutex<Option<usize>>,
}

impl KvStore for FlakyStore {
    fn load(&self) -> Result<Entries, KvError> {
        if *lock(&self.unreadable) {
            return Err(KvError::UnsupportedVersion(9));
        }
        self.inner.load()
    }

    fn flush(&self, entries: &Entries) -> Result<(), KvError> {
        let mut fails_after = lock(&self.fails_after);
        let failing = *fails_after == Some(0);
        *fails_after = fails_after.and_then(|left| left.checked_sub(1));
        if failing || *lock(&self.unwritable) {
            return Err(KvError::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        self.inner.flush(entries)
    }
}

/// Memory plugin files whose plugin stores are [`FlakyStore`]s.
#[derive(Default)]
struct Files {
    inner: MemoryPluginFiles,
    stores: Mutex<BTreeMap<String, Arc<FlakyStore>>>,
    /// Runs as a copy starts.
    on_replace: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Files {
    fn fail_with(&self, run: impl Fn() + Send + 'static) {
        *lock(&self.on_replace) = Some(Box::new(run));
    }

    fn flaky(&self, id: &str) -> Arc<FlakyStore> {
        lock(&self.stores).entry(id.to_owned()).or_default().clone()
    }
}

impl PluginFiles for Files {
    fn replace(&self, id: &str, package: &Package) -> std::io::Result<()> {
        if let Some(run) = &*lock(&self.on_replace) {
            run();
        }
        self.inner.replace(id, package)
    }

    fn remove(&self, id: &str) -> std::io::Result<()> {
        self.inner.remove(id)
    }

    fn installed(&self) -> std::io::Result<std::collections::BTreeSet<String>> {
        self.inner.installed()
    }

    fn code(&self, id: &str) -> std::io::Result<Option<Code>> {
        self.inner.code(id)
    }

    fn asset(&self, id: &str, path: &str) -> std::io::Result<Option<Vec<u8>>> {
        self.inner.asset(id, path)
    }

    fn store(&self, id: &str) -> Arc<dyn KvStore> {
        self.flaky(id)
    }

    fn locales(&self, id: &str) -> std::io::Result<notcho_core::installer::Locales> {
        self.inner.locales(id)
    }
}

type Posted = Arc<Mutex<Vec<PluginEvent>>>;

struct Rig {
    manager: Manager,
    engine: FakeEngine,
    files: Arc<Files>,
    registry_store: Arc<FlakyStore>,
    host: Arc<RecordingHost>,
    logger: Arc<CapturingLogger>,
    posted: Posted,
    clock: Arc<VirtualClock>,
    timers: Arc<ClockScheduler>,
    permissions: Permissions,
    /// Where a developer-mode plugin's requests to this machine go.
    localhost: Arc<MemoryHttpClient>,
}

/// Installs `plugins` (id, permissions, enabled) on disk and in the registry, and loads it.
fn rig(
    plugins: &[(&str, &[&str], bool)],
    outcomes: impl IntoIterator<Item = Result<Json, JobError>>,
) -> Rig {
    let files = Arc::new(Files::default());
    let registry_store = Arc::new(FlakyStore::default());
    let mut stored = Entries::new();
    for (id, permissions, enabled) in plugins {
        files
            .replace(id, &package(id, "1.0.0", permissions))
            .unwrap();
        stored.insert((*id).to_owned(), entry(*enabled, permissions));
    }
    registry_store.flush(&stored).unwrap();
    let engine = FakeEngine::new(outcomes);
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let timers = Arc::new(ClockScheduler::new(clock.clone()));
    let logger = Arc::new(CapturingLogger::new(Level::Debug));
    let host = Arc::new(RecordingHost::new());
    let posted = Posted::default();
    let mut permissions = Permissions::default();
    let registry =
        Registry::load(registry_store.clone(), &*files, &*logger, &mut permissions).unwrap();
    let lifecycle = Lifecycle::new(
        Arc::new(engine.clone()),
        {
            let posted = posted.clone();
            Arc::new(move |event| lock(&posted).push(event))
        },
        clock.clone(),
        logger.clone(),
    );
    let localhost = Arc::new(MemoryHttpClient::default());
    let lifecycle = lifecycle
        .with_network(Arc::new(MemoryHttpClient::default()), localhost.clone())
        .with_decoder(Arc::new(InlineDecoder));
    let installer = Installer::new(HOST, host.clone(), files.clone());
    let manager = Manager::new(
        files.clone(),
        registry,
        installer,
        lifecycle,
        context(),
        logger.clone(),
    );
    Rig {
        manager,
        engine,
        files,
        registry_store,
        host,
        logger,
        posted,
        clock,
        timers,
        permissions,
        localhost,
    }
}

impl Rig {
    /// Hands every posted event to the manager, as the actor would.
    fn pump(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        loop {
            let events: Vec<_> = lock(&self.posted).drain(..).collect();
            if events.is_empty() {
                return effects;
            }
            for event in events {
                let handled = self
                    .manager
                    .on_event(event, &mut self.permissions, &*self.timers);
                effects.extend(handled);
            }
        }
    }

    fn launch(&mut self) -> Vec<Effect> {
        let mut effects = self.manager.launch(&mut self.permissions, &*self.timers);
        effects.extend(self.pump());
        effects
    }

    /// Moves the clock on and fires the timers due, as the actor would.
    fn advance(&mut self, by: Duration) -> Vec<Effect> {
        self.clock.advance(by);
        let mut due = Vec::new();
        self.timers.fire_due(&mut |id| due.push(id));
        let mut effects = Vec::new();
        for id in due {
            let now = self.clock.monotonic();
            let handled = self
                .manager
                .on_timer(id, &mut self.permissions, now, &*self.timers);
            effects.extend(handled.expect("every timer is the lifecycle's"));
        }
        effects.extend(self.pump());
        effects
    }

    fn enable(&mut self, id: &str) -> Result<Vec<Effect>, ManagerError> {
        let mut effects = self
            .manager
            .enable(id, &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    fn disable(&mut self, id: &str) -> Result<Vec<Effect>, ManagerError> {
        let mut effects = self
            .manager
            .disable(id, &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    fn uninstall(&mut self, id: &str) -> Result<Vec<Effect>, ManagerError> {
        let mut effects = self
            .manager
            .uninstall(id, &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    /// Asks to install `manifest`; its prompt's id.
    fn ask(&mut self, manifest: &Json) -> RequestId {
        self.try_ask(manifest).unwrap();
        self.prompts().pop().expect("a prompt")
    }

    fn try_ask(&mut self, manifest: &Json) -> Result<(), InstallError> {
        let now = self.clock.monotonic();
        let file = &mut Cursor::new(zip(manifest));
        self.manager
            .install(file, &self.permissions, now, &*self.timers)
    }

    fn decide(
        &mut self,
        request: RequestId,
        granted: &[Permission],
    ) -> Result<Vec<Effect>, ManagerError> {
        let decision = PermissionDecision {
            request_id: request,
            granted: granted.to_vec(),
        };
        let now = self.clock.monotonic();
        let (_, mut effects) =
            self.manager
                .decide(decision, &mut self.permissions, now, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    fn install(&mut self, manifest: &Json, granted: &[Permission]) -> Vec<Effect> {
        let request = self.ask(manifest);
        self.decide(request, granted).unwrap()
    }

    fn prompts(&self) -> Vec<RequestId> {
        self.host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::Prompt(request) => Some(request.id),
                _ => None,
            })
            .collect()
    }

    fn dismissed(&self) -> Vec<RequestId> {
        self.host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::Dismiss(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    /// The loads the engine was given, in order.
    fn loads(&self) -> Vec<Load> {
        let jobs = self.engine.jobs();
        jobs.into_iter()
            .filter_map(|job| match job {
                FakeJob::Load(load) => Some(load),
                _ => None,
            })
            .collect()
    }

    fn loaded(&self) -> Vec<String> {
        self.loads().into_iter().map(|load| load.bundle).collect()
    }

    /// The load info every `onLoad` got, in order.
    fn on_loads(&self) -> Vec<LoadInfo> {
        self.calls("onLoad")
            .into_iter()
            .map(|args| serde_json::from_value(args[0].clone()).unwrap())
            .collect()
    }

    fn calls(&self, method: &str) -> Vec<Vec<Json>> {
        let jobs = self.engine.jobs();
        jobs.into_iter()
            .filter_map(|job| match job {
                FakeJob::Call(name, args) if name == method => Some(args),
                _ => None,
            })
            .collect()
    }

    fn entry(&self, id: &str) -> Option<(bool, Option<String>)> {
        let registry = self.manager.registry();
        registry
            .get(id)
            .map(|entry| (entry.enabled, entry.crashed.clone()))
    }

    fn running(&mut self, id: &str) -> bool {
        self.manager.lifecycle().is_running(id)
    }

    fn installed(&self, id: &str) -> bool {
        self.files.inner.get(id).is_some()
    }

    fn logged(&self, level: Level) -> Vec<String> {
        let records = self.logger.records();
        records
            .into_iter()
            .filter(|record| record.level == level)
            .map(|record| record.message)
            .collect()
    }
}

fn notices(effects: &[Effect]) -> Vec<HostNotice> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Port(HostCall::Notify(notice)) => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

fn stopped(id: &str) -> Effect {
    Effect::Stopped(id.to_owned())
}

fn loaded(id: &str) -> Effect {
    Effect::Loaded(id.to_owned())
}

/// The effect of a plugin whose `onLoad` finished.
fn ready(id: &str) -> Effect {
    Effect::Ready(id.to_owned())
}

fn crash() -> Result<Json, JobError> {
    Err(JobError::Threw("boom".to_owned()))
}

// ---- Launch ------------------------------------------------------------------------------------

#[test]
fn launch_starts_every_enabled_plugin_from_its_installed_code() {
    let mut rig = rig(
        &[
            (ID, &["storage", "clipboard.read"], true),
            (OTHER, &[], true),
            ("com.example.off", &[], false),
        ],
        [],
    );
    rig.files
        .flaky(ID)
        .flush(&Entries::from([("count".to_owned(), json!(3))]))
        .unwrap();
    assert_eq!(
        rig.launch(),
        [loaded(ID), loaded(OTHER), ready(ID), ready(OTHER)]
    );
    let installed = package(ID, "1.0.0", &[]);
    assert_eq!(
        rig.loads()[0],
        Load {
            plugin: ID.to_owned(),
            bundle: installed.code,
            declared: vec![Storage, ClipboardRead],
            source_map: installed.source_map,
        }
    );
    assert_eq!(rig.loads()[1].plugin, OTHER, "disabled ones don't start");
    assert_eq!(rig.loads().len(), 2);
    let info = &rig.on_loads()[0];
    assert_eq!(
        (info.plugin.id.as_str(), info.plugin.version.as_str()),
        (ID, "1.0.0")
    );
    assert_eq!(info.host_version, HOST);
    assert_eq!(info.platform, Platform::Macos);
    assert_eq!(info.environment, Environment::Test);
    assert_eq!(info.features, ["haptics"]);
    assert_eq!(info.state, PublicState::Compact);
    assert_eq!(info.display, display(1512.0));
    let storage = info.storage.as_ref().expect("it declares storage");
    assert_eq!(storage.values["count"], json!(3), "its store");
    assert_eq!(rig.on_loads()[1].storage, None, "no storage declared");
}

#[test]
fn a_plugin_whose_code_cannot_be_read_is_disabled_with_why_and_the_rest_start() {
    let mut rig = rig(&[(ID, &[], true), (OTHER, &[], true)], []);
    let mut broken = package(ID, "1.0.0", &[]);
    broken.manifest = "{".to_owned();
    rig.files.inner.replace(ID, &broken).unwrap();
    let effects = rig.launch();
    let (enabled, why) = rig.entry(ID).unwrap();
    assert!(!enabled);
    let why = why.expect("Settings shows why");
    assert!(
        why.starts_with("its installed code couldn't be read: "),
        "{why}"
    );
    assert_eq!(
        notices(&effects),
        [HostNotice {
            severity: Severity::Error,
            plugin: Some(ID.to_owned()),
            message: format!("{ID} couldn't start and was disabled: {why}"),
        }]
    );
    assert!(effects.contains(&Effect::Crashed {
        plugin: ID.to_owned(),
        error: why,
        disabled: true,
    }));
    assert_eq!(rig.loads().len(), 1);
    assert_eq!(rig.loads()[0].plugin, OTHER);
}

// ---- Load-time checks (T-808): the host may have been downgraded since the install ------------

/// Replaces `ID`'s installed manifest with `change`d copy, as one a newer notcho installed.
fn installed_by_a_newer_host(rig: &Rig, change: impl FnOnce(&mut Json)) {
    let mut manifest = manifest(ID, "1.0.0", &[]);
    change(&mut manifest);
    let package = Package {
        manifest: manifest.to_string(),
        ..package(ID, "1.0.0", &[])
    };
    rig.files.inner.replace(ID, &package).unwrap();
}

#[test]
fn a_plugin_this_host_is_too_old_for_is_refused_at_load_with_why() {
    let mut rig = rig(&[(ID, &[], true), (OTHER, &[], true)], []);
    installed_by_a_newer_host(&rig, |m| m["engines"] = json!({ "notcho": "^1.3.0" }));
    let effects = rig.launch();
    let why = format!("{ID} needs notcho ^1.3.0; this is notcho {HOST}");
    assert_eq!(rig.entry(ID), Some((false, Some(why.clone()))));
    assert_eq!(
        notices(&effects)[0].message,
        format!("{ID} couldn't start and was disabled: {why}")
    );
    assert_eq!(rig.loads().len(), 1);
    assert_eq!(rig.loads()[0].plugin, OTHER, "the rest start");
}

#[test]
fn a_newer_plugin_with_a_value_this_host_lacks_is_refused_at_load_for_its_engines() {
    let mut rig = rig(&[(ID, &[], true)], []);
    installed_by_a_newer_host(&rig, |m| {
        m["category"] = json!("game");
        m["engines"] = json!({ "notcho": "^1.3.0" });
    });
    rig.launch();
    let why = format!("{ID} needs notcho ^1.3.0; this is notcho {HOST}");
    assert_eq!(rig.entry(ID), Some((false, Some(why))));
}

#[test]
fn a_plugin_built_for_another_bridge_abi_is_refused_at_load() {
    let mut rig = rig(&[(ID, &[], true)], []);
    installed_by_a_newer_host(&rig, |m| m["build"]["abi"] = json!(BRIDGE_ABI + 1));
    rig.launch();
    let why = rig.entry(ID).unwrap().1.unwrap();
    let abi = BRIDGE_ABI + 1;
    assert_eq!(
        why,
        format!("{ID} was built for bridge ABI {abi}; this notcho supports ABI {BRIDGE_ABI}")
    );
    assert!(rig.loads().is_empty());
}

#[test]
fn a_plugin_without_a_build_section_is_refused_at_load() {
    let mut rig = rig(&[(ID, &[], true)], []);
    installed_by_a_newer_host(&rig, |m| {
        m.as_object_mut().unwrap().remove("build");
    });
    rig.launch();
    let why = rig.entry(ID).unwrap().1.unwrap();
    assert!(why.contains("has no build section"), "{why}");
    assert!(rig.loads().is_empty());
}

#[test]
fn re_enabling_a_refused_plugin_checks_it_again() {
    let mut rig = rig(&[(ID, &[], true)], []);
    installed_by_a_newer_host(&rig, |m| m["engines"] = json!({ "notcho": "^1.3.0" }));
    rig.launch();
    let effects = rig.manager.enable(ID, &mut rig.permissions, &*rig.timers);
    assert!(rig.loads().is_empty(), "{effects:?}");
    assert!(rig.entry(ID).unwrap().1.unwrap().contains("^1.3.0"));
}

#[test]
fn code_that_went_missing_reads_as_such() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.files.inner.remove(ID).unwrap();
    rig.launch();
    let why = rig.entry(ID).unwrap().1.unwrap();
    assert_eq!(why, "its installed code couldn't be read: it is missing");
}

#[test]
fn code_whose_files_fail_to_read_reads_as_such() {
    struct Unreadable(Arc<Files>);
    let mut rig = rig(&[(ID, &[], true)], []);
    // The registry and launch only list and read: route `code` to an I/O error.
    impl PluginFiles for Unreadable {
        fn replace(&self, id: &str, package: &Package) -> std::io::Result<()> {
            self.0.replace(id, package)
        }
        fn remove(&self, id: &str) -> std::io::Result<()> {
            self.0.remove(id)
        }
        fn installed(&self) -> std::io::Result<std::collections::BTreeSet<String>> {
            self.0.installed()
        }
        fn code(&self, _: &str) -> std::io::Result<Option<Code>> {
            Err(std::io::ErrorKind::PermissionDenied.into())
        }
        fn asset(&self, id: &str, path: &str) -> std::io::Result<Option<Vec<u8>>> {
            self.0.asset(id, path)
        }
        fn store(&self, id: &str) -> Arc<dyn KvStore> {
            self.0.store(id)
        }
    }
    let files = Arc::new(Unreadable(rig.files.clone()));
    let registry = Registry::load(
        rig.registry_store.clone(),
        &*files,
        &*rig.logger,
        &mut rig.permissions,
    )
    .unwrap();
    let lifecycle = Lifecycle::new(
        Arc::new(rig.engine.clone()),
        Arc::new(|_| {}),
        rig.clock.clone(),
        rig.logger.clone(),
    );
    let installer = Installer::new(HOST, rig.host.clone(), files.clone());
    rig.manager = Manager::new(
        files,
        registry,
        installer,
        lifecycle,
        context(),
        rig.logger.clone(),
    );
    rig.launch();
    let why = rig.entry(ID).unwrap().1.unwrap();
    assert!(
        why.starts_with("its installed code couldn't be read: "),
        "{why}"
    );
    assert_ne!(why, "its installed code couldn't be read: it is missing");
}

#[test]
fn a_store_that_cannot_be_read_at_start_is_a_crash_that_restarts() {
    let mut rig = rig(&[(ID, &["storage"], true)], []);
    *lock(&rig.files.flaky(ID).unreadable) = true;
    let effects = rig.launch();
    assert!(effects.contains(&Effect::Crashed {
        plugin: ID.to_owned(),
        error: KvError::UnsupportedVersion(9).to_string(),
        disabled: false,
    }));
    assert_eq!(
        rig.entry(ID),
        Some((true, None)),
        "one crash doesn't disable"
    );
    *lock(&rig.files.flaky(ID).unreadable) = false;
    rig.advance(BACKOFF[0]);
    assert!(rig.running(ID), "it restarts after its backoff");
}

// ---- Crashes and enabling ----------------------------------------------------------------------

/// Crashes `ID` three times in a row: its load fails each time.
fn crash_three_times(rig: &mut Rig) -> Vec<Effect> {
    let mut effects = rig.launch();
    effects.extend(rig.advance(BACKOFF[0]));
    effects.extend(rig.advance(BACKOFF[1]));
    effects
}

#[test]
fn three_crashes_disable_the_plugin_in_the_registry_with_the_error() {
    let mut rig = rig(&[(ID, &[], true)], [crash(), crash(), crash()]);
    let effects = crash_three_times(&mut rig);
    assert!(effects.contains(&Effect::Crashed {
        plugin: ID.to_owned(),
        error: "boom".to_owned(),
        disabled: true,
    }));
    assert_eq!(rig.entry(ID), Some((false, Some("boom".to_owned()))));
    assert!(!rig.running(ID));
}

#[test]
fn re_enabling_after_crashes_starts_it_with_fresh_counts() {
    let mut rig = rig(&[(ID, &[], true)], [crash(), crash(), crash(), crash()]);
    crash_three_times(&mut rig);
    let effects = rig.enable(ID).unwrap();
    assert_eq!(rig.entry(ID), Some((true, None)), "the error is cleared");
    assert!(
        effects.contains(&Effect::Crashed {
            plugin: ID.to_owned(),
            error: "boom".to_owned(),
            disabled: false,
        }),
        "a fourth crash right after is its first again: {effects:?}"
    );
    rig.advance(BACKOFF[0]);
    assert!(rig.running(ID));
    assert_eq!(rig.loads().len(), 5);
}

#[test]
fn re_enabling_at_the_cap_is_refused_and_starts_nothing() {
    let ids: Vec<String> = (0..MAX_ENABLED)
        .map(|n| format!("com.example.p{n:02}"))
        .collect();
    let mut plugins: Vec<(&str, &[&str], bool)> =
        ids.iter().map(|id| (id.as_str(), &[][..], true)).collect();
    plugins.push((ID, &[], false));
    let mut rig = rig(&plugins, []);
    let refused = rig.enable(ID).unwrap_err();
    assert!(
        matches!(
            refused,
            ManagerError::Registry(RegistryError::TooManyEnabled)
        ),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        RegistryError::TooManyEnabled.to_string()
    );
    assert!(!rig.running(ID));
}

#[test]
fn a_registry_that_cannot_save_the_crash_logs_it_and_the_plugin_stays_stopped() {
    let mut rig = rig(&[(ID, &[], true)], [crash(), crash(), crash()]);
    *lock(&rig.registry_store.unwritable) = true;
    crash_three_times(&mut rig);
    assert_eq!(rig.entry(ID), Some((true, None)), "nothing was saved");
    assert!(!rig.running(ID));
    let errors = rig.logged(Level::Error);
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("the crash couldn't be recorded: ")),
        "{errors:?}"
    );
}

#[test]
fn enabling_a_suspended_plugin_starts_it_again() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    for _ in 0..3 {
        rig.engine.send(Outbound::Failed(JobError::Interrupted));
        rig.pump();
    }
    assert!(!rig.running(ID), "suspended");
    assert_eq!(rig.entry(ID), Some((true, None)), "but not disabled");
    rig.enable(ID).unwrap();
    assert!(rig.running(ID));
}

#[test]
fn disabling_stops_the_plugin_after_its_on_unload() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    let effects = rig.disable(ID).unwrap();
    assert_eq!(effects, [stopped(ID)]);
    assert_eq!(rig.calls("onUnload").len(), 1);
    assert_eq!(rig.entry(ID), Some((false, None)));
    assert!(!rig.running(ID));
    assert!(rig.installed(ID), "disabling isn't uninstalling");
}

#[test]
fn enabling_while_its_on_unload_runs_starts_it_again_once_it_stopped() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    // Disable without pumping, so its onUnload is still out.
    rig.manager
        .disable(ID, &mut rig.permissions, &*rig.timers)
        .unwrap();
    assert!(rig.running(ID));
    assert_eq!(
        rig.enable(ID).unwrap(),
        [stopped(ID), loaded(ID), ready(ID)]
    );
    assert!(rig.running(ID), "started again");
    assert_eq!(rig.loads().len(), 2);
}

#[test]
fn enabling_an_unknown_plugin_is_refused() {
    let mut rig = rig(&[], []);
    assert!(matches!(
        rig.enable(ID),
        Err(ManagerError::Registry(RegistryError::NotInstalled(_)))
    ));
    assert!(matches!(
        rig.disable(ID),
        Err(ManagerError::Registry(RegistryError::NotInstalled(_)))
    ));
}

#[test]
fn an_installed_plugin_loads_with_its_message_catalogs_by_language() {
    let mut rig = rig(&[(ID, &[], true)], []);
    let mut with = package(ID, "1.0.0", &[]);
    with.assets.insert(
        "locales/en.json".into(),
        br#"{"hi":"Hello, {name}"}"#.to_vec(),
    );
    with.assets.insert("locales/fr.json".into(), b"{}".to_vec());
    rig.files.replace(ID, &with).unwrap();
    rig.launch();
    let info = &rig.on_loads()[0];
    assert_eq!(
        serde_json::to_value(&info.locales).unwrap(),
        json!({ "en": { "hi": "Hello, {name}" }, "fr": {} })
    );
}

/// `manifest` with a default locale of `fr` and a French name.
fn french(mut manifest: Json) -> Json {
    manifest["defaultLocale"] = json!("fr");
    manifest["localized"] = json!({ "fr": { "name": "Concentration" } });
    manifest
}

fn reading(languages: &[&str]) -> Preferences {
    Preferences {
        languages: languages.iter().map(|l| (*l).to_owned()).collect(),
        ..Preferences::default()
    }
}

#[test]
fn the_load_info_names_the_default_locale_and_the_list_names_it_in_the_users_language() {
    let mut rig = rig(&[], []);
    rig.install(&french(manifest(ID, "1.0.0", &[])), &[]);
    assert_eq!(rig.on_loads()[0].default_locale.as_deref(), Some("fr"));
    assert_eq!(rig.manager.plugins(&[])[0].name, "Focus");
    rig.manager.set_preferences(reading(&["fr-CA"]));
    assert_eq!(rig.manager.plugins(&[])[0].name, "Concentration");
}

#[test]
fn the_install_prompt_names_the_plugin_in_the_users_language() {
    let mut rig = rig(&[], []);
    rig.manager.set_preferences(reading(&["fr"]));
    rig.ask(&french(manifest(ID, "1.0.0", &[])));
    let names: Vec<String> = (rig.host.calls().into_iter())
        .filter_map(|call| match call {
            HostCall::Prompt(request) => Some(request.name),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["Concentration"]);
}

#[test]
fn a_side_loaded_plugin_loads_with_its_catalogs_and_one_without_has_none() {
    let mut rig = rig(&[], []);
    let assets = BTreeMap::from([("locales/de.json".to_owned(), br#"{"hi":"Hallo"}"#.to_vec())]);
    rig.manager
        .side_load(
            dev_code(DEV, "a", &[]),
            assets,
            &mut rig.permissions,
            &*rig.timers,
        )
        .unwrap();
    rig.side_load(dev_code("com.example.other", "b", &[]))
        .unwrap();
    let infos = rig.on_loads();
    assert_eq!(infos[0].locales["de"]["hi"], json!("Hallo"));
    assert!(infos[1].locales.is_empty());
    assert!(
        !serde_json::to_value(&infos[1])
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("locales")
    );
}

#[test]
fn a_crash_restart_gets_the_state_and_display_of_its_own_launch() {
    let mut rig = rig(&[(ID, &[], true)], [Ok(Json::Null), crash()]);
    rig.launch();
    rig.manager
        .set_surroundings(PublicState::Expanded, display(1920.0));
    rig.advance(BACKOFF[0]);
    let infos = rig.on_loads();
    assert_eq!(infos.len(), 2, "{infos:?}");
    assert_eq!(infos[1].state, PublicState::Expanded);
    assert_eq!(infos[1].display, display(1920.0));
    rig.disable(ID).unwrap();
    rig.enable(ID).unwrap();
    assert_eq!(
        rig.on_loads()[2].state,
        PublicState::Expanded,
        "a new start too"
    );
}

#[test]
fn a_crash_restart_after_a_preferences_change_loads_with_the_new_ones() {
    let mut rig = rig(&[(ID, &[], true)], [Ok(Json::Null), crash()]);
    rig.launch();
    rig.manager.set_preferences(reading(&["fr"]));
    rig.advance(BACKOFF[0]);
    let infos = rig.on_loads();
    assert_eq!(infos.len(), 2, "{infos:?}");
    assert_eq!(infos[1].preferences, reading(&["fr"]));
}

#[test]
fn a_start_after_the_platform_changes_runs_as_the_new_os() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    rig.manager.set_platform(Platform::Windows);
    rig.disable(ID).unwrap();
    rig.enable(ID).unwrap();
    let infos = rig.on_loads();
    let platforms: Vec<_> = infos.iter().map(|i| (i.platform, i.environment)).collect();
    assert_eq!(
        platforms,
        [
            (Platform::Macos, Environment::Test),
            (Platform::Windows, Environment::Test)
        ]
    );
}

// ---- Install and update ------------------------------------------------------------------------

#[test]
fn an_installed_plugin_is_recorded_enabled_and_started() {
    let mut rig = rig(&[], []);
    rig.launch();
    rig.install(&manifest(ID, "1.0.0", &["storage"]), &[Storage]);
    assert_eq!(rig.entry(ID), Some((true, None)));
    assert_eq!(rig.manager.registry().get(ID).unwrap().granted, [Storage]);
    assert!(rig.running(ID));
    assert_eq!(rig.loaded(), [bundle("1.0.0")]);
}

#[test]
fn one_installed_while_32_are_enabled_is_installed_disabled_and_not_started() {
    let ids: Vec<String> = (0..MAX_ENABLED)
        .map(|n| format!("com.example.p{n:02}"))
        .collect();
    let plugins: Vec<(&str, &[&str], bool)> =
        ids.iter().map(|id| (id.as_str(), &[][..], true)).collect();
    let mut rig = rig(&plugins, []);
    rig.install(&manifest(ID, "1.0.0", &[]), &[]);
    assert_eq!(rig.entry(ID), Some((false, None)));
    assert!(!rig.running(ID));
}

#[test]
fn an_update_of_a_running_plugin_stops_it_then_starts_the_new_code() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    let request = rig.ask(&manifest(ID, "2.0.0", &[]));
    let now = rig.clock.monotonic();
    let decision = PermissionDecision {
        request_id: request,
        granted: vec![],
    };
    let (installed, effects) = rig
        .manager
        .decide(decision, &mut rig.permissions, now, &*rig.timers)
        .unwrap();
    assert_eq!(installed.version, "2.0.0");
    assert_eq!(effects, [], "it waits for its onUnload");
    assert_eq!(rig.pump(), [stopped(ID), loaded(ID), ready(ID)]);
    assert_eq!(rig.calls("onUnload").len(), 1);
    assert_eq!(rig.loaded(), [bundle("1.0.0"), bundle("2.0.0")]);
    assert!(rig.running(ID));
}

#[test]
fn an_update_during_the_backoff_starts_the_new_code_at_once() {
    let mut rig = rig(&[(ID, &[], true)], [crash()]);
    rig.launch();
    assert!(!rig.running(ID));
    let effects = rig.install(&manifest(ID, "2.0.0", &[]), &[]);
    assert_eq!(effects, [stopped(ID), loaded(ID), ready(ID)]);
    assert_eq!(rig.loaded(), [bundle("1.0.0"), bundle("2.0.0")]);
    rig.advance(BACKOFF[0]);
    assert_eq!(rig.loads().len(), 2, "the old restart was cancelled");
}

#[test]
fn an_update_while_crash_disabled_stays_disabled_with_its_error() {
    let mut rig = rig(&[(ID, &[], true)], [crash(), crash(), crash()]);
    crash_three_times(&mut rig);
    rig.install(&manifest(ID, "2.0.0", &[]), &[]);
    assert_eq!(rig.entry(ID), Some((false, Some("boom".to_owned()))));
    assert!(!rig.running(ID));
    assert_eq!(rig.files.inner.get(ID).unwrap().code, bundle("2.0.0"));
}

#[test]
fn an_install_the_registry_cannot_save_is_an_error() {
    let mut rig = rig(&[], []);
    *lock(&rig.registry_store.unwritable) = true;
    let request = rig.ask(&manifest(ID, "1.0.0", &[]));
    let error = rig.decide(request, &[]).unwrap_err();
    assert!(
        matches!(error, ManagerError::Registry(RegistryError::Store(_))),
        "{error:?}"
    );
    assert!(!rig.running(ID));
    assert!(!rig.installed(ID), "no code without its grants stored");
}

impl Rig {
    fn stored_grants(&self, id: &str) -> Option<Vec<Permission>> {
        let entry = self.manager.registry().get(id)?;
        Some(entry.granted.clone())
    }
}

#[test]
fn an_update_the_registry_cannot_save_keeps_the_old_code_and_grants() {
    let mut rig = rig(&[(ID, &["storage"], true)], []);
    *lock(&rig.registry_store.unwritable) = true;
    let request = rig.ask(&manifest(ID, "2.0.0", &["storage"]));
    assert!(rig.decide(request, &[]).is_err());
    assert_eq!(rig.files.inner.get(ID).unwrap().code, bundle("1.0.0"));
    assert_eq!(rig.permissions.granted(ID), [Storage]);
    assert_eq!(rig.stored_grants(ID), Some(vec![Storage]));
}

#[test]
fn an_update_that_cannot_be_copied_keeps_the_old_grants_stored() {
    let mut rig = rig(&[(ID, &["storage"], true)], []);
    rig.files.inner.set_full(true);
    let request = rig.ask(&manifest(ID, "2.0.0", &["storage"]));
    let error = rig.decide(request, &[]).unwrap_err();
    assert!(
        matches!(error, ManagerError::Install(InstallError::Copy { .. })),
        "{error:?}"
    );
    assert_eq!(rig.files.inner.get(ID).unwrap().code, bundle("1.0.0"));
    assert_eq!(rig.permissions.granted(ID), [Storage]);
    assert_eq!(rig.stored_grants(ID), Some(vec![Storage]), "put back");
}

#[test]
fn an_install_that_cannot_be_copied_leaves_no_registry_entry() {
    let mut rig = rig(&[], []);
    rig.files.inner.set_full(true);
    let request = rig.ask(&manifest(ID, "1.0.0", &[]));
    assert!(rig.decide(request, &[]).is_err());
    assert_eq!(rig.entry(ID), None);
    assert!(rig.logged(Level::Error).is_empty());
}

#[test]
fn a_registry_that_cannot_be_put_back_is_logged() {
    let mut rig = rig(&[], []);
    rig.files.inner.set_full(true);
    let request = rig.ask(&manifest(ID, "1.0.0", &[]));
    let registry_store = Arc::clone(&rig.registry_store);
    // Fail the put-back only: the copy, after the first save, makes the store unwritable.
    rig.files
        .fail_with(move || *lock(&registry_store.unwritable) = true);
    assert!(rig.decide(request, &[]).is_err());
    assert_eq!(
        rig.logged(Level::Error).len(),
        1,
        "{:?}",
        rig.logged(Level::Error)
    );
}

#[test]
fn a_failed_install_is_an_error() {
    let mut rig = rig(&[], []);
    let error = rig.decide(RequestId(99), &[]).unwrap_err();
    assert_eq!(
        error.to_string(),
        "no install is waiting for permission request 99"
    );
}

// ---- Uninstall ---------------------------------------------------------------------------------

#[test]
fn uninstalling_a_running_plugin_removes_it_once_its_on_unload_answered() {
    let mut rig = rig(&[(ID, &["storage"], true), (OTHER, &[], true)], []);
    rig.launch();
    let effects = rig
        .manager
        .uninstall(ID, &mut rig.permissions, &*rig.timers)
        .unwrap();
    assert_eq!(effects, []);
    assert!(rig.installed(ID), "onUnload may still use its storage");
    assert_eq!(rig.pump(), [stopped(ID)]);
    assert!(!rig.installed(ID));
    assert_eq!(rig.entry(ID), None);
    assert_eq!(rig.permissions.granted(ID), []);
    assert!(rig.running(OTHER), "others run on");
}

#[test]
fn a_hung_on_unload_is_cut_off_after_one_second_and_the_plugin_removed() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    rig.manager
        .uninstall(ID, &mut rig.permissions, &*rig.timers)
        .unwrap();
    lock(&rig.posted).clear(); // its onUnload never answers
    rig.advance(UNLOAD_TIMEOUT - Duration::from_millis(1));
    assert!(rig.installed(ID));
    assert_eq!(rig.advance(Duration::from_millis(1)), [stopped(ID)]);
    assert!(!rig.installed(ID));
    assert_eq!(rig.entry(ID), None);
}

#[test]
fn uninstalling_a_stopped_plugin_removes_it_at_once() {
    let mut rig = rig(&[(ID, &["storage"], false)], []);
    rig.launch();
    assert_eq!(rig.uninstall(ID).unwrap(), []);
    assert!(!rig.installed(ID));
    assert_eq!(rig.entry(ID), None);
    assert_eq!(rig.permissions.granted(ID), []);
}

#[test]
fn uninstalling_during_the_backoff_removes_it_and_it_never_restarts() {
    let mut rig = rig(&[(ID, &[], true)], [crash()]);
    rig.launch();
    assert_eq!(rig.uninstall(ID).unwrap(), [stopped(ID)]);
    assert!(!rig.installed(ID));
    rig.advance(BACKOFF[0]);
    assert_eq!(rig.loads().len(), 1);
}

#[test]
fn uninstalling_during_on_load_stops_it_at_once() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.manager.launch(&mut rig.permissions, &*rig.timers);
    assert!(rig.running(ID), "loading: its onLoad isn't answered yet");
    assert_eq!(rig.uninstall(ID).unwrap(), [stopped(ID)]);
    assert!(!rig.installed(ID));
    assert_eq!(rig.calls("onUnload").len(), 0);
}

#[test]
fn uninstalling_cancels_a_waiting_update_of_the_same_plugin() {
    let mut rig = rig(&[(ID, &[], false)], []);
    let request = rig.ask(&manifest(ID, "2.0.0", &[]));
    rig.uninstall(ID).unwrap();
    assert_eq!(rig.dismissed(), [request]);
    assert!(rig.decide(request, &[]).is_err());
    assert!(!rig.installed(ID));
}

#[test]
fn an_install_while_the_plugin_is_being_uninstalled_is_refused_until_it_is_removed() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    rig.manager
        .uninstall(ID, &mut rig.permissions, &*rig.timers)
        .unwrap();
    let update = manifest(ID, "2.0.0", &[]);
    assert_eq!(
        rig.try_ask(&update),
        Err(InstallError::Uninstalling(ID.to_owned()))
    );
    assert_eq!(rig.prompts(), []);
    assert_eq!(rig.pump(), [stopped(ID)]);
    assert!(!rig.installed(ID));
    let request = rig.ask(&update);
    rig.decide(request, &[]).unwrap();
    assert!(
        rig.installed(ID),
        "installed afresh once the uninstall finished"
    );
}

#[test]
fn uninstalling_while_an_update_waits_to_restart_removes_it() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    let request = rig.ask(&manifest(ID, "2.0.0", &[]));
    let now = rig.clock.monotonic();
    let decision = PermissionDecision {
        request_id: request,
        granted: vec![],
    };
    rig.manager
        .decide(decision, &mut rig.permissions, now, &*rig.timers)
        .unwrap();
    rig.uninstall(ID).unwrap();
    assert!(!rig.installed(ID));
    assert!(!rig.running(ID), "the update doesn't start");
    assert_eq!(rig.loads().len(), 1);
}

#[test]
fn locked_files_fail_the_uninstall_and_keep_the_plugin() {
    let mut rig = rig(&[(ID, &["storage"], false)], []);
    rig.files.inner.set_locked(true);
    let error = rig.uninstall(ID).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("{ID} couldn't be removed (locked); nothing was changed")
    );
    assert!(rig.installed(ID));
    assert_eq!(rig.entry(ID), Some((false, None)));
}

#[test]
fn locked_files_after_the_stop_are_reported_and_keep_the_plugin() {
    let mut rig = rig(&[(ID, &["storage"], true)], []);
    rig.launch();
    rig.files.inner.set_locked(true);
    let effects = rig.uninstall(ID).unwrap();
    assert_eq!(
        notices(&effects),
        [HostNotice {
            severity: Severity::Error,
            plugin: Some(ID.to_owned()),
            message: format!("{ID} couldn't be removed (locked); nothing was changed"),
        }]
    );
    assert!(rig.installed(ID));
    assert_eq!(rig.entry(ID), Some((true, None)));
    assert_eq!(rig.permissions.granted(ID), [Storage]);
}

#[test]
fn a_registry_that_cannot_forget_the_plugin_logs_it_and_load_drops_it_later() {
    let mut rig = rig(&[(ID, &[], false)], []);
    *lock(&rig.registry_store.unwritable) = true;
    rig.uninstall(ID).unwrap();
    assert!(!rig.installed(ID));
    let errors = rig.logged(Level::Error);
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("the uninstall couldn't be recorded: ")),
        "{errors:?}"
    );
}

#[test]
fn an_unanswered_install_prompt_is_cancelled_at_its_deadline() {
    let mut rig = rig(&[], []);
    let request = rig.ask(&manifest(ID, "1.0.0", &[]));
    assert_eq!(rig.advance(PROMPT_TIMEOUT - Duration::from_millis(1)), []);
    assert_eq!(rig.dismissed(), []);
    assert_eq!(rig.advance(Duration::from_millis(1)), []);
    assert_eq!(rig.dismissed(), [request]);
    assert!(rig.decide(request, &[]).is_err(), "too late");
}

#[test]
fn each_prompt_times_out_at_its_own_deadline_and_an_answered_one_never() {
    let mut rig = rig(&[], []);
    let half = PROMPT_TIMEOUT / 2;
    let answered = rig.ask(&manifest(ID, "1.0.0", &[]));
    rig.advance(half);
    let first = rig.ask(&manifest(OTHER, "1.0.0", &[]));
    rig.decide(answered, &[]).unwrap();
    rig.advance(half);
    assert_eq!(rig.dismissed(), [], "the answered one is gone");
    let second = rig.ask(&manifest("com.example.third", "1.0.0", &[]));
    rig.advance(half);
    assert_eq!(rig.dismissed(), [first]);
    rig.advance(half);
    assert_eq!(rig.dismissed(), [first, second]);
    assert_eq!(rig.timers.next_deadline(), None, "nothing left to wait for");
}

#[test]
fn a_declined_install_records_nothing_and_the_next_one_times_out_on_its_own() {
    let mut rig = rig(&[], []);
    let half = PROMPT_TIMEOUT / 2;
    let declined = rig.ask(&manifest(ID, "1.0.0", &[]));
    rig.ask(&manifest(ID, "2.0.0", &[]));
    rig.advance(half);
    let now = rig.clock.monotonic();
    rig.manager.decline(declined, now, &*rig.timers).unwrap();
    assert!(rig.manager.registry().get(ID).is_none(), "nothing recorded");
    let next = *rig.prompts().last().unwrap();
    assert_ne!(next, declined, "the waiting install is asked");
    rig.advance(half);
    assert_eq!(
        rig.dismissed(),
        [],
        "the next prompt has its own 10 minutes"
    );
    rig.advance(half);
    assert_eq!(rig.dismissed(), [next]);
    assert_eq!(
        rig.manager
            .decline(declined, rig.clock.monotonic(), &*rig.timers),
        Err(InstallError::UnknownRequest(declined))
    );
}

#[test]
fn unknown_timers_are_not_the_managers() {
    let mut rig = rig(&[], []);
    let timer = rig.timers.set_timeout(Duration::from_secs(1));
    assert_eq!(
        rig.manager
            .on_timer(timer, &mut rig.permissions, Duration::ZERO, &*rig.timers),
        None
    );
}

// ---- Manifests for the driver (T-807e) ---------------------------------------------------------

#[test]
fn a_started_plugin_s_manifest_is_known_until_it_is_uninstalled() {
    let mut rig = rig(&[(ID, &[], true), ("com.example.off", &[], false)], []);
    assert!(rig.manager.manifest(ID).is_none(), "not started yet");
    rig.launch();
    let manifest = rig.manager.manifest(ID).expect("started");
    assert_eq!(manifest.category(), Category::Widget);
    assert_eq!(manifest.presentation(), Presentation::OnDemand);
    assert!(rig.manager.manifest("com.example.off").is_none());
    rig.uninstall(ID).unwrap();
    rig.pump();
    assert!(rig.manager.manifest(ID).is_none(), "uninstalled");
}

// ---- Side-loading (T-807f, NOT-248) ------------------------------------------------------------

const DEV: &str = "com.example.dev";

/// A developer build of `id`: its manifest, bundle and source map, as a dev server streams them.
fn dev_code(id: &str, build: &str, permissions: &[&str]) -> Code {
    let mut manifest = manifest(id, "0.1.0", permissions);
    if permissions.contains(&"network") {
        manifest["network"] = json!({ "hosts": ["api.example.com"] });
    }
    Code {
        manifest: manifest.to_string(),
        bundle: format!("export default {{}}; // {build}"),
        source_map: Some(format!("{{\"version\":3}} // {build}")),
    }
}

impl Rig {
    fn side_load(&mut self, code: Code) -> Result<Vec<Effect>, SideLoadError> {
        let mut effects =
            self.manager
                .side_load(code, BTreeMap::new(), &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    fn reload(&mut self, code: Code) -> Result<Vec<Effect>, SideLoadError> {
        let mut effects = self
            .manager
            .reload(code, &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    /// A hot restart: a reload whose new build starts without the old one's keyed stores.
    fn restart(&mut self, code: Code) -> Result<Vec<Effect>, SideLoadError> {
        let mut effects = self
            .manager
            .reload(code, &mut self.permissions, &*self.timers)?;
        self.manager.lifecycle().start_fresh(DEV);
        effects.extend(self.pump());
        Ok(effects)
    }

    fn unload(&mut self, id: &str) -> Result<Vec<Effect>, SideLoadError> {
        let mut effects = self
            .manager
            .unload(id, &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    /// The generation of every `onLoad`, in order.
    fn generations(&self) -> Vec<u32> {
        self.on_loads().iter().map(|info| info.generation).collect()
    }
}

#[test]
fn a_side_loaded_plugin_starts_from_its_code_without_being_installed() {
    let mut rig = rig(&[], []);
    let effects = rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    assert_eq!(effects, [loaded(DEV), ready(DEV)]);
    let [load] = rig.loads().try_into().unwrap();
    assert_eq!(load.plugin, DEV);
    assert_eq!(load.bundle, "export default {}; // a");
    assert_eq!(
        load.source_map.as_deref(),
        Some("{\"version\":3} // a"),
        "developer mode keeps the source map"
    );
    assert_eq!(rig.on_loads()[0].plugin.version, "0.1.0");
    assert!(rig.running(DEV));
    assert!(!rig.installed(DEV), "nothing is written");
    assert_eq!(rig.entry(DEV), None, "nor registered");
    assert!(
        rig.manager.manifest(DEV).is_some(),
        "the driver can stage it"
    );
}

#[test]
fn a_side_loaded_plugin_checks_its_frames_strictly() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    let twin = json!({ "type": "Text", "props": { "value": "x" }, "key": "k" });
    let frame = json!({
        "revision": 1,
        "slots": { "expanded": { "type": "Stack", "props": {}, "children": [twin, twin] } },
    });
    rig.engine.send(Outbound::render(frame.clone()));
    let refused = rig.pump();
    assert!(
        matches!(&refused[..], [Effect::Port(HostCall::Notify(n))] if n.message.contains("duplicate key")),
        "developer mode refuses a duplicate key: {refused:?}"
    );
    // The installed plugin, started first, sent from its own sandbox in production mode.
    let installed = rig.manager.on_event(
        PluginEvent {
            plugin: ID.to_owned(),
            generation: 1,
            sent: notcho_core::lifecycle::Sent::Outbound(Outbound::render(frame)),
        },
        &mut rig.permissions,
        &*rig.timers,
    );
    assert!(
        matches!(&installed[..], [Effect::Rendered(_)]),
        "production recovers: {installed:?}"
    );
}

#[test]
fn a_side_loaded_plugin_may_fetch_localhost() {
    let mut rig = rig(&[], []);
    rig.side_load(dev_code(DEV, "a", &["network"])).unwrap();
    rig.permissions.set_grants(DEV, vec![Network]);
    let args =
        json!({ "method": "GET", "url": "http://localhost:8080/x", "headers": [], "body": "" });
    rig.engine.send(Outbound::Call {
        id: RequestId(1),
        api: notcho_protocol::bridge::HostApi::Fetch,
        args,
    });
    rig.pump();
    let sent = rig.localhost.requests();
    assert_eq!(sent.len(), 1, "developer mode reaches this machine");
    assert_eq!(sent[0].url.as_str(), "http://localhost:8080/x");
}

#[test]
fn a_side_loaded_plugin_is_granted_nothing_it_declares_until_the_user_grants_it() {
    let mut rig = rig(&[], []);
    rig.side_load(dev_code(DEV, "a", &["network"])).unwrap();
    assert_eq!(rig.on_loads()[0].granted, [], "a side-load grants nothing");
    let args =
        json!({ "method": "GET", "url": "http://localhost:8080/x", "headers": [], "body": "" });
    rig.engine.send(Outbound::Call {
        id: RequestId(1),
        api: notcho_protocol::bridge::HostApi::Fetch,
        args,
    });
    rig.pump();
    assert!(rig.localhost.requests().is_empty(), "nothing is sent");
    assert!(
        rig.engine.jobs().iter().any(|job| matches!(
            job,
            FakeJob::Reply(RequestId(1), Err(e))
                if e.name == notcho_protocol::bridge::HostErrorName::PermissionDeniedError
        )),
        "the call is denied"
    );
}

#[test]
fn a_side_loaded_plugin_declaring_storage_gets_its_store() {
    let mut rig = rig(&[], []);
    rig.files
        .flaky(DEV)
        .inner
        .flush(&Entries::from([("k".to_owned(), json!(1))]))
        .unwrap();
    rig.side_load(dev_code(DEV, "a", &["storage"])).unwrap();
    let storage = rig.on_loads()[0]
        .storage
        .clone()
        .expect("it declares storage");
    assert_eq!(storage.values["k"], json!(1));
}

#[test]
fn an_invalid_side_load_is_refused_as_an_install_would_be() {
    let mut rig = rig(&[], []);
    let mut code = dev_code(DEV, "a", &[]);
    code.manifest = "{}".to_owned();
    let refused = rig.side_load(code).unwrap_err();
    assert!(
        matches!(refused, SideLoadError::Invalid(InstallError::Manifest(_))),
        "{refused:?}"
    );
    let mut needs_newer = manifest(DEV, "0.1.0", &[]);
    needs_newer["engines"] = json!({ "notcho": "^2.0.0" });
    let code = Code {
        manifest: needs_newer.to_string(),
        ..dev_code(DEV, "a", &[])
    };
    let refused = rig.side_load(code).unwrap_err();
    assert!(
        matches!(
            refused,
            SideLoadError::Invalid(InstallError::Engines { .. })
        ),
        "{refused:?}"
    );
    assert!(refused.to_string().contains("^2.0.0"), "{refused}");
    assert!(rig.loads().is_empty());
}

#[test]
fn a_side_load_names_an_engines_mismatch_before_a_value_this_version_lacks() {
    let mut rig = rig(&[], []);
    let mut newer = manifest(DEV, "0.1.0", &[]);
    newer["category"] = json!("game");
    newer["engines"] = json!({ "notcho": "^2.0.0" });
    let code = Code {
        manifest: newer.to_string(),
        ..dev_code(DEV, "a", &[])
    };
    let refused = rig.side_load(code).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!("{DEV} needs notcho ^2.0.0; this is notcho {HOST}")
    );
}

#[test]
fn a_side_load_skips_the_bridge_abi_check() {
    let mut rig = rig(&[], []);
    let mut unbuilt = manifest(DEV, "0.1.0", &[]);
    unbuilt.as_object_mut().unwrap().remove("build");
    let code = Code {
        manifest: unbuilt.to_string(),
        ..dev_code(DEV, "a", &[])
    };
    rig.side_load(code).unwrap();
    assert_eq!(rig.loads().len(), 1);
}

#[test]
fn a_side_load_s_manifest_warnings_are_logged() {
    let mut rig = rig(&[], []);
    let mut extra = manifest(DEV, "0.1.0", &[]);
    extra["unknownField"] = json!(true);
    let code = Code {
        manifest: extra.to_string(),
        ..dev_code(DEV, "a", &[])
    };
    rig.side_load(code).unwrap();
    let warned = rig.logged(Level::Warn);
    assert!(
        warned.iter().any(|w| w.contains("unknownField")),
        "{warned:?}"
    );
}

#[test]
fn side_loading_an_id_already_side_loaded_is_refused() {
    let mut rig = rig(&[], []);
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    let refused = rig.side_load(dev_code(DEV, "b", &[])).unwrap_err();
    assert!(matches!(&refused, SideLoadError::AlreadyLoaded(id) if id == DEV));
    assert!(refused.to_string().contains(DEV), "{refused}");
    assert_eq!(rig.loads().len(), 1);
}

#[test]
fn a_side_loaded_plugin_that_fails_stops_without_restarting() {
    let mut rig = rig(&[], [crash()]);
    let effects = rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    assert!(
        effects.contains(&Effect::Crashed {
            plugin: DEV.to_owned(),
            error: "boom".to_owned(),
            disabled: false,
        }),
        "{effects:?}"
    );
    let notices: Vec<_> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Port(HostCall::Notify(n)) => Some(n.message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices,
        [format!("{DEV} crashed: boom; reload it to run it again")]
    );
    rig.advance(BACKOFF[2]);
    assert_eq!(rig.loads().len(), 1, "no backoff restart in developer mode");
    assert!(!rig.running(DEV));
    assert_eq!(rig.entry(DEV), None);
    rig.reload(dev_code(DEV, "b", &[])).unwrap();
    assert!(rig.running(DEV), "a reload runs the fixed build");
}

#[test]
fn a_reload_stops_the_old_build_and_starts_the_new_one_with_the_next_generation() {
    let mut rig = rig(&[], []);
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    let effects = rig.reload(dev_code(DEV, "b", &[])).unwrap();
    assert_eq!(
        effects,
        [
            Effect::Stopped(DEV.to_owned()),
            Effect::Loaded(DEV.to_owned()),
            ready(DEV)
        ]
    );
    assert_eq!(
        rig.calls("onUnload").len(),
        1,
        "the old build unloads first"
    );
    assert_eq!(rig.loaded()[1], "export default {}; // b");
    assert_eq!(rig.generations(), [1, 2], "handler ids never repeat");
}

/// The fake's outcomes for a side-load whose `onUnload` answers `kept`: load, `onLoad`, then it.
fn unloads_with(kept: Json) -> Vec<Result<Json, JobError>> {
    vec![Ok(Json::Null), Ok(Json::Null), Ok(kept)]
}

#[test]
fn a_reload_hands_the_new_build_the_keyed_store_values_the_old_one_unloaded_with() {
    let mut rig = rig(&[], unloads_with(json!({ "count": 3 })));
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    rig.reload(dev_code(DEV, "b", &[])).unwrap();
    let stores: Vec<_> = rig.on_loads().into_iter().map(|info| info.stores).collect();
    let kept = json!({ "count": 3 }).as_object().cloned();
    assert_eq!(stores, [None, kept], "a first load has none");
    rig.reload(dev_code(DEV, "c", &[])).unwrap();
    assert_eq!(
        rig.on_loads()[2].stores,
        None,
        "each reload hands over only what the last unload answered"
    );
}

#[test]
fn a_hot_restart_hands_the_new_build_nothing_and_the_reload_after_it_what_it_kept() {
    let kept = json!({ "count": 3 });
    let mut rig = rig(
        &[],
        [unloads_with(kept.clone()), unloads_with(kept.clone())].concat(),
    );
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    rig.restart(dev_code(DEV, "b", &[])).unwrap();
    assert_eq!(rig.on_loads()[1].stores, None, "a restart starts afresh");
    rig.reload(dev_code(DEV, "c", &[])).unwrap();
    assert_eq!(
        rig.on_loads()[2].stores,
        kept.as_object().cloned(),
        "the restart's mark lasts one load"
    );
}

#[test]
fn an_unload_that_answers_no_object_hands_over_no_store_values() {
    let mut rig = rig(&[], unloads_with(json!(null)));
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    rig.reload(dev_code(DEV, "b", &[])).unwrap();
    assert_eq!(rig.on_loads()[1].stores, None);
}

#[test]
fn an_installed_copy_that_starts_after_an_unload_gets_no_store_values() {
    // The installed copy loads and unloads, the side-load loads, then unloads with a value.
    let mut outcomes = vec![Ok(Json::Null); 5];
    outcomes.push(Ok(json!({ "count": 1 })));
    let mut rig = rig(&[(DEV, &[], true)], outcomes);
    rig.launch();
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    rig.unload(DEV).unwrap();
    assert!(rig.running(DEV), "the installed copy runs again");
    assert!(rig.on_loads().iter().all(|info| info.stores.is_none()));
}

#[test]
fn what_an_installed_copy_unloads_with_is_not_kept_for_a_side_load_that_takes_its_place() {
    let mut outcomes = vec![Ok(Json::Null); 2];
    outcomes.push(Ok(json!({ "count": 1 })));
    let mut rig = rig(&[(DEV, &[], true)], outcomes);
    rig.launch();
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    let infos = rig.on_loads();
    assert_eq!(infos.len(), 2, "{infos:?}");
    assert_eq!(infos[1].stores, None);
}

#[test]
fn reloading_or_unloading_what_was_not_side_loaded_is_refused() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    let refused = rig.reload(dev_code(DEV, "a", &[])).unwrap_err();
    assert!(matches!(&refused, SideLoadError::NotLoaded(id) if id == DEV));
    assert!(refused.to_string().contains(DEV), "{refused}");
    let refused = rig.unload(ID).unwrap_err();
    assert!(
        matches!(&refused, SideLoadError::NotLoaded(id) if id == ID),
        "an installed plugin isn't unloaded this way"
    );
    assert!(rig.running(ID));
    let mut code = dev_code(DEV, "a", &[]);
    code.manifest = "{}".to_owned();
    assert!(matches!(
        rig.reload(code).unwrap_err(),
        SideLoadError::Invalid(_)
    ));
}

#[test]
fn an_unloaded_plugin_stops_and_can_be_side_loaded_again() {
    let mut rig = rig(&[], []);
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    let effects = rig.unload(DEV).unwrap();
    assert_eq!(effects, [Effect::Stopped(DEV.to_owned())]);
    assert_eq!(rig.calls("onUnload").len(), 1);
    assert!(!rig.running(DEV));
    assert!(rig.manager.manifest(DEV).is_none());
    assert!(matches!(
        rig.unload(DEV).unwrap_err(),
        SideLoadError::NotLoaded(_)
    ));
    rig.side_load(dev_code(DEV, "b", &[])).unwrap();
    assert!(rig.running(DEV));
}

#[test]
fn a_side_load_while_the_old_build_unloads_starts_once_it_has_stopped() {
    let mut rig = rig(&[], []);
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    rig.manager
        .unload(DEV, &mut rig.permissions, &*rig.timers)
        .unwrap();
    let started = rig
        .manager
        .side_load(
            dev_code(DEV, "b", &[]),
            BTreeMap::new(),
            &mut rig.permissions,
            &*rig.timers,
        )
        .unwrap();
    assert_eq!(started, [], "it waits for the old build's onUnload");
    let effects = rig.pump();
    assert_eq!(
        effects,
        [
            Effect::Stopped(DEV.to_owned()),
            Effect::Loaded(DEV.to_owned()),
            ready(DEV)
        ]
    );
    assert_eq!(rig.loaded()[1], "export default {}; // b");
}

#[test]
fn a_side_load_replaces_the_installed_plugin_of_its_id_until_it_is_unloaded() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    let effects = rig.side_load(dev_code(ID, "dev", &[])).unwrap();
    assert_eq!(
        effects,
        [
            Effect::Stopped(ID.to_owned()),
            Effect::Loaded(ID.to_owned()),
            ready(ID)
        ]
    );
    assert_eq!(rig.loaded()[1], "export default {}; // dev");
    assert_eq!(
        rig.entry(ID),
        Some((true, None)),
        "the install is untouched"
    );
    rig.unload(ID).unwrap();
    assert_eq!(
        rig.loaded()[2],
        bundle("1.0.0"),
        "the enabled install runs again"
    );
    assert!(rig.running(ID));
}

#[test]
fn unloading_over_a_disabled_install_leaves_it_stopped() {
    let mut rig = rig(&[(ID, &[], false)], []);
    rig.side_load(dev_code(ID, "dev", &[])).unwrap();
    rig.unload(ID).unwrap();
    assert!(!rig.running(ID));
    assert_eq!(rig.loads().len(), 1);
}

// ---- Grants after the start (T-807f, NOT-248) ---------------------------------------------------

#[test]
fn grants_for_an_installed_plugin_are_stored() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.manager
        .grant(ID, vec![Storage], &mut rig.permissions)
        .unwrap();
    assert_eq!(rig.permissions.granted(ID), [Storage]);
    assert_eq!(rig.manager.registry().get(ID).unwrap().granted, [Storage]);
    *lock(&rig.registry_store.unwritable) = true;
    let refused = rig
        .manager
        .grant(ID, vec![], &mut rig.permissions)
        .unwrap_err();
    assert!(matches!(refused, RegistryError::Store(_)), "{refused:?}");
    assert_eq!(rig.permissions.granted(ID), [Storage], "nothing changed");
}

#[test]
fn a_running_plugin_hears_its_grants_changed_installed_or_side_loaded() {
    let mut rig = rig(&[(ID, &["storage"], true)], []);
    rig.launch();
    rig.side_load(dev_code(DEV, "dev", &["notch.alert"]))
        .unwrap();
    rig.manager.grant(ID, vec![], &mut rig.permissions).unwrap();
    rig.manager
        .grant(DEV, vec![NotchAlert], &mut rig.permissions)
        .unwrap();
    assert_eq!(
        rig.calls("onPermissionsChange"),
        [vec![json!([])], vec![json!(["notch.alert"])]]
    );
}

#[test]
fn grants_for_any_other_plugin_are_kept_in_memory() {
    let mut rig = rig(&[], []);
    rig.manager
        .grant(DEV, vec![NotchAlert], &mut rig.permissions)
        .unwrap();
    assert_eq!(rig.permissions.granted(DEV), [NotchAlert]);
    assert_eq!(rig.entry(DEV), None);
}

#[test]
fn a_side_load_of_a_plugin_being_uninstalled_is_refused() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    rig.manager
        .uninstall(ID, &mut rig.permissions, &*rig.timers)
        .unwrap();
    let refused = rig.side_load(dev_code(ID, "dev", &[])).unwrap_err();
    assert!(
        matches!(
            refused,
            SideLoadError::Invalid(InstallError::Uninstalling(_))
        ),
        "{refused:?}"
    );
    rig.pump();
    assert!(!rig.running(ID));
    rig.side_load(dev_code(ID, "dev", &[])).unwrap();
    assert!(rig.running(ID), "once it is gone");
}

fn png(side: u32) -> Vec<u8> {
    let mut png = Cursor::new(Vec::new());
    image::RgbaImage::new(side, side)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

const COVER: &str = "assets/cover.png";

/// A frame showing the package image `COVER`.
fn cover_frame() -> Json {
    json!({
        "revision": 1,
        "slots": { "expanded": { "type": "Image", "props": { "src": COVER } } },
    })
}

/// The sides of the `COVER` images handed to hosts in `effects`.
fn covers(effects: &[Effect]) -> Vec<u32> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Port(HostCall::Image { src, image, .. }) if src == COVER => Some(image.width),
            _ => None,
        })
        .collect()
}

impl Rig {
    fn load_dev(
        &mut self,
        code: Code,
        assets: &[(&str, Vec<u8>)],
    ) -> Result<Vec<Effect>, SideLoadError> {
        let assets = assets.iter().map(|(p, b)| ((*p).to_owned(), b.clone()));
        let mut effects =
            self.manager
                .load_dev(code, assets.collect(), &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    fn show_cover(&mut self) -> Vec<u32> {
        self.engine.send(Outbound::render(cover_frame()));
        covers(&self.pump())
    }
}

#[test]
fn a_dev_load_shows_its_streamed_images_not_the_installed_ones() {
    let mut rig = rig(&[(ID, &[], true)], []);
    let mut installed = package(ID, "1.0.0", &[]);
    installed.assets.insert(COVER.into(), png(1));
    rig.files.inner.replace(ID, &installed).unwrap();
    rig.launch();
    rig.load_dev(dev_code(ID, "a", &[]), &[(COVER, png(2))])
        .unwrap();
    assert_eq!(rig.show_cover(), [2]);
}

#[test]
fn a_dev_load_of_a_loaded_id_reloads_it_with_its_changed_images() {
    let mut rig = rig(&[], []);
    rig.load_dev(dev_code(DEV, "a", &[]), &[(COVER, png(1))])
        .unwrap();
    assert_eq!(rig.show_cover(), [1]);
    rig.load_dev(dev_code(DEV, "b", &[]), &[(COVER, png(3))])
        .unwrap();
    assert_eq!(rig.show_cover(), [3]);
    assert_eq!(rig.generations().len(), 2, "reloaded, not refused");
    rig.load_dev(dev_code(DEV, "c", &[]), &[]).unwrap();
    assert_eq!(rig.show_cover(), [] as [u32; 0], "a removed image is gone");
}

#[test]
fn a_dev_load_is_held_to_the_package_rules() {
    let mut rig = rig(&[], []);
    let refused = |rig: &mut Rig, assets: &[(&str, Vec<u8>)]| match rig
        .load_dev(dev_code(DEV, "a", &[]), assets)
    {
        Err(SideLoadError::Invalid(InstallError::Package(error))) => error,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refused(&mut rig, &[("assets/notes.txt", b"x".to_vec())]),
        PackageError::UnexpectedFile("assets/notes.txt".into())
    );
    assert_eq!(
        refused(&mut rig, &[("index.js", b"x".to_vec())]),
        PackageError::UnexpectedFile("index.js".into()),
        "only images under assets/"
    );
    let many: Vec<_> = (0..498)
        .map(|i| (format!("assets/{i}.png"), Vec::new()))
        .collect();
    let many: Vec<_> = many.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
    assert_eq!(refused(&mut rig, &many), PackageError::TooManyEntries(501));
    let big = vec![0; 50 * 1024 * 1024];
    assert_eq!(
        refused(&mut rig, &[(COVER, big)]),
        PackageError::UncompressedTooLarge
    );
    assert!(!rig.running(DEV));
    rig.load_dev(dev_code(DEV, "a", &[]), &many[..497]).unwrap();
    assert!(
        rig.running(DEV),
        "500 entries with the code and the source map"
    );
}

#[test]
fn a_side_load_is_held_to_the_package_rules_too() {
    let mut rig = rig(&[], []);
    let assets = BTreeMap::from([("assets/notes.txt".to_owned(), b"x".to_vec())]);
    let refused = rig
        .manager
        .side_load(
            dev_code(DEV, "a", &[]),
            assets,
            &mut rig.permissions,
            &*rig.timers,
        )
        .unwrap_err();
    assert!(matches!(
        refused,
        SideLoadError::Invalid(InstallError::Package(PackageError::UnexpectedFile(_)))
    ));
    assert!(!rig.running(DEV));
}

#[test]
fn an_installed_plugin_shows_its_package_images_and_its_side_load_does_not() {
    const COVER: &str = "assets/cover.png";
    let mut rig = rig(&[(ID, &[], true)], []);
    let mut installed = package(ID, "1.0.0", &[]);
    let mut png = Cursor::new(Vec::new());
    image::RgbaImage::new(1, 1)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    installed.assets.insert(COVER.into(), png.into_inner());
    rig.files.inner.replace(ID, &installed).unwrap();
    rig.launch();
    let frame = json!({
        "revision": 1,
        "slots": { "expanded": { "type": "Image", "props": { "src": COVER } } },
    });
    let shows = |effects: &[Effect]| {
        effects.iter().any(
            |effect| matches!(effect, Effect::Port(HostCall::Image { src, .. }) if src == COVER),
        )
    };
    rig.engine.send(Outbound::render(frame.clone()));
    let installed = rig.pump();
    assert!(shows(&installed), "{installed:?}");
    rig.side_load(dev_code(ID, "a", &[])).unwrap();
    rig.engine.send(Outbound::render(frame));
    let side_loaded = rig.pump();
    assert!(!shows(&side_loaded), "{side_loaded:?}");
}

// ---- The installed plugins, for Settings and the menu bar (T-1600a) ---------------------------

fn listed(rig: &Rig, order: &[&str]) -> Vec<String> {
    let order: Vec<String> = order.iter().map(|id| (*id).to_owned()).collect();
    let plugins = rig.manager.plugins(&order);
    plugins.into_iter().map(|plugin| plugin.id).collect()
}

#[test]
fn the_installed_plugins_say_what_settings_shows() {
    let mut rig = rig(
        &[
            (ID, &["storage", "clipboard.read"], true),
            (OTHER, &[], false),
        ],
        [],
    );
    rig.manager
        .grant(ID, vec![Storage], &mut rig.permissions)
        .unwrap();
    assert_eq!(
        rig.manager.plugins(&[]),
        [
            InstalledPlugin {
                id: ID.to_owned(),
                name: "Focus".to_owned(),
                version: "1.0.0".to_owned(),
                enabled: true,
                requested: vec![Storage, ClipboardRead],
                granted: vec![Storage],
                error: None,
                from: None,
                revoked: false,
                blocked: false,
                license: None,
                trial_days: None,
                token: None,
                device: None,
            },
            InstalledPlugin {
                id: OTHER.to_owned(),
                name: "Focus".to_owned(),
                version: "1.0.0".to_owned(),
                enabled: false,
                requested: vec![],
                granted: vec![],
                error: None,
                from: None,
                revoked: false,
                blocked: false,
                license: None,
                trial_days: None,
                token: None,
                device: None,
            },
        ]
    );
}

#[test]
fn the_installed_plugins_serialize_as_the_host_reads_them() {
    let rig = rig(&[(ID, &["clipboard.read"], true)], []);
    assert_eq!(
        serde_json::to_value(rig.manager.plugins(&[])).unwrap(),
        json!([{
            "id": ID, "name": "Focus", "version": "1.0.0", "enabled": true,
            "requested": ["clipboard.read"], "granted": ["clipboard.read"], "error": null,
            "revoked": false, "blocked": false
        }])
    );
}

#[test]
fn the_installed_plugins_follow_the_user_s_order_then_category_then_id() {
    let mut rig = rig(&[(OTHER, &[], false), (ID, &[], false)], []);
    for (id, category) in [
        ("com.example.a.media", "media"),
        ("com.example.a.ambient", "ambient"),
    ] {
        let mut categorized = manifest(id, "1.0.0", &[]);
        categorized["category"] = json!(category);
        rig.install(&categorized, &[]);
    }
    rig.install(&manifest("com.example.a.widget", "1.0.0", &[]), &[]);
    assert_eq!(
        listed(&rig, &[]),
        [
            "com.example.a.media",
            "com.example.a.widget",
            ID,
            OTHER,
            "com.example.a.ambient"
        ],
        "by category, then by id"
    );
    assert_eq!(
        listed(&rig, &[OTHER, "com.example.gone", ID]),
        [
            OTHER,
            ID,
            "com.example.a.media",
            "com.example.a.widget",
            "com.example.a.ambient"
        ],
        "the user's order first, ignoring what isn't installed"
    );
}

#[test]
fn a_plugin_whose_code_cannot_be_read_is_listed_by_its_id_with_why() {
    let mut broken = package(ID, "1.0.0", &["storage"]);
    broken.manifest = "{".to_owned();
    let mut rig = rig(&[(ID, &["storage"], true)], []);
    rig.files.inner.replace(ID, &broken).unwrap();
    let rebuilt = Manager::new(
        rig.files.clone(),
        Registry::load(
            rig.registry_store.clone(),
            &*rig.files,
            &*rig.logger,
            &mut rig.permissions,
        )
        .unwrap(),
        Installer::new(HOST, rig.host.clone(), rig.files.clone()),
        Lifecycle::new(
            Arc::new(rig.engine.clone()),
            Arc::new(|_| {}),
            rig.clock.clone(),
            rig.logger.clone(),
        ),
        context(),
        rig.logger.clone(),
    );
    rig.manager = rebuilt;
    rig.launch();
    let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
    assert_eq!((plugin.name.as_str(), plugin.version.as_str()), (ID, ""));
    assert_eq!(plugin.requested, []);
    assert_eq!(plugin.granted, [Storage]);
    assert!(!plugin.enabled);
    let why = plugin.error.expect("Settings shows why");
    assert!(
        why.starts_with("its installed code couldn't be read"),
        "{why}"
    );
}

#[test]
fn an_update_lists_the_new_version_and_an_uninstall_drops_it() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    rig.install(&manifest(ID, "2.0.0", &["storage"]), &[Storage]);
    let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
    assert_eq!(plugin.version, "2.0.0");
    assert_eq!(plugin.requested, [Storage]);
    rig.uninstall(ID).unwrap();
    assert_eq!(rig.manager.plugins(&[]), []);
}

mod signed {
    //! ADR 0031 through the manager: the registry pins the key, and a refused or failed update
    //! leaves the pin as it was.

    use super::*;
    use notcho_core::package::read_package_file_and_signature;
    use notcho_core::signature::{DeveloperKey, PublicKey, Revocation, revoke, sign};
    use notcho_core::trust::TrustError;

    pub(super) fn key(n: u8) -> DeveloperKey {
        DeveloperKey::from_seed([n; 32])
    }

    fn signed_zip(manifest: &Json, n: u8) -> Vec<u8> {
        let (package, _) =
            read_package_file_and_signature(&mut Cursor::new(zip(manifest))).unwrap();
        let version = manifest["version"].as_str().unwrap();
        let file = sign(&package, ID, version, &key(n));
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [
            ("notcho.json", package.manifest),
            ("index.js", package.code),
            ("notcho.sig", file.to_json()),
        ] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    impl Rig {
        pub(super) fn ask_signed(
            &mut self,
            version: &str,
            n: u8,
        ) -> Result<RequestId, InstallError> {
            let now = self.clock.monotonic();
            let file = &mut Cursor::new(signed_zip(&manifest(ID, version, &[]), n));
            self.manager
                .install(file, &self.permissions, now, &*self.timers)?;
            Ok(self.prompts().pop().expect("a prompt"))
        }

        fn developer(&self) -> Option<String> {
            self.manager
                .registry()
                .get(ID)
                .and_then(|e| e.developer.clone())
        }
    }

    #[test]
    fn a_signed_install_pins_its_key_and_an_unsigned_update_is_refused() {
        let mut rig = rig(&[], []);
        let request = rig.ask_signed("1.0.0", 1).unwrap();
        rig.decide(request, &[]).unwrap();
        assert_eq!(rig.developer(), Some(key(1).public().to_string()));
        assert_eq!(
            rig.try_ask(&manifest(ID, "2.0.0", &[])),
            Err(InstallError::Trust {
                plugin: ID.to_owned(),
                error: TrustError::Unsigned {
                    pinned: key(1).public()
                }
            })
        );
        assert_eq!(rig.files.inner.get(ID).unwrap().code, bundle("1.0.0"));
    }

    #[test]
    fn a_signed_update_that_cannot_be_copied_keeps_the_old_pin() {
        let mut rig = rig(&[(ID, &[], true)], []);
        rig.files.inner.set_full(true);
        let request = rig.ask_signed("2.0.0", 1).unwrap();
        assert!(rig.decide(request, &[]).is_err());
        assert_eq!(rig.developer(), None, "still unsigned");
    }

    #[test]
    fn a_revoked_key_in_the_registry_refuses_the_install() {
        let mut rig = rig(&[], []);
        rig.revoke(revoke(&key(1), &key(1).public())).unwrap();
        // A marketplace's revocation of another key, when the host knows none, is refused.
        assert!(rig.revoke(revoke(&key(9), &key(2).public())).is_err());
        assert_eq!(
            rig.ask_signed("1.0.0", 1),
            Err(InstallError::Trust {
                plugin: ID.to_owned(),
                error: TrustError::Revoked(key(1).public())
            })
        );
    }

    /// `rig`'s manager rebuilt with an installer that knows the marketplace of key 9.
    pub(super) fn with_market(rig: &mut Rig) -> Vec<(String, PublicKey)> {
        let market = vec![("notcho marketplace".to_owned(), key(9).public())];
        let installer = Installer::new(HOST, rig.host.clone(), rig.files.clone());
        rig.manager = Manager::new(
            rig.files.clone(),
            Registry::load(
                rig.registry_store.clone(),
                &*rig.files,
                &*rig.logger,
                &mut rig.permissions,
            )
            .unwrap(),
            installer.with_marketplaces(market.clone()),
            Lifecycle::new(
                Arc::new(rig.engine.clone()),
                Arc::new(|_| {}),
                rig.clock.clone(),
                rig.logger.clone(),
            ),
            context(),
            rig.logger.clone(),
        );
        market
    }

    impl Rig {
        fn revoke(&mut self, revocation: Revocation) -> Result<Vec<Effect>, ManagerError> {
            self.manager
                .revoke(revocation, &mut self.permissions, &*self.timers)
        }
    }

    #[test]
    fn the_installers_marketplaces_are_the_managers_and_may_revoke_any_key() {
        let mut rig = rig(&[], []);
        let market = with_market(&mut rig);
        assert_eq!(rig.manager.marketplaces(), market);
        rig.revoke(revoke(&key(9), &key(2).public())).unwrap();
    }

    /// `rig` with `ID` installed signed by key `n`, enabled.
    pub(super) fn installed_signed(rig: &mut Rig, n: u8) {
        let request = rig.ask_signed("1.0.0", n).unwrap();
        rig.decide(request, &[]).unwrap();
        let plugins = rig.manager.plugins(&[]);
        let plugin = plugins.iter().find(|p| p.id == ID).unwrap();
        assert!(plugin.enabled && !plugin.revoked);
    }

    #[test]
    fn a_marketplace_revocation_disables_the_plugins_its_key_signed() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        let effects = rig.revoke(revoke(&key(9), &key(2).public())).unwrap();
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert!(!plugin.enabled, "disabled");
        assert!(plugin.revoked, "and flagged in Settings");
        let notices: Vec<_> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Port(HostCall::Notify(notice)) => Some(notice.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(notices.len(), 1, "{effects:?}");
        assert_eq!(notices[0].severity, Severity::Warning);
        assert_eq!(notices[0].plugin.as_deref(), Some(ID));
        assert_eq!(
            notices[0].message.replace(['\u{2068}', '\u{2069}'], ""),
            "disabled: a marketplace revoked the key that signed it, which it does for malware; uninstall it in Settings"
        );

        // Kept once: the user may enable it again, and the same revocation changes nothing.
        rig.manager
            .enable(ID, &mut rig.permissions, &*rig.timers)
            .unwrap();
        assert!(
            rig.revoke(revoke(&key(9), &key(2).public()))
                .unwrap()
                .is_empty()
        );
        assert!(rig.manager.plugins(&[])[0].enabled);
    }

    #[test]
    fn a_plugin_that_can_t_be_disabled_doesn_t_stop_the_others_being_disabled() {
        // Revoked once saved, the key isn't revoked again: every plugin is disabled now or never.
        let ids = ["com.example.a", "com.example.b", "com.example.c"];
        let mut rig = rig(&ids.map(|id| (id, &[][..], true)), []);
        let mut stored = rig.registry_store.load().unwrap();
        for id in ids {
            stored.get_mut(id).unwrap()["developer"] = key(2).public().to_string().into();
        }
        rig.registry_store.flush(&stored).unwrap();
        with_market(&mut rig);
        rig.launch();
        // The revocation saves, then a's disable, then b's fails.
        *lock(&rig.registry_store.fails_after) = Some(2);
        let effects = rig.revoke(revoke(&key(9), &key(2).public())).unwrap();
        let enabled: Vec<_> = (rig.manager.plugins(&[]).into_iter())
            .map(|p| (p.id, p.enabled))
            .collect();
        assert_eq!(
            enabled,
            [
                (ids[0].into(), false),
                (ids[1].into(), true),
                (ids[2].into(), false)
            ]
        );
        let stopped: Vec<_> = (effects.iter())
            .filter_map(|effect| match effect {
                Effect::Stopped(plugin) => Some(plugin.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(stopped, [ids[0], ids[2]], "{effects:?}");
        let notices: Vec<_> = (effects.iter())
            .filter_map(|effect| match effect {
                Effect::Port(HostCall::Notify(n)) => Some((
                    n.severity,
                    n.plugin.clone().unwrap(),
                    n.message.replace(['\u{2068}', '\u{2069}'], ""),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(notices.len(), 3, "{notices:?}");
        assert_eq!(notices[1].0, Severity::Warning);
        assert_eq!(notices[1].1, ids[1]);
        assert!(
            notices[1].2.starts_with(
                "a marketplace revoked the key that signed it, which it does for malware, but it couldn't be disabled: "
            ),
            "{notices:?}"
        );
        assert_eq!(
            rig.logged(Level::Error).len(),
            1,
            "{:?}",
            rig.logged(Level::Error)
        );
    }

    #[test]
    fn a_developer_s_own_revocation_flags_its_plugins_but_leaves_them_running() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        assert!(
            rig.revoke(revoke(&key(2), &key(2).public()))
                .unwrap()
                .is_empty()
        );
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert!(plugin.enabled && plugin.revoked);
        let json = serde_json::to_value(&plugin).unwrap();
        assert_eq!(json["revoked"], true);
    }

    #[test]
    fn a_marketplace_revocation_of_another_key_or_of_a_disabled_plugin_disables_nothing() {
        let mut rig = rig(&[(OTHER, &[], true)], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        assert!(
            rig.revoke(revoke(&key(9), &key(3).public()))
                .unwrap()
                .is_empty()
        );
        rig.manager
            .disable(ID, &mut rig.permissions, &*rig.timers)
            .unwrap();
        assert!(
            rig.revoke(revoke(&key(9), &key(2).public()))
                .unwrap()
                .is_empty()
        );
        let plugins = rig.manager.plugins(&[]);
        let unsigned = plugins.iter().find(|p| p.id == OTHER).unwrap();
        assert!(unsigned.enabled && !unsigned.revoked);
        let json = serde_json::to_value(unsigned).unwrap();
        assert_eq!(json["revoked"], false, "always listed");
    }
}

mod blocked {
    //! A marketplace's version block through the manager (ADR 0031's 2026-12-27 amendment): kept
    //! when a marketplace signed it, it disables the installed versions it names once and refuses
    //! their install, without revoking the developer's key.

    use super::signed::{installed_signed, key, with_market};
    use super::*;
    use notcho_core::catalog::{Block, block, unblock};

    impl Rig {
        fn block(&mut self, block: Block) -> Result<Vec<Effect>, ManagerError> {
            self.manager
                .block(block, &mut self.permissions, &*self.timers)
        }
    }

    fn notices(effects: &[Effect]) -> Vec<(Severity, String, String)> {
        (effects.iter())
            .filter_map(|effect| match effect {
                Effect::Port(HostCall::Notify(n)) => Some((
                    n.severity,
                    n.plugin.clone().unwrap(),
                    n.message.replace(['\u{2068}', '\u{2069}'], ""),
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_block_disables_the_installed_version_it_names_once() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        let effects = rig
            .block(block(&key(9), ID, "1.0.0", "malware", 0))
            .unwrap();
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert!(!plugin.enabled, "disabled");
        assert!(!plugin.revoked, "its key isn't revoked");
        assert!(plugin.blocked, "and flagged in Settings");
        assert_eq!(serde_json::to_value(&plugin).unwrap()["blocked"], true);
        assert!(
            effects.contains(&Effect::Stopped(ID.to_owned())),
            "{effects:?}"
        );
        assert_eq!(
            notices(&effects),
            [(
                Severity::Warning,
                ID.to_owned(),
                "disabled: the marketplace blocked this version (malware); update or uninstall it in Settings".to_owned()
            )]
        );
        // Kept once: the user may enable it again, and the same block changes nothing.
        rig.manager
            .enable(ID, &mut rig.permissions, &*rig.timers)
            .unwrap();
        assert!(
            rig.block(block(&key(9), ID, "1.0.0", "malware", 0))
                .unwrap()
                .is_empty()
        );
        assert!(rig.manager.plugins(&[])[0].enabled);
    }

    #[test]
    fn an_unblock_lifts_the_flag_and_the_install_refusal_but_enables_nothing() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        let blocked = block(&key(9), ID, "1.0.0", "malware", 0);
        rig.block(blocked.clone()).unwrap();
        assert!(matches!(
            rig.ask_signed("1.0.0", 2),
            Err(InstallError::Blocked { .. })
        ));
        assert!(rig.manager.unblock(unblock(&key(9), &blocked)).unwrap());
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert!(!plugin.blocked, "no longer flagged");
        assert!(!plugin.enabled, "the user enables it again");
        assert!(rig.ask_signed("1.0.0", 2).is_ok(), "it installs again");
        // A replay of the lifted block changes nothing.
        assert!(rig.block(blocked).unwrap().is_empty());
        assert!(!rig.manager.plugins(&[])[0].blocked);
    }

    #[test]
    fn an_unblock_no_known_marketplace_signed_is_refused() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        let blocked = block(&key(9), ID, "1.0.0", "malware", 0);
        rig.block(blocked.clone()).unwrap();
        assert!(rig.manager.unblock(unblock(&key(3), &blocked)).is_err());
        assert!(rig.manager.plugins(&[])[0].blocked);
    }

    #[test]
    fn a_block_of_other_versions_or_of_a_disabled_plugin_disables_nothing() {
        let mut rig = rig(&[(OTHER, &[], true)], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        assert!(
            rig.block(block(&key(9), ID, "2.0.0", "malware", 0))
                .unwrap()
                .is_empty()
        );
        rig.manager
            .disable(OTHER, &mut rig.permissions, &*rig.timers)
            .unwrap();
        assert!(
            rig.block(block(&key(9), OTHER, "*", "malware", 0))
                .unwrap()
                .is_empty()
        );
        let enabled: Vec<_> = (rig.manager.plugins(&[]).into_iter())
            .map(|p| (p.id, p.enabled, p.blocked))
            .collect();
        assert!(
            enabled.contains(&(ID.to_owned(), true, false)),
            "{enabled:?}"
        );
        assert!(
            enabled.contains(&(OTHER.to_owned(), false, true)),
            "{enabled:?}"
        );
    }

    #[test]
    fn a_block_no_known_marketplace_signed_is_refused() {
        let mut rig = rig(&[(ID, &[], true)], []);
        rig.launch();
        assert!(rig.block(block(&key(9), ID, "*", "malware", 0)).is_err());
        assert!(rig.manager.plugins(&[])[0].enabled);
    }

    #[test]
    fn a_guest_s_plugin_at_a_blocked_version_is_flagged_too() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        let store = Arc::new(MemoryKvStore::default());
        rig.host_guest(guest("1.0.0", &store)).unwrap();
        rig.block(block(&key(9), GUEST, "1.0.0", "malware", 0))
            .unwrap();
        let listed = rig.manager.plugins(&[]);
        assert!(listed[0].blocked, "{listed:?}");
    }

    #[test]
    fn a_running_guest_plugin_at_a_blocked_version_stops_and_is_refused_after() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        let store = Arc::new(MemoryKvStore::default());
        rig.host_guest(guest("1.0.0", &store)).unwrap();
        assert!(rig.running(GUEST));
        let mut effects = rig
            .block(block(&key(9), GUEST, "1.0.0", "malware", 0))
            .unwrap();
        effects.extend(rig.pump());
        assert!(!rig.running(GUEST), "{effects:?}");
        assert!(!rig.manager.plugins(&[])[0].enabled);
        assert_eq!(
            notices(&effects),
            [(
                Severity::Warning,
                GUEST.to_owned(),
                "disabled: the marketplace blocked this version (malware); update or uninstall it in Settings".to_owned()
            )]
        );
        // Its app sends the same version again: refused, as an install would be.
        let again = rig.host_guest(guest("1.0.0", &store));
        assert!(
            matches!(
                &again,
                Err(SideLoadError::Invalid(InstallError::Blocked { plugin, version, reason }))
                    if plugin == GUEST && version == "1.0.0" && reason == "malware"
            ),
            "{again:?}"
        );
        assert!(!rig.running(GUEST));
        // A version outside the block is hosted, still off until the user turns it on here.
        rig.host_guest(guest("1.0.1", &store)).unwrap();
        assert!(!rig.running(GUEST));
        let listed = rig.manager.plugins(&[]);
        assert!(!listed[0].blocked && !listed[0].enabled, "{listed:?}");
    }

    #[test]
    fn a_standalone_app_s_own_plugin_at_a_blocked_version_stops_too() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        rig.manager.updates_with_app(ID);
        rig.launch();
        assert!(rig.running(ID));
        let mut effects = rig
            .block(block(&key(9), ID, "1.0.0", "malware", 0))
            .unwrap();
        effects.extend(rig.pump());
        assert!(!rig.running(ID), "{effects:?}");
        assert_eq!(notices(&effects).len(), 1, "{effects:?}");
    }

    /// `ID` 1.0.0, a standalone app's own plugin, running, then blocked.
    fn own_blocked() -> Rig {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        rig.manager.updates_with_app(ID);
        rig.launch();
        rig.block(block(&key(9), ID, "1.0.0", "malware", 0))
            .unwrap();
        rig.pump();
        assert!(!rig.running(ID));
        rig
    }

    #[test]
    fn an_app_update_bundling_a_fixed_version_of_its_own_blocked_plugin_enables_it() {
        let mut rig = own_blocked();
        let request = rig.ask_signed("1.0.1", 2).unwrap();
        rig.decide(request, &[]).unwrap();
        rig.pump();
        assert!(rig.running(ID));
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert!(plugin.enabled && !plugin.blocked, "{plugin:?}");
    }

    #[test]
    fn an_update_of_a_plugin_disabled_but_not_blocked_or_not_the_app_s_own_stays_disabled() {
        // Another plugin at a blocked version: the user enables it in Settings.
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        rig.block(block(&key(9), ID, "1.0.0", "malware", 0))
            .unwrap();
        let request = rig.ask_signed("1.0.1", 2).unwrap();
        rig.decide(request, &[]).unwrap();
        assert!(!rig.manager.plugins(&[])[0].enabled);

        // The app's own, disabled while its version isn't blocked.
        let mut rig = rig_own_disabled();
        let request = rig.ask_signed("1.0.1", 2).unwrap();
        rig.decide(request, &[]).unwrap();
        assert!(!rig.manager.plugins(&[])[0].enabled);
    }

    fn rig_own_disabled() -> Rig {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        installed_signed(&mut rig, 2);
        rig.manager.updates_with_app(ID);
        rig.manager
            .disable(ID, &mut rig.permissions, &*rig.timers)
            .unwrap();
        rig
    }

    #[test]
    fn a_fixed_version_that_can_t_be_enabled_is_logged_and_stays_disabled() {
        let mut rig = own_blocked();
        let request = rig.ask_signed("1.0.1", 2).unwrap();
        // The install's record saves; enabling it after doesn't.
        *lock(&rig.registry_store.fails_after) = Some(1);
        rig.decide(request, &[]).unwrap();
        rig.pump();
        assert!(!rig.running(ID));
        assert!(!rig.manager.plugins(&[])[0].enabled);
        let errors = rig.logged(Level::Error);
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("not enabled after its fixed update:")),
            "{errors:?}"
        );
    }

    #[test]
    fn a_block_leaves_a_guest_plugin_the_user_turned_off_alone() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        let store = Arc::new(MemoryKvStore::default());
        rig.host_guest(guest("1.0.0", &store)).unwrap();
        rig.manager
            .disable(GUEST, &mut rig.permissions, &*rig.timers)
            .unwrap();
        rig.pump();
        let effects = rig.block(block(&key(9), GUEST, "*", "malware", 0)).unwrap();
        assert!(notices(&effects).is_empty(), "{effects:?}");
    }

    #[test]
    fn a_blocked_version_does_not_install() {
        let mut rig = rig(&[], []);
        with_market(&mut rig);
        rig.block(block(&key(9), ID, "1.0.0", "malware", 0))
            .unwrap();
        assert_eq!(
            rig.ask_signed("1.0.0", 2),
            Err(InstallError::Blocked {
                plugin: ID.to_owned(),
                version: "1.0.0".to_owned(),
                reason: "malware".to_owned()
            })
        );
        assert!(rig.ask_signed("1.0.1", 2).is_ok());
    }
}

mod licensed {
    //! Paid plugins (ADR 0033 §4): a plugin whose manifest names a marketplace runs only with a
    //! valid license token, checked when it starts and when its token changes or is revoked; a
    //! side-loaded copy (Developer Mode) isn't checked.

    use super::*;
    use notcho_core::license::{
        Kind, License, LicenseRevocation, LicenseState, Licenses, RefreshRequest, issue,
        proven_device, revoke_license,
    };
    use notcho_core::network::{HttpError, HttpResponse};
    use notcho_core::signature::DeveloperKey;
    use notcho_core::updates::{
        Answer, CHECK_EVERY, CLAIM_EVERY, CLAIM_TRIES, FIRST_CHECK, Post, Updates,
    };
    use std::sync::atomic::AtomicU64;

    const MARKET: &str = "market.example.com";
    const DAY: u64 = 24 * 60 * 60;
    /// The test clock's wall time when a rig is made.
    const NOW: u64 = 1_800_000_000;

    fn key(n: u8) -> DeveloperKey {
        DeveloperKey::from_seed([n; 32])
    }

    fn paid_manifest(id: &str, version: &str) -> Json {
        let mut manifest = manifest(id, version, &[]);
        manifest["license"] = json!({ "marketplace": MARKET });
        manifest
    }

    /// A token for `ID` on this device (key 5), signed by the license key 7.
    fn token(kind: Kind, expires: Option<u64>) -> String {
        let license = License {
            id: "lic_1".to_owned(),
            plugin: ID.to_owned(),
            kind,
            versions: None,
            device: key(5).public().to_string(),
            issued: NOW,
            expires,
            refresh: None,
        };
        issue(&license, &key(7)).to_json()
    }

    fn purchase() -> String {
        token(Kind::Purchase, None)
    }

    /// `rig` with `ID` installed as a paid plugin and enabled, its manager rebuilt to check
    /// licenses (when `checks`) against the marketplace's license key 7 at the rig's clock.
    fn paid(checks: bool) -> Rig {
        let mut rig = rig(&[(ID, &[], true)], []);
        let code = Code {
            manifest: paid_manifest(ID, "1.0.0").to_string(),
            bundle: bundle("1.0.0"),
            source_map: None,
        };
        rig.files.replace(ID, &package_of(&code)).unwrap();
        rig.clock
            .set_wall(SystemTime::UNIX_EPOCH + Duration::from_secs(NOW));
        rebuild(&mut rig, checks);
        rig
    }

    fn package_of(code: &Code) -> Package {
        Package {
            manifest: code.manifest.clone(),
            code: code.bundle.clone(),
            source_map: None,
            assets: BTreeMap::new(),
        }
    }

    /// `rig`'s manager made again from its stores, as at the next launch.
    fn rebuild(rig: &mut Rig, checks: bool) {
        rebuild_with(rig, checks, None);
    }

    /// `rebuild` that checks for updates through `updates`, when given.
    fn rebuild_with(rig: &mut Rig, checks: bool, updates: Option<Updates>) {
        let registry = Registry::load(
            rig.registry_store.clone(),
            &*rig.files,
            &*rig.logger,
            &mut rig.permissions,
        )
        .unwrap();
        let lifecycle = Lifecycle::new(
            Arc::new(rig.engine.clone()),
            {
                let posted = rig.posted.clone();
                Arc::new(move |event| lock(&posted).push(event))
            },
            rig.clock.clone(),
            rig.logger.clone(),
        );
        let installer = Installer::new(HOST, rig.host.clone(), rig.files.clone());
        let manager = Manager::new(
            rig.files.clone(),
            registry,
            installer,
            lifecycle,
            context(),
            rig.logger.clone(),
        );
        let manager = match updates {
            Some(updates) => manager.with_updates(updates),
            None => manager,
        };
        rig.manager = if checks {
            manager.with_licenses(Licenses {
                device: Arc::new(key(5)),
                clock: rig.clock.clone(),
                keys: BTreeMap::from([(MARKET.to_owned(), vec![key(7).public()])]),
            })
        } else {
            manager
        };
    }

    impl Rig {
        fn set_license(&mut self, token: Option<String>) -> Result<Vec<Effect>, ManagerError> {
            let mut effects =
                self.manager
                    .set_license(ID, token, &mut self.permissions, &*self.timers)?;
            effects.extend(self.pump());
            Ok(effects)
        }

        fn revoke_license(
            &mut self,
            revocation: LicenseRevocation,
        ) -> Result<Vec<Effect>, ManagerError> {
            let mut effects =
                self.manager
                    .revoke_license(revocation, &mut self.permissions, &*self.timers)?;
            effects.extend(self.pump());
            Ok(effects)
        }
    }

    fn notices(effects: &[Effect]) -> Vec<String> {
        (effects.iter())
            .filter_map(|effect| match effect {
                Effect::Port(HostCall::Notify(n)) => {
                    assert_eq!(n.severity, Severity::Warning, "{n:?}");
                    Some(n.message.replace(['\u{2068}', '\u{2069}'], ""))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_paid_plugin_without_a_license_does_not_run() {
        let mut rig = paid(true);
        let effects = rig.launch();
        assert!(!rig.running(ID));
        assert_eq!(
            notices(&effects),
            [format!(
                "{ID} needs a license to run: there is no license for it on this device"
            )]
        );
        assert_eq!(rig.manager.license(ID), Some(LicenseState::Missing));
        assert_eq!(rig.entry(ID), Some((true, None)), "still enabled");
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert_eq!(plugin.license, Some("missing"), "for Settings");
        assert_eq!(serde_json::to_value(&plugin).unwrap()["license"], "missing");
    }

    #[test]
    fn a_host_that_checks_no_licenses_runs_no_paid_plugin() {
        let mut rig = paid(false);
        rig.set_license(Some(purchase())).unwrap();
        rig.launch();
        assert!(!rig.running(ID));
        assert_eq!(rig.manager.license(ID), Some(LicenseState::Missing));
    }

    #[test]
    fn a_license_given_starts_the_plugin_and_one_taken_away_stops_it() {
        let mut rig = paid(true);
        rig.launch();
        let effects = rig.set_license(Some(purchase())).unwrap();
        assert!(rig.running(ID), "{effects:?}");
        assert!(notices(&effects).is_empty());
        assert_eq!(
            rig.manager.license(ID),
            Some(LicenseState::Licensed { until: None })
        );
        // A refreshed token leaves it running.
        let effects = rig.set_license(Some(purchase())).unwrap();
        assert!(rig.running(ID) && effects.is_empty(), "{effects:?}");

        let effects = rig.set_license(None).unwrap();
        assert!(!rig.running(ID));
        assert_eq!(
            notices(&effects),
            [format!(
                "{ID} needs a license to run: there is no license for it on this device"
            )]
        );
        // Kept across launches.
        rig.set_license(Some(purchase())).unwrap();
        rebuild(&mut rig, true);
        rig.launch();
        assert!(rig.running(ID));
    }

    #[test]
    fn a_license_for_a_disabled_or_free_plugin_starts_nothing() {
        let mut rig = paid(true);
        rig.launch();
        rig.manager
            .disable(ID, &mut rig.permissions, &*rig.timers)
            .unwrap();
        assert!(rig.set_license(Some(purchase())).unwrap().is_empty());
        assert!(!rig.running(ID));

        let mut rig = rig_free();
        assert!(rig.set_license(Some(purchase())).unwrap().is_empty());
        assert_eq!(rig.manager.license(ID), None, "free");
        assert!(matches!(
            rig.manager
                .set_license("com.example.none", None, &mut rig.permissions, &*rig.timers),
            Err(ManagerError::Registry(RegistryError::NotInstalled(_)))
        ));
    }

    fn rig_free() -> Rig {
        let mut rig = rig(&[(ID, &[], true)], []);
        rebuild(&mut rig, true);
        rig.launch();
        rig
    }

    #[test]
    fn an_expired_trial_does_not_run_and_winding_the_clock_back_does_not_help() {
        let mut rig = paid(true);
        rig.set_license(Some(token(Kind::Trial, Some(NOW + DAY))))
            .unwrap();
        rig.launch();
        assert!(rig.running(ID));
        assert_eq!(
            rig.manager.license(ID),
            Some(LicenseState::Trial { until: NOW + DAY })
        );
        // A day later, at the next launch, it has expired.
        rig.clock
            .set_wall(SystemTime::UNIX_EPOCH + Duration::from_secs(NOW + DAY));
        rebuild(&mut rig, true);
        let effects = rig.launch();
        assert!(!rig.running(ID));
        assert_eq!(
            notices(&effects),
            [format!("{ID} needs a license to run: its license expired")]
        );
        // The clock wound back: the latest time seen still counts.
        rig.clock
            .set_wall(SystemTime::UNIX_EPOCH + Duration::from_secs(NOW));
        rebuild(&mut rig, true);
        rig.launch();
        assert!(!rig.running(ID));
        assert_eq!(rig.manager.license(ID), Some(LicenseState::Expired));
    }

    #[test]
    fn a_time_seen_that_cannot_be_saved_is_logged_and_still_checked() {
        let mut rig = paid(true);
        rig.set_license(Some(purchase())).unwrap();
        // A later time, the first save after this fails.
        rig.clock
            .set_wall(SystemTime::UNIX_EPOCH + Duration::from_secs(NOW + 1));
        rebuild(&mut rig, true);
        *lock(&rig.registry_store.fails_after) = Some(0);
        rig.launch();
        assert!(rig.running(ID), "the check doesn't depend on the save");
        let errors = rig.logged(Level::Error);
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("the time seen couldn't be saved: ")),
            "{errors:?}"
        );
    }

    #[test]
    fn a_license_revoked_stops_the_plugin_running_with_it() {
        let mut rig = paid(true);
        rig.set_license(Some(purchase())).unwrap();
        rig.launch();
        // Another license's revocation changes nothing.
        let effects = rig
            .revoke_license(revoke_license(&key(7), "lic_0", "refunded"))
            .unwrap();
        assert!(effects.is_empty() && rig.running(ID), "{effects:?}");
        let effects = rig
            .revoke_license(revoke_license(&key(7), "lic_1", "refunded"))
            .unwrap();
        assert!(!rig.running(ID));
        assert_eq!(
            notices(&effects),
            [format!(
                "{ID} needs a license to run: its license was revoked"
            )]
        );
        assert_eq!(rig.manager.license(ID), Some(LicenseState::Revoked));
        // Kept once.
        assert!(
            rig.revoke_license(revoke_license(&key(7), "lic_1", "refunded"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_license_revocation_no_license_key_signed_is_refused() {
        let mut rig = paid(true);
        assert!(matches!(
            rig.revoke_license(revoke_license(&key(3), "lic_1", "x")),
            Err(ManagerError::Registry(RegistryError::LicenseRevocation(_)))
        ));
        let mut rig = paid(false);
        assert!(
            rig.revoke_license(revoke_license(&key(7), "lic_1", "x"))
                .is_err(),
            "no license key is known"
        );
    }

    #[test]
    fn a_side_loaded_paid_plugin_runs_without_a_license() {
        let mut rig = rig(&[], []);
        rebuild(&mut rig, true);
        let code = Code {
            manifest: paid_manifest(ID, "0.1.0").to_string(),
            bundle: bundle("0.1.0"),
            source_map: None,
        };
        let effects = rig.side_load(code).unwrap();
        assert!(rig.running(ID), "{effects:?}");
        assert!(notices(&effects).is_empty());
        assert_eq!(rig.manager.license(ID), None, "not checked");
    }

    #[test]
    fn a_guest_s_token_runs_only_for_the_device_key_its_app_proved() {
        // NOT-543: a token copied to another machine doesn't run there through a guest app.
        let mut rig = paid(true);
        rig.launch();
        let license = License {
            id: "lic_g".to_owned(),
            plugin: GUEST.to_owned(),
            kind: Kind::Purchase,
            versions: None,
            device: key(4).public().to_string(),
            issued: NOW,
            expires: None,
            refresh: None,
        };
        let store = Arc::new(MemoryKvStore::default());
        let paid_guest = |device| {
            let mut guest = guest("1.0.0", &store);
            let mut manifest = manifest(GUEST, "1.0.0", &["storage", "notch.alert"]);
            manifest["license"] = json!({ "marketplace": MARKET });
            guest.package = zip(&manifest);
            guest.license = Some(issue(&license, &key(7)).to_json());
            guest.device = device;
            guest
        };
        // Another device's key, proved.
        rig.host_guest(paid_guest(Some(key(3).public()))).unwrap();
        assert!(!rig.running(GUEST));
        assert_eq!(rig.manager.license(GUEST), Some(LicenseState::WrongDevice));
        let listed = rig.manager.plugins(&[]);
        let hosted = listed.iter().find(|p| p.id == GUEST).unwrap();
        let fingerprint = key(3).public().fingerprint();
        assert_eq!(hosted.device.as_deref(), Some(fingerprint.as_str()));
        // No key proved (an older guest app): nothing runs, and no device shows.
        rig.drop_guest(GUEST).unwrap();
        rig.host_guest(paid_guest(None)).unwrap();
        assert!(!rig.running(GUEST));
        assert_eq!(rig.manager.license(GUEST), Some(LicenseState::WrongDevice));
        let listed = rig.manager.plugins(&[]);
        let hosted = listed.iter().find(|p| p.id == GUEST).unwrap();
        assert_eq!(hosted.device, None);
    }

    #[test]
    fn settings_shows_this_device_s_fingerprint_beside_a_paid_plugin_s_license() {
        // NOT-543: the buy and restore pages show it too, so a crafted link's device shows.
        let rig = paid(true);
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        let fingerprint = key(5).public().fingerprint();
        assert_eq!(plugin.device.as_deref(), Some(fingerprint.as_str()));
        assert_eq!(
            serde_json::to_value(&plugin).unwrap()["device"],
            fingerprint
        );
        // No device key: none to show; a free plugin has no license to show it by.
        let [plugin] = paid(false).manager.plugins(&[]).try_into().unwrap();
        assert_eq!(plugin.device, None);
        assert!(
            serde_json::to_value(&plugin)
                .unwrap()
                .get("device")
                .is_none()
        );
        let [plugin] = rig_free().manager.plugins(&[]).try_into().unwrap();
        assert_eq!(plugin.device, None);
    }

    #[test]
    fn a_token_is_listed_for_a_guest_app_to_hand_over_only_while_it_runs_here() {
        // NOT-543: a guest app sends its host only a token its own check lets run.
        let mut rig = paid(true);
        rig.launch();
        let license = License {
            id: "lic_o".to_owned(),
            plugin: ID.to_owned(),
            kind: Kind::Purchase,
            versions: None,
            device: key(4).public().to_string(),
            issued: NOW,
            expires: None,
            refresh: None,
        };
        rig.set_license(Some(issue(&license, &key(7)).to_json()))
            .unwrap();
        assert_eq!(rig.manager.license(ID), Some(LicenseState::WrongDevice));
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert_eq!(plugin.token, None);
        rig.set_license(Some(purchase())).unwrap();
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert_eq!(plugin.token, Some(purchase()));
    }

    #[test]
    fn this_app_proves_its_device_key_for_a_host_s_nonce() {
        // NOT-543: what a guest app sends with its plugin; a host without a device key has none.
        let rig = paid(true);
        let proof = rig.manager.device_proof("n1").unwrap();
        assert_eq!(proven_device(&proof, "n1"), Some(key(5).public()));
        assert_eq!(paid(false).manager.device_proof("n1"), None);
    }

    #[test]
    fn a_guest_s_paid_plugin_does_not_run_without_its_token() {
        let mut rig = rig(&[], []);
        rebuild(&mut rig, true);
        let store = Arc::new(MemoryKvStore::default());
        let mut guest = guest("1.0.0", &store);
        let mut manifest = manifest(GUEST, "1.0.0", &["storage", "notch.alert"]);
        manifest["license"] = json!({ "marketplace": MARKET });
        guest.package = zip(&manifest);
        let effects = rig.host_guest(guest).unwrap();
        assert!(!rig.running(GUEST));
        assert_eq!(
            notices(&effects),
            [format!(
                "{GUEST} needs a license to run: there is no license for it on this device"
            )]
        );
        assert_eq!(rig.manager.license(GUEST), Some(LicenseState::Missing));
        assert_eq!(rig.manager.license("com.example.none"), None);
        let listed = rig.manager.plugins(&[]);
        assert_eq!(listed[0].license, Some("missing"), "{listed:?}");
    }

    #[test]
    fn a_guest_s_paid_plugin_runs_with_the_token_its_app_sent_bound_to_its_app() {
        let mut rig = paid(true);
        rig.launch();
        let license = License {
            id: "lic_g".to_owned(),
            plugin: GUEST.to_owned(),
            kind: Kind::Purchase,
            versions: None,
            device: key(4).public().to_string(),
            issued: NOW,
            expires: None,
            refresh: None,
        };
        let sent = issue(&license, &key(7)).to_json();
        let store = Arc::new(MemoryKvStore::default());
        let mut guest = guest("1.0.0", &store);
        let mut manifest = manifest(GUEST, "1.0.0", &["storage", "notch.alert"]);
        manifest["license"] = json!({ "marketplace": MARKET });
        guest.package = zip(&manifest);
        guest.license = Some(sent.clone());
        guest.device = Some(key(4).public());
        let effects = rig.host_guest(guest).unwrap();
        assert!(rig.running(GUEST), "{effects:?}");
        assert_eq!(
            rig.manager.license(GUEST),
            Some(LicenseState::Licensed { until: None })
        );
        let listed = rig.manager.plugins(&[]);
        let hosted = listed.iter().find(|p| p.id == GUEST).unwrap();
        assert_eq!(hosted.token.as_deref(), Some(sent.as_str()));
        assert!(serde_json::to_value(hosted).unwrap().get("token").is_none());
        // Settings shows the guest's device, which its app's buy and restore pages show (NOT-543).
        let fingerprint = key(4).public().fingerprint();
        assert_eq!(hosted.device.as_deref(), Some(fingerprint.as_str()));

        // Its app's token went: it stops; another starts it again.
        let mut effects = (rig.manager)
            .set_license(GUEST, None, &mut rig.permissions, &*rig.timers)
            .unwrap();
        effects.extend(rig.pump());
        assert!(!rig.running(GUEST));
        assert_eq!(
            notices(&effects),
            [format!(
                "{GUEST} needs a license to run: there is no license for it on this device"
            )]
        );
        (rig.manager)
            .set_license(GUEST, Some(sent), &mut rig.permissions, &*rig.timers)
            .unwrap();
        rig.pump();
        assert!(rig.running(GUEST));

        // A revocation stops it too.
        let effects = rig
            .revoke_license(revoke_license(&key(7), "lic_g", "refunded"))
            .unwrap();
        assert!(!rig.running(GUEST));
        assert_eq!(
            notices(&effects),
            [format!(
                "{GUEST} needs a license to run: its license was revoked"
            )]
        );
    }

    #[test]
    fn an_installed_plugin_is_listed_with_its_token_for_its_app_to_hand_over() {
        let mut rig = paid(true);
        rig.set_license(Some(purchase())).unwrap();
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert_eq!(plugin.token, Some(purchase()));
    }

    // ---- Refreshing tokens (ADR 0033 §4, NOT-488 and NOT-490's host side) ----

    const MARKET_URL: &str = "https://market.example.com";
    const REFRESH: &str = "https://market.example.com/v1/licenses/refresh";

    /// A purchase for `ID` on this device, issued at `NOW`, due for refresh at `refresh`, signed
    /// by key `signer`.
    fn purchase_due(refresh: u64, signer: u8) -> String {
        let license = License {
            id: "lic_1".to_owned(),
            plugin: ID.to_owned(),
            kind: Kind::Purchase,
            versions: None,
            device: key(5).public().to_string(),
            issued: NOW,
            expires: None,
            refresh: Some(refresh),
        };
        issue(&license, &key(signer)).to_json()
    }

    /// The marketplace's side of a rig: its requests and the answers waiting for the core.
    struct Market {
        client: Arc<MemoryHttpClient>,
        answers: Arc<Mutex<Vec<Answer>>>,
    }

    /// `paid(true)` made again knowing the marketplace at `market`, launched, then given `token`.
    fn marketed(token: Option<String>, market: &str) -> (Rig, Market) {
        let mut rig = paid(true);
        let client = Arc::new(MemoryHttpClient::default());
        let answers = Arc::new(Mutex::new(Vec::new()));
        let post: Post = {
            let answers = answers.clone();
            Arc::new(move |answer| lock(&answers).push(answer))
        };
        let updates = Updates::new(client.clone(), post, Arc::new(AtomicU64::new(0)));
        rebuild_with(&mut rig, true, Some(updates.with_market(market)));
        rig.launch();
        rig.set_license(token).unwrap();
        (rig, Market { client, answers })
    }

    impl Rig {
        /// Answers request `index` with `result` and hands the answer to the core.
        fn answer(
            &mut self,
            market: &Market,
            index: usize,
            result: Result<HttpResponse, HttpError>,
        ) -> Vec<Effect> {
            assert!(
                market.client.respond(index, result),
                "request {index} waits"
            );
            let answers: Vec<_> = lock(&market.answers).drain(..).collect();
            let mut effects = Vec::new();
            for answer in answers {
                let (now, wall) = (self.clock.monotonic(), self.clock.wall());
                let timers = self.timers.clone();
                effects.extend(self.manager.updated(
                    answer,
                    &mut self.permissions,
                    now,
                    wall,
                    &*timers,
                ));
            }
            effects.extend(self.pump());
            effects
        }

        fn token(&self) -> Option<String> {
            self.manager.registry().get(ID)?.license.clone()
        }

        fn warned(&self) -> Vec<String> {
            (self.logged(Level::Warn).iter())
                .map(|m| m.replace(['\u{2068}', '\u{2069}'], ""))
                .collect()
        }
    }

    fn json_answer(body: &Json) -> Result<HttpResponse, HttpError> {
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
        })
    }

    /// The refresh requests' indexes among `market`'s requests.
    fn refreshes(market: &Market) -> Vec<usize> {
        (market.client.requests().iter().enumerate())
            .filter(|(_, request)| request.url.as_str() == REFRESH)
            .map(|(at, _)| at)
            .collect()
    }

    #[test]
    fn a_due_token_is_refreshed_with_the_first_check_signed_by_the_device_key() {
        let (mut rig, market) = marketed(Some(purchase_due(NOW + 30, 7)), MARKET_URL);
        assert!(rig.running(ID));
        rig.advance(FIRST_CHECK);
        let [at] = refreshes(&market).try_into().unwrap();
        let request = &market.client.requests()[at];
        assert_eq!(request.method, "POST");
        assert_eq!(
            request.headers,
            [("Content-Type".to_owned(), "application/json".to_owned())]
        );
        let sent: RefreshRequest = serde_json::from_slice(&request.body).unwrap();
        let refresh = sent.verify().unwrap();
        assert_eq!(refresh.device, key(5).public());
        assert_eq!(refresh.licenses, ["lic_1"]);
        assert_eq!(refresh.time, NOW + 60);
        assert_eq!(refresh.nonce.len(), 16);

        let fresh = purchase_due(NOW + 31 * DAY, 7);
        let fresh_file: Json = serde_json::from_str(&fresh).unwrap();
        let effects = rig.answer(
            &market,
            at,
            json_answer(&json!({ "tokens": [fresh_file], "ended": [] })),
        );
        assert!(notices(&effects).is_empty(), "{effects:?}");
        assert_eq!(rig.token(), Some(fresh), "the fresh token replaces it");
        assert!(rig.running(ID));

        // Not due again the next day.
        rig.advance(CHECK_EVERY);
        assert_eq!(refreshes(&market), [at]);
    }

    #[test]
    fn a_token_not_due_or_none_asks_nothing() {
        for token in [Some(purchase_due(NOW + DAY, 7)), Some(purchase())] {
            let (mut rig, market) = marketed(token, MARKET_URL);
            rig.advance(FIRST_CHECK);
            assert!(refreshes(&market).is_empty());
        }
    }

    #[test]
    fn a_license_that_ended_loses_its_token_and_stops_with_a_notice_saying_why() {
        for (reason, why) in [
            ("revoked", "its license was revoked"),
            ("expired", "its license expired"),
            (
                "not_activated",
                "this device is no longer activated for its license",
            ),
        ] {
            let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
            rig.advance(FIRST_CHECK);
            let at = refreshes(&market)[0];
            let ended =
                json!({ "tokens": [], "ended": [{ "license": "lic_1", "reason": reason }] });
            let effects = rig.answer(&market, at, json_answer(&ended));
            assert_eq!(
                rig.token(),
                None,
                "{reason}: a purchase's token never expires by itself"
            );
            assert!(!rig.running(ID));
            assert_eq!(
                notices(&effects),
                [format!("{ID} needs a license to run: {why}")]
            );
            assert_eq!(rig.manager.license(ID), Some(LicenseState::Missing));
        }
    }

    #[test]
    fn a_refresh_that_fails_keeps_the_token_and_the_plugin_running() {
        for (result, why) in [
            (
                Err(HttpError::TimedOut),
                format!("{REFRESH} couldn't be fetched: the request timed out"),
            ),
            (
                Ok(HttpResponse {
                    status: 503,
                    headers: Vec::new(),
                    body: Vec::new(),
                }),
                format!("{REFRESH} answered HTTP 503"),
            ),
            (
                json_answer(&json!({ "tokens": [] })),
                "the document is not valid: missing field `ended` at line 1 column 13".to_owned(),
            ),
        ] {
            let token = purchase_due(NOW, 7);
            let (mut rig, market) = marketed(Some(token.clone()), MARKET_URL);
            rig.advance(FIRST_CHECK);
            let at = refreshes(&market)[0];
            let effects = rig.answer(&market, at, result);
            assert!(notices(&effects).is_empty(), "{effects:?}");
            assert_eq!(rig.token(), Some(token));
            assert!(rig.running(ID));
            assert!(
                rig.warned()
                    .contains(&format!("the licenses weren't refreshed: {why}")),
                "{:?}",
                rig.warned()
            );
            // Tried again the next day.
            rig.advance(CHECK_EVERY);
            assert_eq!(refreshes(&market).len(), 2);
        }
    }

    #[test]
    fn a_fresh_token_that_does_not_verify_or_an_unknown_license_is_ignored() {
        let token = purchase_due(NOW, 7);
        let (mut rig, market) = marketed(Some(token.clone()), MARKET_URL);
        rig.advance(FIRST_CHECK);
        let at = refreshes(&market)[0];
        let forged: Json = serde_json::from_str(&purchase_due(NOW + DAY, 4)).unwrap();
        let mut other: Json = forged.clone();
        other["license"]["id"] = json!("lic_9");
        let mut no_id = forged.clone();
        no_id["license"] = json!({});
        let answer = json!({
            "tokens": [forged, other, no_id],
            "ended": [{ "license": "lic_9", "reason": "revoked" }],
        });
        let effects = rig.answer(&market, at, json_answer(&answer));
        assert!(effects.is_empty(), "{effects:?}");
        assert_eq!(rig.token(), Some(token), "kept");
        assert!(rig.running(ID));
        let refused = rig.warned();
        assert!(
            refused.iter().any(
                |w| w.starts_with("a refreshed license was refused: the license is signed by ")
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn a_token_dropped_that_cannot_be_saved_is_logged_and_kept() {
        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
        rig.advance(FIRST_CHECK);
        let at = refreshes(&market)[0];
        *lock(&rig.registry_store.unwritable) = true;
        let ended = json!({ "tokens": [], "ended": [{ "license": "lic_1", "reason": "revoked" }] });
        let effects = rig.answer(&market, at, json_answer(&ended));
        assert!(effects.is_empty(), "{effects:?}");
        assert!(rig.running(ID));
        let errors = rig.logged(Level::Error);
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("its license couldn't be saved: ")),
            "{errors:?}"
        );
    }

    #[test]
    fn a_guest_app_s_core_refreshes_its_own_tokens_and_an_unreachable_marketplace_is_logged() {
        // The host can't: the tokens are bound to this app's device key (NOT-537).
        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
        rig.manager.hold(true, &mut rig.permissions, &*rig.timers);
        rig.advance(FIRST_CHECK);
        let [at] = refreshes(&market).try_into().unwrap();
        assert_eq!(market.client.requests().len(), 1, "nor the list");
        let fresh = purchase_due(NOW + 31 * DAY, 7);
        let file: Json = serde_json::from_str(&fresh).unwrap();
        rig.answer(
            &market,
            at,
            json_answer(&json!({ "tokens": [file], "ended": [] })),
        );
        assert_eq!(rig.token(), Some(fresh));
        assert!(!rig.running(ID), "held");

        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), "http://market.example.com");
        rig.advance(FIRST_CHECK);
        assert!(market.client.requests().is_empty());
        let wanted = "the licenses weren't refreshed: http://market.example.com/v1/licenses/refresh is not an https URL with a host name";
        assert!(
            rig.warned().contains(&wanted.to_owned()),
            "{:?}",
            rig.warned()
        );
    }

    #[test]
    fn a_trial_that_expires_while_running_stops_at_the_daily_check() {
        let (mut rig, _market) =
            marketed(Some(token(Kind::Trial, Some(NOW + DAY / 2))), MARKET_URL);
        assert!(rig.running(ID));
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert_eq!(plugin.trial_days, Some(1), "a part day counts");
        assert_eq!(serde_json::to_value(&plugin).unwrap()["trialDays"], 1);
        let effects = rig.advance(FIRST_CHECK);
        assert!(rig.running(ID) && notices(&effects).is_empty());
        let effects = rig.advance(CHECK_EVERY);
        assert!(!rig.running(ID));
        assert_eq!(
            notices(&effects),
            [format!("{ID} needs a license to run: its license expired")]
        );
        let [plugin] = rig.manager.plugins(&[]).try_into().unwrap();
        assert_eq!(plugin.trial_days, None);
        assert!(
            serde_json::to_value(&plugin)
                .unwrap()
                .get("trialDays")
                .is_none()
        );
    }

    // ---- Claiming tokens after buying or restoring (NOT-537) ----

    /// `ID`'s purchase `id` on this device, as the marketplace sends it once activated.
    fn claimed(id: &str, signer: u8) -> String {
        let license = License {
            id: id.to_owned(),
            plugin: ID.to_owned(),
            kind: Kind::Purchase,
            versions: None,
            device: key(5).public().to_string(),
            issued: NOW,
            expires: None,
            refresh: Some(NOW + 30 * DAY),
        };
        issue(&license, &key(signer)).to_json()
    }

    fn tokens(tokens: &[&str]) -> Result<HttpResponse, HttpError> {
        let files: Vec<Json> = (tokens.iter())
            .map(|token| serde_json::from_str(token).unwrap())
            .collect();
        json_answer(&json!({ "tokens": files, "ended": [] }))
    }

    fn sent(market: &Market, at: usize) -> notcho_core::license::Refresh {
        let request = &market.client.requests()[at];
        let sent: RefreshRequest = serde_json::from_slice(&request.body).unwrap();
        sent.verify().unwrap()
    }

    #[test]
    fn a_paid_plugin_whose_license_doesn_t_run_claims_a_token_with_the_daily_check() {
        for token in [None, Some(token(Kind::Trial, Some(NOW)))] {
            let (mut rig, market) = marketed(token, MARKET_URL);
            assert!(!rig.running(ID));
            rig.advance(FIRST_CHECK);
            let [at] = refreshes(&market).try_into().unwrap();
            let refresh = sent(&market, at);
            assert!(refresh.licenses.is_empty(), "a trial never refreshes");
            assert_eq!(refresh.plugins, [ID]);

            let effects = rig.answer(&market, at, tokens(&[&claimed("lic_2", 7)]));
            assert!(notices(&effects).is_empty(), "{effects:?}");
            assert!(rig.running(ID));
            assert_eq!(rig.token(), Some(claimed("lic_2", 7)));
        }
    }

    #[test]
    fn a_plugin_that_runs_claims_nothing_and_a_claimed_token_it_doesn_t_need_is_ignored() {
        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
        rig.advance(FIRST_CHECK);
        let at = refreshes(&market)[0];
        assert!(sent(&market, at).plugins.is_empty(), "it runs");
        let mut other: Json = serde_json::from_str(&claimed("lic_3", 7)).unwrap();
        other["license"]["plugin"] = json!(OTHER);
        let effects = rig.answer(
            &market,
            at,
            tokens(&[&claimed("lic_2", 7), &other.to_string()]),
        );
        assert!(effects.is_empty(), "{effects:?}");
        assert_eq!(rig.token(), Some(purchase_due(NOW, 7)), "kept");

        // Of two claimed for one plugin, the first that runs is kept; a forged one is refused.
        let (mut rig, market) = marketed(None, MARKET_URL);
        rig.advance(FIRST_CHECK);
        let at = refreshes(&market)[0];
        let answer = tokens(&[
            &claimed("lic_4", 4),
            &claimed("lic_2", 7),
            &claimed("lic_3", 7),
        ]);
        rig.answer(&market, at, answer);
        assert_eq!(rig.token(), Some(claimed("lic_2", 7)));
        assert!(
            (rig.warned().iter()).any(|w| w.starts_with("a refreshed license was refused: ")),
            "{:?}",
            rig.warned()
        );
    }

    #[test]
    fn paying_during_a_trial_is_claimed_and_replaces_the_trial() {
        // The trial runs, but its plugin still claims a token: the server answers the purchase
        // in its place once paid (NOT-545).
        let trial = token(Kind::Trial, Some(NOW + 7 * DAY));
        let (mut rig, market) = marketed(Some(trial), MARKET_URL);
        assert!(rig.running(ID));
        rig.advance(FIRST_CHECK);
        let [at] = refreshes(&market).try_into().unwrap();
        assert_eq!(sent(&market, at).plugins, [ID]);
        let effects = rig.answer(&market, at, tokens(&[&claimed("lic_2", 7)]));
        assert!(notices(&effects).is_empty(), "{effects:?}");
        assert!(rig.running(ID));
        assert_eq!(rig.token(), Some(claimed("lic_2", 7)));
        assert_eq!(
            rig.manager.license(ID),
            Some(LicenseState::Licensed { until: None })
        );
        // Bought: the next day claims nothing.
        rig.advance(CHECK_EVERY);
        assert_eq!(refreshes(&market), [at]);
    }

    #[test]
    fn a_claimed_token_that_doesn_t_run_never_replaces_a_running_trial() {
        // A purchase of older versions the server answers for the plugin leaves its trial running.
        let trial = token(Kind::Trial, Some(NOW + 7 * DAY));
        let (mut rig, market) = marketed(Some(trial.clone()), MARKET_URL);
        rig.advance(FIRST_CHECK);
        let at = refreshes(&market)[0];
        let mut older: Json = serde_json::from_str(&claimed("lic_2", 7)).unwrap();
        older["license"]["versions"] = json!("^0.9.0");
        let license: License = serde_json::from_value(older["license"].clone()).unwrap();
        let older = issue(&license, &key(7)).to_json();
        let effects = rig.answer(&market, at, tokens(&[&older]));
        assert!(notices(&effects).is_empty(), "{effects:?}");
        assert!(rig.running(ID));
        assert_eq!(rig.token(), Some(trial));
    }

    // ---- A clock that jumped ahead (NOT-545) ----

    /// `ID`'s `kind` license `id` on this device, issued by the marketplace at `issued`.
    fn issued(id: &str, kind: Kind, issued: u64, expires: Option<u64>) -> String {
        let license = License {
            id: id.to_owned(),
            plugin: ID.to_owned(),
            kind,
            versions: None,
            device: key(5).public().to_string(),
            issued,
            expires,
            refresh: (kind == Kind::Subscription).then_some(issued + DAY),
        };
        issue(&license, &key(7)).to_json()
    }

    /// The rig's wall clock, in seconds since 1970.
    fn wall(rig: &Rig) -> u64 {
        let wall = rig.clock.wall().duration_since(SystemTime::UNIX_EPOCH);
        wall.unwrap().as_secs()
    }

    fn set_wall(rig: &Rig, at: u64) {
        rig.clock
            .set_wall(SystemTime::UNIX_EPOCH + Duration::from_secs(at));
    }

    #[test]
    fn a_host_stuck_in_2030_recovers_with_its_next_refresh() {
        let jumped = NOW + 4 * 365 * DAY;
        for (kind, expires) in [
            (Kind::Subscription, Some(NOW + 30 * DAY)),
            (Kind::Trial, Some(NOW + 7 * DAY)),
        ] {
            let (mut rig, market) = marketed(Some(issued("lic_1", kind, NOW, expires)), MARKET_URL);
            assert!(rig.running(ID));
            // The clock jumps years ahead for one check: the time seen follows it.
            set_wall(&rig, jumped);
            rig.advance(FIRST_CHECK);
            assert!(!rig.running(ID), "{kind:?}");
            assert_eq!(rig.manager.registry().seen(), jumped + 60);
            let at = refreshes(&market)[0];
            rig.answer(&market, at, Err(HttpError::TimedOut));
            // Back to the right time: the refresh is signed with the wall clock, which the
            // marketplace accepts, not the time seen.
            set_wall(&rig, NOW + DAY);
            rig.advance(CHECK_EVERY);
            assert!(!rig.running(ID), "the time seen still counts");
            let [_, at] = refreshes(&market).try_into().unwrap();
            assert_eq!(sent(&market, at).time, wall(&rig), "{kind:?}");
            // The fresh token's issued time, signed by the marketplace, bounds the time seen.
            let fresh = issued("lic_1", kind, wall(&rig), expires);
            let effects = rig.answer(&market, at, tokens(&[&fresh]));
            assert!(notices(&effects).is_empty(), "{effects:?}");
            assert_eq!(rig.manager.registry().seen(), wall(&rig));
            assert!(rig.running(ID), "{kind:?}");
        }
    }

    #[test]
    fn a_fresh_token_never_moves_a_time_seen_within_a_day_of_it_nor_below_it() {
        // Issued a day before the time seen: a clock a little ahead keeps its time.
        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
        rig.advance(FIRST_CHECK);
        let seen = rig.manager.registry().seen();
        let at = refreshes(&market)[0];
        let fresh = issued("lic_1", Kind::Purchase, seen - DAY, None);
        rig.answer(&market, at, tokens(&[&fresh]));
        assert_eq!(rig.manager.registry().seen(), seen);
        // Issued after the wall clock reads: the time seen drops to it, not to the wall clock.
        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
        set_wall(&rig, NOW + 9 * DAY);
        rig.advance(FIRST_CHECK);
        let at = refreshes(&market)[0];
        set_wall(&rig, NOW);
        let fresh = issued("lic_1", Kind::Purchase, NOW + 5 * DAY, None);
        rig.answer(&market, at, tokens(&[&fresh]));
        assert_eq!(rig.manager.registry().seen(), NOW + 5 * DAY);
        // A token that doesn't verify moves nothing.
        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
        set_wall(&rig, NOW + 9 * DAY);
        rig.advance(FIRST_CHECK);
        let at = refreshes(&market)[0];
        let mut forged: Json = serde_json::from_str(&fresh).unwrap();
        forged["license"]["issued"] = json!(NOW);
        rig.answer(&market, at, tokens(&[&forged.to_string()]));
        assert_eq!(rig.manager.registry().seen(), NOW + 9 * DAY + 60);
    }

    #[test]
    fn a_bounded_time_seen_that_cannot_be_saved_is_logged_and_the_token_kept() {
        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
        set_wall(&rig, NOW + 9 * DAY);
        rig.advance(FIRST_CHECK);
        let seen = rig.manager.registry().seen();
        set_wall(&rig, NOW);
        *lock(&rig.registry_store.fails_after) = Some(0);
        let fresh = issued("lic_1", Kind::Purchase, NOW, None);
        let at = refreshes(&market)[0];
        rig.answer(&market, at, tokens(&[&fresh]));
        assert_eq!(
            rig.manager.registry().seen(),
            seen,
            "not saved, not changed"
        );
        assert_eq!(rig.token(), Some(fresh));
        let errors = rig.logged(Level::Error);
        assert!(
            (errors.iter()).any(|e| e.starts_with("the time seen couldn't be saved: ")),
            "{errors:?}"
        );
    }

    #[test]
    fn a_fresh_token_for_a_plugin_whose_code_doesn_t_read_is_kept_and_moves_no_time_seen() {
        let (mut rig, market) = marketed(Some(purchase_due(NOW, 7)), MARKET_URL);
        set_wall(&rig, NOW + 9 * DAY);
        rig.advance(FIRST_CHECK);
        let at = refreshes(&market)[0];
        rig.answer(&market, at, Err(HttpError::TimedOut));
        let seen = rig.manager.registry().seen();
        assert_eq!(seen, NOW + 9 * DAY + 60);
        set_wall(&rig, NOW);
        // Its code no longer reads at the next launch, so its token can't be checked.
        let code = Code {
            manifest: "{".to_owned(),
            bundle: bundle("1.0.0"),
            source_map: None,
        };
        rig.files.replace(ID, &package_of(&code)).unwrap();
        let answers = market.answers.clone();
        let post: Post = Arc::new(move |answer| lock(&answers).push(answer));
        let updates = Updates::new(market.client.clone(), post, Arc::new(AtomicU64::new(0)));
        rebuild_with(&mut rig, true, Some(updates.with_market(MARKET_URL)));
        rig.launch();
        rig.advance(FIRST_CHECK);
        let at = *refreshes(&market).last().unwrap();
        let fresh = issued("lic_1", Kind::Purchase, NOW, None);
        rig.answer(&market, at, tokens(&[&fresh]));
        assert_eq!(rig.token(), Some(fresh));
        assert_eq!(rig.manager.registry().seen(), seen);
    }

    #[test]
    fn opening_buy_or_restore_polls_for_the_token_until_the_plugin_runs() {
        let (mut rig, market) = marketed(None, MARKET_URL);
        rig.advance(FIRST_CHECK);
        let first = refreshes(&market)[0];
        rig.answer(&market, first, tokens(&[]));
        rig.manager.open_license(ID, true, &*rig.timers).unwrap();
        rig.advance(CLAIM_EVERY - Duration::from_millis(1));
        assert_eq!(refreshes(&market).len(), 1);
        rig.advance(Duration::from_millis(1));
        let [_, at] = refreshes(&market).try_into().unwrap();
        assert_eq!(sent(&market, at).plugins, [ID]);
        // Not answered yet: the next poll waits for it.
        rig.advance(CLAIM_EVERY);
        assert_eq!(refreshes(&market).len(), 2);
        rig.answer(&market, at, tokens(&[&claimed("lic_2", 7)]));
        assert!(rig.running(ID));
        rig.advance(CLAIM_EVERY * 4);
        assert_eq!(refreshes(&market).len(), 2, "it runs: the poll stopped");
    }

    #[test]
    fn the_poll_gives_up_after_its_tries_and_asks_nothing_when_nothing_is_missing() {
        let (mut rig, market) = marketed(None, MARKET_URL);
        rig.advance(FIRST_CHECK);
        let first = refreshes(&market)[0];
        rig.answer(&market, first, tokens(&[]));
        rig.manager.open_license(ID, true, &*rig.timers).unwrap();
        for _ in 0..CLAIM_TRIES {
            rig.advance(CLAIM_EVERY);
            let at = *refreshes(&market).last().unwrap();
            rig.answer(&market, at, tokens(&[]));
        }
        let asked = refreshes(&market).len();
        assert_eq!(asked, 1 + CLAIM_TRIES as usize);
        rig.advance(CLAIM_EVERY * 4);
        assert_eq!(refreshes(&market).len(), asked, "gave up");

        let (mut rig, market) = marketed(Some(purchase()), MARKET_URL);
        rig.manager.open_license(ID, true, &*rig.timers).unwrap();
        rig.advance(CLAIM_EVERY);
        assert!(refreshes(&market).is_empty());
    }

    #[test]
    fn buy_and_restore_open_the_plugin_s_pages_on_the_marketplace() {
        let (mut rig, _market) = marketed(None, "https://market.example.com/");
        let timers = rig.timers.clone();
        let mut page = |plugin, restore| {
            (rig.manager.open_license(plugin, restore, &*timers)).map(|u| u.as_str().to_owned())
        };
        assert_eq!(
            page(ID, false),
            Some(format!(
                "https://market.example.com/buy/com.example.focus?device={}",
                key(5).public()
            ))
        );
        assert_eq!(
            page(ID, true),
            Some(format!(
                "https://market.example.com/restore/com.example.focus?device={}",
                key(5).public()
            ))
        );
        assert_eq!(page(OTHER, false), None, "not installed");
        // Without the marketplace, or without licenses, there is none.
        let timers = rig.timers.clone();
        assert_eq!(paid(true).manager.open_license(ID, false, &*timers), None);
        assert_eq!(paid(false).manager.open_license(ID, false, &*timers), None);
        let (mut rig, _market) = marketed(None, "http://market.example.com");
        let timers = rig.timers.clone();
        let opened = rig.manager.open_license(ID, false, &*timers);
        assert_eq!(opened, None, "https: only");
    }

    #[test]
    fn buy_or_restore_for_a_guest_s_paid_plugin_has_its_app_open_the_page() {
        // Its token is bound to the guest app's device key (NOT-540): the app opens the page with
        // its key and claims the token, so the host neither opens one nor polls.
        let (mut rig, market) = marketed(None, MARKET_URL);
        rig.advance(FIRST_CHECK);
        let first = refreshes(&market)[0];
        rig.answer(&market, first, tokens(&[]));
        let store = Arc::new(MemoryKvStore::default());
        let mut guest = guest("1.0.0", &store);
        let mut manifest = manifest(GUEST, "1.0.0", &["storage", "notch.alert"]);
        manifest["license"] = json!({ "marketplace": MARKET });
        guest.package = zip(&manifest);
        let opened = Arc::new(Mutex::new(Vec::new()));
        let asked = opened.clone();
        guest.open_license = Arc::new(move |restore| lock(&asked).push(restore));
        rig.host_guest(guest).unwrap();
        assert_eq!(rig.manager.open_license(GUEST, false, &*rig.timers), None);
        assert_eq!(rig.manager.open_license(GUEST, true, &*rig.timers), None);
        assert_eq!(*lock(&opened), [false, true]);
        rig.advance(CLAIM_EVERY * 2);
        assert_eq!(refreshes(&market).len(), 1, "no poll");
    }

    #[test]
    fn the_poll_and_the_daily_check_share_the_request_in_flight() {
        let (mut rig, market) = marketed(None, MARKET_URL);
        rig.manager.open_license(ID, true, &*rig.timers).unwrap();
        rig.advance(CLAIM_EVERY);
        assert_eq!(refreshes(&market).len(), 1);
        // The daily check fires while the poll waits: neither sends another.
        rig.advance(FIRST_CHECK - CLAIM_EVERY);
        assert_eq!(refreshes(&market).len(), 1);
        rig.answer(
            &market,
            refreshes(&market)[0],
            tokens(&[&claimed("lic_2", 7)]),
        );
        assert!(rig.running(ID));
    }

    #[test]
    fn opening_the_page_again_restarts_the_poll() {
        let (mut rig, market) = marketed(None, MARKET_URL);
        rig.advance(FIRST_CHECK);
        let first = refreshes(&market)[0];
        rig.answer(&market, first, tokens(&[]));
        rig.manager.open_license(ID, false, &*rig.timers).unwrap();
        rig.advance(CLAIM_EVERY / 2);
        rig.manager.open_license(ID, true, &*rig.timers).unwrap();
        rig.advance(CLAIM_EVERY / 2);
        assert_eq!(refreshes(&market).len(), 1, "the first poll was cancelled");
        rig.advance(CLAIM_EVERY / 2);
        assert_eq!(refreshes(&market).len(), 2);
    }
}

// A guest app's plugin (T-2304, spec §15.8): run from the package the guest sent, with the store
// and grants it sent, never installed; listed `from` its app.

const GUEST: &str = "com.example.guest";

fn guest(version: &str, store: &Arc<MemoryKvStore>) -> Guest {
    let mut manifest = manifest(GUEST, version, &["storage", "notch.alert"]);
    manifest["name"] = "Pomodoro".into();
    Guest {
        package: zip(&manifest),
        granted: vec![Storage],
        store: store.clone(),
        app: "Pomodoro".to_owned(),
        license: None,
        device: None,
        open_license: Arc::new(|_| {}),
    }
}

impl Rig {
    fn host_guest(&mut self, guest: Guest) -> Result<Vec<Effect>, SideLoadError> {
        let mut effects = self
            .manager
            .host_guest(guest, &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }

    fn drop_guest(&mut self, id: &str) -> Result<Vec<Effect>, SideLoadError> {
        let mut effects = self
            .manager
            .drop_guest(id, &mut self.permissions, &*self.timers)?;
        effects.extend(self.pump());
        Ok(effects)
    }
}

#[test]
fn a_guest_plugin_runs_from_its_package_with_the_store_and_grants_its_app_sent() {
    let mut rig = rig(&[], []);
    let store = Arc::new(MemoryKvStore::default());
    let mut entries = Entries::new();
    entries.insert("count".into(), json!(2));
    store.flush(&entries).unwrap();
    let effects = rig.host_guest(guest("1.0.0", &store)).unwrap();
    assert_eq!(effects, [loaded(GUEST), ready(GUEST)]);
    let [load] = rig.loads().try_into().unwrap();
    assert_eq!(load.bundle, bundle("1.0.0"));
    let info = &rig.on_loads()[0];
    assert_eq!(
        info.storage.as_ref().unwrap().values["count"],
        json!(2),
        "its app's store"
    );
    assert_eq!(
        rig.permissions.granted(GUEST),
        [Storage],
        "the grants its app sent"
    );
    assert!(!rig.installed(GUEST), "nothing is written");
    assert_eq!(rig.entry(GUEST), None, "nor registered");
    assert!(rig.manager.is_guest(GUEST));
    assert!(!rig.manager.is_guest(ID));
    assert_eq!(rig.manager.guests(), [GUEST]);
}

#[test]
fn a_guest_plugin_is_listed_from_its_app_and_its_toggle_stops_and_starts_it() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    let store = Arc::new(MemoryKvStore::default());
    rig.host_guest(guest("1.0.0", &store)).unwrap();
    let listed = rig.manager.plugins(&[GUEST.to_owned()]);
    assert_eq!(
        listed[0],
        InstalledPlugin {
            id: GUEST.to_owned(),
            name: "Pomodoro".to_owned(),
            version: "1.0.0".to_owned(),
            enabled: true,
            requested: vec![Storage, NotchAlert],
            granted: vec![Storage],
            error: None,
            from: Some("Pomodoro".to_owned()),
            revoked: false,
            blocked: false,
            license: None,
            trial_days: None,
            token: None,
            device: None,
        },
        "first, as the user ordered it"
    );
    assert_eq!(listed[1].id, ID);
    assert_eq!(
        rig.manager.plugins(&[])[1].id,
        GUEST,
        "after the installed ones otherwise"
    );
    rig.disable(GUEST).unwrap();
    assert!(!rig.running(GUEST));
    assert!(!rig.manager.plugins(&[])[1].enabled);
    assert_eq!(rig.entry(GUEST), None, "the toggle isn't registered");
    rig.enable(GUEST).unwrap();
    assert!(rig.running(GUEST));
    assert!(rig.manager.plugins(&[])[1].enabled); // Its app changed the grants (`handoff.grants`): held in memory, listed.
    rig.manager
        .grant(GUEST, vec![NotchAlert], &mut rig.permissions)
        .unwrap();
    assert_eq!(rig.manager.plugins(&[])[1].granted, [NotchAlert]);
    assert_eq!(rig.permissions.granted(GUEST), [NotchAlert]);
}

#[test]
fn a_guest_plugin_registered_again_is_an_update_and_a_disabled_one_stays_stopped() {
    let mut rig = rig(&[], []);
    let store = Arc::new(MemoryKvStore::default());
    rig.host_guest(guest("1.0.0", &store)).unwrap();
    let effects = rig.host_guest(guest("1.1.0", &store)).unwrap();
    assert_eq!(effects.first(), Some(&stopped(GUEST)), "{effects:?}");
    assert_eq!(rig.loaded(), [bundle("1.0.0"), bundle("1.1.0")]);
    assert_eq!(rig.manager.plugins(&[])[0].version, "1.1.0");
    rig.disable(GUEST).unwrap();
    rig.host_guest(guest("1.2.0", &store)).unwrap();
    assert!(!rig.running(GUEST), "disabled by the user here");
    assert_eq!(rig.manager.plugins(&[])[0].version, "1.2.0");
}

#[test]
fn a_dropped_guest_plugin_stops_and_goes_and_one_not_hosted_is_refused() {
    let mut rig = rig(&[], []);
    let store = Arc::new(MemoryKvStore::default());
    rig.host_guest(guest("1.0.0", &store)).unwrap();
    let effects = rig.drop_guest(GUEST).unwrap();
    assert!(effects.contains(&stopped(GUEST)), "{effects:?}");
    assert!(!rig.running(GUEST));
    assert!(rig.manager.plugins(&[]).is_empty());
    assert!(
        rig.permissions.granted(GUEST).is_empty(),
        "its grants go with it"
    );
    assert!(rig.manager.manifest(GUEST).is_none());
    assert!(matches!(rig.drop_guest(GUEST), Err(SideLoadError::NotLoaded(id)) if id == GUEST));
    assert!(matches!(
        rig.drop_guest(ID),
        Err(SideLoadError::NotLoaded(_))
    ));
}

#[test]
fn a_guest_plugin_whose_id_runs_here_already_or_whose_package_is_bad_is_refused() {
    let mut rig = rig(&[(ID, &[], true)], []);
    rig.launch();
    let store = Arc::new(MemoryKvStore::default());
    let mut installed = guest("1.0.0", &store);
    installed.package = zip(&manifest(ID, "2.0.0", &[]));
    let refused = rig.host_guest(installed);
    assert!(matches!(refused, Err(SideLoadError::AlreadyLoaded(id)) if id == ID));
    rig.side_load(dev_code(DEV, "a", &[])).unwrap();
    let mut side_loaded = guest("1.0.0", &store);
    side_loaded.package = zip(&manifest(DEV, "2.0.0", &[]));
    assert!(matches!(
        rig.host_guest(side_loaded),
        Err(SideLoadError::AlreadyLoaded(_))
    ));
    let mut bad = guest("1.0.0", &store);
    bad.package = b"not a zip".to_vec();
    assert!(matches!(
        rig.host_guest(bad),
        Err(SideLoadError::Invalid(InstallError::Package(_)))
    ));
    let mut newer = guest("1.0.0", &store);
    let mut needs = manifest(GUEST, "1.0.0", &[]);
    needs["engines"]["notcho"] = "^9.0.0".into();
    newer.package = zip(&needs);
    assert!(matches!(
        rig.host_guest(newer),
        Err(SideLoadError::Invalid(_))
    ));
    let mut abi = manifest(GUEST, "1.0.0", &[]);
    abi["build"]["abi"] = (BRIDGE_ABI + 1).into();
    let mut other_abi = guest("1.0.0", &store);
    other_abi.package = zip(&abi);
    assert!(matches!(
        rig.host_guest(other_abi),
        Err(SideLoadError::Invalid(_))
    ));
    assert!(rig.manager.guests().is_empty());
}

#[test]
fn a_guest_plugin_without_storage_gets_no_store_and_a_crash_restarts_it_from_its_package() {
    let mut rig = rig(&[], [Ok(Json::Null), crash()]);
    let store = Arc::new(MemoryKvStore::default());
    let mut plain = guest("1.0.0", &store);
    plain.package = zip(&manifest(GUEST, "1.0.0", &[]));
    plain.granted = vec![Storage];
    rig.host_guest(plain).unwrap();
    assert_eq!(rig.on_loads()[0].storage, None);
    assert!(
        rig.permissions.granted(GUEST).is_empty(),
        "only what it declares"
    );
    rig.advance(BACKOFF[0]);
    assert_eq!(rig.loaded(), [bundle("1.0.0"), bundle("1.0.0")]);
}

#[test]
fn a_held_manager_runs_nothing_until_it_lets_the_enabled_plugins_run() {
    let mut rig = rig(&[(ID, &[], true), (OTHER, &[], false)], []);
    // Held before launch, as a guest app's core starts.
    assert_eq!(
        rig.manager.hold(true, &mut rig.permissions, &*rig.timers),
        []
    );
    assert_eq!(rig.launch(), []);
    rig.install(&manifest("com.example.new", "1.0.0", &[]), &[]);
    assert!(
        rig.loaded().is_empty(),
        "an install while held is recorded, not started"
    );
    assert_eq!(rig.entry("com.example.new"), Some((true, None)));
    let store = Arc::new(MemoryKvStore::default());
    rig.host_guest(guest("1.0.0", &store)).unwrap();
    assert!(rig.loaded().is_empty());
    let mut effects = rig.manager.hold(false, &mut rig.permissions, &*rig.timers);
    effects.extend(rig.pump());
    assert!(rig.running(ID) && rig.running("com.example.new") && rig.running(GUEST));
    assert!(!rig.running(OTHER), "disabled stays stopped");
    let mut effects = rig.manager.hold(true, &mut rig.permissions, &*rig.timers);
    effects.extend(rig.pump());
    assert!(effects.contains(&stopped(ID)), "{effects:?}");
    assert!(!rig.running(ID) && !rig.running(GUEST));
}
