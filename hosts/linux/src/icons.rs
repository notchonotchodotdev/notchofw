//! The Linux host's icon set (spec §10.5): each curated name's Lucide glyph (ISC licence, listed in
//! THIRD_PARTY_NOTICES through the simulator's `lucide` dependency, the same version) as outlines
//! the renderer strokes, as the simulator draws it, with no icon theme or SVG loader needed: `lucide.json` holds each name's SVG elements, written
//! from `apps/simulator`'s `lucide` package for the names in `generated/icons.json`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde_json::Value;

use notcho_hostkit::geometry::Point;
use notcho_hostkit::shape::Segment;

/// The side of the box a glyph is drawn in; a host scales it to the icon's `size`.
pub const VIEW_BOX: f64 = 24.0;
/// The width its outline is stroked at, in the box's units, with round caps and joins.
pub const STROKE_WIDTH: f64 = 2.0;

/// An icon's outline in the `VIEW_BOX`, stroked, and filled too when `filled`: `circle-filled`,
/// whose SF Symbol is solid where Lucide has only the outline.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub outline: Vec<Segment>,
    pub filled: bool,
}

/// `name`'s glyph; none for a name outside the curated set.
pub fn glyph(name: &str) -> Option<Glyph> {
    static GLYPHS: OnceLock<BTreeMap<String, Value>> = OnceLock::new();
    let glyphs = GLYPHS.get_or_init(|| {
        serde_json::from_str(include_str!("lucide.json")).expect("the bundled icons parse")
    });
    glyphs.get(name).map(|elements| Glyph {
        outline: outline(elements),
        filled: name == "circle-filled",
    })
}

/// The outline of SVG elements as Lucide writes them, `[[tag, {attribute: "number"}], …]`: `path`,
/// `circle`, `rect` and `line`. Anything else, or an element missing a number, draws nothing.
pub fn outline(elements: &Value) -> Vec<Segment> {
    let empty = Vec::new();
    let elements = elements.as_array().unwrap_or(&empty);
    elements
        .iter()
        .flat_map(|element| element_outline(element).unwrap_or_default())
        .collect()
}

fn element_outline(element: &Value) -> Option<Vec<Segment>> {
    let tag = element.get(0)?.as_str()?;
    let attrs = element.get(1)?;
    let n = |name: &str| attrs.get(name)?.as_str()?.parse::<f64>().ok();
    match tag {
        "path" => Some(path(attrs.get("d")?.as_str()?)),
        "circle" => Some(ellipse(Point::new(n("cx")?, n("cy")?), n("r")?)),
        "line" => Some(vec![
            Segment::Move(Point::new(n("x1")?, n("y1")?)),
            Segment::Line(Point::new(n("x2")?, n("y2")?)),
        ]),
        "rect" => {
            let (x, y, w, h) = (n("x")?, n("y")?, n("width")?, n("height")?);
            let (rx, ry) = (n("rx"), n("ry"));
            let rx = rx.or(ry).unwrap_or(0.0).min(w / 2.0);
            let ry = ry.or(Some(rx)).unwrap_or(0.0).min(h / 2.0);
            Some(rounded_rect(x, y, w, h, rx, ry))
        }
        _ => None,
    }
}

/// The share of a quarter circle's radius its Bézier's control points sit out.
const KAPPA: f64 = 0.552_284_749_830_793_6;

/// A circle of radius `r` round `c`, clockwise from its right in y-down coordinates.
fn ellipse(c: Point, r: f64) -> Vec<Segment> {
    let k = r * KAPPA;
    let at = |dx: f64, dy: f64| Point::new(c.x + dx, c.y + dy);
    vec![
        Segment::Move(at(r, 0.0)),
        Segment::Cubic(at(r, k), at(k, r), at(0.0, r)),
        Segment::Cubic(at(-k, r), at(-r, k), at(-r, 0.0)),
        Segment::Cubic(at(-r, -k), at(-k, -r), at(0.0, -r)),
        Segment::Cubic(at(k, -r), at(r, -k), at(r, 0.0)),
        Segment::Close,
    ]
}

/// A rectangle with corners `rx` by `ry`, clockwise from the end of its top-left corner.
fn rounded_rect(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Vec<Segment> {
    let p = Point::new;
    let (right, bottom) = (x + w, y + h);
    let (kx, ky) = (rx * (1.0 - KAPPA), ry * (1.0 - KAPPA));
    let round = rx.min(ry) > 0.0;
    let mut out = vec![Segment::Move(p(x + rx, y)), Segment::Line(p(right - rx, y))];
    let mut corner = |a: Point, b: Point, end: Point, line: Point| {
        if round {
            out.push(Segment::Cubic(a, b, end));
        }
        out.push(Segment::Line(line));
    };
    corner(
        p(right - kx, y),
        p(right, y + ky),
        p(right, y + ry),
        p(right, bottom - ry),
    );
    corner(
        p(right, bottom - ky),
        p(right - kx, bottom),
        p(right - rx, bottom),
        p(x + rx, bottom),
    );
    corner(
        p(x + kx, bottom),
        p(x, bottom - ky),
        p(x, bottom - ry),
        p(x, y + ry),
    );
    if round {
        out.push(Segment::Cubic(p(x, y + ky), p(x + kx, y), p(x + rx, y)));
    } else {
        out.pop();
    }
    out.push(Segment::Close);
    out
}

/// SVG path data as segments: every command, quadratics and arcs as cubics. It stops at the
/// first malformed command, as a browser draws a path up to its error.
pub fn path(d: &str) -> Vec<Segment> {
    let mut reader = Reader {
        text: d.as_bytes(),
        at: 0,
    };
    let mut out = Vec::new();
    let mut pen = Pen {
        at: ORIGIN,
        start: ORIGIN,
        cubic: None,
        quadratic: None,
    };
    let mut command = None;
    loop {
        reader.space();
        let Some(&next) = reader.text.get(reader.at) else {
            return out;
        };
        if next.is_ascii_alphabetic() {
            reader.at += 1;
            command = Some(next);
            if next.eq_ignore_ascii_case(&b'z') {
                pen.close(&mut out);
                continue;
            }
        }
        let Some(c) = command else { return out };
        if pen.command(c, &mut reader, &mut out).is_none() {
            return out;
        }
        // More coordinates after a move are lines.
        command = Some(match c {
            b'M' => b'L',
            b'm' => b'l',
            c => c,
        });
    }
}

const ORIGIN: Point = Point::new(0.0, 0.0);

/// Where the path is and what the last command left for a smooth one to mirror.
struct Pen {
    at: Point,
    start: Point,
    /// The last cubic's second control point, or quadratic's control point.
    cubic: Option<Point>,
    quadratic: Option<Point>,
}

impl Pen {
    fn close(&mut self, out: &mut Vec<Segment>) {
        out.push(Segment::Close);
        self.at = self.start;
        (self.cubic, self.quadratic) = (None, None);
    }

    fn command(&mut self, c: u8, r: &mut Reader, out: &mut Vec<Segment>) -> Option<()> {
        let relative = c.is_ascii_lowercase();
        let origin = if relative { self.at } else { ORIGIN };
        let point =
            |r: &mut Reader| Some(Point::new(origin.x + r.number()?, origin.y + r.number()?));
        let (cubic, quadratic) = (self.cubic.take(), self.quadratic.take());
        let mirror = |control: Option<Point>, at: Point| {
            control.map_or(at, |p| Point::new(2.0 * at.x - p.x, 2.0 * at.y - p.y))
        };
        let end = match c.to_ascii_uppercase() {
            b'M' => {
                let to = point(r)?;
                self.start = to;
                out.push(Segment::Move(to));
                to
            }
            b'L' => {
                let to = point(r)?;
                out.push(Segment::Line(to));
                to
            }
            b'H' => {
                let to = Point::new(origin.x + r.number()?, self.at.y);
                out.push(Segment::Line(to));
                to
            }
            b'V' => {
                let to = Point::new(self.at.x, origin.y + r.number()?);
                out.push(Segment::Line(to));
                to
            }
            b'C' | b'S' => {
                let a = if c.eq_ignore_ascii_case(&b'C') {
                    point(r)?
                } else {
                    mirror(cubic, self.at)
                };
                let (b, to) = (point(r)?, point(r)?);
                out.push(Segment::Cubic(a, b, to));
                self.cubic = Some(b);
                to
            }
            b'Q' | b'T' => {
                let q = if c.eq_ignore_ascii_case(&b'Q') {
                    point(r)?
                } else {
                    mirror(quadratic, self.at)
                };
                let to = point(r)?;
                let third = |from: Point| {
                    Point::new(
                        from.x + 2.0 / 3.0 * (q.x - from.x),
                        from.y + 2.0 / 3.0 * (q.y - from.y),
                    )
                };
                out.push(Segment::Cubic(third(self.at), third(to), to));
                self.quadratic = Some(q);
                to
            }
            b'A' => {
                let (rx, ry, rotation) = (r.number()?, r.number()?, r.number()?);
                let (large, sweep) = (r.flag()?, r.flag()?);
                let to = point(r)?;
                arc(out, self.at, to, rx, ry, rotation, large, sweep);
                to
            }
            _ => return None,
        };
        self.at = end;
        Some(())
    }
}

/// An elliptical arc from `from` to `to` as cubics, a quarter turn or less each (the SVG spec's
/// endpoint to centre conversion, F.6.5): radii too small to span the ends grow until they do, a
/// zero radius draws a line and ends that meet draw nothing.
#[allow(clippy::too_many_arguments)]
fn arc(
    out: &mut Vec<Segment>,
    from: Point,
    to: Point,
    rx: f64,
    ry: f64,
    rotation: f64,
    large: bool,
    sweep: bool,
) {
    if from == to {
        return;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx.min(ry) == 0.0 {
        out.push(Segment::Line(to));
        return;
    }
    let (sin, cos) = rotation.to_radians().sin_cos();
    let (dx, dy) = ((from.x - to.x) / 2.0, (from.y - to.y) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        (rx, ry) = (rx * lambda.sqrt(), ry * lambda.sqrt());
    }
    let numerator = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let sign = if large == sweep { -1.0 } else { 1.0 };
    let root = sign * (numerator / denominator).max(0.0).sqrt();
    let (cx1, cy1) = (root * rx * y1 / ry, -root * ry * x1 / rx);
    let centre = Point::new(
        cos * cx1 - sin * cy1 + (from.x + to.x) / 2.0,
        sin * cx1 + cos * cy1 + (from.y + to.y) / 2.0,
    );
    let angle = |ux: f64, uy: f64| uy.atan2(ux);
    let start = angle((x1 - cx1) / rx, (y1 - cy1) / ry);
    let mut delta = angle((-x1 - cx1) / rx, (-y1 - cy1) / ry) - start;
    let turn = std::f64::consts::TAU;
    if sweep && delta < 0.0 {
        delta += turn;
    } else if !sweep && delta > 0.0 {
        delta -= turn;
    }
    let pieces = (delta.abs() / (turn / 4.0) - 1e-9).ceil().max(1.0);
    let step = delta / pieces;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    // A point on the ellipse at `t`, and its derivative, in the drawing's coordinates.
    let at = |t: f64, scale: f64, derivative: bool| {
        let (s, c) = t.sin_cos();
        let (ex, ey) = if derivative {
            (-rx * s * scale, ry * c * scale)
        } else {
            (rx * c, ry * s)
        };
        let base = if derivative { ORIGIN } else { centre };
        Point::new(base.x + cos * ex - sin * ey, base.y + sin * ex + cos * ey)
    };
    for i in 0..pieces as usize {
        let (t1, t2) = (start + step * i as f64, start + step * (i + 1) as f64);
        let (p1, p2) = (at(t1, 1.0, false), at(t2, 1.0, false));
        let (d1, d2) = (at(t1, k, true), at(t2, k, true));
        let end = if i + 1 == pieces as usize { to } else { p2 };
        out.push(Segment::Cubic(
            Point::new(p1.x + d1.x, p1.y + d1.y),
            Point::new(p2.x - d2.x, p2.y - d2.y),
            end,
        ));
    }
}

/// Reads path data's numbers and flags.
struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    /// Skips whitespace and a comma.
    fn space(&mut self) {
        while self
            .text
            .get(self.at)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b',')
        {
            self.at += 1;
        }
    }

    /// An SVG number: a sign, digits with at most one point, and an exponent; none when what is
    /// there doesn't read as one.
    fn number(&mut self) -> Option<f64> {
        self.space();
        let start = self.at;
        let digits = |r: &mut Self| {
            while r.text.get(r.at).is_some_and(u8::is_ascii_digit) {
                r.at += 1;
            }
        };
        self.sign();
        digits(self);
        if self.text.get(self.at) == Some(&b'.') {
            self.at += 1;
            digits(self);
        }
        if matches!(self.text.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            self.sign();
            digits(self);
        }
        // Only ASCII was read.
        let text = std::str::from_utf8(&self.text[start..self.at]).unwrap_or_default();
        text.parse().ok()
    }

    fn sign(&mut self) {
        if matches!(self.text.get(self.at), Some(b'+' | b'-')) {
            self.at += 1;
        }
    }

    /// An arc flag: one `0` or `1`, which may run into what follows.
    fn flag(&mut self) -> Option<bool> {
        self.space();
        let flag = match self.text.get(self.at) {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return None,
        };
        self.at += 1;
        Some(flag)
    }
}
