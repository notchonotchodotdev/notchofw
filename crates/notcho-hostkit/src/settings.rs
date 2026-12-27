//! The settings a host applies itself (spec §15.6), from the JSON the core reports every setting
//! in: `NotchoHostKit`'s `HostSettings` and `HostSettingsApplier`.

use notcho_core::geometry::COMPACT_WIDTH;
use notcho_core::services::settings::Setting;
pub use notcho_core::state::DisplayChoice;
use notcho_protocol::event::Modifiers;
use serde_json::Value;

/// The global hotkey (spec §15.2) as the core stores it: a letter, a digit or F1–F20, upper case,
/// and the modifiers held. The core has checked it against the rules already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    pub key: String,
    pub modifiers: Modifiers,
}

impl Hotkey {
    /// The `hotkey` setting, `{ "key", "modifiers" }`; `None` when malformed.
    fn from_setting(value: &Value) -> Option<Self> {
        let key = value.get("key")?.as_str()?.to_owned();
        let mut modifiers = Modifiers::default();
        for name in value.get("modifiers")?.as_array()? {
            let held = match name.as_str()? {
                "control" => &mut modifiers.control,
                "option" => &mut modifiers.option,
                "shift" => &mut modifiers.shift,
                "command" => &mut modifiers.command,
                _ => return None,
            };
            *held = true;
        }
        Some(Self { key, modifiers })
    }
}

/// The settings the Windows and Linux hosts apply themselves, and those Settings shows that the
/// core applies (a malformed one reads as its default).
#[derive(Debug, Clone, PartialEq)]
pub struct HostSettings {
    /// `None` when it is missing or malformed: nothing is registered.
    pub hotkey: Option<Hotkey>,
    /// The `hideInFullScreen` setting: on when missing (ADR 0003).
    pub hides_in_full_screen: bool,
    /// Where the notch is shown: the built-in display when missing.
    pub display: DisplayChoice,
    /// The compact slots' width in points, 24–120: 120 when missing.
    pub compact_width: f64,
    /// Whether the user has seen the onboarding (spec §15.6): off when missing, so it shows.
    pub onboarded: bool,
    /// Whether the developer connection listens (spec §13.4): off when missing.
    pub developer_connection: bool,
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            hotkey: None,
            hides_in_full_screen: true,
            display: DisplayChoice::BuiltIn,
            compact_width: COMPACT_WIDTH,
            onboarded: false,
            developer_connection: false,
        }
    }
}

impl HostSettings {
    /// `None` for text that isn't a settings object; a malformed setting reads as missing.
    pub fn from_json(json: &str) -> Option<Self> {
        let settings: Value = serde_json::from_str(json).ok()?;
        let settings = settings.as_object()?;
        // The core's own checks, as it reads the settings file.
        let checked = |key| settings.get(key).and_then(|v| Setting::parse(key, v).ok());
        let defaults = Self::default();
        Some(Self {
            hotkey: settings.get("hotkey").and_then(Hotkey::from_setting),
            hides_in_full_screen: settings
                .get("hideInFullScreen")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            display: match checked("display") {
                Some(Setting::Display(display)) => display,
                _ => defaults.display,
            },
            compact_width: match checked("compactWidth") {
                Some(Setting::CompactWidth(width)) => width,
                _ => defaults.compact_width,
            },
            onboarded: matches!(checked("onboarded"), Some(Setting::Onboarded(true))),
            developer_connection: matches!(
                checked("developerConnection"),
                Some(Setting::DeveloperConnection(true))
            ),
        })
    }
}

/// A setting to apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingChange {
    Hotkey(Option<Hotkey>),
    HidesInFullScreen(bool),
}

/// Applies each setting the first time, then only when it changes, so an unchanged hotkey isn't
/// registered again, nor its conflict reported again.
#[derive(Debug, Default)]
pub struct SettingsApplier {
    applied: Option<HostSettings>,
}

impl SettingsApplier {
    pub fn apply(&mut self, settings: HostSettings) -> Vec<SettingChange> {
        let previous = self.applied.replace(settings.clone());
        let mut changes = Vec::new();
        if previous
            .as_ref()
            .is_none_or(|p| p.hotkey != settings.hotkey)
        {
            changes.push(SettingChange::Hotkey(settings.hotkey));
        }
        if previous.is_none_or(|p| p.hides_in_full_screen != settings.hides_in_full_screen) {
            changes.push(SettingChange::HidesInFullScreen(
                settings.hides_in_full_screen,
            ));
        }
        changes
    }
}
