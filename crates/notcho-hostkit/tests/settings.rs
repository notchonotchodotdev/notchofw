//! The settings a host applies itself (spec §15.6), from the JSON the core reports every setting
//! in: `NotchoHostKit`'s `HostSettings` and `HostSettingsApplier`.

use notcho_hostkit::settings::{
    DisplayChoice, HostSettings, Hotkey, SettingChange, SettingsApplier,
};
use notcho_protocol::event::Modifiers;
use notcho_protocol::geometry::DisplayId;

fn hotkey(key: &str, control: bool, option: bool, shift: bool, command: bool) -> Hotkey {
    Hotkey {
        key: key.to_owned(),
        modifiers: Modifiers {
            control,
            option,
            shift,
            command,
        },
    }
}

fn settings(json: &str) -> HostSettings {
    HostSettings::from_json(json).unwrap()
}

#[test]
fn the_core_s_settings_give_the_hotkey_and_hiding_in_full_screen() {
    let s = settings(
        r#"{"hotkey":{"key":"N","modifiers":["control","option"]},"hideInFullScreen":false,
            "compactWidth":120}"#,
    );
    assert_eq!(s.hotkey, Some(hotkey("N", true, true, false, false)));
    assert!(!s.hides_in_full_screen);
    assert!(settings(r#"{"onboarded":true}"#).onboarded);
    let s = settings(r#"{"hotkey":{"key":"F13","modifiers":["shift","command"]}}"#);
    assert_eq!(s.hotkey, Some(hotkey("F13", false, false, true, true)));
}

#[test]
fn a_missing_setting_takes_its_default() {
    let s = settings("{}");
    assert_eq!(s.hotkey, None, "no hotkey to register");
    assert!(s.hides_in_full_screen, "on by default (ADR 0003)");
    assert!(!s.onboarded, "the onboarding shows");
    assert_eq!(HostSettings::default(), s);
}

#[test]
fn text_that_isn_t_a_settings_object_is_none() {
    for text in ["", "nope", "[]", "1", "null"] {
        assert_eq!(HostSettings::from_json(text), None, "{text:?}");
    }
}

#[test]
fn a_malformed_setting_reads_as_missing() {
    for hotkey in [
        r#""N""#,
        r#"{"modifiers":["control"]}"#,
        r#"{"key":7,"modifiers":["control"]}"#,
        r#"{"key":"N"}"#,
        r#"{"key":"N","modifiers":"control"}"#,
        r#"{"key":"N","modifiers":["control","hyper"]}"#,
        r#"{"key":"N","modifiers":[1]}"#,
    ] {
        let s = settings(&format!(
            r#"{{"hotkey":{hotkey},"hideInFullScreen":"no","onboarded":"yes"}}"#
        ));
        assert_eq!(s.hotkey, None, "{hotkey}");
        assert!(s.hides_in_full_screen, "not a boolean");
        assert!(!s.onboarded, "not a boolean");
    }
}

#[test]
fn each_setting_is_applied_the_first_time_then_only_when_it_changes() {
    let mut applier = SettingsApplier::default();
    let first = settings(r#"{"hotkey":{"key":"N","modifiers":["control"]}}"#);
    assert_eq!(
        applier.apply(first.clone()),
        [
            SettingChange::Hotkey(Some(hotkey("N", true, false, false, false))),
            SettingChange::HidesInFullScreen(true),
        ]
    );
    assert!(applier.apply(first).is_empty(), "unchanged");
    assert_eq!(
        applier.apply(settings(
            r#"{"hotkey":{"key":"N","modifiers":["control"]},"hideInFullScreen":false}"#
        )),
        [SettingChange::HidesInFullScreen(false)]
    );
    assert_eq!(
        applier.apply(settings(r#"{"hideInFullScreen":false}"#)),
        [SettingChange::Hotkey(None)],
        "cleared"
    );
}

#[test]
fn the_display_and_compact_width_are_read() {
    let s = settings(r#"{"display":"all","compactWidth":64.5}"#);
    assert_eq!(s.display, DisplayChoice::All);
    assert_eq!(s.compact_width, 64.5);
    let s = settings(r#"{"display":{"id":"HDMI-1"}}"#);
    assert_eq!(
        s.display,
        DisplayChoice::Id(DisplayId::new("HDMI-1").unwrap())
    );
}

#[test]
fn a_malformed_display_or_width_takes_its_default() {
    for json in [
        r#"{"display":"nowhere","compactWidth":"wide"}"#,
        r#"{"display":3,"compactWidth":121}"#,
        r#"{"display":{"id":""},"compactWidth":23.5}"#,
        "{}",
    ] {
        let s = settings(json);
        assert_eq!(s.display, DisplayChoice::BuiltIn, "{json}");
        assert_eq!(s.compact_width, 120.0, "{json}");
    }
}
