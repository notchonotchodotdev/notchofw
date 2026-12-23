//! The `notcho-test-host` binary (T-1001): stdio, exit status, one process per test file.

use std::io::Write;
use std::process::{Command, Stdio};
use std::thread;

use serde_json::{Value as Json, json};

/// Runs the binary with `input` on stdin, then closes it; returns the exit code and stdout lines.
fn run(input: &str) -> (Option<i32>, Vec<Json>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_notcho-test-host"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    child
        .stdin
        .take()
        .expect("piped")
        .write_all(input.as_bytes())
        .expect("the binary reads stdin");
    let output = child.wait_with_output().expect("the binary exits");
    let lines = String::from_utf8(output.stdout)
        .expect("UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON"))
        .collect();
    (output.status.code(), lines)
}

const PLUGIN: &str = r#"export default { onLoad(host) { host.render({ revision: 1, slots: { expanded: { type: "Text", props: { value: "hi" } } } }); } };"#;

fn load_line() -> String {
    let manifest = json!({
        "schemaVersion": 1, "id": "dev.notcho.same", "name": "Same", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand", "engines": { "notcho": "^1.0.0" },
    });
    let message = json!({ "v": 1, "id": "1", "type": "dev.load", "payload": { "manifest": manifest, "bundle": PLUGIN } });
    format!("{message}\n")
}

#[test]
fn closing_stdin_exits_cleanly() {
    let (code, lines) = run("{\"v\":1,\"type\":\"hello\",\"payload\":{\"versions\":[1]}}\n");
    assert_eq!(code, Some(0));
    assert_eq!(lines[0]["type"], "hello");
}

#[test]
fn a_malformed_message_exits_with_an_error() {
    let (code, lines) = run("nope\n");
    assert_eq!(code, Some(1));
    assert_eq!(lines[0]["payload"]["code"], "malformed");
}

#[test]
fn concurrent_processes_each_run_their_own_plugins() {
    // Two test files at once, each loading a plugin with the same id: nothing is shared.
    let runs: Vec<_> = (0..2)
        .map(|_| thread::spawn(|| run(&load_line())))
        .collect();
    for handle in runs {
        let (code, lines) = handle.join().expect("no panic");
        assert_eq!(code, Some(0));
        let types: Vec<_> = lines.iter().map(|l| l["type"].clone()).collect();
        assert_eq!(types, ["plugin.loaded", "render.frame", "dev.load"]);
    }
}
