//! Stacks and source maps (spec §13.2, T-610): what a plugin throws carries its stack, which shows
//! the plugin's own sources when its development build ships a source map.

mod common;

use common::{PLUGIN_ID, call, next_sent, start_loading, threw_in_full};
use std::sync::mpsc;

use notcho_sandbox::{JobError, Load, Outbound, QuickJsEngine, Sandbox};

const BUNDLE: &str = "const fail = () => { throw new Error('boom'); };
export default { run() { fail(); }, url() { new URL('nope'); }, later() { setTimeout(fail); } };";

/// Line 1 of the bundle came from line 3 of `src/app.tsx`, and line 2 from line 4.
const MAP: &str = r#"{"version":3,"sources":["src/app.tsx"],"mappings":"AAEA;AACA"}"#;

/// The real engine running [`BUNDLE`], with `source_map`.
fn sandbox(source_map: Option<&str>) -> (Box<dyn Sandbox>, mpsc::Receiver<Outbound>) {
    let load = Load {
        plugin: PLUGIN_ID.to_owned(),
        bundle: BUNDLE.to_owned(),
        declared: Vec::new(),
        source_map: source_map.map(str::to_owned),
    };
    let (sandbox, loaded, sent) = start_loading(&QuickJsEngine::new(), load);
    assert_eq!(loaded, Ok(()));
    (sandbox, sent)
}

const UNMAPPED: &str = "Error: boom\n    at fail (plugin.js:1:32)\n    at run (plugin.js:2:26)";

#[test]
fn a_thrown_error_carries_its_stack() {
    assert_eq!(threw_in_full(call(&*sandbox(None).0, "run")), UNMAPPED);
}

#[test]
fn with_a_source_map_the_stack_shows_the_plugins_sources() {
    assert_eq!(
        threw_in_full(call(&*sandbox(Some(MAP)).0, "run")),
        "Error: boom\n    at fail (src/app.tsx:3:1)\n    at run (src/app.tsx:4:1)"
    );
}

#[test]
fn a_malformed_source_map_leaves_the_stack_as_is() {
    for map in ["{", r#"{"version":3,"sources":["a.ts"],"mappings":"!"}"#] {
        assert_eq!(threw_in_full(call(&*sandbox(Some(map)).0, "run")), UNMAPPED);
    }
}

#[test]
fn a_frame_outside_the_bundle_is_left_as_is() {
    let text = threw_in_full(call(&*sandbox(Some(MAP)).0, "url"));
    let frames: Vec<_> = text.lines().collect();
    assert_eq!(frames[0], "TypeError: Invalid URL: nope");
    assert!(frames[1].starts_with("    at URL (notcho:web:"), "{text}");
    assert_eq!(frames[2], "    at url (src/app.tsx:4:1)");
}

#[test]
fn a_failing_timer_reports_its_mapped_stack() {
    let (sandbox, sent) = sandbox(Some(MAP));
    assert_eq!(call(&*sandbox, "later"), Ok(()));
    assert_eq!(
        next_sent(&sent),
        Outbound::Failed(JobError::Threw(
            "Error: boom\n    at fail (src/app.tsx:3:1)".to_owned()
        ))
    );
}

#[test]
fn a_failing_load_reports_its_mapped_stack() {
    let load = Load {
        plugin: PLUGIN_ID.to_owned(),
        bundle: "\nthrow new Error('top');".to_owned(),
        declared: Vec::new(),
        source_map: Some(MAP.to_owned()),
    };
    let (_, loaded, _) = start_loading(&QuickJsEngine::new(), load);
    assert_eq!(
        threw_in_full(loaded),
        "Error: top\n    at <anonymous> (src/app.tsx:4:1)"
    );
}

/// What `run` throws, in a plugin whose bundle starts with `setup`.
fn thrown_after(setup: &str) -> String {
    let bundle = format!("{setup}\nexport default {{ run() {{ throw new Error('x'); }} }};");
    let (sandbox, loaded, _) = start_loading(
        &QuickJsEngine::new(),
        Load {
            plugin: PLUGIN_ID.to_owned(),
            bundle,
            declared: Vec::new(),
            source_map: None,
        },
    );
    assert_eq!(loaded, Ok(()));
    threw_in_full(call(&*sandbox, "run"))
}

#[test]
fn a_stack_that_throws_when_read_is_left_out() {
    assert_eq!(
        thrown_after("Object.defineProperty(Error.prototype, 'stack', { get() { throw 1; } });"),
        "Error: x"
    );
}

#[test]
fn a_stack_that_is_no_text_or_empty_is_left_out() {
    assert_eq!(
        thrown_after("Object.defineProperty(Error.prototype, 'stack', { get() { return 7; } });"),
        "Error: x"
    );
    assert_eq!(
        thrown_after("Object.defineProperty(Error.prototype, 'stack', { get() { return ''; } });"),
        "Error: x"
    );
}

#[test]
fn a_non_error_value_has_no_stack() {
    let (sandbox, loaded, _) = start_loading(
        &QuickJsEngine::new(),
        common::load_of("export default { run() { throw 42; } };", &[]),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(threw_in_full(call(&*sandbox, "run")), "42");
}
