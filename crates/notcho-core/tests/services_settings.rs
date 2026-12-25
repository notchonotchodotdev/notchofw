//! The settings service (spec §9.1, §9.3, §13.4, §15, §21): typed settings with defaults over the
//! `SettingsRepo` document, every change checked, applied live and saved, warnings shown through
//! the `Notifier`, and nothing saved over a file from a newer notcho.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use notcho_core::host::{HostCall, HostNotice, RecordingHost, Severity};
use notcho_core::services::settings::{Hotkey, Modifier, Setting, SettingsService, UserSettings};
use notcho_core::settings::{Loaded, Settings, SettingsError, SettingsRepo, Warning};
use notcho_core::state::DisplayChoice;
use notcho_protocol::bridge::NotchAppearance;
use notcho_protocol::geometry::DisplayId;
use serde_json::{Value, json};

/// A repo whose load is made by a function, and which records every save.
struct FakeRepo {
    load: fn() -> Result<Loaded, SettingsError>,
    saved: Mutex<Vec<Settings>>,
    failing_saves: Mutex<bool>,
}

impl FakeRepo {
    fn new(load: fn() -> Result<Loaded, SettingsError>) -> Arc<Self> {
        Arc::new(Self {
            load,
            saved: Mutex::default(),
            failing_saves: Mutex::new(false),
        })
    }

    fn saved(&self) -> Vec<Settings> {
        self.saved.lock().unwrap().clone()
    }

    fn last_saved(&self) -> Value {
        Value::Object(self.saved().last().expect("saved").clone())
    }
}

impl SettingsRepo for FakeRepo {
    fn load(&self) -> Result<Loaded, SettingsError> {
        (self.load)()
    }

    fn save(&self, settings: &Settings) -> Result<(), SettingsError> {
        if *self.failing_saves.lock().unwrap() {
            return Err(SettingsError::Io(io::Error::other("disk full")));
        }
        self.saved.lock().unwrap().push(settings.clone());
        Ok(())
    }
}

fn document(value: Value) -> Settings {
    value.as_object().expect("an object").clone()
}

fn loaded(value: Value) -> Result<Loaded, SettingsError> {
    Ok(Loaded {
        settings: document(value),
        warning: None,
    })
}

fn empty() -> Result<Loaded, SettingsError> {
    loaded(json!({}))
}

fn start(
    load: fn() -> Result<Loaded, SettingsError>,
) -> (SettingsService, Arc<FakeRepo>, Arc<RecordingHost>) {
    let repo = FakeRepo::new(load);
    let host = Arc::new(RecordingHost::new());
    let service = SettingsService::load(repo.clone(), host.clone());
    (service, repo, host)
}

fn notices(host: &RecordingHost) -> Vec<HostNotice> {
    host.calls()
        .into_iter()
        .map(|call| match call {
            HostCall::Notify(notice) => notice,
            other => panic!("only notices, got {other:?}"),
        })
        .collect()
}

fn hotkey(key: &str, modifiers: &[Modifier]) -> Hotkey {
    Hotkey::new(key, modifiers).unwrap()
}

fn display(id: &str) -> DisplayChoice {
    DisplayChoice::Id(DisplayId::new(id).unwrap())
}

fn appearance(partial: Value) -> NotchAppearance {
    serde_json::from_value(partial).unwrap()
}

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|&id| id.to_owned()).collect()
}

#[test]
fn an_empty_document_is_all_defaults() {
    let (service, repo, host) = start(empty);
    assert_eq!(
        *service.current(),
        UserSettings {
            display: DisplayChoice::BuiltIn,
            hotkey: hotkey("N", &[Modifier::Control, Modifier::Option]),
            compact_width: 120.0,
            hide_in_full_screen: true,
            hide_from_sharing: false,
            priority_order: vec![],
            appearance: NotchAppearance::default(),
            developer_connection: false,
            onboarded: false,
        }
    );
    assert_eq!(UserSettings::default(), *service.current());
    assert!(notices(&host).is_empty());
    assert!(repo.saved().is_empty(), "loading never writes");
}

#[test]
fn stored_values_of_every_kind_load() {
    let (service, _, host) = start(|| {
        loaded(json!({
            "display": { "id": "37D8832A-2D66-02CA-B9F7-8F30A301B230" },
            "hotkey": { "key": "F5", "modifiers": [] },
            "compactWidth": 64,
            "hideInFullScreen": false,
            "hideFromSharing": true,
            "priorityOrder": ["com.example.b", "com.example.a"],
            "appearance": { "position": "left", "offset": { "x": 12 } },
            "onboarded": true,
        }))
    });
    assert_eq!(
        *service.current(),
        UserSettings {
            display: display("37D8832A-2D66-02CA-B9F7-8F30A301B230"),
            hotkey: hotkey("F5", &[]),
            compact_width: 64.0,
            hide_in_full_screen: false,
            hide_from_sharing: true,
            priority_order: ids(&["com.example.b", "com.example.a"]),
            appearance: appearance(json!({ "position": "left", "offset": { "x": 12 } })),
            developer_connection: false,
            onboarded: true,
        }
    );
    assert!(notices(&host).is_empty());
}

#[test]
fn every_display_choice_round_trips() {
    for (stored, choice) in [
        (json!("builtIn"), DisplayChoice::BuiltIn),
        (json!("main"), DisplayChoice::Main),
        (json!("all"), DisplayChoice::All),
        (json!({ "id": "abc" }), display("abc")),
    ] {
        let (settings, notices) = load_field("display", stored.clone());
        assert_eq!((settings.display, notices), (choice.clone(), vec![]));
        let (mut service, repo, _) = start(|| loaded(json!({ "display": { "id": "other" } })));
        service.set(Setting::Display(choice)).unwrap();
        assert_eq!(repo.last_saved()["display"], stored);
    }
}

/// Loads `field: value` and returns the loaded settings and the notices.
fn load_field(field: &str, value: Value) -> (UserSettings, Vec<HostNotice>) {
    thread_local! {
        static DOCUMENT: std::cell::RefCell<Value> = const { std::cell::RefCell::new(Value::Null) };
    }
    DOCUMENT.with(|d| *d.borrow_mut() = json!({ field: value }));
    let (service, _, host) = start(|| DOCUMENT.with(|d| loaded(d.borrow().clone())));
    (service.current().clone(), notices(&host))
}

#[test]
fn every_stored_setting_of_the_wrong_type_or_out_of_range_falls_back_with_a_warning() {
    let bad = [
        ("display", json!(3)),
        ("display", json!("left")),
        ("display", json!({ "id": "" })),
        ("display", json!({ "id": 7 })),
        ("hotkey", json!("ctrl+N")),
        ("hotkey", json!({ "key": "N", "modifiers": [] })),
        ("hotkey", json!({ "key": "N", "modifiers": ["hyper"] })),
        ("hotkey", json!({ "key": 1, "modifiers": ["control"] })),
        ("hotkey", json!({ "key": "N" })),
        ("hotkey", json!({ "key": "N", "modifiers": "control" })),
        ("compactWidth", json!("wide")),
        ("compactWidth", json!(23.9)),
        ("compactWidth", json!(120.5)),
        ("hideInFullScreen", json!("yes")),
        ("hideFromSharing", json!(1)),
        ("priorityOrder", json!("com.example.a")),
        ("priorityOrder", json!([1])),
        ("priorityOrder", json!(["a", "a"])),
        ("appearance", json!("dark")),
        ("appearance", json!({ "position": "middle" })),
        ("onboarded", json!("yes")),
    ];
    for (field, value) in bad {
        let (settings, notices) = load_field(field, value.clone());
        assert_eq!(settings, UserSettings::default(), "{field}: {value}");
        assert_eq!(notices.len(), 1, "{field}: {value}");
        assert_eq!(notices[0].severity, Severity::Warning);
        assert_eq!(notices[0].plugin, None);
        assert!(notices[0].message.contains(field), "{:?}", notices[0]);
    }
}

#[test]
fn a_developer_connection_is_off_at_every_start() {
    let (settings, notices) = load_field("developerConnection", json!(true));
    assert!(!settings.developer_connection);
    assert!(notices.is_empty(), "it is not a stored setting");
}

#[test]
fn a_change_applies_live_and_is_saved() {
    let (mut service, repo, _) = start(empty);
    let changed = service.set(Setting::CompactWidth(80.0));
    assert_eq!(changed, Ok(Some(Setting::CompactWidth(80.0))));
    assert_eq!(service.current().compact_width, 80.0);
    assert_eq!(repo.last_saved(), json!({ "compactWidth": 80.0 }));
}

#[test]
fn setting_the_current_value_changes_nothing_and_saves_nothing() {
    let (mut service, repo, _) = start(empty);
    assert_eq!(service.set(Setting::HideInFullScreen(true)), Ok(None));
    assert_eq!(
        service.set(Setting::Display(DisplayChoice::BuiltIn)),
        Ok(None)
    );
    assert!(repo.saved().is_empty());
}

#[test]
fn every_setting_is_saved_in_its_stored_form() {
    let (mut service, repo, _) = start(empty);
    let changes = [
        Setting::Hotkey(hotkey(
            "k",
            &[Modifier::Command, Modifier::Shift, Modifier::Command],
        )),
        Setting::HideInFullScreen(false),
        Setting::HideFromSharing(true),
        Setting::PriorityOrder(ids(&["com.example.b", "com.example.a"])),
        Setting::Appearance(appearance(json!({ "background": "#112233" }))),
        Setting::Display(DisplayChoice::Main),
        Setting::Onboarded(true),
    ];
    for change in changes {
        assert_eq!(service.set(change.clone()), Ok(Some(change)));
    }
    assert_eq!(
        repo.last_saved(),
        json!({
            "hotkey": { "key": "K", "modifiers": ["shift", "command"] },
            "hideInFullScreen": false,
            "hideFromSharing": true,
            "priorityOrder": ["com.example.b", "com.example.a"],
            "appearance": { "background": "#112233" },
            "display": "main",
            "onboarded": true,
        })
    );
}

#[test]
fn saved_settings_load_back_the_same() {
    thread_local! {
        static SAVED: std::cell::RefCell<Settings> = std::cell::RefCell::default();
    }
    let (mut service, repo, _) = start(empty);
    service.set(Setting::Display(display("uuid-1"))).unwrap();
    service
        .set(Setting::Hotkey(hotkey("F12", &[Modifier::Option])))
        .unwrap();
    service.set(Setting::CompactWidth(24.0)).unwrap();
    service.set(Setting::HideFromSharing(true)).unwrap();
    service
        .set(Setting::PriorityOrder(ids(&["a.b.c"])))
        .unwrap();
    service
        .set(Setting::Appearance(appearance(
            json!({ "cornerRadius": { "compact": { "bottom": 20 } } }),
        )))
        .unwrap();
    service.set(Setting::HideInFullScreen(false)).unwrap();
    service.set(Setting::Onboarded(true)).unwrap();
    SAVED.with(|s| *s.borrow_mut() = repo.saved().last().unwrap().clone());
    let (reloaded, _, host) = start(|| {
        Ok(Loaded {
            settings: SAVED.with(|s| s.borrow().clone()),
            warning: None,
        })
    });
    assert_eq!(reloaded.current(), service.current());
    assert!(notices(&host).is_empty());
}

#[test]
fn fields_this_build_does_not_know_survive_a_save() {
    let (mut service, repo, _) = start(|| loaded(json!({ "fromTheFuture": [1, 2] })));
    service.set(Setting::HideFromSharing(true)).unwrap();
    assert_eq!(
        repo.last_saved(),
        json!({ "fromTheFuture": [1, 2], "hideFromSharing": true })
    );
}

#[test]
fn a_change_replaces_an_invalid_stored_value() {
    let (mut service, repo, _) = start(|| loaded(json!({ "compactWidth": "wide" })));
    service.set(Setting::CompactWidth(100.0)).unwrap();
    assert_eq!(repo.last_saved(), json!({ "compactWidth": 100.0 }));
}

#[test]
fn compact_width_must_be_24_to_120_pt() {
    let (mut service, repo, _) = start(empty);
    for width in [23.99, 120.01, f64::NAN, f64::INFINITY, -1.0] {
        let refused = service.set(Setting::CompactWidth(width));
        assert!(refused.unwrap_err().contains("compactWidth"), "{width}");
    }
    assert_eq!(service.current().compact_width, 120.0);
    assert!(repo.saved().is_empty());
    assert_eq!(
        service.set(Setting::CompactWidth(24.0)),
        Ok(Some(Setting::CompactWidth(24.0)))
    );
    assert_eq!(
        service.set(Setting::CompactWidth(120.0)),
        Ok(Some(Setting::CompactWidth(120.0)))
    );
}

#[test]
fn plugin_lists_need_distinct_non_empty_ids() {
    let (mut service, repo, _) = start(empty);
    for list in [ids(&[""]), ids(&["a.b.c", "a.b.c"])] {
        assert!(service.set(Setting::PriorityOrder(list)).is_err());
    }
    assert!(repo.saved().is_empty());
    assert_eq!(service.set(Setting::PriorityOrder(vec![])), Ok(None));
}

#[test]
fn a_stored_enabled_list_is_handed_over_once_and_dropped_at_the_next_save() {
    let (mut service, repo, host) =
        start(|| loaded(json!({ "enabledPlugins": ["com.example.a", 7, "com.example.b"] })));
    assert_eq!(
        service.take_legacy_enabled(),
        ids(&["com.example.a", "com.example.b"]),
        "the registry owns enabled plugins now; what isn't an id is skipped"
    );
    assert_eq!(service.take_legacy_enabled(), Vec::<String>::new());
    assert!(notices(&host).is_empty());
    service.set(Setting::HideFromSharing(true)).unwrap();
    assert_eq!(repo.last_saved(), json!({ "hideFromSharing": true }));
}

#[test]
fn a_stored_enabled_list_that_is_not_a_list_hands_over_nothing() {
    let (mut service, _, _) = start(|| loaded(json!({ "enabledPlugins": "com.example.a" })));
    assert_eq!(service.take_legacy_enabled(), Vec::<String>::new());
}

#[test]
fn a_hotkey_needs_control_or_command_unless_it_is_a_function_key() {
    use Modifier::{Command, Control, Option as Opt, Shift};
    for (key, modifiers) in [
        ("N", &[Control, Opt][..]),
        ("N", &[Command]),
        ("7", &[Control, Shift]),
        ("F1", &[]),
        ("F20", &[Shift]),
        ("f5", &[Opt]),
    ] {
        assert!(Hotkey::new(key, modifiers).is_ok(), "{key} {modifiers:?}");
    }
    for (key, modifiers) in [
        ("N", &[][..]),
        ("N", &[Opt]),
        ("N", &[Shift, Opt]),
        ("", &[Control]),
        ("NN", &[Control]),
        ("F0", &[]),
        ("F21", &[]),
        ("F", &[]),
        (" ", &[Control]),
        ("é", &[Control]),
    ] {
        assert!(Hotkey::new(key, modifiers).is_err(), "{key} {modifiers:?}");
    }
}

#[test]
fn a_hotkey_is_normalised() {
    let key = Hotkey::new(
        "n",
        &[Modifier::Option, Modifier::Control, Modifier::Option],
    )
    .unwrap();
    assert_eq!(key.key(), "N");
    assert_eq!(key.modifiers(), &[Modifier::Control, Modifier::Option]);
    assert_eq!(key, hotkey("N", &[Modifier::Control, Modifier::Option]));
    assert_eq!(Hotkey::new("f9", &[]).unwrap().key(), "F9");
}

#[test]
fn the_developer_connection_changes_live_but_is_never_saved() {
    let (mut service, repo, _) = start(empty);
    assert_eq!(
        service.set(Setting::DeveloperConnection(true)),
        Ok(Some(Setting::DeveloperConnection(true)))
    );
    assert!(service.current().developer_connection);
    assert!(repo.saved().is_empty());
}

#[test]
fn a_newer_file_is_used_read_only_with_a_warning() {
    let (mut service, repo, host) = start(|| {
        Ok(Loaded {
            settings: document(json!({ "compactWidth": 50 })),
            warning: Some(Warning::NewerVersion(9)),
        })
    });
    assert_eq!(service.current().compact_width, 50.0);
    let notices = notices(&host);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].severity, Severity::Warning);
    assert!(notices[0].message.contains("newer"), "{notices:?}");
    assert_eq!(
        service.set(Setting::CompactWidth(60.0)),
        Ok(Some(Setting::CompactWidth(60.0))),
        "it still applies live"
    );
    assert!(
        repo.saved().is_empty(),
        "nothing is saved over a newer file"
    );
}

#[test]
fn a_corrupt_file_warns_and_saves_resume() {
    let (mut service, repo, host) = start(|| {
        Ok(Loaded {
            settings: Settings::new(),
            warning: Some(Warning::Corrupt {
                backup: PathBuf::from("settings.json.corrupt"),
                reason: "not JSON".to_owned(),
            }),
        })
    });
    let notices = notices(&host);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].severity, Severity::Warning);
    assert!(notices[0].message.contains("corrupt"), "{notices:?}");
    service.set(Setting::HideFromSharing(true)).unwrap();
    assert_eq!(repo.saved().len(), 1);
}

#[test]
fn an_unreadable_file_means_defaults_an_error_and_no_saves() {
    let (mut service, repo, host) = start(|| Err(SettingsError::Io(io::Error::other("denied"))));
    assert_eq!(*service.current(), UserSettings::default());
    let notices = notices(&host);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].severity, Severity::Error);
    assert!(notices[0].message.contains("denied"), "{notices:?}");
    service.set(Setting::HideFromSharing(true)).unwrap();
    assert!(repo.saved().is_empty(), "the unread file isn't overwritten");
}

#[test]
fn a_failed_save_is_shown_and_the_change_still_applies() {
    let (mut service, repo, host) = start(empty);
    *repo.failing_saves.lock().unwrap() = true;
    assert_eq!(
        service.set(Setting::HideFromSharing(true)),
        Ok(Some(Setting::HideFromSharing(true)))
    );
    assert!(service.current().hide_from_sharing);
    let notices = notices(&host);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].severity, Severity::Error);
    assert!(notices[0].message.contains("disk full"), "{notices:?}");
}

// ---- Parsing a change, as hosts send it (NOT-253) ----------------------------------------------

#[test]
fn every_setting_parses_from_its_key_and_json() {
    let parsed = [
        (
            "display",
            json!("all"),
            Setting::Display(DisplayChoice::All),
        ),
        (
            "hotkey",
            json!({ "key": "k", "modifiers": ["command"] }),
            Setting::Hotkey(hotkey("K", &[Modifier::Command])),
        ),
        ("compactWidth", json!(60), Setting::CompactWidth(60.0)),
        (
            "hideInFullScreen",
            json!(false),
            Setting::HideInFullScreen(false),
        ),
        (
            "hideFromSharing",
            json!(true),
            Setting::HideFromSharing(true),
        ),
        (
            "priorityOrder",
            json!(["b", "a"]),
            Setting::PriorityOrder(ids(&["b", "a"])),
        ),
        (
            "appearance",
            json!({ "position": "left" }),
            Setting::Appearance(appearance(json!({ "position": "left" }))),
        ),
        (
            "developerConnection",
            json!(true),
            Setting::DeveloperConnection(true),
        ),
        ("onboarded", json!(true), Setting::Onboarded(true)),
    ];
    for (key, value, setting) in parsed {
        assert_eq!(Setting::parse(key, &value), Ok(setting), "{key}");
    }
}

#[test]
fn an_unknown_key_or_a_wrong_or_out_of_range_value_is_refused() {
    for (key, value) in [
        ("launchAtLogin", json!(true)),
        ("display", json!(3)),
        ("hotkey", json!({ "key": "K", "modifiers": [] })),
        ("compactWidth", json!(200)),
        ("compactWidth", json!("wide")),
        ("hideInFullScreen", json!(1)),
        ("hideFromSharing", json!(null)),
        ("priorityOrder", json!(["a", "a"])),
        ("priorityOrder", json!([1])),
        ("appearance", json!(7)),
        ("developerConnection", json!("on")),
        ("onboarded", json!(0)),
    ] {
        let refused = Setting::parse(key, &value);
        assert!(refused.is_err(), "{key} {value}: {refused:?}");
    }
    let unknown = Setting::parse("launchAtLogin", &json!(true)).unwrap_err();
    assert!(unknown.contains("launchAtLogin"), "{unknown}");
}

// ---- Reporting the settings to hosts (NOT-297) ---------------------------------------------------

#[test]
fn every_setting_is_reported_as_the_json_it_parses_from() {
    let settings = UserSettings {
        display: display("D"),
        hotkey: hotkey("F5", &[]),
        compact_width: 60.0,
        hide_in_full_screen: false,
        hide_from_sharing: true,
        priority_order: ids(&["b", "a"]),
        appearance: appearance(json!({ "position": "left" })),
        developer_connection: true,
        onboarded: true,
    };
    let reported = settings.to_json();
    assert_eq!(
        reported,
        json!({
            "display": { "id": "D" },
            "hotkey": { "key": "F5", "modifiers": [] },
            "compactWidth": 60.0,
            "hideInFullScreen": false,
            "hideFromSharing": true,
            "priorityOrder": ["b", "a"],
            "appearance": { "position": "left" },
            "developerConnection": true,
            "onboarded": true,
        })
    );
    let (mut service, _, _) = start(empty);
    for (key, value) in reported.as_object().unwrap() {
        service.set(Setting::parse(key, value).unwrap()).unwrap();
    }
    assert_eq!(*service.current(), settings);
}
