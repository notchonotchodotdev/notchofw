//! notcho-ffi — the macOS host's way into the core, over UniFFI (spec §14.1, ADR 0006). The host
//! starts a [`Core`] with its ports, sends it host events as protocol JSON (§14.2) and gets frames,
//! prompts, notices and logs back through the ports, on the core's thread.
//!
//! No panic may cross into Swift: the generated bindings `try!` any method that doesn't return a
//! `Result`, killing the app. So every exported method only checks its input and enqueues, and
//! whatever can fail returns a [`CoreError`]. The host's commands (install, uninstall, enable,
//! disable, grant, settings, dev side-loads) run on the core's logic in turn with its events; one
//! that fails there is an error notice.
#![cfg(not(loom))]

uniffi::setup_scaffolding!();

mod developer;
mod foreign;
mod handoff;
mod ports;
mod root;

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, mpsc};

use notcho_core::actor::{self, Rejected};
use notcho_core::clock::SystemClock;
use notcho_core::driver::Driver;
use notcho_core::host::{HostCall, HostNotice};
use notcho_core::installer::{Code, parse_for_host};
use notcho_core::kv::FileKvStore;
use notcho_core::l10n::{self, Message};
use notcho_core::log::{self, FileLogger, Logger, Record};
use notcho_core::package::MAX_COMPRESSED;
use notcho_core::scheduler::Scheduler;
use notcho_core::services::settings::Setting;
use notcho_devserver::developer::Dev;
use notcho_network::PluginClients;
use notcho_protocol::bridge::BRIDGE_ABI;
use notcho_protocol::permission::Permission;
use notcho_protocol::wire::{self, PROTOCOL_VERSIONS};

pub use developer::DeveloperListener;
pub use foreign::{
    Clipboard, DeveloperEvents, HandoffEvents, LogLevel, LogPort, Notice, Notifier,
    PermissionPrompt, PermissionPrompter, PluginsObserver, Presenter, Replaces, SettingsObserver,
    Severity, UrlOpener,
};
pub use handoff::{Handoff, HandoffApp};

/// What this core speaks, for the host to check against what it was built for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Versions {
    /// The core's semver.
    pub core: String,
    /// The protocol versions of the JSON the ports and `Core::send` carry.
    pub protocol: Vec<u32>,
    /// The plugin bridge ABI plugins' `build.abi` must match.
    pub bridge_abi: u32,
}

#[uniffi::export]
#[must_use]
pub fn versions() -> Versions {
    Versions {
        core: env!("CARGO_PKG_VERSION").to_owned(),
        protocol: PROTOCOL_VERSIONS.to_vec(),
        bridge_abi: BRIDGE_ABI,
    }
}

/// The rotating log file the host writes beside the system log, from `info` up (spec §14.1).
#[derive(uniffi::Object)]
pub struct LogFile(FileLogger);

#[uniffi::export]
impl LogFile {
    /// Logs to `folder`, created as needed; a folder that can't be written logs nothing.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(folder: String) -> Arc<Self> {
        Arc::new(Self(FileLogger::new(
            folder,
            log::Level::Info,
            Arc::new(SystemClock),
        )))
    }

    /// A log line; a plugin's lines are capped at its budget of the file.
    pub fn log(&self, level: LogLevel, plugin: Option<String>, message: String) {
        self.0.log(&record(level, plugin.as_deref(), &message));
    }

    /// A notice the user was told, written whatever its plugin logged.
    pub fn notice(&self, level: LogLevel, plugin: Option<String>, message: String) {
        self.0.notice(&record(level, plugin.as_deref(), &message));
    }

    /// Writes the summaries of lines dropped so far; the app calls it as it quits, since it
    /// keeps its log file to the end.
    pub fn flush(&self) {
        self.0.flush();
    }
}

fn record<'a>(level: LogLevel, plugin: Option<&'a str>, message: &'a str) -> Record<'a> {
    let level = match level {
        LogLevel::Debug => log::Level::Debug,
        LogLevel::Info => log::Level::Info,
        LogLevel::Warn => log::Level::Warn,
        LogLevel::Error => log::Level::Error,
    };
    Record {
        level,
        plugin,
        message,
        fields: &[],
    }
}

/// What the host starts the core with.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CoreConfig {
    /// The app container's data folder, absolute; created as needed.
    pub data_dir: String,
    /// The app's semver, which plugins' `engines.notcho` is checked against.
    pub host_version: String,
    /// The display plugins are loaded with until the first `displaysChanged`, as protocol JSON.
    pub display: String,
    /// The user's preferred languages, BCP 47 tags, the first preferred first: the core's notices
    /// and `CoreError` messages are in the first it has, else English (ADR 0021).
    pub languages: Vec<String>,
    /// Runs no plugin until `Handoff` says the app hosts: a standalone app, which may start as
    /// another app's guest (spec §15.8).
    #[uniffi(default = false)]
    pub held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum CoreError {
    InvalidConfig {
        message: String,
    },
    /// The HTTP clients couldn't be built (TLS or the OS trust store).
    Network {
        message: String,
    },
    /// Not a host event of protocol v1; the core never saw it.
    InvalidEvent {
        message: String,
    },
    /// A command whose argument is wrong (a file that can't be opened, an unknown permission);
    /// the core never saw it.
    InvalidCommand {
        message: String,
    },
    /// The inbox is at capacity; the event was dropped.
    Full,
    /// The core has shut down; the event was ignored.
    ShutDown,
    /// The developer connection couldn't listen or write `developer.json` (spec §13.4).
    Developer {
        message: String,
    },
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig { message } => write!(f, "invalid core config: {message}"),
            Self::Network { message } => write!(f, "the network clients: {message}"),
            Self::InvalidEvent { message } => write!(f, "invalid host event: {message}"),
            Self::InvalidCommand { message } => write!(f, "invalid command: {message}"),
            Self::Full => f.write_str("the core's inbox is full"),
            Self::ShutDown => f.write_str("the core has shut down"),
            Self::Developer { message } => write!(f, "the developer connection: {message}"),
        }
    }
}

impl Error for CoreError {}

impl From<Rejected> for CoreError {
    fn from(rejected: Rejected) -> Self {
        match rejected {
            Rejected::Full => Self::Full,
            Rejected::ShutDown => Self::ShutDown,
        }
    }
}

/// The bytes of the package file at `path`. Only a regular file is opened, so a pipe or a
/// device can't block the caller, and at most one byte more than a package may hold is read.
fn read_package_file(path: &str) -> Result<Vec<u8>, CoreError> {
    let refused = |error: Message| CoreError::InvalidCommand {
        message: l10n::render(
            &Message::new("file-refused")
                .arg("path", path)
                .arg("error", error),
        ),
    };
    let io = |e: std::io::Error| refused(Message::new("text").arg("text", e.to_string()));
    let metadata = fs::metadata(path).map_err(io)?;
    if !metadata.is_file() {
        return Err(refused(Message::new("file-not-a-file")));
    }
    if metadata.len() > MAX_COMPRESSED {
        let megabytes = MAX_COMPRESSED / 1024 / 1024;
        return Err(refused(
            Message::new("file-too-large").arg("megabytes", megabytes),
        ));
    }
    let mut package = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_COMPRESSED + 1).read_to_end(&mut package))
        .map_err(io)?;
    Ok(package)
}

/// The running core. The host holds it; the core stops when the last reference goes, then
/// releases the ports. Ports must not hold it strongly, or neither is ever freed.
#[derive(uniffi::Object)]
pub struct Core(
    actor::Core<root::Observed>,
    Arc<dyn SettingsObserver>,
    /// The host version, which side-loads read their manifest against.
    String,
    /// `bundled.json`: the version of each bundled plugin last offered (spec §15.6).
    Arc<FileKvStore>,
    /// The developer connection's sessions, told what the plugins they loaded do.
    Arc<developer::DevReports>,
    /// The data folder.
    PathBuf,
    /// The handoff's watch on the installed plugins (spec §15.8).
    Arc<root::PluginWatch>,
    /// Whether plugins are held, which a rebuilt core keeps.
    Arc<AtomicBool>,
);

#[uniffi::export]
impl Core {
    /// Starts the core on its own thread. Every port is called on that thread.
    #[uniffi::constructor]
    #[expect(
        clippy::too_many_arguments,
        reason = "one per host port: UniFFI records can't carry foreign traits"
    )]
    pub fn new(
        config: CoreConfig,
        presenter: Arc<dyn Presenter>,
        clipboard: Arc<dyn Clipboard>,
        urls: Arc<dyn UrlOpener>,
        prompter: Arc<dyn PermissionPrompter>,
        notifier: Arc<dyn Notifier>,
        logger: Arc<dyn LogPort>,
        settings: Arc<dyn SettingsObserver>,
        plugins: Arc<dyn PluginsObserver>,
    ) -> Result<Arc<Self>, CoreError> {
        let (setup, network) = checked(config, PluginClients::new)?;
        let host = ports::Host {
            presenter,
            clipboard,
            urls,
            prompter,
            notifier,
        };
        let reports = Arc::new(developer::DevReports::default());
        let logger = Arc::new(developer::DevLog {
            inner: Arc::new(ports::Log(logger)),
            reports: Arc::clone(&reports),
        });
        let version = setup.host_version.clone();
        let offered = Arc::new(FileKvStore::new(setup.data.join("bundled.json")));
        let watch = Arc::new(root::PluginWatch::default());
        let observers = (
            settings.clone(),
            plugins,
            Arc::clone(&reports),
            Arc::clone(&watch),
        );
        let (data, held) = (setup.data.clone(), Arc::clone(&setup.held));
        let core = root::start(setup, host, logger, network, observers);
        Ok(Arc::new(Self(
            core, settings, version, offered, reports, data, watch, held,
        )))
    }

    /// Queues a host event, protocol JSON of a `host.event` payload, and returns at once. An
    /// event type from a newer host is ignored.
    pub fn send(&self, event: String) -> Result<(), CoreError> {
        let invalid = |e: &dyn fmt::Display| CoreError::InvalidEvent {
            message: e.to_string(),
        };
        let payload = serde_json::from_str(&event).map_err(|e| invalid(&e))?;
        match wire::host_event(payload).map_err(|e| invalid(&e))? {
            Some(event) => Ok(self.0.send(event)?),
            None => Ok(()),
        }
    }

    /// Starts installing the `.notchoplugin` at `path`: the prompter asks the user for its
    /// permissions and the install completes with their `permissionDecision` (spec §12.1). The
    /// file is read here, on the caller's thread, so the actor never waits on the disk for it.
    pub fn install(&self, path: String) -> Result<(), CoreError> {
        let package = read_package_file(&path)?;
        self.command(move |driver, timers| {
            let installed = driver.install(&mut Cursor::new(package), timers);
            installed.err().map_or_else(Vec::new, |e| {
                failed(None, Message::new("command-not-installed"), e.message())
            })
        })
    }

    /// Offers the `.notchoplugin` at `path`, which the app bundles, the first time the app offers
    /// its version: the user is asked for its permissions as for `install`, and an earlier version
    /// installed is updated; one the user declined or uninstalled is never offered again (spec
    /// §15.6), unless `again`: a standalone app offers its one plugin whenever it isn't installed
    /// nor asked for already (spec §15.8). A package the core can't install is logged. The file is
    /// read here, as `install` reads it.
    pub fn install_bundled(&self, path: String, again: bool) -> Result<(), CoreError> {
        let package = read_package_file(&path)?;
        let offered = Arc::clone(&self.3);
        self.command(move |driver, timers| {
            driver.install_bundled(&package, offered, again, timers);
            Vec::new()
        })
    }

    /// Checks every installed plugin's update feed now (spec §13.6): Check for Updates. A newer
    /// version is downloaded and offered through the prompter, as an install is.
    pub fn check_for_updates(&self) -> Result<(), CoreError> {
        self.command(|driver, timers| driver.check_updates(timers))
    }

    /// Opens the in-app store (spec §13.6): its catalog is fetched unless one still fresh is shown;
    /// the plugins observer hears the store as it changes.
    pub fn open_store(&self) -> Result<(), CoreError> {
        self.command(|driver, _| {
            driver.open_store();
            Vec::new()
        })
    }

    /// Shows the store's listings whose id, name or summary has `text`, in `category` if given.
    pub fn search_store(&self, text: String, category: Option<String>) -> Result<(), CoreError> {
        self.command(move |driver, _| {
            driver.search_store(text, category);
            Vec::new()
        })
    }

    /// Installs or updates `plugin` from the store: its package is downloaded and checked
    /// against the catalog, then the prompter asks for its permissions as for `install`.
    pub fn install_from_store(&self, plugin: String) -> Result<(), CoreError> {
        self.command(move |driver, _| {
            driver
                .install_from_store(&plugin)
                .err()
                .map_or_else(Vec::new, |e| {
                    failed(
                        Some(plugin.clone()),
                        Message::new("command-not-installed"),
                        e.message(),
                    )
                })
        })
    }

    /// Opens the marketplace's page that buys `plugin` for this device in the browser, or
    /// (`restore`) the page that activates this device for a license bought before (ADR 0033 §4);
    /// a guest app's plugin is its app's to open (NOT-540).
    pub fn open_license(&self, plugin: String, restore: bool) -> Result<(), CoreError> {
        self.command(move |driver, timers| driver.open_license(&plugin, restore, timers))
    }

    /// Uninstalls `plugin`: it stops, then its folder is deleted (spec §12.4).
    pub fn uninstall(&self, plugin: String) -> Result<(), CoreError> {
        self.command(move |driver, timers| {
            driver.uninstall(&plugin, timers).unwrap_or_else(|e| {
                failed(
                    Some(plugin.clone()),
                    Message::new("command-not-uninstalled"),
                    e.message(),
                )
            })
        })
    }

    /// Replaces what the user granted `plugin` with `permissions`, by their manifest names
    /// (spec §13.1).
    pub fn grant(&self, plugin: String, permissions: Vec<String>) -> Result<(), CoreError> {
        let granted = permissions
            .into_iter()
            .map(|name| {
                serde_json::from_value::<Permission>(name.clone().into()).map_err(|_| {
                    let unknown =
                        Message::new("permission-unknown").arg("name", format!("{name:?}"));
                    CoreError::InvalidCommand {
                        message: l10n::render(&unknown),
                    }
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.command(move |driver, timers| {
            driver.grant(&plugin, granted, timers).unwrap_or_else(|e| {
                failed(
                    Some(plugin.clone()),
                    Message::new("command-grants-not-stored"),
                    e.message(),
                )
            })
        })
    }

    /// Enables `plugin` and starts it, or re-enables it after crashes (spec §12.3, §15.6).
    pub fn enable(&self, plugin: String) -> Result<(), CoreError> {
        self.command(move |driver, timers| {
            driver.enable(&plugin, timers).unwrap_or_else(|e| {
                failed(
                    Some(plugin.clone()),
                    Message::new("command-not-enabled"),
                    e.message(),
                )
            })
        })
    }

    /// Disables `plugin` and stops it.
    pub fn disable(&self, plugin: String) -> Result<(), CoreError> {
        self.command(move |driver, timers| {
            driver.disable(&plugin, timers).unwrap_or_else(|e| {
                failed(
                    Some(plugin.clone()),
                    Message::new("command-not-disabled"),
                    e.message(),
                )
            })
        })
    }

    /// Changes the setting `key` to `value`, JSON as the settings file stores it (spec §15.6);
    /// it is saved and applied at once, and the settings observer hears it if it changed anything.
    /// Reordering plugins sets `priorityOrder`.
    pub fn set_setting(&self, key: String, value: String) -> Result<(), CoreError> {
        let invalid = |e: &dyn fmt::Display| {
            let refused = Message::new("setting-refused")
                .arg("key", key.as_str())
                .arg("error", e.to_string());
            CoreError::InvalidCommand {
                message: l10n::render(&refused),
            }
        };
        let value = serde_json::from_str(&value).map_err(|e| invalid(&e))?;
        let setting = Setting::parse(&key, &value).map_err(|e| invalid(&e))?;
        let observer = self.1.clone();
        // `parse` ran the checks `set` would refuse it for.
        self.command(move |driver, timers| {
            let before = driver.settings().clone();
            let calls = driver.set(setting, timers).unwrap_or_default();
            if *driver.settings() != before {
                observer.settings_changed(driver.settings().to_json().to_string());
            }
            calls
        })
    }

    /// Runs a plugin in developer mode without installing it, or hot-reloads it when its id is
    /// side-loaded already (spec §13.4): `manifest` is its `notcho.json` text, `bundle` its code
    /// and `assets` its package images by their paths in the package, as `notcho dev --app`
    /// streams them.
    pub fn load_dev(
        &self,
        manifest: String,
        bundle: String,
        source_map: Option<String>,
        assets: HashMap<String, Vec<u8>>,
    ) -> Result<(), CoreError> {
        let code = dev_code(manifest, bundle, source_map, &self.2)?;
        self.queue_dev(code, assets.into_iter().collect(), false, drop)
    }

    /// Stops a side-loaded plugin; an enabled install of its id starts again.
    pub fn unload(&self, plugin: String) -> Result<(), CoreError> {
        self.command(move |driver, timers| {
            driver.unload(&plugin, timers).unwrap_or_else(|e| {
                failed(
                    Some(plugin.clone()),
                    Message::new("command-not-unloaded"),
                    e.message(),
                )
            })
        })
    }

    /// Stops taking events; the core handles those queued, then stops. Returns at once.
    pub fn shutdown(&self) {
        self.0.shutdown();
    }
}

/// A side-load's code, its manifest checked here as the core will (`engines.notcho` first), so a
/// bad one is refused at once.
fn dev_code(
    manifest: String,
    bundle: String,
    source_map: Option<String>,
    host_version: &str,
) -> Result<Code, CoreError> {
    parse_for_host(&manifest, host_version).map_err(|e| CoreError::InvalidCommand {
        message: l10n::render(&Message::new("manifest-refused").arg("error", e.message())),
    })?;
    Ok(Code {
        manifest,
        bundle,
        source_map,
    })
}

/// The error notice `message` of a command that failed on the core with `error`.
fn failed(plugin: Option<String>, message: Message, error: Message) -> Vec<HostCall> {
    vec![HostCall::Notify(HostNotice {
        severity: notcho_core::host::Severity::Error,
        plugin,
        message: l10n::render(&message.arg("error", error)),
    })]
}

type Clients = Result<PluginClients, Box<dyn Error + Send + Sync>>;

/// Checks what the host sent, then builds the network clients.
fn checked(
    config: CoreConfig,
    clients: impl FnOnce() -> Clients,
) -> Result<(root::Setup, root::Network), CoreError> {
    l10n::use_languages(&config.languages);
    let invalid = |message: Message| CoreError::InvalidConfig {
        message: l10n::render(&message),
    };
    let data = PathBuf::from(config.data_dir);
    if !data.is_absolute() {
        let path = data.display().to_string();
        return Err(invalid(
            Message::new("config-data-not-absolute").arg("path", path),
        ));
    }
    let display = serde_json::from_str(&config.display)
        .map_err(|e| invalid(Message::new("config-display-invalid").arg("error", e.to_string())))?;
    let clients = clients().map_err(|e| CoreError::Network {
        message: e.to_string(),
    })?;
    let setup = root::Setup {
        data,
        host_version: config.host_version,
        display,
        held: Arc::new(AtomicBool::new(config.held)),
    };
    let network: root::Network = (Arc::new(clients.public), Arc::new(clients.localhost));
    Ok((setup, network))
}

impl Core {
    /// Stops a side-loaded plugin if it is one: the developer connection's unload when a session
    /// closes, whose last load the core may have refused, so nothing to unload is no error.
    pub(crate) fn unload_dev(&self, plugin: String) -> Result<(), CoreError> {
        // `Driver::unload` fails only when the plugin isn't side-loaded.
        self.command(move |driver, timers| driver.unload(&plugin, timers).unwrap_or_default())
    }

    /// Holds every plugin, or lets them run again (spec §15.8); a rebuilt core starts so too.
    pub(crate) fn hold(&self, held: bool) -> Result<(), CoreError> {
        self.7.store(held, std::sync::atomic::Ordering::SeqCst);
        self.command(move |driver, timers| driver.hold(held, timers))
    }

    /// Queues a host's command; the plugins observer hears what it changed.
    fn command(
        &self,
        work: impl FnOnce(&mut Driver, &dyn Scheduler) -> Vec<HostCall> + Send + 'static,
    ) -> Result<(), CoreError> {
        Ok(self.0.run(move |observed, timers| {
            let calls = work(&mut observed.driver, timers);
            // A command may change what the registry doesn't count (the priority order): report always.
            observed.report();
            observed.observe(&calls);
            calls
        })?)
    }
}

impl Core {
    /// Side-loads `code` as `load_dev` does, telling `done` how it went once the core has run it.
    fn queue_dev(
        &self,
        code: Code,
        assets: BTreeMap<String, Vec<u8>>,
        restart: bool,
        done: impl FnOnce(Result<(), String>) + Send + 'static,
    ) -> Result<(), CoreError> {
        self.command(move |driver, timers| {
            let loaded = if restart {
                driver.restart_dev(code, assets, timers)
            } else {
                driver.load_dev(code, assets, timers)
            };
            match loaded {
                Ok(calls) => {
                    done(Ok(()));
                    calls
                }
                Err(e) => {
                    done(Err(e.to_string()));
                    failed(None, Message::new("command-not-loaded"), e.message())
                }
            }
        })
    }

    /// Side-loads `dev`, whose manifest the developer connection has read as `load_dev` would (a
    /// hot restart when it asks for one, ADR 0029), then waits for the core's answer: `Err` is why
    /// it refused.
    pub(crate) fn load_dev_waiting(&self, dev: Dev) -> Result<(), String> {
        let (sender, outcome) = mpsc::sync_channel(1);
        let Dev {
            code,
            assets,
            restart,
        } = dev;
        self.queue_dev(code, assets, restart, move |loaded| _ = sender.send(loaded))
            .map_err(|e| e.to_string())?;
        // A core that stops before running it drops the sender.
        outcome
            .recv()
            .unwrap_or(Err(CoreError::ShutDown.to_string()))
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // The actor holds its own reference to the inbox, so only closing it ends the thread.
        self.0.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_clients_that_fail_to_build_fail_the_start() {
        let config = CoreConfig {
            data_dir: std::env::temp_dir().to_string_lossy().into_owned(),
            host_version: "1.0.0".to_owned(),
            display: r#"{"id": "A", "bounds": {"x": 0, "y": 0, "width": 1, "height": 1},
                "scale": 1, "menuBarHeight": 0, "isBuiltin": false}"#
                .to_owned(),
            languages: Vec::new(),
            held: false,
        };
        let failed = checked(config, || Err("no trust store".into()));
        assert_eq!(
            failed.err(),
            Some(CoreError::Network {
                message: "no trust store".to_owned()
            })
        );
    }
}
