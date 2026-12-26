//! Click-through and hover for every window (ADR 0002): `NotchoHostKit`'s `ClickThrough`.

use std::collections::{HashMap, HashSet};

use notcho_protocol::geometry::DisplayId;

use crate::geometry::Point;
use crate::shape::NotchShape;

/// Where the pointer is: on which display, display-local.
#[derive(Debug, Clone, PartialEq)]
pub struct Pointer {
    pub display: DisplayId,
    pub location: Point,
}

/// A window the pointer came onto or left: it takes the mouse and the notch is hovered while
/// `is_over`, and lets the mouse through otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub display: DisplayId,
    pub is_over: bool,
}

/// A window takes the pointer exactly while it is over the shape the notch is moving to, with no
/// margin. The host reports every move and every shape change; only changes come back, so the
/// adapter switches click-through (Windows' `WS_EX_TRANSPARENT`, Linux's input region) and tells
/// the core only when the answer changes.
#[derive(Debug, Default)]
pub struct ClickThrough {
    pointer: Option<Pointer>,
    shapes: HashMap<DisplayId, NotchShape>,
    over: HashSet<DisplayId>,
}

impl ClickThrough {
    /// The displays something is drawn on, sorted.
    pub fn drawn(&self) -> Vec<DisplayId> {
        let mut drawn: Vec<_> = self.shapes.keys().cloned().collect();
        drawn.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        drawn
    }

    pub fn is_over(&self, display: &DisplayId) -> bool {
        self.over.contains(display)
    }

    /// `None` when the pointer is on no display.
    pub fn pointer_moved(&mut self, pointer: Option<Pointer>) -> Vec<Change> {
        self.pointer = pointer;
        self.decide()
    }

    /// The pointer left `display`'s window, where the OS reports it only over the host's own
    /// windows (Wayland, ADR 0026): nothing when it is already on another display.
    pub fn pointer_left(&mut self, display: &DisplayId) -> Vec<Change> {
        if self.pointer.as_ref().is_some_and(|p| p.display == *display) {
            return self.pointer_moved(None);
        }
        Vec::new()
    }

    /// The shape the notch on `display` is moving to; `None` when nothing is drawn there (hidden,
    /// or the display is gone). Decided again with the last pointer location.
    pub fn shape_changed(&mut self, display: &DisplayId, shape: Option<NotchShape>) -> Vec<Change> {
        match shape {
            Some(shape) => self.shapes.insert(display.clone(), shape),
            None => self.shapes.remove(display),
        };
        self.decide()
    }

    fn decide(&mut self) -> Vec<Change> {
        let now: HashSet<DisplayId> = self
            .pointer
            .iter()
            .filter(|p| {
                self.shapes
                    .get(&p.display)
                    .is_some_and(|s| s.contains(p.location))
            })
            .map(|p| p.display.clone())
            .collect();
        let mut changes: Vec<Change> = self
            .over
            .symmetric_difference(&now)
            .map(|display| Change {
                display: display.clone(),
                is_over: now.contains(display),
            })
            .collect();
        changes.sort_by(|a, b| a.display.as_str().cmp(b.display.as_str()));
        self.over = now;
        changes
    }
}
