//! Settings as the Windows and Linux hosts lay it out (spec §15.6): General's display, compact
//! width and hide in full screen (`NotchoHostKit`'s `GeneralSettingsModel`), then Settings → Plugins, `NotchoHostKit`'s `PluginsSettingsModel`, then notcho's Settings → Store
//! (`store_settings`), then Settings → Developer (`developer_settings`), as a column of rows a host makes a native control of each. Each change goes to the core, which reports the settings or the
//! list again; the rows are made again from them.

use notcho_core::services::settings::{COMPACT_WIDTH_RANGE, Hotkey, Modifier, Setting};
use notcho_protocol::event::Modifiers;
use notcho_protocol::geometry::DisplayId;
use serde_json::Value;

use crate::app_menu::CoreCommand;
use crate::app_mode::AppMode;
use crate::developer_settings::{DevSession, DeveloperConnection, DeveloperSettings};
use crate::host_text::{HostText, Message};
use crate::prompts::label;
use crate::settings::{DisplayChoice, HostSettings};
use crate::store_settings::Store;

/// How much Narrower and Wider change the compact width, in points.
const WIDTH_STEP: f64 = 8.0;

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
    /// The guest app it runs from (spec §15.8); `None` for one installed here.
    pub from: Option<String>,
    /// The key that signed it was revoked (ADR 0031); an older core's list leaves it out.
    pub revoked: bool,
    /// A marketplace blocked its version (ADR 0031); an older core's list leaves it out.
    pub blocked: bool,
    /// A paid plugin's license state as the core names it (ADR 0033); `None` for a free plugin.
    pub license: Option<String>,
    /// The days a paid plugin's trial has left; `None` otherwise, or from an older core. A trial
    /// lasts days, not years.
    pub trial_days: Option<u16>,
    /// A paid plugin's device key's fingerprint, which the buy and restore pages show too
    /// (NOT-543); `None` otherwise, or from an older core.
    pub device: Option<String>,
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
        let flag = |key: &str| match plugin.get(key) {
            None => Some(false),
            Some(value) => value.as_bool(),
        };
        let optional = |key: &str| match plugin.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(value) => value.as_str().map(|text| Some(text.to_owned())),
        };
        Some(Self {
            id: text("id")?,
            name: text("name")?,
            version: text("version")?,
            enabled: plugin.get("enabled")?.as_bool()?,
            requested: names("requested")?,
            granted: names("granted")?,
            error: optional("error")?,
            from: optional("from")?,
            revoked: flag("revoked")?,
            blocked: flag("blocked")?,
            license: optional("license")?,
            trial_days: match plugin.get("trialDays") {
                None | Some(Value::Null) => None,
                Some(days) => Some(days.as_u64().and_then(|d| u16::try_from(d).ok())?),
            },
            device: optional("device")?,
        })
    }

    fn is_granted(&self, permission: &str) -> bool {
        self.granted.iter().any(|p| p == permission)
    }
}

/// What a row's control does when the user presses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneAction {
    /// Shows the notch there.
    Display(DisplayChoice),
    /// Starts recording the hotkey: the next key pressed in Settings (`SettingsPane::record`); while
    /// recording, stops.
    RecordHotkey,
    /// Makes the compact slots `WIDTH_STEP` narrower, or wider, inside the core's range.
    Narrower,
    Wider,
    HideInFullScreen,
    /// Switches launch at login, which the host keeps with the OS (`login::switch`).
    LaunchAtLogin,
    /// Enables or disables the plugin; Re-enable enables it.
    Enabled(String),
    Permission {
        plugin: String,
        permission: String,
    },
    /// Asks to uninstall the plugin.
    Uninstall(String),
    /// Moves the plugin one place up the priority order, or down (spec §9.3).
    MoveUp(String),
    MoveDown(String),
    /// Turns the developer connection on or off (spec §13.4).
    DeveloperConnection,
    /// Allows the session's plugin to load, or denies it.
    Answer {
        session: DevSession,
        approved: bool,
    },
    /// Closes the session with this id.
    Disconnect(String),
    RevealLogs,
    /// Opens the store again after it failed.
    OpenStore,
    /// The store's search field: what is typed goes to `SettingsPane::typed`.
    StoreSearch,
    /// Shows only the store's listings of this category, or all of them again.
    StoreCategory(String),
    /// Installs or updates the plugin from the store.
    StoreInstall(String),
    /// Opens the paid plugin's listing to buy it, or the page that restores a purchase on this
    /// device (ADR 0033 §4).
    BuyLicense(String),
    RestoreLicense(String),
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
    /// A text field showing `label`, whose edits go to `SettingsPane::typed`. A host keeps the
    /// field the user types in when the rows are made again, with what they typed.
    Field(PaneAction),
}

/// One control of the column; an indented one belongs to the plugin above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    pub label: String,
    pub indent: bool,
    /// What a screen reader says for it instead of `label`, when `label` alone doesn't say enough.
    pub accessible_label: Option<String>,
}

impl Row {
    pub(crate) fn new(kind: RowKind, label: String, indent: bool) -> Self {
        Self {
            kind,
            label,
            indent,
            accessible_label: None,
        }
    }

    /// Whether `other` is this row's control, ticked or not and whatever it says: the one a host
    /// that makes Settings' controls again keeps the keyboard focus on.
    pub fn same_control(&self, other: &Row) -> bool {
        let unticked = |row: &Row| match &row.kind {
            RowKind::Check { action, .. } => RowKind::Check {
                on: false,
                action: action.clone(),
            },
            kind => kind.clone(),
        };
        unticked(self) == unticked(other)
    }
}

/// Why the hotkey isn't in use.
#[derive(Debug, Clone)]
enum HotkeyProblem {
    /// The key recorded can't be a hotkey.
    Recorded,
    /// The OS won't register it: the host's words.
    Os(String),
}

#[derive(Debug, Default)]
pub struct SettingsPane {
    /// The settings the core reported last.
    settings: HostSettings,
    /// The displays connected, by the ids the host reports them under.
    displays: Vec<DisplayId>,
    /// The hotkey as the host's OS names it; `None` while there is none.
    hotkey_name: Option<String>,
    /// Whether the host has named the hotkey: only then does it show, with the recorder.
    names_hotkey: bool,
    hotkey_problem: Option<HotkeyProblem>,
    /// Whether the next key pressed in Settings is the new hotkey.
    recording: bool,
    /// The list the core reported last; `None` until it reports one.
    plugins: Option<Vec<InstalledPlugin>>,
    /// The plugin whose uninstall waits for the user's confirmation.
    uninstalling: Option<InstalledPlugin>,
    /// Whether the app starts at login, once the host reports it: only then does it show.
    launch_at_login: Option<bool>,
    /// Settings → Developer, once the host gives it its connection.
    developer: Option<DeveloperSettings>,
    /// The store the core reported last.
    store: Option<Store>,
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

    /// The store as the core reported it.
    pub fn set_store(&mut self, store: Store) {
        self.store = Some(store);
    }

    /// What opening Settings asks the core: the store's catalog, in notcho (spec §15.8).
    pub fn opening(&self, mode: &AppMode) -> Option<CoreCommand> {
        mode.manages_plugins().then_some(CoreCommand::OpenStore)
    }

    /// The store's search field now has `typed`.
    pub fn typed(&mut self, typed: &str) -> Option<CoreCommand> {
        self.store.as_mut()?.typed(typed)
    }

    /// The core's settings; the developer connection starts or stops as its setting says.
    pub fn set_settings(&mut self, settings: &HostSettings) {
        self.settings = settings.clone();
        if let Some(developer) = &mut self.developer {
            developer.reported(settings.developer_connection);
        }
    }

    /// The `developerConnection` setting as the core reported it last: the menu's Developer Mode.
    pub fn developer_connection(&self) -> bool {
        self.settings.developer_connection
    }

    /// Shows Settings → Developer, over the host's `connection`, as the app `mode` has it.
    pub fn set_developer(&mut self, connection: Box<dyn DeveloperConnection>, mode: &AppMode) {
        self.developer = Some(DeveloperSettings::new(connection, mode));
    }

    /// Settings → Developer, which the host tells of the sessions that ask and end.
    pub fn developer(&mut self) -> Option<&mut DeveloperSettings> {
        self.developer.as_mut()
    }

    /// The displays connected, which Display offers.
    pub fn set_displays(&mut self, displays: Vec<DisplayId>) {
        self.displays = displays;
    }

    /// The hotkey the core reported, as the host's OS names it. A host that calls this offers the
    /// hotkey's recorder: it sends the keys pressed while `recording` to `record`.
    pub fn set_hotkey_name(&mut self, name: Option<String>) {
        (self.hotkey_name, self.names_hotkey) = (name, true);
    }

    /// Why the OS didn't register the hotkey, or `None` once it did.
    pub fn set_hotkey_problem(&mut self, problem: Option<String>) {
        self.hotkey_problem = problem.map(HotkeyProblem::Os);
    }

    /// Whether the app starts at login, as the OS has it. A host that calls this offers the switch:
    /// it switches it itself when `LaunchAtLogin` is pressed.
    pub fn set_launch_at_login(&mut self, on: bool) {
        self.launch_at_login = Some(on);
    }

    pub fn recording(&self) -> bool {
        self.recording
    }

    pub fn cancel_recording(&mut self) {
        self.recording = false;
    }

    /// A key pressed while recording: `key` as the setting names it (a letter, a digit, F1–F20;
    /// any other text for a key it can't name) and the modifiers held. Sent as the hotkey when it
    /// can be one, which ends recording; otherwise the problem shows and recording goes on.
    pub fn record(&mut self, key: &str, held: Modifiers) -> Option<CoreCommand> {
        if !self.recording {
            return None;
        }
        let modifiers = [
            (held.control, Modifier::Control),
            (held.option, Modifier::Option),
            (held.shift, Modifier::Shift),
            (held.command, Modifier::Command),
        ];
        let modifiers: Vec<_> = modifiers
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, m)| *m)
            .collect();
        let Ok(hotkey) = Hotkey::new(key, &modifiers) else {
            self.hotkey_problem = Some(HotkeyProblem::Recorded);
            return None;
        };
        (self.recording, self.hotkey_problem) = (false, None);
        Some(CoreCommand::SetSetting {
            key: "hotkey".to_owned(),
            value: Setting::Hotkey(hotkey).to_json().to_string(),
        })
    }

    pub fn rows(&self, text: &HostText) -> Vec<Row> {
        self.rows_in(text, &AppMode::Shared)
    }

    /// The rows as the app `mode` has them: a standalone app's one plugin is under Plugin, and
    /// only notcho uninstalls (spec §15.8).
    pub fn rows_in(&self, text: &HostText, mode: &AppMode) -> Vec<Row> {
        let heading = if mode.manages_plugins() {
            text.say("settings-plugins")
        } else {
            text.say("settings-plugin")
        };
        let mut rows = vec![Row::new(
            RowKind::Heading,
            text.say("settings-general"),
            false,
        )];
        self.general_rows(text, &mut rows);
        rows.push(Row::new(RowKind::Heading, heading, false));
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
                for (i, plugin) in plugins.iter().enumerate() {
                    let manages = mode.manages_plugins();
                    let moves = [
                        (manages && i > 0).then(|| PaneAction::MoveUp(plugin.id.clone())),
                        (manages && i + 1 < plugins.len())
                            .then(|| PaneAction::MoveDown(plugin.id.clone())),
                    ];
                    plugin_rows(plugin, text, manages, moves, &mut rows);
                }
            }
        }
        if let Some(store) = self.store.as_ref().filter(|_| mode.manages_plugins()) {
            store.rows(text, &mut rows);
        }
        if let Some(developer) = &self.developer {
            developer.rows(text, &mut rows);
        }
        rows
    }

    /// Display, with a choice per display connected and the chosen one even when it isn't (as
    /// `DisplayChoice.options` on macOS), the compact width with Narrower and Wider while it can
    /// change, and hide in full screen.
    fn general_rows(&self, text: &HostText, rows: &mut Vec<Row>) {
        rows.push(Row::new(RowKind::Text, text.say("settings-display"), false));
        let chosen = &self.settings.display;
        let mut choices = vec![
            DisplayChoice::BuiltIn,
            DisplayChoice::Main,
            DisplayChoice::All,
        ];
        choices.extend(self.displays.iter().cloned().map(DisplayChoice::Id));
        if !choices.contains(chosen) {
            choices.push(chosen.clone());
        }
        for choice in choices {
            let label = match &choice {
                DisplayChoice::BuiltIn => text.say("settings-display-built-in"),
                DisplayChoice::Main => text.say("settings-display-main"),
                DisplayChoice::All => text.say("settings-display-all"),
                DisplayChoice::Id(id) if self.displays.contains(id) => id.as_str().to_owned(),
                DisplayChoice::Id(id) => {
                    let gone = Message::new("settings-display-gone").arg("display", id.as_str());
                    text.render(&gone)
                }
            };
            let on = &choice == chosen;
            let action = PaneAction::Display(choice);
            rows.push(Row::new(RowKind::Check { on, action }, label, true));
        }
        self.hotkey_rows(text, rows);
        let width = self.settings.compact_width;
        let message = Message::new("settings-compact-width").arg("width", width.to_string());
        rows.push(Row::new(RowKind::Text, text.render(&message), false));
        if width > *COMPACT_WIDTH_RANGE.start() {
            let narrower = RowKind::Button(PaneAction::Narrower);
            rows.push(Row::new(narrower, text.say("settings-narrower"), true));
        }
        if width < *COMPACT_WIDTH_RANGE.end() {
            let wider = RowKind::Button(PaneAction::Wider);
            rows.push(Row::new(wider, text.say("settings-wider"), true));
        }
        let hides = RowKind::Check {
            on: self.settings.hides_in_full_screen,
            action: PaneAction::HideInFullScreen,
        };
        rows.push(Row::new(
            hides,
            text.say("settings-hide-in-full-screen"),
            false,
        ));
        if let Some(on) = self.launch_at_login {
            let action = PaneAction::LaunchAtLogin;
            let label = text.say("settings-launch-at-login");
            rows.push(Row::new(RowKind::Check { on, action }, label, false));
        }
    }

    /// The hotkey by name, the recorder's button, and why the hotkey isn't in use, if it isn't.
    fn hotkey_rows(&self, text: &HostText, rows: &mut Vec<Row>) {
        if !self.names_hotkey {
            return;
        }
        let name = match &self.hotkey_name {
            Some(name) => {
                text.render(&Message::new("settings-hotkey").arg("hotkey", name.as_str()))
            }
            None => text.say("settings-hotkey-none"),
        };
        rows.push(Row::new(RowKind::Text, name, false));
        let record = if self.recording {
            text.say("settings-hotkey-recording")
        } else {
            text.say("settings-hotkey-record")
        };
        rows.push(Row::new(
            RowKind::Button(PaneAction::RecordHotkey),
            record,
            true,
        ));
        let problem = match &self.hotkey_problem {
            None => return,
            Some(HotkeyProblem::Recorded) => text.say("settings-hotkey-invalid"),
            Some(HotkeyProblem::Os(problem)) => problem.clone(),
        };
        rows.push(Row::new(RowKind::Error, problem, true));
    }

    /// What pressing a row's control asks the core; Uninstall… asks the user first.
    pub fn act(&mut self, action: &PaneAction) -> Option<CoreCommand> {
        let find = |id: &str| self.plugins.iter().flatten().find(|p| p.id == id);
        let set = |setting: Setting, key: &str| {
            Some(CoreCommand::SetSetting {
                key: key.to_owned(),
                value: setting.to_json().to_string(),
            })
        };
        let width = |by: f64| {
            let (min, max) = COMPACT_WIDTH_RANGE.into_inner();
            Setting::CompactWidth((self.settings.compact_width + by).clamp(min, max))
        };
        match action {
            PaneAction::Display(choice) => set(Setting::Display(choice.clone()), "display"),
            PaneAction::LaunchAtLogin => None,
            PaneAction::RecordHotkey => {
                self.recording = !self.recording;
                None
            }
            PaneAction::Narrower => set(width(-WIDTH_STEP), "compactWidth"),
            PaneAction::Wider => set(width(WIDTH_STEP), "compactWidth"),
            PaneAction::HideInFullScreen => Some(CoreCommand::SetSetting {
                key: "hideInFullScreen".to_owned(),
                value: (!self.settings.hides_in_full_screen).to_string(),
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
            PaneAction::MoveUp(id) => self.swap(id, |i| i.checked_sub(1)),
            PaneAction::MoveDown(id) => self.swap(id, |i| Some(i + 1)),
            PaneAction::OpenStore => Some(CoreCommand::OpenStore),
            PaneAction::StoreSearch => None,
            PaneAction::StoreCategory(category) => {
                self.store.as_ref().map(|store| store.category(category))
            }
            PaneAction::StoreInstall(plugin) => Some(CoreCommand::InstallFromStore(plugin.clone())),
            PaneAction::BuyLicense(plugin) => Some(CoreCommand::OpenLicense {
                plugin: plugin.clone(),
                restore: false,
            }),
            PaneAction::RestoreLicense(plugin) => Some(CoreCommand::OpenLicense {
                plugin: plugin.clone(),
                restore: true,
            }),
            PaneAction::DeveloperConnection => Some(CoreCommand::developer_connection(
                !self.developer.as_ref().is_some_and(|d| d.on()),
            )),
            developer => {
                let settings = self.developer.as_mut()?;
                match developer {
                    PaneAction::Answer { session, approved } => {
                        settings.answer(session, *approved);
                    }
                    PaneAction::Disconnect(session) => settings.disconnect(session),
                    _ => settings.reveal_logs(),
                }
                None
            }
        }
    }

    /// Swaps the plugin `id` with the one at `with` its index, shown at once since the core
    /// doesn't report the list again, and sends the whole order as `priorityOrder` (spec §9.3).
    fn swap(&mut self, id: &str, with: fn(usize) -> Option<usize>) -> Option<CoreCommand> {
        let plugins = self.plugins.as_mut()?;
        let at = plugins.iter().position(|p| p.id == id)?;
        let to = with(at).filter(|&to| to < plugins.len())?;
        plugins.swap(at, to);
        let ids: Vec<_> = plugins.iter().map(|p| p.id.as_str()).collect();
        Some(CoreCommand::SetSetting {
            key: "priorityOrder".to_owned(),
            value: Value::from(ids).to_string(),
        })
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

/// A paid plugin's license state (ADR 0033): a note while it lets the plugin run (a trial's with
/// its days left), else an error with Buy… and Restore Purchase…; nothing for a state this host
/// doesn't know. Then its device's fingerprint, as the buy and restore pages show it (NOT-543).
fn license_rows(plugin: &InstalledPlugin, text: &HostText, rows: &mut Vec<Row>) {
    let Some(state) = plugin.license.as_deref() else {
        return;
    };
    let (kind, message) = match (state, plugin.trial_days) {
        ("trial", Some(days)) => (
            RowKind::Text,
            Message::new("settings-license-trial-days").arg("days", u64::from(days)),
        ),
        ("trial", None) => (RowKind::Text, Message::new("settings-license-trial")),
        ("licensed", _) => (RowKind::Text, Message::new("settings-license-licensed")),
        ("grace", _) => (RowKind::Text, Message::new("settings-license-grace")),
        ("missing", _) => (RowKind::Error, Message::new("settings-license-missing")),
        ("expired", _) => (RowKind::Error, Message::new("settings-license-expired")),
        ("revoked", _) => (RowKind::Error, Message::new("settings-license-revoked")),
        ("wrong-device", _) => (
            RowKind::Error,
            Message::new("settings-license-wrong-device"),
        ),
        ("out-of-range", _) => (
            RowKind::Error,
            Message::new("settings-license-out-of-range"),
        ),
        ("invalid", _) => (RowKind::Error, Message::new("settings-license-invalid")),
        _ => return,
    };
    let buys = kind == RowKind::Error;
    rows.push(Row::new(kind, text.render(&message), true));
    if let Some(device) = &plugin.device {
        let message = Message::new("settings-license-device").arg("device", device.as_str());
        rows.push(Row::new(RowKind::Text, text.render(&message), true));
    }
    if buys {
        let id = || plugin.id.clone();
        rows.push(Row::new(
            RowKind::Button(PaneAction::BuyLicense(id())),
            text.say("settings-license-buy"),
            true,
        ));
        rows.push(Row::new(
            RowKind::Button(PaneAction::RestoreLicense(id())),
            text.say("settings-license-restore"),
            true,
        ));
    }
}

/// A plugin's toggle, its id and version, a checkbox per permission it asks for, ticked when
/// granted, its last error with Re-enable, a warning when its key was revoked or its version
/// blocked, its license state, its `moves` up and down the order, and Uninstall… when
/// the app `uninstalls`. A guest's plugin names its app, where its permissions change, and lists
/// those granted read-only.
fn plugin_rows(
    plugin: &InstalledPlugin,
    text: &HostText,
    uninstalls: bool,
    moves: [Option<PaneAction>; 2],
    rows: &mut Vec<Row>,
) {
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
    if let Some(app) = &plugin.from {
        let from = Message::new("settings-from").arg("app", app.as_str());
        rows.push(Row::new(RowKind::Text, text.render(&from), true));
    }
    for permission in &plugin.requested {
        let label = label(permission, text);
        if plugin.from.is_some() {
            if plugin.is_granted(permission) {
                rows.push(Row::new(RowKind::Text, label, true));
            }
            continue;
        }
        let check = RowKind::Check {
            on: plugin.is_granted(permission),
            action: PaneAction::Permission {
                plugin: id(),
                permission: permission.clone(),
            },
        };
        rows.push(Row::new(check, label, true));
    }
    if let Some(error) = &plugin.error {
        rows.push(Row::new(RowKind::Error, error.clone(), true));
        let again = RowKind::Button(PaneAction::Enabled(id()));
        rows.push(Row::new(again, text.say("settings-re-enable"), true));
    }
    if plugin.revoked {
        rows.push(Row::new(RowKind::Error, text.say("settings-revoked"), true));
    }
    if plugin.blocked {
        rows.push(Row::new(RowKind::Error, text.say("settings-blocked"), true));
    }
    license_rows(plugin, text, rows);
    let name = || plugin.name.clone();
    let moves = moves.into_iter().zip([
        (
            text.say("settings-move-up"),
            Message::new("settings-move-up-named").arg("plugin", name()),
        ),
        (
            text.say("settings-move-down"),
            Message::new("settings-move-down-named").arg("plugin", name()),
        ),
    ]);
    for (action, (label, named)) in moves {
        if let Some(action) = action {
            rows.push(Row {
                accessible_label: Some(text.render(&named)),
                ..Row::new(RowKind::Button(action), label, true)
            });
        }
    }
    if uninstalls && plugin.from.is_none() {
        let uninstall = RowKind::Button(PaneAction::Uninstall(id()));
        rows.push(Row::new(uninstall, text.say("settings-uninstall"), true));
    }
}
