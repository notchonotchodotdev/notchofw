//! One window per monitor, its notch moved by its state frames (spec §15.2, §15.5):
//! `NotchoHostKit`'s `NotchPanels`, and the animation SwiftUI runs for the macOS panels, stepped
//! here by the host's frame clock (ADR 0025).

use std::collections::HashMap;

use notcho_protocol::frame::{Animation, FrameGate, StateFrame, VisiblePlugins};
use notcho_protocol::geometry::DisplayId;

use crate::click_through::Pointer;
use crate::displays::Monitor;
use crate::geometry::{PixelPoint, Rect};
use crate::look::{NotchColor, NotchLook, look};
use crate::mouse::{Mouse, MouseAction};
use crate::shape::{NotchShape, Span};
use crate::spring::SpringMotion;

/// The Reduce Motion cross-fade's length in seconds (§8.2), linear like the macOS panels'.
pub const CROSS_FADE: f64 = 0.15;

/// A look to draw at an opacity, back to front.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub look: NotchLook,
    pub opacity: f64,
}

/// The state frames of every connected monitor, the notch each draws, and the pointer: the host
/// feeds it frames, pointer moves and presses, and its frame clock's steps, and draws `layers`.
pub struct Panels {
    monitors: Vec<Monitor>,
    gate: FrameGate,
    mouse: Mouse,
    islands: HashMap<DisplayId, Island>,
    /// Each display's last state frame, drawn again once the app draws.
    frames: HashMap<DisplayId, StateFrame>,
    /// Off while the app is another notcho app's guest (spec §15.8): it draws no notch.
    drawing: bool,
}

impl Panels {
    pub fn new(monitors: Vec<Monitor>) -> Self {
        Self {
            mouse: Mouse::new(monitors.clone()),
            monitors,
            gate: FrameGate::default(),
            islands: HashMap::new(),
            frames: HashMap::new(),
            drawing: true,
        }
    }

    /// The monitors connected now (spec §15.4): a display that went is forgotten with its notch,
    /// letting the pointer go; one that came takes frames.
    pub fn set_monitors(&mut self, monitors: Vec<Monitor>) -> Vec<MouseAction> {
        self.mouse.set_monitors(monitors.clone());
        let gone: Vec<DisplayId> = self
            .islands
            .keys()
            .filter(|id| !monitors.iter().any(|m| m.id() == *id))
            .cloned()
            .collect();
        self.monitors = monitors;
        gone.iter()
            .flat_map(|id| {
                self.islands.remove(id);
                self.frames.remove(id);
                self.mouse.shape_changed(id, None)
            })
            .collect()
    }

    /// A state frame from the core: one older than its display's last, or for a display not
    /// connected, is dropped. Its shape is the one hit testing follows at once.
    pub fn apply_state(&mut self, frame: &StateFrame) -> Vec<MouseAction> {
        let Some(monitor) = self
            .monitors
            .iter()
            .find(|m| *m.id() == frame.display)
            .cloned()
        else {
            return Vec::new();
        };
        if !self.gate.accept_state(frame) {
            return Vec::new();
        }
        self.frames.insert(frame.display.clone(), frame.clone());
        if !self.drawing {
            return Vec::new();
        }
        self.show(frame, &monitor)
    }

    /// Draws, or stops drawing every notch, letting the pointer through, while the app is another
    /// app's guest; once it draws again each display shows its last frame, in place.
    pub fn set_drawing(&mut self, drawing: bool) -> Vec<MouseAction> {
        if self.drawing == drawing {
            return Vec::new();
        }
        self.drawing = drawing;
        let shown: Vec<(StateFrame, Monitor)> = self
            .monitors
            .iter()
            .filter_map(|m| Some((self.frames.get(m.id())?.clone(), m.clone())))
            .collect();
        shown
            .iter()
            .flat_map(|(frame, monitor)| self.show(frame, monitor))
            .collect()
    }

    /// Moves `frame`'s display's notch to it, on `monitor`, hidden while the app doesn't draw.
    fn show(&mut self, frame: &StateFrame, monitor: &Monitor) -> Vec<MouseAction> {
        let next = look(frame, &monitor.display_info()).filter(|_| self.drawing);
        let shape = next.as_ref().map(|l| l.shape);
        let island = self.islands.entry(frame.display.clone()).or_default();
        island.show(next);
        if island.look.is_some() {
            island.visible = frame.visible.clone();
        }
        self.mouse.shape_changed(&frame.display, shape)
    }

    /// The pointer moved to `at`, in physical pixels.
    pub fn moved(&mut self, at: PixelPoint) -> Vec<MouseAction> {
        self.mouse.moved(at)
    }

    /// The left button went down at `at`, in physical pixels.
    pub fn pressed(&mut self, at: PixelPoint) -> Vec<MouseAction> {
        self.mouse.pressed(at)
    }

    /// The pointer moved on a display's window, display-local (Wayland, ADR 0026).
    pub fn moved_on(&mut self, pointer: Pointer) -> Vec<MouseAction> {
        self.mouse.moved_on(pointer)
    }

    /// The left button went down on a display's window, display-local.
    pub fn pressed_on(&mut self, pointer: Pointer) -> Vec<MouseAction> {
        self.mouse.pressed_on(pointer)
    }

    /// The pointer left `display`'s window.
    pub fn left(&mut self, display: &DisplayId) -> Vec<MouseAction> {
        self.mouse.left(display)
    }

    /// Where `display`'s window takes the pointer, in rows of its pixels at `scale` (ADR 0026):
    /// the shape the notch is moving to, so hit testing doesn't wait for the spring; none while
    /// hidden.
    pub fn input_region(&self, display: &DisplayId, scale: f64) -> Vec<Span> {
        self.islands
            .get(display)
            .and_then(|island| island.look.as_ref())
            .map(|look| look.shape.spans(scale))
            .unwrap_or_default()
    }

    /// Advances every notch `dt` seconds; whether one is still moving, so the clock keeps going.
    pub fn step(&mut self, dt: f64) -> bool {
        self.islands
            .values_mut()
            .fold(false, |moving, island| island.step(dt) | moving)
    }

    /// Whose trees `display`'s notch shows (§9.5), as its last state frame says; none while
    /// hidden.
    pub fn visible(&self, display: &DisplayId) -> VisiblePlugins {
        self.islands
            .get(display)
            .map(|island| island.visible.clone())
            .unwrap_or_default()
    }

    /// What `display`'s window draws now; nothing while hidden.
    pub fn layers(&self, display: &DisplayId) -> Vec<Layer> {
        self.islands
            .get(display)
            .map(Island::layers)
            .unwrap_or_default()
    }
}

/// One display's notch: the look it moves to, the frame, radii and background colour its spring
/// moves (SwiftUI animates the fill with the shape), the cross-fade from the look it last drew, and
/// whose trees it shows.
#[derive(Default)]
struct Island {
    look: Option<NotchLook>,
    motion: Option<SpringMotion<10>>,
    fade: Option<Fade>,
    visible: VisiblePlugins,
}

struct Fade {
    from: Option<NotchLook>,
    elapsed: f64,
}

impl Island {
    /// `none` jumps; `spring` moves from where the shape is, keeping its velocity, but appears
    /// in place from hidden; `crossFade` jumps and fades from what was drawn (§15.5). Hidden
    /// draws nothing at once.
    fn show(&mut self, next: Option<NotchLook>) {
        let Some(next) = next else {
            *self = Self::default();
            return;
        };
        let target = values(&next);
        self.fade = None;
        match (next.motion, self.motion.as_mut()) {
            (Animation::Spring(spring), Some(motion)) => motion.animate(target, spring),
            (Animation::CrossFade, _) => {
                self.fade = Some(Fade {
                    from: self.drawn(),
                    elapsed: 0.0,
                });
                self.motion = Some(SpringMotion::at(target));
            }
            _ => self.motion = Some(SpringMotion::at(target)),
        }
        self.look = Some(next);
    }

    fn step(&mut self, dt: f64) -> bool {
        let Some(motion) = self.motion.as_mut() else {
            return false;
        };
        let moving = motion.step(dt);
        if let Some(fade) = self.fade.as_mut() {
            // `max` drops a negative or NaN step.
            fade.elapsed += dt.max(0.0);
        }
        if self.fade.as_ref().is_some_and(|f| f.elapsed >= CROSS_FADE) {
            self.fade = None;
        }
        moving || self.fade.is_some()
    }

    /// The look with the shape where its spring has it.
    fn drawn(&self) -> Option<NotchLook> {
        let (look, motion) = (self.look.as_ref()?, self.motion.as_ref()?);
        let [x, y, width, height, top, bottom, red, green, blue, alpha] = motion.value();
        // An underdamped spring overshoots; a colour can't.
        let [red, green, blue, alpha] = [red, green, blue, alpha].map(|c| c.clamp(0.0, 1.0));
        Some(NotchLook {
            shape: NotchShape::new(Rect::new(x, y, width, height), top, bottom),
            background: NotchColor::Rgba {
                red,
                green,
                blue,
                alpha,
            },
            ..look.clone()
        })
    }

    fn layers(&self) -> Vec<Layer> {
        let Some(look) = self.drawn() else {
            return Vec::new();
        };
        let Some(fade) = &self.fade else {
            return vec![Layer { look, opacity: 1.0 }];
        };
        let t = fade.elapsed / CROSS_FADE;
        let from = fade.from.clone().map(|look| Layer {
            look,
            opacity: 1.0 - t,
        });
        from.into_iter()
            .chain([Layer { look, opacity: t }])
            .collect()
    }
}

fn values(look: &NotchLook) -> [f64; 10] {
    let (shape, f) = (look.shape, look.shape.frame());
    let [red, green, blue, alpha] = look.background.components(1.0);
    [
        f.x,
        f.y,
        f.width,
        f.height,
        shape.top(),
        shape.bottom(),
        red,
        green,
        blue,
        alpha,
    ]
}
