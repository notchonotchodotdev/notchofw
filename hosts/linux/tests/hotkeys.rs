//! The global hotkey on Linux (spec §15.2, ADR 0026): `XGrabKey` on X11, the GlobalShortcuts
//! portal on Wayland, and the conflicts the user is told of.

use notcho_hostkit::displays::Monitor;
use notcho_hostkit::geometry::PixelRect;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::settings::Hotkey;
use notcho_linux::hotkeys::{
    HotkeyConflict, HotkeyRoute, Recorded, hotkey_display, hotkey_route, keycode, keysym, name,
    portal_trigger, recorded, unshifted, x11_grabs,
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

#[test]
fn a_key_is_its_x11_keysym() {
    assert_eq!(keysym("N"), Some(0x6e), "XK_n: the unshifted symbol");
    assert_eq!(keysym("F"), Some(0x66), "the letter F, not a function key");
    assert_eq!(keysym("7"), Some(0x37));
    assert_eq!(keysym("F1"), Some(0xffbe));
    assert_eq!(keysym("F20"), Some(0xffd1));
    for key in ["", "F0", "F21", "NN", "-", "É", "Fx"] {
        assert_eq!(keysym(key), None, "{key:?}");
    }
}

/// X11 has no keysym grabs: the key's code comes from the keyboard mapping, its first one.
#[test]
fn a_keysym_is_found_in_the_keyboard_mapping() {
    // Two symbols a code from code 8: 8 → (a, A), 9 → (n, N), 10 → (n, N) again.
    let map = [0x61, 0x41, 0x6e, 0x4e, 0x6e, 0x4e];
    assert_eq!(keycode(0x6e, 8, 2, &map), Some(9));
    assert_eq!(keycode(0x61, 8, 2, &map), Some(8));
    assert_eq!(keycode(0x7a, 8, 2, &map), None, "not on this keyboard");
    assert_eq!(keycode(0x6e, 8, 0, &map), None, "no symbols a code");
    assert_eq!(keycode(0x6e, 255, 2, &map), None, "past the last code");
}

/// Each grab, with Caps Lock and Num Lock held or not, since X11 grabs an exact modifier set.
#[test]
fn the_x11_grabs_cover_the_lock_keys() {
    let ctrl_alt = x11_grabs(hotkey("N", true, true, false, false).modifiers);
    assert_eq!(ctrl_alt, [0x0c, 0x0e, 0x1c, 0x1e]);
    let shift_super = x11_grabs(hotkey("N", false, false, true, true).modifiers);
    assert_eq!(shift_super, [0x41, 0x43, 0x51, 0x53]);
}

#[test]
fn the_portal_is_offered_the_hotkey_as_its_preferred_trigger() {
    assert_eq!(
        portal_trigger(&hotkey("N", true, true, true, true)),
        Some("CTRL+ALT+SHIFT+LOGO+n".to_owned())
    );
    assert_eq!(
        portal_trigger(&hotkey("F13", false, false, false, false)),
        Some("F13".to_owned())
    );
    assert_eq!(
        portal_trigger(&hotkey("?", true, false, false, false)),
        None
    );
}

#[test]
fn the_user_sees_the_hotkey_by_linux_s_names() {
    assert_eq!(
        name(&hotkey("N", true, true, true, true)),
        "Ctrl+Alt+Shift+Super+N"
    );
    assert_eq!(name(&hotkey("F5", false, false, false, false)), "F5");
}

#[test]
fn a_conflict_says_why() {
    let (h, text) = (hotkey("N", true, true, false, false), HostText::new(&[]));
    // The hotkey is an argument, isolated.
    let name = "\u{2068}Ctrl+Alt+N\u{2069}";
    assert_eq!(
        HotkeyConflict::Taken.message(&h, &text),
        format!("The hotkey {name} is taken by another app. Choose another in Settings.")
    );
    assert_eq!(
        HotkeyConflict::Declined.message(&h, &text),
        format!("The hotkey {name} wasn't allowed by the desktop.")
    );
    assert_eq!(
        HotkeyConflict::Unavailable.message(&h, &text),
        format!("The hotkey {name} can't be registered on this desktop.")
    );
}

fn monitors() -> Vec<Monitor> {
    ["A", "B"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let left = i as i32 * 1920;
            let r = PixelRect {
                left,
                top: 0,
                right: left + 1920,
                bottom: 1080,
            };
            Monitor::new(DisplayId::new(*name).unwrap(), r, r, 1.0, false).unwrap()
        })
        .collect()
}

/// The display the user is on: the pointer's on X11, the one last hovered on Wayland, which shows
/// a client no pointer outside its surfaces; else the first.
#[test]
fn the_hotkey_opens_on_the_display_the_user_is_on() {
    let b = DisplayId::new("B").unwrap();
    assert_eq!(hotkey_display(Some(&b), &monitors()), Some(b));
    let gone = DisplayId::new("C").unwrap();
    assert_eq!(
        hotkey_display(Some(&gone), &monitors()),
        Some(DisplayId::new("A").unwrap()),
        "no longer connected"
    );
    assert_eq!(
        hotkey_display(None, &monitors()),
        Some(DisplayId::new("A").unwrap())
    );
    assert_eq!(hotkey_display(None, &[]), None);
}

/// Xwayland's grabs see only keys sent to X11 windows, so a Wayland session needs the portal.
#[test]
fn the_hotkey_is_registered_with_the_portal_on_wayland_and_x11_elsewhere() {
    let wayland = Some("wayland-0".to_owned());
    assert_eq!(
        hotkey_route(wayland.clone(), false),
        Some(HotkeyRoute::Portal)
    );
    assert_eq!(
        hotkey_route(wayland, true),
        Some(HotkeyRoute::Portal),
        "GNOME"
    );
    assert_eq!(hotkey_route(None, true), Some(HotkeyRoute::X11));
    assert_eq!(
        hotkey_route(Some(String::new()), true),
        Some(HotkeyRoute::X11)
    );
    assert_eq!(hotkey_route(None, false), None, "nothing to register with");
}

/// The hotkey recorder in Settings takes GDK's key names: a modifier pressed on its own waits for
/// the key, Escape cancels, and any other key is offered to the core, which checks it.
#[test]
fn a_recorded_key_is_a_modifier_escape_or_the_key() {
    for modifier in [
        "Shift_L",
        "Shift_R",
        "Control_L",
        "Control_R",
        "Alt_L",
        "Alt_R",
        "Meta_L",
        "Super_L",
        "Super_R",
        "Hyper_L",
        "ISO_Level3_Shift",
        "ISO_Level5_Shift",
        "Caps_Lock",
        "Num_Lock",
        "Mode_switch",
    ] {
        assert_eq!(recorded(modifier), Recorded::Modifier, "{modifier}");
    }
    assert_eq!(recorded("Escape"), Recorded::Escape);
    for key in ["a", "N", "7", "F13", "Tab", "exclam"] {
        assert_eq!(recorded(key), Recorded::Key(key.to_owned()), "{key}");
    }
}

/// The recorder names a key by its hardware code's unshifted (level 0) symbol on a Latin group,
/// as the hotkey matches it, not by the symbol Shift or the layout made of it.
#[test]
fn a_recorded_key_is_named_unshifted_on_a_latin_group() {
    let mapped = |entries: &[(i32, &str)]| -> Vec<(i32, String)> {
        entries.iter().map(|(l, n)| (*l, (*n).to_owned())).collect()
    };
    let one = mapped(&[(0, "1"), (1, "exclam")]);
    assert_eq!(unshifted("exclam", &one), "1", "Ctrl+Shift+1");
    let a = mapped(&[(0, "a"), (1, "A")]);
    assert_eq!(unshifted("A", &a), "a", "Shift+A");
    let cyrillic = mapped(&[(0, "Cyrillic_ef"), (1, "Cyrillic_EF"), (1, "A"), (0, "a")]);
    assert_eq!(unshifted("Cyrillic_ef", &cyrillic), "a", "a Russian layout");
    assert_eq!(unshifted("F13", &mapped(&[(0, "F13")])), "F13");
    let escape = mapped(&[(0, "Escape")]);
    assert_eq!(
        unshifted("Escape", &escape),
        "Escape",
        "no Latin name: as pressed"
    );
    let only_shifted = mapped(&[(0, "Cyrillic_ef"), (1, "A")]);
    assert_eq!(
        unshifted("Cyrillic_ef", &only_shifted),
        "Cyrillic_ef",
        "level 0 only"
    );
    assert_eq!(unshifted("Tab", &[]), "Tab", "a code GDK can't map");
    let azerty = mapped(&[(0, "ampersand"), (1, "1")]);
    assert_eq!(
        unshifted("ampersand", &azerty),
        "1",
        "AZERTY: the digit is on level 1"
    );
    let latin_first = mapped(&[(0, "q"), (1, "Q"), (1, "1")]);
    assert_eq!(unshifted("q", &latin_first), "q", "level 0's letter first");
}
