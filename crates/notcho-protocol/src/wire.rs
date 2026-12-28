//! The wire protocol over WebSocket or stdio (spec §14.2), used by the simulator, the test harness
//! and the developer connection. This layer checks envelopes and reads their typed payloads.

use std::collections::BTreeMap;
use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bridge::Platform;
use crate::event::{HostEvent, RequestId};
use crate::handoff::MAX_REGISTER_BYTES;
use crate::permission::Permission;

/// Protocol versions this build speaks.
pub const PROTOCOL_VERSIONS: &[u32] = &[1];
/// Largest message accepted, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// The most bytes of JSON a `dev.load` may be: a package unpacks to at most 50 MiB (§12.1), its
/// images a third larger in base64, and the rest is room for the JSON around them.
pub const MAX_DEV_LOAD_BYTES: usize = 72 * 1024 * 1024;

/// What went wrong with a message; `closes_connection` says whether the connection survives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    NoCommonVersion {
        ours: Vec<u32>,
        theirs: Vec<u32>,
    },
    Malformed(String),
    /// A message of `bytes`, over the `limit` its type may be.
    TooLarge {
        bytes: usize,
        limit: usize,
    },
    UnsupportedVersion(u64),
    /// A request type sent without an `id`.
    MissingId(String),
    /// A known message type whose payload doesn't have its shape.
    InvalidPayload(String),
    /// A request (it has an `id`) of a type this version doesn't know: answered, so a newer peer
    /// doesn't wait for its timeout.
    UnknownType(String),
    /// A request of a known type this side doesn't serve (`test.*` sent to the simulator, say):
    /// answered, as an unknown one is. See [`unserved`].
    Unserved(String),
}

impl WireError {
    /// Malformed JSON and a failed `hello` end the connection; anything else is answered with an
    /// `error` message.
    pub fn closes_connection(&self) -> bool {
        matches!(self, Self::NoCommonVersion { .. } | Self::Malformed(_))
    }

    /// The `code` of the `error` message sent for it.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoCommonVersion { .. } => "no-common-version",
            Self::Malformed(_) => "malformed",
            Self::TooLarge { .. } => "too-large",
            Self::UnsupportedVersion(_) => "unsupported-version",
            Self::MissingId(_) => "missing-id",
            Self::InvalidPayload(_) => "invalid-payload",
            Self::UnknownType(_) => "unknown-type",
            Self::Unserved(_) => "unserved-type",
        }
    }

    /// The `error` message sent for it.
    pub fn payload(&self, request_id: Option<String>) -> ErrorPayload {
        ErrorPayload {
            code: self.code().into(),
            message: self.to_string(),
            request_id,
        }
    }
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCommonVersion { ours, theirs } => write!(
                f,
                "no common protocol version: we speak {ours:?}, the other side {theirs:?}"
            ),
            Self::Malformed(why) => write!(f, "malformed message: {why}"),
            Self::TooLarge { bytes, limit } => write!(
                f,
                "message of {bytes} bytes is over the {limit} bytes allowed"
            ),
            Self::UnsupportedVersion(v) => write!(f, "envelope version {v} is not supported"),
            Self::MissingId(kind) => write!(f, "a `{kind}` request needs an `id`"),
            Self::InvalidPayload(why) => write!(f, "invalid payload: {why}"),
            Self::UnknownType(kind) => write!(f, "unknown message type `{kind}`"),
            Self::Unserved(kind) => write!(f, "this side doesn't serve `{kind}` requests"),
        }
    }
}

impl std::error::Error for WireError {}

/// The highest version both sides speak.
pub fn negotiate(ours: &[u32], theirs: &[u32]) -> Result<u32, WireError> {
    ours.iter()
        .filter(|v| theirs.contains(v))
        .max()
        .copied()
        .ok_or_else(|| WireError::NoCommonVersion {
            ours: ours.to_vec(),
            theirs: theirs.to_vec(),
        })
}

/// The message types of §14.2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageType {
    Hello,
    HostEvent,
    StateFrame,
    RenderFrame,
    PluginLoaded,
    PluginUnloaded,
    PluginError,
    PluginLog,
    DevLoad,
    /// Simulator → core: a user setting (§15.6), `{ key, value }` as the settings file spells it.
    SettingsSet,
    /// The host ports beyond `Presenter` (§6), core → host.
    ClipboardRead,
    ClipboardWrite,
    UrlOpen,
    PermissionPrompt,
    PermissionDismiss,
    HostNotice,
    /// An image's decoded pixels are ready to draw (simulator).
    ImageReady,
    /// Devserver → simulator: what a plugin declares and is granted, for the permission toggles.
    PluginPermissions,
    /// Simulator → devserver: a permission toggle, the plugin's grants as they are to be.
    PermissionSet,
    /// Devserver → simulator: a plugin's `fetch` settled, for the network log.
    NetworkExchange,
    /// Devserver → simulator: who owns the compact slots and why each alert went as it did.
    Arbitration,
    /// Devserver → simulator: a running plugin's stored values, for the storage editor.
    PluginStorage,
    /// Simulator → devserver: a storage edit, a key's value as JSON text or none to delete it.
    StorageSet,
    /// Simulator → devserver: the OS plugins run as, which reloads them when it changes.
    PlatformSet,
    /// Simulator → devserver: reload every running plugin with its latest code, or restart it.
    DevReload,
    /// The hosting handoff between notcho apps (ADR 0030): a guest hands its plugin to the host,
    /// takes it back or changes its grants, and notcho.app, which has no plugin to hand over, joins;
    /// the host yields, sends each committed storage write back, its refusals and errors as
    /// notices, tells an older guest to update, and has it open a paid plugin's buy or restore
    /// page. Payloads in [`crate::handoff`].
    HandoffRegister,
    HandoffUnregister,
    HandoffStorage,
    HandoffGrants,
    HandoffYield,
    HandoffNotice,
    HandoffJoin,
    HandoffOutdated,
    HandoffLicense,
    /// `test.<command>`: test harness control.
    Test(String),
    Error,
    Cancel,
}

impl MessageType {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "hello" => Self::Hello,
            "host.event" => Self::HostEvent,
            "state.frame" => Self::StateFrame,
            "render.frame" => Self::RenderFrame,
            "plugin.loaded" => Self::PluginLoaded,
            "plugin.unloaded" => Self::PluginUnloaded,
            "plugin.error" => Self::PluginError,
            "plugin.log" => Self::PluginLog,
            "dev.load" => Self::DevLoad,
            "settings.set" => Self::SettingsSet,
            "clipboard.read" => Self::ClipboardRead,
            "clipboard.write" => Self::ClipboardWrite,
            "url.open" => Self::UrlOpen,
            "permission.prompt" => Self::PermissionPrompt,
            "permission.dismiss" => Self::PermissionDismiss,
            "host.notice" => Self::HostNotice,
            "image.ready" => Self::ImageReady,
            "plugin.permissions" => Self::PluginPermissions,
            "permission.set" => Self::PermissionSet,
            "network.exchange" => Self::NetworkExchange,
            "arbitration" => Self::Arbitration,
            "plugin.storage" => Self::PluginStorage,
            "storage.set" => Self::StorageSet,
            "platform.set" => Self::PlatformSet,
            "dev.reload" => Self::DevReload,
            "handoff.register" => Self::HandoffRegister,
            "handoff.unregister" => Self::HandoffUnregister,
            "handoff.storage" => Self::HandoffStorage,
            "handoff.grants" => Self::HandoffGrants,
            "handoff.yield" => Self::HandoffYield,
            "handoff.notice" => Self::HandoffNotice,
            "handoff.join" => Self::HandoffJoin,
            "handoff.outdated" => Self::HandoffOutdated,
            "handoff.license" => Self::HandoffLicense,
            "error" => Self::Error,
            "cancel" => Self::Cancel,
            _ => Self::Test(name.strip_prefix("test.")?.into()),
        })
    }

    pub fn name(&self) -> String {
        match self {
            Self::Hello => "hello".into(),
            Self::HostEvent => "host.event".into(),
            Self::StateFrame => "state.frame".into(),
            Self::RenderFrame => "render.frame".into(),
            Self::PluginLoaded => "plugin.loaded".into(),
            Self::PluginUnloaded => "plugin.unloaded".into(),
            Self::PluginError => "plugin.error".into(),
            Self::PluginLog => "plugin.log".into(),
            Self::DevLoad => "dev.load".into(),
            Self::SettingsSet => "settings.set".into(),
            Self::ClipboardRead => "clipboard.read".into(),
            Self::ClipboardWrite => "clipboard.write".into(),
            Self::UrlOpen => "url.open".into(),
            Self::PermissionPrompt => "permission.prompt".into(),
            Self::PermissionDismiss => "permission.dismiss".into(),
            Self::HostNotice => "host.notice".into(),
            Self::ImageReady => "image.ready".into(),
            Self::PluginPermissions => "plugin.permissions".into(),
            Self::PermissionSet => "permission.set".into(),
            Self::NetworkExchange => "network.exchange".into(),
            Self::Arbitration => "arbitration".into(),
            Self::PluginStorage => "plugin.storage".into(),
            Self::StorageSet => "storage.set".into(),
            Self::PlatformSet => "platform.set".into(),
            Self::DevReload => "dev.reload".into(),
            Self::HandoffRegister => "handoff.register".into(),
            Self::HandoffUnregister => "handoff.unregister".into(),
            Self::HandoffStorage => "handoff.storage".into(),
            Self::HandoffGrants => "handoff.grants".into(),
            Self::HandoffYield => "handoff.yield".into(),
            Self::HandoffNotice => "handoff.notice".into(),
            Self::HandoffJoin => "handoff.join".into(),
            Self::HandoffOutdated => "handoff.outdated".into(),
            Self::HandoffLicense => "handoff.license".into(),
            Self::Test(command) => format!("test.{command}"),
            Self::Error => "error".into(),
            Self::Cancel => "cancel".into(),
        }
    }

    /// Types that need an `id`: requests, and `cancel`, whose `id` names the request to cancel.
    fn needs_id(&self) -> bool {
        matches!(self, Self::DevLoad | Self::Test(_) | Self::Cancel)
    }
}

/// `{ v, id?, type, payload }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub v: u32,
    pub id: Option<String>,
    pub kind: MessageType,
    pub payload: Value,
}

/// A message read off the wire.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Message(Envelope),
    /// A type this version doesn't know, sent without an `id`: log it and carry on.
    Ignored(String),
}

impl Envelope {
    pub fn parse(text: &str) -> Result<Incoming, WireError> {
        let limit = limit(text);
        if text.len() > limit {
            let bytes = text.len();
            return Err(WireError::TooLarge { bytes, limit });
        }
        let value: Value =
            serde_json::from_str(text).map_err(|e| WireError::Malformed(e.to_string()))?;
        let Value::Object(mut fields) = value else {
            return Err(malformed("an envelope must be an object"));
        };
        let v = fields
            .remove("v")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| malformed("`v` must be a version number"))?;
        let id = match fields.remove("id") {
            None => None,
            Some(Value::String(id)) => Some(id),
            Some(_) => return Err(malformed("`id` must be a string")),
        };
        let Some(Value::String(name)) = fields.remove("type") else {
            return Err(malformed("`type` must be a string"));
        };
        if !PROTOCOL_VERSIONS.iter().any(|&ours| u64::from(ours) == v) {
            return Err(WireError::UnsupportedVersion(v));
        }
        let Some(kind) = MessageType::from_name(&name) else {
            return match id {
                Some(_) => Err(WireError::UnknownType(name)),
                None => Ok(Incoming::Ignored(name)),
            };
        };
        if kind.needs_id() && id.is_none() {
            return Err(WireError::MissingId(name));
        }
        Ok(Incoming::Message(Self {
            // Checked against PROTOCOL_VERSIONS above, so it fits.
            v: v as u32,
            id,
            kind,
            payload: fields.remove("payload").unwrap_or(Value::Null),
        }))
    }
}

/// The most bytes `text` may be: [`MAX_DEV_LOAD_BYTES`] for a `dev.load`,
/// [`MAX_REGISTER_BYTES`] for a `handoff.register`, else [`MAX_MESSAGE_BYTES`]. Only a message
/// over the latter has its `type` read, skipping its other values.
fn limit(text: &str) -> usize {
    #[derive(Deserialize)]
    struct Kind {
        #[serde(rename = "type")]
        kind: Option<String>,
    }
    if text.len() <= MAX_MESSAGE_BYTES {
        return MAX_MESSAGE_BYTES;
    }
    let kind = serde_json::from_str::<Kind>(text).ok().and_then(|k| k.kind);
    match kind.as_deref() {
        Some("dev.load") => MAX_DEV_LOAD_BYTES,
        Some("handoff.register") => MAX_REGISTER_BYTES,
        _ => MAX_MESSAGE_BYTES,
    }
}

/// The error that answers a message of `kind`, a type this side doesn't serve, when it is a
/// request (it has an `id`) other than `cancel`, whose id names another request; `None` when
/// nothing waits for an answer.
pub fn unserved(kind: &MessageType, id: Option<&str>) -> Option<WireError> {
    (id.is_some() && *kind != MessageType::Cancel).then(|| WireError::Unserved(kind.name()))
}

/// The string `id` of a message [`Envelope::parse`] refused, when it has one, so the `error` names
/// the request it answers: one too large carries its id too. The JSON is scanned, its other values
/// skipped, so the socket's own frame limit bounds the work.
pub fn request_id(text: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Id {
        id: Option<String>,
    }
    serde_json::from_str::<Id>(text).ok()?.id
}

/// Read a `host.event` payload; `None` for an event type from a newer host, which is ignored.
pub fn host_event(payload: Value) -> Result<Option<HostEvent>, WireError> {
    let Some(kind) = payload.get("type").and_then(Value::as_str) else {
        return Err(WireError::InvalidPayload(
            "a host event needs a `type`".into(),
        ));
    };
    if !HostEvent::TYPES.contains(&kind) {
        return Ok(None);
    }
    serde_json::from_value(payload)
        .map(Some)
        .map_err(|e| WireError::InvalidPayload(e.to_string()))
}

/// `hello`: the protocol versions a side speaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct Hello {
    pub versions: Vec<u32>,
}

/// `dev.load`: a plugin to side-load (§13.4, §16): its manifest (the `notcho.json` object), its
/// bundle and source map, and its package images and message catalogs in base64 by their paths
/// in the package. A reload carries the keyed stores and component state over unless `restart`
/// asks for a hot restart (ADR 0029). A field a newer CLI adds is ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct DevLoad {
    #[ts(type = "Record<string, unknown>")]
    pub manifest: Map<String, Value>,
    pub bundle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_map: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(as = "Option<BTreeMap<String, String>>", optional)]
    pub assets: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub restart: bool,
}

impl DevLoad {
    /// The package files' bytes (images, catalogs) by their paths; an error names the first that
    /// isn't base64.
    pub fn images(&self) -> Result<BTreeMap<String, Vec<u8>>, String> {
        self.assets
            .iter()
            .map(|(path, base64)| {
                let bytes = STANDARD.decode(base64);
                let bytes = bytes.map_err(|e| format!("assets: {path} is not base64: {e}"))?;
                Ok((path.clone(), bytes))
            })
            .collect()
    }
}

/// `plugin.loaded`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PluginLoaded {
    pub plugin: String,
    pub version: String,
}

/// `plugin.unloaded`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PluginUnloaded {
    pub plugin: String,
}

/// `plugin.error`: a plugin threw or crashed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PluginError {
    pub plugin: String,
    pub message: String,
}

/// Severity, lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// `plugin.log`: a plugin's `console` output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PluginLog {
    pub plugin: String,
    pub level: LogLevel,
    pub message: String,
}

/// `error`: `{ code, message, requestId? }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub request_id: Option<String>,
}

/// `clipboard.read`: answered with a `clipboardText` host event carrying the same `requestId`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardRead {
    pub request_id: RequestId,
}

/// `clipboard.write`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct ClipboardWrite {
    pub text: String,
}

/// `url.open`: an `https:` or `mailto:` URL the core has already checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct UrlOpen {
    pub url: String,
}

/// `permission.dismiss`: close the prompt for `requestId`, which the core cancelled. A prompt the
/// user already answered ignores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct PermissionDismiss {
    pub request_id: RequestId,
}

/// `host.notice`: an install result, error or warning the host shows the user (`Notifier`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct HostNotice {
    pub severity: Severity,
    /// The plugin it is about, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plugin: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// `image.ready`: the pixels the core fetched and decoded for `plugin`'s `Image` with `src`
/// (§10.5), as a PNG the devserver re-encoded from them and serves at `url` (ADR 0011). The
/// plugin's file never reaches the browser. An image that failed sends nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct ImageReady {
    pub plugin: String,
    pub src: String,
    pub width: u32,
    pub height: u32,
    pub url: String,
}

/// `plugin.permissions`: what a running plugin's manifest declares and what of it is granted
/// (§16's permission toggles).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PluginPermissions {
    pub plugin: String,
    pub declared: Vec<Permission>,
    pub granted: Vec<Permission>,
}

/// `permission.set`: grant `plugin` exactly `granted` of what it declares, as Settings would.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PermissionSet {
    pub plugin: String,
    pub granted: Vec<Permission>,
}

/// `plugin.storage`: a running plugin's stored values (§11.5), for the simulator's storage
/// editor; `refused` says why the edit it answers changed nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PluginStorage {
    pub plugin: String,
    #[ts(type = "Record<string, unknown>")]
    pub values: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub refused: Option<String>,
}

/// `storage.set`: store `value` (JSON text) under `key` in a running plugin's storage, or delete
/// the key when there is no `value`; the plugin then reloads to read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct StorageSet {
    pub plugin: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub value: Option<String>,
}

/// `dev.reload`: the simulator's Hot reload and Hot restart buttons: every running plugin loads
/// again with its latest code, keeping its state, or (`restart`) without it (ADR 0029).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ts_rs::TS)]
pub struct DevReload {
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub restart: bool,
}

/// `platform.set`: the OS plugins run as (`PluginContext.platform`); in the test host,
/// `test.setPlatform` takes it too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PlatformSet {
    pub platform: Platform,
}

/// `network.exchange`: a plugin's `fetch` settled (§13.3), for the simulator's network log: the
/// URL it asked for, the final status or why it failed, and how long it took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct NetworkExchange {
    pub plugin: String,
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    /// Milliseconds from the call to its answer.
    pub ms: u64,
}

/// `arbitration`: for each plugin on the stage, by priority, whether it owns the compact slots
/// and how its latest alert went (§9.4 rule 8), for the simulator's arbitration panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct Arbitration {
    pub plugins: Vec<PluginArbitration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PluginArbitration {
    pub plugin: String,
    pub compact: CompactOwnership,
    /// Its latest alert's decision, until it leaves the stage; none before its first alert.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub alert: Option<AlertDecision>,
}

/// Why a plugin does or doesn't own the compact slots (`Registry::ownership`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum CompactOwnership {
    Owner,
    Inactive,
    /// The owner, named, comes first in the priority order.
    OutRanked(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum AlertDecision {
    Shown,
    /// It resolved `false`.
    Refused(AlertReason),
    /// It is queued.
    Waiting(AlertReason),
}

/// Why an alert was refused or waits (§9.4 rule 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum AlertReason {
    NotLoaded,
    NoPage,
    TooSoon,
    AlreadyQueued,
    Expired,
    Revoked,
    /// Below the compact owner, named.
    BelowOwner(String),
    NotchBusy,
    UserPointing,
    /// Another alert, named, has a higher priority or showed first.
    OutRanked(String),
    FirstFrame,
}

fn malformed(why: &str) -> WireError {
    WireError::Malformed(why.into())
}
