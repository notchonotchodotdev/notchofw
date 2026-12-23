//! The browser tab the core draws into (T-1101): frames go to the latest tab as §14.2 envelopes,
//! and a second tab takes over from the first.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use notcho_core::host::{
    ClipboardPort, HostNotice, Notifier, PermissionPrompter, Presenter, Severity, Url, UrlOpener,
};
use notcho_core::log::{CapturingLogger, Level};
use notcho_devserver::inbound::Inbound;
use notcho_devserver::link::{Link, Peer};
use notcho_protocol::bridge::NotchAppearance;
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{Animation, RenderFrame, Seq, StateFrame};
use notcho_protocol::geometry::{DisplayId, Rect};
use notcho_protocol::permission::{Permission, PermissionRequest};
use notcho_protocol::state::NotchState;
use serde_json::{Value as Json, json};

/// A tab: what it was sent, and whether it was told to close.
#[derive(Clone, Default)]
struct Tab(Arc<Mutex<(Vec<Json>, Option<String>)>>);

impl Tab {
    fn sent(&self) -> Vec<Json> {
        self.0.lock().unwrap().0.clone()
    }
    fn closed(&self) -> Option<String> {
        self.0.lock().unwrap().1.clone()
    }
}

impl Peer for Tab {
    fn send(&self, text: String) {
        self.0
            .lock()
            .unwrap()
            .0
            .push(serde_json::from_str(&text).unwrap());
    }
    fn close(&self, reason: &str) {
        self.0.lock().unwrap().1 = Some(reason.to_owned());
    }
}

fn render(seq: u64) -> RenderFrame {
    RenderFrame {
        seq: Seq::new(seq),
        plugin: "dev.notcho.demo".into(),
        revision: 3,
        slots: BTreeMap::new(),
    }
}

#[test]
fn frames_with_no_tab_open_go_nowhere() {
    Link::default().render(render(1));
}

#[test]
fn frames_go_to_the_tab_as_envelopes() {
    let link = Link::default();
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    link.render(render(1));
    link.apply_state(StateFrame {
        seq: Seq::new(2),
        state: NotchState::Idle,
        display: DisplayId::new("built-in").unwrap(),
        frame: Rect::new(10.0, 0.0, 200.0, 32.0).unwrap(),
        animation: Animation::None,
        appearance: NotchAppearance::default(),
        visible: Default::default(),
    });
    let sent = tab.sent();
    assert_eq!(
        sent[0],
        json!({ "v": 1, "type": "render.frame", "payload": { "seq": 1, "plugin": "dev.notcho.demo", "revision": 3, "slots": {} } })
    );
    assert_eq!(sent[1]["type"], "state.frame");
    assert_eq!(sent[1]["payload"]["seq"], 2);
    assert_eq!(sent[1]["payload"]["display"], "built-in");
}

#[test]
fn a_second_tab_takes_over() {
    let link = Link::default();
    let (first, second) = (Tab::default(), Tab::default());
    let first_ticket = link.attach(Box::new(first.clone()));
    link.attach(Box::new(second.clone()));
    assert_eq!(first.closed().as_deref(), Some("another tab took over"));
    link.render(render(1));
    assert!(first.sent().is_empty());
    assert_eq!(second.sent().len(), 1);
    // The first tab going away afterwards doesn't cut off the second.
    link.detach(first_ticket);
    link.render(render(2));
    assert_eq!(second.sent().len(), 2);
    assert_eq!(second.closed(), None);
}

#[test]
fn a_tab_that_leaves_stops_getting_frames() {
    let link = Link::default();
    let tab = Tab::default();
    let ticket = link.attach(Box::new(tab.clone()));
    link.detach(ticket);
    link.render(render(1));
    assert!(tab.sent().is_empty());
    assert_eq!(tab.closed(), None);
}

// ---- host ports beyond the presenter (T-1111) --------------------------------------------------

fn request(id: u64) -> PermissionRequest {
    PermissionRequest {
        id: RequestId(id),
        plugin: "com.example.a".into(),
        name: "A".into(),
        author: None,
        version: "1.0.0".into(),
        permissions: vec![Permission::Network],
        replaces: None,
        preselected: Vec::new(),
    }
}

fn types(tab: &Tab) -> Vec<(String, Json)> {
    tab.sent()
        .into_iter()
        .map(|m| (m["type"].as_str().unwrap().to_owned(), m["payload"].clone()))
        .collect()
}

#[test]
fn host_port_calls_go_to_the_tab_as_envelopes() {
    let link = Link::default();
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    link.read_text(RequestId(1));
    link.write_text("copied".into());
    link.open(Url::parse("https://example.com/").unwrap());
    link.prompt(request(2));
    link.dismiss(RequestId(2));
    link.notify(HostNotice {
        severity: Severity::Info,
        plugin: None,
        message: "installed".into(),
    });
    let expected = [
        ("clipboard.read", json!({ "requestId": 1 })),
        ("clipboard.write", json!({ "text": "copied" })),
        ("url.open", json!({ "url": "https://example.com/" })),
        (
            "permission.prompt",
            serde_json::to_value(request(2)).unwrap(),
        ),
        ("permission.dismiss", json!({ "requestId": 2 })),
        (
            "host.notice",
            json!({ "severity": "info", "message": "installed" }),
        ),
    ]
    .map(|(t, p)| (t.to_owned(), p));
    assert_eq!(types(&tab), expected);
    assert_eq!(tab.sent()[0]["v"], 1);
}

#[test]
fn a_prompt_with_no_tab_open_waits_for_the_next_tab() {
    let link = Link::default();
    link.prompt(request(1));
    link.prompt(request(2));
    link.dismiss(RequestId(2));
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    let prompts: Vec<_> = types(&tab)
        .into_iter()
        .map(|(t, p)| (t, p["id"].clone()))
        .collect();
    assert_eq!(prompts, [("permission.prompt".to_owned(), json!(1))]);
}

#[test]
fn a_tab_taking_over_gets_the_prompts_still_open() {
    let link = Link::default();
    let first = Tab::default();
    link.attach(Box::new(first.clone()));
    link.prompt(request(1));
    link.prompt(request(2));
    // The first tab answers prompt 1: the decision passes through the inbound side.
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let link = Arc::new(link);
    let inbound = Inbound::new(
        Arc::new(move |event| sink.lock().unwrap().push(event)),
        Arc::new(CapturingLogger::new(Level::Debug)),
    )
    .observing(Arc::clone(&link));
    let decision = json!({ "v": 1, "type": "host.event", "payload": {
        "type": "permissionDecision", "value": { "requestId": 1, "granted": ["network"] } } });
    inbound.receive(&decision.to_string());
    assert_eq!(events.lock().unwrap().len(), 1, "the core still gets it");
    let second = Tab::default();
    link.attach(Box::new(second.clone()));
    let prompts: Vec<_> = types(&second)
        .into_iter()
        .map(|(t, p)| (t, p["id"].clone()))
        .collect();
    assert_eq!(prompts, [("permission.prompt".to_owned(), json!(2))]);
}
