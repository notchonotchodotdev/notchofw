//! `NotchShape`: hit testing, the outline and the input region's spans (spec §15.5, ADR 0026).
//! The hit-testing cases are `NotchoHostKit`'s `NotchShapeTests`.

use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::shape::{NotchShape, Segment, Span};

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

/// A compact notch with a 14 pt bottom radius and 8 pt concave ears at the top.
fn compact() -> NotchShape {
    NotchShape::new(Rect::new(600.0, 0.0, 300.0, 32.0), 8.0, 14.0)
}

fn check(shape: &NotchShape, cases: &[(Point, bool)]) {
    for (point, inside) in cases {
        assert_eq!(shape.contains(*point), *inside, "{point:?}");
    }
}

#[test]
fn points_on_and_near_the_edges() {
    check(
        &compact(),
        &[
            (p(750.0, 16.0), true),   // the middle
            (p(600.0, 0.0), true),    // the top-left corner: half-open, so in
            (p(600.0, 16.0), true),   // on the left edge
            (p(900.0, 16.0), false),  // on the right edge: out, as Rect::contains (spec §6.1)
            (p(750.0, 32.0), false),  // on the bottom edge
            (p(899.75, 16.0), true),  // just inside, fractional
            (p(599.75, 16.0), false), // just outside, beside the ear
            (p(750.0, -0.01), false), // above the top edge
        ],
    );
}

#[test]
fn the_bottom_corners_are_rounded() {
    check(
        &compact(),
        &[
            (p(601.0, 31.0), false), // the bottom-left corner, cut away by the radius
            (p(899.0, 31.0), false), // the bottom-right one
            (p(605.0, 27.0), true),  // inside the bottom-left arc
            (p(614.0, 32.0 - 14.0 - 0.5), true), // above where the arc starts
            (p(750.0, 31.0), true),  // the bottom edge's straight part, between the arcs
            (p(600.0, 18.0), true),  // exactly on the arc: in
            (p(895.0, 27.0), true),  // inside the bottom-right arc
        ],
    );
}

#[test]
fn the_top_corners_are_concave_ears() {
    check(
        &compact(),
        &[
            (p(599.0, 0.5), true),  // the ear joins the screen edge
            (p(592.0, 0.0), true),  // exactly on the ear's arc, where it meets the screen edge: in
            (p(901.0, 0.5), true),  // the right ear, by the body
            (p(593.0, 7.0), false), // the concave cut-out under the left ear
            (p(906.0, 7.0), false), // under the right ear
            (p(907.0, 0.5), false), // the right ear's thin outer tip, under its curve
            (p(900.0, 0.5), true),  // the right ear starts where the body's half-open edge stops
            (p(908.0, 0.0), false), // and ends half-open too
            (p(591.9, 0.0), false), // beyond the ear
            (p(599.0, 8.0), false), // below the ear, beside the body
            (p(901.0, 8.0), false), // below the right ear
        ],
    );
}

/// Radius 10 puts whole points exactly on the arcs (6-8-10 triangles): the arcs are in.
#[test]
fn points_exactly_on_an_arc_are_in() {
    let shape = NotchShape::new(Rect::new(0.0, 0.0, 100.0, 40.0), 10.0, 10.0);
    for point in [p(4.0, 38.0), p(96.0, 38.0), p(-4.0, 2.0), p(104.0, 2.0)] {
        assert!(shape.contains(point), "{point:?}");
    }
}

#[test]
fn without_radii_it_is_the_frame() {
    let plain = NotchShape::new(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, 0.0);
    assert!(plain.contains(p(0.0, 9.99)));
    assert!(plain.contains(p(9.99, 9.99)));
    assert!(!plain.contains(p(-0.01, 0.0)));
}

/// Radii the drawing could not honour are clamped the same way for hit testing.
#[test]
fn radii_are_clamped_to_the_frame() {
    let pill = NotchShape::new(Rect::new(0.0, 0.0, 20.0, 100.0), -5.0, 500.0);
    assert_eq!((pill.top(), pill.bottom()), (0.0, 10.0));
    let flat = NotchShape::new(Rect::new(0.0, 0.0, 100.0, 4.0), 50.0, 50.0);
    assert_eq!(flat.top(), 4.0);
    assert_eq!(flat.bottom(), 0.0, "the ears' curves take the whole height");
    let shared = NotchShape::new(Rect::new(0.0, 0.0, 100.0, 32.0), 20.0, 14.0);
    assert_eq!(
        shared.bottom(),
        12.0,
        "the bottom corners get what the ears leave of the sides"
    );
    assert_eq!(shared.frame(), Rect::new(0.0, 0.0, 100.0, 32.0));
}

/// Not-a-number radii draw nothing round, rather than poisoning every comparison.
#[test]
fn radii_that_are_not_numbers_are_zero() {
    let shape = NotchShape::new(Rect::new(0.0, 0.0, 100.0, 32.0), f64::NAN, f64::NAN);
    assert_eq!((shape.top(), shape.bottom()), (0.0, 0.0));
}

// The outline.

/// The outline flattened to a polygon: each cubic in 64 steps.
fn polygon(shape: &NotchShape) -> Vec<Point> {
    let mut points = Vec::new();
    let mut at = p(f64::NAN, f64::NAN);
    for segment in shape.outline() {
        match segment {
            Segment::Move(to) | Segment::Line(to) => {
                points.push(to);
                at = to;
            }
            Segment::Cubic(c1, c2, to) => {
                for i in 1..=64 {
                    let t = f64::from(i) / 64.0;
                    let u = 1.0 - t;
                    let mix = |a: f64, b: f64, c: f64, d: f64| {
                        u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
                    };
                    points.push(p(mix(at.x, c1.x, c2.x, to.x), mix(at.y, c1.y, c2.y, to.y)));
                }
                at = to;
            }
            Segment::Close => {}
        }
    }
    points
}

fn bounds(points: &[Point]) -> Rect {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for point in points {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Even-odd, as a renderer fills.
fn fills(polygon: &[Point], point: Point) -> bool {
    let mut inside = false;
    for (i, a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        if (a.y > point.y) != (b.y > point.y)
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
    }
    inside
}

fn roughly(a: Rect, b: Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.width - b.width, a.height - b.height]
        .iter()
        .all(|d| d.abs() < 1e-9)
}

/// The outline the window fills: the body with its rounded bottom, and an ear outside each top
/// corner reaching to the screen edge, clockwise from the left ear's tip and closed.
#[test]
fn the_outline_spans_the_body_and_its_ears() {
    let shape = NotchShape::new(Rect::new(100.0, 0.0, 200.0, 40.0), 10.0, 14.0);
    let outline = shape.outline();
    assert_eq!(outline.first(), Some(&Segment::Move(p(90.0, 0.0))));
    assert_eq!(outline.last(), Some(&Segment::Close));
    assert!(roughly(
        bounds(&polygon(&shape)),
        Rect::new(90.0, 0.0, 220.0, 40.0)
    ));
}

/// Each corner is a quarter circle as a cubic, its control points 0.5523 of the radius along
/// the tangents: the bottom-right corner of a 10 pt radius.
#[test]
fn each_corner_is_a_quarter_circle_cubic() {
    let shape = NotchShape::new(Rect::new(0.0, 0.0, 100.0, 40.0), 0.0, 10.0);
    let k = 0.552_284_749_830_793_4 * 10.0;
    assert!(shape.outline().contains(&Segment::Cubic(
        p(100.0, 30.0 + k),
        p(90.0 + k, 40.0),
        p(90.0, 40.0)
    )));
    assert!(shape.outline().contains(&Segment::Line(p(100.0, 30.0))));
    // The right ear: in from its tip along the screen edge, out down the body's side.
    let eared = NotchShape::new(Rect::new(0.0, 0.0, 100.0, 40.0), 10.0, 0.0);
    assert!(eared.outline().contains(&Segment::Cubic(
        p(110.0 - k, 0.0),
        p(100.0, 10.0 - k),
        p(100.0, 10.0)
    )));
}

/// The outline and hit testing agree away from the arcs.
#[test]
fn the_outline_matches_hit_testing() {
    let shape = NotchShape::new(Rect::new(100.0, 0.0, 200.0, 40.0), 10.0, 14.0);
    let polygon = polygon(&shape);
    for (point, inside) in [
        (p(200.0, 20.0), true),  // the body
        (p(99.0, 0.5), true),    // the left ear, at the screen edge
        (p(301.0, 0.5), true),   // the right ear
        (p(95.0, 8.0), false),   // cut out of the left ear
        (p(305.0, 8.0), false),  // cut out of the right ear
        (p(101.0, 39.0), false), // the rounded-off bottom-left corner
        (p(299.0, 39.0), false), // the rounded-off bottom-right corner
        (p(200.0, 39.5), true),  // the bottom edge between the corners
    ] {
        assert_eq!(fills(&polygon, point), inside, "outline at {point:?}");
        assert_eq!(shape.contains(point), inside, "hit test at {point:?}");
    }
}

#[test]
fn without_radii_the_outline_is_the_frame() {
    let plain = NotchShape::new(Rect::new(10.0, 0.0, 50.0, 30.0), 0.0, 0.0);
    let polygon = polygon(&plain);
    assert!(roughly(bounds(&polygon), plain.frame()));
    assert!(fills(&polygon, p(10.5, 29.5)));
}

// The input region: rows of pixel spans, rounded outward (ADR 0026).

fn spans_of(shape: &NotchShape, scale: f64) -> Vec<(i32, i32, i32)> {
    shape
        .spans(scale)
        .into_iter()
        .map(|Span { row, start, end }| (row, start, end))
        .collect()
}

#[test]
fn a_shape_without_radii_is_one_span_per_row() {
    let plain = NotchShape::new(Rect::new(10.0, 0.0, 50.0, 3.0), 0.0, 0.0);
    assert_eq!(
        spans_of(&plain, 1.0),
        [(0, 10, 60), (1, 10, 60), (2, 10, 60)]
    );
    assert_eq!(
        spans_of(&plain, 2.0).len(),
        6,
        "at 2x each point is two rows"
    );
    assert_eq!(spans_of(&plain, 2.0)[5], (5, 20, 120));
}

/// A pixel any part of which the shape touches is in: fractional edges round outward, and a
/// half-open right or bottom edge on a pixel boundary takes no extra pixel.
#[test]
fn fractional_edges_round_outward() {
    let shape = NotchShape::new(Rect::new(10.25, 0.5, 20.5, 1.25), 0.0, 0.0);
    assert_eq!(spans_of(&shape, 1.0), [(0, 10, 31), (1, 10, 31)]);
    let exact = NotchShape::new(Rect::new(1.0, 0.0, 2.0, 1.0), 0.0, 0.0);
    assert_eq!(spans_of(&exact, 1.0), [(0, 1, 3)]);
    assert_eq!(
        spans_of(&exact, 1.5),
        [(0, 1, 5), (1, 1, 5)],
        "1.5 to 4.5 px"
    );
}

/// Every pixel whose centre the hit test takes is in the region, and every pixel in it touches
/// the shape: the region covers the shape, at most a pixel wider at each edge.
#[test]
fn the_spans_cover_the_hit_test() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let shape = compact();
        let spans = shape.spans(scale);
        let first = spans[0].row;
        for (i, span) in spans.iter().enumerate() {
            assert_eq!(
                span.row,
                first + i as i32,
                "rows are contiguous, top to bottom"
            );
        }
        for row in first - 1..=spans.last().unwrap().row + 1 {
            for x in 580 * scale as i32..920 * scale as i32 + 1 {
                let centre = p((f64::from(x) + 0.5) / scale, (f64::from(row) + 0.5) / scale);
                let covered = spans
                    .iter()
                    .any(|s| s.row == row && (s.start..s.end).contains(&x));
                if shape.contains(centre) {
                    assert!(
                        covered,
                        "{scale}x: pixel {x},{row} is hit but not in the region"
                    );
                }
            }
        }
    }
}

/// The ears widen the top rows and the rounded corners narrow the bottom ones.
#[test]
fn the_ears_and_corners_shape_the_rows() {
    let spans = spans_of(&compact(), 1.0);
    assert_eq!(spans.len(), 32);
    assert_eq!(spans[0], (0, 592, 908), "the top row takes the ears' tips");
    assert_eq!(spans[16], (16, 600, 900), "the body alone");
    assert_eq!(spans[31].0, 31);
    assert!(
        spans[31].1 > 600 && spans[31].2 < 900,
        "the bottom row is rounded in"
    );
    // Each row is as wide as the shape at the row's top: the widest point inside it.
    assert_eq!(
        spans[1],
        (1, 595, 905),
        "1 pt down the ears reach 595.87 and 904.13"
    );
    assert_eq!(spans[7].1, 599, "7 pt down the ear still reaches 599.94");
    assert_eq!(spans[8].1, 600, "below the ears, the body");
}

#[test]
fn an_empty_shape_has_no_spans() {
    for frame in [
        Rect::new(10.0, 0.0, 0.0, 30.0),
        Rect::new(10.0, 0.0, 30.0, 0.0),
    ] {
        assert!(NotchShape::new(frame, 0.0, 0.0).spans(1.0).is_empty());
    }
}

/// The rows of a shape whose top is below a pixel boundary start at the pixel it is in.
#[test]
fn rows_start_at_the_pixel_holding_the_top_edge() {
    let shape = NotchShape::new(Rect::new(0.0, 10.5, 4.0, 2.0), 0.0, 0.0);
    assert_eq!(spans_of(&shape, 1.0), [(10, 0, 4), (11, 0, 4), (12, 0, 4)]);
    let rows: Vec<i32> = spans_of(&shape, 2.0).iter().map(|s| s.0).collect();
    assert_eq!(rows, [21, 22, 23, 24], "21 to 25 px at 2x");
}
