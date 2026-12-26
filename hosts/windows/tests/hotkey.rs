//! The global hotkey as `RegisterHotKey` takes it (spec §15.2, ADR 0007, ADR 0025): the `hotkey`
//! setting's key and modifiers as a virtual key and `MOD_` flags, and what the user is told when
//! it can't be registered.

use notcho_hostkit::host_text::HostText;
use notcho_hostkit::settings::HostSettings;
use notcho_windows::{Hotkey, hotkey_conflict, hotkey_problem, typed};

const MOD_ALT: u32 = 0x1;
const MOD_CONTROL: u32 = 0x2;
const MOD_SHIFT: u32 = 0x4;
const MOD_WIN: u32 = 0x8;
const MOD_NOREPEAT: u32 = 0x4000;

/// The hotkey in the settings the core reports, read by notcho-hostkit's `HostSettings`.
fn parsed(hotkey: &str) -> Option<Hotkey> {
    let settings = format!(r#"{{"display":"main","hotkey":{hotkey},"onboarded":true}}"#);
    Hotkey::from_setting(&HostSettings::from_json(&settings)?.hotkey?)
}

fn isolated(text: &str) -> String {
    format!("\u{2068}{text}\u{2069}")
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
}

/// A conflict is a registration that fails: `ERROR_HOTKEY_ALREADY_REGISTERED` when another app or
/// Windows has it, which macOS can't tell; anything else with its code.
#[test]
fn a_conflict_tells_the_user_to_choose_another() {
    let hotkey = parsed(r#"{"key":"N","modifiers":["control","option"]}"#).unwrap();
    let text = HostText::new(&[]);
    let n = isolated("Ctrl+Alt+N");
    assert_eq!(
        hotkey_conflict(&hotkey, 1409, &text),
        format!("The hotkey {n} is taken by Windows or another app. Choose another in Settings.")
    );
    assert_eq!(
        hotkey_conflict(&hotkey, 87, &text),
        format!(
            "The hotkey {n} couldn't be registered (error {}). Choose another in Settings.",
            isolated("87")
        )
    );
}

/// On many European layouts Ctrl+Alt is AltGr, so a hotkey of Ctrl and Alt without Win may be
/// what types a character (Polish AltGr+N is ń): the shell asks the layout with this state held.
#[test]
fn ctrl_alt_without_win_is_asked_as_altgr_with_its_keys_held() {
    let state = |modifiers: &str| {
        let hotkey = format!(r#"{{"key":"N","modifiers":[{modifiers}]}}"#);
        parsed(&hotkey).unwrap().altgr_state()
    };
    let held =
        |state: [u8; 256]| -> Vec<usize> { (0..256).filter(|&vk| state[vk] == 0x80).collect() };
    let ctrl_alt = state(r#""control","option""#).unwrap();
    assert_eq!(held(ctrl_alt), [0x11, 0x12], "VK_CONTROL and VK_MENU");
    assert_eq!(ctrl_alt.iter().filter(|&&b| b != 0).count(), 2);
    let shifted = state(r#""control","option","shift""#).unwrap();
    assert_eq!(held(shifted), [0x10, 0x11, 0x12], "and VK_SHIFT");
    for other in [
        r#""control""#,
        r#""option""#,
        r#""control","shift""#,
        r#""command","option""#,
        r#""control","option","command""#,
    ] {
        assert_eq!(state(other), None, "{other}");
    }
}

/// What `ToUnicodeEx` gave counts as typed when it has a character that isn't a control one:
/// Ctrl alone gives control characters, which type nothing; a dead key gives its accent.
#[test]
fn only_a_printable_character_is_typed() {
    assert!(typed(&[0x144]), "ń");
    assert!(typed(&[0xB4]), "a dead key's accent");
    assert!(typed(&[0x0E, 0x144]));
    assert!(typed(&[0xD83D, 0xDE00]), "a surrogate pair");
    assert!(!typed(&[]), "nothing");
    assert!(!typed(&[0x0E]), "Ctrl+N's control character");
    assert!(!typed(&[0x7F]));
    assert!(!typed(&[0xD83D]), "half a pair");
}

/// A hotkey that types isn't registered, and says so; otherwise a failed registration is a
/// conflict, and a registered one says nothing.
#[test]
fn a_hotkey_that_types_tells_the_user_to_choose_another() {
    let hotkey = parsed(r#"{"key":"N","modifiers":["control","option"]}"#).unwrap();
    let text = HostText::new(&[]);
    let typing = format!(
        "The hotkey {} types a character with AltGr on this keyboard layout, so it isn't set. \
         Choose another in Settings.",
        isolated("Ctrl+Alt+N")
    );
    assert_eq!(hotkey_problem(&hotkey, true, Ok(()), &text), Some(typing));
    assert_eq!(
        hotkey_problem(&hotkey, false, Err(1409), &text),
        Some(hotkey_conflict(&hotkey, 1409, &text))
    );
    assert_eq!(hotkey_problem(&hotkey, false, Ok(()), &text), None);
}
