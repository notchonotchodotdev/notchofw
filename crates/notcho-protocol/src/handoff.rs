//! The hosting handoff between notcho apps (ADR 0030, spec §15.8): the host's `host.json` record and
//! the payloads of the `handoff.*` messages its loopback channel carries in protocol v1 envelopes.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use nodejs_semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::permission::Permission;

/// The most bytes of JSON a `handoff.register` may be: a package of at most 20 MB (§12.1) and an
/// app icon, a third larger in base64, and room for the plugin's storage and the JSON around them.
pub const MAX_REGISTER_BYTES: usize = 40 * 1024 * 1024;

/// notcho.app's bundle id: it hosts whenever it runs and can run the guests' plugins.
pub const NOTCHO_APP: &str = "dev.notchonotcho.notcho";

/// The notcho an app was built with: its version and its bridge ABI (§11.7, §21).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runtime {
    pub version: Version,
    pub abi: u32,
}

impl Runtime {
    /// `version` must be semver.
    pub fn new(version: &str, abi: u32) -> Result<Self, String> {
        let version = Version::parse(version).map_err(|e| format!("runtime {version:?}: {e}"))?;
        Ok(Self { version, abi })
    }
}

/// `host.json`, which the host writes next to `host.lock` (mode 0600): where its channel listens,
/// the token a guest must send in its `hello`, its runtime, and which app and process it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostRecord {
    pub port: u16,
    pub token: String,
    pub runtime: String,
    pub abi: u32,
    pub bundle_id: String,
    pub pid: u32,
}

impl HostRecord {
    /// Reads `host.json`, which any process of the user could have written: every field is
    /// checked, and a field a newer runtime adds is ignored.
    pub fn parse(json: &str) -> Result<Self, String> {
        let record: Self = serde_json::from_str(json).map_err(|e| format!("host.json: {e}"))?;
        record.runtime()?;
        if record.port == 0
            || record.pid == 0
            || record.bundle_id.is_empty()
            || !is_token(&record.token)
        {
            return Err("host.json: a field is out of range".into());
        }
        Ok(record)
    }

    /// The host's runtime.
    pub fn runtime(&self) -> Result<Runtime, String> {
        Runtime::new(&self.runtime, self.abi)
    }

    /// Whether the host is notcho.app.
    pub fn is_notcho_app(&self) -> bool {
        self.bundle_id == NOTCHO_APP
    }
}

/// A token: 32 bytes as 64 lowercase hex digits.
pub fn is_token(token: &str) -> bool {
    token.len() == 64
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `hello` on the handoff channel: the versions a side speaks and its proof that it knows the
/// token `host.json` names, which never crosses the channel itself: from a guest, a fresh `nonce`
/// and its proof for it; from the host, its proof for the guest's nonce and a fresh `nonce` of its
/// own, for the guest's [`DeviceProof`] (NOT-543).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffHello {
    pub versions: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
}

/// The app a guest's plugin comes from, as the host names it (`from <app name>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestApp {
    pub name: String,
    pub bundle_id: String,
    /// Its icon, a PNG in base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// A guest app's device key (ADR 0033 §3) and its signature over the host's hello nonce
/// (NOT-543): a paid plugin's token, bound to the guest's device, runs on the host only for the
/// key the guest proves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceProof {
    pub key: String,
    pub signature: String,
}

/// `handoff.register` (guest → host): the guest's `.notchoplugin` in base64, what the user granted
/// it in the guest, its stored values (§11.5), its app, the guest's runtime, and a paid plugin's
/// license token (ADR 0033 §4), bound to the guest's device key, which `device` proves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Register {
    pub package: String,
    pub grants: Vec<Permission>,
    #[serde(default)]
    pub storage: Map<String, Value>,
    pub app: GuestApp,
    pub runtime: String,
    pub abi: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceProof>,
}

impl Register {
    /// `package` as `package` carries it.
    pub fn encode(package: &[u8]) -> String {
        STANDARD.encode(package)
    }

    /// The package's bytes.
    pub fn package(&self) -> Result<Vec<u8>, String> {
        STANDARD
            .decode(&self.package)
            .map_err(|e| format!("package is not base64: {e}"))
    }

    /// The guest's runtime.
    pub fn runtime(&self) -> Result<Runtime, String> {
        Runtime::new(&self.runtime, self.abi)
    }
}

/// `handoff.join` (guest → host): notcho.app, which has no plugin of its own to hand over, joins a
/// standalone host, which yields to it, or of another major version tells which app to update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Join {
    pub app: GuestApp,
    pub runtime: String,
    pub abi: u32,
}

impl Join {
    /// The joining app's runtime.
    pub fn runtime(&self) -> Result<Runtime, String> {
        Runtime::new(&self.runtime, self.abi)
    }
}

/// `handoff.unregister` (guest → host): the guest quits; its plugin goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unregister {
    pub plugin: String,
}

/// `handoff.storage` (host → guest): a guest plugin's whole store after a committed write, which
/// the guest writes atomically to its own container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StorageWrite {
    pub plugin: String,
    pub entries: Map<String, Value>,
}

/// `handoff.grants` (guest → host): the user changed the plugin's grants in the guest's Settings,
/// or the guest's license token for it changed (NOT-537).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grants {
    pub plugin: String,
    pub granted: Vec<Permission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

/// `handoff.license` (host → guest; NOT-540): the user chose **Buy…** (`restore` false) or
/// **Restore Purchase…** for the guest's paid plugin on the host. Its token is bound to the guest's
/// device key, so the guest opens the page with its key and claims the token, as its own Settings
/// would.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicensePage {
    pub plugin: String,
    pub restore: bool,
}

/// `handoff.yield` (host → guest): the guest outranks the host (ADR 0030, "Who hosts"), so the
/// host has stopped hosting and released `host.lock` for the guest to take over (its own plugin
/// then registers with the new host).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Yield {}
