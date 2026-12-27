//! When a display's panel holds the keyboard (spec §8.3, §15.2): `NotchoHostKit`'s `Keyboard`
//! and `KeyFocus`. The core says when the panel is focused in its state frames; the host takes
//! the keyboard then, gives it back on collapse, and reports the system taking it as focus lost,
//! which is how a Wayland host sees a click outside every surface (ADR 0026).

use notcho_hostkit::keyboard::{KeyAction, Keyboard};
use notcho_protocol::event::{HostEvent, Key, KeyEvent, Modifiers};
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

fn key(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        modifiers: Modifiers::default(),
    }
}

/// Keys of the key panel go to the core (spec §19): Escape collapses, Return and the arrows act;
/// Tab stays in the panel to move focus.
#[test]
fn keys_of_the_key_panel_go_to_the_core_but_tab() {
    let mut keyboard = Keyboard::default();
    assert_eq!(
        keyboard.pressed(&id("D"), key(Key::Escape)),
        None,
        "no panel is key"
    );
    keyboard.state(&state(1, "D", "expanded", true));
    for k in [Key::Escape, Key::Return, Key::Left, Key::Right] {
        assert_eq!(
            keyboard.pressed(&id("D"), key(k)),
            Some(HostEvent::Key(key(k)))
        );
    }
    assert_eq!(keyboard.pressed(&id("D"), key(Key::Tab)), None);
    assert_eq!(keyboard.pressed(&id("E"), key(Key::Escape)), None);
}

/// While a text field edits, its keys are its own, Escape aside.
#[test]
fn a_text_field_keeps_its_keys_but_escape() {
    let mut keyboard = Keyboard::default();
    keyboard.state(&state(1, "D", "expanded", true));
    assert!(
        keyboard.text_field(&id("D"), true).is_empty(),
        "already key"
    );
    assert_eq!(keyboard.pressed(&id("D"), key(Key::Return)), None);
    assert_eq!(keyboard.pressed(&id("D"), key(Key::Left)), None);
    assert_eq!(
        keyboard.pressed(&id("D"), key(Key::Escape)),
        Some(HostEvent::Key(key(Key::Escape)))
    );
    assert!(keyboard.text_field(&id("D"), false).is_empty());
    assert!(keyboard.pressed(&id("D"), key(Key::Return)).is_some());
}

/// A click into a text field of an unfocused panel takes the keyboard, reported as focus.
#[test]
fn a_text_field_taking_focus_makes_the_panel_key() {
    let mut keyboard = Keyboard::default();
    keyboard.state(&state(1, "D", "expanded", false));
    assert_eq!(
        log(keyboard.text_field(&id("D"), true)),
        ["D key", r#"{"type":"focus","value":true}"#]
    );
    assert_eq!(
        keyboard.pressed(&id("D"), key(Key::Return)),
        None,
        "editing"
    );
    // Collapsing gives the keyboard back and ends the editing.
    assert_eq!(
        log(keyboard.state(&state(2, "D", "collapsing", false))),
        ["D resigns"]
    );
    keyboard.state(&state(3, "D", "expanded", true));
    assert!(keyboard.pressed(&id("D"), key(Key::Return)).is_some());
    // So does the system taking the keyboard.
    keyboard.text_field(&id("D"), true);
    keyboard.resigned(&id("D"));
    keyboard.state(&state(4, "D", "collapsing", false));
    keyboard.state(&state(5, "D", "expanded", true));
    assert!(keyboard.pressed(&id("D"), key(Key::Return)).is_some());
}

/// A click inside a hover-opened panel takes the keyboard, reported as focus, so Escape then
/// reaches the core (NOT-525: on Wayland the compositor focuses a layer surface only on request).
#[test]
fn a_click_inside_the_open_panel_takes_the_keyboard() {
    let mut keyboard = Keyboard::default();
    keyboard.state(&state(1, "D", "expanded", false));
    assert_eq!(keyboard.pressed(&id("D"), key(Key::Escape)), None);
    assert_eq!(
        log(keyboard.clicked(&id("D"))),
        ["D key", r#"{"type":"focus","value":true}"#]
    );
    assert!(keyboard.clicked(&id("D")).is_empty(), "once");
    assert_eq!(
        keyboard.pressed(&id("D"), key(Key::Escape)),
        Some(HostEvent::Key(key(Key::Escape)))
    );
    assert!(
        keyboard.pressed(&id("D"), key(Key::Return)).is_some(),
        "not editing"
    );
    // The system taking it, then another click, takes it again.
    keyboard.resigned(&id("D"));
    assert_eq!(log(keyboard.clicked(&id("D"))).len(), 2, "again");
}

/// A click on the closed notch is the core's to decide: it opens the panel focused, or not.
#[test]
fn a_click_on_the_closed_notch_leaves_the_keyboard_to_the_core() {
    let mut keyboard = Keyboard::default();
    assert!(keyboard.clicked(&id("D")).is_empty(), "no frame yet");
    for (seq, s) in [(1, "idle"), (2, "peek"), (3, "collapsing"), (4, "hidden")] {
        keyboard.state(&state(seq, "D", s, false));
        assert!(keyboard.clicked(&id("D")).is_empty(), "{s}");
    }
    keyboard.state(&state(5, "D", "expanding", false));
    assert_eq!(
        log(keyboard.clicked(&id("D"))).len(),
        2,
        "expanding is open"
    );
    assert!(keyboard.clicked(&id("E")).is_empty(), "another display's");
}
