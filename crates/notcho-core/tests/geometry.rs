//! Geometry (spec §9.1, §15.3): slot sizes with their presets and clamping, and the compact, peek
//! and expanded frames on displays with and without a notch.

use notcho_core::geometry::{
    COMPACT_WIDTH, Frames, ISLAND, PEEK_GROWTH, appearance, panel_size, slot_width,
};
use notcho_protocol::bridge::{
    Border, CompactSize, CornerRadius, Corners, ExpandedSize, NotchAppearance, NotchPosition,
    Offset, Shadow, SizePreset,
};
use notcho_protocol::component::Color;
use notcho_protocol::frame::Spring;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect, Size};
use notcho_protocol::state::{NotchState, OpenedBy};
use serde_json::json;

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
fn an_unknown_preset_name_is_rejected_where_it_comes_in() {
    for name in ["huge", "", "Small", " small"] {
        assert!(
            serde_json::from_value::<CompactSize>(json!(name)).is_err(),
            "{name:?}"
        );
        assert!(
            serde_json::from_value::<ExpandedSize>(json!(name)).is_err(),
            "{name:?}"
        );
    }
}

fn compact(preset: SizePreset) -> Option<CompactSize> {
    Some(CompactSize::Preset(preset))
}

#[test]
fn compact_presets_have_the_spec_widths_and_medium_is_the_default() {
    let width = |size| slot_width(size, COMPACT_WIDTH);
    assert_eq!(width(compact(SizePreset::Small)), 48.0);
    assert_eq!(width(compact(SizePreset::Medium)), 80.0);
    assert_eq!(width(compact(SizePreset::Large)), 120.0);
    assert_eq!(width(None), 80.0);
}

#[test]
fn a_custom_compact_width_is_clamped_to_24_to_120() {
    let width = |width| slot_width(Some(CompactSize::Custom { width }), COMPACT_WIDTH);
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
    let large = compact(SizePreset::Large);
    assert_eq!(slot_width(large, 120.0), 120.0);
    assert_eq!(slot_width(large, 64.0), 64.0);
    assert_eq!(slot_width(compact(SizePreset::Small), 64.0), 48.0);
}

#[test]
fn a_compact_width_setting_out_of_range_still_leaves_at_least_24() {
    let large = compact(SizePreset::Large);
    assert_eq!(slot_width(large, 0.0), 24.0);
    assert_eq!(slot_width(large, -5.0), 24.0);
    assert_eq!(slot_width(large, f64::NAN), 24.0);
    assert_eq!(slot_width(large, 500.0), 120.0);
}

#[test]
fn expanded_presets_have_the_spec_sizes_and_medium_is_the_default() {
    let preset = |preset| panel_size(Some(ExpandedSize::Preset(preset)));
    assert_eq!(preset(SizePreset::Small), size(360.0, 100.0));
    assert_eq!(preset(SizePreset::Medium), size(480.0, 200.0));
    assert_eq!(preset(SizePreset::Large), size(640.0, 360.0));
    assert_eq!(panel_size(None), size(480.0, 200.0));
}

#[test]
fn a_custom_expanded_size_is_clamped_to_200_by_60_up_to_640_by_360() {
    let clamped = |width, height| panel_size(Some(ExpandedSize::Custom { width, height }));
    assert_eq!(clamped(200.0, 60.0), size(200.0, 60.0));
    assert_eq!(clamped(640.0, 360.0), size(640.0, 360.0));
    assert_eq!(clamped(300.0, 150.0), size(300.0, 150.0));
    assert_eq!(clamped(0.0, 0.0), size(200.0, 60.0));
    assert_eq!(clamped(199.0, 59.0), size(200.0, 60.0));
    assert_eq!(clamped(641.0, 361.0), size(640.0, 360.0));
    assert_eq!(clamped(0.0, 1000.0), size(200.0, 360.0));
    assert_eq!(clamped(1000.0, 0.0), size(640.0, 60.0));
    assert_eq!(clamped(-1.0, f64::INFINITY), size(200.0, 360.0));
    assert_eq!(clamped(f64::NAN, f64::NAN), size(200.0, 60.0));
}

#[test]
fn a_negative_size_never_reaches_geometry() {
    assert!(Size::new(-1.0, 100.0).is_err());
    assert!(Size::new(300.0, -1.0).is_err());
}

// ---- Frames on a notched display ----------------------------------------------------------------

#[test]
fn without_an_active_plugin_the_compact_frame_is_the_notch() {
    let frames = Frames::new(
        &macbook(),
        None,
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
    assert_eq!(frames.compact, rect(662.0, 0.0, 188.0, 32.0));
}

#[test]
fn the_compact_slots_sit_either_side_of_the_notch_at_its_height() {
    let frames = Frames::new(
        &macbook(),
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
    assert_eq!(frames.compact, rect(582.0, 0.0, 348.0, 32.0));
}

#[test]
fn peek_grows_the_compact_shape_sideways_and_down() {
    assert_eq!(PEEK_GROWTH, 4.0);
    let frames = Frames::new(
        &macbook(),
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
    assert_eq!(frames.peek, rect(578.0, 0.0, 356.0, 36.0));
}

#[test]
fn the_expanded_panel_hangs_from_the_top_centred_on_the_notch() {
    let frames = Frames::new(
        &macbook(),
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
    assert_eq!(frames.expanded, rect(516.0, 0.0, 480.0, 200.0));
}

#[test]
fn frames_are_in_global_coordinates() {
    let laptop = display(
        rect(-1512.0, 300.0, 1512.0, 982.0),
        2.0,
        Some(rect(662.0, 0.0, 188.0, 32.0)),
    );
    let frames = Frames::new(
        &laptop,
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
    assert_eq!(frames.compact, rect(-930.0, 300.0, 348.0, 32.0));
    assert_eq!(frames.peek, rect(-934.0, 300.0, 356.0, 36.0));
    assert_eq!(frames.expanded, rect(-996.0, 300.0, 480.0, 200.0));
}

#[test]
fn each_state_shows_its_frame() {
    let frames = Frames::new(
        &macbook(),
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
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
    let frames = Frames::new(
        &left,
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
    assert_eq!(frames.compact, rect(0.0, 0.0, 268.0, 32.0));
    assert_eq!(frames.peek, rect(0.0, 0.0, 272.0, 36.0));
    assert_eq!(frames.expanded, rect(0.0, 0.0, 480.0, 200.0));

    let right = display(
        rect(0.0, 0.0, 1512.0, 982.0),
        2.0,
        Some(rect(1324.0, 0.0, 188.0, 32.0)),
    );
    let frames = Frames::new(
        &right,
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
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
        &NotchAppearance::default(),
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
        &NotchAppearance::default(),
    );
    assert_eq!(frames.compact, rect(812.0, 0.0, 296.0, 32.0));
}

#[test]
fn on_a_display_narrower_than_640_the_panel_takes_the_whole_width() {
    let narrow = external(rect(100.0, 0.0, 500.0, 300.0));
    let frames = Frames::new(
        &narrow,
        Some(120.0),
        size(640.0, 360.0),
        &NotchAppearance::default(),
    );
    assert_eq!(frames.expanded, rect(100.0, 0.0, 500.0, 300.0));
    assert_eq!(frames.compact, rect(130.0, 0.0, 440.0, 32.0));
    assert_eq!(frames.peek, rect(126.0, 0.0, 448.0, 36.0));
}

#[test]
fn on_a_display_narrower_than_the_island_everything_fits_the_display() {
    let tiny = external(rect(0.0, 0.0, 150.0, 30.0));
    let frames = Frames::new(&tiny, None, size(480.0, 200.0), &NotchAppearance::default());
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
    let frames = Frames::new(
        &screen,
        Some(33.3),
        size(481.0, 200.0),
        &NotchAppearance::default(),
    );
    for frame in [frames.compact, frames.peek, frames.expanded] {
        assert!(snapped(frame, 1.5), "{frame:?}");
    }
    assert_eq!(frames.compact.x(), 550.0);
    assert_eq!(frames.compact.max_x(), 816.0);
}

#[test]
fn a_frame_too_large_to_snap_is_left_as_it_is() {
    let absurd = display(rect(0.0, 0.0, 1920.0, 1080.0), 1e306, None);
    let frames = Frames::new(
        &absurd,
        None,
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
    assert_eq!(frames.compact, rect(860.0, 0.0, 200.0, 32.0));
}

#[test]
fn a_display_too_far_out_for_its_frames_is_covered_whole() {
    let bounds = rect(1.7e308, 0.0, 1.7e308, 1000.0);
    let frames = Frames::new(
        &external(bounds),
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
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
        let frames = Frames::new(
            &screen,
            Some(80.0),
            size(480.0, 200.0),
            &NotchAppearance::default(),
        );
        let centre = |frame: Rect| frame.x() + frame.width() / 2.0;
        assert_eq!(
            Frames::new(
                &screen,
                None,
                size(480.0, 200.0),
                &NotchAppearance::default()
            )
            .compact,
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

// ---- Position on displays without a notch (T-412) -----------------------------------------------

fn placed(position: Option<NotchPosition>, offset: Option<f64>) -> NotchAppearance {
    NotchAppearance {
        position,
        offset: offset.map(|x| Offset { x }),
        ..NotchAppearance::default()
    }
}

/// The frames on a 1920 pt display without a notch at x = 100, with 48 pt compact slots.
fn island_frames(position: Option<NotchPosition>, offset: Option<f64>) -> Frames {
    let screen = external(rect(100.0, 0.0, 1920.0, 1080.0));
    Frames::new(
        &screen,
        Some(48.0),
        size(480.0, 200.0),
        &placed(position, offset),
    )
}

#[test]
fn the_island_sits_centre_left_or_right_along_the_top_edge() {
    // The compact shape is the 200 pt island with 48 pt slots: 296 pt wide.
    let centre = island_frames(Some(NotchPosition::Center), None);
    assert_eq!(centre, island_frames(None, None), "centre is the default");
    assert_eq!(centre.compact, rect(912.0, 0.0, 296.0, 32.0));

    let left = island_frames(Some(NotchPosition::Left), None);
    assert_eq!(left.compact, rect(100.0, 0.0, 296.0, 32.0));
    assert_eq!(
        left.peek,
        rect(100.0, 0.0, 300.0, 36.0),
        "the screen edge cuts the peek"
    );
    assert_eq!(
        left.expanded,
        rect(100.0, 0.0, 480.0, 200.0),
        "the panel stays on screen"
    );

    let right = island_frames(Some(NotchPosition::Right), None);
    assert_eq!(right.compact, rect(1724.0, 0.0, 296.0, 32.0));
    assert_eq!(right.expanded, rect(1540.0, 0.0, 480.0, 200.0));
}

#[test]
fn the_offset_moves_the_island_and_its_panel_along_the_top_edge() {
    let moved = island_frames(None, Some(-50.0));
    assert_eq!(moved.compact, rect(862.0, 0.0, 296.0, 32.0));
    assert_eq!(moved.expanded, rect(770.0, 0.0, 480.0, 200.0));
    let right = island_frames(Some(NotchPosition::Right), Some(-24.0));
    assert_eq!(right.compact, rect(1700.0, 0.0, 296.0, 32.0));
}

#[test]
fn an_offset_at_the_screen_edge_is_kept_and_past_it_is_clamped() {
    assert_eq!(
        island_frames(Some(NotchPosition::Left), Some(0.0)).compact,
        rect(100.0, 0.0, 296.0, 32.0)
    );
    assert_eq!(
        island_frames(Some(NotchPosition::Left), Some(-1.0)).compact,
        rect(100.0, 0.0, 296.0, 32.0)
    );
    assert_eq!(
        island_frames(None, Some(812.0)).compact,
        rect(1724.0, 0.0, 296.0, 32.0),
        "exactly at the right edge"
    );
    assert_eq!(
        island_frames(None, Some(5_000.0)).compact,
        rect(1724.0, 0.0, 296.0, 32.0)
    );
    assert_eq!(
        island_frames(Some(NotchPosition::Right), Some(1.0)).compact,
        rect(1724.0, 0.0, 296.0, 32.0)
    );
    assert_eq!(
        island_frames(None, Some(f64::NEG_INFINITY)).compact,
        rect(100.0, 0.0, 296.0, 32.0)
    );
}

#[test]
fn an_offset_that_is_not_a_number_counts_as_none() {
    assert_eq!(
        island_frames(None, Some(f64::NAN)),
        island_frames(None, None)
    );
}

#[test]
fn an_island_wider_than_the_display_covers_it_wherever_it_is_placed() {
    let tiny = external(rect(0.0, 0.0, 150.0, 30.0));
    for position in [
        NotchPosition::Center,
        NotchPosition::Left,
        NotchPosition::Right,
    ] {
        let frames = Frames::new(
            &tiny,
            None,
            size(480.0, 200.0),
            &placed(Some(position), Some(30.0)),
        );
        assert_eq!(frames.compact, rect(0.0, 0.0, 150.0, 30.0), "{position:?}");
    }
}

#[test]
fn on_a_notched_display_the_shape_always_sits_on_the_notch() {
    let on_notch = Frames::new(
        &macbook(),
        Some(80.0),
        size(480.0, 200.0),
        &NotchAppearance::default(),
    );
    for position in [NotchPosition::Left, NotchPosition::Right] {
        let frames = Frames::new(
            &macbook(),
            Some(80.0),
            size(480.0, 200.0),
            &placed(Some(position), Some(100.0)),
        );
        assert_eq!(frames, on_notch, "{position:?}");
    }
}

// ---- Appearance: plugin, then user, then default, clamped (T-412) -------------------------------

fn corners(top: Option<f64>, bottom: Option<f64>) -> Corners {
    Corners { top, bottom }
}

fn radii(compact: Option<Corners>, expanded: Option<Corners>) -> NotchAppearance {
    NotchAppearance {
        corner_radius: Some(CornerRadius { compact, expanded }),
        ..NotchAppearance::default()
    }
}

/// The resolved (compact, expanded) radii as `(top, bottom)` pairs.
fn resolved_radii(appearance: &NotchAppearance) -> ((f64, f64), (f64, f64)) {
    let radius = appearance.corner_radius.expect("filled");
    let pair = |c: Option<Corners>| {
        let c = c.expect("filled");
        (c.top.expect("filled"), c.bottom.expect("filled"))
    };
    (pair(radius.compact), pair(radius.expanded))
}

#[test]
fn with_nothing_set_every_field_takes_the_built_in_default() {
    let none = NotchAppearance::default();
    assert_eq!(
        appearance(&none, &none, 200.0),
        NotchAppearance {
            corner_radius: Some(CornerRadius {
                compact: Some(corners(Some(8.0), Some(14.0))),
                expanded: Some(corners(Some(14.0), Some(32.0))),
            }),
            position: Some(NotchPosition::Center),
            offset: Some(Offset { x: 0.0 }),
            background: Some(Color::parse("#000000").unwrap()),
            border: None,
            shadow: None,
            spring: Some(Spring::default()),
        }
    );
}

#[test]
fn the_plugin_beats_the_user_who_beats_the_default_field_by_field() {
    let plugin = NotchAppearance {
        corner_radius: Some(CornerRadius {
            compact: Some(corners(Some(4.0), None)),
            expanded: None,
        }),
        position: Some(NotchPosition::Left),
        background: Some(Color::parse("blue").unwrap()),
        ..NotchAppearance::default()
    };
    let user = NotchAppearance {
        corner_radius: Some(CornerRadius {
            compact: Some(corners(Some(8.0), Some(10.0))),
            expanded: Some(corners(None, Some(20.0))),
        }),
        position: Some(NotchPosition::Right),
        offset: Some(Offset { x: 12.0 }),
        background: Some(Color::parse("red").unwrap()),
        border: Some(Border {
            width: 1.0,
            color: Color::parse("white").unwrap(),
        }),
        shadow: Some(Shadow {
            radius: 6.0,
            opacity: 0.3,
        }),
        spring: Some(Spring::new(0.5, 0.9)),
    };
    let look = appearance(&plugin, &user, 200.0);
    assert_eq!(resolved_radii(&look), ((4.0, 10.0), (14.0, 20.0)));
    assert_eq!(look.position, Some(NotchPosition::Left));
    assert_eq!(look.offset, Some(Offset { x: 12.0 }));
    assert_eq!(look.background, Some(Color::parse("blue").unwrap()));
    assert_eq!(look.border, user.border);
    assert_eq!(look.shadow, user.shadow);
    assert_eq!(look.spring, Some(Spring::new(0.5, 0.9)));

    let plugin_spring = NotchAppearance {
        spring: Some(Spring::new(0.2, 0.6)),
        shadow: Some(Shadow {
            radius: 2.0,
            opacity: 0.5,
        }),
        border: Some(Border {
            width: 2.0,
            color: Color::parse("black").unwrap(),
        }),
        offset: Some(Offset { x: -3.0 }),
        ..NotchAppearance::default()
    };
    let look = appearance(&plugin_spring, &user, 200.0);
    assert_eq!(look.spring, plugin_spring.spring);
    assert_eq!(look.shadow, plugin_spring.shadow);
    assert_eq!(look.border, plugin_spring.border);
    assert_eq!(look.offset, Some(Offset { x: -3.0 }));
}

#[test]
fn compact_radii_are_clamped_to_0_to_40() {
    let none = NotchAppearance::default();
    for (set, expected) in [
        (0.0, 0.0),
        (40.0, 40.0),
        (-1.0, 0.0),
        (40.5, 40.0),
        (f64::INFINITY, 40.0),
    ] {
        let set = radii(Some(corners(Some(set), Some(set))), None);
        let (compact, _) = resolved_radii(&appearance(&set, &none, 200.0));
        assert_eq!(compact, (expected, expected));
    }
    let nan = radii(Some(corners(Some(f64::NAN), Some(f64::NAN))), None);
    let (compact, _) = resolved_radii(&appearance(&nan, &none, 200.0));
    assert_eq!(compact, (8.0, 14.0), "not a number takes the default");
}

#[test]
fn expanded_radii_are_clamped_to_0_to_60_and_half_the_panel_height() {
    let none = NotchAppearance::default();
    let expanded = |value: f64, panel_height: f64| {
        let set = radii(None, Some(corners(Some(value), Some(value))));
        resolved_radii(&appearance(&set, &none, panel_height)).1
    };
    assert_eq!(expanded(0.0, 200.0), (0.0, 0.0));
    assert_eq!(expanded(60.0, 200.0), (60.0, 60.0));
    assert_eq!(expanded(61.0, 200.0), (60.0, 60.0));
    assert_eq!(expanded(-5.0, 200.0), (0.0, 0.0));
    assert_eq!(
        expanded(50.0, 100.0),
        (50.0, 50.0),
        "exactly half the height"
    );
    assert_eq!(expanded(51.0, 100.0), (50.0, 50.0));
    assert_eq!(expanded(60.0, 60.0), (30.0, 30.0));
    assert_eq!(expanded(f64::NAN, 200.0), (14.0, 32.0));
    let default = resolved_radii(&appearance(&none, &none, 60.0)).1;
    assert_eq!(default, (14.0, 30.0), "the default bottom 32 is cut too");
    let default = resolved_radii(&appearance(&none, &none, 20.0)).1;
    assert_eq!(default, (10.0, 10.0), "the default top 14 is cut too");
    assert_eq!(
        expanded(60.0, f64::NAN),
        (60.0, 60.0),
        "a height that isn't a number caps nothing"
    );
}

#[test]
fn a_border_is_0_to_4_wide_and_a_shadow_is_0_to_64_pt_and_never_over_opaque() {
    let none = NotchAppearance::default();
    let look = |width: f64, radius: f64, opacity: f64| {
        let set = NotchAppearance {
            border: Some(Border {
                width,
                color: Color::parse("white").unwrap(),
            }),
            shadow: Some(Shadow { radius, opacity }),
            ..NotchAppearance::default()
        };
        let look = appearance(&set, &none, 200.0);
        let (border, shadow) = (look.border.unwrap(), look.shadow.unwrap());
        (border.width, shadow.radius, shadow.opacity)
    };
    assert_eq!(look(0.0, 0.0, 0.0), (0.0, 0.0, 0.0));
    assert_eq!(look(4.0, 10.0, 1.0), (4.0, 10.0, 1.0));
    assert_eq!(look(4.0, 64.0, 1.0), (4.0, 64.0, 1.0));
    assert_eq!(
        look(4.0, 1e9, 1.0),
        (4.0, 64.0, 1.0),
        "a huge blur would stall the host renderer"
    );
    assert_eq!(look(4.5, -1.0, 1.5), (4.0, 0.0, 1.0));
    assert_eq!(look(-1.0, 10.0, -0.5), (0.0, 10.0, 0.0));
    assert_eq!(look(f64::NAN, f64::NAN, f64::NAN), (0.0, 0.0, 0.0));
}

#[test]
fn an_offset_that_is_not_a_number_resolves_to_none() {
    let set = placed(None, Some(f64::NAN));
    let look = appearance(&set, &NotchAppearance::default(), 200.0);
    assert_eq!(look.offset, Some(Offset { x: 0.0 }));
}

#[test]
fn an_expanded_radius_that_is_not_a_number_takes_the_default_cut_to_half_the_height() {
    let set = radii(None, Some(corners(None, Some(f64::NAN))));
    let look = appearance(&set, &NotchAppearance::default(), 60.0);
    assert_eq!(resolved_radii(&look).1, (14.0, 30.0));
}
