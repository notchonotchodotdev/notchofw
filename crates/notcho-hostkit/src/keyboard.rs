//! When a display's panel holds the keyboard (spec §8.3, §15.2): `NotchoHostKit`'s `Keyboard` and
//! `KeyFocus`, without the text fields the renderer adds.

use std::collections::HashMap;

use notcho_protocol::event::HostEvent;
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
    is_key: bool,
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
        focus.is_key = false;
        vec![KeyAction::ResignKey(display)]
    }

    /// The system took the keyboard from `display`'s panel.
    pub fn resigned(&mut self, display: &DisplayId) -> Vec<KeyAction> {
        let Some(focus) = self.focus.get_mut(display).filter(|f| f.is_key) else {
            return Vec::new();
        };
        focus.is_key = false;
        focus.yielded = true;
        vec![KeyAction::Send(HostEvent::Focus(false))]
    }
}
