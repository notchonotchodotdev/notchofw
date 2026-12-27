//! Settings → Developer as the Windows and Linux hosts have it (spec §13.4, §15.6):
//! `NotchoHostKit`'s `DeveloperSettingsModel`. The connection listens while the core reports the
//! `developerConnection` setting on; each session's first load of a plugin waits for the user's
//! approval, the earliest first; approved sessions can be disconnected.

use crate::app_menu::CoreCommand;
use crate::app_mode::AppMode;
use crate::host_text::{HostText, Message};
use crate::plugin_settings::{PaneAction, Row, RowKind};

/// A plugin one `notcho dev --app` session side-loads, each approved on its own: `id` is the
/// session's, `plugin` the plugin's id, which names the storage and grants it gets, and `name` the
/// one its manifest gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevSession {
    pub id: String,
    pub plugin: String,
    pub name: String,
}

/// The developer connection's listener on `127.0.0.1` (notcho-ffi's `DeveloperListener`) and the
/// app's logs: an adapter. The host tells `DeveloperSettings` when a session asks and when one ends.
pub trait DeveloperConnection {
    /// Listens and writes `developer.json`.
    fn start(&mut self);
    /// Closes every session and the listener and deletes `developer.json`.
    fn stop(&mut self);
    fn answer(&mut self, session: &str, plugin: &str, approved: bool);
    fn disconnect(&mut self, session: &str);
    /// Shows the app's log file.
    fn reveal_logs(&mut self);
}

pub struct DeveloperSettings {
    connection: Box<dyn DeveloperConnection>,
    /// Whether the app has a developer connection: notcho, and a standalone app's development
    /// build (spec §15.8). Without one it never listens, and only Reveal Logs shows.
    connects: bool,
    /// The `developerConnection` setting as the core reported it last.
    on: bool,
    /// The sessions' plugins waiting for approval, the earliest first.
    waiting: Vec<DevSession>,
    /// The approved ones, in the order they were approved.
    approved: Vec<DevSession>,
}

impl std::fmt::Debug for DeveloperSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeveloperSettings")
            .field("on", &self.on)
            .field("waiting", &self.waiting)
            .field("approved", &self.approved)
            .finish_non_exhaustive()
    }
}

impl DeveloperSettings {
    pub fn new(connection: Box<dyn DeveloperConnection>, mode: &AppMode) -> Self {
        Self {
            connection,
            connects: mode.has_developer_connection(),
            on: false,
            waiting: Vec::new(),
            approved: Vec::new(),
        }
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// The session's plugin whose approval the user is asked for: the earliest.
    pub fn asking(&self) -> Option<&DevSession> {
        self.waiting.first()
    }

    pub fn approved(&self) -> &[DevSession] {
        &self.approved
    }

    /// The core reported the setting: turning off disconnects every session.
    pub fn reported(&mut self, on: bool) {
        let on = on && self.connects;
        if on == self.on {
            return;
        }
        self.on = on;
        if on {
            return self.connection.start();
        }
        (self.approved, self.waiting) = (Vec::new(), Vec::new());
        self.connection.stop();
    }

    /// The listener didn't start: the toggle goes off, and the returned command turns the setting
    /// off in the core too, so the toggle doesn't show a connection that isn't listening.
    pub fn failed(&mut self) -> CoreCommand {
        self.reported(false);
        CoreCommand::SetSetting {
            key: "developerConnection".to_owned(),
            value: false.to_string(),
        }
    }

    /// A session's first load of a plugin. True when it waits for the user, so the host brings
    /// Settings forward; one arriving after the connection turned off is denied.
    pub fn asked(&mut self, session: DevSession) -> bool {
        if !self.on {
            self.connection.answer(&session.id, &session.plugin, false);
            return false;
        }
        self.waiting.push(session);
        true
    }

    /// The user's answer; one for a session no longer waiting does nothing.
    pub fn answer(&mut self, session: &DevSession, approved: bool) {
        let Some(at) = self.waiting.iter().position(|s| s == session) else {
            return;
        };
        let session = self.waiting.remove(at);
        self.connection
            .answer(&session.id, &session.plugin, approved);
        if approved {
            self.approved.push(session);
        }
    }

    /// Closes the whole session, unloading every plugin it loaded.
    pub fn disconnect(&mut self, session: &str) {
        self.approved.retain(|s| s.id != session);
        self.connection.disconnect(session);
    }

    /// The connection closed: the CLI quit or lost the socket.
    pub fn ended(&mut self, session: &str) {
        self.approved.retain(|s| s.id != session);
        self.waiting.retain(|s| s.id != session);
    }

    /// The app quits: the listener stops, deleting `developer.json`.
    pub fn quit(&mut self) {
        self.reported(false);
    }

    pub fn reveal_logs(&mut self) {
        self.connection.reveal_logs();
    }

    /// The section: the connection's toggle, the approval asked for with Allow and Deny, the
    /// approved sessions with Disconnect, and Reveal Logs.
    pub fn rows(&self, text: &HostText, rows: &mut Vec<Row>) {
        rows.push(Row::new(
            RowKind::Heading,
            text.say("settings-developer"),
            false,
        ));
        if self.connects {
            self.connection_rows(text, rows);
        }
        rows.push(Row::new(
            RowKind::Button(PaneAction::RevealLogs),
            text.say("settings-reveal-logs"),
            true,
        ));
    }

    fn connection_rows(&self, text: &HostText, rows: &mut Vec<Row>) {
        let toggle = RowKind::Check {
            on: self.on,
            action: PaneAction::DeveloperConnection,
        };
        rows.push(Row::new(
            toggle,
            text.say("settings-developer-connection"),
            false,
        ));
        let detail = text.say("settings-developer-connection-detail");
        rows.push(Row::new(RowKind::Text, detail, true));
        let named = |message: Message, s: &DevSession| {
            let message = message
                .arg("name", s.name.as_str())
                .arg("plugin", s.plugin.as_str());
            text.render(&message)
        };
        if let Some(asking) = self.asking() {
            let question = named(Message::new("settings-developer-asking"), asking);
            rows.push(Row::new(RowKind::Error, question, false));
            let detail = text.say("settings-developer-asking-detail");
            rows.push(Row::new(RowKind::Text, detail, true));
            let answers = [
                (true, text.say("settings-developer-allow")),
                (false, text.say("settings-developer-deny")),
            ];
            for (approved, label) in answers {
                let answer = PaneAction::Answer {
                    session: asking.clone(),
                    approved,
                };
                rows.push(Row::new(RowKind::Button(answer), label, true));
            }
        }
        let approved = text.say("settings-developer-approved");
        rows.push(Row::new(RowKind::Text, approved, false));
        if self.approved.is_empty() {
            let none = text.say("settings-developer-none");
            rows.push(Row::new(RowKind::Text, none, true));
        }
        for session in &self.approved {
            let name = named(Message::new("settings-developer-session"), session);
            rows.push(Row::new(RowKind::Text, name, true));
            let disconnect = RowKind::Button(PaneAction::Disconnect(session.id.clone()));
            let label = text.say("settings-developer-disconnect");
            rows.push(Row::new(disconnect, label, true));
        }
    }
}
