//! Hover, clicks and click-through from the pointer (ADR 0002): `NotchoHostKit`'s `MouseTests`,
//! with physical pixels in, and what to switch and send out.

use notcho_hostkit::click_through::Pointer;
use notcho_hostkit::displays::Monitor;
use notcho_hostkit::geometry::{PixelPoint, PixelRect, Point, Rect};
use notcho_hostkit::mouse::{Mouse, MouseAction};
use notcho_hostkit::shape::NotchShape;
use notcho_protocol::event::PointerKind;
use notcho_protocol::geometry::DisplayId;

fn id(name: &str) -> DisplayId {
    DisplayId::new(name).unwrap()
}

/// Side by side: A (1512 × 982 pt at 2x) at the origin, B (1920 × 1080 at 1x) to its right.
fn monitor(name: &str, left: i32, right: i32, bottom: i32, scale: f64) -> Monitor {
    let r = PixelRect {
        left,
        top: 0,
        right,
        bottom,
    };
    Monitor::new(id(name), r, r, scale, false).unwrap()
}

/// Display-local: 600–900 across, 32 pt down from the top.
fn notch() -> NotchShape {
    NotchShape::new(Rect::new(600.0, 0.0, 300.0, 32.0), 0.0, 14.0)
}

fn on_a(x: i32, y: i32) -> PixelPoint {
    PixelPoint { x: x * 2, y: y * 2 }
}

fn on_b(x: i32, y: i32) -> PixelPoint {
    PixelPoint { x: 3024 + x, y }
}

/// The actions as one log, as `NotchoHostKit`'s recorder writes them.
fn log(actions: Vec<MouseAction>) -> Vec<String> {
    actions
        .into_iter()
        .map(|action| match action {
            MouseAction::TakesMouse { display, takes } => format!(
                "{} {} the mouse",
                display.as_str(),
                if takes { "takes" } else { "ignores" }
            ),
            MouseAction::Send(event) => {
                let kind = match event.kind {
                    PointerKind::Enter => "enter".to_owned(),
                    PointerKind::Exit => "exit".to_owned(),
                    PointerKind::Move(p) => format!("move {},{}", p.x(), p.y()),
                    PointerKind::Click(p) => format!("click {},{}", p.x(), p.y()),
                    PointerKind::ClickOutside => "clickOutside".to_owned(),
                };
                format!("{} {kind}", event.display.as_str())
            }
        })
        .collect()
}

fn mouse() -> Mouse {
    let mut mouse = Mouse::new(vec![
        monitor("A", 0, 3024, 1964, 2.0),
        monitor("B", 3024, 4944, 1080, 1.0),
    ]);
    mouse.shape_changed(&id("A"), Some(notch()));
    mouse
}

#[test]
fn coming_onto_the_shape_takes_the_mouse_enters_and_moves() {
    let mut mouse = mouse();
    assert!(
        mouse.moved(on_a(100, 100)).is_empty(),
        "off the shape the window ignores the mouse and the core hears nothing"
    );
    let mut all = mouse.moved(on_a(700, 10));
    all.extend(mouse.moved(on_a(710, 12)));
    all.extend(mouse.moved(on_a(700, 100)));
    assert_eq!(
        log(all),
        [
            "A takes the mouse",
            "A enter",
            "A move 700,10",
            "A move 710,12",
            "A ignores the mouse",
            "A exit"
        ]
    );
}

/// The pointer thrown against the top of the screen sits on its top row: on the notch.
#[test]
fn the_top_edge_of_a_screen_is_on_it() {
    let mut mouse = mouse();
    assert_eq!(
        log(mouse.moved(PixelPoint { x: 1400, y: 0 })),
        ["A takes the mouse", "A enter", "A move 700,0"]
    );
    assert_eq!(
        log(mouse.moved(PixelPoint { x: 1400, y: 1964 })),
        ["A ignores the mouse", "A exit"],
        "the bottom edge belongs below it"
    );
}

#[test]
fn points_are_local_to_the_display_they_are_on() {
    let mut mouse = mouse();
    mouse.shape_changed(&id("B"), Some(notch()));
    assert_eq!(
        log(mouse.moved(on_b(800, 20))),
        ["B takes the mouse", "B enter", "B move 800,20"]
    );
}

#[test]
fn a_pointer_off_every_screen_leaves_the_shape() {
    let mut mouse = mouse();
    mouse.moved(on_a(700, 10));
    assert_eq!(
        log(mouse.moved(PixelPoint { x: -5, y: 500 })),
        ["A ignores the mouse", "A exit"]
    );
}

/// The shape grows under a still pointer (hotkey, alert) or goes (hidden): decided again at once.
#[test]
fn a_shape_change_is_decided_with_the_last_pointer() {
    let mut mouse = mouse();
    mouse.moved(on_a(700, 100));
    let grown = NotchShape::new(Rect::new(500.0, 0.0, 500.0, 200.0), 0.0, 32.0);
    let mut all = mouse.shape_changed(&id("A"), Some(grown));
    all.extend(mouse.shape_changed(&id("A"), None));
    assert_eq!(
        log(all),
        [
            "A takes the mouse",
            "A enter",
            "A ignores the mouse",
            "A exit"
        ]
    );
}

#[test]
fn a_click_on_the_shape_is_a_click_on_its_notch() {
    let mut mouse = mouse();
    mouse.moved(on_a(700, 10));
    assert_eq!(log(mouse.pressed(on_a(701, 11))), ["A click 701,11"]);
}

/// A press with no move before it (a click right after a jump) is decided from where it is.
#[test]
fn a_click_without_a_move_first_is_decided_where_it_is() {
    let mut mouse = mouse();
    assert_eq!(
        log(mouse.pressed(on_a(700, 10))),
        ["A takes the mouse", "A enter", "A click 700,10"]
    );
}

/// Anywhere else (the taskbar, another app, another display) is outside every notch drawn.
#[test]
fn a_click_off_the_shape_is_outside_every_notch_drawn() {
    let mut mouse = mouse();
    mouse.shape_changed(&id("B"), Some(notch()));
    mouse.shape_changed(&id("C"), Some(notch()));
    mouse.shape_changed(&id("C"), None);
    assert_eq!(
        log(mouse.pressed(on_a(100, 10))),
        ["A clickOutside", "B clickOutside"]
    );
}

#[test]
fn the_display_the_pointer_is_on_is_the_monitor_under_it() {
    let mouse = mouse();
    let at = |p| mouse.display_at(p).map(DisplayId::as_str);
    assert_eq!(at(on_a(100, 0)), Some("A"), "pushed against A's top");
    assert_eq!(at(on_b(0, 500)), Some("B"));
    assert_eq!(at(PixelPoint { x: -1, y: 10 }), None);
}

/// The monitors change (one plugged in, a scale changed): the next move is placed on the new ones.
#[test]
fn new_monitors_place_the_next_move() {
    let mut mouse = mouse();
    mouse.set_monitors(vec![monitor("A", 0, 1512, 982, 1.0)]);
    assert_eq!(
        log(mouse.moved(PixelPoint { x: 700, y: 10 })),
        ["A takes the mouse", "A enter", "A move 700,10"]
    );
}

fn local(display: &str, x: f64, y: f64) -> Pointer {
    Pointer {
        display: id(display),
        location: Point::new(x, y),
    }
}

/// Where the OS reports the pointer only over the host's own windows, display-local in points
/// (Wayland, ADR 0026), it comes in as it is, with no monitor lookup.
#[test]
fn a_display_local_pointer_hovers_and_clicks_as_it_is() {
    let mut mouse = mouse();
    assert_eq!(
        log(mouse.moved_on(local("A", 700.5, 10.25))),
        ["A takes the mouse", "A enter", "A move 700.5,10.25"]
    );
    assert_eq!(
        log(mouse.pressed_on(local("A", 701.0, 11.0))),
        ["A click 701,11"]
    );
    assert_eq!(log(mouse.left(&id("B"))), Vec::<String>::new(), "not on B");
    assert_eq!(log(mouse.left(&id("A"))), ["A ignores the mouse", "A exit"]);
}

/// The input region is rounded outward, so a press can land on the window just off the shape.
#[test]
fn a_display_local_press_off_the_shape_is_outside_every_notch_drawn() {
    let mut mouse = mouse();
    assert_eq!(
        log(mouse.pressed_on(local("A", 599.5, 10.0))),
        ["A clickOutside"]
    );
}
