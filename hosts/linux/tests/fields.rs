//! A text field's own text on Linux: the painting's text inside a field is left to its entry.

use notcho_hostkit::geometry::Rect;
use notcho_linux::fields::covered;

#[test]
fn only_text_wholly_inside_a_field_is_covered() {
    let fields = [
        Rect::new(10.0, 10.0, 100.0, 24.0),
        Rect::new(0.0, 50.0, 10.0, 10.0),
    ];
    assert!(covered(Rect::new(16.0, 14.0, 50.0, 16.0), &fields));
    assert!(covered(Rect::new(10.0, 10.0, 100.0, 24.0), &fields));
    assert!(covered(Rect::new(0.0, 50.0, 10.0, 10.0), &fields));
    for outside in [
        Rect::new(9.0, 14.0, 50.0, 16.0),
        Rect::new(16.0, 9.0, 50.0, 16.0),
        Rect::new(16.0, 14.0, 95.0, 16.0),
        Rect::new(16.0, 14.0, 50.0, 21.0),
    ] {
        assert!(!covered(outside, &fields), "{outside:?}");
    }
    assert!(!covered(Rect::new(16.0, 14.0, 50.0, 16.0), &[]));
}
