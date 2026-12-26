//! Click-through and hover (ADR 0002): `NotchoHostKit`'s `ClickThroughTests`.

use notcho_hostkit::click_through::{Change, ClickThrough, Pointer};
use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::shape::NotchShape;
use notcho_protocol::geometry::DisplayId;

fn id(name: &str) -> DisplayId {
    DisplayId::new(name).unwrap()
}

fn small() -> NotchShape {
    NotchShape::new(Rect::new(600.0, 0.0, 300.0, 32.0), 0.0, 14.0)
}

fn large() -> NotchShape {
    NotchShape::new(Rect::new(500.0, 0.0, 500.0, 200.0), 0.0, 32.0)
}

fn on(display: &str, x: f64, y: f64) -> Option<Pointer> {
    Some(Pointer {
        display: id(display),
        location: Point::new(x, y),
    })
}

fn over(display: &str, is_over: bool) -> Change {
    Change {
        display: id(display),
        is_over,
    }
}

#[test]
fn entering_and_leaving_the_shape_flips_the_panel_once() {
    let mut tracker = ClickThrough::default();
    assert!(
        tracker.shape_changed(&id("A"), Some(small())).is_empty(),
        "no pointer yet"
    );
    assert!(
        tracker.pointer_moved(on("A", 100.0, 100.0)).is_empty(),
        "the panel ignores the mouse by default"
    );
    assert_eq!(
        tracker.pointer_moved(on("A", 750.0, 10.0)),
        [over("A", true)]
    );
    assert!(
        tracker.pointer_moved(on("A", 760.0, 12.0)).is_empty(),
        "only changes are reported"
    );
    assert_eq!(
        tracker.pointer_moved(on("A", 750.0, 100.0)),
        [over("A", false)]
    );
}

#[test]
fn the_shape_growing_under_a_still_pointer_takes_it() {
    let mut tracker = ClickThrough::default();
    tracker.shape_changed(&id("A"), Some(small()));
    tracker.pointer_moved(on("A", 750.0, 100.0));
    assert_eq!(
        tracker.shape_changed(&id("A"), Some(large())),
        [over("A", true)]
    );
    assert_eq!(
        tracker.shape_changed(&id("A"), Some(small())),
        [over("A", false)],
        "and shrinking lets it go"
    );
}

/// Hidden (full screen) or its display removed: the panel lets go.
#[test]
fn a_panel_with_nothing_drawn_never_takes_the_pointer() {
    let mut tracker = ClickThrough::default();
    tracker.shape_changed(&id("A"), Some(small()));
    tracker.pointer_moved(on("A", 750.0, 10.0));
    assert_eq!(tracker.shape_changed(&id("A"), None), [over("A", false)]);
    assert!(tracker.pointer_moved(on("A", 751.0, 10.0)).is_empty());
    assert!(tracker.drawn().is_empty());
}

#[test]
fn only_the_panel_on_the_pointers_display_is_hovered() {
    let mut tracker = ClickThrough::default();
    tracker.shape_changed(&id("B"), Some(small()));
    tracker.shape_changed(&id("A"), Some(small()));
    assert_eq!(tracker.drawn(), [id("A"), id("B")], "sorted");
    assert_eq!(
        tracker.pointer_moved(on("A", 750.0, 10.0)),
        [over("A", true)]
    );
    // The same display-local point on B: A lets go and B takes it.
    assert_eq!(
        tracker.pointer_moved(on("B", 750.0, 10.0)),
        [over("A", false), over("B", true)]
    );
    assert_eq!(
        tracker.pointer_moved(None),
        [over("B", false)],
        "the pointer left every display"
    );
}

/// A pointer on a display with nothing drawn takes nothing.
#[test]
fn a_pointer_where_nothing_is_drawn_is_over_nothing() {
    let mut tracker = ClickThrough::default();
    tracker.shape_changed(&id("A"), Some(small()));
    assert!(tracker.pointer_moved(on("B", 750.0, 10.0)).is_empty());
    assert!(!tracker.is_over(&id("B")));
}

/// A fast flick-and-click: each click is decided from where the pointer is, never from a stale
/// answer, however quickly the moves come.
#[test]
fn fast_move_and_click_sequences_follow_every_move() {
    let mut tracker = ClickThrough::default();
    tracker.shape_changed(&id("A"), Some(small()));
    for _ in 0..5 {
        assert_eq!(
            tracker.pointer_moved(on("A", 750.0, 10.0)),
            [over("A", true)]
        );
        assert!(tracker.is_over(&id("A")));
        assert_eq!(
            tracker.pointer_moved(on("A", 750.0, 300.0)),
            [over("A", false)]
        );
        assert!(!tracker.is_over(&id("A")));
    }
}

#[test]
fn compact_content_and_empty_space_follow_the_shape_the_core_sent() {
    // With no plugin active the core sends the notch alone: the empty space beside it is clickable.
    let alone = NotchShape::new(Rect::new(653.0, 0.0, 206.0, 32.0), 0.0, 14.0);
    let with_slots = NotchShape::new(Rect::new(553.0, 0.0, 406.0, 32.0), 0.0, 14.0);
    let mut tracker = ClickThrough::default();
    tracker.shape_changed(&id("A"), Some(alone));
    assert!(tracker.pointer_moved(on("A", 600.0, 10.0)).is_empty());
    assert_eq!(
        tracker.shape_changed(&id("A"), Some(with_slots)),
        [over("A", true)]
    );
}

/// Where the OS reports the pointer only over the host's own windows (Wayland, ADR 0026), the
/// window it leaves says so; a leave that comes after the pointer reached another display's window
/// changes nothing.
#[test]
fn leaving_a_display_leaves_its_shape_unless_the_pointer_is_already_elsewhere() {
    let mut tracker = ClickThrough::default();
    tracker.shape_changed(&id("A"), Some(small()));
    tracker.shape_changed(&id("B"), Some(small()));
    assert!(tracker.pointer_left(&id("A")).is_empty(), "no pointer yet");
    tracker.pointer_moved(on("A", 750.0, 10.0));
    assert!(tracker.pointer_left(&id("B")).is_empty(), "not on B");
    assert_eq!(tracker.pointer_left(&id("A")), [over("A", false)]);
    assert!(tracker.pointer_left(&id("A")).is_empty(), "already gone");
    tracker.pointer_moved(on("A", 750.0, 10.0));
    assert_eq!(
        tracker.pointer_moved(on("B", 750.0, 10.0)),
        [over("A", false), over("B", true)]
    );
    assert!(tracker.pointer_left(&id("A")).is_empty(), "a late leave");
    assert!(tracker.is_over(&id("B")));
}
