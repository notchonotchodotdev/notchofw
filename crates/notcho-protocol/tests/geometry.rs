//! Geometry types (spec §6.1): points, top-left origin, y down.

use notcho_protocol::geometry::{DisplayId, DisplayInfo, GeometryError, Point, Rect, Size};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h).unwrap()
}

fn pt(x: f64, y: f64) -> Point {
    Point::new(x, y).unwrap()
}

fn display(
    bounds: Rect,
    scale: f64,
    notch: Option<Rect>,
    menu_bar_height: f64,
) -> Result<DisplayInfo, GeometryError> {
    DisplayInfo::new(
        DisplayId::new("37D8832A-2D66-02CA-B9F7-8F30A301B230").unwrap(),
        bounds,
        scale,
        notch,
        menu_bar_height,
        true,
    )
}

#[test]
fn point_and_size_keep_their_values() {
    let p = pt(-3.5, 7.0);
    assert_eq!((p.x(), p.y()), (-3.5, 7.0));
    let s = Size::new(10.0, 4.0).unwrap();
    assert_eq!((s.width(), s.height()), (10.0, 4.0));
}

#[test]
fn nan_and_infinity_are_rejected_at_construction() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(Point::new(bad, 0.0), Err(GeometryError::NotFinite));
        assert_eq!(Point::new(0.0, bad), Err(GeometryError::NotFinite));
        assert_eq!(Size::new(bad, 1.0), Err(GeometryError::NotFinite));
        assert_eq!(Size::new(1.0, bad), Err(GeometryError::NotFinite));
        assert_eq!(Rect::new(bad, 0.0, 1.0, 1.0), Err(GeometryError::NotFinite));
        assert_eq!(Rect::new(0.0, bad, 1.0, 1.0), Err(GeometryError::NotFinite));
        assert_eq!(Rect::new(0.0, 0.0, bad, 1.0), Err(GeometryError::NotFinite));
        assert_eq!(Rect::new(0.0, 0.0, 1.0, bad), Err(GeometryError::NotFinite));
    }
}

#[test]
fn negative_sizes_are_rejected() {
    assert_eq!(Size::new(-1.0, 1.0), Err(GeometryError::NegativeSize));
    assert_eq!(Size::new(1.0, -0.5), Err(GeometryError::NegativeSize));
    assert_eq!(
        Rect::new(0.0, 0.0, -1.0, 1.0),
        Err(GeometryError::NegativeSize)
    );
}

#[test]
fn negative_zero_size_is_zero() {
    assert!(Size::new(-0.0, -0.0).is_ok());
}

#[test]
fn rect_exposes_origin_size_and_edges() {
    let r = rect(-1440.0, -900.0, 1440.0, 900.0); // a display above and left of the primary
    assert_eq!(r.origin(), pt(-1440.0, -900.0));
    assert_eq!(r.size(), Size::new(1440.0, 900.0).unwrap());
    assert_eq!(
        (r.x(), r.y(), r.width(), r.height()),
        (-1440.0, -900.0, 1440.0, 900.0)
    );
    assert_eq!((r.max_x(), r.max_y()), (0.0, 0.0));
    assert_eq!(Rect::from_origin_size(r.origin(), r.size()), r);
}

#[test]
fn zero_size_rects_are_empty_and_contain_no_point() {
    for r in [
        rect(5.0, 5.0, 0.0, 0.0),
        rect(5.0, 5.0, 10.0, 0.0),
        rect(5.0, 5.0, 0.0, 10.0),
    ] {
        assert!(r.is_empty());
        assert!(!r.contains(pt(5.0, 5.0)));
    }
    assert!(!rect(0.0, 0.0, 1.0, 1.0).is_empty());
}

#[test]
fn contains_is_half_open_so_adjacent_rects_never_share_a_point() {
    let r = rect(0.0, 0.0, 10.0, 20.0);
    assert!(r.contains(pt(0.0, 0.0)), "top-left corner is inside");
    assert!(r.contains(pt(9.999, 19.999)));
    assert!(!r.contains(pt(10.0, 5.0)), "right edge is outside");
    assert!(!r.contains(pt(5.0, 20.0)), "bottom edge is outside");
    assert!(!r.contains(pt(-0.001, 5.0)));
    assert!(!r.contains(pt(5.0, -0.001)));
    let right = rect(10.0, 0.0, 10.0, 20.0);
    assert!(
        right.contains(pt(10.0, 5.0)),
        "the shared edge belongs to exactly one rect"
    );
}

#[test]
fn contains_works_with_negative_origins() {
    let left = rect(-1920.0, 100.0, 1920.0, 1080.0);
    assert!(left.contains(pt(-1.0, 100.0)));
    assert!(!left.contains(pt(0.0, 100.0)));
}

#[test]
fn contains_rect_includes_edges() {
    let r = rect(0.0, 0.0, 10.0, 10.0);
    assert!(r.contains_rect(r), "a rect contains itself");
    assert!(
        r.contains_rect(rect(0.0, 0.0, 10.0, 5.0)),
        "flush with three edges"
    );
    assert!(
        r.contains_rect(rect(10.0, 10.0, 0.0, 0.0)),
        "an empty rect on the far corner"
    );
    assert!(!r.contains_rect(rect(0.0, 0.0, 10.001, 5.0)));
    assert!(!r.contains_rect(rect(-0.001, 0.0, 5.0, 5.0)));
    assert!(!r.contains_rect(rect(0.0, -0.001, 5.0, 5.0)));
    assert!(!r.contains_rect(rect(0.0, 0.0, 5.0, 10.001)));
}

#[test]
fn intersection_of_overlapping_rects() {
    assert_eq!(
        rect(0.0, 2.0, 10.0, 10.0).intersection(rect(1.0, 4.0, 3.0, 20.0)),
        Some(rect(1.0, 4.0, 3.0, 8.0)),
        "an overlap away from the origin"
    );
    let a = rect(0.0, 0.0, 10.0, 10.0);
    let b = rect(5.0, -5.0, 10.0, 10.0);
    assert_eq!(a.intersection(b), Some(rect(5.0, 0.0, 5.0, 5.0)));
    assert_eq!(b.intersection(a), Some(rect(5.0, 0.0, 5.0, 5.0)));
    assert_eq!(a.intersection(a), Some(a));
    assert!(a.intersects(b));
}

#[test]
fn rects_touching_exactly_on_an_edge_do_not_intersect() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    for b in [
        rect(10.0, 0.0, 5.0, 5.0),
        rect(0.0, 10.0, 5.0, 5.0),
        rect(-5.0, 0.0, 5.0, 5.0),
        rect(0.0, -5.0, 5.0, 5.0),
        rect(10.0, 10.0, 5.0, 5.0),
    ] {
        assert_eq!(a.intersection(b), None, "{b:?}");
        assert!(!a.intersects(b));
    }
}

#[test]
fn disjoint_and_empty_rects_do_not_intersect() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    assert_eq!(a.intersection(rect(20.0, 20.0, 5.0, 5.0)), None);
    assert_eq!(
        a.intersection(rect(5.0, 5.0, 0.0, 0.0)),
        None,
        "an empty rect inside"
    );
    assert_eq!(
        a.intersection(rect(5.0, 0.0, 0.0, 10.0)),
        None,
        "a zero-width line across"
    );
}

#[test]
fn display_id_must_not_be_blank() {
    assert_eq!(DisplayId::new(""), Err(GeometryError::EmptyDisplayId));
    assert_eq!(DisplayId::new("  "), Err(GeometryError::EmptyDisplayId));
    let id = DisplayId::new("abc").unwrap();
    assert_eq!(id.as_str(), "abc");
}

#[test]
fn display_info_keeps_its_fields() {
    let notch = rect(661.0, 0.0, 190.0, 32.0);
    let d = display(rect(0.0, 0.0, 1512.0, 982.0), 2.0, Some(notch), 37.0).unwrap();
    assert_eq!(d.id().as_str(), "37D8832A-2D66-02CA-B9F7-8F30A301B230");
    assert_eq!(d.bounds(), rect(0.0, 0.0, 1512.0, 982.0));
    assert_eq!(d.scale(), 2.0);
    assert_eq!(d.notch(), Some(notch));
    assert_eq!(d.menu_bar_height(), 37.0);
    assert!(d.is_builtin());
}

#[test]
fn display_info_accepts_non_integer_scale_and_negative_origins() {
    let d = display(rect(-1280.0, -720.0, 1280.0, 720.0), 1.5, None, 0.0).unwrap();
    assert_eq!(d.scale(), 1.5);
    assert_eq!(d.notch(), None);
}

#[test]
fn display_info_rejects_a_bad_scale() {
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            display(rect(0.0, 0.0, 100.0, 100.0), bad, None, 0.0),
            Err(GeometryError::InvalidScale),
            "{bad}"
        );
    }
}

#[test]
fn display_info_rejects_a_bad_menu_bar_height() {
    for bad in [-1.0, f64::NAN, f64::INFINITY, 100.5] {
        assert_eq!(
            display(rect(0.0, 0.0, 100.0, 100.0), 1.0, None, bad),
            Err(GeometryError::InvalidMenuBarHeight),
            "{bad}"
        );
    }
    assert!(
        display(rect(0.0, 0.0, 100.0, 100.0), 1.0, None, 100.0).is_ok(),
        "may equal the display height"
    );
}

#[test]
fn display_info_rejects_an_empty_display() {
    assert_eq!(
        display(rect(0.0, 0.0, 0.0, 100.0), 1.0, None, 0.0),
        Err(GeometryError::EmptyDisplay)
    );
}

#[test]
fn the_notch_is_display_local_and_must_fit_inside_the_display() {
    let bounds = rect(2000.0, 500.0, 1512.0, 982.0); // global origin far from (0, 0)
    assert!(display(bounds, 2.0, Some(rect(661.0, 0.0, 190.0, 32.0)), 37.0).is_ok());
    assert!(
        display(bounds, 2.0, Some(rect(0.0, 0.0, 1512.0, 32.0)), 37.0).is_ok(),
        "flush with both sides"
    );
    for bad in [
        rect(1400.0, 0.0, 190.0, 32.0),
        rect(-1.0, 0.0, 190.0, 32.0),
        rect(2661.0, 500.0, 190.0, 32.0),
    ] {
        assert_eq!(
            display(bounds, 2.0, Some(bad), 37.0),
            Err(GeometryError::NotchOutsideDisplay),
            "{bad:?}"
        );
    }
    assert_eq!(
        display(bounds, 2.0, Some(rect(661.0, 0.0, 0.0, 0.0)), 37.0),
        Err(GeometryError::NotchOutsideDisplay),
        "an empty notch"
    );
}

#[test]
fn errors_explain_themselves() {
    let all = [
        GeometryError::NotFinite,
        GeometryError::NegativeSize,
        GeometryError::EmptyDisplayId,
        GeometryError::EmptyDisplay,
        GeometryError::InvalidScale,
        GeometryError::InvalidMenuBarHeight,
        GeometryError::NotchOutsideDisplay,
    ];
    let messages: Vec<String> = all.iter().map(ToString::to_string).collect();
    assert!(messages.iter().all(|m| !m.is_empty()));
    let mut unique = messages.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), all.len());
}

#[test]
fn an_external_display_is_not_builtin() {
    let id = DisplayId::new("ext").unwrap();
    let d = DisplayInfo::new(
        id,
        rect(1512.0, 0.0, 2560.0, 1440.0),
        1.0,
        None,
        25.0,
        false,
    )
    .unwrap();
    assert!(!d.is_builtin());
}
