//! The Linux host's icon set (spec §10.5): each curated name's Lucide glyph as outlines a host strokes,
//! as the simulator draws it.

use notcho_hostkit::geometry::Point;
use notcho_hostkit::shape::Segment::{self, Close, Cubic, Line, Move};
use notcho_linux::icons::{Glyph, glyph, outline, path};
use notcho_protocol::component::IconName;

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9
}

/// Where each segment ends.
fn ends(segments: &[Segment]) -> Vec<Option<Point>> {
    segments
        .iter()
        .map(|s| match *s {
            Move(p) | Line(p) | Cubic(_, _, p) => Some(p),
            Close => None,
        })
        .collect()
}

#[test]
fn every_curated_icon_has_a_glyph() {
    for (name, _, _) in IconName::SYMBOLS {
        let glyph = glyph(name).unwrap_or_else(|| panic!("{name}"));
        assert!(matches!(glyph.outline.first(), Some(Move(_))), "{name}");
    }
}

#[test]
fn a_name_outside_the_set_has_none() {
    assert_eq!(glyph("not-an-icon"), None);
}

#[test]
fn only_the_filled_circle_is_filled() {
    assert!(glyph("circle-filled").unwrap().filled);
    assert!(!glyph("circle").unwrap().filled);
}

#[test]
fn a_circle_is_four_quarter_arcs_from_its_right() {
    // `circle`: Lucide's <circle cx="12" cy="12" r="10"/>.
    let Glyph { outline, .. } = glyph("circle").unwrap();
    assert_eq!(outline.len(), 6);
    assert_eq!(
        ends(&outline),
        [
            Some(p(22.0, 12.0)),
            Some(p(12.0, 22.0)),
            Some(p(2.0, 12.0)),
            Some(p(12.0, 2.0)),
            Some(p(22.0, 12.0)),
            None
        ]
    );
    let Cubic(a, b, _) = outline[1] else { panic!() };
    let k = 10.0 * 0.552_284_749_830_793_6;
    assert!(near(a, p(22.0, 12.0 + k)) && near(b, p(12.0 + k, 22.0)));
}

#[test]
fn a_rounded_rect_runs_clockwise_from_its_top_left_corner() {
    // `stop`: <rect width="18" height="18" x="3" y="3" rx="2"/>.
    let Glyph { outline, .. } = glyph("stop").unwrap();
    let points: Vec<_> = ends(&outline);
    assert_eq!(
        points,
        [
            Some(p(5.0, 3.0)),
            Some(p(19.0, 3.0)),
            Some(p(21.0, 5.0)),
            Some(p(21.0, 19.0)),
            Some(p(19.0, 21.0)),
            Some(p(5.0, 21.0)),
            Some(p(3.0, 19.0)),
            Some(p(3.0, 5.0)),
            Some(p(5.0, 3.0)),
            None
        ]
    );
}

#[test]
fn a_rect_takes_its_radii_apart_held_to_half_its_sides() {
    let rect =
        |attrs: &str| outline(&serde_json::from_str(&format!(r#"[["rect",{attrs}]]"#)).unwrap());
    let ry_only = rect(r#"{"x":"0","y":"0","width":"10","height":"4","ry":"1"}"#);
    assert_eq!(ry_only[0], Move(p(1.0, 0.0)));
    assert_eq!(ends(&ry_only)[2], Some(p(10.0, 1.0)));
    let held = rect(r#"{"x":"0","y":"0","width":"10","height":"4","rx":"8","ry":"8"}"#);
    assert_eq!(held[0], Move(p(5.0, 0.0)));
    assert_eq!(ends(&held)[2], Some(p(10.0, 2.0)));
    let square = rect(r#"{"x":"1","y":"1","width":"2","height":"2"}"#);
    assert_eq!(
        square,
        [
            Move(p(1.0, 1.0)),
            Line(p(3.0, 1.0)),
            Line(p(3.0, 3.0)),
            Line(p(1.0, 3.0)),
            Close
        ]
    );
}

#[test]
fn a_line_is_a_move_and_a_line() {
    // `timer`: <line x1="10" x2="14" y1="2" y2="2"/> first.
    let Glyph { outline, .. } = glyph("timer").unwrap();
    assert_eq!(outline[..2], [Move(p(10.0, 2.0)), Line(p(14.0, 2.0))]);
}

#[test]
fn an_unknown_element_or_a_missing_number_draws_nothing() {
    let parse = |json: &str| outline(&serde_json::from_str(json).unwrap());
    assert!(parse(r#"[["ellipse",{"cx":"1"}]]"#).is_empty());
    assert!(parse(r#"[["circle",{"cx":"1","cy":"x","r":"1"}]]"#).is_empty());
    assert!(parse(r#"[["line",{"x1":"1"}]]"#).is_empty());
    assert!(parse(r#"[["path",{}]]"#).is_empty());
    assert!(parse(r#"{}"#).is_empty());
    assert!(path("").is_empty());
}

#[test]
fn absolute_and_relative_lines_and_closes() {
    assert_eq!(
        path("M1 2L3 4H5V6l1 1h1v1zm2 2"),
        [
            Move(p(1.0, 2.0)),
            Line(p(3.0, 4.0)),
            Line(p(5.0, 4.0)),
            Line(p(5.0, 6.0)),
            Line(p(6.0, 7.0)),
            Line(p(7.0, 7.0)),
            Line(p(7.0, 8.0)),
            Close,
            // After a close, a relative move starts from the subpath's start.
            Move(p(3.0, 4.0)),
        ]
    );
}

#[test]
fn coordinates_after_a_move_are_lines_and_numbers_pack() {
    assert_eq!(
        path("m1 1 2 2-.5.5 1e1-1E-1 Z"),
        [
            Move(p(1.0, 1.0)),
            Line(p(3.0, 3.0)),
            Line(p(2.5, 3.5)),
            Line(p(12.5, 3.4)),
            Close
        ]
    );
    assert_eq!(
        path("M0 0 1 1 L 2,2 3 3"),
        [
            Move(p(0.0, 0.0)),
            Line(p(1.0, 1.0)),
            Line(p(2.0, 2.0)),
            Line(p(3.0, 3.0))
        ]
    );
}

#[test]
fn cubics_and_their_smooth_continuations() {
    assert_eq!(
        path("M0 0C1 0 2 1 2 2S3 4 4 4c1 0 1 1 1 1s1 0 1 1"),
        [
            Move(p(0.0, 0.0)),
            Cubic(p(1.0, 0.0), p(2.0, 1.0), p(2.0, 2.0)),
            // Its first control point mirrors the last one's.
            Cubic(p(2.0, 3.0), p(3.0, 4.0), p(4.0, 4.0)),
            Cubic(p(5.0, 4.0), p(5.0, 5.0), p(5.0, 5.0)),
            Cubic(p(5.0, 5.0), p(6.0, 5.0), p(6.0, 6.0)),
        ]
    );
    // After anything but a cubic, a smooth cubic's first control point is the current point.
    assert_eq!(
        path("M1 1S2 2 3 3"),
        [
            Move(p(1.0, 1.0)),
            Cubic(p(1.0, 1.0), p(2.0, 2.0), p(3.0, 3.0))
        ]
    );
}

#[test]
fn quadratics_become_cubics() {
    assert_eq!(
        path("M0 0Q3 3 6 0T12 0q3-3 6 0t6 0"),
        [
            Move(p(0.0, 0.0)),
            Cubic(p(2.0, 2.0), p(4.0, 2.0), p(6.0, 0.0)),
            // Its control point mirrors the last one's: (9, -3).
            Cubic(p(8.0, -2.0), p(10.0, -2.0), p(12.0, 0.0)),
            Cubic(p(14.0, -2.0), p(16.0, -2.0), p(18.0, 0.0)),
            Cubic(p(20.0, 2.0), p(22.0, 2.0), p(24.0, 0.0)),
        ]
    );
    // After anything but a quadratic, a smooth one's control point is the current point.
    assert_eq!(
        path("M0 0T3 0"),
        [
            Move(p(0.0, 0.0)),
            Cubic(p(0.0, 0.0), p(1.0, 0.0), p(3.0, 0.0))
        ]
    );
}

#[test]
fn a_quarter_arc_is_one_cubic() {
    // Clockwise (sweep 1) from the top of a circle of radius 2 round (2, 2) to its right.
    let arc = path("M2 0A2 2 0 0 1 4 2");
    assert_eq!(arc.len(), 2);
    let Cubic(a, b, end) = arc[1] else { panic!() };
    let k = 2.0 * 0.552_284_749_830_793_6;
    assert!(near(a, p(2.0 + k, 0.0)), "{a:?}");
    assert!(near(b, p(4.0, 2.0 - k)), "{b:?}");
    assert!(near(end, p(4.0, 2.0)));
}

#[test]
fn a_half_arc_splits_in_two_and_the_large_flag_and_sweep_pick_the_side() {
    // A half circle, counter-clockwise: through (2, 4) below the chord? No: sweep 0 from (0, 2) to
    // (4, 2) goes round through the bottom in y-down coordinates.
    let half = path("M0 2a2 2 0 0 0 4 0");
    assert_eq!(half.len(), 3);
    assert!(near(ends(&half)[1].unwrap(), p(2.0, 4.0)));
    let other = path("M0 2a2 2 0 0 1 4 0");
    assert!(near(ends(&other)[1].unwrap(), p(2.0, 0.0)));
    // The large arc of a circle through two points a quarter apart: three quarters.
    let large = path("M2 0a2 2 0 1 1 2 2");
    assert_eq!(large.len(), 4);
    // Packed flags.
    assert_eq!(path("M2 0a2 2 0 1 1 2 2"), path("M2 0a2 2 0 112 2"));
}

#[test]
fn an_arc_too_small_for_its_ends_grows_and_a_flat_one_is_a_line() {
    // Radius 1 can't span 4: scaled up to 2, a half circle.
    let grown = path("M0 0A1 1 0 0 1 4 0");
    assert_eq!(grown.len(), 3);
    assert!(near(ends(&grown)[1].unwrap(), p(2.0, -2.0)));
    assert_eq!(
        path("M0 0A0 2 0 0 1 4 0"),
        [Move(p(0.0, 0.0)), Line(p(4.0, 0.0))]
    );
    // Ending where it starts, it draws nothing.
    assert_eq!(path("M1 1A2 2 0 0 1 1 1"), [Move(p(1.0, 1.0))]);
}

#[test]
fn a_rotated_ellipse_arc_ends_where_it_says() {
    let arc = path("M0 0A4 2 30 0 1 4 1");
    assert!(near(ends(&arc).last().unwrap().unwrap(), p(4.0, 1.0)));
    let negative = path("M0 0A-4 -2 30 0 1 4 1");
    assert_eq!(arc, negative);
}

#[test]
fn a_malformed_path_stops_at_the_first_error() {
    assert_eq!(path("M1 1L2"), [Move(p(1.0, 1.0))]);
    assert_eq!(path("M1 1X2 2"), [Move(p(1.0, 1.0))]);
    assert_eq!(path("M1 1A1 1 0 2 1 3 3"), [Move(p(1.0, 1.0))]);
    assert_eq!(path("M1 1L2 -"), [Move(p(1.0, 1.0))]);
    assert_eq!(path("M1 1L2 ."), [Move(p(1.0, 1.0))]);
    assert_eq!(path("M1 1L2 1e"), [Move(p(1.0, 1.0))]);
    // Numbers before any command.
    assert!(path("1 2").is_empty());
}

/// A point `t` of the way along a cubic from `from`.
fn bezier(from: Point, a: Point, b: Point, to: Point, t: f64) -> Point {
    let u = 1.0 - t;
    let mix = |p: f64, q: f64, r: f64, s: f64| {
        u * u * u * p + 3.0 * u * u * t * q + 3.0 * u * t * t * r + t * t * t * s
    };
    Point::new(mix(from.x, a.x, b.x, to.x), mix(from.y, a.y, b.y, to.y))
}

/// The point at angle `theta` (degrees) of an ellipse round `c` with radii `rx`, `ry`, turned
/// `rotation` degrees.
fn ellipse_point(c: Point, rx: f64, ry: f64, rotation: f64, theta: f64) -> Point {
    let (sin, cos) = rotation.to_radians().sin_cos();
    let (ts, tc) = theta.to_radians().sin_cos();
    let (x, y) = (rx * tc, ry * ts);
    Point::new(c.x + cos * x - sin * y, c.y + sin * x + cos * y)
}

/// Every cubic of `outline` (after its move) stays on the ellipse: its points a quarter, half and
/// three quarters along, within a hundredth of the radius.
fn on_ellipse(outline: &[Segment], c: Point, rx: f64, ry: f64, rotation: f64) -> bool {
    let (sin, cos) = rotation.to_radians().sin_cos();
    let mut at = match outline[0] {
        Move(p) => p,
        _ => panic!(),
    };
    outline[1..].iter().all(|s| {
        let Cubic(a, b, to) = *s else { return false };
        let fits = [0.25, 0.5, 0.75].iter().all(|&t| {
            let p = bezier(at, a, b, to, t);
            let (dx, dy) = (p.x - c.x, p.y - c.y);
            let (x, y) = (cos * dx + sin * dy, -sin * dx + cos * dy);
            ((x / rx).powi(2) + (y / ry).powi(2) - 1.0).abs() < 0.01
        });
        at = to;
        fits
    })
}

#[test]
fn a_turned_ellipse_arc_runs_along_its_ellipse_the_way_its_flags_say() {
    let c = Point::new(10.0, 10.0);
    let (rx, ry, rotation) = (4.0, 2.0, 30.0);
    // From 30° round the ellipse.
    let from = ellipse_point(c, rx, ry, rotation, 30.0);
    let arc = |theta: f64, large: u8, sweep: u8| {
        let to = ellipse_point(c, rx, ry, rotation, theta);
        path(&format!(
            "M{} {}A{rx} {ry} {rotation} {large} {sweep} {} {}",
            from.x, from.y, to.x, to.y
        ))
    };
    // Clockwise (y down) the long way to 230°: three pieces, through 96.7° and 163.3°.
    let long = arc(230.0, 1, 1);
    assert_eq!(long.len(), 4);
    assert!(on_ellipse(&long, c, rx, ry, rotation));
    assert!(near(
        ends(&long)[1].unwrap(),
        ellipse_point(c, rx, ry, rotation, 30.0 + 200.0 / 3.0)
    ));
    // Counter-clockwise the short way to -70° (290°): two pieces, through -20°.
    let short = arc(290.0, 0, 0);
    assert_eq!(short.len(), 3);
    assert!(on_ellipse(&short, c, rx, ry, rotation));
    assert!(near(
        ends(&short)[1].unwrap(),
        ellipse_point(c, rx, ry, rotation, -20.0)
    ));
    // Counter-clockwise the long way to 90°: 300° in four pieces, through -45°.
    let around = arc(90.0, 1, 0);
    assert_eq!(around.len(), 5);
    assert!(on_ellipse(&around, c, rx, ry, rotation));
    assert!(near(
        ends(&around)[1].unwrap(),
        ellipse_point(c, rx, ry, rotation, -45.0)
    ));
    // Clockwise the short way to 90°: one piece.
    let quick = arc(90.0, 0, 1);
    assert_eq!(quick.len(), 2);
    assert!(on_ellipse(&quick, c, rx, ry, rotation));
}

#[test]
fn radii_too_small_grow_to_the_ellipse_through_both_ends() {
    // Radii 1 and 0.5 turned 90°, between ends 4 apart along y: grown twofold, a half ellipse.
    let grown = path("M0 0A1 0.5 90 0 1 0 4");
    assert!(on_ellipse(&grown, Point::new(0.0, 2.0), 2.0, 1.0, 90.0));
    // Clockwise (y down) from the top to the bottom: through the right.
    assert!(near(ends(&grown)[1].unwrap(), Point::new(1.0, 2.0)));
    // A circle of radius 1 between ends 5 apart on a slant: radius 2.5 round their middle.
    let slanted = path("M0 0A1 1 0 0 1 3 4");
    assert!(on_ellipse(&slanted, Point::new(1.5, 2.0), 2.5, 2.5, 0.0));
}

#[test]
fn a_rounded_rects_corners_are_quarter_ellipses() {
    let Glyph { outline, .. } = glyph("stop").unwrap();
    // <rect x="3" y="3" width="18" height="18" rx="2"/>.
    let corners: Vec<_> = outline
        .iter()
        .filter_map(|s| match *s {
            Cubic(a, b, _) => Some((a, b)),
            _ => None,
        })
        .collect();
    let k = 2.0 * (1.0 - 0.552_284_749_830_793_6);
    let expected = [
        (p(21.0 - k, 3.0), p(21.0, 3.0 + k)),
        (p(21.0, 21.0 - k), p(21.0 - k, 21.0)),
        (p(3.0 + k, 21.0), p(3.0, 21.0 - k)),
        (p(3.0, 3.0 + k), p(3.0 + k, 3.0)),
    ];
    assert_eq!(corners.len(), 4);
    for ((a, b), (ea, eb)) in corners.iter().zip(expected) {
        assert!(near(*a, ea) && near(*b, eb), "{a:?} {b:?}");
    }
}

#[test]
fn a_quadratic_away_from_the_origin_keeps_its_place() {
    assert_eq!(
        path("M0 1Q3 4 6 1"),
        [
            Move(p(0.0, 1.0)),
            Cubic(p(2.0, 3.0), p(4.0, 3.0), p(6.0, 1.0))
        ]
    );
}
