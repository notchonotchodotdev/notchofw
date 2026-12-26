//! Plain geometry for drawing and hit testing. Unlike the protocol's, these values aren't
//! validated: they come from the core's validated frames and the OS, and are only computed with.

/// A point, in points unless said otherwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// A rect, origin top left; half-open where it contains points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn max_x(self) -> f64 {
        self.x + self.width
    }

    pub fn max_y(self) -> f64 {
        self.y + self.height
    }
}

impl From<notcho_protocol::geometry::Rect> for Rect {
    fn from(r: notcho_protocol::geometry::Rect) -> Self {
        Self::new(r.x(), r.y(), r.width(), r.height())
    }
}

/// A physical pixel in the OS's desktop space, top left, y down (Windows' `POINT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelPoint {
    pub x: i32,
    pub y: i32,
}

/// Physical pixels, half-open: `right` and `bottom` are outside (Windows' `RECT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PixelRect {
    pub fn contains(self, p: PixelPoint) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }

    /// Closed: `other` may touch any edge.
    pub fn covers(self, other: PixelRect) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }
}
