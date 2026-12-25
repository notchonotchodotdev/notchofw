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

/// `v` is finite and within 0–1.
fn check_opacity<E: serde::de::Error>(v: f64) -> Result<f64, E> {
    if (0.0..=1.0).contains(&v) {
        Ok(v)
    } else {
        Err(E::custom(format!("opacity {v} must be between 0 and 1")))
    }
}

fn opt_opacity<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    check_opacity(f64::deserialize(d)?).map(Some)
}

/// A progress value: 0 to 1 (left out, not `null`, for indeterminate).
fn opt_unit<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match f64::deserialize(d)? {
        v if (0.0..=1.0).contains(&v) => Ok(Some(v)),
        v => Err(D::Error::custom(format!(
            "value {v} must be between 0 and 1"
        ))),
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

const ICON_COUNT: usize = IconName::SYMBOLS.len();

const fn icon_names() -> [&'static str; ICON_COUNT] {
    let mut names = [""; ICON_COUNT];
    let mut i = 0;
    while i < ICON_COUNT {
        names[i] = IconName::SYMBOLS[i].0;
        i += 1;
    }
    names
}

/// A name from the curated icon set; each host maps it (SF Symbols on macOS, Lucide in the simulator).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(try_from = "String", into = "String")]
#[schemars(extend("enum" = IconName::NAMES))]
pub struct IconName(String);

impl IconName {
    /// Each icon as `(name, SF Symbol, Lucide icon)`: the hosts read it from `generated/icons.json`.
    pub const SYMBOLS: &'static [(&'static str, &'static str, &'static str)] = &[
        // Media
        ("play", "play.fill", "play"),
        ("pause", "pause.fill", "pause"),
        ("stop", "stop.fill", "square"),
        ("skip-forward", "forward.end.fill", "skip-forward"),
        ("skip-back", "backward.end.fill", "skip-back"),
        ("fast-forward", "forward.fill", "fast-forward"),
        ("rewind", "backward.fill", "rewind"),
        ("shuffle", "shuffle", "shuffle"),
        ("repeat", "repeat", "repeat"),
        ("volume", "speaker.wave.3.fill", "volume-2"),
        ("volume-low", "speaker.wave.1.fill", "volume-1"),
        ("volume-off", "speaker.slash.fill", "volume-x"),
        ("mic", "mic.fill", "mic"),
        ("mic-off", "mic.slash.fill", "mic-off"),
        ("music", "music.note", "audio-lines"),
        ("headphones", "headphones", "headphones"),
        ("radio", "radio", "radio"),
        ("video", "video.fill", "video"),
        ("camera", "camera.fill", "camera"),
        ("image", "photo", "image"),
        // Time
        ("timer", "timer", "timer"),
        ("clock", "clock", "clock"),
        ("alarm", "alarm", "alarm-clock"),
        ("calendar", "calendar", "calendar"),
        ("stopwatch", "stopwatch", "watch"),
        ("hourglass", "hourglass", "hourglass"),
        // Status
        ("check", "checkmark", "check"),
        ("check-circle", "checkmark.circle.fill", "circle-check"),
        ("x", "xmark", "x"),
        ("x-circle", "xmark.circle.fill", "circle-x"),
        (
            "alert",
            "exclamationmark.triangle.fill",
            "triangle-exclamation-point",
        ),
        (
            "alert-circle",
            "exclamationmark.circle.fill",
            "circle-exclamation-point",
        ),
        ("info", "info.circle", "info"),
        ("help", "questionmark.circle", "circle-question-mark"),
        ("bell", "bell.fill", "bell"),
        ("bell-off", "bell.slash.fill", "bell-off"),
        // Dots and status: Lucide has no solid circle, so the simulator fills its outline.
        ("circle", "circle", "circle"),
        ("circle-filled", "circle.fill", "circle"),
        ("star", "star.fill", "star"),
        ("heart", "heart.fill", "heart"),
        ("flag", "flag.fill", "flag"),
        ("bookmark", "bookmark.fill", "bookmark"),
        ("pin", "pin.fill", "pin"),
        // Communication
        ("message", "message.fill", "message-circle"),
        ("mail", "envelope.fill", "mail"),
        ("phone", "phone.fill", "phone"),
        ("phone-off", "phone.down.fill", "phone-off"),
        ("send", "paperplane.fill", "send"),
        ("at-sign", "at", "at-sign"),
        ("user", "person.fill", "user"),
        ("users", "person.2.fill", "users"),
        ("share", "square.and.arrow.up", "share"),
        // System
        ("battery", "battery.100percent", "battery-full"),
        ("battery-low", "battery.25percent", "battery-low"),
        (
            "battery-charging",
            "battery.100percent.bolt",
            "battery-charging",
        ),
        ("wifi", "wifi", "wifi"),
        ("wifi-off", "wifi.slash", "wifi-off"),
        (
            "bluetooth",
            "antenna.radiowaves.left.and.right",
            "bluetooth",
        ),
        ("cpu", "cpu", "cpu"),
        ("hard-drive", "internaldrive", "hard-drive"),
        ("monitor", "display", "monitor"),
        ("laptop", "laptopcomputer", "laptop"),
        ("keyboard", "keyboard", "keyboard"),
        ("mouse", "computermouse", "mouse"),
        ("power", "power", "power"),
        ("lock", "lock.fill", "lock"),
        ("unlock", "lock.open.fill", "lock-open"),
        ("key", "key.fill", "key"),
        ("shield", "shield.fill", "shield"),
        ("eye", "eye", "eye"),
        ("eye-off", "eye.slash", "eye-off"),
        ("settings", "gearshape.fill", "settings"),
        ("sliders", "slider.horizontal.3", "sliders-horizontal"),
        // Weather
        ("sun", "sun.max.fill", "sun"),
        ("moon", "moon.fill", "moon"),
        ("cloud", "cloud.fill", "cloud"),
        ("cloud-rain", "cloud.rain.fill", "cloud-rain"),
        ("cloud-snow", "cloud.snow.fill", "cloud-snow"),
        ("cloud-lightning", "cloud.bolt.fill", "cloud-lightning"),
        ("wind", "wind", "wind"),
        ("thermometer", "thermometer.medium", "thermometer"),
        ("droplet", "drop.fill", "droplet"),
        ("umbrella", "umbrella.fill", "umbrella"),
        // Actions and navigation
        ("plus", "plus", "plus"),
        ("minus", "minus", "minus"),
        ("edit", "pencil", "pencil"),
        ("trash", "trash", "trash"),
        ("copy", "doc.on.doc", "copy"),
        ("clipboard", "doc.on.clipboard", "clipboard"),
        ("download", "arrow.down.circle", "download"),
        ("upload", "arrow.up.circle", "upload"),
        ("refresh", "arrow.clockwise", "refresh-cw"),
        ("search", "magnifyingglass", "search"),
        ("filter", "line.3.horizontal.decrease.circle", "funnel"),
        ("link", "link", "link"),
        ("external-link", "arrow.up.right.square", "external-link"),
        ("home", "house.fill", "house"),
        ("menu", "line.3.horizontal", "menu"),
        ("more-horizontal", "ellipsis", "ellipsis"),
        ("chevron-up", "chevron.up", "chevron-up"),
        ("chevron-down", "chevron.down", "chevron-down"),
        ("chevron-left", "chevron.left", "chevron-left"),
        ("chevron-right", "chevron.right", "chevron-right"),
        ("arrow-up", "arrow.up", "arrow-up"),
        ("arrow-down", "arrow.down", "arrow-down"),
        ("arrow-left", "arrow.left", "arrow-left"),
        ("arrow-right", "arrow.right", "arrow-right"),
        // Other
        ("file", "doc", "file"),
        ("folder", "folder.fill", "folder"),
        ("globe", "globe", "globe"),
        ("map-pin", "mappin.and.ellipse", "map-pin"),
        ("navigation", "location.fill", "navigation"),
        ("zap", "bolt.fill", "zap"),
        ("flame", "flame.fill", "flame"),
        ("coffee", "cup.and.saucer.fill", "coffee"),
        ("gift", "gift.fill", "gift"),
        ("cart", "cart.fill", "shopping-cart"),
        ("dollar", "dollarsign.circle.fill", "circle-dollar-sign"),
        ("code", "chevron.left.forwardslash.chevron.right", "code"),
        ("terminal", "terminal", "terminal"),
        ("git-branch", "arrow.triangle.branch", "git-branch"),
        ("activity", "waveform.path.ecg", "activity"),
        ("trending-up", "chart.line.uptrend.xyaxis", "trending-up"),
        (
            "trending-down",
            "chart.line.downtrend.xyaxis",
            "trending-down",
        ),
        ("bar-chart", "chart.bar.fill", "chart-column"),
    ];

    pub const NAMES: &'static [&'static str] = &icon_names();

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

// ---- Formatted text -----------------------------------------------------------------------------

/// The widest JavaScript `Date`: ±8.64e15 ms around the epoch.
const MAX_DATE_MS: i64 = 8_640_000_000_000_000;

fn date_ms<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let ms = i64::deserialize(d)?;
    if ms.abs() <= MAX_DATE_MS {
        Ok(ms)
    } else {
        Err(D::Error::custom(format!(
            "{ms} is not a valid date (epoch milliseconds within ±8.64e15)"
        )))
    }
}

fn opt_date_ms<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    date_ms(d).map(Some)
}

/// The most units a relative time may be from now, either way, so a host can count them in an
/// integer.
const MAX_RELATIVE: f64 = 1e12;

fn relative_value<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = f64::deserialize(d)?;
    if value.abs() <= MAX_RELATIVE {
        Ok(value)
    } else {
        Err(D::Error::custom(format!(
            "{value} units from now is more than 1e12 either way"
        )))
    }
}

/// At most 20 fraction digits, as in `Intl.NumberFormat`.
fn opt_fraction_digits<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    let digits = u8::deserialize(d)?;
    if digits <= 20 {
        Ok(Some(digits))
    } else {
        Err(D::Error::custom(format!(
            "{digits} fraction digits is more than 20"
        )))
    }
}

/// A value the host formats in the system locale when it draws a `Text` (§10.5): the sandbox has
/// no `Intl`, a render is synchronous, and the plugin never sees the formatted string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
// Externally tagged (`{ "number": { … } }`): an internal tag would hide unknown options from §10.2's report.
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum TextFormat {
    Number {
        value: f64,
        #[serde(default)]
        #[ts(optional = nullable)]
        style: NumberStyle,
        /// An ISO 4217 code such as `EUR`; required by, and only allowed with, the `currency` style.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        currency: Option<String>,
        #[serde(
            default,
            deserialize_with = "opt_fraction_digits",
            skip_serializing_if = "Option::is_none"
        )]
        #[ts(optional)]
        minimum_fraction_digits: Option<u8>,
        #[serde(
            default,
            deserialize_with = "opt_fraction_digits",
            skip_serializing_if = "Option::is_none"
        )]
        #[ts(optional)]
        maximum_fraction_digits: Option<u8>,
        #[serde(default)]
        #[ts(optional = nullable)]
        notation: Notation,
    },
    /// A date, a time or both; the date alone at `medium` length when neither style is given.
    Date {
        /// Epoch milliseconds.
        #[serde(deserialize_with = "date_ms")]
        value: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        date_style: Option<DateLength>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        time_style: Option<DateLength>,
    },
    /// `value` units from now, e.g. `-3` days is "3 days ago"; unlike `DateText`, it never updates.
    Relative {
        /// At most 1e12 either way.
        #[serde(deserialize_with = "relative_value")]
        value: f64,
        unit: RelativeUnit,
    },
}

impl TextFormat {
    /// Rules that span more than one option.
    fn check(&self) -> Result<(), String> {
        let Self::Number {
            style,
            currency,
            minimum_fraction_digits,
            maximum_fraction_digits,
            ..
        } = self
        else {
            return Ok(());
        };
        match (style, currency) {
            (NumberStyle::Currency, None) => {
                return Err("the currency style needs a currency".into());
            }
            (NumberStyle::Currency, Some(code))
                if !(code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())) =>
            {
                return Err(format!(
                    "currency `{code}` must be a three-letter ISO 4217 code such as EUR"
                ));
            }
            (NumberStyle::Decimal | NumberStyle::Percent, Some(_)) => {
                return Err("currency is only allowed with the currency style".into());
            }
            _ => {}
        }
        match (minimum_fraction_digits, maximum_fraction_digits) {
            (Some(min), Some(max)) if min > max => Err(format!(
                "minimumFractionDigits ({min}) must not be more than maximumFractionDigits ({max})"
            )),
            _ => Ok(()),
        }
    }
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
pub enum NumberStyle {
    #[default]
    Decimal,
    Percent,
    Currency,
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
pub enum Notation {
    #[default]
    Standard,
    /// "1.2K", "3M".
    Compact,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum DateLength {
    Full,
    Long,
    Medium,
    Short,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum RelativeUnit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

/// What a node is to assistive technology (§19): a VoiceOver trait on the Mac, an ARIA role in the
/// simulator.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum AccessibilityRole {
    Button,
    Checkbox,
    Radio,
    Tab,
    Link,
    Header,
    Image,
    Progressbar,
    Adjustable,
    Alert,
}

/// A node's state as assistive technology reads it (§19); a key left out is not said.
#[derive(
    Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub struct AccessibilityState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selected: Option<bool>,
    /// Read only with the `checkbox` or `radio` role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub checked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub disabled: Option<bool>,
}

impl AccessibilityState {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

// ---- Props ----------------------------------------------------------------------------------------

/// Declares a props struct with the props every component takes: the layout props (§10.6),
/// `opacity`, `accessibilityHidden` and the accessibility role, state and value (§10.5, §19). They are fields, not a `#[serde(flatten)]` struct,
/// so an unknown prop is still reported and an error still names its prop. `box` adds the box
/// style props of a container (§10.5).
macro_rules! props {
    (box $(#[$meta:meta])* pub struct $name:ident { $($field:tt)* }) => {
        props! {
            $(#[$meta])*
            pub struct $name {
                $($field)*
                /// Fills the box, padding included.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                #[ts(optional)]
                pub background: Option<Color>,
                /// Corner radius in points: above 0 it clips the children to the corners, and above half the
                /// shorter side it draws a capsule.
                #[serde(default, deserialize_with = "opt_non_negative", skip_serializing_if = "Option::is_none")]
                #[ts(optional)]
                pub radius: Option<f64>,
                /// The border's colour; the default border colour (`tertiary`) when only a width is given.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                #[ts(optional)]
                pub border_color: Option<Color>,
                /// The border's width in points, drawn inside the box; 1 when only a colour is given.
                #[serde(default, deserialize_with = "opt_non_negative", skip_serializing_if = "Option::is_none")]
                #[ts(optional)]
                pub border_width: Option<f64>,
            }
        }
    };
    ($(#[$meta:meta])* pub struct $name:ident { $($field:tt)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
        #[serde(rename_all = "camelCase")]
        pub struct $name {
            $($field)*
            /// Space between the edges and the content, in points.
            #[serde(default, deserialize_with = "opt_non_negative", skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub padding: Option<f64>,
            #[serde(default, deserialize_with = "opt_non_negative", skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub width: Option<f64>,
            #[serde(default, deserialize_with = "opt_non_negative", skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub height: Option<f64>,
            #[serde(default, deserialize_with = "opt_non_negative", skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub min_width: Option<f64>,
            #[serde(default, deserialize_with = "opt_non_negative", skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub max_width: Option<f64>,
            /// This component's share of a `Stack`'s free space; no effect elsewhere.
            #[serde(default, deserialize_with = "opt_non_negative", skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub grow: Option<f64>,
            /// 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
            #[serde(default, deserialize_with = "opt_opacity", skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub opacity: Option<f64>,
            #[serde(default)]
            #[ts(optional = nullable)]
            pub accessibility_hidden: bool,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub accessibility_role: Option<AccessibilityRole>,
            #[serde(default, skip_serializing_if = "AccessibilityState::is_empty")]
            #[ts(optional = nullable)]
            pub accessibility_state: AccessibilityState,
            /// What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
            /// string prop (§10.2).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            #[ts(optional)]
            pub accessibility_value: Option<String>,
        }
    };
}

/// An animation the host draws on a `Stack` or an `Icon` (§10.5), with no plugin frames.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum AnimationHint {
    #[default]
    None,
    /// A dimmer band sweeps across it, as over a placeholder that is loading.
    Shimmer,
    /// It fades out a little and back, as a live or recording dot.
    Pulse,
}

impl AnimationHint {
    fn is_none(&self) -> bool {
        *self == Self::None
    }
}

props! {
box pub struct StackProps {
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
    #[serde(default, skip_serializing_if = "AnimationHint::is_none")]
    #[ts(optional = nullable)]
    pub animation: AnimationHint,
}
}

props! {
box pub struct OverlayProps {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub align: OverlayAlign,
}
}

props! {
pub struct SpacerProps {
    #[serde(
        default,
        deserialize_with = "opt_non_negative",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub min_length: Option<f64>,
}
}

props! {
/// For components with no props of their own: `Divider` and `List`.
pub struct PlainProps {
}
}

const fn default_marquee_speed() -> f64 {
    30.0
}

const fn default_marquee_delay() -> f64 {
    1.5
}

/// How a `Text` that overflows its box scrolls (§10.5): the host times it, with no plugin frames.
#[derive(
    Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub struct Marquee {
    /// Points a second.
    #[serde(default = "default_marquee_speed", deserialize_with = "positive")]
    #[ts(optional = nullable)]
    pub speed: f64,
    /// Seconds it waits before it starts scrolling.
    #[serde(default = "default_marquee_delay", deserialize_with = "non_negative")]
    #[ts(optional = nullable)]
    pub delay: f64,
}

/// `marquee`: `true` for the defaults, `false` for none, or its options.
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
enum MarqueeWire {
    On(bool),
    Options(Marquee),
}

fn opt_marquee<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Marquee>, D::Error> {
    Ok(match MarqueeWire::deserialize(d)? {
        MarqueeWire::On(false) => None,
        MarqueeWire::On(true) => Some(Marquee {
            speed: default_marquee_speed(),
            delay: default_marquee_delay(),
        }),
        MarqueeWire::Options(options) => Some(options),
    })
}

props! {
pub struct TextProps {
    /// The text; a `Text` has a `value` or a `format`, not both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub format: Option<TextFormat>,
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
    /// Digits of one width, so a number that changes doesn't shift the text around it.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tabular_digits: bool,
    /// Scrolls the text on one line when it doesn't fit its box; sent as its options.
    #[serde(default, deserialize_with = "opt_marquee", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<MarqueeWire>")]
    #[ts(optional, type = "boolean | Marquee")]
    pub marquee: Option<Marquee>,
}
}

const fn yes() -> bool {
    true
}

props! {
pub struct DateTextProps {
    /// Epoch milliseconds within ±8.64e15; required by every style except `clock`.
    #[serde(
        default,
        deserialize_with = "opt_date_ms",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub date: Option<i64>,
    pub style: DateStyle,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub counts_down: bool,
    /// `Text`'s `style`; named apart from `style`, which says what the date shows.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub text_style: TextStyle,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub weight: TextWeight,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    /// Digits of one width, so a ticking time doesn't jitter; on unless set to `false`.
    #[serde(default = "yes")]
    #[ts(optional = nullable)]
    pub tabular_digits: bool,
}
}

const fn default_icon_size() -> f64 {
    16.0
}

props! {
pub struct IconProps {
    pub name: IconName,
    #[serde(default = "default_icon_size", deserialize_with = "positive")]
    #[ts(optional = nullable)]
    pub size: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "AnimationHint::is_none")]
    #[ts(optional = nullable)]
    pub animation: AnimationHint,
}
}

props! {
pub struct ImageProps {
    pub src: ImageSrc,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub fit: ImageFit,
    #[serde(default, deserialize_with = "non_negative")]
    #[ts(optional = nullable)]
    pub radius: f64,
}
}

props! {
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
    /// Tints the control (a primary button's fill, another button's label, a slider's track);
    /// the variant's own colour when left out. Contrast against it is the plugin's to keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
}
}

props! {
pub struct ToggleProps {
    pub value: bool,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
}
}

props! {
pub struct SliderProps {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    /// `None` for a continuous slider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub step: Option<f64>,
    /// Tints the control (a primary button's fill, another button's label, a slider's track);
    /// the variant's own colour when left out. Contrast against it is the plugin's to keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
}
}

props! {
pub struct ProgressBarProps {
    /// 0 to 1; left out for indeterminate.
    #[serde(default, deserialize_with = "opt_unit", skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
}
}

const fn default_ring_size() -> f64 {
    20.0
}

const fn default_line_width() -> f64 {
    3.0
}

props! {
pub struct ProgressRingProps {
    /// 0 to 1; left out for indeterminate.
    #[serde(default, deserialize_with = "opt_unit", skip_serializing_if = "Option::is_none")]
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
}
}

props! {
pub struct TextFieldProps {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
}
}

/// How a `Sparkline` draws its values.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    ts_rs::TS,
    schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum SparklineKind {
    #[default]
    Line,
    Bar,
}

/// The most values a `Sparkline` draws.
pub const SPARKLINE_MAX_VALUES: usize = 256;

/// At most `SPARKLINE_MAX_VALUES` numbers (JSON has no NaN or infinity: JavaScript sends them as
/// `null`, which is refused).
fn sparkline_values<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f64>, D::Error> {
    let values = Vec::<f64>::deserialize(d)?;
    if values.len() > SPARKLINE_MAX_VALUES {
        return Err(D::Error::custom(format!(
            "{} values; a sparkline takes at most {SPARKLINE_MAX_VALUES}",
            values.len()
        )));
    }
    Ok(values)
}

const fn default_sparkline_width() -> f64 {
    1.5
}

props! {
/// A small chart of `values` (§10.5), oldest first, drawn left to right in every language.
pub struct SparklineProps {
    #[serde(deserialize_with = "sparkline_values")]
    pub values: Vec<f64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub kind: SparklineKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<Color>,
    /// A line's width in points.
    #[serde(default = "default_sparkline_width", deserialize_with = "positive")]
    #[ts(optional = nullable)]
    pub line_width: f64,
    /// Fills the area under a line; bars are always filled.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub fill: bool,
    /// The value at the bottom; the lowest value when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub min: Option<f64>,
    /// The value at the top; the highest value when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max: Option<f64>,
}
}

props! {
/// An interactive container (§10.5): its children are what it looks like, and the host adds only
/// a hover and press highlight.
pub struct PressableProps {
    /// Draws it as it is but sends no `onPress`, and tells VoiceOver it is dimmed.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
}
}

props! {
/// A button that opens a native menu of its `MenuItem` children (§10.5).
pub struct MenuProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon: Option<IconName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_label: Option<String>,
}
}

props! {
/// One action in a `Menu`; `onSelect` runs it.
pub struct MenuItemProps {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon: Option<IconName>,
    /// Drawn in red, as an action that deletes or can't be undone.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub destructive: bool,
    /// Drawn dimmed, and can't be chosen.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub disabled: bool,
}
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

            /// `minWidth` and `maxWidth` (§10.6).
            fn width_bounds(&self) -> (Option<f64>, Option<f64>) {
                match self {
                    $(Self::$name(p) => (p.min_width, p.max_width),)*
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
    Pressable(PressableProps), expanded_only: true, children: true, handlers: ["onPress"];
    Sparkline(SparklineProps), expanded_only: false, children: false, handlers: [];
    Menu(MenuProps), expanded_only: true, children: true, handlers: [];
    MenuItem(MenuItemProps), expanded_only: true, children: false, handlers: ["onSelect"];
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
        if let (Some(min), Some(max)) = self.width_bounds()
            && min > max
        {
            return Err((
                "minWidth",
                format!("minWidth ({min}) must not be more than maxWidth ({max})"),
            ));
        }
        match self {
            Self::Image(i) if i.width == Some(0.0) => {
                Err(("width", "an image's width must be above 0".into()))
            }
            Self::Image(i) if i.height == Some(0.0) => {
                Err(("height", "an image's height must be above 0".into()))
            }
            Self::Text(t) => match (&t.value, &t.format) {
                (None, None) => Err(("value", "a text needs a value or a format".into())),
                (Some(_), Some(_)) => Err((
                    "format",
                    "a text takes a value or a format, not both".into(),
                )),
                (None, Some(format)) => format.check().map_err(|e| ("format", e)),
                (Some(_), None) => Ok(()),
            },
            Self::DateText(d) if d.date.is_none() && d.style != DateStyle::Clock => {
                Err(("date", "date is required unless style is clock".into()))
            }
            Self::Button(b) if b.label.is_none() && b.icon.is_none() => {
                Err(("label", "a button needs a label or an icon".into()))
            }
            Self::Menu(m) if m.label.is_none() && m.icon.is_none() => {
                Err(("label", "a menu needs a label or an icon".into()))
            }
            Self::Sparkline(SparklineProps {
                min: Some(min),
                max: Some(max),
                ..
            }) if min >= max => Err(("min", format!("min ({min}) must be less than max ({max})"))),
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
    use super::{IconName, check_length, check_opacity, icon_names};
    use serde_json::Error;

    #[test]
    fn icon_names_are_the_first_column_of_the_symbol_table() {
        // `NAMES` is built at compile time; run the builder once at run time too.
        let names = icon_names();
        assert_eq!(names.len(), IconName::SYMBOLS.len());
        assert!(
            names
                .iter()
                .zip(IconName::SYMBOLS)
                .all(|(n, (name, _, _))| n == name)
        );
    }

    #[test]
    fn lengths_must_be_finite() {
        // JSON can't carry infinity or NaN, so this is only reachable from Rust.
        for v in [f64::INFINITY, f64::NAN] {
            assert!(check_length::<Error>(v, false).is_err());
            assert!(check_length::<Error>(v, true).is_err());
            assert!(check_opacity::<Error>(v).is_err());
        }
    }
}
