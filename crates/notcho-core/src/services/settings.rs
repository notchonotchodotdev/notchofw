//! The settings service (spec §15.6): the user's settings, typed and with their defaults, over the
//! [`SettingsRepo`] document. A stored value of the wrong type or out of range falls back to its
//! default with a warning; a change is checked, applied live (the caller gets it back to pass on)
//! and saved, keeping fields this build doesn't know. Nothing is saved over a file from a newer
//! notcho, or over one that couldn't be read.

use std::ops::RangeInclusive;
use std::sync::Arc;

use notcho_protocol::bridge::NotchAppearance;
use notcho_protocol::geometry::DisplayId;
use serde_json::{Value, json};

use crate::geometry::COMPACT_WIDTH;
use crate::host::{HostNotice, Notifier, Severity};
use crate::l10n::{self, Message};
use crate::settings::{Settings, SettingsRepo};
use crate::state::DisplayChoice;

/// The `compactWidth` setting's range, in points (spec §9.1).
pub const COMPACT_WIDTH_RANGE: RangeInclusive<f64> = 24.0..=COMPACT_WIDTH;

/// A hotkey modifier, in the order hotkeys list them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Modifier {
    Control,
    Option,
    Shift,
    Command,
}

impl Modifier {
    const ALL: [Self; 4] = [Self::Control, Self::Option, Self::Shift, Self::Command];

    fn name(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Option => "option",
            Self::Shift => "shift",
            Self::Command => "command",
        }
    }
}

/// The global hotkey (spec §15.2): a letter or digit with `⌃` or `⌘` (and any of `⌥`, `⇧`), or a
/// function key F1–F20 with any modifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    key: String,
    modifiers: Vec<Modifier>,
}

impl Hotkey {
    /// Normalises the key to upper case and the modifiers to their order, once each.
    pub fn new(key: &str, modifiers: &[Modifier]) -> Result<Self, String> {
        let mut modifiers = modifiers.to_vec();
        modifiers.sort_unstable();
        modifiers.dedup();
        let key = key.to_ascii_uppercase();
        let function = key
            .strip_prefix('F')
            .and_then(|n| n.parse::<u8>().ok())
            .filter(|n| (1..=20).contains(n));
        let key = match function {
            Some(n) => format!("F{n}"),
            None if key.len() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric()) => {
                if !modifiers.contains(&Modifier::Control)
                    && !modifiers.contains(&Modifier::Command)
                {
                    return Err(format!("the hotkey {key} needs control or command"));
                }
                key
            }
            None => {
                return Err(format!(
                    "a hotkey is a letter, a digit or F1 to F20, not {key:?}"
                ));
            }
        };
        Ok(Self { key, modifiers })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn modifiers(&self) -> &[Modifier] {
        &self.modifiers
    }
}

/// Every setting the service knows, with its value.
#[derive(Debug, Clone, PartialEq)]
pub struct UserSettings {
    pub display: DisplayChoice,
    pub hotkey: Hotkey,
    pub compact_width: f64,
    pub hide_in_full_screen: bool,
    pub hide_from_sharing: bool,
    /// Plugin ids, first first; the rest follow by category (spec §9.3).
    pub priority_order: Vec<String>,
    /// The user's notch look, under a plugin's and over the built-in defaults (spec §9.1).
    pub appearance: NotchAppearance,
    /// Off at every start (spec §13.4), so it is never stored.
    pub developer_connection: bool,
    /// Whether the user has seen the onboarding (spec §15.6): it shows while this is off.
    pub onboarded: bool,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            display: DisplayChoice::BuiltIn,
            hotkey: Hotkey {
                key: "N".to_owned(),
                modifiers: vec![Modifier::Control, Modifier::Option],
            },
            compact_width: COMPACT_WIDTH,
            hide_in_full_screen: true,
            hide_from_sharing: false,
            priority_order: Vec::new(),
            appearance: NotchAppearance::default(),
            developer_connection: false,
            onboarded: false,
        }
    }
}

impl UserSettings {
    /// Every setting under its key, as the settings file stores it and [`Setting::parse`] reads
    /// it: what hosts are told so they can apply the settings they own (spec §15.6).
    pub fn to_json(&self) -> Value {
        json!({
            "display": Setting::Display(self.display.clone()).to_json(),
            "hotkey": Setting::Hotkey(self.hotkey.clone()).to_json(),
            "compactWidth": self.compact_width,
            "hideInFullScreen": self.hide_in_full_screen,
            "hideFromSharing": self.hide_from_sharing,
            "priorityOrder": self.priority_order,
            "appearance": self.appearance,
            "developerConnection": self.developer_connection,
            "onboarded": self.onboarded,
        })
    }

    /// Sets one field; returns whether its value changed.
    fn apply(&mut self, setting: &Setting) -> bool {
        fn replace<T: PartialEq + Clone>(field: &mut T, value: &T) -> bool {
            let changed = field != value;
            value.clone_into(field);
            changed
        }
        match setting {
            Setting::Display(v) => replace(&mut self.display, v),
            Setting::Hotkey(v) => replace(&mut self.hotkey, v),
            Setting::CompactWidth(v) => replace(&mut self.compact_width, v),
            Setting::HideInFullScreen(v) => replace(&mut self.hide_in_full_screen, v),
            Setting::HideFromSharing(v) => replace(&mut self.hide_from_sharing, v),
            Setting::PriorityOrder(v) => replace(&mut self.priority_order, v),
            Setting::Appearance(v) => replace(&mut self.appearance, v),
            Setting::DeveloperConnection(v) => replace(&mut self.developer_connection, v),
            Setting::Onboarded(v) => replace(&mut self.onboarded, v),
        }
    }
}

/// One setting and its new value.
#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    Display(DisplayChoice),
    Hotkey(Hotkey),
    CompactWidth(f64),
    HideInFullScreen(bool),
    HideFromSharing(bool),
    PriorityOrder(Vec<String>),
    Appearance(NotchAppearance),
    DeveloperConnection(bool),
    Onboarded(bool),
}

/// The keys of the stored settings, in the document.
const STORED: [&str; 8] = [
    "display",
    "hotkey",
    "compactWidth",
    "hideInFullScreen",
    "hideFromSharing",
    "priorityOrder",
    "appearance",
    "onboarded",
];

/// Where earlier builds stored the enabled plugins, which the registry owns now.
const LEGACY_ENABLED: &str = "enabledPlugins";

impl Setting {
    /// Its key in the document; `None` for one that is never stored.
    fn key(&self) -> Option<&'static str> {
        Some(match self {
            Self::Display(_) => "display",
            Self::Hotkey(_) => "hotkey",
            Self::CompactWidth(_) => "compactWidth",
            Self::HideInFullScreen(_) => "hideInFullScreen",
            Self::HideFromSharing(_) => "hideFromSharing",
            Self::PriorityOrder(_) => "priorityOrder",
            Self::Appearance(_) => "appearance",
            Self::Onboarded(_) => "onboarded",
            Self::DeveloperConnection(_) => return None,
        })
    }

    /// The ranges and rules the types don't already hold.
    fn check(&self) -> Result<(), String> {
        match self {
            Self::CompactWidth(width) if !COMPACT_WIDTH_RANGE.contains(width) => {
                Err(format!("compactWidth must be 24 to 120 pt, not {width}"))
            }
            Self::PriorityOrder(ids) => check_ids(ids),
            _ => Ok(()),
        }
    }

    /// As the settings file stores it, and as `Core::set_setting` takes it.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Display(DisplayChoice::BuiltIn) => json!("builtIn"),
            Self::Display(DisplayChoice::Main) => json!("main"),
            Self::Display(DisplayChoice::All) => json!("all"),
            Self::Display(DisplayChoice::Id(id)) => json!({ "id": id.as_str() }),
            Self::Hotkey(hotkey) => {
                let modifiers: Vec<_> = hotkey.modifiers.iter().map(|m| m.name()).collect();
                json!({ "key": hotkey.key, "modifiers": modifiers })
            }
            Self::CompactWidth(width) => json!(width),
            Self::HideInFullScreen(on)
            | Self::HideFromSharing(on)
            | Self::DeveloperConnection(on)
            | Self::Onboarded(on) => {
                json!(on)
            }
            Self::PriorityOrder(ids) => json!(ids),
            // Its numbers are clamped where it is applied, as a plugin's are.
            Self::Appearance(appearance) => json!(appearance),
        }
    }

    /// The setting `key` holding `value`, checked: as stored, or as a host sends a change.
    pub fn parse(key: &str, value: &Value) -> Result<Self, String> {
        let setting = match key {
            "display" => Self::Display(display(value)?),
            "hotkey" => Self::Hotkey(hotkey(value)?),
            "compactWidth" => Self::CompactWidth(value.as_f64().ok_or("not a number")?),
            "hideInFullScreen" => Self::HideInFullScreen(value.as_bool().ok_or("not a boolean")?),
            "hideFromSharing" => Self::HideFromSharing(value.as_bool().ok_or("not a boolean")?),
            "priorityOrder" => Self::PriorityOrder(strings(value)?),
            "appearance" => {
                Self::Appearance(serde_json::from_value(value.clone()).map_err(|e| e.to_string())?)
            }
            "developerConnection" => {
                Self::DeveloperConnection(value.as_bool().ok_or("not a boolean")?)
            }
            "onboarded" => Self::Onboarded(value.as_bool().ok_or("not a boolean")?),
            _ => return Err(format!("no setting is called {key:?}")),
        };
        setting.check()?;
        Ok(setting)
    }
}

fn display(value: &Value) -> Result<DisplayChoice, String> {
    match value {
        Value::String(s) if s == "builtIn" => Ok(DisplayChoice::BuiltIn),
        Value::String(s) if s == "main" => Ok(DisplayChoice::Main),
        Value::String(s) if s == "all" => Ok(DisplayChoice::All),
        _ => {
            let id = value["id"]
                .as_str()
                .ok_or("not builtIn, main, all or { id }")?;
            DisplayId::new(id)
                .map(DisplayChoice::Id)
                .map_err(|e| e.to_string())
        }
    }
}

fn hotkey(value: &Value) -> Result<Hotkey, String> {
    let key = value["key"].as_str().ok_or("no key")?;
    let modifiers = value["modifiers"]
        .as_array()
        .ok_or("no modifiers")?
        .iter()
        .map(|name| {
            Modifier::ALL
                .into_iter()
                .find(|m| name.as_str() == Some(m.name()))
                .ok_or_else(|| format!("{name} is not a modifier"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Hotkey::new(key, &modifiers)
}

fn strings(value: &Value) -> Result<Vec<String>, String> {
    value
        .as_array()
        .ok_or("not a list")?
        .iter()
        .map(|id| {
            id.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{id} is not an id"))
        })
        .collect()
}

fn check_ids(ids: &[String]) -> Result<(), String> {
    for (i, id) in ids.iter().enumerate() {
        if id.is_empty() || ids[..i].contains(id) {
            return Err(format!("plugin ids must be distinct and not empty: {id:?}"));
        }
    }
    Ok(())
}

/// The user's settings, live, and where they are saved.
pub struct SettingsService {
    repo: Arc<dyn SettingsRepo>,
    notifier: Arc<dyn Notifier>,
    document: Settings,
    current: UserSettings,
    read_only: bool,
    legacy_enabled: Vec<String>,
}

impl SettingsService {
    /// Loads the settings and shows what went wrong as notices: the repo's warning, each invalid
    /// field, or a file that couldn't be read (the defaults apply, and nothing is saved over it).
    pub fn load(repo: Arc<dyn SettingsRepo>, notifier: Arc<dyn Notifier>) -> Self {
        let (mut document, read_only) = match repo.load() {
            Ok(loaded) => {
                if let Some(warning) = &loaded.warning {
                    notify(&*notifier, Severity::Warning, &warning.message());
                }
                let read_only = loaded.read_only();
                (loaded.settings, read_only)
            }
            Err(e) => {
                let message = Message::new("settings-not-loaded").arg("error", e.message());
                notify(&*notifier, Severity::Error, &message);
                (Settings::new(), true)
            }
        };
        let legacy_enabled = document
            .remove(LEGACY_ENABLED)
            .and_then(|list| list.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect();
        let mut current = UserSettings::default();
        for key in STORED {
            let Some(value) = document.get(key) else {
                continue;
            };
            match Setting::parse(key, value) {
                Ok(setting) => {
                    current.apply(&setting);
                }
                Err(reason) => notify(
                    &*notifier,
                    Severity::Warning,
                    &Message::new("setting-invalid")
                        .arg("key", key)
                        .arg("error", reason),
                ),
            }
        }
        Self {
            repo,
            notifier,
            document,
            current,
            read_only,
            legacy_enabled,
        }
    }

    /// The enabled plugins an earlier build stored here, once, for the registry to enable; the
    /// next save drops them from the file.
    pub fn take_legacy_enabled(&mut self) -> Vec<String> {
        std::mem::take(&mut self.legacy_enabled)
    }

    pub fn current(&self) -> &UserSettings {
        &self.current
    }

    /// Checks and applies `setting`, and saves it. Returns the change to apply live, or `None`
    /// when the value is the one already set; a save that fails is shown as an error notice.
    pub fn set(&mut self, setting: Setting) -> Result<Option<Setting>, String> {
        setting.check()?;
        if !self.current.apply(&setting) {
            return Ok(None);
        }
        if let Some(key) = setting.key() {
            self.document.insert(key.to_owned(), setting.to_json());
            self.save();
        }
        Ok(Some(setting))
    }

    fn save(&self) {
        if self.read_only {
            return;
        }
        if let Err(e) = self.repo.save(&self.document) {
            let message = Message::new("settings-not-saved").arg("error", e.message());
            notify(&*self.notifier, Severity::Error, &message);
        }
    }
}

fn notify(notifier: &dyn Notifier, severity: Severity, message: &Message) {
    notifier.notify(HostNotice {
        severity,
        plugin: None,
        message: l10n::render(message),
    });
}
