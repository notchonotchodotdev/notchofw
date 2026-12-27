//! The controlled inputs (spec §10.3, §10.5): `NotchoHostKit`'s `ControlInput` and
//! `RenderNode.press`, the events as host events and the throttle's timer the host's.

use std::collections::BTreeMap;

use notcho_protocol::component::{Component, HandlerId};
use notcho_protocol::event::{HostEvent, UiEvent, UiValue};

use crate::render::RenderNode;

/// `Slider.onChange` goes out at most this often, in seconds.
pub const THROTTLE: f64 = 1.0 / 30.0;

/// A controlled input's value type, and the `UiValue` it is sent as.
pub trait ControlValue: Clone + PartialEq {
    fn ui_value(&self) -> UiValue;
}

impl ControlValue for bool {
    fn ui_value(&self) -> UiValue {
        UiValue::Bool(*self)
    }
}

impl ControlValue for f64 {
    fn ui_value(&self) -> UiValue {
        UiValue::Number(*self)
    }
}

impl ControlValue for String {
    fn ui_value(&self) -> UiValue {
        UiValue::Text(self.clone())
    }
}

/// What the host does for a control.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlAction {
    Send(HostEvent),
    /// Call `flush_due(drag)` after `seconds`.
    After {
        seconds: f64,
        drag: u64,
    },
}

/// How many unanswered values a control keeps: a plugin that never draws a field back would
/// otherwise grow the list with every keystroke. The oldest go first; a late answer to one of them
/// then shows as the plugin's value, until the answers to the newer ones arrive.
const UNANSWERED: usize = 64;

/// One `Toggle`, `Slider` or `TextField` under the controlled-input rules. While the user
/// interacts the host owns the value: a drag or an IME composition holds it, and the plugin's
/// value is drawn only from a tree newer than the one the control's last event came from, and not
/// when it is the plugin's late answer to an earlier value than the last one sent. Events carry
/// the revision of the tree they came from; a control without the handler sends nothing.
#[derive(Debug, Clone)]
pub struct ControlInput<V> {
    value: V,
    revision: u64,
    handlers: BTreeMap<String, HandlerId>,
    held: bool,
    last_event: Option<u64>,
    /// The values sent and not yet drawn back, oldest first, none twice in a row, at most
    /// `UNANSWERED`.
    unanswered: Vec<V>,
    /// The drag's `onChange` waiting for its flush; a flush scheduled by an earlier one is stale.
    pending: bool,
    drags: u64,
    dragging: bool,
}

impl<V: ControlValue> ControlInput<V> {
    pub fn new(value: V, revision: u64, handlers: BTreeMap<String, HandlerId>) -> Self {
        Self {
            value,
            revision,
            handlers,
            held: false,
            last_event: None,
            unanswered: Vec::new(),
            pending: false,
            drags: 0,
            dragging: false,
        }
    }

    /// What the control shows.
    pub fn value(&self) -> &V {
        &self.value
    }

    /// The plugin drew the control with `value` in the tree at `revision`.
    pub fn drawn(&mut self, value: V, revision: u64, handlers: BTreeMap<String, HandlerId>) {
        (self.revision, self.handlers) = (revision, handlers);
        if self.held || self.last_event.is_some_and(|last| revision <= last) {
            return;
        }
        // The first match: a value sent twice waits for the answer to its later sending.
        // shortcut: a plugin whose frames fold an echo away leaves older values here until it
        // draws the latest; upgrade to per-event acknowledgements if that misleads in practice.
        match self.unanswered.iter().position(|sent| *sent == value) {
            Some(at) if at + 1 < self.unanswered.len() => {
                self.unanswered.drain(..=at);
            }
            _ => {
                self.unanswered.clear();
                self.value = value;
            }
        }
    }

    /// The user flipped the toggle or typed outside a composition: shown at once, sent as
    /// `onChange`.
    pub fn change(&mut self, value: V) -> Vec<ControlAction> {
        self.held = false;
        self.value = value;
        self.emit("onChange").into_iter().collect()
    }

    /// Text typed during an IME composition: shown, held, not sent.
    pub fn compose(&mut self, value: V) {
        self.held = true;
        self.value = value;
    }

    /// The composition ended without a result (cancelled): `value`, the text before it, shown
    /// again; nothing held, nothing sent.
    pub fn uncompose(&mut self, value: V) {
        self.held = false;
        self.value = value;
    }

    /// The slider moved: held, and `onChange` sent on the trailing edge of the throttle.
    pub fn drag(&mut self, value: V) -> Vec<ControlAction> {
        self.held = true;
        self.value = value;
        if self.pending {
            return Vec::new();
        }
        self.pending = true;
        vec![ControlAction::After {
            seconds: THROTTLE,
            drag: self.drags,
        }]
    }

    /// The throttle's time came for the flush `drag` scheduled.
    pub fn flush_due(&mut self, drag: u64) -> Vec<ControlAction> {
        if drag != self.drags {
            return Vec::new();
        }
        self.flush().into_iter().collect()
    }

    /// The slider's drag began or ended; its end commits.
    pub fn editing(&mut self, editing: bool) -> Vec<ControlAction> {
        self.dragging = editing;
        if editing { Vec::new() } else { self.commit() }
    }

    /// The slider moved: by a drag (held, `drag`), or by the keyboard or a screen reader, which
    /// never begin one: then `onChange` and `onCommit` go out at once and nothing is held.
    pub fn slide(&mut self, value: V) -> Vec<ControlAction> {
        if self.dragging {
            return self.drag(value);
        }
        let mut actions = self.change(value);
        actions.extend(self.emit("onCommit"));
        actions
    }

    /// The drag ended: the change still waiting goes out, then `onCommit`, always.
    pub fn commit(&mut self) -> Vec<ControlAction> {
        self.held = false;
        self.drags += 1;
        self.flush()
            .into_iter()
            .chain(self.emit("onCommit"))
            .collect()
    }

    /// Return outside a composition: `onSubmit` with the text.
    pub fn submit(&mut self) -> Vec<ControlAction> {
        if self.held {
            return Vec::new();
        }
        self.emit("onSubmit").into_iter().collect()
    }

    fn flush(&mut self) -> Option<ControlAction> {
        if !self.pending {
            return None;
        }
        self.pending = false;
        self.emit("onChange")
    }

    fn emit(&mut self, name: &str) -> Option<ControlAction> {
        let handler = self.handlers.get(name)?.clone();
        self.last_event = Some(self.revision);
        if self.unanswered.last() != Some(&self.value) {
            if self.unanswered.len() == UNANSWERED {
                self.unanswered.remove(0);
            }
            self.unanswered.push(self.value.clone());
        }
        Some(ControlAction::Send(HostEvent::UiEvent(UiEvent {
            revision: self.revision,
            handler,
            value: self.value.ui_value(),
        })))
    }
}

impl RenderNode {
    /// The `onPress` event a press sends at `revision`, or a `MenuItem`'s `onSelect` when chosen;
    /// none while it isn't enabled.
    pub fn press(&self, revision: u64) -> Option<HostEvent> {
        let name = match self.component {
            Component::MenuItem(_) => "onSelect",
            _ => "onPress",
        };
        let handler = self.handlers.get(name).filter(|_| self.is_enabled())?;
        Some(HostEvent::UiEvent(UiEvent {
            revision,
            handler: handler.clone(),
            value: UiValue::None,
        }))
    }
}
