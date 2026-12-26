//! A panel's keys on Linux (spec §19): GDK's key names as the core's keys. Escape, Return and the
//! arrows go to the core; Tab moves focus in the panel.

use notcho_protocol::event::{Key, KeyEvent, Modifiers};

/// The key GDK names `name` (`gdk::Key::name`), with the modifiers held (Super as Command); none
/// for a key the panel doesn't take. Shift-Tab is GDK's `ISO_Left_Tab`.
pub fn key_event(name: &str, modifiers: Modifiers) -> Option<KeyEvent> {
    let key = match name {
        "Escape" => Key::Escape,
        "Return" | "KP_Enter" | "ISO_Enter" => Key::Return,
        "Tab" | "ISO_Left_Tab" | "KP_Tab" => Key::Tab,
        "Left" | "KP_Left" => Key::Left,
        "Right" | "KP_Right" => Key::Right,
        _ => return None,
    };
    let shift = modifiers.shift || name == "ISO_Left_Tab";
    Some(KeyEvent {
        key,
        modifiers: Modifiers { shift, ..modifiers },
    })
}
