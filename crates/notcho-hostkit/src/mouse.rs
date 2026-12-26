//! Hover, clicks and click-through from the pointer (ADR 0002): `NotchoHostKit`'s `Mouse`, with
//! what to do returned rather than done through ports.

use notcho_protocol::event::{PointerEvent, PointerKind};
use notcho_protocol::geometry::{DisplayId, Point as WirePoint};

use crate::click_through::{Change, ClickThrough, Pointer};
use crate::displays::{Monitor, monitor_at};
use crate::geometry::{PixelPoint, Point};
use crate::shape::NotchShape;

/// What the adapter does, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum MouseAction {
    /// Switch the display's window between taking the mouse and letting it through.
    TakesMouse { display: DisplayId, takes: bool },
    /// Send the core this host event.
    Send(PointerEvent),
}

/// Every move and press comes in, in physical pixels; `ClickThrough` decides, so a window is
/// switched and the core told `enter` or `exit` only when the answer changes. On the shape,
/// moves and clicks go to its notch; a press anywhere else is a click outside every notch drawn.
#[derive(Debug, Default)]
pub struct Mouse {
    monitors: Vec<Monitor>,
    tracker: ClickThrough,
}

impl Mouse {
    pub fn new(monitors: Vec<Monitor>) -> Self {
        Self {
            monitors,
            tracker: ClickThrough::default(),
        }
    }

    /// The connected monitors, again when they change.
    pub fn set_monitors(&mut self, monitors: Vec<Monitor>) {
        self.monitors = monitors;
    }

    pub fn moved(&mut self, at: PixelPoint) -> Vec<MouseAction> {
        let pointer = self.pointer_at(at);
        self.moved_to(pointer)
    }

    pub fn pressed(&mut self, at: PixelPoint) -> Vec<MouseAction> {
        let pointer = self.pointer_at(at);
        self.pressed_to(pointer)
    }

    /// The pointer moved on a display's window, display-local: where the OS reports it only over
    /// the host's own windows (Wayland, ADR 0026).
    pub fn moved_on(&mut self, pointer: Pointer) -> Vec<MouseAction> {
        self.moved_to(Some(pointer))
    }

    /// The left button went down on a display's window, display-local.
    pub fn pressed_on(&mut self, pointer: Pointer) -> Vec<MouseAction> {
        self.pressed_to(Some(pointer))
    }

    /// The pointer left `display`'s window; nothing when it is already on another.
    pub fn left(&mut self, display: &DisplayId) -> Vec<MouseAction> {
        apply(self.tracker.pointer_left(display))
    }

    fn moved_to(&mut self, pointer: Option<Pointer>) -> Vec<MouseAction> {
        let (mut actions, over) = self.track(pointer);
        actions.extend(over.map(|p| send(p.display, PointerKind::Move(wire(p.location)))));
        actions
    }

    fn pressed_to(&mut self, pointer: Option<Pointer>) -> Vec<MouseAction> {
        let (mut actions, over) = self.track(pointer);
        match over {
            Some(p) => actions.push(send(p.display, PointerKind::Click(wire(p.location)))),
            None => actions.extend(
                self.tracker
                    .drawn()
                    .into_iter()
                    .map(|display| send(display, PointerKind::ClickOutside)),
            ),
        }
        actions
    }

    /// The shape `display`'s notch is moving to, `None` once nothing is drawn there.
    pub fn shape_changed(
        &mut self,
        display: &DisplayId,
        shape: Option<NotchShape>,
    ) -> Vec<MouseAction> {
        apply(self.tracker.shape_changed(display, shape))
    }

    /// The display the pointer at `at` is on, if any.
    pub fn display_at(&self, at: PixelPoint) -> Option<&DisplayId> {
        monitor_at(&self.monitors, at).map(Monitor::id)
    }

    fn pointer_at(&self, at: PixelPoint) -> Option<Pointer> {
        monitor_at(&self.monitors, at).map(|m| Pointer {
            display: m.id().clone(),
            location: m.local(at),
        })
    }

    /// The switches for where the pointer is, and the pointer when it is on a shape.
    fn track(&mut self, pointer: Option<Pointer>) -> (Vec<MouseAction>, Option<Pointer>) {
        let actions = apply(self.tracker.pointer_moved(pointer.clone()));
        let over = pointer.filter(|p| self.tracker.is_over(&p.display));
        (actions, over)
    }
}

fn apply(changes: Vec<Change>) -> Vec<MouseAction> {
    changes
        .into_iter()
        .flat_map(|change| {
            let kind = if change.is_over {
                PointerKind::Enter
            } else {
                PointerKind::Exit
            };
            [
                MouseAction::TakesMouse {
                    display: change.display.clone(),
                    takes: change.is_over,
                },
                send(change.display, kind),
            ]
        })
        .collect()
}

fn send(display: DisplayId, kind: PointerKind) -> MouseAction {
    MouseAction::Send(PointerEvent { display, kind })
}

fn wire(p: Point) -> WirePoint {
    WirePoint::new(p.x, p.y).expect("integer pixels over a positive scale are finite")
}
