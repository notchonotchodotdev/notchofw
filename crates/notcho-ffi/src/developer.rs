//! The developer connection `notcho dev --app` side-loads through (spec §13.4, ADR 0012): the
//! devserver crate's listener, driving this core, with the host told of each session, and each
//! session told what the plugins it loaded do.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use notcho_core::driver::Driver;
use notcho_core::host::{HostCall, HostNotice, Severity};
use notcho_core::log::{Logger, Record};
use notcho_core::sandbox::cut;
use notcho_devserver::developer::{App, Dev, Listener, Report, Reporter};
use notcho_protocol::wire::{PluginError, PluginLoaded, PluginLog, PluginUnloaded};

use crate::{Core, CoreError, DeveloperEvents};

/// The running developer connection; the host holds it while the connection is on.
#[derive(uniffi::Object)]
pub struct DeveloperListener(Listener);

#[uniffi::export]
impl DeveloperListener {
    /// Listens on `127.0.0.1` and writes `developer.json` in `folder` (made if missing). Approved
    /// sessions side-load into `core`, which it doesn't keep alive: the host's settings models,
    /// which hold this listener, are held by the core.
    #[uniffi::constructor]
    pub fn start(
        folder: String,
        core: Arc<Core>,
        events: Arc<dyn DeveloperEvents>,
    ) -> Result<Arc<Self>, CoreError> {
        let version = core.2.clone();
        let reports = Arc::clone(&core.4);
        let core = Arc::downgrade(&core);
        let app = InCore {
            core,
            events,
            version,
        };
        let listener = Listener::start(Path::new(&folder), Arc::new(app));
        let listener = listener.map_err(|e| CoreError::Developer {
            message: format!("{folder}: {e}"),
        })?;
        reports.attach(listener.reporter());
        Ok(Arc::new(Self(listener)))
    }

    /// The user's answer for `plugin` (its id) in `session`; one that already ended, or a plugin
    /// not waiting, ignores it.
    pub fn answer(&self, session: String, plugin: String, approved: bool) {
        self.0.answer(&session, &plugin, approved);
    }

    /// Closes `session`, unloading what it side-loaded.
    pub fn disconnect(&self, session: String) {
        self.0.disconnect(&session);
    }

    /// Closes every session and deletes `developer.json`.
    pub fn stop(&self) {
        self.0.stop();
    }
}

struct InCore {
    core: Weak<Core>,
    events: Arc<dyn DeveloperEvents>,
    version: String,
}

impl App for InCore {
    fn asked(&self, session: &str, plugin: &str, name: &str) {
        self.events
            .asked(session.to_owned(), plugin.to_owned(), name.to_owned());
    }

    fn ended(&self, session: &str) {
        self.events.ended(session.to_owned());
    }

    fn load(&self, dev: Dev) -> Result<(), String> {
        let core = self.core.upgrade().ok_or(CoreError::ShutDown.to_string())?;
        core.load_dev_waiting(dev.code, dev.assets)
    }

    fn unload(&self, plugin: &str) {
        // Only refused once the core has shut down, when nothing runs anyway.
        if let Some(core) = self.core.upgrade() {
            _ = core.unload_dev(plugin.to_owned());
        }
    }

    fn host_version(&self) -> &str {
        &self.version
    }
}

/// Where the core's reports about plugins go once a developer connection started: the latest
/// listener's sessions. Nothing is reported before.
#[derive(Default)]
pub(crate) struct DevReports(Mutex<Option<Reporter>>);

impl DevReports {
    fn attach(&self, reporter: Reporter) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(reporter);
    }

    fn reporter(&self) -> Option<Reporter> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn report(&self, report: Report) {
        if let Some(reporter) = self.reporter() {
            reporter.report(report);
        }
    }
}

/// Tells the sessions which plugins joined or left the stage since the last call, and the error
/// notices of `calls` (a bundle that threw, a crash, a failed job), as the dev host tells the tab
/// (§16). `announced` is the stage as last told; nothing is computed while no connection started.
pub(crate) fn tell_sessions(
    reports: &DevReports,
    announced: &mut BTreeSet<String>,
    driver: &Driver,
    calls: &[HostCall],
) {
    let Some(reporter) = reports.reporter() else {
        return;
    };
    let stage = driver.stage().registry().by_priority();
    let on_stage: BTreeSet<String> = stage.into_iter().map(Into::into).collect();
    for plugin in announced.difference(&on_stage) {
        let plugin = plugin.clone();
        reporter.report(Report::Unloaded(PluginUnloaded { plugin }));
    }
    for plugin in on_stage.difference(announced) {
        let manifest = driver.manager().manifest(plugin);
        let version = manifest.expect("a plugin on the stage has a manifest");
        let (plugin, version) = (plugin.clone(), version.version().to_string());
        reporter.report(Report::Loaded(PluginLoaded { plugin, version }));
    }
    *announced = on_stage;
    for call in calls {
        if let HostCall::Notify(HostNotice {
            severity: Severity::Error,
            plugin: Some(plugin),
            message,
        }) = call
        {
            let (plugin, message) = (plugin.clone(), message.clone());
            reporter.report(Report::Error(PluginError { plugin, message }));
        }
    }
}

/// Logs to `inner`, and sends each record about a plugin to the session that loaded it, cut as
/// the console cuts lines (§13.2).
pub(crate) struct DevLog {
    pub inner: Arc<dyn Logger>,
    pub reports: Arc<DevReports>,
}

impl Logger for DevLog {
    fn log(&self, record: &Record<'_>) {
        self.inner.log(record);
        if let Some(plugin) = record.plugin {
            self.reports.report(Report::Log(PluginLog {
                plugin: plugin.to_owned(),
                level: record.level,
                message: cut(record.message).into_owned(),
            }));
        }
    }
}
