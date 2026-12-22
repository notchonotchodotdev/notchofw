//! The wire protocol over WebSocket or stdio (spec §14.2), used by the simulator, the test harness
//! and the developer connection. This layer checks envelopes; payloads are read by their handlers.

use std::collections::HashSet;
use std::fmt;

use serde_json::Value;

/// Protocol versions this build speaks.
pub const PROTOCOL_VERSIONS: &[u32] = &[1];
/// Largest message accepted, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// What went wrong with a message; `closes_connection` says whether the connection survives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    NoCommonVersion {
        ours: Vec<u32>,
        theirs: Vec<u32>,
    },
    Malformed(String),
    TooLarge(usize),
    UnsupportedVersion(u64),
    /// A request type sent without an `id`.
    MissingId(String),
    /// A response or cancel for an id with no request in flight.
    UnknownRequest(String),
    DuplicateId(String),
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
            Self::TooLarge(_) => "too-large",
            Self::UnsupportedVersion(_) => "unsupported-version",
            Self::MissingId(_) => "missing-id",
            Self::UnknownRequest(_) => "unknown-request",
            Self::DuplicateId(_) => "duplicate-id",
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
            Self::TooLarge(bytes) => write!(
                f,
                "message of {bytes} bytes is over the {MAX_MESSAGE_BYTES} bytes allowed"
            ),
            Self::UnsupportedVersion(v) => write!(f, "envelope version {v} is not supported"),
            Self::MissingId(kind) => write!(f, "a `{kind}` request needs an `id`"),
            Self::UnknownRequest(id) => write!(f, "no request in flight with id `{id}`"),
            Self::DuplicateId(id) => write!(f, "a request with id `{id}` is already in flight"),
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
    /// A type this version doesn't know: log it and carry on.
    Ignored(String),
}

impl Envelope {
    pub fn parse(text: &str) -> Result<Incoming, WireError> {
        if text.len() > MAX_MESSAGE_BYTES {
            return Err(WireError::TooLarge(text.len()));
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
            return Ok(Incoming::Ignored(name));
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

fn malformed(why: &str) -> WireError {
    WireError::Malformed(why.into())
}

/// Requests sent and not yet answered, by id.
#[derive(Debug, Default)]
pub struct InFlight {
    open: HashSet<String>,
}

impl InFlight {
    pub fn start(&mut self, id: &str) -> Result<(), WireError> {
        if self.open.insert(id.into()) {
            Ok(())
        } else {
            Err(WireError::DuplicateId(id.into()))
        }
    }

    /// A response arrived for `id`.
    pub fn finish(&mut self, id: &str) -> Result<(), WireError> {
        if self.open.remove(id) {
            Ok(())
        } else {
            Err(WireError::UnknownRequest(id.into()))
        }
    }

    /// Cancel `id`; false when it has already finished (or never started), which is not an error.
    pub fn cancel(&mut self, id: &str) -> bool {
        self.open.remove(id)
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.open.contains(id)
    }
}
