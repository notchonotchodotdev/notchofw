//! Permissions (spec §13.1): what a manifest declares, what the core asks the user for, and the
//! host's answer, given per permission.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::event::RequestId;
use crate::manifest::{Manifest, Version};

/// The permissions of §13.1.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema,
)]
pub enum Permission {
    #[serde(rename = "notch.alert")]
    NotchAlert,
    #[serde(rename = "storage")]
    Storage,
    #[serde(rename = "network")]
    Network,
    #[serde(rename = "clipboard.read")]
    ClipboardRead,
    #[serde(rename = "clipboard.write")]
    ClipboardWrite,
    #[serde(rename = "openUrl")]
    OpenUrl,
}

impl Permission {
    /// The name the manifest uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::NotchAlert => "notch.alert",
            Permission::Storage => "storage",
            Permission::Network => "network",
            Permission::ClipboardRead => "clipboard.read",
            Permission::ClipboardWrite => "clipboard.write",
            Permission::OpenUrl => "openUrl",
        }
    }
}

/// The core asks the host to prompt the user (`PermissionPrompter::prompt`) with what §12.3 says
/// the prompt shows: `permission.prompt` over the wire (§14.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PermissionRequest {
    pub id: RequestId,
    pub plugin: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub author: Option<String>,
    pub version: String,
    pub permissions: Vec<Permission>,
    /// Set on an update: the prompt warns that the package replaces the installed plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub replaces: Option<Replaces>,
    /// Shown already granted: on an update, the previous grants that are still asked for.
    pub preselected: Vec<Permission>,
    /// Who signed the package (ADR 0031); unset when it is unsigned, which the prompt warns of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub signer: Option<Signer>,
}

/// A package's verified signature, as the prompt shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct Signer {
    /// The developer key's fingerprint: `3f2a 91c0 7be4 05d1`.
    pub fingerprint: String,
    /// The marketplace that countersigned it, named for "checked by".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub marketplace: Option<String>,
    /// An update of a plugin installed unsigned: the prompt says the plugin is now signed.
    pub newly_signed: bool,
}

/// The installed plugin an update replaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct Replaces {
    pub version: String,
    /// The new version is lower, so the user must confirm it explicitly.
    pub downgrade: bool,
    /// The new version needs a license and the installed one doesn't, so the prompt says so and
    /// that declining keeps the free version (NOT-547).
    pub paid: bool,
}

/// What is installed under the id being installed again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Previous {
    pub version: Version,
    pub granted: Vec<Permission>,
    /// Its manifest names a marketplace whose license it needs.
    pub licensed: bool,
}

/// The host's answer (`HostEvent::PermissionDecision`): what the user granted. Anything asked for
/// and not granted is denied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct PermissionDecision {
    pub request_id: RequestId,
    pub granted: Vec<Permission>,
}

/// A decision matched to its request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub plugin: String,
    /// In the order asked.
    pub granted: Vec<Permission>,
    pub denied: Vec<Permission>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionError {
    /// No open request has this id: never asked, or already answered.
    UnknownRequest(RequestId),
}

impl fmt::Display for PermissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownRequest(id) => write!(f, "no open permission request with id {}", id.0),
        }
    }
}

impl std::error::Error for PermissionError {}

/// Open permission requests, by id.
#[derive(Debug, Default)]
pub struct PendingRequests {
    next_id: Arc<AtomicU64>,
    open: BTreeMap<u64, PermissionRequest>,
}

impl PendingRequests {
    /// Numbers requests on `ids`, which the composition root keeps: requests a rebuilt core opens
    /// never reuse an id a prompt from before the crash may still answer.
    pub fn numbered_by(ids: Arc<AtomicU64>) -> Self {
        Self {
            next_id: ids,
            open: BTreeMap::new(),
        }
    }

    /// Open a request for every permission `manifest` declares, as an update of `previous` if
    /// that is installed; pass it to the host's prompter.
    pub fn ask(&mut self, manifest: &Manifest, previous: Option<&Previous>) -> PermissionRequest {
        let permissions = manifest.permissions().to_vec();
        let preselected = previous.map_or_else(Vec::new, |p| {
            let mut kept = permissions.clone();
            kept.retain(|permission| p.granted.contains(permission));
            kept
        });
        let request = PermissionRequest {
            id: RequestId(self.next_id.fetch_add(1, Ordering::Relaxed)),
            plugin: manifest.id().into(),
            name: manifest.name().into(),
            author: manifest.author().map(Into::into),
            version: manifest.version().to_string(),
            permissions,
            replaces: previous.map(|p| Replaces {
                version: p.version.to_string(),
                downgrade: manifest.version() < &p.version,
                paid: manifest.license().is_some() && !p.licensed,
            }),
            preselected,
            signer: None,
        };
        self.open.insert(request.id.0, request.clone());
        request
    }

    /// Close the request `id` unanswered, e.g. when its prompt timed out. Whether it was open.
    pub fn cancel(&mut self, id: RequestId) -> bool {
        self.open.remove(&id.0).is_some()
    }

    /// Close the request `decision` answers. A grant for something not asked for is ignored, so a
    /// host can't widen what a plugin gets.
    pub fn answer(&mut self, decision: PermissionDecision) -> Result<Answer, PermissionError> {
        let request = self
            .open
            .remove(&decision.request_id.0)
            .ok_or(PermissionError::UnknownRequest(decision.request_id))?;
        let (granted, denied) = request
            .permissions
            .into_iter()
            .partition(|p| decision.granted.contains(p));
        Ok(Answer {
            plugin: request.plugin,
            granted,
            denied,
        })
    }
}
