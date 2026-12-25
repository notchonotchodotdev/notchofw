//! Generated TypeScript types and JSON Schemas (spec §10.4) are committed under `generated/`, and
//! must match the Rust types. The npm packages ship on their own, so each also carries a copy of the
//! generated files it imports, under its `src/generated/`. `bun run format` regenerates them all (it
//! sets `NOTCHO_REGENERATE`); `bun run check` fails when any is stale.

use std::fs;
use std::path::{Path, PathBuf};

use notcho_protocol::codegen;
use notcho_protocol::component::{Color, IconName};
use serde_json::Value;

/// Each package that imports generated files, and the files it imports.
const PACKAGE_COPIES: [(&str, &[&str]); 4] = [
    ("packages/sdk", &["ts/protocol.ts"]),
    ("packages/testing", &["ts/protocol.ts"]),
    (
        "packages/cli",
        &["ts/protocol.ts", "schema/manifest.schema.json"],
    ),
    ("packages/create-notcho-app", &["ts/protocol.ts"]),
];

/// Every generated folder, with the files it must hold: path → contents.
fn targets() -> Vec<(PathBuf, Vec<(String, String)>)> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = codegen::files();
    let mut targets = vec![(crate_dir.join("generated"), files.clone())];
    for (package, names) in PACKAGE_COPIES {
        let copies = names
            .iter()
            .map(|name| {
                let text = files.iter().find(|(n, _)| n == name).unwrap().1.clone();
                (name.rsplit('/').next().unwrap().to_owned(), text)
            })
            .collect();
        targets.push((
            crate_dir.join("../..").join(package).join("src/generated"),
            copies,
        ));
    }
    targets
}

#[test]
fn generated_files_are_current() {
    let regenerate = std::env::var_os("NOTCHO_REGENERATE").is_some();
    let mut stale = Vec::new();
    for (dir, files) in targets() {
        if regenerate {
            let _ = fs::remove_dir_all(&dir);
            for (name, text) in &files {
                let path = dir.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            continue;
        }
        for (name, text) in &files {
            if fs::read_to_string(dir.join(name)).ok().as_ref() != Some(text) {
                stale.push(dir.join(name).display().to_string());
            }
        }
        // A file left over from an earlier codegen, in any folder that holds generated files.
        let mut folders: Vec<PathBuf> = files
            .iter()
            .map(|(name, _)| dir.join(name).parent().unwrap().to_path_buf())
            .collect();
        folders.sort();
        folders.dedup();
        for folder in folders {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let path = entry.path();
                let known = files.iter().any(|(name, _)| dir.join(name) == path);
                if path.is_file() && !known {
                    stale.push(format!("{} (no longer generated)", path.display()));
                }
            }
        }
    }
    assert!(
        stale.is_empty(),
        "generated files are out of date; run `bun run format`: {stale:?}"
    );
}

fn file(name: &str) -> String {
    codegen::files()
        .into_iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("{name} is not generated"))
        .1
}

#[test]
fn typescript_has_every_wire_type() {
    let ts = file("ts/protocol.ts");
    for name in [
        "Point",
        "Rect",
        "DisplayInfo",
        "HostEvent",
        "UiEvent",
        "StateFrame",
        "RenderFrame",
        "Node",
        "Component",
        "ButtonProps",
        "Manifest",
        "Hello",
        "PluginLog",
        "ErrorPayload",
        "PermissionDecision",
    ] {
        assert!(
            ts.contains(&format!("export type {name} = ")),
            "{name} missing"
        );
    }
}

#[test]
fn optional_fields_are_optional_not_nullable() {
    let ts = file("ts/protocol.ts");
    for field in [
        "key?: string",
        "requestId?: string",
        "description?: string",
        "handlers?: ",
        "children?: ",
    ] {
        assert!(ts.contains(field), "`{field}` missing");
    }
    assert!(!ts.contains("key: string | null"));
    // Null is a value, not an absent field: a display without a notch, an emptied slot.
    assert!(ts.contains("notch: Rect | null"));
}

#[test]
fn geometry_is_typed_as_it_is_sent() {
    let ts = file("ts/protocol.ts");
    assert!(
        ts.contains("export type Rect = { x: number, y: number, width: number, height: number")
    );
    assert!(ts.contains("export type DisplayId = string"));
}

fn schema(name: &str) -> Value {
    serde_json::from_str(&file(name)).unwrap()
}

#[test]
fn the_manifest_schema_requires_what_the_validator_requires() {
    let s = schema("schema/manifest.schema.json");
    let mut required: Vec<&str> = s["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    required.sort_unstable();
    assert_eq!(
        required,
        [
            "category",
            "engines",
            "id",
            "name",
            "presentation",
            "schemaVersion",
            "version"
        ]
    );
    assert_eq!(s["title"], "Manifest");
}

#[test]
fn the_tree_schema_describes_a_node() {
    let s = schema("schema/node.schema.json");
    assert_eq!(s["title"], "Node");
    let text = s.to_string();
    for component in ["Stack", "Button", "TextField", "List"] {
        assert!(text.contains(&format!("\"{component}\"")), "{component}");
    }
}

#[test]
fn every_component_has_the_layout_props_in_typescript() {
    let ts = file("ts/protocol.ts");
    let props: Vec<&str> = ts
        .split("export type ")
        .filter(|decl| decl.contains("Props = {"))
        .collect();
    assert_eq!(
        props.len(),
        16,
        "one props type per component, `PlainProps` shared"
    );
    for decl in props {
        for prop in ["padding", "width", "height", "minWidth", "maxWidth", "grow"] {
            assert!(
                decl.contains(&format!("{prop}?: number")),
                "{prop} in {decl}"
            );
        }
    }
}

#[test]
fn typescript_has_the_bridge_types_and_the_permission_table() {
    let ts = file("ts/protocol.ts");
    for name in [
        "LoadInfo",
        "Platform",
        "Environment",
        "PlatformSet",
        "NotchAppearance",
        "HostApi",
        "HostCall",
        "HostReply",
        "HostError",
        "HostErrorName",
    ] {
        assert!(
            ts.contains(&format!("export type {name} = ")),
            "{name} missing"
        );
    }
    assert!(ts.contains("export type HostApiPermissions = { "));
    for entry in [
        "\"notch.setActive\": null",
        "\"notch.expand\": \"notch.alert\"",
        "\"storage.set\": \"storage\"",
        "\"clipboard.readText\": \"clipboard.read\"",
        "\"openUrl\": \"openUrl\"",
    ] {
        assert!(ts.contains(entry), "`{entry}` missing");
    }
}

#[test]
fn typescript_has_the_bridge_abi_as_a_literal_constant() {
    let ts = file("ts/protocol.ts");
    assert!(
        ts.contains(&format!(
            "export const BRIDGE_ABI = {};",
            notcho_protocol::bridge::BRIDGE_ABI
        )),
        "the SDK and the CLI read it from here"
    );
}

#[test]
fn icon_name_is_a_union_of_the_curated_names() {
    let ts = file("ts/protocol.ts");
    let decl = ts
        .lines()
        .find(|line| line.starts_with("export type IconName = "))
        .expect("IconName declared");
    let union: Vec<String> = IconName::NAMES.iter().map(|n| format!("\"{n}\"")).collect();
    assert_eq!(
        decl,
        format!("export type IconName = {};", union.join(" | "))
    );
}

#[test]
fn color_name_is_a_union_of_the_colour_names() {
    let ts = file("ts/protocol.ts");
    let decl = ts
        .lines()
        .find(|line| line.starts_with("export type ColorName = "))
        .expect("ColorName declared");
    let union: Vec<String> = Color::NAMES.iter().map(|n| format!("\"{n}\"")).collect();
    assert_eq!(
        decl,
        format!("export type ColorName = {};", union.join(" | "))
    );
}

#[test]
fn the_icon_map_names_both_symbols_for_exactly_the_curated_names() {
    let icons = schema("icons.json");
    let icons = icons.as_object().expect("an object keyed by icon name");
    let mut mapped: Vec<&str> = icons.keys().map(String::as_str).collect();
    let mut names = IconName::NAMES.to_vec();
    mapped.sort_unstable();
    names.sort_unstable();
    assert_eq!(mapped, names, "every name maps, and nothing else does");
    for (name, symbols) in icons {
        let symbols = symbols.as_object().expect("an object");
        let mut sides: Vec<&str> = symbols.keys().map(String::as_str).collect();
        sides.sort_unstable();
        assert_eq!(sides, ["lucide", "sfSymbol"], "{name}");
        for side in symbols.values() {
            assert!(
                side.as_str().is_some_and(|s| !s.is_empty()),
                "{name}: {side}"
            );
        }
    }
}

#[test]
fn the_tree_schema_lists_the_icon_names() {
    let s = schema("schema/node.schema.json");
    assert_eq!(
        s["$defs"]["IconName"]["enum"],
        serde_json::json!(IconName::NAMES)
    );
}
