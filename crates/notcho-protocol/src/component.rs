//! The component registry (spec §10.4, §10.5): one typed props struct per component, parsed from
//! the JSON a plugin renders. Parsing is the trust boundary: every rule here is checked there.

use std::fmt;
use std::num::NonZeroU32;

use serde::de::{Deserializer, Error as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Why a component's props were refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropsError {
    pub component: String,
    /// The prop the error is about, when there is one to blame.
    pub prop: Option<String>,
    pub message: String,
}

impl fmt::Display for PropsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.prop {
            Some(prop) => write!(f, "{}.{prop}: {}", self.component, self.message),
            None => write!(f, "{}: {}", self.component, self.message),
        }
    }
}

impl std::error::Error for PropsError {}

// ---- Numbers ------------------------------------------------------------------------------------

/// `v` is finite and `v >= 0` (or `> 0` when `strict`).
fn check_length<E: serde::de::Error>(v: f64, strict: bool) -> Result<f64, E> {
    let ok = v.is_finite() && if strict { v > 0.0 } else { v >= 0.0 };
    if ok {
        Ok(v)
    } else {
        Err(E::custom(format!(
            "{v} must be a finite number {}",
            if strict { "above 0" } else { "of 0 or more" }
        )))
    }
}

fn non_negative<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    check_length(f64::deserialize(d)?, false)
}

fn positive<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    check_length(f64::deserialize(d)?, true)
}

fn opt_non_negative<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    non_negative(d).map(Some)
}

fn opt_positive<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    positive(d).map(Some)
}

/// A progress value: 0 to 1, or `null` for indeterminate.
fn opt_unit<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Option::<f64>::deserialize(d)? {
        Some(v) if !(0.0..=1.0).contains(&v) => Err(D::Error::custom(format!(
            "value {v} must be between 0 and 1, or null"
        ))),
        v => Ok(v),
    }
}

// ---- Strings with rules -------------------------------------------------------------------------

/// The id of a plugin callback; the JSX runtime swaps functions for these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(try_from = "String", into = "String")]
pub struct HandlerId(String);

impl HandlerId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for HandlerId {
    type Error = String;
    fn try_from(id: String) -> Result<Self, String> {
        if id.trim().is_empty() {
            Err("a handler id must not be blank".into())
        } else {
            Ok(Self(id))
        }
    }
}

impl From<HandlerId> for String {
    fn from(id: HandlerId) -> Self {
        id.0
    }
}

/// A semantic colour name, mapped to a system colour by each host, or a hex value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(try_from = "String", into = "String")]
#[ts(type = "string")]
pub enum Color {
    Named(String),
    Hex(String),
}

impl Color {
    pub const NAMES: &'static [&'static str] = &[
        "primary",
        "secondary",
        "tertiary",
        "accent",
        "red",
        "orange",
        "yellow",
        "green",
        "mint",
        "teal",
        "cyan",
        "blue",
        "indigo",
        "purple",
        "pink",
        "brown",
        "gray",
        "white",
        "black",
    ];

    /// `#RGB`, `#RRGGBB`, `#RRGGBBAA` (either case), or one of [`Color::NAMES`].
    pub fn parse(s: &str) -> Result<Self, String> {
        if Self::NAMES.contains(&s) {
            return Ok(Self::Named(s.into()));
        }
        match s.strip_prefix('#') {
            Some(digits)
                if matches!(digits.len(), 3 | 6 | 8)
                    && digits.chars().all(|c| c.is_ascii_hexdigit()) =>
            {
                Ok(Self::Hex(s.into()))
            }
            _ => Err(format!(
                "`{s}` is not a colour: use a colour name or #RGB, #RRGGBB or #RRGGBBAA"
            )),
        }
    }
}

impl TryFrom<String> for Color {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        Self::parse(&s)
    }
}

impl From<Color> for String {
    fn from(c: Color) -> Self {
        match c {
            Color::Named(s) | Color::Hex(s) => s,
        }
    }
}

/// A name from the curated icon set; each host maps it (SF Symbols on macOS, Lucide in the simulator).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(try_from = "String", into = "String")]
pub struct IconName(String);

impl IconName {
    pub const NAMES: &'static [&'static str] = &[
        // Media
        "play",
        "pause",
        "stop",
        "skip-forward",
        "skip-back",
        "fast-forward",
        "rewind",
        "shuffle",
        "repeat",
        "volume",
        "volume-low",
        "volume-off",
        "mic",
        "mic-off",
        "music",
        "headphones",
        "radio",
        "video",
        "camera",
        "image",
        // Time
        "timer",
        "clock",
        "alarm",
        "calendar",
        "stopwatch",
        "hourglass",
        // Status
        "check",
        "check-circle",
        "x",
        "x-circle",
        "alert",
        "alert-circle",
        "info",
        "help",
        "bell",
        "bell-off",
        "star",
        "heart",
        "flag",
        "bookmark",
        "pin",
        // Communication
        "message",
        "mail",
        "phone",
        "phone-off",
        "send",
        "at-sign",
        "user",
        "users",
        "share",
        // System
        "battery",
        "battery-low",
        "battery-charging",
        "wifi",
        "wifi-off",
        "bluetooth",
        "cpu",
        "hard-drive",
        "monitor",
        "laptop",
        "keyboard",
        "mouse",
        "power",
        "lock",
        "unlock",
        "key",
        "shield",
        "eye",
        "eye-off",
        "settings",
        "sliders",
        // Weather
        "sun",
        "moon",
        "cloud",
        "cloud-rain",
        "cloud-snow",
        "cloud-lightning",
        "wind",
        "thermometer",
        "droplet",
        "umbrella",
        // Actions and navigation
        "plus",
        "minus",
        "edit",
        "trash",
        "copy",
        "clipboard",
        "download",
        "upload",
        "refresh",
        "search",
        "filter",
        "link",
        "external-link",
        "home",
        "menu",
        "more-horizontal",
        "chevron-up",
        "chevron-down",
        "chevron-left",
        "chevron-right",
        "arrow-up",
        "arrow-down",
        "arrow-left",
        "arrow-right",
        // Other
        "file",
        "folder",
        "globe",
        "map-pin",
        "navigation",
        "zap",
        "flame",
        "coffee",
        "gift",
        "cart",
        "dollar",
        "code",
        "terminal",
        "git-branch",
        "activity",
        "trending-up",
        "trending-down",
        "bar-chart",
    ];

    pub fn parse(s: &str) -> Result<Self, String> {
        if Self::NAMES.contains(&s) {
            Ok(Self(s.into()))
        } else {
            Err(format!("unknown icon `{s}`"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for IconName {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        Self::parse(&s)
    }
}

impl From<IconName> for String {
    fn from(n: IconName) -> Self {
        n.0
    }
}

/// A relative path inside the plugin package, or an `https:` URL (fetched by the core, never the renderer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(try_from = "String", into = "String")]
#[ts(type = "string")]
pub enum ImageSrc {
    Package(String),
    Remote(String),
}

impl ImageSrc {
    pub fn parse(s: &str) -> Result<Self, String> {
        let refuse = || {
            Err(format!(
                "src `{s}` must be a relative path inside the package or an https: URL"
            ))
        };
        if let Some(rest) = s.strip_prefix("https://") {
            return if rest.is_empty() {
                refuse()
            } else {
                Ok(Self::Remote(s.into()))
            };
        }
        let segments: Vec<&str> = s.split(['/', '\\']).collect();
        // A colon means a scheme (`data:`, `http:`) or a drive (`C:`); a leading separator means absolute.
        if s.is_empty() || s.contains(':') || segments[0].is_empty() || segments.contains(&"..") {
            return refuse();
        }
        Ok(Self::Package(s.into()))
    }
}

impl TryFrom<String> for ImageSrc {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        Self::parse(&s)
    }
}

impl From<ImageSrc> for String {
    fn from(src: ImageSrc) -> Self {
        match src {
            ImageSrc::Package(s) | ImageSrc::Remote(s) => s,
        }
    }
}

// ---- Enum props ---------------------------------------------------------------------------------

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Row,
    #[default]
    Column,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    Between,
}

/// Start and end follow the layout direction, so right-to-left layouts mirror them.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum OverlayAlign {
    TopStart,
    Top,
    TopEnd,
    Start,
    #[default]
    Center,
    End,
    BottomStart,
    Bottom,
    BottomEnd,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum TextStyle {
    LargeTitle,
    Title,
    Headline,
    #[default]
    Body,
    Callout,
    Subheadline,
    Footnote,
    Caption,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum TextWeight {
    #[default]
    Regular,
    Medium,
    Semibold,
    Bold,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum DateStyle {
    #[default]
    Clock,
    Time,
    Timer,
    Relative,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum ImageFit {
    #[default]
    Contain,
    Cover,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum ButtonVariant {
    Primary,
    #[default]
    Secondary,
    Plain,
    Destructive,
}

// ---- Props --------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StackProps {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub direction: Direction,
    #[serde(default, deserialize_with = "non_negative")]
    #[ts(optional = nullable)]
    pub spacing: f64,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub align: Align,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub justify: Justify,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OverlayProps {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub align: OverlayAlign,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpacerProps {
    #[serde(
        default,
        deserialize_with = "opt_non_negative",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub min_length: Option<f64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

/// For components with no props of their own: `Divider` and `List`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlainProps {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TextProps {
    pub value: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub style: TextStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub lines: Option<NonZeroU32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub weight: TextWeight,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DateTextProps {
    /// Epoch milliseconds; required by every style except `clock`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub date: Option<i64>,
    pub style: DateStyle,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub counts_down: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

const fn default_icon_size() -> f64 {
    16.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IconProps {
    pub name: IconName,
    #[serde(default = "default_icon_size", deserialize_with = "positive")]
    #[ts(optional = nullable)]
    pub size: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageProps {
    pub src: ImageSrc,
    #[serde(
        default,
        deserialize_with = "opt_positive",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub width: Option<f64>,
    #[serde(
        default,
        deserialize_with = "opt_positive",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub height: Option<f64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub fit: ImageFit,
    #[serde(default, deserialize_with = "non_negative")]
    #[ts(optional = nullable)]
    pub radius: f64,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ButtonProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon: Option<IconName>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub variant: ButtonVariant,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToggleProps {
    pub value: bool,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SliderProps {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    /// `None` for a continuous slider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProgressBarProps {
    /// 0 to 1, or `None` (null or missing) for indeterminate.
    #[serde(default, deserialize_with = "opt_unit")]
    #[ts(optional)]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

const fn default_ring_size() -> f64 {
    20.0
}

const fn default_line_width() -> f64 {
    3.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProgressRingProps {
    #[serde(default, deserialize_with = "opt_unit")]
    #[ts(optional)]
    pub value: Option<f64>,
    #[serde(default = "default_ring_size", deserialize_with = "positive")]
    #[ts(optional = nullable)]
    pub size: f64,
    #[serde(default = "default_line_width", deserialize_with = "positive")]
    #[ts(optional = nullable)]
    pub line_width: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TextFieldProps {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub accessibility_hidden: bool,
}

/// A parsed component, and the props it ignored.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub component: Component,
    pub unknown_props: Vec<String>,
}

// ---- Registry -----------------------------------------------------------------------------------

/// Declares every component once: its props type, whether it is limited to the expanded slot,
/// whether it takes children, and its handlers.
macro_rules! registry {
    ($($name:ident($props:ty), expanded_only: $expanded:literal, children: $children:literal, handlers: [$($handler:literal),*];)*) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
        #[serde(tag = "type", content = "props")]
        pub enum Component {
            $($name($props),)*
        }

        impl Component {
            /// Every component name, as a plugin writes it.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($name)),*];

            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$name(_) => stringify!($name),)*
                }
            }

            pub fn accessibility_hidden(&self) -> bool {
                match self {
                    $(Self::$name(p) => p.accessibility_hidden,)*
                }
            }

            /// Deserialize `props` as the props of `kind`, calling `on_unknown` with the path of each
            /// prop that was skipped; `None` when `kind` is not a component.
            fn deserialize_props(kind: &str, props: Value, mut on_unknown: impl FnMut(serde_ignored::Path)) -> Option<Result<Self, serde_path_to_error::Error<serde_json::Error>>> {
                match kind {
                    $(stringify!($name) => Some(serde_path_to_error::deserialize(serde_ignored::Deserializer::new(props, &mut on_unknown)).map(Self::$name)),)*
                    _ => None,
                }
            }

            /// The handlers a node of this component may carry in its `handlers` map (§10.1); empty for
            /// non-interactive components.
            pub fn handler_names(name: &str) -> &'static [&'static str] {
                match name {
                    $(stringify!($name) => &[$($handler),*],)*
                    _ => &[],
                }
            }

            /// Components that may have child nodes: the containers (spec §10.5).
            pub fn takes_children(name: &str) -> bool {
                match name {
                    $(stringify!($name) => $children,)*
                    _ => false,
                }
            }

            /// Components that may not appear in the compact slots (spec §10.5).
            pub fn is_expanded_only(name: &str) -> bool {
                match name {
                    $(stringify!($name) => $expanded,)*
                    _ => false,
                }
            }
        }
    };
}

registry! {
    Stack(StackProps), expanded_only: false, children: true, handlers: [];
    Overlay(OverlayProps), expanded_only: false, children: true, handlers: [];
    Spacer(SpacerProps), expanded_only: false, children: false, handlers: [];
    Divider(PlainProps), expanded_only: true, children: false, handlers: [];
    Text(TextProps), expanded_only: false, children: false, handlers: [];
    DateText(DateTextProps), expanded_only: false, children: false, handlers: [];
    Icon(IconProps), expanded_only: false, children: false, handlers: [];
    Image(ImageProps), expanded_only: false, children: false, handlers: [];
    Button(ButtonProps), expanded_only: true, children: false, handlers: ["onPress"];
    Toggle(ToggleProps), expanded_only: true, children: false, handlers: ["onChange"];
    Slider(SliderProps), expanded_only: true, children: false, handlers: ["onChange", "onCommit"];
    ProgressBar(ProgressBarProps), expanded_only: false, children: false, handlers: [];
    ProgressRing(ProgressRingProps), expanded_only: false, children: false, handlers: [];
    TextField(TextFieldProps), expanded_only: true, children: false, handlers: ["onChange", "onSubmit"];
    List(PlainProps), expanded_only: true, children: true, handlers: [];
}

impl Component {
    /// Parse a plugin's props for the component `kind`, checking every rule. Props this version
    /// doesn't know (from a newer SDK) are skipped and listed in `unknown_props` (§10.2).
    pub fn parse(kind: &str, props: Value) -> Result<Parsed, PropsError> {
        let error = |prop: Option<String>, message: String| PropsError {
            component: kind.into(),
            prop,
            message,
        };
        if !props.is_object() {
            return Err(error(None, "props must be an object".into()));
        }
        let mut unknown = Vec::new();
        let component = Self::deserialize_props(kind, props, |path| unknown.push(path.to_string()))
            .ok_or_else(|| error(None, format!("unknown component `{kind}`")))?
            .map_err(|e| {
                // "." is the props object itself, e.g. a missing required prop.
                let path = e.path().to_string();
                error((path != ".").then_some(path), e.into_inner().to_string())
            })?;
        component
            .check()
            .map_err(|(prop, message)| error(Some(prop.into()), message))?;
        Ok(Parsed {
            component,
            unknown_props: unknown,
        })
    }

    /// Rules that span more than one prop; an error names the prop it blames.
    fn check(&self) -> Result<(), (&'static str, String)> {
        match self {
            Self::DateText(d) if d.date.is_none() && d.style != DateStyle::Clock => {
                Err(("date", "date is required unless style is clock".into()))
            }
            Self::Button(b) if b.label.is_none() && b.icon.is_none() => {
                Err(("label", "a button needs a label or an icon".into()))
            }
            Self::Slider(s) if s.min >= s.max => Err((
                "min",
                format!("min ({}) must be less than max ({})", s.min, s.max),
            )),
            Self::Slider(s) if s.step.is_some_and(|step| step <= 0.0) => {
                Err(("step", "step must be above 0".into()))
            }
            Self::Slider(s) if !(s.min..=s.max).contains(&s.value) => Err((
                "value",
                format!("value {} must be between min and max", s.value),
            )),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::check_length;
    use serde_json::Error;

    #[test]
    fn lengths_must_be_finite() {
        // JSON can't carry infinity or NaN, so this is only reachable from Rust.
        for v in [f64::INFINITY, f64::NAN] {
            assert!(check_length::<Error>(v, false).is_err());
            assert!(check_length::<Error>(v, true).is_err());
        }
    }
}
