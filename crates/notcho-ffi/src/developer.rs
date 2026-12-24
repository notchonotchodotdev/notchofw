//! The developer connection `notcho dev --app` side-loads through (spec §13.4, ADR 0012): the
//! devserver crate's listener, driving this core, with the host told of each session.

use std::path::Path;
use std::sync::Arc;

use notcho_devserver::developer::{App, Dev, Listener};

use crate::{Core, CoreError, DeveloperEvents};

/// The running developer connection; the host holds it while the connection is on.
#[derive(uniffi::Object)]
pub struct DeveloperListener(Listener);

#[uniffi::export]
impl DeveloperListener {
    /// Listens on `127.0.0.1` and writes `developer.json` in `folder` (made if missing). Approved
    /// sessions side-load into `core`.
    #[uniffi::constructor]
    pub fn start(
        folder: String,
        core: Arc<Core>,
        events: Arc<dyn DeveloperEvents>,
    ) -> Result<Arc<Self>, CoreError> {
        let listener = Listener::start(Path::new(&folder), Arc::new(InCore { core, events }));
        let listener = listener.map_err(|e| CoreError::Developer {
            message: format!("{folder}: {e}"),
        })?;
        Ok(Arc::new(Self(listener)))
    }

    /// The user's answer for `session`; one that already ended ignores it.
    pub fn answer(&self, session: String, approved: bool) {
        self.0.answer(&session, approved);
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
    core: Arc<Core>,
    events: Arc<dyn DeveloperEvents>,
}

impl App for InCore {
    fn asked(&self, session: &str, name: &str) {
        self.events.asked(session.to_owned(), name.to_owned());
    }

    fn ended(&self, session: &str) {
        self.events.ended(session.to_owned());
    }

    fn load(&self, dev: Dev) -> Result<(), String> {
        let Dev { code, assets } = dev;
        let assets = assets.into_iter().collect();
        let loaded = self
            .core
            .load_dev(code.manifest, code.bundle, code.source_map, assets);
        loaded.map_err(|e| e.to_string())
    }

    fn unload(&self, plugin: &str) {
        // Only refused once the core has shut down, when nothing runs anyway.
        _ = self.core.unload(plugin.to_owned());
    }
}
