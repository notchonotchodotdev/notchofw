//! A GTK monitor as the core takes it (spec §6.1, ADR 0026): GTK's logical pixels are the core's
//! points, so its geometry is the display's bounds as they are.

use notcho_hostkit::geometry::Rect;
use notcho_linux::display;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect as WireRect};

#[test]
fn a_monitor_is_reported_as_gtk_lays_it_out() {
    let info = display(Some("DP-1"), Rect::new(1440.0, -200.0, 1920.0, 1080.0), 1.5);
    let bounds = WireRect::new(1440.0, -200.0, 1920.0, 1080.0).unwrap();
    let id = DisplayId::new("DP-1").unwrap();
    assert_eq!(
        info,
        Some(DisplayInfo::new(id, bounds, 1.5, None, 0.0, false).unwrap()),
        "no notch, and no menu bar: GTK 4 doesn't report the work area"
    );
}

#[test]
fn a_monitor_without_a_connector_is_named_by_its_index() {
    let info = display(None, Rect::new(0.0, 0.0, 800.0, 600.0), 1.0).unwrap();
    assert_eq!(info.id().as_str(), "0");
    let info = display(Some(""), Rect::new(0.0, 0.0, 800.0, 600.0), 1.0).unwrap();
    assert_eq!(info.id().as_str(), "0");
}

#[test]
fn what_the_core_would_refuse_is_none() {
    assert_eq!(
        display(Some("A"), Rect::new(0.0, 0.0, 0.0, 600.0), 1.0),
        None,
        "empty"
    );
    assert_eq!(
        display(Some("A"), Rect::new(0.0, 0.0, -1.0, 600.0), 1.0),
        None,
        "negative"
    );
    assert_eq!(
        display(Some("A"), Rect::new(0.0, 0.0, 800.0, 600.0), 0.0),
        None,
        "no scale"
    );
}
