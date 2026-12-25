//! What a tab sends (T-1101, spec §14.2): `hello` is answered, host events go to the core, and bad
//! messages get an `error`, closing the connection when the protocol says so.

use std::sync::{Arc, Mutex};

use notcho_core::log::{CapturingLogger, Level};
use notcho_core::services::settings::Setting;
use notcho_core::state::DisplayChoice;
use notcho_devserver::inbound::{Answer, Inbound};
use notcho_protocol::bridge::Platform;
use notcho_protocol::event::HostEvent;
use notcho_protocol::geometry::DisplayId;
use notcho_protocol::permission::Permission;
use notcho_protocol::wire::{DevReload, PermissionSet, StorageSet};
use serde_json::{Value as Json, json};

fn inbound() -> (Inbound, Arc<Mutex<Vec<HostEvent>>>, Arc<CapturingLogger>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::new(CapturingLogger::new(Level::Debug));
    let sink = Arc::clone(&events);
    let inbound = Inbound::new(
        Arc::new(move |event| sink.lock().unwrap().push(event)),
        log.clone(),
    );
    (inbound, events, log)
}

fn json_of(text: &str) -> Json {
    serde_json::from_str(text).unwrap()
}

fn reply(answer: Answer) -> Json {
    match answer {
        Answer::Reply(text) => json_of(&text),
        other => panic!("expected a reply, got {other:?}"),
    }
}

fn closing(answer: Answer) -> Json {
    match answer {
        Answer::Close(text) => json_of(&text),
        other => panic!("expected a close, got {other:?}"),
    }
}

#[test]
fn hello_is_answered_with_our_versions() {
    let (inbound, ..) = inbound();
    let answer = inbound.receive(r#"{"v":1,"id":"h","type":"hello","payload":{"versions":[1,2]}}"#);
    assert_eq!(
        reply(answer),
        json!({ "v": 1, "id": "h", "type": "hello", "payload": { "versions": [1] } })
    );
}

#[test]
fn a_version_mismatch_closes_the_connection() {
    let (inbound, ..) = inbound();
    let answer = inbound.receive(r#"{"v":1,"type":"hello","payload":{"versions":[2]}}"#);
    assert_eq!(closing(answer)["payload"]["code"], "no-common-version");
}

#[test]
fn host_events_go_to_the_core() {
    let (inbound, events, _) = inbound();
    let answer =
        inbound.receive(r#"{"v":1,"type":"host.event","payload":{"type":"focus","value":true}}"#);
    assert_eq!(answer, Answer::None);
    assert_eq!(*events.lock().unwrap(), vec![HostEvent::Focus(true)]);
}

#[test]
fn a_host_event_from_a_newer_host_is_ignored() {
    let (inbound, events, _) = inbound();
    let answer = inbound.receive(r#"{"v":1,"type":"host.event","payload":{"type":"teleport"}}"#);
    assert_eq!(answer, Answer::None);
    assert!(events.lock().unwrap().is_empty());
}

#[test]
fn a_bad_host_event_is_an_error_and_the_connection_stays() {
    let (inbound, events, _) = inbound();
    let answer =
        inbound.receive(r#"{"v":1,"type":"host.event","payload":{"type":"focus","value":"yes"}}"#);
    assert_eq!(reply(answer)["payload"]["code"], "invalid-payload");
    let bad_hello = inbound.receive(r#"{"v":1,"id":"h","type":"hello","payload":{}}"#);
    let error = reply(bad_hello);
    assert_eq!(error["payload"]["code"], "invalid-payload");
    assert_eq!(error["payload"]["requestId"], "h");
    assert!(events.lock().unwrap().is_empty());
}

#[test]
fn malformed_json_closes_the_connection() {
    let (inbound, ..) = inbound();
    assert_eq!(
        closing(inbound.receive("nope"))["payload"]["code"],
        "malformed"
    );
}

#[test]
fn other_envelope_errors_keep_it_open() {
    let (inbound, ..) = inbound();
    let answer = inbound.receive(r#"{"v":9,"type":"hello","payload":{}}"#);
    assert_eq!(reply(answer)["payload"]["code"], "unsupported-version");
}

#[test]
fn unknown_and_unserved_messages_are_logged_and_ignored() {
    let (inbound, events, log) = inbound();
    assert_eq!(
        inbound.receive(r#"{"v":1,"type":"party","payload":null}"#),
        Answer::None
    );
    assert_eq!(
        inbound.receive(r#"{"v":1,"type":"render.frame","payload":null}"#),
        Answer::None
    );
    // `cancel` names another request, so it is never answered.
    assert_eq!(
        inbound.receive(r#"{"v":1,"id":"0","type":"cancel","payload":null}"#),
        Answer::None
    );
    // A request it doesn't know or doesn't serve is answered, so the sender doesn't wait for its
    // timeout, and the connection stays open.
    let answer = reply(inbound.receive(r#"{"v":1,"id":"1","type":"test.grant","payload":null}"#));
    assert_eq!(answer["payload"]["code"], "unserved-type");
    assert_eq!(answer["payload"]["requestId"], "1");
    let answer = reply(inbound.receive(r#"{"v":1,"id":"2","type":"party","payload":null}"#));
    assert_eq!(answer["payload"]["code"], "unknown-type");
    assert_eq!(answer["payload"]["requestId"], "2");
    assert!(events.lock().unwrap().is_empty());
    let messages: Vec<_> = log.records().into_iter().map(|r| r.message).collect();
    assert_eq!(
        messages,
        [
            "ignored a `party` message: unknown type",
            "ignored a `render.frame` message: the simulator doesn't take it",
            "ignored a `cancel` message: the simulator doesn't take it",
            "ignored a `test.grant` message: the simulator doesn't take it",
        ]
    );
}

#[test]
fn a_binary_message_is_malformed() {
    let (inbound, ..) = inbound();
    let error = closing(inbound.receive_binary());
    assert_eq!(error["payload"]["code"], "malformed");
    assert_eq!(
        error["payload"]["message"],
        "malformed message: a binary message"
    );
}

#[test]
fn a_setting_goes_to_the_core_as_the_settings_file_spells_it() {
    let (inbound, ..) = inbound();
    let settings = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&settings);
    let inbound =
        inbound.with_settings(Arc::new(move |setting| sink.lock().unwrap().push(setting)));
    for value in [json!("all"), json!({ "id": "display-2" })] {
        let text = json!({ "v": 1, "type": "settings.set", "payload": { "key": "display", "value": value } });
        assert_eq!(inbound.receive(&text.to_string()), Answer::None);
    }
    assert_eq!(
        *settings.lock().unwrap(),
        [
            Setting::Display(DisplayChoice::All),
            Setting::Display(DisplayChoice::Id(DisplayId::new("display-2").unwrap()))
        ]
    );
}

#[test]
fn a_setting_that_doesnt_parse_is_an_invalid_payload() {
    let (inbound, ..) = inbound();
    let inbound = inbound.with_settings(Arc::new(|_| panic!("nothing is set")));
    for payload in [
        json!({ "key": "display", "value": 3 }),
        json!({ "key": "display" }),
    ] {
        let text = json!({ "v": 1, "id": "s", "type": "settings.set", "payload": payload });
        let error = reply(inbound.receive(&text.to_string()));
        assert_eq!(error["payload"]["code"], "invalid-payload");
        assert_eq!(error["payload"]["requestId"], "s");
    }
}

#[test]
fn without_settings_a_setting_is_not_served() {
    let (inbound, _, log) = inbound();
    let text = json!({ "v": 1, "id": "s", "type": "settings.set", "payload": { "key": "display", "value": "all" } });
    assert_eq!(
        reply(inbound.receive(&text.to_string()))["payload"]["code"],
        "unserved-type"
    );
    let quiet = json!({ "v": 1, "type": "settings.set", "payload": {} });
    assert_eq!(inbound.receive(&quiet.to_string()), Answer::None);
    assert!(
        log.records()
            .iter()
            .any(|r| r.message.contains("`settings.set`"))
    );
}

// ---- permission toggles (T-1106a) ----------------------------------------------------------------

#[test]
fn a_permission_toggle_goes_to_the_grants() {
    let (inbound, ..) = inbound();
    let sets = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&sets);
    let inbound = inbound.with_grants(Arc::new(move |set| sink.lock().unwrap().push(set)));
    let text = json!({ "v": 1, "type": "permission.set",
        "payload": { "plugin": "com.example.a", "granted": ["network"] } });
    assert_eq!(inbound.receive(&text.to_string()), Answer::None);
    let set = PermissionSet {
        plugin: "com.example.a".into(),
        granted: vec![Permission::Network],
    };
    assert_eq!(*sets.lock().unwrap(), [set]);

    let bad = json!({ "v": 1, "id": "p", "type": "permission.set",
        "payload": { "plugin": "com.example.a", "granted": ["teleport"] } });
    let error = reply(inbound.receive(&bad.to_string()));
    assert_eq!(error["payload"]["code"], "invalid-payload");
    assert_eq!(sets.lock().unwrap().len(), 1);
}

#[test]
fn without_grants_a_permission_toggle_is_not_served() {
    let (inbound, ..) = inbound();
    let text = json!({ "v": 1, "id": "p", "type": "permission.set",
        "payload": { "plugin": "com.example.a", "granted": [] } });
    assert_eq!(
        reply(inbound.receive(&text.to_string()))["payload"]["code"],
        "unserved-type"
    );
}

// ---- storage editor (T-1106a) --------------------------------------------------------------------

#[test]
fn a_storage_edit_goes_to_the_storage_closure() {
    let (inbound, ..) = inbound();
    let edits = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&edits);
    let inbound = inbound.with_storage(Arc::new(move |edit| sink.lock().unwrap().push(edit)));
    let text = json!({ "v": 1, "type": "storage.set",
        "payload": { "plugin": "com.example.a", "key": "count", "value": "{" } });
    assert_eq!(inbound.receive(&text.to_string()), Answer::None);
    let edit = StorageSet {
        plugin: "com.example.a".into(),
        key: "count".into(),
        value: Some("{".into()),
    };
    assert_eq!(*edits.lock().unwrap(), [edit]);

    let bad = json!({ "v": 1, "id": "s", "type": "storage.set",
        "payload": { "plugin": "com.example.a" } });
    let error = reply(inbound.receive(&bad.to_string()));
    assert_eq!(error["payload"]["code"], "invalid-payload");
    assert_eq!(edits.lock().unwrap().len(), 1);
}

#[test]
fn without_storage_a_storage_edit_is_not_served() {
    let (inbound, ..) = inbound();
    let text = json!({ "v": 1, "id": "s", "type": "storage.set",
        "payload": { "plugin": "com.example.a", "key": "count" } });
    assert_eq!(
        reply(inbound.receive(&text.to_string()))["payload"]["code"],
        "unserved-type"
    );
}

// ---- emulated OS (T-1221) ------------------------------------------------------------------------

#[test]
fn a_platform_choice_goes_to_the_platforms_closure_and_an_environment_is_refused() {
    let (inbound, ..) = inbound();
    let chosen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&chosen);
    let inbound = inbound.with_platforms(Arc::new(move |p| sink.lock().unwrap().push(p)));
    let text = json!({ "v": 1, "type": "platform.set", "payload": { "platform": "linux" } });
    assert_eq!(inbound.receive(&text.to_string()), Answer::None);
    assert_eq!(*chosen.lock().unwrap(), [Platform::Linux]);

    let bad = json!({ "v": 1, "id": "p", "type": "platform.set",
        "payload": { "platform": "simulator" } });
    let error = reply(inbound.receive(&bad.to_string()));
    assert_eq!(error["payload"]["code"], "invalid-payload");
    assert_eq!(chosen.lock().unwrap().len(), 1);
}

#[test]
fn without_platforms_a_platform_choice_is_not_served() {
    let (inbound, ..) = inbound();
    let text = json!({ "v": 1, "id": "p", "type": "platform.set",
        "payload": { "platform": "linux" } });
    assert_eq!(
        reply(inbound.receive(&text.to_string()))["payload"]["code"],
        "unserved-type"
    );
}

// ---- hot reload and hot restart (T-1225) ---------------------------------------------------------

#[test]
fn hot_reload_and_restart_go_to_the_reloads_closure_and_a_bad_payload_is_refused() {
    let (inbound, ..) = inbound();
    let pressed = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&pressed);
    let inbound = inbound.with_reloads(Arc::new(move |r| sink.lock().unwrap().push(r)));
    for payload in [json!({}), json!({ "restart": true })] {
        let text = json!({ "v": 1, "type": "dev.reload", "payload": payload });
        assert_eq!(inbound.receive(&text.to_string()), Answer::None);
    }
    assert_eq!(
        *pressed.lock().unwrap(),
        [DevReload { restart: false }, DevReload { restart: true }]
    );
    let bad = json!({ "v": 1, "id": "r", "type": "dev.reload", "payload": { "restart": 1 } });
    let error = reply(inbound.receive(&bad.to_string()));
    assert_eq!(error["payload"]["code"], "invalid-payload");
    assert_eq!(pressed.lock().unwrap().len(), 2);
}

#[test]
fn without_reloads_a_reload_is_not_served() {
    let (inbound, ..) = inbound();
    let text = json!({ "v": 1, "id": "r", "type": "dev.reload", "payload": {} });
    assert_eq!(
        reply(inbound.receive(&text.to_string()))["payload"]["code"],
        "unserved-type"
    );
}
