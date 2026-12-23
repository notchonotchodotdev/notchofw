//! Geometry (spec §9.1, §15.3): slot sizes with their presets and clamping, and the compact, peek
//! and expanded frames on displays with and without a notch.

use notcho_core::geometry::{
    COMPACT_WIDTH, CompactSize, ExpandedSize, Frames, ISLAND, PEEK_GROWTH, Preset,
};
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect, Size};
use notcho_protocol::state::{NotchState, OpenedBy};

fn size(width: f64, height: f64) -> Size {
    Size::new(width, height).expect("finite and not negative")
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(x, y, width, height).expect("finite and not negative")
}

fn display(bounds: Rect, scale: f64, notch: Option<Rect>) -> DisplayInfo {
    let id = DisplayId::new("display").expect("not blank");
    DisplayInfo::new(id, bounds, scale, notch, 24.0, notch.is_some()).expect("valid")
}

/// A 14" MacBook Pro at its default resolution: a 188 × 32 pt notch in the middle of the top edge.
fn macbook() -> DisplayInfo {
    display(
        rect(0.0, 0.0, 1512.0, 982.0),
        2.0,
        Some(rect(662.0, 0.0, 188.0, 32.0)),
    )
}

/// A display without a notch.
fn external(bounds: Rect) -> DisplayInfo {
    display(bounds, 2.0, None)
}

// ---- Sizes --------------------------------------------------------------------------------------

#[test]
fn presets_are_named_small_medium_and_large() {
    assert_eq!(Preset::named("small"), Some(Preset::Small));
    assert_eq!(Preset::named("medium"), Some(Preset::Medium));
    assert_eq!(Preset::named("large"), Some(Preset::Large));
}

#[test]
fn an_unknown_preset_name_is_not_a_preset() {
    for name in ["huge", "", "Small", " small"] {
        assert_eq!(Preset::named(name), None, "{name:?}");
    }
}

#[test]
fn compact_presets_have_the_spec_widths_and_medium_is_the_default() {
    let width = |size| CompactSize::width(size, COMPACT_WIDTH);
    assert_eq!(width(CompactSize::Preset(Preset::Small)), 48.0);
    assert_eq!(width(CompactSize::Preset(Preset::Medium)), 80.0);
    assert_eq!(width(CompactSize::Preset(Preset::Large)), 120.0);
    assert_eq!(CompactSize::default(), CompactSize::Preset(Preset::Medium));
}

#[test]
fn a_custom_compact_width_is_clamped_to_24_to_120() {
    let width = |custom| CompactSize::Custom(custom).width(COMPACT_WIDTH);
    assert_eq!(width(24.0), 24.0);
    assert_eq!(width(120.0), 120.0);
    assert_eq!(width(60.5), 60.5);
    assert_eq!(width(23.9), 24.0);
    assert_eq!(width(0.0), 24.0);
    assert_eq!(width(-10.0), 24.0);
    assert_eq!(width(120.1), 120.0);
    assert_eq!(width(f64::INFINITY), 120.0);
    assert_eq!(width(f64::NAN), 24.0);
}

#[test]
fn the_users_compact_width_caps_every_plugin() {
    assert_eq!(COMPACT_WIDTH, 120.0);
    let large = CompactSize::Preset(Preset::Large);
    assert_eq!(large.width(120.0), 120.0);
    assert_eq!(large.width(64.0), 64.0);
    assert_eq!(CompactSize::Preset(Preset::Small).width(64.0), 48.0);
}

#[test]
fn a_compact_width_setting_out_of_range_still_leaves_at_least_24() {
    let large = CompactSize::Preset(Preset::Large);
    assert_eq!(large.width(0.0), 24.0);
    assert_eq!(large.width(-5.0), 24.0);
    assert_eq!(large.width(f64::NAN), 24.0);
    assert_eq!(large.width(500.0), 120.0);
}

#[test]
fn expanded_presets_have_the_spec_sizes_and_medium_is_the_default() {
    assert_eq!(
        ExpandedSize::Preset(Preset::Small).size(),
        size(360.0, 100.0)
    );
    assert_eq!(
        ExpandedSize::Preset(Preset::Medium).size(),
        size(480.0, 200.0)
    );
    assert_eq!(
        ExpandedSize::Preset(Preset::Large).size(),
        size(640.0, 360.0)
    );
    assert_eq!(
        ExpandedSize::default(),
        ExpandedSize::Preset(Preset::Medium)
    );
}

#[test]
fn a_custom_expanded_size_is_clamped_to_200_by_60_up_to_640_by_360() {
    let clamped = |width, height| ExpandedSize::Custom(size(width, height)).size();
    assert_eq!(clamped(200.0, 60.0), size(200.0, 60.0));
    assert_eq!(clamped(640.0, 360.0), size(640.0, 360.0));
    assert_eq!(clamped(300.0, 150.0), size(300.0, 150.0));
    assert_eq!(clamped(0.0, 0.0), size(200.0, 60.0));
    assert_eq!(clamped(199.0, 59.0), size(200.0, 60.0));
    assert_eq!(clamped(641.0, 361.0), size(640.0, 360.0));
    assert_eq!(clamped(0.0, 1000.0), size(200.0, 360.0));
    assert_eq!(clamped(1000.0, 0.0), size(640.0, 60.0));
}

#[test]
fn a_negative_size_never_reaches_geometry() {
    assert!(Size::new(-1.0, 100.0).is_err());
    assert!(Size::new(300.0, -1.0).is_err());
}

// ---- Frames on a notched display ----------------------------------------------------------------

#[test]
fn without_an_active_plugin_the_compact_frame_is_the_notch() {
    let frames = Frames::new(&macbook(), None, size(480.0, 200.0));
    assert_eq!(frames.compact, rect(662.0, 0.0, 188.0, 32.0));
}

#[test]
fn the_compact_slots_sit_either_side_of_the_notch_at_its_height() {
    let frames = Frames::new(&macbook(), Some(80.0), size(480.0, 200.0));
    assert_eq!(frames.compact, rect(582.0, 0.0, 348.0, 32.0));
}

#[test]
fn peek_grows_the_compact_shape_sideways_and_down() {
    assert_eq!(PEEK_GROWTH, 4.0);
    let frames = Frames::new(&macbook(), Some(80.0), size(480.0, 200.0));
    assert_eq!(frames.peek, rect(578.0, 0.0, 356.0, 36.0));
}

#[test]
fn the_expanded_panel_hangs_from_the_top_centred_on_the_notch() {
    let frames = Frames::new(&macbook(), Some(80.0), size(480.0, 200.0));
    assert_eq!(frames.expanded, rect(516.0, 0.0, 480.0, 200.0));
}

#[test]
fn frames_are_in_global_coordinates() {
    let laptop = display(
        rect(-1512.0, 300.0, 1512.0, 982.0),
        2.0,
        Some(rect(662.0, 0.0, 188.0, 32.0)),
    );
    let frames = Frames::new(&laptop, Some(80.0), size(480.0, 200.0));
    assert_eq!(frames.compact, rect(-930.0, 300.0, 348.0, 32.0));
    assert_eq!(frames.peek, rect(-934.0, 300.0, 356.0, 36.0));
    assert_eq!(frames.expanded, rect(-996.0, 300.0, 480.0, 200.0));
}

#[test]
fn each_state_shows_its_frame() {
    let frames = Frames::new(&macbook(), Some(80.0), size(480.0, 200.0));
    let opened_by = OpenedBy::User;
    let focused = false;
    for state in [NotchState::Hidden, NotchState::Idle, NotchState::Collapsing] {
        assert_eq!(frames.of(state), frames.compact, "{state:?}");
    }
    assert_eq!(frames.of(NotchState::Peek), frames.peek);
    for state in [
        NotchState::Expanding { opened_by, focused },
        NotchState::Expanded { opened_by, focused },
    ] {
        assert_eq!(frames.of(state), frames.expanded, "{state:?}");
    }
}

#[test]
fn a_notch_at_the_screen_edge_keeps_its_shape_on_the_notch_and_its_panel_on_screen() {
    let left = display(
        rect(0.0, 0.0, 1512.0, 982.0),
        2.0,
        Some(rect(0.0, 0.0, 188.0, 32.0)),
    );
    let frames = Frames::new(&left, Some(80.0), size(480.0, 200.0));
    assert_eq!(frames.compact, rect(0.0, 0.0, 268.0, 32.0));
    assert_eq!(frames.peek, rect(0.0, 0.0, 272.0, 36.0));
    assert_eq!(frames.expanded, rect(0.0, 0.0, 480.0, 200.0));

    let right = display(
        rect(0.0, 0.0, 1512.0, 982.0),
        2.0,
        Some(rect(1324.0, 0.0, 188.0, 32.0)),
    );
    let frames = Frames::new(&right, Some(80.0), size(480.0, 200.0));
    assert_eq!(frames.compact, rect(1244.0, 0.0, 268.0, 32.0));
    assert_eq!(frames.peek, rect(1240.0, 0.0, 272.0, 36.0));
    assert_eq!(frames.expanded, rect(1032.0, 0.0, 480.0, 200.0));
}

// ---- Frames on a display without a notch --------------------------------------------------------

#[test]
fn without_a_notch_an_island_sits_at_the_top_centre() {
    assert_eq!(ISLAND, (200.0, 32.0));
    let frames = Frames::new(
        &external(rect(0.0, 0.0, 1920.0, 1080.0)),
        None,
        size(480.0, 200.0),
    );
    assert_eq!(frames.compact, rect(860.0, 0.0, 200.0, 32.0));
    assert_eq!(frames.peek, rect(856.0, 0.0, 208.0, 36.0));
    assert_eq!(frames.expanded, rect(720.0, 0.0, 480.0, 200.0));
}

#[test]
fn the_compact_slots_flank_the_island() {
    let frames = Frames::new(
        &external(rect(0.0, 0.0, 1920.0, 1080.0)),
        Some(48.0),
        size(480.0, 200.0),
    );
    assert_eq!(frames.compact, rect(812.0, 0.0, 296.0, 32.0));
}

#[test]
fn on_a_display_narrower_than_640_the_panel_takes_the_whole_width() {
    let narrow = external(rect(100.0, 0.0, 500.0, 300.0));
    let frames = Frames::new(&narrow, Some(120.0), size(640.0, 360.0));
    assert_eq!(frames.expanded, rect(100.0, 0.0, 500.0, 300.0));
    assert_eq!(frames.compact, rect(130.0, 0.0, 440.0, 32.0));
    assert_eq!(frames.peek, rect(126.0, 0.0, 448.0, 36.0));
}

#[test]
fn on_a_display_narrower_than_the_island_everything_fits_the_display() {
    let tiny = external(rect(0.0, 0.0, 150.0, 30.0));
    let frames = Frames::new(&tiny, None, size(480.0, 200.0));
    assert_eq!(frames.compact, rect(0.0, 0.0, 150.0, 30.0));
    assert_eq!(frames.peek, rect(0.0, 0.0, 150.0, 30.0));
    assert_eq!(frames.expanded, rect(0.0, 0.0, 150.0, 30.0));
}

// ---- Pixel snapping -----------------------------------------------------------------------------

/// Whether `value` points land on a whole device pixel at `scale`.
fn on_pixel(value: f64, scale: f64) -> bool {
    let pixels = value * scale;
    (pixels - pixels.round()).abs() < 1e-9
}

fn snapped(frame: Rect, scale: f64) -> bool {
    [frame.x(), frame.y(), frame.max_x(), frame.max_y()]
        .into_iter()
        .all(|edge| on_pixel(edge, scale))
}

#[test]
fn with_a_fractional_scale_every_edge_lands_on_a_device_pixel() {
    // A 1366 pt wide screen at 1.5x: the compact shape would span 549.7 to 816.3 pt.
    let screen = display(rect(0.0, 0.0, 1366.0, 768.0), 1.5, None);
    let frames = Frames::new(&screen, Some(33.3), size(481.0, 200.0));
    for frame in [frames.compact, frames.peek, frames.expanded] {
        assert!(snapped(frame, 1.5), "{frame:?}");
    }
    assert_eq!(frames.compact.x(), 550.0);
    assert_eq!(frames.compact.max_x(), 816.0);
}

#[test]
fn a_frame_too_large_to_snap_is_left_as_it_is() {
    let absurd = display(rect(0.0, 0.0, 1920.0, 1080.0), 1e306, None);
    let frames = Frames::new(&absurd, None, size(480.0, 200.0));
    assert_eq!(frames.compact, rect(860.0, 0.0, 200.0, 32.0));
}

#[test]
fn a_display_too_far_out_for_its_frames_is_covered_whole() {
    let bounds = rect(1.7e308, 0.0, 1.7e308, 1000.0);
    let frames = Frames::new(&external(bounds), Some(80.0), size(480.0, 200.0));
    assert_eq!(frames.compact, bounds);
    assert_eq!(frames.peek, bounds);
    assert_eq!(frames.expanded, bounds);
}

// ---- Real MacBook notches -----------------------------------------------------------------------

/// `(name, screen size, notch width, notch height, scale)` at each model's default resolution.
// shortcut: approximate values from public reports, not captured on hardware; replace them with
// `NSScreen` captures when the macOS host (M10) can record them.
const MACBOOKS: [(&str, f64, f64, f64, f64, f64); 4] = [
    ("13-inch Air", 1470.0, 956.0, 180.0, 32.0, 2.0),
    ("14-inch Pro", 1512.0, 982.0, 188.0, 32.0, 2.0),
    ("15-inch Air", 1710.0, 1112.0, 180.0, 32.0, 2.0),
    ("16-inch Pro", 1728.0, 1117.0, 188.0, 32.0, 2.0),
];

#[test]
fn on_every_macbook_the_shape_lines_up_with_the_notch() {
    for (name, width, height, notch_width, notch_height, scale) in MACBOOKS {
        let notch = rect((width - notch_width) / 2.0, 0.0, notch_width, notch_height);
        let screen = display(rect(0.0, 0.0, width, height), scale, Some(notch));
        let frames = Frames::new(&screen, Some(80.0), size(480.0, 200.0));
        let centre = |frame: Rect| frame.x() + frame.width() / 2.0;
        assert_eq!(
            Frames::new(&screen, None, size(480.0, 200.0)).compact,
            notch,
            "{name}"
        );
        assert_eq!(frames.compact.height(), notch_height, "{name}");
        assert_eq!(frames.compact.width(), notch_width + 160.0, "{name}");
        for frame in [frames.compact, frames.peek, frames.expanded] {
            assert_eq!(centre(frame), width / 2.0, "{name}");
            assert!(screen.bounds().contains_rect(frame), "{name}");
            assert!(snapped(frame, scale), "{name}");
        }
    }
}
