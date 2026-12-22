//! Geometry in points, display-local, origin top-left, y down (spec §6.1).
//!
//! Every value is checked at construction, so a `Rect` or `DisplayInfo` that exists is valid:
//! finite coordinates, sizes not negative. JSON input goes through the same checks.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Why a geometry value was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryError {
    NotFinite,
    NegativeSize,
    EmptyDisplayId,
    EmptyDisplay,
    InvalidScale,
    InvalidMenuBarHeight,
    NotchOutsideDisplay,
}

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFinite => "coordinates must be finite numbers",
            Self::NegativeSize => "width and height must not be negative",
            Self::EmptyDisplayId => "a display id must not be blank",
            Self::EmptyDisplay => "a display must have a non-zero size",
            Self::InvalidScale => "the scale must be a finite number above zero",
            Self::InvalidMenuBarHeight => {
                "the menu bar height must be between zero and the display height"
            }
            Self::NotchOutsideDisplay => "the notch must be a non-empty rect inside the display",
        })
    }
}

impl std::error::Error for GeometryError {}

fn finite(values: &[f64]) -> Result<(), GeometryError> {
    if values.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(GeometryError::NotFinite)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(try_from = "PointJson")]
pub struct Point {
    x: f64,
    y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Result<Self, GeometryError> {
        finite(&[x, y])?;
        Ok(Self { x, y })
    }

    pub fn x(self) -> f64 {
        self.x
    }

    pub fn y(self) -> f64 {
        self.y
    }
}

#[derive(Deserialize)]
struct PointJson {
    x: f64,
    y: f64,
}

impl TryFrom<PointJson> for Point {
    type Error = GeometryError;
    fn try_from(p: PointJson) -> Result<Self, GeometryError> {
        Self::new(p.x, p.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(try_from = "SizeJson")]
pub struct Size {
    width: f64,
    height: f64,
}

impl Size {
    pub fn new(width: f64, height: f64) -> Result<Self, GeometryError> {
        finite(&[width, height])?;
        if width < 0.0 || height < 0.0 {
            return Err(GeometryError::NegativeSize);
        }
        Ok(Self { width, height })
    }

    pub fn width(self) -> f64 {
        self.width
    }

    pub fn height(self) -> f64 {
        self.height
    }
}

#[derive(Deserialize)]
struct SizeJson {
    width: f64,
    height: f64,
}

impl TryFrom<SizeJson> for Size {
    type Error = GeometryError;
    fn try_from(s: SizeJson) -> Result<Self, GeometryError> {
        Self::new(s.width, s.height)
    }
}

/// In JSON a flat `{ x, y, width, height }`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(try_from = "RectJson", into = "RectJson")]
#[ts(type = "{ x: number, y: number, width: number, height: number }")]
pub struct Rect {
    origin: Point,
    size: Size,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Result<Self, GeometryError> {
        Ok(Self::from_origin_size(
            Point::new(x, y)?,
            Size::new(width, height)?,
        ))
    }

    pub fn from_origin_size(origin: Point, size: Size) -> Self {
        Self { origin, size }
    }

    pub fn origin(self) -> Point {
        self.origin
    }

    pub fn size(self) -> Size {
        self.size
    }

    pub fn x(self) -> f64 {
        self.origin.x
    }

    pub fn y(self) -> f64 {
        self.origin.y
    }

    pub fn width(self) -> f64 {
        self.size.width
    }

    pub fn height(self) -> f64 {
        self.size.height
    }

    pub fn max_x(self) -> f64 {
        self.x() + self.width()
    }

    pub fn max_y(self) -> f64 {
        self.y() + self.height()
    }

    /// Zero width or zero height.
    pub fn is_empty(self) -> bool {
        self.width() == 0.0 || self.height() == 0.0
    }

    /// Half-open: the left and top edges are inside, the right and bottom edges are not, so two
    /// rects that share an edge never both contain a point on it.
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x() && p.x < self.max_x() && p.y >= self.y() && p.y < self.max_y()
    }

    /// Closed: `other` may touch any edge; a rect contains itself.
    pub fn contains_rect(self, other: Rect) -> bool {
        other.x() >= self.x()
            && other.y() >= self.y()
            && other.max_x() <= self.max_x()
            && other.max_y() <= self.max_y()
    }

    /// The overlapping area, or `None` when the rects only touch or one of them is empty.
    pub fn intersection(self, other: Rect) -> Option<Rect> {
        let x = self.x().max(other.x());
        let y = self.y().max(other.y());
        let max_x = self.max_x().min(other.max_x());
        let max_y = self.max_y().min(other.max_y());
        (max_x > x && max_y > y).then(|| {
            Rect::from_origin_size(
                Point { x, y },
                Size {
                    width: max_x - x,
                    height: max_y - y,
                },
            )
        })
    }

    pub fn intersects(self, other: Rect) -> bool {
        self.intersection(other).is_some()
    }
}

#[derive(Serialize, Deserialize)]
struct RectJson {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl TryFrom<RectJson> for Rect {
    type Error = GeometryError;
    fn try_from(r: RectJson) -> Result<Self, GeometryError> {
        Self::new(r.x, r.y, r.width, r.height)
    }
}

impl From<Rect> for RectJson {
    fn from(r: Rect) -> Self {
        Self {
            x: r.x(),
            y: r.y(),
            width: r.width(),
            height: r.height(),
        }
    }
}

/// Stable display identity: the `CGDisplay` UUID on macOS.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[serde(try_from = "String", into = "String")]
pub struct DisplayId(String);

impl DisplayId {
    pub fn new(id: impl Into<String>) -> Result<Self, GeometryError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(GeometryError::EmptyDisplayId);
        }
        Ok(Self(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for DisplayId {
    type Error = GeometryError;
    fn try_from(id: String) -> Result<Self, GeometryError> {
        Self::new(id)
    }
}

impl From<DisplayId> for String {
    fn from(id: DisplayId) -> Self {
        id.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase", try_from = "DisplayInfoJson")]
pub struct DisplayInfo {
    id: DisplayId,
    bounds: Rect,
    scale: f64,
    notch: Option<Rect>,
    menu_bar_height: f64,
    is_builtin: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DisplayInfoJson {
    id: DisplayId,
    bounds: Rect,
    scale: f64,
    notch: Option<Rect>,
    menu_bar_height: f64,
    is_builtin: bool,
}

impl TryFrom<DisplayInfoJson> for DisplayInfo {
    type Error = GeometryError;
    fn try_from(d: DisplayInfoJson) -> Result<Self, GeometryError> {
        Self::new(
            d.id,
            d.bounds,
            d.scale,
            d.notch,
            d.menu_bar_height,
            d.is_builtin,
        )
    }
}

impl DisplayInfo {
    /// `bounds` is in the shared top-left global space; `notch` is display-local.
    pub fn new(
        id: DisplayId,
        bounds: Rect,
        scale: f64,
        notch: Option<Rect>,
        menu_bar_height: f64,
        is_builtin: bool,
    ) -> Result<Self, GeometryError> {
        if bounds.is_empty() {
            return Err(GeometryError::EmptyDisplay);
        }
        if !(scale.is_finite() && scale > 0.0) {
            return Err(GeometryError::InvalidScale);
        }
        if !(menu_bar_height >= 0.0 && menu_bar_height <= bounds.height()) {
            return Err(GeometryError::InvalidMenuBarHeight);
        }
        let local = Rect::from_origin_size(Point { x: 0.0, y: 0.0 }, bounds.size());
        if notch.is_some_and(|n| n.is_empty() || !local.contains_rect(n)) {
            return Err(GeometryError::NotchOutsideDisplay);
        }
        Ok(Self {
            id,
            bounds,
            scale,
            notch,
            menu_bar_height,
            is_builtin,
        })
    }

    pub fn id(&self) -> &DisplayId {
        &self.id
    }

    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }

    pub fn notch(&self) -> Option<Rect> {
        self.notch
    }

    pub fn menu_bar_height(&self) -> f64 {
        self.menu_bar_height
    }

    pub fn is_builtin(&self) -> bool {
        self.is_builtin
    }
}
