//! The plugin bridge (spec §11.2, §11.3, §13.2): what the core gives a plugin at load, the host
//! calls a plugin makes, the core's replies, and the permission each host API needs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::component::Color;
use crate::event::{Appearance, RequestId};
use crate::frame::Spring;
use crate::geometry::DisplayInfo;
use crate::permission::Permission;
use crate::state::PublicState;

/// The bridge ABI (spec §11.7): `notcho build` records it as `build.abi`, and the host refuses a
/// plugin built for another. Bump it only for a breaking change to the bridge.
pub const BRIDGE_ABI: u32 = 1;

/// A plugin's identity, from its manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct PluginIdentity {
    pub id: String,
    pub version: String,
}

/// The OS a plugin runs as (`PluginContext.platform`): the real one in the app, the one the
/// developer picked in the simulator, the one a test asked for in the test host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Macos,
    Windows,
    Linux,
}

/// What runs the plugin (`PluginContext.environment`): the notcho app, the simulator or a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    App,
    Simulator,
    Test,
}

/// Which way the user's language reads (`Preferences.layoutDirection`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutDirection {
    Ltr,
    Rtl,
}

/// Whether the system is in light or dark mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum ColorScheme {
    Light,
    Dark,
}

/// The user's preferences a plugin reads (`usePreferences`, `PluginContext.preferences`, spec
/// §11.2), from the host's `appearanceChanged`. A field left out of JSON keeps its default, so a
/// test names only what it changes (`test.setPreferences`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    /// BCP 47, the first preferred first.
    pub languages: Vec<String>,
    pub layout_direction: LayoutDirection,
    pub reduce_motion: bool,
    pub increase_contrast: bool,
    pub color_scheme: ColorScheme,
}

/// English, left to right, light, nothing on: until a host says otherwise, and in tests.
impl Default for Preferences {
    fn default() -> Self {
        Self {
            languages: vec!["en".to_owned()],
            layout_direction: LayoutDirection::Ltr,
            reduce_motion: false,
            increase_contrast: false,
            color_scheme: ColorScheme::Light,
        }
    }
}

impl From<&Appearance> for Preferences {
    fn from(appearance: &Appearance) -> Self {
        Self {
            languages: appearance.languages.clone(),
            layout_direction: if appearance.right_to_left {
                LayoutDirection::Rtl
            } else {
                LayoutDirection::Ltr
            },
            reduce_motion: appearance.reduce_motion,
            increase_contrast: appearance.increase_contrast,
            color_scheme: appearance.color_scheme,
        }
    }
}

/// What this core's `PluginContext.supports` reports (§21): each addition a plugin checks for
/// before it uses it, so it can fall back on an older core: `component.<Name>` or
/// `prop.<Component>.<prop>`.
pub const FEATURES: &[&str] = &[
    "component.Pressable",
    "component.Sparkline",
    "prop.Text.marquee",
    "prop.Stack.animation",
    "prop.Icon.animation",
    "component.Menu",
];

/// The core's load info: the first argument of the bundle's `onLoad`, to which the bridge adds
/// `render` and `call` (spec §11.2, §13.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct LoadInfo {
    pub plugin: PluginIdentity,
    pub host_version: String,
    pub platform: Platform,
    pub environment: Environment,
    /// What `PluginContext.supports` reports; order doesn't matter.
    pub features: Vec<String>,
    /// This load's number (the host's hot-reload count), so handler ids are never reused (§11.8).
    pub generation: u32,
    /// The plugin's stored values, read synchronously by the SDK (§11.5); `null` when the
    /// manifest doesn't declare `storage`.
    pub storage: Option<StorageSnapshot>,
    /// What `usePermissions` starts from: the permissions the manifest declares that the user
    /// granted, in the manifest's order; the core then calls the bundle's `onPermissionsChange`.
    pub granted: Vec<Permission>,
    /// What `usePreferences` starts from; the core then calls the bundle's `onPreferencesChange`.
    pub preferences: Preferences,
    /// The plugin's message catalogs (`locales/<tag>.json`), by language, for `t()` (§11.2); left
    /// out when it has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, type = "Record<string, Record<string, string>>")]
    pub locales: BTreeMap<String, Map<String, Value>>,
    /// The manifest's `defaultLocale`, the catalog `t()` falls back to before English.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_locale: Option<String>,
    /// What `useNotchState` starts from; the core then calls the bundle's `onStateChange`.
    pub state: PublicState,
    /// The plugin's display, for `useDisplay`; the core then calls the bundle's `onDisplayChange`.
    pub display: DisplayInfo,
    /// The keyed stores' values its last copy's `onUnload` answered, when a hot reload starts it
    /// (§11.4, §16); absent on any other load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Record<string, unknown>")]
    pub stores: Option<Map<String, Value>>,
}

/// The plugin's whole store, loaded before `onLoad` (spec §11.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct StorageSnapshot {
    #[ts(type = "Record<string, unknown>")]
    pub values: Map<String, Value>,
    /// The most the store may hold: UTF-8 bytes of each key plus its value as JSON.
    pub quota_bytes: u64,
}

/// The top and bottom corner radii of one shape, in points.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct Corners {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub top: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bottom: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct CornerRadius {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub compact: Option<Corners>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expanded: Option<Corners>,
}

/// Where the shape sits along the top edge, on displays without a notch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub enum NotchPosition {
    Center,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct Offset {
    pub x: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct Border {
    pub width: f64,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct Shadow {
    pub radius: f64,
    pub opacity: f64,
}

/// The notch's look (spec §9.1). Every field may be left out, keeping the user's setting or the
/// built-in default, so this is also the partial that `notch.setAppearance` merges. The core
/// clamps the numbers to §9.1's ranges when it applies them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct NotchAppearance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub corner_radius: Option<CornerRadius>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub position: Option<NotchPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub offset: Option<Offset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub background: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub border: Option<Border>,
    /// For the expanded panel only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shadow: Option<Shadow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub spring: Option<Spring>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub enum SizePreset {
    Small,
    Medium,
    Large,
}

/// The width of each compact slot (spec §9.1): a preset, or points that the core clamps.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(untagged)]
pub enum CompactSize {
    Preset(SizePreset),
    Custom { width: f64 },
}

/// The expanded panel's size (spec §9.1): a preset, or points that the core clamps.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(untagged)]
pub enum ExpandedSize {
    Preset(SizePreset),
    Custom { width: f64, height: f64 },
}

/// `notch.expand`'s argument.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct ExpandOptions {
    /// How long the alert stays open, in milliseconds: any number, which the core turns into a
    /// duration (§9.4); anything else is left out.
    #[serde(
        default,
        deserialize_with = "any_number",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub duration: Option<f64>,
}

fn any_number<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<f64>, D::Error> {
    Ok(Value::deserialize(value)?.as_f64())
}

/// `storage.set`'s argument.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct StorageEntry {
    pub key: String,
    #[ts(type = "unknown")]
    pub value: Value,
}

/// `fetch`'s argument (spec §13.3): the request the sandbox's `fetch` built.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct FetchArgs {
    pub method: String,
    pub url: String,
    /// Name and value pairs, sent in order. Values are byte strings: one character per byte.
    pub headers: Vec<(String, String)>,
    /// Base64 on the wire, since the bridge carries JSON.
    #[serde(with = "base64_bytes")]
    #[ts(type = "string")]
    pub body: Vec<u8>,
}

/// What `fetch` resolves with: the last exchange's response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct FetchReply {
    /// The URL of the last exchange, after any redirects.
    pub url: String,
    pub redirected: bool,
    pub status: u16,
    /// Name and value pairs, as received. Values are byte strings: one character per byte.
    pub headers: Vec<(String, String)>,
    /// Base64 on the wire, since the bridge carries JSON.
    #[serde(with = "base64_bytes")]
    #[ts(type = "string")]
    pub body: Vec<u8>,
}

mod base64_bytes {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(deserializer)?)
            .map_err(D::Error::custom)
    }
}

/// Declares every host API once: its variant, its name on the bridge, and its permission.
macro_rules! host_apis {
    ($($variant:ident = $name:literal, $permission:expr;)*) => {
        /// A host API a plugin calls through the bridge (spec §11.3). Reads of storage come from
        /// the plugin's snapshot, so they are not calls.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
        pub enum HostApi {
            $(#[serde(rename = $name)] $variant,)*
        }

        impl HostApi {
            pub const ALL: &'static [HostApi] = &[$(Self::$variant),*];

            /// The name the plugin calls it by.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }

            /// The permission the manifest must declare and the user grant; `None` for none.
            pub fn permission(self) -> Option<Permission> {
                match self {
                    $(Self::$variant => $permission,)*
                }
            }
        }
    };
}

host_apis! {
    NotchSetActive = "notch.setActive", None;
    NotchExpand = "notch.expand", Some(Permission::NotchAlert);
    NotchCollapse = "notch.collapse", None;
    NotchSetExpandedSize = "notch.setExpandedSize", None;
    NotchSetCompactSize = "notch.setCompactSize", None;
    NotchSetAppearance = "notch.setAppearance", None;
    StorageSet = "storage.set", Some(Permission::Storage);
    StorageDelete = "storage.delete", Some(Permission::Storage);
    Fetch = "fetch", Some(Permission::Network);
    FetchAbort = "fetch.abort", Some(Permission::Network);
    ClipboardReadText = "clipboard.readText", Some(Permission::ClipboardRead);
    ClipboardWriteText = "clipboard.writeText", Some(Permission::ClipboardWrite);
    OpenUrl = "openUrl", Some(Permission::OpenUrl);
}

impl HostApi {
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|api| api.name() == name)
    }
}

/// A plugin's host call, `{ id, api, args }`. The bridge checked that the manifest declares the
/// API's permission; the core checks the grant and answers with a [`HostReply`] of the same id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct HostCall {
    pub id: RequestId,
    pub api: HostApi,
    #[ts(type = "unknown")]
    pub args: Value,
}

/// The core's answer to a [`HostCall`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct HostReply {
    pub id: RequestId,
    pub outcome: HostOutcome,
}

/// What the call's promise settles to: its value, or an error it rejects with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum HostOutcome {
    Ok(#[ts(type = "unknown")] Value),
    Error(HostError),
}

/// Why the core refused or failed a host call. The plugin's promise rejects with an error of this
/// name (spec §11.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct HostError {
    pub name: HostErrorName,
    pub message: String,
}

/// The errors of spec §11.3 and §11.5, by the name the plugin sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub enum HostErrorName {
    PermissionNotDeclaredError,
    PermissionDeniedError,
    GestureRequiredError,
    NetworkBlockedError,
    StorageQuotaError,
    /// The call's API or arguments are not valid.
    TypeError,
}

impl HostErrorName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PermissionNotDeclaredError => "PermissionNotDeclaredError",
            Self::PermissionDeniedError => "PermissionDeniedError",
            Self::GestureRequiredError => "GestureRequiredError",
            Self::NetworkBlockedError => "NetworkBlockedError",
            Self::StorageQuotaError => "StorageQuotaError",
            Self::TypeError => "TypeError",
        }
    }
}
