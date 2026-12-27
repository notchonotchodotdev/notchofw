//! A panel's keys on Windows (spec §19, ADR 0025 "Keys and focus"): `WM_KEYDOWN`'s virtual keys
//! and `WM_CHAR`'s UTF-16 as the core's keys (`NotchoHostKit`'s `HostKey`), and whose window gets
//! the keyboard back when the panel collapses. notcho-hostkit's `Keyboard` decides where each key
//! goes.

use notcho_hostkit::text_edit::Edit;
use notcho_protocol::event::{Key, KeyEvent, Modifiers};

/// The virtual keys the panel names, as `WinUser.h` defines them; the shell checks each against
/// `windows-sys` when it builds.
pub mod vk {
    pub const VK_BACK: u32 = 0x08;
    pub const VK_TAB: u32 = 0x09;
    pub const VK_RETURN: u32 = 0x0D;
    pub const VK_ESCAPE: u32 = 0x1B;
    pub const VK_END: u32 = 0x23;
    pub const VK_HOME: u32 = 0x24;
    pub const VK_LEFT: u32 = 0x25;
    pub const VK_RIGHT: u32 = 0x27;
    pub const VK_INSERT: u32 = 0x2D;
    pub const VK_DELETE: u32 = 0x2E;
    /// The letter keys, whose virtual keys are their letters'.
    pub const VK_A: u32 = 0x41;
    pub const VK_C: u32 = 0x43;
    pub const VK_V: u32 = 0x56;
    pub const VK_X: u32 = 0x58;
    pub const VK_F1: u32 = 0x70;
    pub const VK_F24: u32 = 0x87;
}

use vk::*;

/// A `WM_KEYDOWN`'s virtual key `vk` as the key the core knows, with the `modifiers` held; none
/// for a key that types (it comes as `WM_CHAR`) or that the core doesn't know (up, down, delete).
pub fn key_down(vk: u32, modifiers: Modifiers) -> Option<KeyEvent> {
    let key = match vk {
        VK_ESCAPE => Key::Escape,
        // The keypad's Enter is `VK_RETURN` too.
        VK_RETURN => Key::Return,
        VK_TAB => Key::Tab,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_F1..=VK_F24 => Key::Function((vk - VK_F1 + 1) as u8),
        _ => return None,
    };
    Some(KeyEvent { key, modifiers })
}

/// Ctrl without Alt: Ctrl+Alt is AltGr, which types.
fn ctrl(modifiers: Modifiers) -> bool {
    modifiers.control && !modifiers.option
}

/// A `WM_KEYDOWN` that edits the focused text field and that the core has no name for:
/// Backspace, Delete, Home and End (selecting with Shift), Ctrl+Backspace and Ctrl+Delete (a
/// word), and Ctrl+A.
pub fn edit_key(vk: u32, modifiers: Modifiers) -> Option<Edit> {
    let select = modifiers.shift;
    Some(match vk {
        VK_BACK if ctrl(modifiers) => Edit::WordBackspace,
        VK_DELETE if ctrl(modifiers) => Edit::WordDelete,
        VK_BACK => Edit::Backspace,
        VK_DELETE => Edit::Delete,
        VK_HOME => Edit::Home { select },
        VK_END => Edit::End { select },
        VK_A if ctrl(modifiers) => Edit::SelectAll,
        _ => return None,
    })
}

/// What a clipboard key does to the focused text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clip {
    Copy,
    Cut,
    Paste,
}

/// A `WM_KEYDOWN` that copies, cuts or pastes: Ctrl+C, Ctrl+X and Ctrl+V, or Ctrl+Insert,
/// Shift+Delete and Shift+Insert.
pub fn clipboard_key(vk: u32, modifiers: Modifiers) -> Option<Clip> {
    let shift = modifiers.shift && !modifiers.control;
    Some(match vk {
        VK_C | VK_INSERT if ctrl(modifiers) => Clip::Copy,
        VK_X if ctrl(modifiers) => Clip::Cut,
        VK_V if ctrl(modifiers) => Clip::Paste,
        VK_DELETE if shift => Clip::Cut,
        VK_INSERT if shift => Clip::Paste,
        _ => return None,
    })
}

/// What `WM_CHAR` types: one UTF-16 unit at a time, so a character outside the BMP comes as its
/// two surrogates.
#[derive(Debug, Default)]
pub struct Typed {
    high: Option<u16>,
}

impl Typed {
    /// A `WM_CHAR`'s unit: the character it completes, as the key the core knows; none for a
    /// control character (Return, Tab, Escape, Backspace and Ctrl+letter type one, sent as keys
    /// or left to the panel) or a private-use one, as AppKit's are dropped on the Mac.
    pub fn unit(&mut self, unit: u16, modifiers: Modifiers) -> Option<KeyEvent> {
        let pair = self
            .high
            .take()
            .and_then(|high| char::decode_utf16([high, unit]).next()?.ok());
        let typed = match pair {
            Some(typed) => typed,
            // A high half not followed by its low half is dropped.
            None if (0xD800..0xDC00).contains(&unit) => {
                self.high = Some(unit);
                return None;
            }
            None => char::from_u32(u32::from(unit))?,
        };
        let private = ('\u{E000}'..='\u{F8FF}').contains(&typed) || typed >= '\u{F0000}';
        (!typed.is_control() && !private).then_some(KeyEvent {
            key: Key::Character(typed),
            modifiers,
        })
    }
}

/// The window the panel takes the keyboard from, given the `foreground` one: none when that is
/// one of the island's own `windows`, or there is none (0).
pub fn took_from(foreground: usize, windows: &[usize]) -> Option<usize> {
    (foreground != 0 && !windows.contains(&foreground)).then_some(foreground)
}

/// The window to give the keyboard back to on collapse: the one it was taken from, while the
/// panel's `window` is still the `foreground` one; a click in another app gave it away already.
pub fn give_back(previous: Option<usize>, foreground: usize, window: usize) -> Option<usize> {
    previous.filter(|_| foreground == window)
}
