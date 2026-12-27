//! Settings → Developer as the Windows and Linux hosts have it (spec §13.4, §15.6;
//! `NotchoHostKit`'s `DeveloperSettingsModel`): the connection follows the `developerConnection`
//! setting, each session's plugin waits for approval in turn, approved sessions disconnect, and
//! Reveal Logs shows the logs.

use std::cell::RefCell;
use std::rc::Rc;

use notcho_hostkit::app_menu::CoreCommand;
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::developer_settings::{DevSession, DeveloperConnection};
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::plugin_settings::{PaneAction, Row, RowKind, SettingsPane};
use notcho_hostkit::settings::HostSettings;

const ISOLATED: fn(&str) -> String = |text| format!("\u{2068}{text}\u{2069}");

/// What the pane asked of the listener and the logs, in order.
#[derive(Clone, Default)]
struct Fake(Rc<RefCell<Vec<String>>>);

impl Fake {
    fn calls(&self) -> Vec<String> {
        self.0.take()
    }
}

impl DeveloperConnection for Fake {
    fn start(&mut self) {
        self.0.borrow_mut().push("start".into());
    }
    fn stop(&mut self) {
        self.0.borrow_mut().push("stop".into());
    }
    fn answer(&mut self, session: &str, plugin: &str, approved: bool) {
        self.0
            .borrow_mut()
            .push(format!("answer {session} {plugin} {approved}"));
    }
    fn disconnect(&mut self, session: &str) {
        self.0.borrow_mut().push(format!("disconnect {session}"));
    }
    fn reveal_logs(&mut self) {
        self.0.borrow_mut().push("reveal".into());
    }
}

fn session(id: &str, plugin: &str) -> DevSession {
    DevSession {
        id: id.into(),
        plugin: plugin.into(),
        name: format!("{plugin} name"),
    }
}

fn weather(development: bool) -> AppMode {
    AppMode::Single {
        name: "Weather".into(),
        bundle_id: "com.example.weather".into(),
        plugin: "Plugins/com.example.weather-1.0.0.notchoplugin".into(),
        version: None,
        development,
    }
}

fn connection(on: bool) -> HostSettings {
    HostSettings {
        developer_connection: on,
        ..HostSettings::default()
    }
}

fn pane(mode: &AppMode) -> (SettingsPane, Fake) {
    let fake = Fake::default();
    let mut pane = SettingsPane::default();
    pane.set_developer(Box::new(fake.clone()), mode);
    (pane, fake)
}

/// A pane with the connection on.
fn on() -> (SettingsPane, Fake) {
    let (mut pane, fake) = pane(&AppMode::Shared);
    pane.set_settings(&connection(true));
    fake.calls();
    (pane, fake)
}

/// The rows from the Developer heading on.
fn developer_rows(pane: &SettingsPane, mode: &AppMode) -> Vec<(RowKind, String, bool)> {
    let rows = pane.rows_in(&HostText::new(&[]), mode);
    let at = rows.iter().position(|r| r.label == "Developer").unwrap();
    rows[at..]
        .iter()
        .map(
            |Row {
                 kind,
                 label,
                 indent,
                 ..
             }| (kind.clone(), label.clone(), *indent),
        )
        .collect()
}

fn text(label: &str, indent: bool) -> (RowKind, String, bool) {
    (RowKind::Text, label.into(), indent)
}

fn button(action: PaneAction, label: &str) -> (RowKind, String, bool) {
    (RowKind::Button(action), label.into(), true)
}

#[test]
fn the_developer_connection_setting_parses_and_is_off_by_default() {
    assert!(!HostSettings::default().developer_connection);
    let read = |json| HostSettings::from_json(json).unwrap().developer_connection;
    assert!(read(r#"{"developerConnection":true}"#));
    assert!(!read(r#"{"developerConnection":false}"#));
    assert!(
        !read(r#"{"developerConnection":"yes"}"#),
        "malformed reads as off"
    );
}

#[test]
fn the_connection_starts_and_stops_as_the_core_reports_the_setting() {
    let (mut pane, fake) = pane(&AppMode::Shared);
    pane.set_settings(&connection(false));
    assert_eq!(fake.calls(), Vec::<String>::new(), "off from the start");
    pane.set_settings(&connection(true));
    pane.set_settings(&connection(true));
    assert_eq!(fake.calls(), ["start"], "only when it changes");
    pane.set_settings(&connection(false));
    assert_eq!(fake.calls(), ["stop"]);
}

#[test]
fn turning_it_on_or_off_asks_the_core() {
    let (mut pane, _) = pane(&AppMode::Shared);
    let set = |on: &str| {
        Some(CoreCommand::SetSetting {
            key: "developerConnection".into(),
            value: on.into(),
        })
    };
    assert_eq!(pane.act(&PaneAction::DeveloperConnection), set("true"));
    pane.set_settings(&connection(true));
    assert_eq!(pane.act(&PaneAction::DeveloperConnection), set("false"));
    assert_eq!(
        SettingsPane::default().act(&PaneAction::DeveloperConnection),
        set("true"),
        "off without a connection"
    );
}

#[test]
fn each_session_s_plugin_waits_its_turn_to_be_allowed_or_denied() {
    let (mut pane, fake) = on();
    let (a, b) = (session("1", "com.example.a"), session("2", "com.example.b"));
    let developer = pane.developer().unwrap();
    assert!(developer.asked(a.clone()), "Settings comes forward to ask");
    assert!(developer.asked(b.clone()));
    assert_eq!(developer.asking(), Some(&a), "the earliest first");
    assert_eq!(fake.calls(), Vec::<String>::new());

    let allow = PaneAction::Answer {
        session: a.clone(),
        approved: true,
    };
    assert_eq!(pane.act(&allow), None);
    assert_eq!(fake.calls(), ["answer 1 com.example.a true"]);
    assert_eq!(pane.developer().unwrap().asking(), Some(&b));
    assert_eq!(
        pane.developer().unwrap().approved(),
        std::slice::from_ref(&a)
    );

    let deny = PaneAction::Answer {
        session: b.clone(),
        approved: false,
    };
    assert_eq!(pane.act(&deny), None);
    assert_eq!(fake.calls(), ["answer 2 com.example.b false"]);
    let developer = pane.developer().unwrap();
    assert_eq!(developer.asking(), None);
    assert_eq!(developer.approved(), [a], "a denied one isn't approved");

    assert_eq!(pane.act(&deny), None, "answered already");
    assert_eq!(fake.calls(), Vec::<String>::new());
}

#[test]
fn a_session_asking_while_the_connection_is_off_is_denied() {
    let (mut pane, fake) = pane(&AppMode::Shared);
    assert!(
        !pane
            .developer()
            .unwrap()
            .asked(session("1", "com.example.a"))
    );
    assert_eq!(fake.calls(), ["answer 1 com.example.a false"]);
    assert_eq!(pane.developer().unwrap().asking(), None);
}

#[test]
fn disconnect_closes_the_whole_session() {
    let (mut pane, fake) = on();
    let (a, b, c) = (
        session("1", "com.example.a"),
        session("1", "com.example.b"),
        session("2", "com.example.c"),
    );
    for s in [&a, &b, &c] {
        pane.developer().unwrap().asked(s.clone());
        let allow = PaneAction::Answer {
            session: s.clone(),
            approved: true,
        };
        pane.act(&allow);
    }
    fake.calls();
    assert_eq!(pane.act(&PaneAction::Disconnect("1".into())), None);
    assert_eq!(fake.calls(), ["disconnect 1"]);
    assert_eq!(pane.developer().unwrap().approved(), [c]);
}

#[test]
fn a_session_that_ends_leaves_the_lists() {
    let (mut pane, fake) = on();
    let developer = pane.developer().unwrap();
    let (a, b, c) = (
        session("1", "com.example.a"),
        session("2", "com.example.b"),
        session("2", "com.example.c"),
    );
    developer.asked(a.clone());
    developer.answer(&a, true);
    developer.asked(b);
    developer.asked(c);
    let kept = session("3", "com.example.d");
    developer.asked(kept.clone());
    let other = session("5", "com.example.e");
    developer.asked(other.clone());
    developer.answer(&other, true);
    developer.ended("1");
    assert_eq!(developer.approved(), std::slice::from_ref(&other));
    developer.ended("2");
    assert_eq!(developer.asking(), Some(&kept));
    developer.ended("4");
    assert_eq!(developer.asking(), Some(&kept), "another session's end");
    assert_eq!(
        fake.calls(),
        ["answer 1 com.example.a true", "answer 5 com.example.e true"]
    );
}

#[test]
fn turning_off_forgets_every_session() {
    let (mut pane, fake) = on();
    let developer = pane.developer().unwrap();
    let (a, b) = (session("1", "com.example.a"), session("2", "com.example.b"));
    developer.asked(a.clone());
    developer.answer(&a, true);
    developer.asked(b);
    pane.set_settings(&connection(false));
    let developer = pane.developer().unwrap();
    assert_eq!(developer.approved(), []);
    assert_eq!(developer.asking(), None);
    assert_eq!(fake.calls(), ["answer 1 com.example.a true", "stop"]);
}

#[test]
fn a_listener_that_fails_to_start_turns_the_connection_off() {
    let (mut pane, fake) = on();
    let developer = pane.developer().unwrap();
    developer.asked(session("1", "com.example.a"));
    let off = developer.failed();
    assert_eq!(
        off,
        CoreCommand::SetSetting {
            key: "developerConnection".into(),
            value: "false".into(),
        },
        "the core turns the setting off, so the next launch doesn't try again"
    );
    let developer = pane.developer().unwrap();
    assert!(!developer.on() && developer.asking().is_none());
    pane.set_settings(&connection(false));
    assert_eq!(fake.calls(), ["stop"], "once");
    let toggle = &developer_rows(&pane, &AppMode::Shared)[1];
    assert_eq!(
        toggle.0,
        RowKind::Check {
            on: false,
            action: PaneAction::DeveloperConnection
        },
        "unticked"
    );
}

#[test]
fn quitting_stops_a_running_connection_only() {
    let (mut pane, fake) = on();
    pane.developer().unwrap().quit();
    assert_eq!(fake.calls(), ["stop"]);
    pane.developer().unwrap().quit();
    assert_eq!(fake.calls(), Vec::<String>::new(), "stopped already");
}

#[test]
fn reveal_logs_shows_the_logs() {
    let (mut pane, fake) = pane(&AppMode::Shared);
    assert_eq!(pane.act(&PaneAction::RevealLogs), None);
    assert_eq!(fake.calls(), ["reveal"]);
}

#[test]
fn without_a_connection_the_developer_actions_do_nothing() {
    let mut pane = SettingsPane::default();
    assert!(pane.developer().is_none());
    for action in [
        PaneAction::RevealLogs,
        PaneAction::Disconnect("1".into()),
        PaneAction::Answer {
            session: session("1", "a"),
            approved: true,
        },
    ] {
        assert_eq!(pane.act(&action), None);
    }
    let rows = pane.rows(&HostText::new(&[]));
    assert!(!rows.iter().any(|r| r.label == "Developer"), "no section");
}

#[test]
fn developer_comes_last_with_the_connection_its_approvals_and_reveal_logs() {
    let (mut pane, _) = pane(&AppMode::Shared);
    let shared = AppMode::Shared;
    let detail = "Lets notcho dev --app side-load plugins from this computer. It turns off when the app quits.";
    let reveal = button(PaneAction::RevealLogs, "Reveal Logs");
    let heading = (RowKind::Heading, "Developer".to_owned(), false);
    let off = (
        RowKind::Check {
            on: false,
            action: PaneAction::DeveloperConnection,
        },
        "Developer connection".to_owned(),
        false,
    );
    assert_eq!(
        developer_rows(&pane, &shared),
        [
            heading.clone(),
            off,
            text(detail, true),
            text("Approved sessions", false),
            text("None", true),
            reveal.clone(),
        ]
    );
    let all = pane.rows(&HostText::new(&[]));
    assert_eq!(all.last().unwrap().label, "Reveal Logs", "last");

    pane.set_settings(&connection(true));
    let (a, b) = (session("1", "com.example.a"), session("2", "com.example.b"));
    let developer = pane.developer().unwrap();
    developer.asked(a.clone());
    developer.answer(&a, true);
    developer.asked(b.clone());
    let on = (
        RowKind::Check {
            on: true,
            action: PaneAction::DeveloperConnection,
        },
        "Developer connection".to_owned(),
        false,
    );
    let named = |s: &DevSession| format!("{} ({})", ISOLATED(&s.name), ISOLATED(&s.plugin));
    let answer = |approved| PaneAction::Answer {
        session: b.clone(),
        approved,
    };
    assert_eq!(
        developer_rows(&pane, &shared),
        [
            heading,
            on,
            text(detail, true),
            (
                RowKind::Error,
                format!("Allow {} to load?", named(&b)),
                false
            ),
            text(
                "notcho dev --app wants to side-load it. It gets the storage and permissions of its id.",
                true
            ),
            button(answer(true), "Allow"),
            button(answer(false), "Deny"),
            text("Approved sessions", false),
            text(&named(&a), true),
            button(PaneAction::Disconnect("1".into()), "Disconnect"),
            reveal,
        ]
    );
}

#[test]
fn a_standalone_release_build_has_only_reveal_logs() {
    let release = weather(false);
    let (mut pane, fake) = pane(&release);
    pane.set_settings(&connection(true));
    assert_eq!(fake.calls(), Vec::<String>::new(), "it never listens");
    assert!(!pane.developer().unwrap().asked(session("1", "a")));
    assert_eq!(fake.calls(), ["answer 1 a false"]);
    assert_eq!(
        developer_rows(&pane, &release),
        [
            (RowKind::Heading, "Developer".to_owned(), false),
            button(PaneAction::RevealLogs, "Reveal Logs"),
        ]
    );
}

#[test]
fn a_standalone_development_build_has_the_connection() {
    let development = weather(true);
    assert!(development.has_developer_connection());
    assert!(AppMode::Shared.has_developer_connection());
    assert!(!weather(false).has_developer_connection());
    let (mut pane, fake) = pane(&development);
    pane.set_settings(&connection(true));
    assert_eq!(fake.calls(), ["start"]);
    assert_eq!(developer_rows(&pane, &development).len(), 6);
}

#[test]
fn its_debug_text_shows_the_state_without_the_connection() {
    let (mut pane, _) = on();
    pane.developer()
        .unwrap()
        .asked(session("1", "com.example.a"));
    let text = format!("{:?}", pane.developer().unwrap());
    assert!(
        text.starts_with("DeveloperSettings { on: true, waiting: [DevSession"),
        "{text}"
    );
    assert!(text.ends_with("approved: [], .. }"), "{text}");
}

#[test]
fn the_pane_reports_the_setting_for_the_menu_s_developer_mode() {
    let mut pane = SettingsPane::default();
    assert!(!pane.developer_connection());
    pane.set_settings(&connection(true));
    assert!(
        pane.developer_connection(),
        "even without the Developer pane"
    );
}
