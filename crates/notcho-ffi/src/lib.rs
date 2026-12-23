//! notcho-ffi — the macOS host's way into the core, over UniFFI (spec §14.1, ADR 0006). The host
//! starts a [`Core`] with its ports, sends it host events as protocol JSON (§14.2) and gets frames,
//! prompts, notices and logs back through the ports, on the core's thread.
//!
//! No panic may cross into Swift: the generated bindings `try!` any method that doesn't return a
//! `Result`, killing the app. So every exported method only checks its input and enqueues, and
//! whatever can fail returns a [`CoreError`].
#![cfg(not(loom))]

uniffi::setup_scaffolding!();

mod foreign;
mod ports;
mod root;

use std::error::Error;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use notcho_core::actor::{self, Rejected};
use notcho_network::PluginClients;
use notcho_protocol::bridge::BRIDGE_ABI;
use notcho_protocol::wire::{self, PROTOCOL_VERSIONS};

pub use foreign::{
    Clipboard, LogLevel, LogPort, Notice, Notifier, PermissionPrompt, PermissionPrompter,
    Presenter, Replaces, Severity, UrlOpener,
};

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

/// What the host starts the core with.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CoreConfig {
    /// The app container's data folder, absolute; created as needed.
    pub data_dir: String,
    /// The app's semver, which plugins' `engines.notcho` is checked against.
    pub host_version: String,
    /// The display plugins are loaded with until the first `displaysChanged`, as protocol JSON.
    pub display: String,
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
    /// The inbox is at capacity; the event was dropped.
    Full,
    /// The core has shut down; the event was ignored.
    ShutDown,
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig { message } => write!(f, "invalid core config: {message}"),
            Self::Network { message } => write!(f, "the network clients: {message}"),
            Self::InvalidEvent { message } => write!(f, "invalid host event: {message}"),
            Self::Full => f.write_str("the core's inbox is full"),
            Self::ShutDown => f.write_str("the core has shut down"),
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

/// The running core. The host holds it; the core stops when the last reference goes, then
/// releases the ports. Ports must not hold it strongly, or neither is ever freed.
#[derive(uniffi::Object)]
pub struct Core(actor::Core);

#[uniffi::export]
impl Core {
    /// Starts the core on its own thread. Every port is called on that thread.
    #[uniffi::constructor]
    pub fn new(
        config: CoreConfig,
        presenter: Arc<dyn Presenter>,
        clipboard: Arc<dyn Clipboard>,
        urls: Arc<dyn UrlOpener>,
        prompter: Arc<dyn PermissionPrompter>,
        notifier: Arc<dyn Notifier>,
        logger: Arc<dyn LogPort>,
    ) -> Result<Arc<Self>, CoreError> {
        let (setup, network) = checked(config, PluginClients::new)?;
        let host = ports::Host {
            presenter,
            clipboard,
            urls,
            prompter,
            notifier,
        };
        let logger = Arc::new(ports::Log(logger));
        Ok(Arc::new(Self(root::start(setup, host, logger, network))))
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

    /// Stops taking events; the core handles those queued, then stops. Returns at once.
    pub fn shutdown(&self) {
        self.0.shutdown();
    }
}

type Clients = Result<PluginClients, Box<dyn Error + Send + Sync>>;

/// Checks what the host sent, then builds the network clients.
fn checked(
    config: CoreConfig,
    clients: impl FnOnce() -> Clients,
) -> Result<(root::Setup, root::Network), CoreError> {
    let invalid = |message: String| CoreError::InvalidConfig { message };
    let data = PathBuf::from(config.data_dir);
    if !data.is_absolute() {
        return Err(invalid(format!(
            "the data folder must be absolute: {}",
            data.display()
        )));
    }
    let display =
        serde_json::from_str(&config.display).map_err(|e| invalid(format!("the display: {e}")))?;
    let clients = clients().map_err(|e| CoreError::Network {
        message: e.to_string(),
    })?;
    let setup = root::Setup {
        data,
        host_version: config.host_version,
        display,
    };
    let network: root::Network = (Arc::new(clients.public), Arc::new(clients.localhost));
    Ok((setup, network))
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
