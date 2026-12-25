//! Events a host pushes into the core (spec §6), and the UI events a plugin's handlers receive
//! (§10.3). UI events also travel as JSON (SDK, simulator), so they are checked when parsed.

use std::fmt;

use serde::de::{Deserializer, Error as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bridge::ColorScheme;
use crate::component::{Component, HandlerId};
use crate::geometry::{DisplayId, DisplayInfo, Point};
use crate::permission::PermissionDecision;

/// Everything a host reports to the core. In JSON `{ type, value }`, e.g.
/// `{ "type": "focus", "value": true }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostEvent {
    DisplaysChanged(Vec<DisplayInfo>),
    Pointer(PointerEvent),
    /// Only while the panel is key.
    Key(KeyEvent),
    /// The global hotkey, with the display the user is on, whose notch it opens in all-displays
    /// mode (§15.3).
    Hotkey {
        display: DisplayId,
    },
    Focus(bool),
    UiEvent(UiEvent),
    AppearanceChanged(Appearance),
    System(SystemEvent),
    ClipboardText {
        request_id: RequestId,
        text: Option<String>,
    },
    PermissionDecision(PermissionDecision),
    /// The user declined the install the prompt `request_id` asked about: nothing is installed.
    PermissionCancelled {
        request_id: RequestId,
    },
    /// The user clicked the page dot of `plugin`'s page (§9.2).
    SelectPage {
        plugin: String,
    },
}

impl HostEvent {
    /// Every `type`, in declaration order; any other is from a newer host and is ignored.
    pub const TYPES: &'static [&'static str] = &[
        "displaysChanged",
        "pointer",
        "key",
        "hotkey",
        "focus",
        "uiEvent",
        "appearanceChanged",
        "system",
        "clipboardText",
        "permissionDecision",
        "permissionCancelled",
        "selectPage",
    ];
}

/// Pointer input on one display's notch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct PointerEvent {
    pub display: DisplayId,
    pub kind: PointerKind,
}

/// What the pointer did; points are display-local (§6.1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum PointerKind {
    Enter,
    Exit,
    /// Moved inside the shape.
    Move(Point),
    Click(Point),
    ClickOutside,
}

/// Modifier keys held during a key event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct Modifiers {
    pub control: bool,
    pub option: bool,
    pub shift: bool,
    pub command: bool,
}

impl Modifiers {
    pub fn is_empty(self) -> bool {
        !(self.control || self.option || self.shift || self.command)
    }
}

/// The keys the panel acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Key {
    Escape,
    Return,
    Tab,
    Left,
    Right,
    Character(char),
    /// F1, F2, …
    Function(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl fmt::Display for KeyEvent {
    /// The way macOS shows a shortcut: modifiers in the order ⌃⌥⇧⌘, then the key (`⌃⌥N`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.modifiers;
        for (held, symbol) in [
            (m.control, "⌃"),
            (m.option, "⌥"),
            (m.shift, "⇧"),
            (m.command, "⌘"),
        ] {
            if held {
                f.write_str(symbol)?;
            }
        }
        match self.key {
            Key::Escape => f.write_str("⎋"),
            Key::Return => f.write_str("↩"),
            Key::Tab => f.write_str("⇥"),
            Key::Left => f.write_str("←"),
            Key::Right => f.write_str("→"),
            Key::Character(c) => write!(f, "{}", c.to_uppercase()),
            Key::Function(n) => write!(f, "F{n}"),
        }
    }
}

/// System settings that change how the notch is drawn, and the preferences plugins read from them
/// (`Preferences`, spec §11.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct Appearance {
    pub reduce_motion: bool,
    pub increase_contrast: bool,
    /// BCP 47, e.g. `en-CA`: the region's formats.
    pub locale: String,
    pub right_to_left: bool,
    /// The user's preferred languages, BCP 47, the first preferred first.
    pub languages: Vec<String>,
    pub color_scheme: ColorScheme,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SystemEvent {
    WillSleep,
    DidWake,
    ScreenLocked,
    ScreenUnlocked,
    /// The wall clock or time zone changed.
    ClockChanged,
    /// Full screen is per display (ADR 0003).
    FullScreenChanged {
        display: DisplayId,
        on: bool,
    },
}

/// Matches a host's reply to the core's request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[serde(transparent)]
pub struct RequestId(pub u64);

/// A handler fired, from the tree revision it was rendered in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct UiEvent {
    pub revision: u64,
    pub handler: HandlerId,
    #[serde(default, deserialize_with = "ui_value")]
    pub value: UiValue,
}

/// The value a handler receives.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
#[serde(untagged)]
pub enum UiValue {
    #[default]
    None,
    Bool(bool),
    Number(f64),
    Text(String),
}

fn ui_value<'de, D: Deserializer<'de>>(d: D) -> Result<UiValue, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(UiValue::None),
        Value::Bool(b) => Ok(UiValue::Bool(b)),
        // serde_json numbers are always finite and fit an f64 (without arbitrary_precision).
        Value::Number(n) => Ok(UiValue::Number(n.as_f64().unwrap_or_default())),
        Value::String(s) => Ok(UiValue::Text(s)),
        other => Err(D::Error::custom(format!(
            "a UI event value must be null, true/false, a number or text, not {other}"
        ))),
    }
}

/// Whether `value` has the type `component`'s `handler` receives: a slider sends numbers, a toggle
/// true or false, a text field text, and a button nothing.
pub fn check_value(component: &str, handler: &str, value: &UiValue) -> Result<(), String> {
    if !Component::handler_names(component).contains(&handler) {
        return Err(format!("`{component}` has no handler `{handler}`"));
    }
    let (expected, ok) = match component {
        "Toggle" => ("true or false", matches!(value, UiValue::Bool(_))),
        "Slider" => ("a number", matches!(value, UiValue::Number(_))),
        "TextField" => ("text", matches!(value, UiValue::Text(_))),
        _ => ("no value", matches!(value, UiValue::None)),
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{component}.{handler} receives {expected}, not {value:?}"
        ))
    }
}
