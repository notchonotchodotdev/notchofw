//! The generated TypeScript types and JSON Schemas (spec §10.4). Rust is the source of truth;
//! `tests/generated.rs` keeps the committed copies under `generated/` current.

use schemars::{JsonSchema, schema_for};
use ts_rs::{Config, TS};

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
        OpenedBy, NotchState, PublicState, Seq, Spring, Animation, StateFrame, RenderFrame,
        // Trees and components
        Slot, Node, Component, HandlerId, Color, IconName, ImageSrc, Direction, Align, Justify,
        OverlayAlign, TextStyle, TextWeight, DateStyle, ImageFit, ButtonVariant, StackProps,
        OverlayProps, SpacerProps, PlainProps, TextProps, DateTextProps, IconProps, ImageProps,
        ButtonProps, ToggleProps, SliderProps, ProgressBarProps, ProgressRingProps, TextFieldProps,
        // Manifest
        manifest::Raw, manifest::Engines, manifest::Network, Category, Presentation, Build,
        // Wire messages
        Hello, PluginLoaded, PluginUnloaded, PluginError, LogLevel, PluginLog, ErrorPayload,
    ) {
        out.push_str("\nexport ");
        out.push_str(&decl);
        out.push('\n');
    }
    out
}
