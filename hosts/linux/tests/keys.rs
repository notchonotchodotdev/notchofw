//! A panel's keys on Linux (spec §19): GDK's names as the core's keys.

use notcho_linux::keys::key_event;
use notcho_protocol::event::{Key, KeyEvent, Modifiers};

fn plain(key: Key) -> Option<KeyEvent> {
    Some(KeyEvent {
        key,
        modifiers: Modifiers::default(),
    })
}

#[test]
fn escape_return_tab_and_the_arrows_are_the_cores_keys() {
    let none = Modifiers::default();
    for (name, key) in [
        ("Escape", Key::Escape),
        ("Return", Key::Return),
        ("KP_Enter", Key::Return),
        ("ISO_Enter", Key::Return),
        ("Tab", Key::Tab),
        ("KP_Tab", Key::Tab),
        ("Left", Key::Left),
        ("KP_Left", Key::Left),
        ("Right", Key::Right),
        ("KP_Right", Key::Right),
    ] {
        assert_eq!(key_event(name, none), plain(key), "{name}");
    }
    assert_eq!(key_event("a", none), None);
    assert_eq!(key_event("Up", none), None);
}

#[test]
fn the_modifiers_held_go_with_the_key_and_left_tab_is_shift_tab() {
    let control = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    assert_eq!(
        key_event("Left", control),
        Some(KeyEvent {
            key: Key::Left,
            modifiers: control
        })
    );
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    assert_eq!(
        key_event("Tab", shift),
        Some(KeyEvent {
            key: Key::Tab,
            modifiers: shift
        })
    );
    assert_eq!(
        key_event("ISO_Left_Tab", Modifiers::default()),
        Some(KeyEvent {
            key: Key::Tab,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            }
        })
    );
}
