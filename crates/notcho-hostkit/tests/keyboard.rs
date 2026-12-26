//! When a display's panel holds the keyboard (spec §8.3, §15.2): `NotchoHostKit`'s `Keyboard`
//! and `KeyFocus`. The core says when the panel is focused in its state frames; the host takes
//! the keyboard then, gives it back on collapse, and reports the system taking it as focus lost,
//! which is how a Wayland host sees a click outside every surface (ADR 0026).

use notcho_hostkit::keyboard::{KeyAction, Keyboard};
use notcho_protocol::event::HostEvent;
use notcho_protocol::frame::StateFrame;
use notcho_protocol::geometry::DisplayId;

fn id(name: &str) -> DisplayId {
    DisplayId::new(name).unwrap()
}

/// A state frame of `display` in `state`, focused or not, as the core writes it.
fn state(seq: u64, display: &str, state: &str, focused: bool) -> StateFrame {
    let value = if ["expanding", "expanded"].contains(&state) {
        format!(r#","value":{{"openedBy":"user","focused":{focused}}}"#)
    } else {
        String::new()
    };
    serde_json::from_str(&format!(
        r#"{{"seq":{seq},"state":{{"type":"{state}"{value}}},"display":"{display}",
            "frame":{{"x":0,"y":0,"width":200,"height":32}},"animation":{{"type":"none"}},
            "appearance":{{"cornerRadius":{{"compact":{{"top":0,"bottom":14}}}}}}}}"#
    ))
    .unwrap()
}

/// What the host does, as one log.
fn log(actions: Vec<KeyAction>) -> Vec<String> {
    actions
        .into_iter()
        .map(|action| match action {
            KeyAction::BecomeKey(d) => format!("{} key", d.as_str()),
            KeyAction::ResignKey(d) => format!("{} resigns", d.as_str()),
            KeyAction::Send(event) => serde_json::to_string(&event).unwrap(),
        })
        .collect()
}

#[test]
fn a_focused_open_panel_takes_the_keyboard_and_collapsing_gives_it_back() {
    let mut k = Keyboard::default();
    assert_eq!(log(k.state(&state(1, "A", "expanding", true))), ["A key"]);
    assert!(k.state(&state(2, "A", "expanded", true)).is_empty(), "once");
    assert_eq!(
        log(k.state(&state(3, "A", "collapsing", false))),
        ["A resigns"]
    );
    assert!(k.state(&state(4, "A", "idle", false)).is_empty());
}

#[test]
fn a_hover_opened_panel_leaves_the_keyboard_alone() {
    let mut k = Keyboard::default();
    for (seq, s) in [(1, "peek"), (2, "expanded"), (3, "hidden")] {
        assert!(k.state(&state(seq, "A", s, false)).is_empty(), "{s}");
    }
}

#[test]
fn each_display_s_panel_has_its_own_keyboard() {
    let mut k = Keyboard::default();
    let mut all = log(k.state(&state(1, "A", "expanded", true)));
    all.extend(log(k.state(&state(1, "B", "idle", false))));
    all.extend(log(k.state(&state(2, "B", "expanded", true))));
    all.extend(log(k.state(&state(2, "A", "idle", false))));
    assert_eq!(all, ["A key", "B key", "A resigns"]);
}

#[test]
fn an_older_frame_than_the_last_one_is_ignored() {
    let mut k = Keyboard::default();
    k.state(&state(5, "A", "expanded", true));
    assert!(k.state(&state(4, "A", "idle", false)).is_empty());
}

#[test]
fn the_system_taking_the_keyboard_is_focus_lost_once() {
    let mut k = Keyboard::default();
    k.state(&state(1, "A", "expanded", true));
    assert_eq!(
        log(k.resigned(&id("A"))),
        [r#"{"type":"focus","value":false}"#]
    );
    assert!(k.resigned(&id("A")).is_empty(), "already lost");
    assert!(k.resigned(&id("B")).is_empty(), "B never had it");
    assert!(
        k.state(&state(2, "A", "idle", false)).is_empty(),
        "already given back"
    );
}

/// Focused frames the core sent before it heard of the loss don't take the keyboard back.
#[test]
fn focused_frames_after_the_loss_are_stale_until_one_isn_t() {
    let mut k = Keyboard::default();
    k.state(&state(1, "A", "expanded", true));
    k.resigned(&id("A"));
    assert!(
        k.state(&state(2, "A", "expanded", true)).is_empty(),
        "stale"
    );
    assert!(k.state(&state(3, "A", "collapsing", false)).is_empty());
    assert_eq!(log(k.state(&state(4, "A", "expanding", true))), ["A key"]);
    k.resigned(&id("A"));
    k.state(&state(5, "A", "expanded", false));
    assert_eq!(
        log(k.state(&state(6, "A", "expanded", true))),
        ["A key"],
        "an unfocused frame ends the stale ones too"
    );
}

#[test]
fn focus_is_the_protocol_s() {
    let mut k = Keyboard::default();
    k.state(&state(1, "A", "expanded", true));
    assert_eq!(
        k.resigned(&id("A")),
        [KeyAction::Send(HostEvent::Focus(false))]
    );
}
