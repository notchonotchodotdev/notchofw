//! The notch as drawn (spec §15.5): `NotchoHostKit`'s `NotchShape`.

use crate::geometry::{Point, Rect};

/// How far along each tangent a quarter circle's cubic puts its control points, per unit of
/// radius: 4/3 · (√2 − 1).
const QUARTER: f64 = 0.552_284_749_830_793_4;

/// The shape, display-local: `frame` is its body, the core's frame; the bottom corners are
/// rounded inside it, and the top corners are concave ears outside it that join the screen
/// edge. Drawing, hit testing and the input region share it, so they can't disagree (spec §9.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NotchShape {
    frame: Rect,
    top: f64,
    bottom: f64,
}

/// A piece of the outline; each starts where the one before ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    Move(Point),
    Line(Point),
    /// A cubic Bézier: two control points, then the end.
    Cubic(Point, Point, Point),
    Close,
}

/// One row of the input region: pixels `start..end` of pixel row `row`, display-local.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub row: i32,
    pub start: i32,
    pub end: i32,
}

impl NotchShape {
    /// The ears' radius is clamped to the frame's height; the bottom corners' to half its width
    /// and the height the ears leave of its sides. A radius that isn't a number is 0.
    pub fn new(frame: Rect, top: f64, bottom: f64) -> Self {
        let top = top.max(0.0).min(frame.height);
        let bottom = bottom
            .max(0.0)
            .min(frame.width / 2.0)
            .min(frame.height - top);
        Self { frame, top, bottom }
    }

    pub fn frame(&self) -> Rect {
        self.frame
    }

    pub fn top(&self) -> f64 {
        self.top
    }

    pub fn bottom(&self) -> f64 {
        self.bottom
    }

    /// Half-open like the core's `Rect::contains` (spec §6.1): the left and top edges are in, the
    /// right and bottom edges out; a point exactly on an arc is in.
    pub fn contains(&self, p: Point) -> bool {
        let (f, top, bottom) = (self.frame, self.top, self.bottom);
        if p.y < f.y || p.y >= f.max_y() {
            return false;
        }
        if p.x >= f.x && p.x < f.max_x() {
            if p.y < f.max_y() - bottom {
                return true;
            }
            let cy = f.max_y() - bottom;
            if p.x < f.x + bottom {
                return distance(p, Point::new(f.x + bottom, cy)) <= bottom;
            }
            if p.x > f.max_x() - bottom {
                return distance(p, Point::new(f.max_x() - bottom, cy)) <= bottom;
            }
            return true;
        }
        // An ear fills the square beside the body's top corner outside the circle it is cut by.
        if p.y >= f.y + top {
            return false;
        }
        if p.x >= f.x - top && p.x < f.x {
            return distance(p, Point::new(f.x - top, f.y + top)) >= top;
        }
        if p.x >= f.max_x() && p.x < f.max_x() + top {
            return distance(p, Point::new(f.max_x() + top, f.y + top)) >= top;
        }
        false
    }

    /// The outline to fill, in the same top-left, y-down space: clockwise from the left ear's tip
    /// along the screen edge, each corner a quarter circle of its radius (a point where the
    /// radius is 0).
    pub fn outline(&self) -> Vec<Segment> {
        let (f, top, bottom) = (self.frame, self.top, self.bottom);
        let mut path = vec![Segment::Move(Point::new(f.x - top, f.y))];
        let corners = [
            (Point::new(f.max_x(), f.y), (-1.0, 0.0), (0.0, 1.0), top),
            (
                Point::new(f.max_x(), f.max_y()),
                (0.0, 1.0),
                (-1.0, 0.0),
                bottom,
            ),
            (Point::new(f.x, f.max_y()), (-1.0, 0.0), (0.0, -1.0), bottom),
            (Point::new(f.x, f.y), (0.0, -1.0), (-1.0, 0.0), top),
        ];
        for (corner, (ix, iy), (ox, oy), r) in corners {
            // In along (ix, iy) to `r` before the corner, out along (ox, oy) to `r` after it.
            let start = Point::new(corner.x - ix * r, corner.y - iy * r);
            let end = Point::new(corner.x + ox * r, corner.y + oy * r);
            let k = QUARTER * r;
            path.push(Segment::Line(start));
            path.push(Segment::Cubic(
                Point::new(start.x + ix * k, start.y + iy * k),
                Point::new(end.x - ox * k, end.y - oy * k),
                end,
            ));
        }
        path.push(Segment::Close);
        path
    }

    /// The shape as rows of physical pixels at `scale` pixels a point, for an input region
    /// (ADR 0026) or a window region: every pixel the shape touches, so rounded outward.
    pub fn spans(&self, scale: f64) -> Vec<Span> {
        let f = self.frame;
        if f.width <= 0.0 || f.height <= 0.0 {
            return Vec::new();
        }
        let first = (f.y * scale).floor() as i32;
        let end = (f.max_y() * scale).ceil() as i32;
        (first..end)
            .map(|row| {
                // Each side moves inward going down the shape, so a row is widest at its top.
                let y = (f64::from(row) / scale).max(f.y);
                let inset = self.inset(y);
                Span {
                    row,
                    start: ((f.x + inset) * scale).floor() as i32,
                    end: ((f.max_x() - inset) * scale).ceil() as i32,
                }
            })
            .collect()
    }

    /// How far each side is in from the body's at `y`: negative across the ears, positive across
    /// the rounded bottom corners.
    fn inset(&self, y: f64) -> f64 {
        let f = self.frame;
        let into_ear = (f.y + self.top - y).max(0.0);
        let into_corner = (y - (f.max_y() - self.bottom)).max(0.0);
        arc(self.bottom, into_corner) - arc(self.top, into_ear)
    }
}

/// How far a quarter circle of radius `r` is from its tangent, `d` along the other tangent.
fn arc(r: f64, d: f64) -> f64 {
    r - (r * r - d * d).sqrt()
}

fn distance(a: Point, b: Point) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}
