//! The global hotkey as `RegisterHotKey` takes it (spec §15.2, ADR 0007, ADR 0025): the `hotkey`
//! setting's key and modifiers as a virtual key and `MOD_` flags, and what the user is told when
//! it can't be registered.

use notcho_windows::{Hotkey, hotkey_conflict};

const MOD_ALT: u32 = 0x1;
const MOD_CONTROL: u32 = 0x2;
const MOD_SHIFT: u32 = 0x4;
const MOD_WIN: u32 = 0x8;
const MOD_NOREPEAT: u32 = 0x4000;

fn parsed(hotkey: &str) -> Option<Hotkey> {
    Hotkey::from_settings(&format!(
        r#"{{"display":"main","hotkey":{hotkey},"onboarded":true}}"#
    ))
}

/// `⌃⌥N`, the default, is Ctrl+Alt+N; holding it down doesn't fire again.
#[test]
fn the_default_is_ctrl_alt_n() {
    let hotkey = parsed(r#"{"key":"N","modifiers":["control","option"]}"#).unwrap();
    assert_eq!(hotkey.key, 0x4E);
    assert_eq!(hotkey.modifiers, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT);
    assert_eq!(hotkey.to_string(), "Ctrl+Alt+N");
}

/// Command is the Windows key, shown in Windows' order.
#[test]
fn each_modifier_has_its_flag() {
    let hotkey = parsed(r#"{"key":"7","modifiers":["command","shift","option","control"]}"#);
    let hotkey = hotkey.unwrap();
    assert_eq!(hotkey.key, 0x37);
    assert_eq!(
        hotkey.modifiers,
        MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN | MOD_NOREPEAT
    );
    assert_eq!(hotkey.to_string(), "Ctrl+Alt+Shift+Win+7");
}

#[test]
fn letters_digits_and_function_keys_are_their_virtual_keys() {
    let key =
        |key: &str| parsed(&format!(r#"{{"key":"{key}","modifiers":["control"]}}"#)).map(|h| h.key);
    assert_eq!(key("A"), Some(0x41));
    assert_eq!(key("Z"), Some(0x5A));
    assert_eq!(key("z"), Some(0x5A), "either case");
    assert_eq!(key("0"), Some(0x30));
    assert_eq!(key("9"), Some(0x39));
    assert_eq!(key("F"), Some(0x46), "F alone is the letter");
    assert_eq!(key("F1"), Some(0x70));
    assert_eq!(key("F20"), Some(0x83));
    let f13 = parsed(r#"{"key":"F13","modifiers":[]}"#).unwrap();
    assert_eq!(
        (f13.modifiers, f13.to_string()),
        (MOD_NOREPEAT, "F13".to_owned())
    );
}

/// The core only reports hotkeys it accepts; anything else registers nothing.
#[test]
fn what_cant_be_a_hotkey_is_none() {
    for hotkey in [
        r#"{"key":"F0","modifiers":["control"]}"#,
        r#"{"key":"F21","modifiers":["control"]}"#,
        r#"{"key":"Fx","modifiers":["control"]}"#,
        r#"{"key":"","modifiers":["control"]}"#,
        r#"{"key":"NN","modifiers":["control"]}"#,
        r#"{"key":"é","modifiers":["control"]}"#,
        r#"{"key":"-","modifiers":["control"]}"#,
        r#"{"key":"N","modifiers":["hyper"]}"#,
        r#"{"key":"N"}"#,
        r#"{"modifiers":["control"]}"#,
        r#"null"#,
        r#""N""#,
    ] {
        assert_eq!(parsed(hotkey), None, "{hotkey}");
    }
    assert_eq!(Hotkey::from_settings("{}"), None, "no hotkey setting");
    assert_eq!(Hotkey::from_settings("not json"), None);
}

/// A conflict is a registration that fails: `ERROR_HOTKEY_ALREADY_REGISTERED` when another app or
/// Windows has it, which macOS can't tell; anything else with its code.
#[test]
fn a_conflict_tells_the_user_to_choose_another() {
    let hotkey = parsed(r#"{"key":"N","modifiers":["control","option"]}"#).unwrap();
    assert_eq!(
        hotkey_conflict(&hotkey, 1409),
        "The hotkey Ctrl+Alt+N is taken by Windows or another app. Choose another in Settings."
    );
    assert_eq!(
        hotkey_conflict(&hotkey, 87),
        "The hotkey Ctrl+Alt+N couldn't be registered (error 87). Choose another in Settings."
    );
}
