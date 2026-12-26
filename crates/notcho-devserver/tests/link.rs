//! The browser tab the core draws into (T-1101): frames go to the latest tab as §14.2 envelopes,
//! and a second tab takes over from the first.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use notcho_core::host::{
    ClipboardPort, HostNotice, Notifier, PermissionPrompter, Presenter, Severity, Url, UrlOpener,
};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::network::Image;
use notcho_devserver::inbound::Inbound;
use notcho_devserver::link::{Link, MAX_OFFERED_PER_PLUGIN, Peer};
use notcho_protocol::bridge::NotchAppearance;
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{Animation, RenderFrame, Seq, StateFrame};
use notcho_protocol::geometry::{DisplayId, Rect};
use notcho_protocol::permission::{Permission, PermissionRequest};
use notcho_protocol::state::NotchState;
use notcho_protocol::tree::{self, Mode, Slot};
use notcho_protocol::wire::{
    Arbitration, CompactOwnership, LogLevel, NetworkExchange, PluginArbitration, PluginLoaded,
    PluginLog, PluginPermissions, PluginStorage, PluginUnloaded,
};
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

#[test]
fn plugin_loads_logs_and_unloads_go_to_the_tab_as_envelopes() {
    let link = Link::default();
    // With no tab open they go nowhere.
    link.plugin_unloaded(PluginUnloaded {
        plugin: "gone".into(),
    });
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    link.plugin_loaded(PluginLoaded {
        plugin: "dev.notcho.demo".into(),
        version: "1.2.0".into(),
    });
    link.plugin_log(PluginLog {
        plugin: "dev.notcho.demo".into(),
        level: LogLevel::Warn,
        message: "careful".into(),
    });
    link.plugin_unloaded(PluginUnloaded {
        plugin: "dev.notcho.demo".into(),
    });
    assert_eq!(
        tab.sent(),
        [
            json!({ "v": 1, "type": "plugin.loaded", "payload": { "plugin": "dev.notcho.demo", "version": "1.2.0" } }),
            json!({ "v": 1, "type": "plugin.log", "payload": { "plugin": "dev.notcho.demo", "level": "warn", "message": "careful" } }),
            json!({ "v": 1, "type": "plugin.unloaded", "payload": { "plugin": "dev.notcho.demo" } }),
        ]
    );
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
        signer: None,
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
    link.prompt(request(3));
    // The first tab answers prompt 1 and declines 3: both pass through the inbound side.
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
    let declined = json!({ "v": 1, "type": "host.event", "payload": {
        "type": "permissionCancelled", "value": { "requestId": 3 } } });
    inbound.receive(&declined.to_string());
    assert_eq!(events.lock().unwrap().len(), 2, "the core still gets them");
    let second = Tab::default();
    link.attach(Box::new(second.clone()));
    let prompts: Vec<_> = types(&second)
        .into_iter()
        .map(|(t, p)| (t, p["id"].clone()))
        .collect();
    assert_eq!(prompts, [("permission.prompt".to_owned(), json!(2))]);
}

fn notice(severity: Severity, plugin: Option<&str>, message: &str) -> HostNotice {
    HostNotice {
        severity,
        plugin: plugin.map(Into::into),
        message: message.into(),
    }
}

#[test]
fn a_tab_that_connects_later_gets_each_plugins_latest_error_until_it_loads_again() {
    let link = Link::default();
    link.notify(notice(Severity::Error, Some("a"), "a didn't build"));
    link.notify(notice(Severity::Error, Some("a"), "a didn't build again"));
    link.notify(notice(Severity::Error, Some("b"), "b crashed"));
    link.notify(notice(Severity::Warning, Some("c"), "slow"));
    link.notify(notice(Severity::Error, None, "bad package"));
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    let messages: Vec<_> = types(&tab)
        .into_iter()
        .map(|(t, p)| (t, p["message"].clone()))
        .collect();
    let expected = [
        ("host.notice".to_owned(), json!("a didn't build again")),
        ("host.notice".to_owned(), json!("b crashed")),
    ];
    assert_eq!(messages, expected);
    link.plugin_loaded(PluginLoaded {
        plugin: "a".into(),
        version: "1.0.1".into(),
    });
    let later = Tab::default();
    link.attach(Box::new(later.clone()));
    let messages: Vec<_> = types(&later)
        .into_iter()
        .map(|(t, p)| (t, p["message"].clone()))
        .collect();
    let expected = [
        ("plugin.loaded".to_owned(), Json::Null),
        ("host.notice".to_owned(), json!("b crashed")),
    ];
    assert_eq!(messages, expected);
}

// ---- image pixels (T-1112) ---------------------------------------------------------------------

fn pixels(width: u32, height: u32, rgba: [u8; 4]) -> Image {
    let bytes: Vec<u8> = rgba.repeat((width * height) as usize);
    Image {
        width,
        height,
        rgba: bytes.into(),
    }
}

#[test]
fn an_image_s_pixels_are_offered_at_a_url_with_the_token() {
    let link = Link::new("t0ken");
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    link.image(
        "com.example.a",
        "https://example.com/a.png",
        &pixels(2, 1, [255, 0, 0, 128]),
    );
    let [(kind, ready)] = types(&tab).try_into().unwrap();
    assert_eq!(kind, "image.ready");
    assert_eq!(
        ready,
        json!({ "plugin": "com.example.a", "src": "https://example.com/a.png",
                "width": 2, "height": 1, "url": "/images/1.png?token=t0ken" })
    );
    let png = link.png(1).unwrap();
    let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .unwrap()
        .into_rgba8();
    assert_eq!((decoded.width(), decoded.height()), (2, 1));
    assert_eq!(decoded.into_raw(), [255, 0, 0, 128, 255, 0, 0, 128]);
}

#[test]
fn a_new_image_for_the_same_source_replaces_the_old_one() {
    let link = Link::new("t");
    link.image("p", "a.png", &pixels(1, 1, [0; 4]));
    link.image("q", "a.png", &pixels(1, 1, [0; 4]));
    link.image("p", "a.png", &pixels(1, 1, [9; 4]));
    assert!(link.png(1).is_none(), "replaced");
    assert!(link.png(2).is_some(), "another plugin's");
    assert!(link.png(3).is_some());
    assert!(link.png(4).is_none(), "never offered");
}

#[test]
fn only_a_plugins_newest_32_images_are_kept() {
    let link = Link::new("t");
    for minute in 1..=40 {
        link.image("p", &format!("a.png?t={minute}"), &pixels(1, 1, [0; 4]));
    }
    link.image("q", "a.png", &pixels(1, 1, [0; 4]));
    assert_eq!(MAX_OFFERED_PER_PLUGIN, 32);
    assert!((1..=8).all(|n| link.png(n).is_none()), "the oldest went");
    assert!((9..=41).all(|n| link.png(n).is_some()));
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    assert_eq!(types(&tab).len(), 33);
}

#[test]
fn an_image_with_no_tab_open_reaches_the_next_tab() {
    let link = Link::new("t");
    link.image("p", "a.png", &pixels(1, 1, [0; 4]));
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    let kinds: Vec<_> = types(&tab).into_iter().map(|(k, _)| k).collect();
    assert_eq!(kinds, ["image.ready"]);
}

#[test]
fn pixels_that_don_t_fill_their_size_and_empty_images_are_not_offered() {
    let link = Link::new("t");
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    let short = Image {
        width: 2,
        height: 2,
        rgba: vec![0; 4].into(),
    };
    link.image("p", "a.png", &short);
    let long = Image {
        width: 1,
        height: 1,
        rgba: vec![0; 8].into(),
    };
    link.image("p", "a.png", &long);
    let empty = Image {
        width: 0,
        height: 0,
        rgba: Vec::new().into(),
    };
    link.image("p", "a.png", &empty);
    assert!(tab.sent().is_empty());
    assert!(link.png(1).is_none());
}

#[test]
fn the_presenter_port_offers_the_cores_images() {
    let link = Link::new("t");
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    let presenter: &dyn Presenter = &link;
    presenter.image(
        "p".to_owned(),
        "https://example.com/a.png".to_owned(),
        pixels(1, 1, [0; 4]),
    );
    let [(kind, ready)] = types(&tab).try_into().unwrap();
    assert_eq!(kind, "image.ready");
    assert_eq!(ready["src"], "https://example.com/a.png");
    assert!(link.png(1).is_some());
}

#[test]
fn a_plugins_forgotten_images_are_no_longer_offered() {
    let link = Link::new("t");
    link.image("p", "a.png", &pixels(1, 1, [0; 4]));
    link.image("q", "a.png", &pixels(1, 1, [0; 4]));
    link.image("p", "b.png", &pixels(1, 1, [0; 4]));
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    let presenter: &dyn Presenter = &link;
    presenter.forget_images("p".to_owned());
    assert!(link.png(1).is_none());
    assert!(link.png(2).is_some(), "another plugin's stay");
    assert!(link.png(3).is_none());
    assert_eq!(
        types(&tab).len(),
        3,
        "the tab drops them on plugin.unloaded"
    );
    let later = Tab::default();
    link.attach(Box::new(later.clone()));
    let srcs: Vec<_> = types(&later)
        .into_iter()
        .map(|(_, p)| p["plugin"].clone())
        .collect();
    assert_eq!(srcs, [json!("q")]);
}

// ---- the current picture for a tab that attaches (T-1114) ----------------------------------------

fn state(seq: u64, display: &str) -> StateFrame {
    StateFrame {
        seq: Seq::new(seq),
        state: NotchState::Idle,
        display: DisplayId::new(display).unwrap(),
        frame: Rect::new(10.0, 0.0, 200.0, 32.0).unwrap(),
        animation: Animation::None,
        appearance: NotchAppearance::default(),
        visible: Default::default(),
    }
}

/// `frame` drawing `value` as a `Text` in each slot given one, and nothing in the others.
fn slots(frame: RenderFrame, slots: &[(Slot, Option<&str>)]) -> RenderFrame {
    let node = |slot, value: &str| {
        let json = format!(r#"{{ "type": "Text", "props": {{ "value": "{value}" }} }}"#);
        tree::validate(slot, &json, Mode::Production).unwrap().root
    };
    let slots = slots
        .iter()
        .map(|&(slot, value)| (slot, value.and_then(|v| node(slot, v))));
    RenderFrame {
        slots: slots.collect(),
        ..frame
    }
}

fn of(plugin: &str, frame: RenderFrame) -> RenderFrame {
    RenderFrame {
        plugin: plugin.into(),
        ..frame
    }
}

/// What a tab that attaches now is sent, as (type, seq, display or plugin, slots).
fn picture(link: &Link) -> Vec<(String, Json, Json, Json)> {
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    tab.sent()
        .into_iter()
        .map(|m| {
            let p = &m["payload"];
            let who = if p["display"].is_null() {
                p["plugin"].clone()
            } else {
                p["display"].clone()
            };
            (
                m["type"].as_str().unwrap().to_owned(),
                p["seq"].clone(),
                who,
                p["slots"].clone(),
            )
        })
        .collect()
}

#[test]
fn a_tab_that_attaches_gets_each_displays_latest_state_and_each_plugins_folded_trees() {
    let link = Link::default();
    assert!(picture(&link).is_empty(), "nothing before a frame");
    link.apply_state(state(1, "A"));
    link.apply_state(state(2, "B"));
    link.apply_state(state(3, "A"));
    let (leading, expanded) = (Slot::CompactLeading, Slot::Expanded);
    link.render(slots(render(4), &[(leading, Some("hi")), (expanded, None)]));
    link.render(slots(render(5), &[(expanded, Some("hi"))]));
    link.render(of("q", slots(render(6), &[(leading, None)])));
    let props = json!({ "value": "hi", "style": "body", "weight": "regular", "tabularDigits": false, "accessibilityHidden": false });
    let text = json!({ "type": "Text", "props": props });
    assert_eq!(
        picture(&link),
        [
            ("state.frame".to_owned(), json!(3), json!("A"), Json::Null),
            ("state.frame".to_owned(), json!(2), json!("B"), Json::Null),
            (
                "render.frame".to_owned(),
                json!(5),
                json!("dev.notcho.demo"),
                json!({ "compactLeading": text, "expanded": text }),
            ),
            (
                "render.frame".to_owned(),
                json!(6),
                json!("q"),
                json!({ "compactLeading": null })
            ),
        ]
    );
}

#[test]
fn a_plugin_unloaded_or_loaded_again_since_starts_from_its_new_frames() {
    let link = Link::default();
    link.render(render(1));
    link.render(of("q", render(2)));
    link.plugin_unloaded(PluginUnloaded { plugin: "q".into() });
    let plugins: Vec<_> = picture(&link)
        .into_iter()
        .map(|(_, _, who, _)| who)
        .collect();
    assert_eq!(plugins, [json!("dev.notcho.demo")]);

    link.render(slots(render(3), &[(Slot::Expanded, Some("old"))]));
    link.plugin_loaded(PluginLoaded {
        plugin: "dev.notcho.demo".into(),
        version: "2.0.0".into(),
    });
    let kinds = |picture: Vec<(String, Json, Json, Json)>| -> Vec<String> {
        picture.into_iter().map(|(kind, ..)| kind).collect()
    };
    assert_eq!(
        kinds(picture(&link)),
        ["plugin.loaded"],
        "a new start drops the old trees"
    );
    link.render(slots(render(4), &[(Slot::CompactLeading, None)]));
    assert_eq!(picture(&link)[1].3, json!({ "compactLeading": null }));
}

// ---- a late tab's picture follows the tab's displays (NOT-454) ---------------------------------

/// The link seeing what tabs send, as the devserver wires it.
fn observed(link: &Arc<Link>) -> Inbound {
    let logger = Arc::new(CapturingLogger::new(Level::Debug));
    Inbound::new(Arc::new(|_| {}), logger).observing(Arc::clone(link))
}

fn displays_changed(ids: &[&str]) -> String {
    let display = |id: &&str| {
        json!({
            "id": id, "bounds": { "x": 0, "y": 0, "width": 1512, "height": 982 },
            "scale": 2, "notch": null, "menuBarHeight": 37, "isBuiltin": false,
        })
    };
    let displays: Vec<_> = ids.iter().map(display).collect();
    json!({ "v": 1, "type": "host.event",
        "payload": { "type": "displaysChanged", "value": displays } })
    .to_string()
}

fn displays_in(picture: &[(String, Json, Json, Json)]) -> Vec<Json> {
    picture
        .iter()
        .filter(|(kind, ..)| kind == "state.frame")
        .map(|(_, _, who, _)| who.clone())
        .collect()
}

#[test]
fn a_late_tab_gets_no_state_of_a_display_the_tab_s_displays_replaced() {
    let link = Arc::new(Link::default());
    link.apply_state(state(1, "built-in"));
    link.apply_state(state(2, "kept"));
    observed(&link).receive(&displays_changed(&["kept", "new"]));
    // The core's hidden frame for the display that went comes after the tab's change.
    link.apply_state(state(3, "built-in"));
    link.apply_state(state(4, "new"));
    assert_eq!(displays_in(&picture(&link)), [json!("kept"), json!("new")]);

    observed(&link).receive(&displays_changed(&["built-in"]));
    link.apply_state(state(5, "built-in"));
    assert_eq!(displays_in(&picture(&link)), [json!("built-in")]);
}

#[test]
fn a_display_s_frame_still_goes_to_the_tab_after_it_went() {
    let link = Arc::new(Link::default());
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    observed(&link).receive(&displays_changed(&["new"]));
    link.apply_state(state(1, "built-in"));
    assert_eq!(types(&tab).len(), 1, "the open tab hides the notch it drew");
}

#[test]
fn a_late_tab_hears_which_plugins_run_before_their_trees() {
    let link = Link::default();
    let loaded = |plugin: &str| PluginLoaded {
        plugin: plugin.into(),
        version: "1.0.0".into(),
    };
    link.plugin_loaded(loaded("dev.notcho.demo"));
    link.plugin_loaded(loaded("q"));
    link.render(render(1));
    link.plugin_unloaded(PluginUnloaded { plugin: "q".into() });
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    let sent: Vec<_> = types(&tab)
        .into_iter()
        .map(|(kind, p)| (kind, p["plugin"].clone(), p["version"].clone()))
        .collect();
    assert_eq!(
        sent,
        [
            (
                "plugin.loaded".to_owned(),
                json!("dev.notcho.demo"),
                json!("1.0.0")
            ),
            (
                "render.frame".to_owned(),
                json!("dev.notcho.demo"),
                Json::Null
            ),
        ]
    );
}

// ---- permission toggles (T-1106a) ----------------------------------------------------------------

fn permissions(plugin: &str, granted: &[Permission]) -> PluginPermissions {
    PluginPermissions {
        plugin: plugin.into(),
        declared: vec![Permission::Network, Permission::Storage],
        granted: granted.to_vec(),
    }
}

#[test]
fn a_plugin_s_permissions_go_to_the_tab_and_a_late_tab_gets_the_latest_after_its_load() {
    let link = Link::default();
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    link.plugin_loaded(PluginLoaded {
        plugin: "a".into(),
        version: "1.0.0".into(),
    });
    link.permissions(permissions(
        "a",
        &[Permission::Network, Permission::Storage],
    ));
    link.permissions(permissions("a", &[Permission::Storage]));
    link.permissions(permissions("b", &[]));
    link.plugin_unloaded(PluginUnloaded { plugin: "b".into() });
    assert_eq!(types(&tab)[2].1["granted"], json!(["storage"]));
    let later = Tab::default();
    link.attach(Box::new(later.clone()));
    let sent: Vec<_> = types(&later)
        .into_iter()
        .map(|(kind, p)| (kind, p["plugin"].clone(), p["granted"].clone()))
        .collect();
    assert_eq!(
        sent,
        [
            ("plugin.loaded".to_owned(), json!("a"), Json::Null),
            (
                "plugin.permissions".to_owned(),
                json!("a"),
                json!(["storage"])
            ),
        ]
    );
}

// ---- the network log (T-1106a) -------------------------------------------------------------------

#[test]
fn a_fetch_goes_to_the_tab_for_its_network_log_and_isnt_kept() {
    let link = Link::default();
    let exchange = NetworkExchange {
        plugin: "a".into(),
        method: "GET".into(),
        url: "https://example.com/".into(),
        status: Some(404),
        error: None,
        ms: 7,
    };
    link.exchange(exchange.clone());
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    link.exchange(exchange);
    assert_eq!(
        types(&tab),
        [(
            "network.exchange".to_owned(),
            json!({ "plugin": "a", "method": "GET", "url": "https://example.com/", "status": 404, "ms": 7 })
        )]
    );
}

// ---- arbitration (T-1106a) ---------------------------------------------------------------------

#[test]
fn the_arbitration_goes_to_the_tab_and_a_late_tab_gets_the_latest() {
    let link = Link::default();
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    let arbitration = |plugins: &[&str]| Arbitration {
        plugins: plugins
            .iter()
            .map(|plugin| PluginArbitration {
                plugin: (*plugin).into(),
                compact: CompactOwnership::Inactive,
                alert: None,
            })
            .collect(),
    };
    link.arbitration(arbitration(&["a"]));
    link.arbitration(arbitration(&["a", "b"]));
    assert_eq!(types(&tab).len(), 2);
    let later = Tab::default();
    link.attach(Box::new(later.clone()));
    let sent = types(&later);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "arbitration");
    assert_eq!(sent[0].1["plugins"][1]["plugin"], "b");
}

// ---- storage editor (T-1106a) --------------------------------------------------------------------

fn storage(plugin: &str, count: i64) -> PluginStorage {
    let mut values = serde_json::Map::new();
    values.insert("count".into(), json!(count));
    PluginStorage {
        plugin: plugin.into(),
        values,
        refused: None,
    }
}

#[test]
fn a_plugin_s_storage_goes_to_the_tab_and_a_late_tab_gets_the_latest_after_its_load() {
    let link = Link::default();
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    link.plugin_loaded(PluginLoaded {
        plugin: "a".into(),
        version: "1.0.0".into(),
    });
    link.permissions(permissions("a", &[]));
    link.storage(storage("a", 1));
    link.storage(storage("a", 2));
    link.storage(storage("b", 3));
    link.plugin_unloaded(PluginUnloaded { plugin: "b".into() });
    assert_eq!(types(&tab)[3].1["values"], json!({ "count": 2 }));
    let later = Tab::default();
    link.attach(Box::new(later.clone()));
    let sent: Vec<_> = types(&later)
        .into_iter()
        .map(|(kind, p)| (kind, p["plugin"].clone(), p["values"].clone()))
        .collect();
    assert_eq!(
        sent,
        [
            ("plugin.loaded".to_owned(), json!("a"), Json::Null),
            ("plugin.permissions".to_owned(), json!("a"), Json::Null),
            (
                "plugin.storage".to_owned(),
                json!("a"),
                json!({ "count": 2 })
            ),
        ]
    );
}
