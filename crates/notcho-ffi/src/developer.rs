//! The developer connection `notcho dev --app` side-loads through (spec §13.4, ADR 0012): the
//! devserver crate's listener, driving this core, with the host told of each session.

use std::path::Path;
use std::sync::{Arc, Weak};

use notcho_devserver::developer::{App, Dev, Listener};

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
        let Dev { code, assets } = dev;
        let assets = assets.into_iter().collect();
        let core = self.core.upgrade().ok_or(CoreError::ShutDown);
        let loaded = core
            .and_then(|core| core.load_dev(code.manifest, code.bundle, code.source_map, assets));
        loaded.map_err(|e| e.to_string())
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
