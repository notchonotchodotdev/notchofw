//! Settings as the Windows and Linux hosts lay it out (spec §15.6): General's hide in full screen,
//! then Settings → Plugins, `NotchoHostKit`'s `PluginsSettingsModel`, as a column of rows a host
//! makes a native control of each. Each change goes to the core, which reports the settings or the
//! list again; the rows are made again from them.

use serde_json::Value;

use crate::app_menu::CoreCommand;
use crate::host_text::{HostText, Message};
use crate::prompts::label;
use crate::settings::HostSettings;

/// One installed plugin as the core reports it (`PluginsObserver`, spec §14.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    /// Permissions by their manifest names.
    pub requested: Vec<String>,
    pub granted: Vec<String>,
    /// Why crashes or code that couldn't start disabled it.
    pub error: Option<String>,
}

impl InstalledPlugin {
    /// The core's JSON array, highest priority first; `None` when it doesn't parse.
    pub fn list(json: &str) -> Option<Vec<Self>> {
        let list: Value = serde_json::from_str(json).ok()?;
        list.as_array()?.iter().map(Self::from_json).collect()
    }

    fn from_json(plugin: &Value) -> Option<Self> {
        let text = |key: &str| plugin.get(key)?.as_str().map(str::to_owned);
        let names = |key: &str| -> Option<Vec<String>> {
            let list = plugin.get(key)?.as_array()?;
            list.iter().map(|p| p.as_str().map(str::to_owned)).collect()
        };
        let error = match plugin.get("error") {
            None | Some(Value::Null) => None,
            Some(error) => Some(error.as_str()?.to_owned()),
        };
        Some(Self {
            id: text("id")?,
            name: text("name")?,
            version: text("version")?,
            enabled: plugin.get("enabled")?.as_bool()?,
            requested: names("requested")?,
            granted: names("granted")?,
            error,
        })
    }

    fn is_granted(&self, permission: &str) -> bool {
        self.granted.iter().any(|p| p == permission)
    }
}

/// What a row's control does when the user presses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneAction {
    HideInFullScreen,
    /// Enables or disables the plugin; Re-enable enables it.
    Enabled(String),
    Permission {
        plugin: String,
        permission: String,
    },
    /// Asks to uninstall the plugin.
    Uninstall(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    Heading,
    Text,
    /// A plugin's last error.
    Error,
    Check {
        on: bool,
        action: PaneAction,
    },
    Button(PaneAction),
}

/// One control of the column; an indented one belongs to the plugin above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    pub label: String,
    pub indent: bool,
}

impl Row {
    fn new(kind: RowKind, label: String, indent: bool) -> Self {
        Self {
            kind,
            label,
            indent,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SettingsPane {
    hides_in_full_screen: bool,
    /// The list the core reported last; `None` until it reports one.
    plugins: Option<Vec<InstalledPlugin>>,
    /// The plugin whose uninstall waits for the user's confirmation.
    uninstalling: Option<InstalledPlugin>,
}

impl Default for SettingsPane {
    fn default() -> Self {
        Self {
            hides_in_full_screen: HostSettings::default().hides_in_full_screen,
            plugins: None,
            uninstalling: None,
        }
    }
}

impl SettingsPane {
    pub fn plugins(&self) -> Option<&[InstalledPlugin]> {
        self.plugins.as_deref()
    }

    /// The core's list; an uninstall waiting for a plugin no longer in it is dropped.
    pub fn set_plugins(&mut self, plugins: Vec<InstalledPlugin>) {
        if let Some(asked) = &self.uninstalling
            && !plugins.iter().any(|p| p.id == asked.id)
        {
            self.uninstalling = None;
        }
        self.plugins = Some(plugins);
    }

    pub fn set_settings(&mut self, settings: &HostSettings) {
        self.hides_in_full_screen = settings.hides_in_full_screen;
    }

    pub fn rows(&self, text: &HostText) -> Vec<Row> {
        let mut rows = vec![
            Row::new(RowKind::Heading, text.say("settings-general"), false),
            Row::new(
                RowKind::Check {
                    on: self.hides_in_full_screen,
                    action: PaneAction::HideInFullScreen,
                },
                text.say("settings-hide-in-full-screen"),
                false,
            ),
            Row::new(RowKind::Heading, text.say("settings-plugins"), false),
        ];
        match self.plugins.as_deref() {
            None => rows.push(Row::new(
                RowKind::Text,
                text.say("settings-loading-plugins"),
                false,
            )),
            Some([]) => rows.push(Row::new(
                RowKind::Text,
                text.say("settings-no-plugins"),
                false,
            )),
            Some(plugins) => {
                for plugin in plugins {
                    plugin_rows(plugin, text, &mut rows);
                }
            }
        }
        rows
    }

    /// What pressing a row's control asks the core; Uninstall… asks the user first.
    pub fn act(&mut self, action: &PaneAction) -> Option<CoreCommand> {
        let find = |id: &str| self.plugins.iter().flatten().find(|p| p.id == id);
        match action {
            PaneAction::HideInFullScreen => Some(CoreCommand::SetSetting {
                key: "hideInFullScreen".to_owned(),
                value: (!self.hides_in_full_screen).to_string(),
            }),
            PaneAction::Enabled(id) => {
                find(id).map(|p| CoreCommand::set_enabled(!p.enabled, &p.id))
            }
            PaneAction::Permission { plugin, permission } => find(plugin).map(|p| {
                let flips = |name: &str| (name == permission) != p.is_granted(name);
                CoreCommand::Grant {
                    plugin: p.id.clone(),
                    permissions: p.requested.iter().filter(|n| flips(n)).cloned().collect(),
                }
            }),
            PaneAction::Uninstall(id) => {
                self.uninstalling = find(id).cloned();
                None
            }
        }
    }

    pub fn uninstalling(&self) -> Option<&InstalledPlugin> {
        self.uninstalling.as_ref()
    }

    /// What the confirmation asks, while one waits.
    pub fn uninstall_question(&self, text: &HostText) -> Option<String> {
        let plugin = self.uninstalling.as_ref()?;
        let question =
            Message::new("settings-uninstall-question").arg("name", plugin.name.as_str());
        Some(text.render(&question))
    }

    pub fn confirm_uninstall(&mut self) -> Option<CoreCommand> {
        let plugin = self.uninstalling.take()?;
        Some(CoreCommand::Uninstall(plugin.id))
    }

    pub fn cancel_uninstall(&mut self) {
        self.uninstalling = None;
    }
}

/// A plugin's toggle, its id and version, a checkbox per permission it asks for, ticked when
/// granted, its last error with Re-enable, and Uninstall….
fn plugin_rows(plugin: &InstalledPlugin, text: &HostText, rows: &mut Vec<Row>) {
    let id = || plugin.id.clone();
    rows.push(Row::new(
        RowKind::Check {
            on: plugin.enabled,
            action: PaneAction::Enabled(id()),
        },
        plugin.name.clone(),
        false,
    ));
    let detail = format!("{} {}", plugin.id, plugin.version);
    rows.push(Row::new(RowKind::Text, detail, true));
    for permission in &plugin.requested {
        let check = RowKind::Check {
            on: plugin.is_granted(permission),
            action: PaneAction::Permission {
                plugin: id(),
                permission: permission.clone(),
            },
        };
        rows.push(Row::new(check, label(permission).to_owned(), true));
    }
    if let Some(error) = &plugin.error {
        rows.push(Row::new(RowKind::Error, error.clone(), true));
        let again = RowKind::Button(PaneAction::Enabled(id()));
        rows.push(Row::new(again, text.say("settings-re-enable"), true));
    }
    let uninstall = RowKind::Button(PaneAction::Uninstall(id()));
    rows.push(Row::new(uninstall, text.say("settings-uninstall"), true));
}
