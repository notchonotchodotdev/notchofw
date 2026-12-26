//! A state frame as a window draws it (spec §9.1, §15.5): `NotchoHostKit`'s `StateFrame.look`,
//! `NotchLook`, `NotchColor` and `CompactSlots`.

use notcho_protocol::bridge::Shadow;
use notcho_protocol::component::Color;
use notcho_protocol::frame::{Animation, StateFrame};
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::state::NotchState;

use crate::geometry::Rect;
use crate::palette;
use crate::shape::NotchShape;

/// What a window draws for one state frame and how it gets there.
#[derive(Debug, Clone, PartialEq)]
pub struct NotchLook {
    /// Display-local.
    pub shape: NotchShape,
    pub background: NotchColor,
    pub border: Option<Border>,
    /// Under the expanded panel only.
    pub shadow: Option<Shadow>,
    /// `None` jumps, `Spring` animates the frame and both radii together (`SpringMotion`), and
    /// `CrossFade` jumps and fades over 150 ms.
    pub motion: Animation,
    /// Where the compact slots' trees go, shape-local.
    pub compact_slots: CompactSlots,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Border {
    pub width: f64,
    pub color: NotchColor,
}

/// A protocol colour: hex as components 0–1, or a semantic name (`palette`; one it doesn't know
/// draws black).
#[derive(Debug, Clone, PartialEq)]
pub enum NotchColor {
    Rgba {
        red: f64,
        green: f64,
        blue: f64,
        alpha: f64,
    },
    Named(String),
}

impl NotchColor {
    /// A frame without a background draws black.
    pub const BLACK: Self = Self::Rgba {
        red: 0.0,
        green: 0.0,
        blue: 0.0,
        alpha: 1.0,
    };

    /// Red, green, blue and alpha, 0–1, at `opacity`.
    pub fn components(&self, opacity: f64) -> [f64; 4] {
        let [red, green, blue, alpha] = match self {
            Self::Rgba {
                red,
                green,
                blue,
                alpha,
            } => [*red, *green, *blue, *alpha],
            // A name the protocol doesn't have draws black.
            Self::Named(name) => palette::named(name).unwrap_or([0.0, 0.0, 0.0, 1.0]),
        };
        [red, green, blue, alpha * opacity]
    }
}

impl From<&Color> for NotchColor {
    /// `#RGB`, `#RRGGBB` or `#RRGGBBAA`; any other text is a name.
    fn from(color: &Color) -> Self {
        let text = match color {
            Color::Hex(text) | Color::Named(text) => text,
        };
        let digits = text.strip_prefix('#').unwrap_or_default();
        let value = u32::from_str_radix(digits, 16).ok();
        let rgba = match (digits.len(), value) {
            // Each digit doubled: 0xF → 0xFF.
            (3, Some(v)) => [v >> 8, v >> 4, v, 0xF].map(|c| (c & 0xF) * 0x11),
            (6, Some(v)) => [v >> 16, v >> 8, v, 0xFF].map(|c| c & 0xFF),
            (8, Some(v)) => [v >> 24, v >> 16, v >> 8, v].map(|c| c & 0xFF),
            _ => return Self::Named(text.clone()),
        };
        let [red, green, blue, alpha] = rgba.map(|c| f64::from(c) / 255.0);
        Self::Rgba {
            red,
            green,
            blue,
            alpha,
        }
    }
}

/// What to draw on `display`, its shape display-local, the compact slots beside its notch (or
/// the island); `None` while hidden. Opening and open, the window takes the expanded radii and
/// casts the shadow.
pub fn look(frame: &StateFrame, display: &DisplayInfo) -> Option<NotchLook> {
    let open = match frame.state {
        NotchState::Hidden => return None,
        NotchState::Expanding { .. } | NotchState::Expanded { .. } => true,
        NotchState::Idle | NotchState::Peek | NotchState::Collapsing => false,
    };
    let look = &frame.appearance;
    let radii = look.corner_radius.unwrap_or_default();
    let corners = if open { radii.expanded } else { radii.compact }.unwrap_or_default();
    let bounds = display.bounds();
    let body = Rect::from(frame.frame);
    let local = Rect::new(
        body.x - bounds.x(),
        body.y - bounds.y(),
        body.width,
        body.height,
    );
    Some(NotchLook {
        shape: NotchShape::new(
            local,
            corners.top.unwrap_or(0.0),
            corners.bottom.unwrap_or(0.0),
        ),
        background: look
            .background
            .as_ref()
            .map_or(NotchColor::BLACK, NotchColor::from),
        border: look.border.as_ref().map(|b| Border {
            width: b.width,
            color: NotchColor::from(&b.color),
        }),
        shadow: look.shadow.filter(|_| open),
        motion: frame.animation,
        compact_slots: CompactSlots::new(local, display.notch().map(Rect::from)),
    })
}

/// Where the compact slots' trees go in the shape (spec §9.1), shape-local: beside the notch, or
/// the island on a display without one, as tall as it, 12 pt in from the shape's outer edges, as
/// the simulator places them. The host clips each tree to its box (§10.5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompactSlots {
    pub leading: Rect,
    pub trailing: Rect,
}

/// The core's island (`notcho-core::geometry::ISLAND`), centred in the shape.
const ISLAND: (f64, f64) = (200.0, 32.0);
const INSET: f64 = 12.0;

impl CompactSlots {
    /// `shape` and `notch` are display-local; `notch` is `None` where the core draws the island.
    pub fn new(shape: Rect, notch: Option<Rect>) -> Self {
        let centre = notch.unwrap_or(Rect::new(
            shape.x + shape.width / 2.0 - ISLAND.0 / 2.0,
            shape.y,
            ISLAND.0,
            ISLAND.1,
        ));
        let (x, y) = (centre.x - shape.x, centre.y - shape.y);
        Self {
            leading: Rect::new(INSET, y, (x - INSET).max(0.0), centre.height),
            trailing: Rect::new(
                x + centre.width,
                y,
                (shape.width - x - centre.width - INSET).max(0.0),
                centre.height,
            ),
        }
    }
}
