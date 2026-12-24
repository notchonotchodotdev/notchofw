//! Slot sizes and the notch's frames (spec §9.1, §15.3): the compact, peek and expanded shapes on
//! one display, in the global coordinates hosts draw in.

use notcho_protocol::bridge::{
    Border, CompactSize, CornerRadius, Corners, ExpandedSize, NotchAppearance, NotchPosition,
    Offset, Shadow, SizePreset,
};
use notcho_protocol::component::Color;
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

/// The default `(top, bottom)` corner radii: concave shoulders at the top (spec §9.1).
const COMPACT_RADII: (f64, f64) = (8.0, 14.0);
const EXPANDED_RADII: (f64, f64) = (14.0, 32.0);
const MAX_COMPACT_RADIUS: f64 = 40.0;
const MAX_EXPANDED_RADIUS: f64 = 60.0;
const MAX_BORDER: f64 = 4.0;
/// A huge blur would stall the host renderer.
const MAX_SHADOW_RADIUS: f64 = 64.0;

/// The width of each compact slot in points for a plugin's `compactSize` (medium when left out):
/// a custom width clamped to 24–120 pt, then capped by the user's `compact_width` setting, which
/// never goes below 24 pt.
#[must_use]
pub fn slot_width(size: Option<CompactSize>, compact_width: f64) -> f64 {
    let wanted = match size.unwrap_or(CompactSize::Preset(SizePreset::Medium)) {
        CompactSize::Preset(SizePreset::Small) => 48.0,
        CompactSize::Preset(SizePreset::Medium) => 80.0,
        CompactSize::Preset(SizePreset::Large) => 120.0,
        CompactSize::Custom { width } if width.is_nan() => MIN_COMPACT,
        CompactSize::Custom { width } => width.clamp(MIN_COMPACT, MAX_COMPACT),
    };
    // `max` turns a NaN setting into the minimum.
    wanted.min(compact_width.max(MIN_COMPACT))
}

/// The panel size for a plugin's `expandedSize` (medium when left out), a custom one clamped to
/// 200 × 60 up to 640 × 360 pt.
#[must_use]
pub fn panel_size(size: Option<ExpandedSize>) -> Size {
    let (width, height) = match size.unwrap_or(ExpandedSize::Preset(SizePreset::Medium)) {
        ExpandedSize::Preset(SizePreset::Small) => (360.0, 100.0),
        ExpandedSize::Preset(SizePreset::Medium) => (480.0, 200.0),
        ExpandedSize::Preset(SizePreset::Large) => MAX_EXPANDED,
        ExpandedSize::Custom { width, height } => (
            clamp_or(width, MIN_EXPANDED.0, MAX_EXPANDED.0, MIN_EXPANDED.0),
            clamp_or(height, MIN_EXPANDED.1, MAX_EXPANDED.1, MIN_EXPANDED.1),
        ),
    };
    Size::new(width, height).expect("presets and clamped sizes are finite")
}

/// The look the notch is drawn with: each field the `plugin` set, else the `user`'s, else the
/// built-in default, clamped to §9.1's ranges. The expanded radii are also at most half of
/// `panel_height`. Every field is filled; `border` and `shadow` stay `None` for none.
#[must_use]
pub fn appearance(
    plugin: &NotchAppearance,
    user: &NotchAppearance,
    panel_height: f64,
) -> NotchAppearance {
    let corners = |shape: fn(&CornerRadius) -> Option<Corners>, (top, bottom), max| {
        let [plugin, user] = [plugin, user].map(|a| a.corner_radius.as_ref().and_then(shape));
        let pick = |corner: fn(Corners) -> Option<f64>, default| {
            let set = plugin.and_then(corner).or(user.and_then(corner));
            Some(clamp_or(set.unwrap_or(default), 0.0, max, default))
        };
        Corners {
            top: pick(|c| c.top, top),
            bottom: pick(|c| c.bottom, bottom),
        }
    };
    // `min` ignores a height that isn't a number.
    let max_expanded = MAX_EXPANDED_RADIUS.min(panel_height / 2.0).max(0.0);
    let border = plugin.border.as_ref().or(user.border.as_ref());
    let shadow = plugin.shadow.or(user.shadow);
    NotchAppearance {
        corner_radius: Some(CornerRadius {
            compact: Some(corners(|r| r.compact, COMPACT_RADII, MAX_COMPACT_RADIUS)),
            expanded: Some(corners(|r| r.expanded, EXPANDED_RADII, max_expanded)),
        }),
        position: Some(
            plugin
                .position
                .or(user.position)
                .unwrap_or(NotchPosition::Center),
        ),
        offset: Some(Offset {
            x: offset(plugin.offset.or(user.offset)),
        }),
        background: Some(
            plugin
                .background
                .clone()
                .or_else(|| user.background.clone())
                .unwrap_or_else(|| Color::Hex("#000000".into())),
        ),
        border: border.map(|border| Border {
            width: clamp_or(border.width, 0.0, MAX_BORDER, 0.0),
            color: border.color.clone(),
        }),
        shadow: shadow.map(|shadow| Shadow {
            radius: clamp_or(shadow.radius, 0.0, MAX_SHADOW_RADIUS, 0.0),
            opacity: clamp_or(shadow.opacity, 0.0, 1.0, 0.0),
        }),
        spring: Some(plugin.spring.or(user.spring).unwrap_or_default()),
    }
}

/// An `offset.x` in points: 0 when left out or not a number.
fn offset(offset: Option<Offset>) -> f64 {
    offset
        .map(|offset| offset.x)
        .filter(|x| !x.is_nan())
        .unwrap_or(0.0)
}

/// `value`, or `default` when it isn't a number, clamped to `min`–`max`.
fn clamp_or(value: f64, min: f64, max: f64, default: f64) -> f64 {
    let value = if value.is_nan() { default } else { value };
    value.clamp(min, max)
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
    pub fn new(
        display: &DisplayInfo,
        compact_width: Option<f64>,
        expanded: Size,
        appearance: &NotchAppearance,
    ) -> Self {
        let screen = display.bounds();
        shapes(display, compact_width.unwrap_or(0.0), expanded, appearance).unwrap_or(Self {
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

fn shapes(
    display: &DisplayInfo,
    slot: f64,
    expanded: Size,
    appearance: &NotchAppearance,
) -> Option<Frames> {
    let screen = display.bounds();
    let (left, width, height) = match display.notch() {
        Some(notch) => (notch.x(), notch.width(), notch.height()),
        None => (
            island_left(screen.width(), slot, appearance),
            ISLAND.0,
            ISLAND.1,
        ),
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

/// Where the island starts from the screen's left edge: its compact shape (the island and its
/// slots) at the appearance's position plus offset, kept whole on the screen.
fn island_left(screen_width: f64, slot: f64, appearance: &NotchAppearance) -> f64 {
    let free = screen_width - (ISLAND.0 + 2.0 * slot);
    let along = match appearance.position.unwrap_or(NotchPosition::Center) {
        NotchPosition::Left => 0.0,
        NotchPosition::Center => free / 2.0,
        NotchPosition::Right => free,
    } + offset(appearance.offset);
    // A shape wider than the screen starts at its left edge and, cut there, covers it whole.
    along.clamp(0.0, free.max(0.0)) + slot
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
