//! The test host's session (T-1001): §14.2 envelopes over a byte stream, with plugins running in
//! the real sandbox on a virtual clock.

use std::io::Cursor;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::log::Logger;
use notcho_protocol::wire::WireError;
use notcho_sandbox::{FakeEngine, JobError, QuickJsEngine, ScriptEngine, ThreadCpuClock};
use notcho_test_host::serve;
use serde_json::{Value as Json, json};

fn quickjs(logger: Arc<dyn Logger>, clock: Arc<dyn Clock>) -> Box<dyn ScriptEngine> {
    Box::new(QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock).with_logger(logger))
}

/// How a session's engine is made: from its logger and its virtual clock.
trait Engine: FnOnce(Arc<dyn Logger>, Arc<dyn Clock>) -> Box<dyn ScriptEngine> {}
impl<F: FnOnce(Arc<dyn Logger>, Arc<dyn Clock>) -> Box<dyn ScriptEngine>> Engine for F {}

/// What a session wrote back, its outcome, and what it logged.
struct Ran {
    out: Vec<Json>,
    outcome: Result<(), WireError>,
    log: String,
}

impl Ran {
    /// The messages of type `kind`, in order.
    fn of(&self, kind: &str) -> Vec<&Json> {
        self.out.iter().filter(|m| m["type"] == kind).collect()
    }

    fn types(&self) -> Vec<&str> {
        self.out
            .iter()
            .map(|m| m["type"].as_str().unwrap_or("?"))
            .collect()
    }
}

const HELLO: &str = r#"{"v":1,"type":"hello","payload":{"versions":[1]}}"#;

/// Runs a session on `messages`, one per line, after a `hello`, then the end of input. What the
/// `hello` gets back (its answer and the first state frame) is left out of `out`.
fn run_with(messages: &[Json], engine: impl Engine) -> Ran {
    let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let mut ran = run_text(&format!("{HELLO}\n{input}"), engine);
    let greeting: Vec<Json> = ran.out.drain(..2).collect();
    assert_eq!(greeting[0]["type"], "hello");
    assert_eq!(greeting[1]["type"], "state.frame");
    ran
}

fn run_text(input: &str, engine: impl Engine) -> Ran {
    let mut out = Vec::new();
    let mut log = Vec::new();
    let outcome = serve(
        Cursor::new(input.to_owned()),
        &mut out,
        &mut log,
        Arc::new(VirtualClock::new(UNIX_EPOCH)),
        engine,
    );
    let out = String::from_utf8(out).expect("UTF-8 out");
    Ran {
        out: out
            .lines()
            .map(|line| serde_json::from_str(line).expect("each line is JSON"))
            .collect(),
        outcome,
        log: String::from_utf8(log).expect("UTF-8 log"),
    }
}

fn run(messages: &[Json]) -> Ran {
    run_with(messages, quickjs)
}

fn manifest(id: &str, permissions: &[&str]) -> Json {
    json!({
        "schemaVersion": 1,
        "id": id,
        "name": "Test",
        "version": "1.2.3",
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
        "permissions": permissions,
    })
}

/// A `dev.load` of a plugin of `category` and `presentation` (§12.2).
fn load_as(id: &str, plugin: &str, category: &str, presentation: &str, bundle: &str) -> Json {
    let mut manifest = manifest(plugin, &[]);
    manifest["category"] = json!(category);
    manifest["presentation"] = json!(presentation);
    if category == "alert" {
        manifest["permissions"] = json!(["notch.alert"]);
    }
    json!({ "v": 1, "id": id, "type": "dev.load", "payload": { "manifest": manifest, "bundle": bundle } })
}

fn load(id: &str, plugin: &str, bundle: &str) -> Json {
    json!({ "v": 1, "id": id, "type": "dev.load", "payload": { "manifest": manifest(plugin, &[]), "bundle": bundle } })
}

/// A plugin with one button labelled with its press count; pressing it re-renders after a 0 ms
/// timer, as the SDK batches renders.
const COUNTER: &str = r#"
let host;
let presses = 0;
const frame = (revision) => ({
  revision,
  slots: { expanded: { type: "Button", props: { label: `pressed ${presses}` }, handlers: { onPress: `${host.generation}.${revision}` } } },
});
export default {
  onLoad(h) { host = h; host.render(frame(1)); },
  dispatch(event) {
    if (event.handler !== `${host.generation}.${event.revision}`) return false;
    presses += 1;
    setTimeout(() => host.render(frame(event.revision + 1)), 0);
    return true;
  },
};
"#;

fn press(id: Option<&str>, revision: u64, handler: &str) -> Json {
    let mut message = json!({ "v": 1, "type": "host.event", "payload": { "type": "uiEvent", "value": { "revision": revision, "handler": handler } } });
    if let Some(id) = id {
        message["id"] = json!(id);
    }
    message
}

fn label(frame: &Json) -> &Json {
    &frame["payload"]["slots"]["expanded"]["props"]["label"]
}

#[test]
fn hello_answers_with_the_versions_spoken() {
    let ran = run(&[json!({ "v": 1, "type": "hello", "payload": { "versions": [3, 1] } })]);
    assert_eq!(
        ran.out,
        [json!({ "v": 1, "type": "hello", "payload": { "versions": [1] } })]
    );
    assert_eq!(ran.outcome, Ok(()));
}

#[test]
fn hello_without_a_common_version_closes_with_an_error() {
    let ran = run(&[
        json!({ "v": 1, "type": "hello", "payload": { "versions": [7] } }),
        json!({ "v": 1, "type": "hello", "payload": { "versions": [1] } }),
    ]);
    assert_eq!(ran.types(), ["error"]);
    assert_eq!(ran.out[0]["payload"]["code"], "no-common-version");
    assert!(matches!(
        ran.outcome,
        Err(WireError::NoCommonVersion { .. })
    ));
}

#[test]
fn a_hello_without_versions_is_an_invalid_payload() {
    let ran = run(&[json!({ "v": 1, "type": "hello", "payload": {} })]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
    assert_eq!(ran.outcome, Ok(()));
}

#[test]
fn a_malformed_message_closes_the_connection_with_an_error() {
    let ran = run_text(
        "{not json\n{\"v\":1,\"type\":\"hello\",\"payload\":{\"versions\":[1]}}\n",
        quickjs,
    );
    assert_eq!(ran.types(), ["error"]);
    assert_eq!(ran.out[0]["payload"]["code"], "malformed");
    assert!(matches!(ran.outcome, Err(WireError::Malformed(_))));
}

#[test]
fn input_that_is_not_utf8_is_malformed() {
    let mut out = Vec::new();
    let outcome = serve(
        Cursor::new(vec![0xff, b'\n']),
        &mut out,
        Vec::new(),
        Arc::new(VirtualClock::new(UNIX_EPOCH)),
        quickjs,
    );
    assert!(matches!(outcome, Err(WireError::Malformed(_))));
    assert!(String::from_utf8(out).unwrap().contains("malformed"));
}

#[test]
fn other_bad_messages_are_answered_and_the_connection_stays_open() {
    let ran = run(&[
        json!({ "v": 9, "type": "hello", "payload": { "versions": [1] } }),
        json!({ "v": 1, "type": "test.advanceTime", "payload": {} }),
        json!({ "v": 1, "type": "hello", "payload": { "versions": [1] } }),
    ]);
    assert_eq!(ran.types(), ["error", "error", "hello"]);
    assert_eq!(ran.out[0]["payload"]["code"], "unsupported-version");
    assert_eq!(ran.out[1]["payload"]["code"], "missing-id");
}

#[test]
fn unknown_message_types_are_logged_and_ignored() {
    let ran = run(&[json!({ "v": 1, "type": "from.the.future", "payload": {} })]);
    assert!(ran.out.is_empty());
    assert!(ran.log.contains("from.the.future"), "{}", ran.log);
}

#[test]
fn a_request_of_a_type_it_does_not_know_is_answered_with_an_error() {
    let ran = run(&[json!({ "v": 1, "id": "8", "type": "from.the.future", "payload": {} })]);
    assert_eq!(ran.types(), ["error"]);
    assert_eq!(ran.out[0]["payload"]["code"], "unknown-type");
    assert_eq!(ran.out[0]["payload"]["requestId"], "8");
}

#[test]
fn a_message_of_a_type_it_does_not_serve_is_ignored_unless_it_is_a_request() {
    let ran = run(&[
        json!({ "v": 1, "type": "render.frame", "payload": {} }),
        json!({ "v": 1, "id": "5", "type": "render.frame", "payload": {} }),
        json!({ "v": 1, "id": "6", "type": "hello", "payload": { "versions": [1] } }),
    ]);
    // The request is answered, so the sender doesn't wait for its timeout, and the session goes on.
    assert_eq!(ran.types()[..2], ["error", "hello"]);
    assert_eq!(ran.out[0]["payload"]["code"], "unserved-type");
    assert_eq!(ran.out[0]["payload"]["requestId"], "5");
    assert!(
        ran.log
            .contains("ignored a `render.frame` message: a test host doesn't take it"),
        "{}",
        ran.log
    );
}

#[test]
fn a_test_command_it_does_not_know_is_answered_with_an_error() {
    let ran = run(&[json!({ "v": 1, "id": "7", "type": "test.teleport", "payload": {} })]);
    assert_eq!(ran.types(), ["error"]);
    assert_eq!(ran.out[0]["payload"]["code"], "unknown-command");
    assert_eq!(ran.out[0]["payload"]["requestId"], "7");
}

#[test]
fn cancelling_a_finished_request_does_nothing() {
    let ran = run(&[json!({ "v": 1, "id": "1", "type": "cancel", "payload": null })]);
    assert!(ran.out.is_empty());
}

#[test]
fn the_end_of_input_ends_the_session_cleanly() {
    let ran = run(&[]);
    assert!(ran.out.is_empty());
    assert_eq!(ran.outcome, Ok(()));
}

#[test]
fn the_end_of_input_ends_the_session_with_plugins_loaded() {
    let ran = run(&[load("1", "dev.notcho.counter", COUNTER)]);
    assert_eq!(ran.outcome, Ok(()));
    assert_eq!(ran.types(), ["plugin.loaded", "render.frame", "dev.load"]);
}

#[test]
fn a_load_streams_the_first_frame_then_answers() {
    let ran = run(&[load("a", "dev.notcho.counter", COUNTER)]);
    assert_eq!(
        ran.of("plugin.loaded")[0]["payload"],
        json!({ "plugin": "dev.notcho.counter", "version": "1.2.3" })
    );
    let frame = ran.of("render.frame")[0];
    // The hello's state frame was the first.
    assert_eq!(frame["payload"]["seq"], 2);
    assert_eq!(frame["payload"]["plugin"], "dev.notcho.counter");
    assert_eq!(frame["payload"]["revision"], 1);
    assert_eq!(label(frame), "pressed 0");
    assert_eq!(
        ran.of("dev.load")[0],
        &json!({ "v": 1, "id": "a", "type": "dev.load", "payload": null })
    );
}

#[test]
fn a_plugin_runs_as_macos_in_the_test_environment_with_its_identity() {
    let bundle = r#"export default { onLoad(host) { console.log(`${host.platform} ${host.environment} ${host.plugin.id} ${host.plugin.version} ${host.state} ${host.storage} ${host.features}`); } };"#;
    let ran = run(&[load("a", "dev.notcho.who", bundle)]);
    let log = ran.of("plugin.log");
    assert_eq!(
        log[0]["payload"],
        json!({ "plugin": "dev.notcho.who", "level": "info", "message": "macos test dev.notcho.who 1.2.3 compact null component.Pressable,component.Sparkline,prop.Text.marquee,prop.Stack.animation,prop.Icon.animation,component.Menu" })
    );
}

#[test]
fn a_test_sets_the_os_plugins_run_as_and_refuses_one_that_isnt_an_os() {
    let bundle = r#"export default { onLoad(host) { console.log(`${host.platform} ${host.environment}`); } };"#;
    let ran = run(&[
        command("p", "test.setPlatform", json!({ "platform": "simulator" })),
        command("q", "test.setPlatform", json!({ "platform": "windows" })),
        load("a", "dev.notcho.who", bundle),
    ]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
    assert_eq!(ran.of("test.setPlatform").len(), 1);
    let log = ran.of("plugin.log");
    assert_eq!(log[0]["payload"]["message"], "windows test");
}

#[test]
fn preferences_are_fixed_until_a_test_sets_them_and_a_change_reaches_a_running_plugin() {
    let bundle = r#"export default {
      onLoad(host) { console.log(JSON.stringify(host.preferences)); },
      onPreferencesChange(p) { console.log(`${p.languages} ${p.layoutDirection} ${p.colorScheme}`); },
    };"#;
    // An older bundle has no onPreferencesChange: the change passes it by.
    let older = r#"export default { onLoad() {} };"#;
    let ran = run(&[
        load("a", "dev.notcho.prefs", bundle),
        load("b", "dev.notcho.older", older),
        command(
            "p",
            "test.setPreferences",
            json!({ "languages": ["ar"], "layoutDirection": "rtl" }),
        ),
        command(
            "q",
            "test.setPreferences",
            json!({ "colorScheme": "sepia" }),
        ),
        command("r", "test.setPreferences", json!(["dark"])),
        command("s", "test.setPreferences", json!({ "colorScheme": "dark" })),
    ]);
    let log = ran.of("plugin.log");
    let first: Json = serde_json::from_str(log[0]["payload"]["message"].as_str().unwrap()).unwrap();
    assert_eq!(
        first,
        json!({ "languages": ["en"], "layoutDirection": "ltr", "reduceMotion": false, "increaseContrast": false, "colorScheme": "light" })
    );
    assert_eq!(log[1]["payload"]["message"], "ar rtl light");
    assert_eq!(
        log[2]["payload"]["message"], "ar rtl dark",
        "what it doesn't name stays"
    );
    assert_eq!(log.len(), 3);
    assert_eq!(ran.of("test.setPreferences").len(), 2);
    assert!(ran.of("plugin.error").is_empty());
    let refused = ran.of("error");
    assert_eq!(refused.len(), 2, "{:?}", ran.out);
    assert!(
        refused
            .iter()
            .all(|e| e["payload"]["code"] == "invalid-payload")
    );
}

#[test]
fn a_plugin_declaring_storage_gets_an_empty_snapshot() {
    let bundle =
        r#"export default { onLoad(host) { console.log(JSON.stringify(host.storage)); } };"#;
    let message = json!({ "v": 1, "id": "a", "type": "dev.load", "payload": { "manifest": manifest("dev.notcho.kv", &["storage"]), "bundle": bundle } });
    let ran = run(&[message]);
    let logged = ran.of("plugin.log")[0]["payload"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    let snapshot: Json = serde_json::from_str(&logged).unwrap();
    assert_eq!(snapshot, json!({ "values": {}, "quotaBytes": 5_242_880 }));
}

#[test]
fn a_bundle_that_throws_is_a_plugin_error_and_a_failed_load() {
    let ran = run(&[load("a", "dev.notcho.bad", "throw new Error('boom');")]);
    assert_eq!(ran.types(), ["plugin.error", "error"]);
    assert_eq!(ran.out[0]["payload"]["plugin"], "dev.notcho.bad");
    assert!(
        ran.out[0]["payload"]["message"]
            .as_str()
            .unwrap()
            .contains("boom")
    );
    assert_eq!(ran.out[1]["payload"]["code"], "load-failed");
    assert_eq!(ran.out[1]["payload"]["requestId"], "a");
}

#[test]
fn an_on_load_that_throws_is_a_plugin_error_and_a_failed_load() {
    let bundle = "export default { onLoad() { throw new Error('no'); } };";
    let ran = run(&[load("a", "dev.notcho.bad", bundle)]);
    assert_eq!(ran.types(), ["plugin.loaded", "plugin.error", "error"]);
    assert_eq!(ran.out[2]["payload"]["code"], "load-failed");
}

#[test]
fn a_failed_plugin_is_gone_so_its_id_can_load_again() {
    let ran = run(&[
        load("a", "dev.notcho.counter", "throw 1;"),
        load("b", "dev.notcho.counter", COUNTER),
    ]);
    assert_eq!(ran.of("dev.load").len(), 1);
}

#[test]
fn an_invalid_manifest_is_an_invalid_payload() {
    let message = json!({ "v": 1, "id": "a", "type": "dev.load", "payload": { "manifest": { "id": "nope" }, "bundle": "" } });
    let ran = run(&[message]);
    assert_eq!(ran.types(), ["error"]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
    assert_eq!(ran.out[0]["payload"]["requestId"], "a");
}

#[test]
fn a_load_payload_of_the_wrong_shape_is_an_invalid_payload() {
    let ran = run(&[json!({ "v": 1, "id": "a", "type": "dev.load", "payload": { "bundle": 3 } })]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
}

#[test]
fn loading_a_plugin_id_twice_is_refused() {
    let ran = run(&[
        load("a", "dev.notcho.counter", COUNTER),
        load("b", "dev.notcho.counter", COUNTER),
    ]);
    let errors = ran.of("error");
    assert_eq!(errors[0]["payload"]["code"], "invalid-payload");
    assert_eq!(errors[0]["payload"]["requestId"], "b");
}

/// A 1 × 1 PNG, in base64.
const DOT: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

/// A plugin showing the package image `assets/dot.png`.
const PICTURE: &str = r#"export default { onLoad(host) { host.render({ revision: 1, slots: { expanded: { type: "Image", props: { src: "assets/dot.png", width: 8, height: 8 } } } }); } };"#;

/// A `dev.load` of a plugin with its package images.
fn load_with(id: &str, plugin: &str, bundle: &str, assets: Json) -> Json {
    let mut load = load(id, plugin, bundle);
    load["payload"]["assets"] = assets;
    load
}

#[test]
fn a_load_brings_its_package_images() {
    let ran = run(&[load_with(
        "a",
        "dev.notcho.picture",
        PICTURE,
        json!({ "assets/dot.png": DOT }),
    )]);
    assert_eq!(ran.types(), ["plugin.loaded", "render.frame", "dev.load"]);
    let ran = run(&[load("a", "dev.notcho.picture", PICTURE)]);
    assert_eq!(
        logged(&ran),
        ["image `assets/dot.png` not shown: the package has no assets/dot.png"],
        "without its images the plugin's Image has nothing to show"
    );
}

#[test]
fn a_package_image_that_is_not_base64_is_an_invalid_payload() {
    let assets = json!({ "assets/dot.png": "not base64!" });
    let ran = run(&[load_with("a", "dev.notcho.picture", PICTURE, assets)]);
    assert_eq!(ran.types(), ["error"]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
    assert_eq!(ran.out[0]["payload"]["requestId"], "a");
    let message = ran.out[0]["payload"]["message"].as_str().unwrap();
    assert!(message.contains("assets/dot.png"), "{message}");
}

#[test]
fn images_that_break_the_package_rules_refuse_the_load() {
    let assets = json!({ "assets/notes.txt": "eA==" });
    let ran = run(&[
        load_with("a", "dev.notcho.picture", PICTURE, assets),
        load("b", "dev.notcho.picture", PICTURE),
    ]);
    let error = ran.of("error")[0];
    assert_eq!(error["payload"]["code"], "load-refused");
    assert_eq!(error["payload"]["requestId"], "a");
    let message = error["payload"]["message"].as_str().unwrap();
    assert!(message.contains("assets/notes.txt"), "{message}");
    assert_eq!(
        ran.of("dev.load")[0]["id"],
        "b",
        "nothing was loaded, so the id loads later"
    );
}

#[test]
fn a_load_over_4_mb_is_taken() {
    let bundle = format!("{COUNTER}\n// {}", "x".repeat(5 * 1024 * 1024));
    let ran = run(&[load("a", "dev.notcho.counter", &bundle)]);
    assert_eq!(ran.types(), ["plugin.loaded", "render.frame", "dev.load"]);
}

#[test]
fn a_ui_event_runs_its_handler_and_answers_once_the_plugin_has_settled() {
    let ran = run(&[
        load("a", "dev.notcho.counter", COUNTER),
        press(Some("p"), 1, "1.1"),
    ]);
    assert_eq!(
        ran.types(),
        [
            "plugin.loaded",
            "render.frame",
            "dev.load",
            "render.frame",
            "host.event"
        ]
    );
    let frames = ran.of("render.frame");
    assert_eq!(label(frames[1]), "pressed 1");
    assert_eq!(frames[1]["payload"]["seq"], 3);
    assert_eq!(ran.out[4]["id"], "p");
}

#[test]
fn a_ui_event_without_an_id_is_not_answered() {
    let ran = run(&[
        load("a", "dev.notcho.counter", COUNTER),
        press(None, 1, "1.1"),
    ]);
    assert!(ran.of("host.event").is_empty());
}

#[test]
fn a_ui_event_for_a_handler_nobody_rendered_is_answered_and_logged() {
    let ran = run(&[
        load("a", "dev.notcho.counter", COUNTER),
        press(Some("p"), 1, "9.9"),
    ]);
    assert_eq!(ran.of("render.frame").len(), 1);
    assert_eq!(ran.of("host.event").len(), 1);
    assert!(ran.log.contains("9.9"), "{}", ran.log);
}

#[test]
fn ui_events_go_to_the_plugin_that_rendered_the_handler() {
    let ran = run(&[
        load("a", "dev.notcho.first", COUNTER),
        load("b", "dev.notcho.second", COUNTER),
        press(Some("p"), 1, "2.1"),
    ]);
    let frames = ran.of("render.frame");
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[2]["payload"]["plugin"], "dev.notcho.second");
    assert_eq!(label(frames[2]), "pressed 1");
}

#[test]
fn an_invalid_host_event_is_an_invalid_payload() {
    let ran = run(&[
        json!({ "v": 1, "type": "host.event", "payload": { "type": "uiEvent", "value": { "handler": "" } } }),
    ]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
}

#[test]
fn host_events_the_test_host_does_not_use_yet_are_answered() {
    let ran = run(&[
        json!({ "v": 1, "id": "f", "type": "host.event", "payload": { "type": "focus", "value": true } }),
        json!({ "v": 1, "id": "n", "type": "host.event", "payload": { "type": "fromTheFuture" } }),
    ]);
    assert_eq!(ran.types(), ["host.event", "host.event"]);
}

#[test]
fn an_invalid_frame_is_a_plugin_error_and_is_not_forwarded() {
    let bundle = r#"export default { onLoad(host) { host.render({ revision: 1, slots: { expanded: { type: "Text", props: { value: 3 } } } }); } };"#;
    let ran = run(&[load("a", "dev.notcho.bad", bundle)]);
    assert_eq!(ran.types(), ["plugin.loaded", "plugin.error", "dev.load"]);
    assert!(
        ran.out[1]["payload"]["message"]
            .as_str()
            .unwrap()
            .contains("expanded")
    );
}

#[test]
fn what_a_frame_drops_is_logged_as_a_plugin_warning() {
    let bundle = r#"export default { onLoad(host) { host.render({ revision: 1, slots: { expanded: { type: "Text", props: { value: "hi", glow: true } } } }); } };"#;
    let ran = run(&[load("a", "dev.notcho.newer", bundle)]);
    let warning = ran.of("plugin.log")[0];
    assert_eq!(warning["payload"]["level"], "warn");
    assert!(
        warning["payload"]["message"]
            .as_str()
            .unwrap()
            .contains("glow")
    );
    assert_eq!(ran.of("render.frame").len(), 1);
}

#[test]
fn a_failing_timer_is_a_plugin_error() {
    let bundle =
        "export default { onLoad() { setTimeout(() => { throw new Error('tick'); }, 0); } };";
    let ran = run(&[load("a", "dev.notcho.tick", bundle)]);
    let errors = ran.of("plugin.error");
    assert!(
        errors[0]["payload"]["message"]
            .as_str()
            .unwrap()
            .contains("tick")
    );
}

#[test]
fn notch_calls_are_served_by_the_core() {
    let bundle = r#"export default { onLoad(host) { return host.call("notch.setActive", true).then((v) => console.log(`${v}`)); } };"#;
    let ran = run(&[load("a", "dev.notcho.calls", bundle)]);
    assert_eq!(ran.of("plugin.log")[0]["payload"]["message"], "null");
}

#[test]
fn a_sandbox_that_crashes_while_settling_ends_the_wait() {
    let bundle = r#"export default { onLoad() {
  setTimeout(() => { globalThis.keep = "x".repeat(1e8); }, 0);
} };"#;
    let ran = run(&[load("a", "dev.notcho.heavy", bundle)]);
    assert_eq!(ran.types(), ["plugin.loaded", "plugin.error", "dev.load"]);
    assert!(
        ran.of("plugin.error")[0]["payload"]["message"]
            .as_str()
            .unwrap()
            .contains("out of memory")
    );
}

/// The message of the session's only `plugin.error`.
fn the_plugin_error(ran: &Ran) -> &str {
    let errors = ran.of("plugin.error");
    assert_eq!(errors.len(), 1, "{:?}", ran.out);
    errors[0]["payload"]["message"].as_str().unwrap()
}

#[test]
fn a_job_interrupted_for_its_cpu_time_is_a_plugin_error() {
    // Silent before T-1864: a refused render left the plugin looking dead.
    let bundle = "export default { onLoad() { setTimeout(() => { for (;;) {} }, 0); } };";
    let ran = run(&[load("a", "dev.notcho.spin", bundle)]);
    assert_eq!(
        the_plugin_error(&ran),
        "dev.notcho.spin was interrupted: it ran over its 50 ms of CPU time"
    );
}

#[test]
fn running_out_of_memory_on_a_ui_event_is_a_plugin_error() {
    let bundle = r#"export default {
  onLoad(host) { host.render({ revision: 1, slots: { expanded: { type: "Button", props: { label: "grow" }, handlers: { onPress: `${host.generation}.1` } } } }); },
  dispatch() { globalThis.keep = "x".repeat(1e8); },
};"#;
    let ran = run(&[
        load("a", "dev.notcho.greedy", bundle),
        press(Some("p"), 1, "1.1"),
    ]);
    assert!(
        the_plugin_error(&ran).contains("crashed: it ran out of memory"),
        "{}",
        the_plugin_error(&ran)
    );
}

#[test]
fn blank_lines_and_crlf_endings_are_accepted() {
    let ran = run_text(
        "\n\r\n{\"v\":1,\"type\":\"hello\",\"payload\":{\"versions\":[1]}}\r\n",
        quickjs,
    );
    assert_eq!(ran.types(), ["hello", "state.frame"]);
}

#[test]
fn every_job_error_reads_as_a_plugin_error() {
    let cases = [
        (JobError::Threw("Error: x".into()), "Error: x"),
        (JobError::NoDefaultExport, "no default export"),
        (JobError::NotAPluginDefinition, "isn't a plugin definition"),
        (JobError::Unsettled, "didn't settle"),
        (JobError::Interrupted, "50 ms"),
        (JobError::OutOfMemory, "out of memory"),
        (JobError::Panicked, "a bug in notcho"),
        (JobError::Crashed, "had stopped"),
    ];
    for (error, text) in cases {
        let fake = FakeEngine::new([Ok(Json::Null), Err(error)]);
        let ran = run_with(&[load("a", "dev.notcho.fake", "")], move |_, _| {
            Box::new(fake)
        });
        let message = ran.of("plugin.error")[0]["payload"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(message.contains(text), "{message}");
        assert!(
            ran.of("error")[0]["payload"]["message"]
                .as_str()
                .unwrap()
                .contains(text)
        );
    }
}

#[test]
fn a_read_error_ends_the_input() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("gone"))
        }
    }
    let outcome = serve(
        std::io::BufReader::new(Broken),
        Vec::new(),
        Vec::new(),
        Arc::new(VirtualClock::new(UNIX_EPOCH)),
        quickjs,
    );
    assert_eq!(outcome, Ok(()));
}

#[test]
fn what_a_failed_plugin_sends_afterwards_is_dropped() {
    let bundle = r#"export default { onLoad(host) {
      setTimeout(() => host.render({ revision: 1, slots: { expanded: null } }), 0);
      throw new Error("late");
    } };"#;
    let ran = run(&[
        load("a", "dev.notcho.late", bundle),
        load("b", "dev.notcho.counter", COUNTER),
    ]);
    let plugins: Vec<_> = ran
        .of("render.frame")
        .iter()
        .map(|f| f["payload"]["plugin"].clone())
        .collect();
    assert_eq!(plugins, ["dev.notcho.counter"]);
}

/// Like `COUNTER`, but its handler throws.
const THROWER: &str = r#"
let host;
export default {
  onLoad(h) { host = h; host.render({ revision: 1, slots: { expanded: { type: "Button", props: { label: "x" }, handlers: { onPress: `${host.generation}.1` } } } }); },
  dispatch() { throw new Error("handler threw"); },
};
"#;

#[test]
fn a_handler_that_throws_is_a_plugin_error_and_the_event_is_answered() {
    let ran = run(&[
        load("a", "dev.notcho.thrower", THROWER),
        press(Some("p"), 1, "1.1"),
    ]);
    assert!(
        ran.of("plugin.error")[0]["payload"]["message"]
            .as_str()
            .unwrap()
            .contains("handler threw")
    );
    assert_eq!(ran.of("host.event")[0]["id"], "p");
}

#[test]
fn events_without_an_id_do_not_end_another_plugins_wait() {
    let ran = run(&[
        load("a", "dev.notcho.thrower", THROWER),
        load("b", "dev.notcho.counter", COUNTER),
        load("c", "dev.notcho.other", COUNTER),
        press(None, 1, "1.1"),
        press(None, 1, "3.1"),
        press(Some("p"), 1, "2.1"),
    ]);
    let answer = ran
        .out
        .iter()
        .position(|m| m["type"] == "host.event")
        .unwrap();
    // B's answer comes after B's own frame, whatever A and C did meanwhile.
    let last_b = ran
        .out
        .iter()
        .rposition(|m| m["payload"]["plugin"] == "dev.notcho.counter")
        .unwrap();
    assert!(last_b < answer);
    assert_eq!(label(&ran.out[last_b]), "pressed 1");
}

#[test]
fn handlers_are_found_anywhere_in_a_tree() {
    let bundle = r#"
let host;
export default {
  onLoad(h) { host = h; host.render({ revision: 1, slots: { expanded: { type: "Stack", props: {}, children: [
    { type: "Text", props: { value: "title" } },
    { type: "Button", props: { label: "deep" }, handlers: { onPress: `${host.generation}.1` } },
  ] } } }); },
  dispatch() { console.log("pressed deep"); return true; },
};
"#;
    let ran = run(&[
        load("a", "dev.notcho.deep", bundle),
        press(Some("p"), 1, "1.1"),
    ]);
    assert_eq!(
        ran.of("plugin.log")[0]["payload"]["message"],
        "pressed deep"
    );
}

#[test]
fn an_answer_waits_for_what_replies_to_host_calls_set_off() {
    // The call leaves from a timer after the handler, so its reply arrives after the first
    // settle call was sent; the answer must still come after the frame the reply causes.
    let bundle = r#"
let host;
let revision = 0;
const frame = (label) => ({ revision: ++revision, slots: { expanded: { type: "Button", props: { label }, handlers: { onPress: `${host.generation}.1` } } } });
export default {
  onLoad(h) { host = h; host.render(frame("idle")); },
  dispatch() {
    setTimeout(() => host.call("notch.setActive", "yes").catch((e) => host.render(frame(e.name))), 0);
    return true;
  },
};
"#;
    let ran = run(&[
        load("a", "dev.notcho.caller", bundle),
        press(Some("p"), 1, "1.1"),
    ]);
    assert_eq!(
        &ran.types()[3..],
        ["render.frame", "host.event"],
        "{:?}",
        ran.out
    );
    assert_eq!(label(&ran.out[3]), "TypeError");
}

fn command(id: &str, kind: &str, payload: Json) -> Json {
    json!({ "v": 1, "id": id, "type": kind, "payload": payload })
}

fn load_declaring(id: &str, plugin: &str, permissions: &[&str], bundle: &str) -> Json {
    json!({ "v": 1, "id": id, "type": "dev.load", "payload": { "manifest": manifest(plugin, permissions), "bundle": bundle } })
}

#[test]
fn set_displays_gives_later_loads_the_first_display() {
    let display = json!({
        "id": "external", "bounds": { "x": 0, "y": 0, "width": 1920, "height": 1080 },
        "scale": 1, "notch": null, "menuBarHeight": 24, "isBuiltin": false,
    });
    let bundle = "export default { onLoad(host) { console.log(`${host.display.id} ${host.display.bounds.width}`); } };";
    let ran = run(&[
        command("d", "test.setDisplays", json!({ "displays": [display] })),
        load("a", "dev.notcho.where", bundle),
    ]);
    let left = &ran.out[0]["payload"];
    assert_eq!(
        (&left["display"], &left["state"]["type"]),
        (&json!("built-in"), &json!("hidden"))
    );
    assert_eq!(ran.out[1]["payload"]["display"], "external");
    assert_eq!(
        ran.out[2],
        json!({ "v": 1, "id": "d", "type": "test.setDisplays", "payload": null })
    );
    assert_eq!(
        ran.of("plugin.log")[0]["payload"]["message"],
        "external 1920"
    );
}

#[test]
fn set_displays_needs_at_least_one_valid_display() {
    let ran = run(&[
        command("d", "test.setDisplays", json!({ "displays": [] })),
        command(
            "e",
            "test.setDisplays",
            json!({ "displays": [{ "id": "x" }] }),
        ),
    ]);
    assert_eq!(ran.types(), ["error", "error"]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
    assert_eq!(ran.out[1]["payload"]["requestId"], "e");
}

/// Calls `api` from `onLoad`, or from its handler, and logs the error's name.
fn caller(api: &str, args: &str) -> String {
    format!(
        r#"
let host;
const call = () => host.call("{api}", {args}).then(() => console.log("ok"), (e) => console.log(`${{e.name}}: ${{e.message}}`));
export default {{
  onLoad(h) {{ host = h; host.render({{ revision: 1, slots: {{ expanded: {{ type: "Button", props: {{ label: "go" }}, handlers: {{ onPress: `${{host.generation}}.1` }} }} }} }}); return call(); }},
  dispatch() {{ call(); return true; }},
}};
"#
    )
}

fn logged(ran: &Ran) -> Vec<String> {
    ran.of("plugin.log")
        .iter()
        .map(|m| m["payload"]["message"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_call_without_a_grant_is_denied() {
    let ran = run(&[load_declaring(
        "a",
        "dev.notcho.kv",
        &["storage"],
        &caller("storage.set", r#"{ key: "k", value: 1 }"#),
    )]);
    assert!(
        logged(&ran)[0].starts_with("PermissionDeniedError"),
        "{:?}",
        logged(&ran)
    );
}

#[test]
fn a_granted_call_passes_the_check() {
    let ran = run(&[
        command(
            "g",
            "test.grant",
            json!({ "plugin": "dev.notcho.kv", "permissions": ["storage"] }),
        ),
        load_declaring(
            "a",
            "dev.notcho.kv",
            &["storage"],
            &caller("storage.set", r#"{ key: "k", value: 1 }"#),
        ),
    ]);
    assert_eq!(ran.out[0]["type"], "test.grant");
    assert_eq!(logged(&ran), ["ok"]);
}

#[test]
fn a_gesture_gated_call_needs_a_handler() {
    let ran = run(&[
        command(
            "g",
            "test.grant",
            json!({ "plugin": "dev.notcho.clip", "permissions": ["clipboard.write"] }),
        ),
        load_declaring(
            "a",
            "dev.notcho.clip",
            &["clipboard.write"],
            &caller("clipboard.writeText", r#""hi""#),
        ),
        press(Some("p"), 1, "1.1"),
    ]);
    let logs = logged(&ran);
    assert!(logs[0].starts_with("GestureRequiredError"), "{logs:?}");
    assert_eq!(logs[1], "ok");
}

#[test]
fn a_grant_of_the_wrong_shape_is_an_invalid_payload() {
    let ran = run(&[command(
        "g",
        "test.grant",
        json!({ "plugin": "dev.notcho.kv", "permissions": ["teleport"] }),
    )]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
}

/// A plugin that logs every state change, expand and collapse; `expanded` says whether it has a page.
fn watcher(expanded: bool) -> String {
    let slots = if expanded {
        r#"{ expanded: { type: "Text", props: { value: "page" } } }"#
    } else {
        r#"{ compactLeading: { type: "Text", props: { value: "compact" } } }"#
    };
    format!(
        r#"export default {{
  onLoad(host) {{ host.render({{ revision: 1, slots: {slots} }}); }},
  onStateChange(state) {{ console.log(`state ${{state}}`); }},
  onExpand() {{ console.log("expand"); }},
  onCollapse() {{ console.log("collapse"); }},
}};"#
    )
}

fn pointer(id: &str, kind: Json) -> Json {
    json!({ "v": 1, "id": id, "type": "host.event", "payload": { "type": "pointer", "value": { "display": "built-in", "kind": kind } } })
}

fn hotkey(id: &str) -> Json {
    json!({ "v": 1, "id": id, "type": "host.event", "payload": { "type": "hotkey", "value": { "display": "built-in" } } })
}

fn states(ran: &Ran) -> Vec<String> {
    ran.of("state.frame")
        .iter()
        .map(|f| f["payload"]["state"]["type"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_pointer_entering_peeks_and_plugins_hear_of_it() {
    let ran = run(&[
        load("a", "dev.notcho.watch", &watcher(true)),
        pointer("h", json!({ "type": "enter" })),
    ]);
    assert_eq!(states(&ran), ["peek"]);
    assert_eq!(logged(&ran), ["state peek"]);
    assert_eq!(ran.out.last().unwrap()["id"], "h");
    let frame = &ran.of("state.frame")[0]["payload"];
    assert_eq!(frame["display"], "built-in");
    assert_eq!(frame["seq"], 3);
    assert!(frame["frame"]["width"].as_f64().unwrap() > 188.0);
}

#[test]
fn a_click_on_the_peek_expands_to_the_first_page_and_a_click_outside_collapses() {
    let ran = run(&[
        load("a", "dev.notcho.compact", &watcher(false)),
        load("b", "dev.notcho.page", &watcher(true)),
        pointer("1", json!({ "type": "enter" })),
        pointer(
            "2",
            json!({ "type": "click", "value": { "x": 700, "y": 10 } }),
        ),
        pointer("3", json!({ "type": "clickOutside" })),
        advance("4", 1000),
    ]);
    // The page stays visible while the panel collapses, so its content animates out (§9.5).
    assert_eq!(states(&ran), ["peek", "expanding", "collapsing", "idle"]);
    let page: Vec<_> = ran
        .of("plugin.log")
        .iter()
        .filter(|m| m["payload"]["plugin"] == "dev.notcho.page")
        .map(|m| m["payload"]["message"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        page,
        [
            "state peek",
            "expand",
            "state expanded",
            "state compact",
            "collapse"
        ]
    );
    let compact: Vec<_> = ran
        .of("plugin.log")
        .iter()
        .filter(|m| m["payload"]["plugin"] == "dev.notcho.compact")
        .map(|m| m["payload"]["message"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(compact, ["state peek", "state expanded", "state compact"]);
}

#[test]
fn the_hotkey_toggles_the_panel() {
    let ran = run(&[
        load("a", "dev.notcho.page", &watcher(true)),
        hotkey("1"),
        hotkey("2"),
    ]);
    assert_eq!(states(&ran), ["expanding", "collapsing"]);
    let expanded = &ran.of("state.frame")[0]["payload"];
    assert_eq!(expanded["frame"]["width"], 480.0);
    assert_eq!(expanded["state"]["value"]["focused"], true);
}

#[test]
fn without_a_page_the_hotkey_does_nothing() {
    let ran = run(&[
        load("a", "dev.notcho.compact", &watcher(false)),
        hotkey("1"),
    ]);
    assert!(states(&ran).is_empty());
    assert_eq!(ran.out.last().unwrap()["id"], "1");
}

#[test]
fn focus_keys_and_system_events_reach_the_state_machine() {
    let key = |id: &str| json!({ "v": 1, "id": id, "type": "host.event", "payload": { "type": "key", "value": { "key": { "type": "escape" }, "modifiers": { "control": false, "option": false, "shift": false, "command": false } } } });
    let system = |id: &str, event: &str| json!({ "v": 1, "id": id, "type": "host.event", "payload": { "type": "system", "value": { "type": event } } });
    let ran = run(&[
        load("a", "dev.notcho.page", &watcher(true)),
        hotkey("1"),
        key("2"),
        system("3", "screenLocked"),
        system("4", "screenUnlocked"),
        json!({ "v": 1, "id": "5", "type": "host.event", "payload": { "type": "focus", "value": true } }),
    ]);
    assert_eq!(states(&ran), ["expanding", "collapsing", "hidden", "idle"]);
}

#[test]
fn a_new_state_with_the_same_public_state_tells_no_plugin() {
    let system = json!({ "v": 1, "id": "3", "type": "host.event", "payload": { "type": "system", "value": { "type": "willSleep" } } });
    let ran = run(&[
        load("a", "dev.notcho.page", &watcher(true)),
        hotkey("1"),
        hotkey("2"),
        system,
    ]);
    assert_eq!(states(&ran), ["expanding", "collapsing", "idle"]);
    assert_eq!(
        logged(&ran),
        ["expand", "state expanded", "state compact", "collapse"]
    );
    assert_eq!(ran.out.last().unwrap()["id"], "3");
}

#[test]
fn without_a_page_the_pointer_still_peeks() {
    let ran = run(&[
        load("a", "dev.notcho.compact", &watcher(false)),
        pointer("1", json!({ "type": "enter" })),
    ]);
    assert_eq!(states(&ran), ["peek"]);
    assert_eq!(logged(&ran), ["state peek"]);
}

#[test]
fn losing_focus_collapses_a_focused_panel() {
    let ran = run(&[
        load("a", "dev.notcho.page", &watcher(true)),
        hotkey("1"),
        json!({ "v": 1, "id": "2", "type": "host.event", "payload": { "type": "focus", "value": false } }),
    ]);
    assert_eq!(states(&ran), ["expanding", "collapsing"]);
}

#[test]
fn full_screen_on_the_notchs_display_hides_it() {
    let full_screen = |id: &str, display: &str| json!({ "v": 1, "id": id, "type": "host.event", "payload": { "type": "system", "value": { "type": "fullScreenChanged", "value": { "display": display, "on": true } } } });
    let ran = run(&[
        load("a", "dev.notcho.page", &watcher(true)),
        full_screen("1", "elsewhere"),
        full_screen("2", "built-in"),
    ]);
    assert_eq!(states(&ran), ["hidden"]);
}

fn advance(id: &str, ms: u64) -> Json {
    command(id, "test.advanceTime", json!({ "ms": ms }))
}

fn system(id: &str, event: &str) -> Json {
    json!({ "v": 1, "id": id, "type": "host.event", "payload": { "type": "system", "value": { "type": event } } })
}

/// Logs each timer as it fires: timeouts at 100, 200 and 300 ms, one at 250 ms armed by the one at
/// 200, and a 120 ms interval.
const TIMERS: &str = r#"export default { onLoad() {
  setTimeout(() => console.log("300"), 300);
  setTimeout(() => console.log("100"), 100);
  setTimeout(() => { console.log("200"); setTimeout(() => console.log("250"), 50); }, 200);
  setInterval(() => console.log("tick"), 120);
} };"#;

#[test]
fn advancing_time_fires_each_timer_at_its_own_time_in_order() {
    let ran = run(&[
        load("a", "dev.notcho.timers", TIMERS),
        advance("1", 150),
        advance("2", 150),
    ]);
    assert_eq!(logged(&ran), ["100", "tick", "200", "tick", "250", "300"]);
    let answers: Vec<_> = ran.out.iter().filter(|m| m["id"].is_string()).collect();
    assert_eq!(
        answers[1],
        &json!({ "v": 1, "id": "1", "type": "test.advanceTime", "payload": null })
    );
    // The first advance answers once the timers due by 150 ms have run, before the rest fire.
    let first = ran.out.iter().position(|m| m["id"] == "1").unwrap();
    let logs_before: Vec<_> = ran.out[..first]
        .iter()
        .filter(|m| m["type"] == "plugin.log")
        .collect();
    assert_eq!(logs_before.len(), 2);
}

#[test]
fn advancing_no_time_settles_and_answers() {
    let ran = run(&[load("a", "dev.notcho.timers", TIMERS), advance("1", 0)]);
    assert!(logged(&ran).is_empty());
    assert_eq!(ran.out.last().unwrap()["id"], "1");
}

#[test]
fn advancing_time_without_plugins_answers() {
    let ran = run(&[advance("1", 1000)]);
    assert_eq!(ran.types(), ["test.advanceTime"]);
}

#[test]
fn advancing_by_a_negative_or_missing_time_is_an_invalid_payload() {
    let ran = run(&[
        command("1", "test.advanceTime", json!({ "ms": -5 })),
        command("2", "test.advanceTime", json!({})),
    ]);
    assert_eq!(ran.types(), ["error", "error"]);
    assert_eq!(ran.out[1]["payload"]["code"], "invalid-payload");
}

#[test]
fn advancing_time_runs_the_state_machines_timers() {
    let ran = run(&[
        load("a", "dev.notcho.page", &watcher(true)),
        pointer("1", json!({ "type": "enter" })),
        advance("2", 149),
        advance("3", 1),
        advance("4", 1000),
    ]);
    // The hover delay (150 ms) expands to the page, then the spring settles.
    assert_eq!(states(&ran), ["peek", "expanding", "expanded"]);
    assert_eq!(logged(&ran), ["state peek", "expand", "state expanded"]);
}

#[test]
fn timers_do_not_fire_asleep_and_the_overdue_ones_fire_once_on_wake() {
    let ran = run(&[
        load("a", "dev.notcho.timers", TIMERS),
        system("1", "willSleep"),
        advance("2", 1000),
        system("3", "didWake"),
        advance("4", 120),
    ]);
    // Overdue timers fire in deadline order, the interval once; the 250 ms one, armed on wake by
    // the 200 ms one, is due 50 ms after it.
    assert_eq!(logged(&ran), ["100", "tick", "200", "300", "250", "tick"]);
    let woke = ran.out.iter().position(|m| m["id"] == "3").unwrap();
    let asleep = ran.out.iter().position(|m| m["id"] == "2").unwrap();
    assert!(ran.out[..asleep].iter().all(|m| m["type"] != "plugin.log"));
    assert_eq!(
        ran.out[..woke]
            .iter()
            .filter(|m| m["type"] == "plugin.log")
            .count(),
        4
    );
}

#[test]
fn set_displays_tells_the_plugins_already_loaded() {
    let bundle = r#"export default {
  onLoad(host) { console.log(`on ${host.display.id}`); },
  onDisplayChange(display) { console.log(`now on ${display.id}`); },
};"#;
    let display = json!({
        "id": "ext", "bounds": { "x": 0, "y": 0, "width": 1920, "height": 1080 },
        "scale": 1, "notch": null, "menuBarHeight": 24, "isBuiltin": false,
    });
    let ran = run(&[
        load("a", "dev.notcho.display", bundle),
        command("d", "test.setDisplays", json!({ "displays": [display] })),
    ]);
    assert_eq!(logged(&ran), ["on built-in", "now on ext"]);
    assert_eq!(ran.out.last().unwrap()["id"], "d");
}

fn full_screen(id: &str) -> Json {
    json!({ "v": 1, "id": id, "type": "host.event", "payload": { "type": "system", "value": { "type": "fullScreenChanged", "value": { "display": "built-in", "on": true } } } })
}

#[test]
fn settings_reach_the_state_machine() {
    let ran = run(&[
        load("a", "dev.notcho.page", &watcher(true)),
        command(
            "s",
            "test.setSettings",
            json!({ "hideInFullScreen": false }),
        ),
        full_screen("1"),
    ]);
    assert!(states(&ran).is_empty());
    assert_eq!(ran.of("test.setSettings").len(), 1);
}

#[test]
fn an_invalid_setting_is_an_invalid_payload_and_changes_nothing() {
    let ran = run(&[
        command(
            "s",
            "test.setSettings",
            json!({ "hideInFullScreen": false, "compactWidth": 3 }),
        ),
        command("t", "test.setSettings", json!([])),
        load("a", "dev.notcho.page", &watcher(true)),
        full_screen("1"),
    ]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
    assert!(
        ran.out[0]["payload"]["message"]
            .as_str()
            .unwrap()
            .contains("compactWidth")
    );
    assert_eq!(ran.out[1]["payload"]["code"], "invalid-payload");
    assert_eq!(states(&ran), ["hidden"]);
}

#[test]
fn what_a_timer_due_on_wake_renders_a_turn_later_arrives_before_the_answer() {
    let bundle = r#"let host; let ticks = 0;
export default { onLoad(h) {
  host = h;
  setInterval(() => {
    ticks += 1;
    setTimeout(() => host.render({ revision: ticks, slots: { expanded: { type: "Text", props: { value: `${ticks}` } } } }), 0);
  }, 100);
} };"#;
    let ran = run(&[
        load("a", "dev.notcho.batch", bundle),
        system("1", "willSleep"),
        advance("2", 1000),
        system("3", "didWake"),
    ]);
    let rendered = ran
        .out
        .iter()
        .position(|m| m["type"] == "render.frame")
        .unwrap();
    let woke = ran.out.iter().position(|m| m["id"] == "3").unwrap();
    assert!(rendered < woke, "{:?}", ran.types());
}

#[test]
fn asleep_a_long_advance_is_one_jump() {
    let ran = run(&[
        load("a", "dev.notcho.timers", TIMERS),
        system("1", "willSleep"),
        advance("2", 30 * 86_400_000),
        system("3", "didWake"),
    ]);
    assert_eq!(logged(&ran), ["100", "tick", "200", "300"]);
}

/// Logs `Date.now()` on load and on every `onDisplayChange`, so a `test.setDisplays` reads it.
const LOGS_NOW: &str = r#"export default {
  onLoad() { console.log(`${Date.now()}`); },
  onDisplayChange() { console.log(`${Date.now()}`); },
};"#;

fn set_clock(id: &str, wall: Json) -> Json {
    command(id, "test.setClock", json!({ "wall": wall }))
}

/// Plugins hear of a display that changed, so each call gives the display a new `width`.
fn redisplay(id: &str, width: u32) -> Json {
    command(
        id,
        "test.setDisplays",
        json!({ "displays": [{
            "id": "built-in", "bounds": { "x": 0, "y": 0, "width": width, "height": 982 },
            "scale": 2, "notch": null, "menuBarHeight": 37, "isBuiltin": true,
        }] }),
    )
}

#[test]
fn plugins_read_the_wall_clock_the_test_set_and_time_moves_it_on() {
    let ran = run(&[
        set_clock("c", json!(1_700_000_000_000_i64)),
        load("a", "dev.notcho.now", LOGS_NOW),
        advance("t", 1500),
        redisplay("d", 1512),
        set_clock("back", json!(-2000)),
        redisplay("e", 1728),
    ]);
    assert_eq!(logged(&ran), ["1700000000000", "1700000001500", "-2000"]);
    assert!(ran.of("error").is_empty(), "{:?}", ran.of("error"));
}

#[test]
fn setting_the_clock_leaves_the_notch_alone() {
    let ran = run(&[set_clock("c", json!(5)), system("s", "clockChanged")]);
    assert_eq!(ran.types(), ["test.setClock", "host.event"]);
}

#[test]
fn a_clock_that_isnt_whole_ms_is_refused() {
    let ran = run(&[set_clock("c", json!(1.5)), set_clock("d", json!("now"))]);
    let codes: Vec<_> = ran.out.iter().map(|m| &m["payload"]["code"]).collect();
    assert_eq!(codes, ["invalid-payload", "invalid-payload"]);
}

fn grant(plugin: &str, permissions: &[&str]) -> Json {
    command(
        "g",
        "test.grant",
        json!({ "plugin": plugin, "permissions": permissions }),
    )
}

/// Calls `api` with `args` from `onLoad` and logs what it resolved with, as JSON, or the error.
fn logs_call(api: &str, args: &str) -> String {
    format!(
        r#"export default {{ onLoad(host) {{
  return host.call("{api}", {args}).then((v) => console.log(JSON.stringify(v)), (e) => console.log(`${{e.name}}: ${{e.message}}`));
}} }};"#
    )
}

fn load_networked(bundle: &str) -> Json {
    let mut manifest = manifest("dev.notcho.net", &["network"]);
    manifest["network"] = json!({ "hosts": ["example.com"] });
    json!({ "v": 1, "id": "a", "type": "dev.load", "payload": { "manifest": manifest, "bundle": bundle } })
}

fn fetching(url: &str, method: &str) -> String {
    logs_call(
        "fetch",
        &format!(r#"{{ method: "{method}", url: "{url}", headers: [], body: "" }}"#),
    )
}

fn mock_fetch(url: &str, method: Option<&str>, status: u16) -> Json {
    let mut mock = json!({ "url": url, "response": { "status": status, "headers": [["content-type", "text/plain"]], "body": "aGk=" } });
    if let Some(method) = method {
        mock["method"] = json!(method);
    }
    command("m", "test.mockFetch", mock)
}

#[test]
fn a_mocked_fetch_answers_with_the_mock() {
    let ran = run(&[
        grant("dev.notcho.net", &["network"]),
        mock_fetch("https://example.com/a", None, 200),
        load_networked(&fetching("https://example.com/a", "POST")),
    ]);
    assert_eq!(ran.of("test.mockFetch").len(), 1);
    let reply: Json = serde_json::from_str(&logged(&ran)[0]).unwrap();
    assert_eq!(
        reply,
        json!({ "url": "https://example.com/a", "redirected": false, "status": 200, "headers": [["content-type", "text/plain"]], "body": "aGk=" })
    );
}

#[test]
fn the_latest_mock_for_a_request_wins_and_a_method_must_match() {
    let ran = run(&[
        grant("dev.notcho.net", &["network"]),
        mock_fetch("https://example.com/a", Some("GET"), 200),
        mock_fetch("https://example.com/a", Some("GET"), 404),
        mock_fetch("https://example.com/a", Some("PUT"), 500),
        mock_fetch("https://example.com/other", None, 500),
        load_networked(&fetching("https://example.com/a", "GET")),
    ]);
    let reply: Json = serde_json::from_str(&logged(&ran)[0]).unwrap();
    assert_eq!(reply["status"], 404);
}

#[test]
fn an_unmatched_fetch_fails_the_plugins_call_and_the_request() {
    let ran = run(&[
        grant("dev.notcho.net", &["network"]),
        mock_fetch("https://example.com/a", Some("GET"), 200),
        load_networked(&fetching("https://example.com/a", "DELETE")),
        command("t", "test.advanceTime", json!({ "ms": 0 })),
    ]);
    let message = "no mockFetch matches DELETE https://example.com/a";
    assert_eq!(
        logged(&ran),
        [format!(
            "TypeError: fetching `https://example.com/a` failed: {message}"
        )]
    );
    let answer = ran.out.iter().find(|m| m["type"] == "error").unwrap();
    assert_eq!(
        answer["payload"],
        json!({ "code": "unmatched-fetch", "message": message, "requestId": "a" })
    );
    // Reported once: the next request is answered as usual.
    assert_eq!(ran.out.last().unwrap()["type"], "test.advanceTime");
}

#[test]
fn a_fetch_without_the_network_grant_is_denied_before_any_mock() {
    let ran = run(&[
        mock_fetch("https://example.com/a", None, 200),
        load_networked(&fetching("https://example.com/a", "GET")),
    ]);
    assert!(
        logged(&ran)[0].starts_with("PermissionDeniedError"),
        "{:?}",
        logged(&ran)
    );
    assert!(ran.of("error").is_empty());
}

#[test]
fn a_mock_of_the_wrong_shape_or_a_fetch_without_a_url_is_refused() {
    let ran = run(&[
        command("m", "test.mockFetch", json!({ "method": "GET" })),
        grant("dev.notcho.net", &["network"]),
        load_networked(&logs_call("fetch", "{}")),
    ]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
    assert!(
        logged(&ran)[0].starts_with("TypeError: "),
        "{:?}",
        logged(&ran)
    );
}

#[test]
fn a_host_outside_network_hosts_is_blocked_even_when_mocked() {
    let ran = run(&[
        grant("dev.notcho.net", &["network"]),
        mock_fetch("https://other.com/a", None, 200),
        load_networked(&fetching("https://other.com/a", "GET")),
    ]);
    assert_eq!(
        logged(&ran),
        ["NetworkBlockedError: `other.com` is not allowed: add it to network.hosts in notcho.json"]
    );
    assert!(
        ran.of("error").is_empty(),
        "a blocked fetch isn't unmatched"
    );
}

#[test]
fn a_mocked_redirect_is_followed_to_its_mock() {
    let redirect = json!({ "url": "https://example.com/old", "response": { "status": 302, "headers": [["location", "/new"]], "body": "" } });
    let ran = run(&[
        grant("dev.notcho.net", &["network"]),
        command("m", "test.mockFetch", redirect),
        mock_fetch("https://example.com/new", None, 200),
        load_networked(&fetching("https://example.com/old", "GET")),
    ]);
    let reply: Json = serde_json::from_str(&logged(&ran)[0]).unwrap();
    assert_eq!(reply["url"], "https://example.com/new");
    assert_eq!(reply["redirected"], true);
    assert_eq!(reply["status"], 200);
}

#[test]
fn a_mock_matches_its_url_as_parsed() {
    let ran = run(&[
        grant("dev.notcho.net", &["network"]),
        mock_fetch("https://EXAMPLE.com", None, 204),
        load_networked(&fetching("https://example.com/", "GET")),
    ]);
    let reply: Json = serde_json::from_str(&logged(&ran)[0]).unwrap();
    assert_eq!(reply["status"], 204);
}

#[test]
fn an_aborted_fetch_rejects_and_its_abort_call_is_answered() {
    let bundle = r#"export default { async onLoad(host) {
  const controller = new AbortController();
  const fetched = fetch("https://example.com/a", { signal: controller.signal });
  controller.abort();
  await fetched.catch((e) => console.log(e.name));
  console.log(JSON.stringify(await host.call("fetch.abort", 1)));
} };"#;
    let ran = run(&[
        grant("dev.notcho.net", &["network"]),
        mock_fetch("https://example.com/a", None, 200),
        load_networked(bundle),
    ]);
    assert_eq!(logged(&ran), ["AbortError", "null"]);
}

#[test]
fn the_clipboard_holds_what_the_test_set_and_what_plugins_write() {
    let bundle = r#"let host;
export default {
  onLoad(h) { host = h; host.render({ revision: 1, slots: { expanded: { type: "Button", props: { label: "go" }, handlers: { onPress: `${host.generation}.1` } } } }); },
  async dispatch() {
    console.log(JSON.stringify(await host.call("clipboard.readText", null)));
    await host.call("clipboard.writeText", "copied");
    console.log(JSON.stringify(await host.call("clipboard.readText", null)));
    return true;
  },
};"#;
    let ran = run(&[
        grant("dev.notcho.clip", &["clipboard.read", "clipboard.write"]),
        load_declaring(
            "a",
            "dev.notcho.clip",
            &["clipboard.read", "clipboard.write"],
            bundle,
        ),
        press(Some("p"), 1, "1.1"),
        command("c", "test.setClipboard", json!({ "text": "from the test" })),
        press(Some("q"), 1, "1.1"),
    ]);
    assert_eq!(
        logged(&ran),
        [r#""""#, r#""copied""#, r#""from the test""#, r#""copied""#]
    );
    let written: Vec<_> = ran
        .of("test.clipboard")
        .iter()
        .map(|m| m["payload"].clone())
        .collect();
    assert_eq!(
        written,
        [json!({ "text": "copied" }), json!({ "text": "copied" })]
    );
}

#[test]
fn a_clipboard_of_the_wrong_shape_is_refused() {
    let ran = run(&[
        command("c", "test.setClipboard", json!({ "text": 3 })),
        grant("dev.notcho.clip", &["clipboard.write"]),
        load_declaring(
            "a",
            "dev.notcho.clip",
            &["clipboard.write"],
            &logs_call("clipboard.writeText", "3"),
        ),
    ]);
    assert_eq!(ran.out[0]["payload"]["code"], "invalid-payload");
}

#[test]
fn a_seeded_store_is_the_plugins_snapshot_and_takes_writes() {
    let bundle = r#"export default { async onLoad(host) {
  console.log(JSON.stringify(host.storage.values));
  await host.call("storage.set", { key: "b", value: [2] });
  await host.call("storage.delete", "a");
  console.log("written");
  await host.call("storage.set", { key: "", value: 1 }).catch((e) => console.log(e.name));
  // A call's arguments stay under 4 MB (spec §13.2), so the 5 MB quota takes two values to fill.
  await host.call("storage.set", { key: "big", value: "x".repeat(3 * 1024 * 1024) });
  await host.call("storage.set", { key: "big2", value: "x".repeat(3 * 1024 * 1024) }).catch((e) => console.log(e.name));
  await host.call("storage.delete", 3).catch((e) => console.log(e.name));
} };"#;
    let ran = run(&[
        command(
            "s",
            "test.setStorage",
            json!({ "plugin": "dev.notcho.kv", "values": { "a": 1 } }),
        ),
        grant("dev.notcho.kv", &["storage"]),
        load_declaring("a", "dev.notcho.kv", &["storage"], bundle),
    ]);
    assert_eq!(ran.out[0]["type"], "test.setStorage");
    assert_eq!(
        logged(&ran),
        [
            r#"{"a":1}"#,
            "written",
            "TypeError",
            "StorageQuotaError",
            "TypeError"
        ]
    );
}

#[test]
fn a_seed_for_a_plugin_without_storage_is_not_handed_over() {
    let bundle = r#"export default { onLoad(host) { console.log(String(host.storage)); } };"#;
    let ran = run(&[
        command(
            "s",
            "test.setStorage",
            json!({ "plugin": "dev.notcho.none", "values": { "a": 1 } }),
        ),
        command(
            "t",
            "test.setStorage",
            json!({ "plugin": "dev.notcho.none" }),
        ),
        load("a", "dev.notcho.none", bundle),
    ]);
    assert_eq!(ran.out[1]["payload"]["code"], "invalid-payload");
    assert_eq!(logged(&ran), ["null"]);
}

#[test]
fn a_chain_of_quiet_zero_ms_timers_runs_before_the_answer() {
    // Five deep: nested deeper, a timeout waits at least 4 ms (spec §13.2).
    let bundle = r#"let host; let left = 5;
const step = () => {
  left -= 1;
  if (left > 0) return setTimeout(step, 0);
  host.render({ revision: 1, slots: { expanded: { type: "Text", props: { value: "late" } } } });
};
export default { onLoad(h) { host = h; setTimeout(step, 0); } };"#;
    let ran = run(&[load("a", "dev.notcho.chain", bundle)]);
    assert_eq!(ran.types(), ["plugin.loaded", "render.frame", "dev.load"]);
}

#[test]
fn a_long_advance_steps_from_deadline_to_deadline() {
    let bundle = r#"export default { onLoad() {
  setInterval(() => console.log("minute"), 60_000);
} };"#;
    let ran = run(&[
        load("a", "dev.notcho.minutes", bundle),
        advance("1", 3_600_000),
    ]);
    assert_eq!(logged(&ran).len(), 60);
    assert_eq!(ran.out.last().unwrap()["id"], "1");
}

#[test]
fn hello_sends_the_first_state_frame_the_notch_idle_on_the_built_in_display() {
    let ran = run_text(&format!("{HELLO}\n"), quickjs);
    assert_eq!(ran.types(), ["hello", "state.frame"]);
    let frame = &ran.out[1]["payload"];
    assert_eq!(frame["state"]["type"], "idle");
    assert_eq!(frame["display"], "built-in");
}

const PAGE: &str = r#"{ expanded: { type: "Text", props: { value: "page" } } }"#;
const COMPACT: &str = r#"{ compactLeading: { type: "Text", props: { value: "l" } }, compactTrailing: { type: "Text", props: { value: "t" } } }"#;

/// A plugin that renders `slots`, then runs `then` in `onLoad`; it logs every mount, unmount,
/// expand and collapse the core sends it (§9.5).
fn staged(slots: &str, then: &str) -> String {
    format!(
        r#"let host;
export default {{
  onLoad(h) {{ host = h; host.render({{ revision: 1, slots: {slots} }}); {then} }},
  mount(slot) {{ console.log(`mount ${{slot}}`); }},
  unmount(slot) {{ console.log(`unmount ${{slot}}`); }},
  onExpand() {{ console.log("expand"); }},
  onCollapse() {{ console.log("collapse"); }},
}};"#
    )
}

/// What `plugin` logged, in order.
fn logs_of(ran: &Ran, plugin: &str) -> Vec<String> {
    ran.of("plugin.log")
        .iter()
        .filter(|m| m["payload"]["plugin"] == plugin)
        .map(|m| m["payload"]["message"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_active_plugin_with_the_highest_priority_owns_the_compact_slots() {
    let ran = run(&[
        load_as(
            "a",
            "dev.notcho.widget",
            "widget",
            "persistent",
            &staged(COMPACT, ""),
        ),
        load_as(
            "b",
            "dev.notcho.media",
            "media",
            "persistent",
            &staged(COMPACT, ""),
        ),
    ]);
    // Media outranks a widget, so the widget's compact slots go. Hooks are dropped while a plugin
    // loads, so once its onLoad finishes it hears the mounts of what it shows.
    assert_eq!(
        logs_of(&ran, "dev.notcho.widget"),
        [
            "mount compactLeading",
            "mount compactTrailing",
            "unmount compactLeading",
            "unmount compactTrailing"
        ]
    );
    assert_eq!(
        logs_of(&ran, "dev.notcho.media"),
        ["mount compactLeading", "mount compactTrailing"]
    );
}

#[test]
fn the_panel_opens_on_the_compact_owners_page_before_a_higher_inactive_one() {
    let ran = run(&[
        load_as(
            "a",
            "dev.notcho.media",
            "media",
            "on-demand",
            &staged(PAGE, ""),
        ),
        load_as(
            "b",
            "dev.notcho.widget",
            "widget",
            "persistent",
            &staged(PAGE, ""),
        ),
        hotkey("1"),
    ]);
    assert_eq!(
        logs_of(&ran, "dev.notcho.widget"),
        [
            "mount compactLeading",
            "mount compactTrailing",
            "unmount compactLeading",
            "unmount compactTrailing",
            "mount expanded",
            "expand"
        ]
    );
    assert!(logs_of(&ran, "dev.notcho.media").is_empty());
}

#[test]
fn the_arrow_keys_turn_the_page() {
    let right = json!({ "v": 1, "id": "2", "type": "host.event", "payload": { "type": "key", "value": { "key": { "type": "right" }, "modifiers": { "control": false, "option": false, "shift": false, "command": false } } } });
    let ran = run(&[
        load("a", "dev.notcho.one", &staged(PAGE, "")),
        load("b", "dev.notcho.two", &staged(PAGE, "")),
        hotkey("1"),
        right,
    ]);
    assert_eq!(
        logs_of(&ran, "dev.notcho.one"),
        ["mount expanded", "expand", "collapse", "unmount expanded"]
    );
    assert_eq!(
        logs_of(&ran, "dev.notcho.two"),
        ["mount expanded", "expand"]
    );
}

#[test]
fn a_plugin_that_sets_itself_active_takes_the_compact_slots() {
    let activate =
        r#"return host.call("notch.setActive", true).then(() => console.log("active"));"#;
    let ran = run(&[
        load_as(
            "a",
            "dev.notcho.widget",
            "widget",
            "persistent",
            &staged(COMPACT, ""),
        ),
        load_as(
            "b",
            "dev.notcho.media",
            "media",
            "on-demand",
            &staged(COMPACT, activate),
        ),
    ]);
    assert_eq!(
        logs_of(&ran, "dev.notcho.widget"),
        [
            "mount compactLeading",
            "mount compactTrailing",
            "unmount compactLeading",
            "unmount compactTrailing"
        ]
    );
    assert_eq!(
        logs_of(&ran, "dev.notcho.media"),
        ["active", "mount compactLeading", "mount compactTrailing"]
    );
}

#[test]
fn a_granted_alert_opens_the_panel_on_its_page() {
    let alert = r#"return host.call("notch.expand", { duration: 1000 }).then((shown) => console.log(`shown ${shown}`));"#;
    let ran = run(&[
        grant("dev.notcho.alarm", &["notch.alert"]),
        load_as(
            "a",
            "dev.notcho.alarm",
            "alert",
            "on-demand",
            &staged(PAGE, alert),
        ),
    ]);
    assert_eq!(states(&ran), ["expanding"]);
    let frame = &ran.of("state.frame")[0]["payload"]["state"];
    assert_eq!(frame["value"]["openedBy"], "alert");
    // Its page opened while it loaded, so it hears onExpand once its onLoad finishes.
    assert_eq!(
        logs_of(&ran, "dev.notcho.alarm"),
        ["shown true", "mount expanded", "expand"]
    );
}

#[test]
fn every_display_the_setting_chooses_gets_a_notch() {
    let external = json!({
        "id": "ext", "bounds": { "x": 1512, "y": 0, "width": 1920, "height": 1080 },
        "scale": 1, "notch": null, "menuBarHeight": 24, "isBuiltin": false,
    });
    let built_in = json!({
        "id": "built-in", "bounds": { "x": 0, "y": 0, "width": 1512, "height": 982 },
        "scale": 2, "notch": { "x": 662, "y": 0, "width": 188, "height": 32 },
        "menuBarHeight": 37, "isBuiltin": true,
    });
    let ran = run(&[
        command("s", "test.setSettings", json!({ "display": "all" })),
        command(
            "d",
            "test.setDisplays",
            json!({ "displays": [built_in, external] }),
        ),
    ]);
    let displays: Vec<_> = ran
        .of("state.frame")
        .iter()
        .map(|f| f["payload"]["display"].clone())
        .collect();
    assert_eq!(displays, ["ext"]);
}

#[test]
fn the_priority_order_setting_picks_the_compact_owner_again() {
    let ran = run(&[
        load_as(
            "a",
            "dev.notcho.one",
            "widget",
            "persistent",
            &staged(COMPACT, ""),
        ),
        load_as(
            "b",
            "dev.notcho.two",
            "widget",
            "persistent",
            &staged(COMPACT, ""),
        ),
        command(
            "s",
            "test.setSettings",
            json!({ "priorityOrder": ["dev.notcho.one"] }),
        ),
    ]);
    // Equals rank the latest started first, until the user's order puts the first back on top.
    assert_eq!(
        logs_of(&ran, "dev.notcho.one"),
        [
            "mount compactLeading",
            "mount compactTrailing",
            "unmount compactLeading",
            "unmount compactTrailing",
            "mount compactLeading",
            "mount compactTrailing"
        ]
    );
    assert_eq!(
        logs_of(&ran, "dev.notcho.two"),
        [
            "mount compactLeading",
            "mount compactTrailing",
            "unmount compactLeading",
            "unmount compactTrailing"
        ]
    );
}

#[test]
fn a_url_a_plugin_opens_is_logged() {
    let ran = run(&[
        grant("dev.notcho.link", &["openUrl"]),
        load_declaring(
            "a",
            "dev.notcho.link",
            &["openUrl"],
            &caller("openUrl", r#""https://example.com/""#),
        ),
        press(Some("p"), 1, "1.1"),
    ]);
    assert_eq!(logged(&ran)[1], "ok");
    assert!(ran.log.contains("https://example.com/"), "{}", ran.log);
}

#[test]
fn an_on_load_still_waiting_when_its_load_settles_fails_later_as_a_plugin_error() {
    let bundle = r#"export default { onLoad() {
  return new Promise((_, reject) => setTimeout(() => reject(new Error("late")), 1000));
} };"#;
    let ran = run(&[load("a", "dev.notcho.slow", bundle), advance("t", 1000)]);
    assert_eq!(ran.of("dev.load").len(), 1);
    let error = ran.of("plugin.error")[0]["payload"]["message"]
        .as_str()
        .unwrap();
    assert!(error.contains("late"), "{error}");
    assert_eq!(ran.out.last().unwrap()["type"], "test.advanceTime");
}

/// What each `test.alert` the session sent carried.
fn alerts(ran: &Ran) -> Vec<Json> {
    ran.of("test.alert")
        .iter()
        .map(|m| m["payload"].clone())
        .collect()
}

#[test]
fn an_alert_a_plugin_asks_for_reaches_the_test_even_when_refused() {
    let ask = r#"return host.call("notch.expand", { duration: 1000 }).catch((e) => console.log(e.name));"#;
    let ran = run(&[load_as(
        "a",
        "dev.notcho.alarm",
        "alert",
        "on-demand",
        &staged(PAGE, ask),
    )]);
    assert_eq!(logs_of(&ran, "dev.notcho.alarm"), ["PermissionDeniedError"]);
    assert_eq!(
        alerts(&ran),
        [json!({ "plugin": "dev.notcho.alarm", "duration": 1000 })]
    );
}

#[test]
fn an_alert_that_waited_out_its_60_s_behind_the_open_panel_was_still_asked_for() {
    let bundle = r#"let host;
export default {
  onLoad(h) { host = h; host.render({ revision: 1, slots: { expanded: { type: "Button", props: { label: "go" }, handlers: { onPress: `${host.generation}.1` } } } }); },
  dispatch() { host.call("notch.expand", {}).then((shown) => console.log(`shown ${shown}`)); return true; },
};"#;
    let ran = run(&[
        grant("dev.notcho.alarm", &["notch.alert"]),
        load_as("a", "dev.notcho.alarm", "alert", "on-demand", bundle),
        hotkey("1"),
        press(Some("p"), 1, "1.1"),
        advance("t", 60_000),
    ]);
    assert_eq!(logs_of(&ran, "dev.notcho.alarm"), ["shown false"]);
    assert_eq!(
        alerts(&ran),
        [json!({ "plugin": "dev.notcho.alarm", "duration": null })]
    );
}

#[test]
fn state_frames_name_the_plugins_the_notch_shows() {
    let ran = run(&[
        load_as(
            "a",
            "dev.notcho.widget",
            "widget",
            "persistent",
            &staged(COMPACT, ""),
        ),
        load("b", "dev.notcho.page", &staged(PAGE, "")),
        hotkey("1"),
    ]);
    let visible: Vec<_> = ran
        .of("state.frame")
        .iter()
        .map(|f| f["payload"]["visible"].clone())
        .collect();
    assert_eq!(
        visible,
        [
            json!({ "compact": "dev.notcho.widget", "page": null, "pages": [] }),
            // The compact owner has no page, so the panel opens on the first, the only one.
            json!({ "compact": null, "page": "dev.notcho.page", "pages": ["dev.notcho.page"] }),
        ]
    );
}
