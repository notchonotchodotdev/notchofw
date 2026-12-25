//! What a tab sends (spec §14.2): `hello` is answered, host events and settings go to the core,
//! and a bad message gets an `error`, which closes the connection when the protocol says so.

use std::sync::Arc;

use notcho_core::log::{Level, Logger, Record};
use notcho_core::services::settings::Setting;
use notcho_protocol::bridge::Platform;
use notcho_protocol::event::HostEvent;
use notcho_protocol::wire::{
    DevReload, Envelope, Hello, Incoming, MessageType, PROTOCOL_VERSIONS, PermissionSet,
    PlatformSet, StorageSet, WireError, host_event, negotiate, request_id, unserved,
};
use serde_json::Value as Json;

use crate::link::{Link, envelope};

/// What to send back for a message.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    None,
    Reply(String),
    /// Send this, then close the connection.
    Close(String),
}

/// Reads tabs' messages for the core.
pub struct Inbound {
    events: Arc<dyn Fn(HostEvent) + Send + Sync>,
    /// Where `settings.set` goes; without it, the message isn't served.
    settings: Option<Settings>,
    /// Where `permission.set` goes; without it, the message isn't served.
    grants: Option<Grants>,
    /// Where `storage.set` goes; without it, the message isn't served.
    storage: Option<Edits>,
    /// Where `platform.set` goes; without it, the message isn't served.
    platforms: Option<Platforms>,
    /// Where `dev.reload` goes; without it, the message isn't served.
    reloads: Option<Reloads>,
    log: Arc<dyn Logger>,
}

/// Where a tab's settings go.
pub type Settings = Arc<dyn Fn(Setting) + Send + Sync>;

/// Where a tab's permission toggles go.
pub type Grants = Arc<dyn Fn(PermissionSet) + Send + Sync>;

/// Where a tab's storage edits go.
pub type Edits = Arc<dyn Fn(StorageSet) + Send + Sync>;

/// Where a tab's emulated OS goes.
pub type Platforms = Arc<dyn Fn(Platform) + Send + Sync>;

/// Where a tab's Hot reload and Hot restart buttons go.
pub type Reloads = Arc<dyn Fn(DevReload) + Send + Sync>;

/// `settings.set`'s payload.
#[derive(serde::Deserialize)]
struct SettingsSet {
    key: String,
    value: Json,
}

impl Inbound {
    /// Host events go to `events` (the core's inbox); what is ignored is logged to `log`.
    pub fn new(events: Arc<dyn Fn(HostEvent) + Send + Sync>, log: Arc<dyn Logger>) -> Self {
        Self {
            events,
            settings: None,
            grants: None,
            storage: None,
            platforms: None,
            reloads: None,
            log,
        }
    }

    /// Takes `settings.set`, handing each setting the tab chose (the simulator's display choice,
    /// §16) to `settings`.
    #[must_use]
    pub fn with_settings(self, settings: Settings) -> Self {
        Self {
            settings: Some(settings),
            ..self
        }
    }

    /// Takes `permission.set`, handing each toggle (§16's permission toggles) to `grants`.
    #[must_use]
    pub fn with_grants(self, grants: Grants) -> Self {
        Self {
            grants: Some(grants),
            ..self
        }
    }

    /// Takes `storage.set`, handing each edit (§16's storage editor) to `storage`.
    #[must_use]
    pub fn with_storage(self, storage: Edits) -> Self {
        Self {
            storage: Some(storage),
            ..self
        }
    }

    /// Takes `platform.set`, handing the OS the tab emulates (§16) to `platforms`.
    #[must_use]
    pub fn with_platforms(self, platforms: Platforms) -> Self {
        Self {
            platforms: Some(platforms),
            ..self
        }
    }

    /// Takes `dev.reload`, handing each press of Hot reload or Hot restart (§16) to `reloads`.
    #[must_use]
    pub fn with_reloads(self, reloads: Reloads) -> Self {
        Self {
            reloads: Some(reloads),
            ..self
        }
    }

    /// Lets `link` see the tab's permission answers (granted or declined), so it stops offering
    /// answered prompts, and its displays, so it drops the frames of those that went.
    #[must_use]
    pub fn observing(self, link: Arc<Link>) -> Self {
        let events = self.events;
        Self {
            events: Arc::new(move |event| {
                match &event {
                    HostEvent::PermissionDecision(decision) => link.answered(decision.request_id),
                    HostEvent::PermissionCancelled { request_id } => link.answered(*request_id),
                    HostEvent::DisplaysChanged(displays) => {
                        link.displays(
                            displays
                                .iter()
                                .map(|d| d.id().as_str().to_owned())
                                .collect(),
                        );
                    }
                    _ => {}
                }
                events(event);
            }),
            ..self
        }
    }

    pub fn receive(&self, text: &str) -> Answer {
        let envelope = match Envelope::parse(text) {
            Ok(Incoming::Message(envelope)) => envelope,
            Ok(Incoming::Ignored(kind)) => {
                self.ignore(&format!("ignored a `{kind}` message: unknown type"));
                return Answer::None;
            }
            Err(error) => return answer(&error, request_id(text).as_deref()),
        };
        let id = envelope.id.clone();
        match self.message(envelope) {
            Ok(answer) => answer,
            Err(error) => answer(&error, id.as_deref()),
        }
    }

    /// §14.2 is JSON text, so a binary message is malformed.
    pub fn receive_binary(&self) -> Answer {
        answer(&WireError::Malformed("a binary message".into()), None)
    }

    fn message(&self, message: Envelope) -> Result<Answer, WireError> {
        let Envelope {
            id, kind, payload, ..
        } = message;
        match kind {
            MessageType::Hello => {
                let hello: Hello = parse(payload)?;
                negotiate(PROTOCOL_VERSIONS, &hello.versions)?;
                let versions = PROTOCOL_VERSIONS.to_vec();
                Ok(Answer::Reply(envelope(
                    "hello",
                    id.as_deref(),
                    Hello { versions },
                )))
            }
            MessageType::HostEvent => {
                if let Some(event) = host_event(payload)? {
                    (self.events)(event);
                }
                Ok(Answer::None)
            }
            MessageType::SettingsSet if self.settings.is_some() => {
                let SettingsSet { key, value } = parse(payload)?;
                let setting = Setting::parse(&key, &value).map_err(WireError::InvalidPayload)?;
                (self.settings.as_ref().expect("checked by the guard"))(setting);
                Ok(Answer::None)
            }
            MessageType::PermissionSet if self.grants.is_some() => {
                let set = parse(payload)?;
                (self.grants.as_ref().expect("checked by the guard"))(set);
                Ok(Answer::None)
            }
            MessageType::StorageSet if self.storage.is_some() => {
                let edit = parse(payload)?;
                (self.storage.as_ref().expect("checked by the guard"))(edit);
                Ok(Answer::None)
            }
            MessageType::PlatformSet if self.platforms.is_some() => {
                let PlatformSet { platform } = parse(payload)?;
                (self.platforms.as_ref().expect("checked by the guard"))(platform);
                Ok(Answer::None)
            }
            MessageType::DevReload if self.reloads.is_some() => {
                let reload = parse(payload)?;
                (self.reloads.as_ref().expect("checked by the guard"))(reload);
                Ok(Answer::None)
            }
            other => {
                self.ignore(&format!(
                    "ignored a `{}` message: the simulator doesn't take it",
                    other.name()
                ));
                unserved(&other, id.as_deref()).map_or(Ok(Answer::None), Err)
            }
        }
    }

    fn ignore(&self, message: &str) {
        self.log.log(&Record {
            level: Level::Debug,
            plugin: None,
            message,
            fields: &[],
        });
    }
}

/// The `error` for `error`, closing the connection when the protocol says so.
pub(crate) fn answer(error: &WireError, id: Option<&str>) -> Answer {
    let text = envelope("error", None, error.payload(id.map(str::to_owned)));
    if error.closes_connection() {
        Answer::Close(text)
    } else {
        Answer::Reply(text)
    }
}

fn parse<T: serde::de::DeserializeOwned>(payload: Json) -> Result<T, WireError> {
    serde_json::from_value(payload).map_err(|e| WireError::InvalidPayload(e.to_string()))
}
