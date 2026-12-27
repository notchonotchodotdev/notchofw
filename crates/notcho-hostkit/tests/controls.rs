//! The controlled inputs (spec §10.3, §10.5): `NotchoHostKit`'s `ControlsTests`, the timer a
//! scheduled flush the host runs by hand.

mod common;

use std::collections::BTreeMap;

use common::tree;
use notcho_hostkit::controls::{ControlAction, ControlInput, ControlValue, THROTTLE};
use notcho_protocol::component::HandlerId;
use notcho_protocol::event::{HostEvent, UiEvent, UiValue};

/// What the controls sent, and the flushes they scheduled, run by hand: no clock.
#[derive(Default)]
struct Outlet {
    sent: Vec<HostEvent>,
    delays: Vec<f64>,
    timers: Vec<u64>,
}

impl Outlet {
    fn take(&mut self, actions: Vec<ControlAction>) {
        for action in actions {
            match action {
                ControlAction::Send(event) => self.sent.push(event),
                ControlAction::After { seconds, drag } => {
                    self.delays.push(seconds);
                    self.timers.push(drag);
                }
            }
        }
    }

    /// Runs the flushes scheduled so far, as if their time came; only the oldest `count` when
    /// given.
    fn elapse<V: ControlValue>(&mut self, input: &mut ControlInput<V>, count: Option<usize>) {
        let due: Vec<u64> = self
            .timers
            .drain(..count.unwrap_or(self.timers.len()))
            .collect();
        for drag in due {
            let actions = input.flush_due(drag);
            self.take(actions);
        }
    }
}

fn handlers(pairs: &[(&str, &str)]) -> BTreeMap<String, HandlerId> {
    pairs
        .iter()
        .map(|(name, id)| {
            (
                (*name).to_string(),
                serde_json::from_str(&format!("\"{id}\"")).unwrap(),
            )
        })
        .collect()
}

fn ui(revision: u64, handler: &str, value: UiValue) -> HostEvent {
    HostEvent::UiEvent(UiEvent {
        revision,
        handler: serde_json::from_str(&format!("\"{handler}\"")).unwrap(),
        value,
    })
}

fn toggle_handlers() -> BTreeMap<String, HandlerId> {
    handlers(&[("onChange", "1.1")])
}

fn slider_handlers() -> BTreeMap<String, HandlerId> {
    handlers(&[("onChange", "1.2"), ("onCommit", "1.3")])
}

fn field_handlers() -> BTreeMap<String, HandlerId> {
    handlers(&[("onChange", "1.4"), ("onSubmit", "1.5")])
}

#[test]
fn the_plugins_value_is_drawn_until_the_user_acts() {
    let mut toggle = ControlInput::new(false, 1, toggle_handlers());
    toggle.drawn(true, 2, toggle_handlers());
    assert!(*toggle.value());
    // With no event sent, even the same revision is drawn.
    toggle.drawn(false, 2, toggle_handlers());
    assert!(!*toggle.value());
}

#[test]
fn the_toggles_optimistic_flip_reconciles_with_the_next_render() {
    let mut out = Outlet::default();
    let mut toggle = ControlInput::new(false, 4, toggle_handlers());
    out.take(toggle.change(true));
    assert!(*toggle.value(), "flipped before the plugin answers");
    assert_eq!(out.sent, [ui(4, "1.1", UiValue::Bool(true))]);
    toggle.drawn(false, 4, toggle_handlers());
    assert!(
        *toggle.value(),
        "the tree the event came from is older than the flip"
    );
    toggle.drawn(false, 5, toggle_handlers());
    assert!(
        !*toggle.value(),
        "the plugin refused: its newer render wins"
    );
}

#[test]
fn a_control_without_its_handler_sends_nothing_and_keeps_drawing_the_plugin() {
    let mut out = Outlet::default();
    let mut toggle = ControlInput::new(false, 1, BTreeMap::new());
    out.take(toggle.change(true));
    assert!(out.sent.is_empty());
    toggle.drawn(false, 1, BTreeMap::new());
    assert!(
        !*toggle.value(),
        "no event went out, so the plugin's value stays the truth"
    );
}

#[test]
fn events_use_the_handlers_and_revision_of_the_latest_tree() {
    let mut out = Outlet::default();
    let mut toggle = ControlInput::new(false, 1, BTreeMap::new());
    toggle.drawn(false, 7, handlers(&[("onChange", "2.9")]));
    out.take(toggle.change(true));
    assert_eq!(out.sent, [ui(7, "2.9", UiValue::Bool(true))]);
}

#[test]
fn a_late_echo_while_dragging_is_ignored() {
    let mut out = Outlet::default();
    let mut slider = ControlInput::new(0.0, 1, slider_handlers());
    out.take(slider.drag(0.5));
    slider.drawn(0.2, 9, slider_handlers());
    assert_eq!(
        *slider.value(),
        0.5,
        "the user owns the value while dragging"
    );
    out.take(slider.commit());
    slider.drawn(0.2, 9, slider_handlers());
    assert_eq!(*slider.value(), 0.5, "not newer than the commit's tree");
    slider.drawn(0.7, 10, slider_handlers());
    assert_eq!(*slider.value(), 0.7);
}

#[test]
fn drags_are_throttled_on_the_trailing_edge() {
    let mut out = Outlet::default();
    let mut slider = ControlInput::new(0.0, 2, slider_handlers());
    for v in [0.1, 0.2, 0.3] {
        out.take(slider.drag(v));
    }
    assert!(out.sent.is_empty(), "nothing before the interval ends");
    assert_eq!(out.delays, [THROTTLE]);
    assert_eq!(THROTTLE, 1.0 / 30.0);
    out.elapse(&mut slider, None);
    assert_eq!(out.sent, [ui(2, "1.2", UiValue::Number(0.3))]);
    out.take(slider.drag(0.4));
    assert_eq!(
        out.delays.len(),
        2,
        "the next move schedules the next flush"
    );
    out.elapse(&mut slider, None);
    assert_eq!(out.sent.last(), Some(&ui(2, "1.2", UiValue::Number(0.4))));
}

#[test]
fn on_commit_always_fires_after_the_pending_change() {
    let mut out = Outlet::default();
    let mut slider = ControlInput::new(0.0, 3, slider_handlers());
    out.take(slider.drag(0.6));
    out.take(slider.commit());
    assert_eq!(
        out.sent,
        [
            ui(3, "1.2", UiValue::Number(0.6)),
            ui(3, "1.3", UiValue::Number(0.6))
        ]
    );
    out.elapse(&mut slider, None);
    assert_eq!(out.sent.len(), 2, "the flush already went out");
    out.take(slider.commit());
    assert_eq!(
        out.sent.len(),
        3,
        "a release without a move sends no change"
    );
    assert_eq!(out.sent.last(), Some(&ui(3, "1.3", UiValue::Number(0.6))));
}

#[test]
fn a_stale_flush_from_an_earlier_drag_sends_nothing() {
    let mut out = Outlet::default();
    let mut slider = ControlInput::new(0.0, 3, slider_handlers());
    out.take(slider.drag(0.1));
    out.take(slider.commit());
    out.take(slider.drag(0.2));
    out.elapse(&mut slider, Some(1));
    assert_eq!(
        out.sent.len(),
        2,
        "the first drag's flush comes too early for the second"
    );
    out.elapse(&mut slider, None);
    assert_eq!(
        out.sent,
        [
            ui(3, "1.2", UiValue::Number(0.1)),
            ui(3, "1.3", UiValue::Number(0.1)),
            ui(3, "1.2", UiValue::Number(0.2))
        ]
    );
}

#[test]
fn on_commit_fires_without_an_on_change_handler() {
    let mut out = Outlet::default();
    let mut slider = ControlInput::new(0.0, 1, handlers(&[("onCommit", "1.3")]));
    out.take(slider.drag(0.4));
    out.elapse(&mut slider, None);
    out.take(slider.commit());
    assert_eq!(out.sent, [ui(1, "1.3", UiValue::Number(0.4))]);
}

#[test]
fn ime_composition_sends_one_change_at_its_end() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new(String::new(), 1, field_handlers());
    field.compose("に".into());
    field.compose("にほ".into());
    field.drawn("x".into(), 2, field_handlers());
    out.take(field.submit());
    assert!(
        out.sent.is_empty(),
        "nothing while composing, Return included"
    );
    assert_eq!(field.value(), "にほ", "the plugin's value waits");
    out.take(field.change("日本".into()));
    out.take(field.submit());
    assert_eq!(
        out.sent,
        [
            ui(2, "1.4", UiValue::Text("日本".into())),
            ui(2, "1.5", UiValue::Text("日本".into()))
        ]
    );
}

#[test]
fn a_cancelled_composition_shows_the_text_again_and_lets_the_plugin_draw() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new("a".to_owned(), 1, field_handlers());
    field.compose("aに".into());
    field.uncompose("a".into());
    assert_eq!(field.value(), "a");
    out.take(field.submit());
    field.drawn("b".into(), 2, field_handlers());
    assert_eq!(field.value(), "b", "nothing holds it");
    assert_eq!(out.sent, [ui(1, "1.5", UiValue::Text("a".into()))]);
}

#[test]
fn typing_sends_each_change() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new(String::new(), 1, field_handlers());
    out.take(field.change("a".into()));
    out.take(field.change("ab".into()));
    assert_eq!(
        out.sent,
        [
            ui(1, "1.4", UiValue::Text("a".into())),
            ui(1, "1.4", UiValue::Text("ab".into()))
        ]
    );
}

#[test]
fn a_slider_moved_by_keyboard_or_a_screen_reader_sends_change_and_commit_and_is_not_held() {
    let mut out = Outlet::default();
    let mut slider = ControlInput::new(0.2, 3, slider_handlers());
    out.take(slider.slide(0.3));
    assert_eq!(
        out.sent,
        [
            ui(3, "1.2", UiValue::Number(0.3)),
            ui(3, "1.3", UiValue::Number(0.3))
        ]
    );
    assert!(out.delays.is_empty(), "not throttled");
    slider.drawn(0.4, 4, slider_handlers());
    assert_eq!(
        *slider.value(),
        0.4,
        "not held: the plugin's newer value is drawn"
    );
}

#[test]
fn a_slider_dragged_between_editing_events_is_held_then_committed() {
    let mut out = Outlet::default();
    let mut slider = ControlInput::new(0.2, 3, slider_handlers());
    out.take(slider.editing(true));
    out.take(slider.slide(0.3));
    slider.drawn(0.9, 4, slider_handlers());
    assert_eq!(*slider.value(), 0.3, "held while dragged");
    assert!(out.sent.is_empty(), "throttled");
    out.take(slider.editing(false));
    assert_eq!(
        out.sent,
        [
            ui(4, "1.2", UiValue::Number(0.3)),
            ui(4, "1.3", UiValue::Number(0.3))
        ]
    );
    out.take(slider.slide(0.5));
    assert_eq!(out.sent.len(), 4, "a key press after the drag is not held");
}

#[test]
fn a_press_sends_its_handler_with_no_value_while_it_is_enabled() {
    let node = tree(
        r#"{"type":"Stack","props":{},"children":[
            {"type":"Button","props":{"label":"Go"},"handlers":{"onPress":"1.1"}},
            {"type":"Pressable","props":{"disabled":true},"handlers":{"onPress":"1.2"},"children":[]},
            {"type":"Menu","props":{"label":"M"},"children":[
                {"type":"MenuItem","props":{"label":"A"},"handlers":{"onSelect":"1.3"}},
                {"type":"MenuItem","props":{"label":"B","disabled":true},"handlers":{"onSelect":"1.4"}}]},
            {"type":"Button","props":{"label":"Off"}}]}"#,
    );
    let presses: Vec<_> = node.children.iter().map(|c| c.press(5)).collect();
    assert_eq!(
        presses,
        [Some(ui(5, "1.1", UiValue::None)), None, None, None]
    );
    let items = &node.children[2].children;
    assert_eq!(
        items.iter().map(|i| i.press(6)).collect::<Vec<_>>(),
        [Some(ui(6, "1.3", UiValue::None)), None]
    );
}

#[test]
fn a_late_echo_of_an_earlier_keystroke_keeps_the_text_typed_since() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new(String::new(), 1, field_handlers());
    for text in ["h", "he", "hel"] {
        out.take(field.change(text.into()));
    }
    field.drawn("h".into(), 2, field_handlers());
    assert_eq!(
        field.value(),
        "hel",
        "the answer to h is older than he and hel"
    );
    field.drawn("he".into(), 3, field_handlers());
    assert_eq!(field.value(), "hel");
    field.drawn("hel".into(), 4, field_handlers());
    assert_eq!(field.value(), "hel", "caught up");
    field.drawn("x".into(), 5, field_handlers());
    assert_eq!(field.value(), "x", "nothing unanswered: the plugin's value");
}

/// A field sent `v0` to `v64` and drawn none of them back yet.
fn typed_65_unanswered(out: &mut Outlet) -> ControlInput<String> {
    let mut field = ControlInput::new(String::new(), 1, field_handlers());
    for i in 0..=64 {
        out.take(field.change(format!("v{i}")));
    }
    field
}

#[test]
fn only_the_newest_64_unanswered_values_are_kept() {
    let mut out = Outlet::default();
    let mut field = typed_65_unanswered(&mut out);
    field.drawn("v0".into(), 2, field_handlers());
    assert_eq!(
        field.value(),
        "v0",
        "the oldest went: taken as the plugin's"
    );
    let mut field = typed_65_unanswered(&mut out);
    field.drawn("v1".into(), 2, field_handlers());
    assert_eq!(field.value(), "v64", "still kept: a late answer");
}

#[test]
fn a_value_the_plugin_changed_is_taken() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new(String::new(), 1, field_handlers());
    out.take(field.change("h".into()));
    out.take(field.change("hi".into()));
    field.drawn("H".into(), 2, field_handlers());
    assert_eq!(field.value(), "H", "uppercased: not an echo");
    field.drawn("HI".into(), 3, field_handlers());
    assert_eq!(field.value(), "HI");
}

#[test]
fn submit_clearing_the_field_is_taken() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new(String::new(), 1, field_handlers());
    out.take(field.change("h".into()));
    out.take(field.change("hi".into()));
    out.take(field.submit());
    field.drawn("h".into(), 2, field_handlers());
    assert_eq!(
        field.value(),
        "hi",
        "the submit's own value adds no older one"
    );
    field.drawn(String::new(), 3, field_handlers());
    assert_eq!(field.value(), "", "cleared on submit");
}

#[test]
fn the_same_value_typed_twice_waits_for_its_own_answer() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new(String::new(), 1, field_handlers());
    for text in ["a", "ab", "a"] {
        out.take(field.change(text.into()));
    }
    field.drawn("a".into(), 2, field_handlers());
    assert_eq!(field.value(), "a");
    field.drawn("ab".into(), 3, field_handlers());
    assert_eq!(
        field.value(),
        "a",
        "the answer to ab is older than the second a"
    );
    field.drawn("a".into(), 4, field_handlers());
    field.drawn("b".into(), 5, field_handlers());
    assert_eq!(field.value(), "b", "all answered");
}

#[test]
fn a_late_echo_after_a_composition_keeps_its_result() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new(String::new(), 1, field_handlers());
    out.take(field.change("a".into()));
    field.compose("aに".into());
    field.drawn("a".into(), 2, field_handlers());
    assert_eq!(field.value(), "aに", "held while composing");
    out.take(field.change("a日".into()));
    field.drawn("a".into(), 3, field_handlers());
    assert_eq!(
        field.value(),
        "a日",
        "the answer to a is older than the result"
    );
}

#[test]
fn a_quick_second_flip_outlives_the_answer_to_the_first() {
    let mut out = Outlet::default();
    let mut toggle = ControlInput::new(false, 1, toggle_handlers());
    out.take(toggle.change(true));
    out.take(toggle.change(false));
    toggle.drawn(true, 2, toggle_handlers());
    assert!(!*toggle.value());
    toggle.drawn(false, 3, toggle_handlers());
    toggle.drawn(true, 4, toggle_handlers());
    assert!(*toggle.value(), "answered: the plugin's flip is drawn");
}

#[test]
fn a_slider_keeps_its_last_value_over_an_earlier_answer() {
    let mut out = Outlet::default();
    let mut slider = ControlInput::new(0.0, 1, slider_handlers());
    out.take(slider.slide(0.3));
    out.take(slider.slide(0.4));
    slider.drawn(0.3, 2, slider_handlers());
    assert_eq!(*slider.value(), 0.4, "the answer to 0.3 is older");
    slider.drawn(0.4, 3, slider_handlers());
    out.take(slider.slide(0.5));
    slider.drawn(0.4, 4, slider_handlers());
    assert_eq!(
        *slider.value(),
        0.4,
        "0.4 was answered (its commit adds no second one): the plugin refused 0.5"
    );
}

#[test]
fn the_answer_to_the_latest_value_sent_is_drawn_over_a_change_never_sent() {
    let mut out = Outlet::default();
    let mut field = ControlInput::new(String::new(), 1, handlers(&[("onSubmit", "1.5")]));
    out.take(field.change("x".into()));
    out.take(field.submit());
    out.take(field.change("xy".into()));
    field.drawn("x".into(), 2, handlers(&[("onSubmit", "1.5")]));
    assert_eq!(
        field.value(),
        "x",
        "no onChange: the plugin's value stays the truth"
    );
}
