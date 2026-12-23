//! Slot sizes and the notch's frames (spec §9.1, §15.3): the compact, peek and expanded shapes on
//! one display, in the global coordinates hosts draw in.

use notcho_protocol::geometry::{DisplayInfo, Rect, Size};
use notcho_protocol::state::NotchState;

/// The user's default `compactWidth` setting, which caps every plugin's compact width.
pub const COMPACT_WIDTH: f64 = 120.0;

/// The shape's width and height on a display without a notch.
pub const ISLAND: (f64, f64) = (200.0, 32.0);

/// How far `Peek` grows the compact shape to the left, to the right and down.
pub const PEEK_GROWTH: f64 = 4.0;

const MIN_COMPACT: f64 = 24.0;
const MAX_COMPACT: f64 = 120.0;
const MIN_EXPANDED: (f64, f64) = (200.0, 60.0);
const MAX_EXPANDED: (f64, f64) = (640.0, 360.0);

/// A named slot size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Small,
    Medium,
    Large,
}

impl Preset {
    /// The preset with this name, as plugins write it; any other name is none.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "small" => Some(Self::Small),
            "medium" => Some(Self::Medium),
            "large" => Some(Self::Large),
            _ => None,
        }
    }
}

/// A plugin's `compactSize`: the width of each compact slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompactSize {
    Preset(Preset),
    Custom(f64),
}

impl Default for CompactSize {
    fn default() -> Self {
        Self::Preset(Preset::Medium)
    }
}

impl CompactSize {
    /// The slot width in points, a custom one clamped to 24–120 pt, then capped by the user's
    /// `compact_width` setting, which never goes below 24 pt.
    #[must_use]
    pub fn width(self, compact_width: f64) -> f64 {
        let wanted = match self {
            Self::Preset(Preset::Small) => 48.0,
            Self::Preset(Preset::Medium) => 80.0,
            Self::Preset(Preset::Large) => 120.0,
            Self::Custom(width) if width.is_nan() => MIN_COMPACT,
            Self::Custom(width) => width.clamp(MIN_COMPACT, MAX_COMPACT),
        };
        // `max` turns a NaN setting into the minimum.
        wanted.min(compact_width.max(MIN_COMPACT))
    }
}

/// A plugin's `expandedSize`: the panel's size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExpandedSize {
    Preset(Preset),
    Custom(Size),
}

impl Default for ExpandedSize {
    fn default() -> Self {
        Self::Preset(Preset::Medium)
    }
}

impl ExpandedSize {
    /// The panel size, a custom one clamped to 200 × 60 up to 640 × 360 pt.
    #[must_use]
    pub fn size(self) -> Size {
        let (width, height) = match self {
            Self::Preset(Preset::Small) => (360.0, 100.0),
            Self::Preset(Preset::Medium) => (480.0, 200.0),
            Self::Preset(Preset::Large) => MAX_EXPANDED,
            Self::Custom(custom) => (
                custom.width().clamp(MIN_EXPANDED.0, MAX_EXPANDED.0),
                custom.height().clamp(MIN_EXPANDED.1, MAX_EXPANDED.1),
            ),
        };
        Size::new(width, height).expect("presets and clamped sizes are finite")
    }
}

/// The notch's shapes on one display, in global coordinates, each on whole device pixels and
/// never past the display's edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frames {
    /// The notch (or the island), with a compact slot of the owner's width on either side.
    pub compact: Rect,
    /// The compact shape, grown by [`PEEK_GROWTH`].
    pub peek: Rect,
    /// The panel, hanging from the top edge centred on the notch.
    pub expanded: Rect,
}

impl Frames {
    /// The frames on `display`. `compact_width` is the compact owner's slot width, `None` when no
    /// plugin is active; `expanded` is the visible page's panel size. On a display so far out in
    /// the global space that its frames overflow, every frame is the whole display.
    #[must_use]
    pub fn new(display: &DisplayInfo, compact_width: Option<f64>, expanded: Size) -> Self {
        let screen = display.bounds();
        shapes(display, compact_width.unwrap_or(0.0), expanded).unwrap_or(Self {
            compact: screen,
            peek: screen,
            expanded: screen,
        })
    }

    /// The frame hosts draw `state` in.
    #[must_use]
    pub fn of(&self, state: NotchState) -> Rect {
        match state {
            NotchState::Hidden | NotchState::Idle | NotchState::Collapsing => self.compact,
            NotchState::Peek => self.peek,
            NotchState::Expanding { .. } | NotchState::Expanded { .. } => self.expanded,
        }
    }
}

fn shapes(display: &DisplayInfo, slot: f64, expanded: Size) -> Option<Frames> {
    let screen = display.bounds();
    let (left, width, height) = match display.notch() {
        Some(notch) => (notch.x(), notch.width(), notch.height()),
        None => ((screen.width() - ISLAND.0) / 2.0, ISLAND.0, ISLAND.1),
    };
    let notch = Rect::new(screen.x() + left, screen.y(), width, height).ok()?;
    let compact = grow(notch, slot, 0.0)?;
    let centre = notch.x() + notch.width() / 2.0;
    let width = expanded.width().min(screen.width());
    let x = (centre - width / 2.0).clamp(screen.x(), screen.max_x() - width);
    let panel = Rect::new(x, screen.y(), width, expanded.height().min(screen.height())).ok()?;
    let scale = display.scale();
    Some(Frames {
        compact: snap(clip(compact, screen)?, scale),
        peek: snap(
            clip(grow(compact, PEEK_GROWTH, PEEK_GROWTH)?, screen)?,
            scale,
        ),
        expanded: snap(panel, scale),
    })
}

/// The part of `frame` on `screen`: the notch shapes stay on the notch, so the screen edge cuts
/// them instead of moving them.
fn clip(frame: Rect, screen: Rect) -> Option<Rect> {
    let (x, y) = (frame.x().max(screen.x()), frame.y().max(screen.y()));
    let max_x = frame.max_x().min(screen.max_x());
    let max_y = frame.max_y().min(screen.max_y());
    Rect::new(x, y, max_x - x, max_y - y).ok()
}

/// `rect` widened by `sideways` on the left and right and lengthened by `down`.
fn grow(rect: Rect, sideways: f64, down: f64) -> Option<Rect> {
    Rect::new(
        rect.x() - sideways,
        rect.y(),
        rect.width() + 2.0 * sideways,
        rect.height() + down,
    )
    .ok()
}

/// Moves each edge to the nearest device pixel, so the shape draws crisply at a fractional scale.
/// A rect too large to snap stays as it is.
fn snap(rect: Rect, scale: f64) -> Rect {
    let to_pixel = |value: f64| (value * scale).round() / scale;
    let (x, y) = (to_pixel(rect.x()), to_pixel(rect.y()));
    Rect::new(x, y, to_pixel(rect.max_x()) - x, to_pixel(rect.max_y()) - y).unwrap_or(rect)
}
