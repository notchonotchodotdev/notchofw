//! The global hotkey on Linux (spec §15.2, ADR 0026): `XGrabKey` on X11, the GlobalShortcuts
//! portal on Wayland, and the conflicts the user is told of. Where neither works the hotkey is
//! reported unavailable.

use notcho_hostkit::displays::Monitor;
use notcho_hostkit::host_text::{HostText, Message};
use notcho_hostkit::settings::Hotkey;
use notcho_protocol::event::Modifiers;
use notcho_protocol::geometry::DisplayId;

/// The key's X11 keysym, unshifted: `XK_a`…, `XK_0`…, `XK_F1`…; `None` for a key the setting
/// can't name.
pub fn keysym(key: &str) -> Option<u32> {
    let function = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok());
    if let Some(n) = function.filter(|n| (1..=20).contains(n)) {
        return Some(0xffbe + n - 1);
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(u32::from(c.to_ascii_lowercase())),
        _ => None,
    }
}

/// The first key code whose symbols hold `keysym`, from the keyboard mapping
/// (`GetKeyboardMapping`: `per_keycode` symbols a code from `min_keycode`).
pub fn keycode(keysym: u32, min_keycode: u8, per_keycode: u8, keysyms: &[u32]) -> Option<u8> {
    if per_keycode == 0 {
        return None;
    }
    let index = keysyms
        .chunks(per_keycode.into())
        .position(|codes| codes.contains(&keysym))?;
    u8::try_from(usize::from(min_keycode) + index).ok()
}

/// The modifier masks to grab the hotkey with: its own (Control, Mod1 for Alt, Shift, Mod4 for
/// Super), and each with Caps Lock and Num Lock, since X11 grabs an exact set.
pub fn x11_grabs(modifiers: Modifiers) -> [u16; 4] {
    let mask = [
        (modifiers.shift, 0x01),
        (modifiers.control, 0x04),
        (modifiers.option, 0x08),
        (modifiers.command, 0x40),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .fold(0, |mask, (_, bit)| mask | bit);
    let (lock, num_lock) = (0x02, 0x10);
    [mask, mask | lock, mask | num_lock, mask | lock | num_lock]
}

/// The hotkey as the XDG shortcuts spec writes a trigger (`CTRL+ALT+n`), the portal's preferred
/// one; `None` for a key the setting can't name.
pub fn portal_trigger(hotkey: &Hotkey) -> Option<String> {
    keysym(&hotkey.key)?;
    let m = hotkey.modifiers;
    let held = [
        (m.control, "CTRL"),
        (m.option, "ALT"),
        (m.shift, "SHIFT"),
        (m.command, "LOGO"),
    ];
    let key = if hotkey.key.len() == 1 {
        hotkey.key.to_ascii_lowercase()
    } else {
        hotkey.key.clone()
    };
    Some(joined(held, key))
}

/// The hotkey the way Linux desktops show a shortcut: `Ctrl+Alt+N`.
pub fn name(hotkey: &Hotkey) -> String {
    let m = hotkey.modifiers;
    let held = [
        (m.control, "Ctrl"),
        (m.option, "Alt"),
        (m.shift, "Shift"),
        (m.command, "Super"),
    ];
    joined(held, hotkey.key.clone())
}

fn joined(held: [(bool, &str); 4], key: String) -> String {
    held.into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| name.to_owned())
        .chain([key])
        .collect::<Vec<_>>()
        .join("+")
}

/// A key pressed while Settings records the hotkey, by its GDK name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// A modifier on its own: the key comes next.
    Modifier,
    /// Stops recording.
    Escape,
    /// The key, offered as the hotkey; the core refuses one it can't be.
    Key(String),
}

pub fn recorded(name: &str) -> Recorded {
    const MODIFIERS: [&str; 10] = [
        "Shift_",
        "Control_",
        "Alt_",
        "Meta_",
        "Super_",
        "Hyper_",
        "ISO_Level",
        "Caps_Lock",
        "Num_Lock",
        "Mode_switch",
    ];
    if MODIFIERS.iter().any(|m| name.starts_with(m)) {
        Recorded::Modifier
    } else if name == "Escape" {
        Recorded::Escape
    } else {
        Recorded::Key(name.to_owned())
    }
}

/// The name to record for a press named `pressed`, given the symbols its hardware code has
/// (`mapped`, `(level, GDK name)` in each group): the first unshifted one (level 0) that the
/// hotkey can name (`keysym`), so Ctrl+Shift+1 records `1`, not `exclam`, and a Cyrillic layout's
/// key its Latin letter; else a digit on any level, as AZERTY's top row has them on level 1, so
/// Ctrl+1 records `1`, not `ampersand`; else `pressed`, such as Escape or a modifier.
pub fn unshifted<'a>(pressed: &'a str, mapped: &'a [(i32, String)]) -> &'a str {
    let digit = |name: &str| name.len() == 1 && name.as_bytes()[0].is_ascii_digit();
    mapped
        .iter()
        .find(|(level, name)| *level == 0 && keysym(name).is_some())
        .or_else(|| mapped.iter().find(|(_, name)| digit(name)))
        .map_or(pressed, |(_, name)| name.as_str())
}

/// What registers the hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyRoute {
    /// The GlobalShortcuts portal.
    Portal,
    /// `XGrabKey` on the root window.
    X11,
}

/// The portal on a Wayland session (`WAYLAND_DISPLAY` set), even where GTK runs on Xwayland,
/// whose grabs see only the keys sent to X11 windows; `XGrabKey` where GTK runs on an X server
/// of its own; else nothing.
pub fn hotkey_route(wayland_display: Option<String>, x11: bool) -> Option<HotkeyRoute> {
    if wayland_display.is_some_and(|d| !d.is_empty()) {
        Some(HotkeyRoute::Portal)
    } else {
        x11.then_some(HotkeyRoute::X11)
    }
}

/// Why the hotkey isn't registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyConflict {
    /// Another app grabbed it (X11's `BadAccess`).
    Taken,
    /// The desktop's portal didn't bind it: the user declined, or it refused.
    Declined,
    /// Neither X11 nor the GlobalShortcuts portal is there, or the key isn't on the keyboard.
    Unavailable,
}

impl HotkeyConflict {
    /// What the user is told.
    pub fn message(self, hotkey: &Hotkey, text: &HostText) -> String {
        let message = match self {
            Self::Taken => Message::new("hotkey-taken-by-app"),
            Self::Declined => Message::new("hotkey-declined"),
            Self::Unavailable => Message::new("hotkey-unavailable"),
        };
        text.render(&message.arg("hotkey", name(hotkey)))
    }
}

/// The display the hotkey opens on: `on`, the one the user is on, while it is connected, else
/// the first.
pub fn hotkey_display(on: Option<&DisplayId>, monitors: &[Monitor]) -> Option<DisplayId> {
    let ids = || monitors.iter().map(Monitor::id);
    ids()
        .find(|id| Some(*id) == on)
        .or_else(|| ids().next())
        .cloned()
}
