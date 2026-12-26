//! Monitors in physical pixels to the core's points (spec §6.1, ADR 0025), the monitor under a
//! point, and the full-screen rule (ADR 0003). From `NotchoHostKit`'s `CoordinatesTests`,
//! `DisplaysTests` and `FullScreenTests`, in the top-left physical space Windows and X11 report.

use notcho_hostkit::displays::{
    DisplaysWatch, FullScreenWatch, Monitor, Window, full_screen, monitor_at,
};
use notcho_hostkit::geometry::{PixelPoint, PixelRect, Point, Rect};
use notcho_protocol::event::SystemEvent;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect as WireRect};

fn id(name: &str) -> DisplayId {
    DisplayId::new(name).unwrap()
}

fn px(x: i32, y: i32) -> PixelPoint {
    PixelPoint { x, y }
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> PixelRect {
    PixelRect {
        left,
        top,
        right,
        bottom,
    }
}

/// A 2x 4K primary with a 48 px taskbar at the bottom, and a 1x 1080p one to its right, its top
/// 200 px higher, with a 40 px taskbar docked at the top.
fn primary() -> Monitor {
    Monitor::new(
        id("P"),
        rect(0, 0, 3840, 2160),
        rect(0, 0, 3840, 2112),
        2.0,
        true,
    )
    .unwrap()
}

fn right() -> Monitor {
    Monitor::new(
        id("R"),
        rect(3840, -200, 5760, 880),
        rect(3840, -160, 5760, 880),
        1.0,
        false,
    )
    .unwrap()
}

#[test]
fn a_monitor_is_reported_in_points() {
    let wire = |x, y, w, h| WireRect::new(x, y, w, h).unwrap();
    assert_eq!(
        primary().display_info(),
        DisplayInfo::new(
            id("P"),
            wire(0.0, 0.0, 1920.0, 1080.0),
            2.0,
            None,
            0.0,
            true
        )
        .unwrap()
    );
    assert_eq!(
        right().display_info(),
        DisplayInfo::new(
            id("R"),
            wire(3840.0, -200.0, 1920.0, 1080.0),
            1.0,
            None,
            40.0,
            false
        )
        .unwrap(),
        "a taskbar docked at the top is the menu bar"
    );
}

/// Physical origins divided by the scale: the primary stays at the origin, and a monitor's
/// bounds don't move when another's scale changes (spec §6.1 only needs them per display).
#[test]
fn fractional_scales_give_fractional_points() {
    let monitor = Monitor::new(
        id("F"),
        rect(-1000, 0, 0, 750),
        rect(-1000, 0, 0, 750),
        1.25,
        false,
    )
    .unwrap();
    let bounds = monitor.display_info().bounds();
    assert_eq!(
        (bounds.x(), bounds.y(), bounds.width(), bounds.height()),
        (-800.0, 0.0, 800.0, 600.0)
    );
}

/// A monitor above the primary at 2x: its origin and menu bar are in points too.
#[test]
fn a_scaled_monitor_away_from_the_origin_is_in_points() {
    let above = Monitor::new(
        id("A"),
        rect(0, -400, 800, 0),
        rect(0, -340, 800, 0),
        2.0,
        false,
    )
    .unwrap()
    .display_info();
    assert_eq!(
        (above.bounds().y(), above.bounds().height()),
        (-200.0, 200.0)
    );
    assert_eq!(above.menu_bar_height(), 30.0);
}

/// A work area reaching above the monitor, or below its bottom, keeps the menu bar inside it.
#[test]
fn the_menu_bar_height_stays_within_the_display() {
    for (work, height) in [
        (rect(0, -50, 100, 100), 0.0),
        (rect(0, 300, 100, 300), 100.0),
    ] {
        let monitor = Monitor::new(id("M"), rect(0, 0, 100, 100), work, 1.0, false).unwrap();
        assert_eq!(monitor.display_info().menu_bar_height(), height);
    }
}

/// What the core would refuse (spec §6.1) is never a monitor.
#[test]
fn an_empty_monitor_or_a_bad_scale_is_none() {
    let make = |r, scale| Monitor::new(id("M"), r, r, scale, false);
    assert!(make(rect(0, 0, 0, 100), 1.0).is_none());
    assert!(make(rect(0, 0, 100, 0), 1.0).is_none());
    assert!(make(rect(0, 0, -10, 100), 1.0).is_none());
    assert!(make(rect(0, 0, 100, 100), 0.0).is_none());
    assert!(make(rect(0, 0, 100, 100), -1.0).is_none());
    assert!(make(rect(0, 0, 100, 100), f64::NAN).is_none());
    assert!(make(rect(0, 0, 100, 100), f64::INFINITY).is_none());
    assert!(make(rect(0, 0, 100, 100), 1.0).is_some());
}

#[test]
fn a_pointer_becomes_display_local_points() {
    assert_eq!(primary().local(px(1400, 20)), Point::new(700.0, 10.0));
    assert_eq!(right().local(px(3940, -195)), Point::new(100.0, 5.0));
    assert_eq!(
        primary().local(px(0, 0)),
        Point::new(0.0, 0.0),
        "the top-left corner"
    );
    assert_eq!(
        Monitor::new(
            id("F"),
            rect(0, 0, 1000, 1000),
            rect(0, 0, 1000, 1000),
            1.5,
            false
        )
        .unwrap()
        .local(px(3, 3)),
        Point::new(2.0, 2.0)
    );
}

/// A display-local rect, such as the window's strip, in physical pixels rounded outward, so the
/// window always holds the whole shape.
#[test]
fn a_display_local_rect_becomes_physical_pixels() {
    let notch = Rect::new(653.0, 0.0, 206.0, 32.0);
    assert_eq!(primary().pixels(notch), rect(1306, 0, 1718, 64));
    assert_eq!(right().pixels(notch), rect(4493, -200, 4699, -168));
    let fractional = Monitor::new(
        id("F"),
        rect(0, 0, 1000, 1000),
        rect(0, 0, 1000, 1000),
        1.25,
        false,
    )
    .unwrap();
    assert_eq!(
        fractional.pixels(Rect::new(10.1, 0.5, 20.0, 10.0)),
        rect(12, 0, 38, 14),
        "12.625 → 12 and 37.625 → 38; 0.625 → 0 and 13.125 → 14"
    );
}

/// Half-open (spec §6.1): the top and left edges are in, where a pointer pushed against the top
/// of the screen sits, and the bottom and right edges belong to the next monitor.
#[test]
fn the_monitor_under_a_point_is_half_open() {
    let monitors = [primary(), right()];
    let at = |x, y| monitor_at(&monitors, px(x, y)).map(|m| m.id().as_str().to_owned());
    assert_eq!(at(1000, 0).as_deref(), Some("P"), "pushed against the top");
    assert_eq!(at(0, 2159).as_deref(), Some("P"));
    assert_eq!(at(1000, 2160), None, "the bottom edge is out");
    assert_eq!(at(3839, 500).as_deref(), Some("P"));
    assert_eq!(
        at(3840, 500).as_deref(),
        Some("R"),
        "the shared edge is the right one's"
    );
    assert_eq!(at(3840, -200).as_deref(), Some("R"));
    assert_eq!(at(3840, -201), None);
    assert_eq!(at(-1, 10), None);
    assert!(primary().contains(px(0, 0)));
}

// The full-screen rule (ADR 0003): a window not ours, nor the desktop, covering a whole monitor.

const OWN: u32 = 42;

fn window(bounds: PixelRect) -> Window {
    Window {
        owner_pid: 7,
        bounds,
        is_desktop: false,
    }
}

fn full(windows: &[Window], monitors: &[Monitor]) -> Vec<String> {
    full_screen(windows, monitors, OWN)
        .into_iter()
        .map(String::from)
        .collect()
}

#[test]
fn a_window_covering_the_whole_monitor_is_full_screen() {
    assert_eq!(full(&[window(rect(0, 0, 3840, 2160))], &[primary()]), ["P"]);
}

#[test]
fn a_window_larger_than_the_monitor_covers_it() {
    assert_eq!(
        full(&[window(rect(-10, -10, 3850, 2170))], &[primary()]),
        ["P"]
    );
}

#[test]
fn a_window_short_of_the_monitor_is_not() {
    for bounds in [
        rect(0, 0, 3839, 2160),
        rect(1, 0, 3840, 2160),
        rect(0, 1, 3840, 2160),
        rect(0, 0, 3840, 2159),
        // A maximised window fills the work area, above the taskbar.
        rect(0, 0, 3840, 2112),
    ] {
        assert!(
            full(&[window(bounds)], &[primary()]).is_empty(),
            "{bounds:?}"
        );
    }
}

/// Our own windows cover the strip and the desktop covers every monitor: neither counts.
#[test]
fn our_windows_and_the_desktop_dont_count() {
    let screen = rect(0, 0, 3840, 2160);
    let ours = Window {
        owner_pid: OWN,
        ..window(screen)
    };
    let desktop = Window {
        is_desktop: true,
        ..window(screen)
    };
    assert!(full(&[ours, desktop], &[primary()]).is_empty());
}

#[test]
fn each_monitor_is_judged_apart_even_at_negative_origins() {
    let on_right = window(rect(3840, -200, 5760, 880));
    let on_primary = window(rect(0, 0, 3840, 2160));
    assert_eq!(full(&[on_right], &[primary(), right()]), ["R"]);
    assert_eq!(
        full(&[on_right, on_primary], &[primary(), right()]),
        ["P", "R"],
        "in monitor order"
    );
    assert!(full(&[on_primary], &[right()]).is_empty());
}

fn watched(watch: &mut FullScreenWatch, windows: &[Window], monitors: &[Monitor]) -> Vec<String> {
    watch
        .changed(windows, monitors, OWN)
        .into_iter()
        .map(|event| match event {
            SystemEvent::FullScreenChanged { display, on } => format!("{} {on}", display.as_str()),
            other => panic!("only full-screen changes: {other:?}"),
        })
        .collect()
}

/// `SystemMonitor`'s full-screen part (spec §15.4): `fullScreenChanged` per display only when its
/// state changes; a display that goes is forgotten, so it starts off again when it comes back.
#[test]
fn full_screen_is_sent_per_display_only_when_it_changes() {
    let mut watch = FullScreenWatch::default();
    let both = [primary(), right()];
    assert!(
        watch.changed(&[], &both, OWN).is_empty(),
        "off to begin with"
    );
    let on_right = window(rect(3840, -200, 5760, 880));
    let on_primary = window(rect(0, 0, 3840, 2160));
    assert_eq!(watched(&mut watch, &[on_right], &both), ["R true"]);
    assert!(
        watch.changed(&[on_right], &both, OWN).is_empty(),
        "unchanged"
    );
    assert_eq!(
        watched(&mut watch, &[on_primary], &both),
        ["P true", "R false"],
        "in monitor order"
    );
    assert!(
        watched(&mut watch, &[on_primary], &[right()]).is_empty(),
        "P went"
    );
    assert_eq!(watched(&mut watch, &[on_primary], &both), ["P true"]);
}

/// Each display's window is a strip across its top, as tall as the largest expanded panel and its
/// shadow (424 pt, `NotchPanels` on macOS), so the shape moves inside it; never past the monitor.
#[test]
fn the_window_strip_spans_the_top_of_the_monitor() {
    assert_eq!(primary().strip(), rect(0, 0, 3840, 848));
    assert_eq!(right().strip(), rect(3840, -200, 5760, 224));
    let fractional = Monitor::new(
        id("F"),
        rect(0, 0, 1000, 1000),
        rect(0, 0, 1000, 1000),
        1.25,
        false,
    )
    .unwrap();
    assert_eq!(
        fractional.strip(),
        rect(0, 0, 1000, 530),
        "424 × 1.25 = 530"
    );
    let short = Monitor::new(
        id("S"),
        rect(0, 0, 800, 300),
        rect(0, 0, 800, 300),
        1.0,
        false,
    );
    assert_eq!(short.unwrap().strip(), rect(0, 0, 800, 300));
}

fn reported(watch: &mut DisplaysWatch, monitors: &[Monitor]) -> Option<Vec<String>> {
    watch.changed(monitors).map(|displays| {
        displays
            .iter()
            .map(|d| d.id().as_str().to_owned())
            .collect()
    })
}

/// `SystemMonitor`'s displays part (spec §15.4): `displaysChanged` at launch and then only when
/// what the core is told changes, so each island window's copy of a broadcast sends it once.
#[test]
fn the_displays_are_reported_only_when_they_change() {
    let mut watch = DisplaysWatch::default();
    let both = [primary(), right()];
    assert_eq!(
        reported(&mut watch, &both),
        Some(vec!["P".into(), "R".into()])
    );
    assert_eq!(reported(&mut watch, &both), None, "unchanged");
    let taskbar_moved = Monitor::new(
        id("R"),
        rect(3840, -200, 5760, 880),
        rect(3840, -200, 5760, 840),
        1.0,
        false,
    )
    .unwrap();
    assert_eq!(
        reported(&mut watch, &[primary(), taskbar_moved.clone()]),
        Some(vec!["P".into(), "R".into()]),
        "the taskbar left the top: no menu bar"
    );
    let bottom_taskbar_grew = Monitor::new(
        id("R"),
        rect(3840, -200, 5760, 880),
        rect(3840, -200, 5760, 800),
        1.0,
        false,
    )
    .unwrap();
    assert_eq!(
        reported(&mut watch, &[primary(), bottom_taskbar_grew]),
        None,
        "a work area change below the top tells the core nothing new"
    );
    let rescaled = Monitor::new(
        id("P"),
        rect(0, 0, 3840, 2160),
        rect(0, 0, 3840, 2112),
        1.5,
        true,
    );
    assert_eq!(
        reported(&mut watch, &[rescaled.unwrap(), taskbar_moved]),
        Some(vec!["P".into(), "R".into()]),
        "a new scale"
    );
    assert_eq!(
        reported(&mut watch, &[right()]),
        Some(vec!["R".into()]),
        "P went"
    );
}

/// While the monitors are off (asleep, between modes) none may be reported: the last ones stand.
#[test]
fn no_monitors_report_nothing() {
    let mut watch = DisplaysWatch::default();
    assert_eq!(reported(&mut watch, &[]), None);
    reported(&mut watch, &[primary()]);
    assert_eq!(reported(&mut watch, &[]), None);
    assert_eq!(reported(&mut watch, &[primary()]), None, "still the same");
}
