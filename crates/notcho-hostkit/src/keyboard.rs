//! When a display's panel holds the keyboard (spec §8.3, §15.2): `NotchoHostKit`'s `Keyboard` and
//! `KeyFocus`, without the text fields the renderer adds.

use std::collections::HashMap;

use notcho_protocol::event::{HostEvent, Key, KeyEvent};
use notcho_protocol::frame::{FrameGate, StateFrame};
use notcho_protocol::geometry::DisplayId;
use notcho_protocol::state::NotchState;

/// What the host does about the keyboard.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyAction {
    /// Take the keyboard for the display's panel.
    BecomeKey(DisplayId),
    /// Give the keyboard back to the app that had it.
    ResignKey(DisplayId),
    Send(HostEvent),
}

/// The keyboard of each display's panel. The core decides when a panel is focused (the hotkey, a
/// click inside) and says so in its state frames: the host takes the keyboard then and gives it
/// back on collapse. The system taking it away (a click in another app, or on Wayland anywhere
/// outside the island) is reported as focus lost, which collapses the panel.
#[derive(Debug, Default)]
pub struct Keyboard {
    gate: FrameGate,
    focus: HashMap<DisplayId, KeyFocus>,
}

#[derive(Debug, Default)]
struct KeyFocus {
    /// The last frame showed the panel open.
    open: bool,
    is_key: bool,
    /// A text field has the keyboard: its keys are its own.
    editing: bool,
    /// The system took the keyboard; focused frames the core sent before it heard are stale
    /// until one says unfocused or closed.
    yielded: bool,
}

impl Keyboard {
    /// A state frame from the core; one older than its display's last is ignored.
    pub fn state(&mut self, frame: &StateFrame) -> Vec<KeyAction> {
        if !self.gate.accept_state(frame) {
            return Vec::new();
        }
        let (open, focused) = match frame.state {
            NotchState::Expanding { focused, .. } | NotchState::Expanded { focused, .. } => {
                (true, focused)
            }
            _ => (false, false),
        };
        let focus = self.focus.entry(frame.display.clone()).or_default();
        focus.open = open;
        if !focused {
            focus.yielded = false;
        }
        let display = frame.display.clone();
        if focused && !focus.is_key && !focus.yielded {
            focus.is_key = true;
            return vec![KeyAction::BecomeKey(display)];
        }
        if open || !focus.is_key {
            return Vec::new();
        }
        (focus.is_key, focus.editing) = (false, false);
        vec![KeyAction::ResignKey(display)]
    }

    /// The system took the keyboard from `display`'s panel.
    pub fn resigned(&mut self, display: &DisplayId) -> Vec<KeyAction> {
        let Some(focus) = self.focus.get_mut(display).filter(|f| f.is_key) else {
            return Vec::new();
        };
        (focus.is_key, focus.editing) = (false, false);
        focus.yielded = true;
        vec![KeyAction::Send(HostEvent::Focus(false))]
    }

    /// A text field in `display`'s panel took the keyboard or let it go. Taking it in a panel
    /// that isn't key makes it key, reported as focus (`NotchoHostKit`'s `KeyFocus.textField`).
    pub fn text_field(&mut self, display: &DisplayId, focused: bool) -> Vec<KeyAction> {
        let focus = self.focus.entry(display.clone()).or_default();
        focus.editing = focused;
        if !focused {
            return Vec::new();
        }
        take(focus, display)
    }

    /// The user pressed on `display`'s notch. Inside the open panel that takes the keyboard,
    /// reported as focus, as a click makes the Mac's panel key; on the closed notch the core
    /// decides, opening the panel focused or not (NOT-525).
    pub fn clicked(&mut self, display: &DisplayId) -> Vec<KeyAction> {
        match self.focus.get_mut(display).filter(|f| f.open) {
            Some(focus) => take(focus, display),
            None => Vec::new(),
        }
    }

    /// A key `display`'s panel got: the event for the core, or `None` to leave it to the panel:
    /// Tab, which moves focus, and while a text field edits, any key but Escape.
    pub fn pressed(&self, display: &DisplayId, key: KeyEvent) -> Option<HostEvent> {
        let focus = self.focus.get(display).filter(|f| f.is_key)?;
        let core = match key.key {
            Key::Escape => true,
            Key::Tab => false,
            _ => !focus.editing,
        };
        core.then_some(HostEvent::Key(key))
    }
}

/// The panel takes the keyboard on its own, which the core hears as focus.
fn take(focus: &mut KeyFocus, display: &DisplayId) -> Vec<KeyAction> {
    if focus.is_key {
        return Vec::new();
    }
    focus.is_key = true;
    vec![
        KeyAction::BecomeKey(display.clone()),
        KeyAction::Send(HostEvent::Focus(true)),
    ]
}
