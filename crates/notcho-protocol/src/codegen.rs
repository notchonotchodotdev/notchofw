//! The generated TypeScript types and JSON Schemas (spec §10.4). Rust is the source of truth;
//! `tests/generated.rs` keeps the committed copies under `generated/` current.

use schemars::{JsonSchema, schema_for};
use ts_rs::{Config, TS};

use crate::bridge::*;
use crate::component::*;
use crate::event::*;
use crate::frame::*;
use crate::geometry::*;
use crate::manifest::{self, Build, Category, Presentation};
use crate::permission::*;
use crate::state::*;
use crate::tree::*;
use crate::wire::*;

/// Every generated file: its path under `generated/` and its text.
pub fn files() -> Vec<(String, String)> {
    vec![
        ("ts/protocol.ts".into(), typescript()),
        (
            "schema/manifest.schema.json".into(),
            schema::<manifest::Raw>(),
        ),
        ("schema/node.schema.json".into(), schema::<Node>()),
        ("icons.json".into(), icons()),
    ]
}

fn schema<T: JsonSchema>() -> String {
    let schema = schema_for!(T);
    // A schema is plain JSON, which always serializes.
    format!(
        "{}\n",
        serde_json::to_string_pretty(&schema).unwrap_or_default()
    )
}

/// `export` declarations for each type, in one file so no imports are needed.
macro_rules! declarations {
    ($cfg:expr; $($t:ty),* $(,)?) => {
        [$(<$t as TS>::decl($cfg)),*]
    };
}

fn typescript() -> String {
    // u64 values (sequence numbers, revisions, request ids) stay well below 2⁵³.
    let cfg = &Config::new().with_large_int("number");
    let mut out = String::from(
        "// Generated from crates/notcho-protocol by `bun run format`; don't edit it by hand.\n",
    );
    for decl in declarations!(cfg;
        // Geometry
        Point, Size, Rect, DisplayId, DisplayInfo,
        // Host events
        HostEvent, PointerEvent, PointerKind, Modifiers, Key, KeyEvent, Appearance, SystemEvent,
        RequestId, UiEvent, UiValue, PermissionDecision, Permission,
        // State and frames
        OpenedBy, NotchState, PublicState, Seq, Spring, Animation, StateFrame, VisiblePlugins,
        RenderFrame,
        // Trees and components
        Slot, Node, Component, HandlerId, Color, ImageSrc, Direction, Align, Justify,
        OverlayAlign, TextStyle, TextWeight, TextFormat, NumberStyle, Notation, DateLength, RelativeUnit, DateStyle, ImageFit, ButtonVariant, AccessibilityRole, AccessibilityState, StackProps,
        OverlayProps, SpacerProps, PlainProps, TextProps, DateTextProps, IconProps, ImageProps,
        ButtonProps, ToggleProps, SliderProps, ProgressBarProps, ProgressRingProps, TextFieldProps, PressableProps,
        SparklineKind, SparklineProps, MenuProps, MenuItemProps, Marquee, AnimationHint,
        // Manifest
        manifest::Raw, manifest::Engines, manifest::Network, manifest::License, manifest::Localized, manifest::App, manifest::AppCategory, manifest::AppUpdates, Category, Presentation, Build,
        // Wire messages
        Hello, PluginLoaded, PluginUnloaded, PluginError, LogLevel, PluginLog, ErrorPayload,
        ClipboardRead, ClipboardWrite, UrlOpen, PermissionRequest, Replaces, Signer, PermissionDismiss,
        HostNotice, Severity, ImageReady, DevLoad, PluginPermissions, PermissionSet, NetworkExchange, Arbitration, PluginArbitration, CompactOwnership, AlertDecision, AlertReason, PluginStorage, StorageSet, PlatformSet, DevReload,
        // Plugin bridge
        PluginIdentity, Platform, Environment, LayoutDirection, ColorScheme, Preferences, LoadInfo, StorageSnapshot, Corners, CornerRadius, NotchPosition, Offset, Border,
        Shadow, NotchAppearance, SizePreset, CompactSize, ExpandedSize, ExpandOptions,
        StorageEntry, FetchArgs, FetchReply, HostApi, HostCall, HostReply, HostOutcome, HostError,
        HostErrorName,
    ) {
        out.push_str("\nexport ");
        out.push_str(&decl);
        out.push('\n');
    }
    out.push_str(&format!(
        "\n/** The bridge ABI (spec §11.7), recorded as `build.abi`. */\nexport const BRIDGE_ABI = {BRIDGE_ABI};\n"
    ));
    out.push_str(&host_api_permissions());
    out.push_str(&icon_name_union());
    out.push_str(&color_name_union());
    out.push_str(&windows_device_names());
    out
}

/// The Windows device names, so the CLI refuses the ids and asset names the host refuses.
fn windows_device_names() -> String {
    // A list of strings always serializes.
    let names = serde_json::to_string(&manifest::WINDOWS_DEVICE_NAMES).unwrap_or_default();
    format!(
        "\n/** The device names Windows reserves in every folder, lowercase, whatever the case or extension (spec §12.1). */\nexport const WINDOWS_DEVICE_NAMES: readonly string[] = {names};\n"
    )
}

/// `IconName` as a union of the curated names, so a typo fails to compile (ts-rs sees only a `String`).
fn icon_name_union() -> String {
    let names: Vec<String> = IconName::NAMES.iter().map(|n| format!("\"{n}\"")).collect();
    format!(
        "\n/** A name from the curated icon set (spec §10.5). */\nexport type IconName = {};\n",
        names.join(" | ")
    )
}

/// `ColorName`, the colour names as a union, so `@notcho/ui`'s theme can be checked against them (`Color` is any string).
fn color_name_union() -> String {
    let names: Vec<String> = Color::NAMES.iter().map(|n| format!("\"{n}\"")).collect();
    format!(
        "\n/** A colour name each host maps to its system colour (spec §10.5). */\nexport type ColorName = {};\n",
        names.join(" | ")
    )
}

/// Each icon's SF Symbol (macOS) and Lucide icon (simulator), keyed by name.
fn icons() -> String {
    let map: serde_json::Map<String, serde_json::Value> = IconName::SYMBOLS
        .iter()
        .map(|(name, sf_symbol, lucide)| {
            let symbols = serde_json::json!({ "sfSymbol": sf_symbol, "lucide": lucide });
            ((*name).to_owned(), symbols)
        })
        .collect();
    // A map of strings always serializes.
    format!(
        "{}\n",
        serde_json::to_string_pretty(&map).unwrap_or_default()
    )
}

/// The permission each host API needs, as a type, so the SDK and the core share one table.
fn host_api_permissions() -> String {
    let entries: Vec<String> = HostApi::ALL
        .iter()
        .map(|api| {
            let permission = api
                .permission()
                .map_or("null".into(), |p| format!("\"{}\"", p.as_str()));
            format!("\"{}\": {permission}", api.name())
        })
        .collect();
    format!(
        "\n/** The permission each host API needs (spec §11.3); `null` for none. */\nexport type HostApiPermissions = {{ {} }};\n",
        entries.join(", ")
    )
}
