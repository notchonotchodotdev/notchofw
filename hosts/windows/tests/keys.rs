//! A panel's keys on Windows (spec §19, ADR 0025 "Keys and focus"): `WM_KEYDOWN`'s virtual keys
//! and `WM_CHAR`'s UTF-16 as the core's keys, and whose window gets the keyboard back on collapse.

use notcho_hostkit::text_edit::Edit;
use notcho_protocol::event::{Key, KeyEvent, Modifiers};
use notcho_windows::keys::{Typed, edit_key, give_back, key_down, took_from};

const SHIFT: Modifiers = Modifiers {
    control: false,
    option: false,
    shift: true,
    command: false,
};

fn event(key: Key, modifiers: Modifiers) -> Option<KeyEvent> {
    Some(KeyEvent { key, modifiers })
}

/// Escape, Return (the keypad's Enter is `VK_RETURN` too), Tab and the arrows the core turns pages
/// with, with the modifiers held.
#[test]
fn the_named_keys_are_the_cores() {
    let none = Modifiers::default();
    assert_eq!(key_down(0x1B, none), event(Key::Escape, none));
    assert_eq!(key_down(0x0D, none), event(Key::Return, none));
    assert_eq!(key_down(0x09, SHIFT), event(Key::Tab, SHIFT));
    assert_eq!(key_down(0x25, none), event(Key::Left, none));
    assert_eq!(key_down(0x27, none), event(Key::Right, none));
}

/// F1 to F24 are function keys; the core knows them by number.
#[test]
fn function_keys_are_numbered() {
    let none = Modifiers::default();
    assert_eq!(key_down(0x70, none), event(Key::Function(1), none));
    assert_eq!(key_down(0x87, none), event(Key::Function(24), none));
    assert_eq!(key_down(0x88, none), None, "past F24");
    assert_eq!(key_down(0x6F, none), None, "before F1: the keypad's divide");
}

/// Up, down, delete and a letter's own key aren't named keys: a letter comes as `WM_CHAR`.
#[test]
fn other_keys_are_left_to_the_panel() {
    let none = Modifiers::default();
    for vk in [0x26, 0x28, 0x2E, 0x41, 0x10] {
        assert_eq!(key_down(vk, none), None, "{vk:#x}");
    }
}

/// What was typed, not the key: `WM_CHAR`'s character, with the modifiers held.
#[test]
fn a_typed_character_is_what_was_typed() {
    let mut typed = Typed::default();
    assert_eq!(
        typed.unit(u16::from(b'A'), SHIFT),
        event(Key::Character('A'), SHIFT)
    );
    assert_eq!(
        typed.unit(0xE9, Modifiers::default()),
        event(Key::Character('é'), Modifiers::default())
    );
}

/// A character outside the BMP comes as two `WM_CHAR`s, its surrogates: one key when both came.
#[test]
fn a_surrogate_pair_is_one_character() {
    let mut typed = Typed::default();
    let none = Modifiers::default();
    assert_eq!(typed.unit(0xD83D, none), None, "the high half waits");
    assert_eq!(typed.unit(0xDE00, none), event(Key::Character('😀'), none));
    assert_eq!(
        typed.unit(0xDE00, none),
        None,
        "a low half alone is dropped"
    );
    assert_eq!(typed.unit(0xD83D, none), None);
    assert_eq!(
        typed.unit(u16::from(b'a'), none),
        event(Key::Character('a'), none),
        "a high half not followed by its low half is dropped"
    );
}

/// Return, Tab, Escape and Backspace type control characters, already sent as keys or left to the
/// panel; Ctrl+letter types them too. A private-use character is no character.
#[test]
fn control_and_private_use_characters_are_not_keys() {
    let mut typed = Typed::default();
    for unit in [0x0D, 0x09, 0x1B, 0x08, 0x01, 0x7F, 0xE000, 0xF8FF] {
        assert_eq!(typed.unit(unit, Modifiers::default()), None, "{unit:#x}");
    }
}

/// The window that had the keyboard before the panel took it: not the panel's own, nor none.
#[test]
fn the_panel_remembers_the_window_it_took_the_keyboard_from() {
    assert_eq!(took_from(7, &[1, 2]), Some(7));
    assert_eq!(took_from(2, &[1, 2]), None, "an island window");
    assert_eq!(took_from(0, &[1, 2]), None, "no foreground window");
}

/// On collapse that window gets it back, but only while the panel still has it: a click in
/// another app already gave it to that app.
#[test]
fn collapsing_gives_the_keyboard_back_only_while_the_panel_has_it() {
    assert_eq!(give_back(Some(7), 1, 1), Some(7));
    assert_eq!(give_back(Some(7), 9, 1), None, "another app has it now");
    assert_eq!(give_back(None, 1, 1), None, "no window had it");
}

const CONTROL: Modifiers = Modifiers {
    control: true,
    option: false,
    shift: false,
    command: false,
};

/// The editing keys the core has no name for go to the focused text field: Backspace, Delete,
/// Home and End (selecting with Shift), and Ctrl+A.
#[test]
fn the_editing_keys_are_the_text_fields() {
    let none = Modifiers::default();
    assert_eq!(edit_key(0x08, none), Some(Edit::Backspace));
    assert_eq!(edit_key(0x2E, none), Some(Edit::Delete));
    assert_eq!(edit_key(0x24, none), Some(Edit::Home { select: false }));
    assert_eq!(edit_key(0x24, SHIFT), Some(Edit::Home { select: true }));
    assert_eq!(edit_key(0x23, none), Some(Edit::End { select: false }));
    assert_eq!(edit_key(0x23, SHIFT), Some(Edit::End { select: true }));
    assert_eq!(edit_key(0x41, CONTROL), Some(Edit::SelectAll));
}

/// A plain A types (as `WM_CHAR`), and the arrows are the core's keys, which the controls take.
#[test]
fn other_keys_dont_edit() {
    let none = Modifiers::default();
    assert_eq!(edit_key(0x41, none), None);
    assert_eq!(edit_key(0x41, SHIFT), None);
    assert_eq!(edit_key(0x25, none), None);
    assert_eq!(edit_key(0x0D, none), None);
    assert_eq!(edit_key(0x2D, none), None, "Insert");
}
