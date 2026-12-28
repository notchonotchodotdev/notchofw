//! The composition root of the macOS app's core (spec §5, §7): the actor running the [`Driver`]
//! over the real ports — files in the data directory, the QuickJS engine, the network clients,
//! the system clock — and the host's ports.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use notcho_core::actor::{self, Input, Logic, Mailbox, Ports};
use notcho_core::clock::{Clock, SystemClock};
use notcho_core::driver::Driver;
use notcho_core::host::{HostCall, HostNotice, Notifier as _, PermissionPrompter as _, Severity};
use notcho_core::installer::{DirPluginFiles, Installer, MemoryPluginFiles};
use notcho_core::kv::{FileKvStore, MemoryKvStore};
use notcho_core::l10n::{self, Message};
use notcho_core::license::{LICENSE_KEYS, Licenses, device_key, license_keys};
use notcho_core::lifecycle::Lifecycle;
use notcho_core::log::{Level, Logger, Record};
use notcho_core::manager::{HostContext, InstalledPlugin, Manager};
use notcho_core::network::HttpClient;
use notcho_core::permissions::Permissions;
use notcho_core::presentation::{Copies, Sequence};
use notcho_core::registry::Registry;
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::SettingsService;
use notcho_core::settings::FileSettingsRepo;
use notcho_core::store::{self, StoreView};
use notcho_core::updates::{self, Updates};
use notcho_protocol::bridge::{Environment, FEATURES, Platform, Preferences};
use notcho_protocol::event::RequestId;
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::state::PublicState;
use notcho_sandbox::QuickJsEngine;

use crate::developer::{DevReports, tell_sessions};
use crate::foreign::{PluginsObserver, SettingsObserver};
use crate::ports::Host;

/// Host events the inbox holds before it refuses more. Pointer moves replace each other, so only
/// bursts of discrete events count against it.
const INBOX_CAPACITY: usize = 1024;

/// What the core is started with, checked.
pub(crate) struct Setup {
    /// Absolute: `settings.json`, `registry.json`, `bundled.json` and `plugins/` live in it.
    pub data: PathBuf,
    pub host_version: String,
    /// Plugins' load info carries it until the host's first displays arrive.
    pub display: DisplayInfo,
    /// Whether plugins are held (a guest app's core, spec §15.8); a rebuilt core starts so too.
    pub held: Arc<AtomicBool>,
}

/// Who hears of the core's changes: the host's settings and plugins observers, and the developer
/// connection's sessions.
pub(crate) type Observers = (
    Arc<dyn SettingsObserver>,
    Arc<dyn PluginsObserver>,
    Arc<DevReports>,
    Arc<PluginWatch>,
);

type Watcher = Box<dyn Fn(&[InstalledPlugin]) + Send + Sync>;

/// The installed plugins as last listed, for the hosting handoff (spec §15.8), which hears every
/// new list, and the latest at once when it starts watching.
#[derive(Default)]
pub(crate) struct PluginWatch(Mutex<(Vec<InstalledPlugin>, Option<Watcher>)>);

impl PluginWatch {
    pub fn watch(&self, watcher: Watcher) {
        let mut watch = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        watcher(&watch.0);
        watch.1 = Some(watcher);
    }

    /// The latest list.
    pub fn latest(&self) -> Vec<InstalledPlugin> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .clone()
    }

    fn listed(&self, plugins: &[InstalledPlugin]) {
        let mut watch = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        plugins.clone_into(&mut watch.0);
        if let Some(watcher) = &watch.1 {
            watcher(plugins);
        }
    }
}

/// The HTTP clients plugins' `fetch` goes through (spec §13.3): public, and localhost-only.
pub(crate) type Network = (Arc<dyn HttpClient>, Arc<dyn HttpClient>);

/// Starts the actor; dropping every handle doesn't stop it, [`actor::Core::shutdown`] does.
pub(crate) fn start(
    setup: Setup,
    host: Host,
    logger: Arc<dyn Logger>,
    network: Network,
    observers: Observers,
) -> actor::Core<Observed> {
    let host = Arc::new(host);
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let timers = Arc::new(ClockScheduler::new(clock.clone()));
    let make = driver(
        setup,
        host.clone(),
        logger.clone(),
        network,
        clock.clone(),
        timers.clone(),
        observers,
    );
    actor::Core::start(
        make,
        Ports::all(host),
        timers,
        clock,
        logger,
        INBOX_CAPACITY,
    )
}

/// Builds the driver from what is on disk, at start and after every crash.
fn driver(
    setup: Setup,
    host: Arc<Host>,
    logger: Arc<dyn Logger>,
    (public, localhost): Network,
    clock: Arc<dyn Clock>,
    timers: Arc<ClockScheduler>,
    (observer, plugins, reports, watch): Observers,
) -> impl FnMut(&Mailbox) -> Observed + Send + 'static {
    let files = Arc::new(DirPluginFiles::new(setup.data.join("plugins")));
    let registry = Arc::new(FileKvStore::new(setup.data.join("registry.json")));
    let settings = Arc::new(FileSettingsRepo::new(setup.data.join("settings.json")));
    let engine = Arc::new(QuickJsEngine::new().with_logger(logger.clone()));
    // Outlive every rebuild, so frame numbers, plugin generations and permission request ids
    // never go back (§3.1 rule 5).
    let frames = Sequence::default();
    let generations = Arc::new(AtomicU32::default());
    let request_ids = Arc::new(AtomicU64::default());
    let exchanges = Arc::new(AtomicU64::default());
    let market =
        std::env::var(updates::MARKET_VAR).unwrap_or_else(|_| updates::MARKET_URL.to_owned());
    // shortcut: the device key lives in the data directory, not the OS keychain ADR 0033 names;
    // move it there once a keychain port exists for the hosts (the CLI's `keyring` stores).
    let device = device_key(&FileKvStore::new(setup.data.join("device.json")), || {
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).expect("the OS gives random bytes");
        seed
    })
    .map(Arc::new)
    .inspect_err(|e| {
        let message = format!("paid plugins won't run: the device key couldn't be kept: {e}");
        logger.log(&Record {
            level: Level::Error,
            plugin: None,
            message: &message,
            fields: &[],
        });
    })
    .ok();
    let mut prompts = Prompts {
        host: host.clone(),
        ids: request_ids.clone(),
        asked_before: 0,
    };
    move |mailbox: &Mailbox| {
        prompts.close();
        let mut permissions = Permissions::default();
        let registry = Registry::load(registry.clone(), &*files, &*logger, &mut permissions)
            .unwrap_or_else(|e| {
                let message = Message::new("registry-unreadable").arg("error", e.message());
                host.notify(HostNotice {
                    severity: Severity::Error,
                    plugin: None,
                    message: l10n::render(&message),
                });
                // shortcut: an unreadable registry runs with none in memory, so nothing on disk is
                // overwritten; give the registry a read-only mode, as settings have, if users hit it.
                Registry::load(
                    Arc::new(MemoryKvStore::default()),
                    &MemoryPluginFiles::default(),
                    &*logger,
                    &mut permissions,
                )
                .expect("an empty registry in memory loads")
            });
        let answers = mailbox.clone();
        let mailbox = mailbox.clone();
        let lifecycle = Lifecycle::new(
            engine.clone(),
            Arc::new(move |event| mailbox.post(event)),
            clock.clone(),
            logger.clone(),
        )
        .with_network(public.clone(), localhost.clone())
        .with_generations(generations.clone());
        let context = HostContext {
            platform: Platform::Macos,
            environment: Environment::App,
            preferences: Preferences::default(),
            features: FEATURES.iter().map(ToString::to_string).collect(),
            state: PublicState::Compact,
            display: setup.display.clone(),
        };
        let installer = Installer::new(setup.host_version.clone(), host.clone(), files.clone())
            .with_request_ids(request_ids.clone())
            .with_marketplaces(store::marketplaces(store::MARKETPLACE_KEYS));
        let post: updates::Post = Arc::new(move |answer| {
            answers.run(move |observed: &mut Observed, timers| {
                let calls = observed.driver.updated(answer, timers);
                observed.observe(&calls);
                calls
            });
        });
        let manager = Manager::new(
            files.clone(),
            registry,
            installer,
            lifecycle,
            context,
            logger.clone(),
        )
        .with_updates(Updates::new(public.clone(), post, exchanges.clone()).with_market(&market));
        let manager = match &device {
            Some(device) => manager.with_licenses(Licenses {
                device: device.clone(),
                clock: clock.clone(),
                keys: license_keys(LICENSE_KEYS),
            }),
            None => manager,
        };
        let settings = SettingsService::load(settings.clone(), host.clone());
        // At every build, so a rebuilt core tells the host again what it loaded.
        observer.settings_changed(settings.current().to_json().to_string());
        let mut manager = manager;
        // Nothing runs yet, so holding stops nothing: the launch then starts nothing.
        manager.hold(
            setup.held.load(Ordering::SeqCst),
            &mut permissions,
            &*timers,
        );
        // The launch's deadlines go on the actor's own scheduler, which fires them.
        let driver = Driver::new(
            manager,
            permissions,
            settings,
            clock.clone(),
            logger.clone(),
            &*timers,
            frames.clone(),
        );
        Observed::new(driver, plugins.clone(), reports.clone(), watch.clone())
    }
}

/// The driver, with the plugins observer told of every change to the installed plugins: at build
/// (so a rebuilt core tells the host again), then after each command, and after each input that
/// moved the registry's revision, so frames, ticks and events don't list them again.
pub(crate) struct Observed {
    pub driver: Driver,
    observer: Arc<dyn PluginsObserver>,
    reported: Option<Vec<InstalledPlugin>>,
    /// The registry's revision when the plugins were last listed.
    listed: u64,
    /// The store last reported, and the registry's and the store's revisions then.
    store: Option<(StoreView, u64, u64)>,
    reports: Arc<DevReports>,
    /// The plugins on the stage the developer sessions were last told of.
    announced: Copies,
    watch: Arc<PluginWatch>,
}

impl Observed {
    fn new(
        driver: Driver,
        observer: Arc<dyn PluginsObserver>,
        reports: Arc<DevReports>,
        watch: Arc<PluginWatch>,
    ) -> Self {
        let mut observed = Self {
            driver,
            observer,
            reported: None,
            listed: 0,
            store: None,
            reports,
            announced: Copies::new(),
            watch,
        };
        observed.report();
        observed
    }

    /// After an input or a command that made `calls`: tells the observer and the developer
    /// sessions what changed.
    pub fn observe(&mut self, calls: &[HostCall]) {
        if self.revision() != self.listed {
            self.report();
        }
        self.report_store();
        tell_sessions(&self.reports, &mut self.announced, &self.driver, calls);
    }

    /// Tells the observer the store if it changed since it was last told. It is made again only
    /// when the registry or the store moved, not for every frame.
    fn report_store(&mut self) {
        let manager = self.driver.manager();
        let revisions = (self.revision(), manager.store_revision());
        if let Some((_, registry, store)) = &self.store
            && (*registry, *store) == revisions
        {
            return;
        }
        let view = manager.store_view();
        if self.store.as_ref().is_none_or(|(told, _, _)| *told != view) {
            let json = serde_json::to_string(&view).expect("a store view serializes");
            self.observer.store_changed(json);
        }
        self.store = Some((view, revisions.0, revisions.1));
    }

    /// Tells the observer the installed plugins if they changed since it was last told.
    pub fn report(&mut self) {
        self.listed = self.revision();
        let plugins = self.driver.plugins();
        if self.reported.as_ref() != Some(&plugins) {
            let json = serde_json::to_string(&plugins).expect("strings and lists serialize");
            self.observer.plugins_changed(json);
            self.watch.listed(&plugins);
            self.reported = Some(plugins);
        }
        self.report_store();
    }
}

impl Logic for Observed {
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall> {
        let calls = self.driver.handle(input, timers);
        self.observe(&calls);
        calls
    }
}

impl Observed {
    fn revision(&self) -> u64 {
        self.driver.manager().registry().revision()
    }
}

/// The permission prompts the current core asked. A core that crashed or stopped can't answer
/// them any more, so every one closes; the host ignores those already answered or dismissed.
struct Prompts {
    host: Arc<Host>,
    ids: Arc<AtomicU64>,
    asked_before: u64,
}

impl Prompts {
    /// Closes the prompts asked since the last call.
    fn close(&mut self) {
        let asked = self.ids.load(Ordering::Relaxed);
        (self.asked_before..asked).for_each(|id| self.host.dismiss(RequestId(id)));
        self.asked_before = asked;
    }
}

impl Drop for Prompts {
    /// The actor drops the builder, and so this, when it stops: for good after crashes, or on
    /// shutdown.
    fn drop(&mut self) {
        self.close();
    }
}
