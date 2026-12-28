//! The permission prompt before an install (spec §12.3): `NotchoHostKit`'s `PermissionSheet` and
//! `PermissionPrompts`, for a host's native dialog.

use std::collections::VecDeque;

use notcho_protocol::event::{HostEvent, RequestId};
use notcho_protocol::permission::{Permission, PermissionDecision, Replaces, Signer};

use crate::host_text::{HostText, Message};

/// What the core asks the user (the `PermissionPrompter` port's request), with permissions by
/// their manifest names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptRequest {
    pub id: u64,
    pub name: String,
    pub author: Option<String>,
    pub version: String,
    pub permissions: Vec<String>,
    /// The installed version an update replaces.
    pub replaces: Option<Replaces>,
    /// Shown already granted: on an update, the previous grants still asked for.
    pub preselected: Vec<String>,
    /// Who signed the package (ADR 0031); `None` when it is unsigned.
    pub signer: Option<Signer>,
}

/// One permission's checkbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub permission: String,
    pub label: String,
    pub checked: bool,
}

/// The prompt as shown: one checkbox per permission, ticked only when preselected, so the user
/// grants each one themselves. The text is the Mac's, from the hosts' catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionSheet {
    pub title: String,
    pub message: String,
    /// The confirming button's title.
    pub confirm: String,
    pub choices: Vec<Choice>,
    /// What the user ticks before a downgrade can be confirmed; `None` for anything else.
    pub acknowledgement: Option<String>,
}

impl PermissionSheet {
    pub fn new(request: &PromptRequest, text: &HostText) -> Self {
        let (name, version) = (request.name.as_str(), request.version.as_str());
        let mut message = request.author.as_ref().map_or_else(String::new, |author| {
            text.render(&Message::new("prompt-by").arg("author", author.as_str()))
        });
        message += &signature(request.signer.as_ref(), text);
        let replacing = |message: Message, installed: &str| {
            message
                .arg("name", name)
                .arg("installed", installed)
                .arg("version", version)
        };
        let (title, confirm, acknowledgement) = match &request.replaces {
            Some(Replaces {
                version: installed,
                downgrade: true,
                ..
            }) => {
                message += &text.say("prompt-downgrade-detail");
                (
                    text.render(&replacing(Message::new("prompt-downgrade"), installed)),
                    text.say("prompt-downgrade-button"),
                    Some(text.say("prompt-downgrade-anyway")),
                )
            }
            Some(Replaces {
                version: installed, ..
            }) => {
                message += &text.say("prompt-update-detail");
                (
                    text.render(&replacing(Message::new("prompt-update"), installed)),
                    text.say("prompt-update-button"),
                    None,
                )
            }
            None => (
                text.render(
                    &Message::new("prompt-install")
                        .arg("name", name)
                        .arg("version", version),
                ),
                text.say("prompt-install-button"),
                None,
            ),
        };
        if request.replaces.as_ref().is_some_and(|r| r.paid) {
            message += &text.say("prompt-paid-detail");
        }
        message += &if request.permissions.is_empty() {
            text.say("prompt-no-permissions")
        } else {
            text.say("prompt-permissions")
        };
        let choices = request
            .permissions
            .iter()
            .map(|permission| Choice {
                permission: permission.clone(),
                label: label(permission, text),
                checked: request.preselected.contains(permission),
            })
            .collect();
        Self {
            title,
            message,
            confirm,
            choices,
            acknowledgement,
        }
    }

    /// Whether the confirming button is enabled: a downgrade only once acknowledged.
    pub fn may_confirm(&self, acknowledged: bool) -> bool {
        self.acknowledgement.is_none() || acknowledged
    }
}

/// What the prompt says of the package's signature (ADR 0031).
fn signature(signer: Option<&Signer>, text: &HostText) -> String {
    let Some(signer) = signer else {
        return text.say("prompt-unsigned");
    };
    let key = signer.fingerprint.as_str();
    let mut said = text.render(&signer.marketplace.as_ref().map_or_else(
        || Message::new("prompt-signed").arg("key", key),
        |m| {
            Message::new("prompt-countersigned")
                .arg("marketplace", m.as_str())
                .arg("key", key)
        },
    ));
    if signer.newly_signed {
        said += &text.say("prompt-newly-signed");
    }
    said
}

/// What a permission lets the plugin do; a name from a newer core is shown as it is.
pub fn label(permission: &str, text: &HostText) -> String {
    match permission {
        "notch.alert" => text.say("permission-notch-alert"),
        "storage" => text.say("permission-storage"),
        "network" => text.say("permission-network"),
        "clipboard.read" => text.say("permission-clipboard-read"),
        "clipboard.write" => text.say("permission-clipboard-write"),
        "openUrl" => text.say("permission-open-url"),
        other => other.to_owned(),
    }
}

/// What the host does for the prompts.
#[derive(Debug, Clone, PartialEq)]
pub enum PromptAction {
    /// Show the prompt for `request` (its sheet is [`PermissionSheet::new`]), whose answer goes
    /// to [`PermissionPrompts::answer`] with its id.
    Show(PromptRequest),
    /// Close the prompt shown, without an answer.
    Close,
    /// Send the core the user's answer.
    Send(HostEvent),
}

/// The permission prompts the core asks for, shown one at a time in the order asked. An answer
/// grants what was ticked of what was asked, in the asked order; cancelling declines the install.
/// A prompt the core dismisses closes, or leaves the queue, and a late answer to it is ignored.
#[derive(Debug, Default)]
pub struct PermissionPrompts {
    queued: VecDeque<PromptRequest>,
    shown: Option<PromptRequest>,
}

impl PermissionPrompts {
    pub fn ask(&mut self, request: PromptRequest) -> Vec<PromptAction> {
        self.queued.push_back(request);
        self.show_next()
    }

    /// Whether the prompt `id` is the one shown, so a command from its window answers it; a
    /// late one from a prompt closed since never answers the next.
    pub fn shows(&self, id: u64) -> bool {
        self.shown.as_ref().is_some_and(|r| r.id == id)
    }

    pub fn dismiss(&mut self, id: u64) -> Vec<PromptAction> {
        if self.shows(id) {
            self.shown = None;
            return [PromptAction::Close]
                .into_iter()
                .chain(self.show_next())
                .collect();
        }
        self.queued.retain(|r| r.id != id);
        Vec::new()
    }

    /// The user answered the prompt `id`: the permissions ticked, or `None` if they cancelled.
    pub fn answer(&mut self, id: u64, ticked: Option<Vec<String>>) -> Vec<PromptAction> {
        let Some(request) = self.shown.take_if(|r| r.id == id) else {
            return Vec::new();
        };
        let request_id = RequestId(id);
        let event = match ticked {
            Some(ticked) => HostEvent::PermissionDecision(PermissionDecision {
                request_id,
                granted: request
                    .permissions
                    .iter()
                    .filter(|p| ticked.contains(p))
                    .filter_map(|p| permission(p))
                    .collect(),
            }),
            None => HostEvent::PermissionCancelled { request_id },
        };
        [PromptAction::Send(event)]
            .into_iter()
            .chain(self.show_next())
            .collect()
    }

    fn show_next(&mut self) -> Vec<PromptAction> {
        if self.shown.is_some() {
            return Vec::new();
        }
        let Some(request) = self.queued.pop_front() else {
            return Vec::new();
        };
        self.shown = Some(request.clone());
        vec![PromptAction::Show(request)]
    }
}

/// The permission named `name`; `None` for one this core doesn't know.
fn permission(name: &str) -> Option<Permission> {
    serde_json::from_value(serde_json::Value::String(name.to_owned())).ok()
}
