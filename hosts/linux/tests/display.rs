//! A GTK monitor as the core takes it (spec §6.1, ADR 0026): GTK's logical pixels are the core's
//! points, so its geometry is the display's bounds as they are, at its scale.

use notcho_hostkit::geometry::{PixelRect, Rect};
use notcho_linux::monitor;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect as WireRect};

#[test]
fn a_monitor_is_reported_as_gtk_lays_it_out() {
    let m = monitor(
        Some("DP-1"),
        0,
        Rect::new(1440.0, -200.0, 1920.0, 1080.0),
        1.5,
    )
    .unwrap();
    let bounds = WireRect::new(1440.0, -200.0, 1920.0, 1080.0).unwrap();
    let id = DisplayId::new("DP-1").unwrap();
    assert_eq!(
        m.display_info(),
        DisplayInfo::new(id, bounds, 1.5, None, 0.0, false).unwrap(),
        "no notch, and no menu bar: GTK 4 doesn't report the work area"
    );
}

/// Its window covers the strip across its top in its pixels, which on X11 are the root window's
/// (GTK's X11 scale is a whole number).
#[test]
fn its_strip_is_in_its_pixels() {
    let m = monitor(
        Some("HDMI-1"),
        1,
        Rect::new(1920.0, 0.0, 1280.0, 720.0),
        2.0,
    )
    .unwrap();
    assert_eq!(
        m.strip(),
        PixelRect {
            left: 3840,
            top: 0,
            right: 6400,
            bottom: 848
        }
    );
}

/// At a fractional scale its pixels are rounded, so its bounds are within a pixel of GTK's.
#[test]
fn at_a_fractional_scale_its_bounds_are_to_the_pixel() {
    let m = monitor(Some("A"), 0, Rect::new(0.0, 0.0, 1517.0, 853.0), 1.25).unwrap();
    let info = m.display_info();
    assert_eq!(info.bounds().width(), 1896.0 / 1.25);
    assert_eq!(info.bounds().height(), 1066.0 / 1.25);
}

#[test]
fn a_monitor_without_a_connector_is_named_by_its_index() {
    let at = Rect::new(0.0, 0.0, 800.0, 600.0);
    let name = |m: Option<notcho_hostkit::displays::Monitor>| m.unwrap().id().as_str().to_owned();
    assert_eq!(name(monitor(None, 2, at, 1.0)), "2");
    assert_eq!(name(monitor(Some(""), 3, at, 1.0)), "3");
}

#[test]
fn what_the_core_would_refuse_is_none() {
    let refused = |r, scale| monitor(Some("A"), 0, r, scale).is_none();
    assert!(refused(Rect::new(0.0, 0.0, 0.0, 600.0), 1.0), "empty");
    assert!(refused(Rect::new(0.0, 0.0, -1.0, 600.0), 1.0), "negative");
    assert!(refused(Rect::new(0.0, 0.0, 800.0, 600.0), 0.0), "no scale");
    assert!(
        refused(Rect::new(0.0, 0.0, 800.0, 600.0), f64::NAN),
        "not a number"
    );
}
