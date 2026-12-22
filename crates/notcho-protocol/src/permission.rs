//! Permissions (spec §13.1): what a manifest declares, what the core asks the user for, and the
//! host's answer, given per permission.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::event::RequestId;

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

/// The core asks the host to prompt the user (`PermissionPrompter::prompt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRequest {
    pub id: RequestId,
    pub plugin: String,
    pub permissions: Vec<Permission>,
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
    next_id: u64,
    open: BTreeMap<u64, PermissionRequest>,
}

impl PendingRequests {
    /// Open a request for `plugin`; pass it to the host's prompter.
    pub fn ask(&mut self, plugin: &str, permissions: Vec<Permission>) -> PermissionRequest {
        let request = PermissionRequest {
            id: RequestId(self.next_id),
            plugin: plugin.into(),
            permissions,
        };
        self.next_id += 1;
        self.open.insert(request.id.0, request.clone());
        request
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
