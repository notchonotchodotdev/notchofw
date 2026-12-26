//! The permission prompt before an install (spec §12.3): `NotchoHostKit`'s `PermissionSheet` and
//! `PermissionPrompts`, for a host's native dialog.

use std::collections::VecDeque;

use notcho_protocol::event::{HostEvent, RequestId};
use notcho_protocol::permission::{Permission, PermissionDecision, Replaces, Signer};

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
/// grants each one themselves. The text is the Mac's, in English: the Windows and Linux hosts
/// have no string resources yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionSheet {
    pub title: String,
    pub message: String,
    /// The confirming button's title.
    pub confirm: &'static str,
    pub choices: Vec<Choice>,
    /// What the user ticks before a downgrade can be confirmed; `None` for anything else.
    pub acknowledgement: Option<&'static str>,
}

impl PermissionSheet {
    pub fn new(request: &PromptRequest) -> Self {
        let (name, version) = (&request.name, &request.version);
        let mut message = request
            .author
            .as_ref()
            .map_or_else(String::new, |author| format!("By {author}. "));
        message += &signature(request.signer.as_ref());
        let (title, confirm, acknowledgement) = match &request.replaces {
            Some(Replaces {
                version: installed,
                downgrade: true,
            }) => {
                message += "This version is older than the installed one, which it replaces. ";
                (
                    format!("Downgrade “{name}” {installed} to {version}?"),
                    "Downgrade",
                    Some("Install the older version anyway"),
                )
            }
            Some(Replaces {
                version: installed, ..
            }) => {
                message += "This replaces the installed plugin and keeps its data. ";
                (
                    format!("Update “{name}” {installed} to {version}?"),
                    "Update",
                    None,
                )
            }
            None => (format!("Install “{name}” {version}?"), "Install", None),
        };
        message += if request.permissions.is_empty() {
            "It asks for no permissions."
        } else {
            "It asks to:"
        };
        let choices = request
            .permissions
            .iter()
            .map(|permission| Choice {
                permission: permission.clone(),
                label: label(permission).to_owned(),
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
fn signature(signer: Option<&Signer>) -> String {
    let Some(signer) = signer else {
        return "notcho can't tell who made this plugin or whether it was changed. ".to_owned();
    };
    let key = &signer.fingerprint;
    let mut text = signer.marketplace.as_ref().map_or_else(
        || format!("Verified: signed by its developer (key {key}). "),
        |m| format!("Checked by {m} and signed by its developer (key {key}). "),
    );
    if signer.newly_signed {
        text += "The installed version isn't signed; from now on, only updates signed with this key can replace it. ";
    }
    text
}

/// What a permission lets the plugin do; a name from a newer core is shown as it is.
pub fn label(permission: &str) -> &str {
    match permission {
        "notch.alert" => "Show alerts in the notch",
        "storage" => "Keep its own data",
        "network" => "Use the network",
        "clipboard.read" => "Read the clipboard",
        "clipboard.write" => "Write to the clipboard",
        "openUrl" => "Open links",
        other => other,
    }
}

/// What the host does for the prompts.
#[derive(Debug, Clone, PartialEq)]
pub enum PromptAction {
    /// Show the prompt `id`, whose answer goes to [`PermissionPrompts::answer`].
    Show { id: u64, sheet: PermissionSheet },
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
        let sheet = PermissionSheet::new(&request);
        let id = request.id;
        self.shown = Some(request);
        vec![PromptAction::Show { id, sheet }]
    }
}

/// The permission named `name`; `None` for one this core doesn't know.
fn permission(name: &str) -> Option<Permission> {
    serde_json::from_value(serde_json::Value::String(name.to_owned())).ok()
}
