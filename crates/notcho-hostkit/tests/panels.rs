//! One window per monitor, its notch moved by its state frames (spec §15.2, §15.5): what
//! `NotchoHostKit`'s `NotchPanels` and the macOS panels' SwiftUI animation do, stepped by the host
//! (ADR 0025): the springs, the 150 ms cross-fade, and hover and clicks on the shape the notch is
//! moving to.

use notcho_hostkit::click_through::Pointer;
use notcho_hostkit::displays::Monitor;
use notcho_hostkit::geometry::{PixelPoint, PixelRect, Point, Rect};
use notcho_hostkit::mouse::MouseAction;
use notcho_hostkit::panels::{CROSS_FADE, Layer, Panels};
use notcho_hostkit::shape::NotchShape;
use notcho_protocol::event::PointerKind;
use notcho_protocol::frame::{StateFrame, VisiblePlugins};
use notcho_protocol::geometry::DisplayId;

fn id(name: &str) -> DisplayId {
    DisplayId::new(name).unwrap()
}

/// A (1512 × 982 pt at 2x) at the origin, B (1920 × 1080 at 1x) to its right.
fn monitors() -> Vec<Monitor> {
    let a = PixelRect {
        left: 0,
        top: 0,
        right: 3024,
        bottom: 1964,
    };
    let b = PixelRect {
        left: 3024,
        top: 0,
        right: 4944,
        bottom: 1080,
    };
    vec![
        Monitor::new(id("A"), a, a, 2.0, false).unwrap(),
        Monitor::new(id("B"), b, b, 1.0, false).unwrap(),
    ]
}

const SPRING: &str = r#"{"type":"spring","value":{"response":0.38,"dampingFraction":0.82}}"#;
const NONE: &str = r#"{"type":"none"}"#;
const FADE: &str = r#"{"type":"crossFade"}"#;

/// A state frame for `display` with its frame in global points, as the core sends it.
fn frame(seq: u64, display: &str, state: &str, r: Rect, animation: &str) -> StateFrame {
    frame_in(seq, display, state, r, animation, "#000000")
}

fn frame_in(
    seq: u64,
    display: &str,
    state: &str,
    r: Rect,
    animation: &str,
    background: &str,
) -> StateFrame {
    serde_json::from_str(&format!(
        r#"{{"seq":{seq},"state":{{"type":"{state}"}},"display":"{display}",
            "frame":{{"x":{},"y":{},"width":{},"height":{}}},
            "animation":{animation},
            "appearance":{{"cornerRadius":{{"compact":{{"top":6,"bottom":14}}}},"background":"{background}"}}}}"#,
        r.x, r.y, r.width, r.height
    ))
    .unwrap()
}

/// The island on A, display-local, and a peek a bit wider.
fn island() -> Rect {
    Rect::new(576.0, 0.0, 360.0, 32.0)
}

fn wide() -> Rect {
    Rect::new(456.0, 0.0, 600.0, 32.0)
}

fn shape(r: Rect) -> NotchShape {
    NotchShape::new(r, 6.0, 14.0)
}

/// Each layer's shape and opacity.
fn drawn(panels: &Panels, display: &str) -> Vec<(NotchShape, f64)> {
    panels
        .layers(&id(display))
        .into_iter()
        .map(|Layer { look, opacity }| (look.shape, opacity))
        .collect()
}

fn kinds(actions: &[MouseAction]) -> Vec<String> {
    actions
        .iter()
        .map(|action| match action {
            MouseAction::TakesMouse { display, takes } => {
                format!("{} takes {takes}", display.as_str())
            }
            MouseAction::Send(event) => format!("{} {:?}", event.display.as_str(), event.kind),
        })
        .collect()
}

#[test]
fn a_frame_draws_its_notch_on_its_own_display_local() {
    let mut panels = Panels::new(monitors());
    assert!(panels.layers(&id("A")).is_empty(), "nothing before a frame");
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    let on_b = Rect::new(3024.0 + 780.0, 0.0, 360.0, 32.0);
    panels.apply_state(&frame(1, "B", "idle", on_b, NONE));
    assert_eq!(drawn(&panels, "A"), [(shape(island()), 1.0)]);
    assert_eq!(
        drawn(&panels, "B"),
        [(shape(Rect::new(780.0, 0.0, 360.0, 32.0)), 1.0)],
        "B's frame is global; its window draws it from B's origin"
    );
    assert!(!panels.step(1.0 / 60.0), "a jump doesn't animate");
}

#[test]
fn a_frame_for_a_display_not_connected_is_dropped() {
    let mut panels = Panels::new(monitors());
    let actions = panels.apply_state(&frame(1, "C", "idle", island(), NONE));
    assert!(actions.is_empty());
    assert!(panels.layers(&id("C")).is_empty());
    assert!(!panels.step(0.1));
}

#[test]
fn an_older_frame_than_the_last_one_applied_is_dropped() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(5, "A", "idle", island(), NONE));
    panels.apply_state(&frame(4, "A", "peek", wide(), NONE));
    assert_eq!(drawn(&panels, "A"), [(shape(island()), 1.0)]);
    panels.apply_state(&frame(1, "B", "idle", island(), NONE));
    assert_eq!(
        drawn(&panels, "B").len(),
        1,
        "each display counts on its own"
    );
}

#[test]
fn a_spring_moves_the_shape_from_where_it_is_until_it_settles() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame(2, "A", "peek", wide(), SPRING));
    assert_eq!(
        drawn(&panels, "A"),
        [(shape(island()), 1.0)],
        "not moved yet"
    );
    assert!(panels.step(0.05));
    let [(mid, 1.0)] = drawn(&panels, "A")[..] else {
        panic!("one opaque layer")
    };
    let f = mid.frame();
    assert!(f.width > 360.0 && f.width < 600.0, "part way: {}", f.width);
    assert!(f.x < 576.0 && f.x > 456.0);
    while panels.step(1.0 / 120.0) {}
    assert_eq!(drawn(&panels, "A"), [(shape(wide()), 1.0)]);
    assert!(!panels.step(1.0 / 120.0), "at rest the clock can stop");
}

#[test]
fn a_frame_mid_spring_retargets_from_where_the_shape_is() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame(2, "A", "peek", wide(), SPRING));
    panels.step(0.05);
    let before = drawn(&panels, "A");
    panels.apply_state(&frame(3, "A", "idle", island(), SPRING));
    assert_eq!(drawn(&panels, "A"), before, "no jump at the retarget");
    panels.step(0.01);
    let after = drawn(&panels, "A")[0].0.frame().width;
    assert!(
        after > before[0].0.frame().width,
        "it keeps its velocity: still widening for a moment"
    );
    while panels.step(1.0 / 60.0) {}
    assert_eq!(drawn(&panels, "A"), [(shape(island()), 1.0)]);
}

#[test]
fn a_look_change_arrives_with_the_moving_shape() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame_in(2, "A", "peek", wide(), SPRING, "#FF0000"));
    panels.step(0.05);
    let layer = panels.layers(&id("A")).remove(0);
    assert_eq!(layer.look.border, None);
    assert_ne!(layer.look.shape, shape(wide()), "the shape still moving");
}

/// The background moves to its new colour with the shape's spring, as SwiftUI animates it.
#[test]
fn a_colour_change_animates_with_the_spring() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame_in(2, "A", "peek", wide(), SPRING, "#FF0000"));
    let [red, green, blue, alpha] = background(&panels);
    assert_eq!(
        [red, green, blue, alpha],
        [0.0, 0.0, 0.0, 1.0],
        "from where it was"
    );
    panels.step(0.05);
    let [red, ..] = background(&panels);
    assert!(red > 0.0 && red < 1.0, "on the way: {red}");
    while panels.step(1.0 / 60.0) {}
    assert_eq!(background(&panels), [1.0, 0.0, 0.0, 1.0]);
}

/// An underdamped spring overshoots; a colour stays within 0–1.
#[test]
fn an_animated_colour_stays_within_its_range() {
    let bouncy = r#"{"type":"spring","value":{"response":0.5,"dampingFraction":0.5}}"#;
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame_in(2, "A", "peek", wide(), bouncy, "#FFFFFF80"));
    let mut peak: f64 = 0.0;
    while panels.step(1.0 / 120.0) {
        let c = background(&panels);
        assert!(c.iter().all(|v| (0.0..=1.0).contains(v)), "{c:?}");
        peak = peak.max(c[0]);
    }
    assert_eq!(peak, 1.0, "it reached the top, held there");
    assert_eq!(background(&panels), [1.0, 1.0, 1.0, 128.0 / 255.0]);
}

/// A semantic background (spec §10.5) animates as its palette value.
#[test]
fn a_named_colour_animates_as_its_value() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame_in(2, "A", "peek", wide(), NONE, "white"));
    assert_eq!(background(&panels), [1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn without_a_spring_a_colour_jumps() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame_in(2, "A", "peek", wide(), NONE, "#00FF00"));
    assert_eq!(background(&panels), [0.0, 1.0, 0.0, 1.0]);
    panels.apply_state(&frame_in(3, "A", "idle", island(), FADE, "#0000FF"));
    let layers = panels.layers(&id("A"));
    assert_eq!(
        layers[1].look.background.components(1.0),
        [0.0, 0.0, 1.0, 1.0]
    );
}

/// Whose trees each notch shows (spec §9.5) comes with its state frames.
#[test]
fn each_notch_shows_the_plugins_its_last_frame_names() {
    let mut panels = Panels::new(monitors());
    assert_eq!(panels.visible(&id("A")), VisiblePlugins::default());
    let mut shown = frame(1, "A", "idle", island(), NONE);
    shown.visible.compact = Some("c".into());
    panels.apply_state(&shown);
    assert_eq!(panels.visible(&id("A")).compact.as_deref(), Some("c"));
    assert_eq!(panels.visible(&id("B")), VisiblePlugins::default());
    panels.apply_state(&frame(2, "A", "hidden", island(), NONE));
    assert_eq!(
        panels.visible(&id("A")),
        VisiblePlugins::default(),
        "hidden shows none"
    );
}

fn background(panels: &Panels) -> [f64; 4] {
    panels.layers(&id("A"))[0].look.background.components(1.0)
}

#[test]
fn hidden_draws_nothing_at_once_and_showing_again_jumps_there() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame(2, "A", "peek", wide(), SPRING));
    panels.step(0.05);
    panels.apply_state(&frame(3, "A", "hidden", island(), NONE));
    assert!(panels.layers(&id("A")).is_empty());
    assert!(!panels.step(0.01), "nothing left to animate");
    panels.apply_state(&frame(4, "A", "idle", island(), SPRING));
    assert_eq!(
        drawn(&panels, "A"),
        [(shape(island()), 1.0)],
        "not sprung from where it was hidden"
    );
    assert!(!panels.step(0.01));
}

#[test]
fn a_cross_fade_jumps_and_fades_the_old_look_out_and_the_new_one_in() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame(2, "A", "peek", wide(), FADE));
    assert_eq!(
        drawn(&panels, "A"),
        [(shape(island()), 1.0), (shape(wide()), 0.0)]
    );
    assert!(panels.step(CROSS_FADE / 3.0));
    let layers = drawn(&panels, "A");
    assert!((layers[0].1 - 2.0 / 3.0).abs() < 1e-9 && (layers[1].1 - 1.0 / 3.0).abs() < 1e-9);
    assert!(!panels.step(CROSS_FADE), "done after 150 ms");
    assert_eq!(drawn(&panels, "A"), [(shape(wide()), 1.0)]);
}

#[test]
fn a_cross_fade_from_hidden_only_fades_in() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), FADE));
    assert_eq!(drawn(&panels, "A"), [(shape(island()), 0.0)]);
    assert!(panels.step(CROSS_FADE / 2.0));
    assert_eq!(drawn(&panels, "A"), [(shape(island()), 0.5)]);
    assert!(!panels.step(CROSS_FADE / 2.0), "over at exactly 150 ms");
    assert_eq!(drawn(&panels, "A"), [(shape(island()), 1.0)]);
}

#[test]
fn a_cross_fade_mid_spring_fades_from_where_the_shape_is() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame(2, "A", "peek", wide(), SPRING));
    panels.step(0.05);
    let mid = drawn(&panels, "A")[0].0;
    panels.apply_state(&frame(3, "A", "idle", island(), FADE));
    assert_eq!(drawn(&panels, "A"), [(mid, 1.0), (shape(island()), 0.0)]);
    panels.apply_state(&frame(4, "A", "idle", island(), NONE));
    assert_eq!(
        drawn(&panels, "A"),
        [(shape(island()), 1.0)],
        "a jump ends the fade"
    );
}

#[test]
fn a_step_without_time_does_nothing() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), FADE));
    for dt in [0.0, -1.0, f64::NAN] {
        assert!(panels.step(dt));
        assert_eq!(drawn(&panels, "A"), [(shape(island()), 0.0)]);
    }
}

/// Hit testing follows the shape the notch is moving to, not the one drawn mid-flight (§15.2).
#[test]
fn the_pointer_on_the_shape_it_moves_to_takes_the_mouse_and_hovers() {
    let mut panels = Panels::new(monitors());
    let on_wide_only = PixelPoint {
        x: 470 * 2,
        y: 10 * 2,
    };
    assert!(panels.moved(on_wide_only).is_empty(), "nothing drawn yet");
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    let actions = panels.apply_state(&frame(2, "A", "peek", wide(), SPRING));
    assert_eq!(kinds(&actions), ["A takes true", "A Enter"]);
    assert_eq!(
        kinds(&panels.moved(PixelPoint {
            x: 471 * 2,
            y: 10 * 2
        })),
        ["A Move(Point { x: 471.0, y: 10.0 })"]
    );
    assert_eq!(
        kinds(&panels.pressed(PixelPoint {
            x: 471 * 2,
            y: 10 * 2
        })),
        ["A Click(Point { x: 471.0, y: 10.0 })"]
    );
    let hidden = panels.apply_state(&frame(3, "A", "hidden", wide(), NONE));
    assert_eq!(kinds(&hidden), ["A takes false", "A Exit"]);
}

#[test]
fn a_press_off_every_shape_is_a_click_outside_each_notch_drawn() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame(
        1,
        "B",
        "idle",
        Rect::new(3804.0, 0.0, 360.0, 32.0),
        NONE,
    ));
    let actions = panels.pressed(PixelPoint { x: 100, y: 900 });
    assert_eq!(
        actions
            .iter()
            .filter_map(|a| match a {
                MouseAction::Send(e) if e.kind == PointerKind::ClickOutside =>
                    Some(e.display.as_str().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["A", "B"]
    );
}

#[test]
fn the_clock_runs_while_any_display_moves() {
    let mut panels = Panels::new(monitors());
    let on_b = |r: Rect| Rect::new(3024.0 + r.x, r.y, r.width, r.height);
    for (display, r) in [("A", island()), ("B", on_b(island()))] {
        panels.apply_state(&frame(1, display, "idle", r, NONE));
    }
    panels.apply_state(&frame(2, "A", "peek", wide(), SPRING));
    panels.apply_state(&frame(2, "B", "peek", on_b(wide()), SPRING));
    assert!(panels.step(0.05), "both moving");
    assert_ne!(drawn(&panels, "B")[0].0, shape(island()), "B moved too");
    panels.apply_state(&frame(3, "B", "peek", on_b(wide()), NONE));
    assert!(panels.step(0.01), "A still moving");
}

/// On Wayland the pointer comes display-local, from the window it is over (ADR 0026).
#[test]
fn a_display_local_pointer_hovers_clicks_and_leaves() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    let at = |x, y| Pointer {
        display: id("A"),
        location: Point::new(x, y),
    };
    assert_eq!(
        kinds(&panels.moved_on(at(600.0, 10.0))),
        [
            "A takes true",
            "A Enter",
            "A Move(Point { x: 600.0, y: 10.0 })"
        ]
    );
    assert_eq!(
        kinds(&panels.pressed_on(at(600.0, 10.0))),
        ["A Click(Point { x: 600.0, y: 10.0 })"]
    );
    assert_eq!(kinds(&panels.left(&id("A"))), ["A takes false", "A Exit"]);
}

/// The input region is the shape the notch is moving to, in rows of pixels at the window's
/// scale; none while hidden, or for a display nothing was sent for.
#[test]
fn the_input_region_is_the_shape_it_moves_to() {
    let mut panels = Panels::new(monitors());
    assert!(panels.input_region(&id("A"), 1.0).is_empty(), "nothing yet");
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame(2, "A", "peek", wide(), SPRING));
    panels.step(0.05);
    assert_eq!(panels.input_region(&id("A"), 1.0), shape(wide()).spans(1.0));
    assert_eq!(panels.input_region(&id("A"), 2.0), shape(wide()).spans(2.0));
    assert!(
        panels.input_region(&id("B"), 1.0).is_empty(),
        "nothing sent"
    );
    panels.apply_state(&frame(3, "A", "hidden", wide(), NONE));
    assert!(panels.input_region(&id("A"), 1.0).is_empty(), "hidden");
}

/// The monitors change (Windows' `WM_DISPLAYCHANGE`, `WM_DPICHANGED`, a taskbar moved): a display
/// that goes is forgotten with its notch, letting the pointer go; one that comes takes frames.
#[test]
fn a_display_that_goes_drops_its_notch_and_lets_the_pointer_go() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    let on_b = Rect::new(3024.0 + 780.0, 0.0, 360.0, 32.0);
    panels.apply_state(&frame(1, "B", "idle", on_b, NONE));
    let over_b = PixelPoint {
        x: 3024 + 790,
        y: 10,
    };
    assert_eq!(
        kinds(&panels.moved(over_b)),
        [
            "B takes true",
            "B Enter",
            "B Move(Point { x: 790.0, y: 10.0 })"
        ]
    );
    let only_a = vec![monitors().remove(0)];
    assert_eq!(
        kinds(&panels.set_monitors(only_a)),
        ["B takes false", "B Exit"]
    );
    assert!(panels.layers(&id("B")).is_empty(), "B's notch is gone");
    assert_eq!(drawn(&panels, "A"), [(shape(island()), 1.0)], "A keeps its");
    assert!(
        panels.moved(over_b).is_empty(),
        "the pointer is on no display"
    );
    assert!(
        panels
            .apply_state(&frame(2, "B", "peek", on_b, NONE))
            .is_empty()
            && panels.layers(&id("B")).is_empty(),
        "a frame for B is dropped while it is gone"
    );
}

#[test]
fn a_display_that_comes_takes_frames() {
    let mut panels = Panels::new(vec![monitors().remove(0)]);
    let on_b = Rect::new(3024.0 + 780.0, 0.0, 360.0, 32.0);
    panels.apply_state(&frame(1, "B", "idle", on_b, NONE));
    assert!(panels.set_monitors(monitors()).is_empty(), "nothing drawn");
    panels.apply_state(&frame(2, "B", "idle", on_b, NONE));
    assert_eq!(
        drawn(&panels, "B"),
        [(shape(Rect::new(780.0, 0.0, 360.0, 32.0)), 1.0)]
    );
    let over_b = PixelPoint {
        x: 3024 + 790,
        y: 10,
    };
    assert_eq!(
        kinds(&panels.moved(over_b)),
        [
            "B takes true",
            "B Enter",
            "B Move(Point { x: 790.0, y: 10.0 })"
        ],
        "the pointer finds the new display"
    );
}

/// Monitors come and go (Linux follows GDK's monitor list): a display that goes is forgotten with
/// its notch, one that comes takes frames, and the pointer is found on the new layout.
#[test]
fn a_new_monitor_layout_forgets_the_displays_that_went() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(1, "A", "idle", island(), NONE));
    panels.apply_state(&frame(1, "B", "idle", island(), NONE));
    let c = PixelRect {
        left: 3024,
        top: 0,
        right: 4304,
        bottom: 720,
    };
    let kept = monitors().into_iter().take(1);
    panels.set_monitors(
        kept.chain([Monitor::new(id("C"), c, c, 1.0, false).unwrap()])
            .collect(),
    );
    assert_eq!(drawn(&panels, "A"), [(shape(island()), 1.0)], "A stays");
    assert!(panels.layers(&id("B")).is_empty(), "B went");
    panels.apply_state(&frame(2, "B", "idle", island(), NONE));
    assert!(panels.layers(&id("B")).is_empty(), "B isn't connected");
    let on_c = Rect::new(3024.0 + 576.0, 0.0, 360.0, 32.0);
    panels.apply_state(&frame(1, "C", "idle", on_c, NONE));
    assert_eq!(drawn(&panels, "C"), [(shape(island()), 1.0)], "C came");
    assert_eq!(
        kinds(&panels.moved(PixelPoint { x: 3624, y: 20 })),
        [
            "C takes true",
            "C Enter",
            "C Move(Point { x: 600.0, y: 20.0 })"
        ],
        "the pointer is found on C, where B was"
    );
}

/// An app that is another notcho app's guest draws no notch (spec §15.8): its windows draw
/// nothing and let the pointer through, and it draws the last frames once it hosts.
#[test]
fn an_app_that_doesn_t_host_draws_nothing_until_it_does() {
    let mut panels = Panels::new(monitors());
    let mut shown = frame(1, "A", "peek", wide(), NONE);
    shown.visible.compact = Some("c".into());
    panels.apply_state(&shown);
    panels.moved(PixelPoint { x: 471 * 2, y: 20 });
    let off = panels.set_drawing(false);
    assert_eq!(
        kinds(&off),
        ["A takes false", "A Exit"],
        "the pointer was on it"
    );
    assert!(panels.layers(&id("A")).is_empty());
    assert_eq!(panels.visible(&id("A")), VisiblePlugins::default());
    assert!(panels.input_region(&id("A"), 2.0).is_empty());
    assert!(panels.set_drawing(false).is_empty(), "no change");
    let held = panels.apply_state(&frame(2, "A", "idle", island(), SPRING));
    assert!(held.is_empty(), "frames are kept, not drawn");
    assert!(panels.layers(&id("A")).is_empty());
    let on = panels.set_drawing(true);
    assert!(kinds(&on).is_empty(), "the pointer isn't on the island");
    assert_eq!(
        drawn(&panels, "A"),
        [(shape(island()), 1.0)],
        "its last frame, in place"
    );
    assert!(panels.set_drawing(true).is_empty(), "no change");
}

#[test]
fn a_display_that_went_while_the_app_didn_t_draw_isn_t_drawn_again() {
    let mut panels = Panels::new(monitors());
    panels.apply_state(&frame(
        1,
        "B",
        "idle",
        Rect::new(3804.0, 0.0, 360.0, 32.0),
        NONE,
    ));
    panels.set_drawing(false);
    panels.set_monitors(monitors()[..1].to_vec());
    panels.set_monitors(monitors());
    panels.set_drawing(true);
    assert!(panels.layers(&id("B")).is_empty());
}
