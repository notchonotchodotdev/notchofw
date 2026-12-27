//! The expanded slot's controls taking input where the host draws them (spec §10.3, §10.5, §19):
//! what the pointer is on, presses, hover and keyboard focus, a slider under the pointer, and the
//! values the user holds.

mod common;

use common::{Fake, arranged, tree};
use notcho_hostkit::arrange::Arranged;
use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::interact::{
    CARET_WIDTH, Caret, Controls, FOCUS_RING, HOVERED, Highlight, InputAction, PRESSED, Path,
    Request, caret_blink, control_at, controls, located, slider_value,
};
use notcho_hostkit::look::NotchColor;
use notcho_hostkit::paint::{Op, Scroll};
use notcho_hostkit::palette;
use notcho_hostkit::render::{Identity, RenderNode};
use notcho_hostkit::text_edit::Edit;
use notcho_protocol::component::{Component, SliderProps};
use notcho_protocol::event::{HostEvent, Key, KeyEvent, Modifiers, UiEvent, UiValue};

fn key(name: &str) -> Identity {
    Identity::Key(name.into())
}

fn at(n: usize) -> Identity {
    Identity::Position(n)
}

/// The middle of where the node at `path` went.
fn middle(node: &RenderNode, a: &Arranged, path: &[Identity]) -> Point {
    let f = located(node, a, path).unwrap().1.frame;
    Point::new(f.x + f.width / 2.0, f.y + f.height / 2.0)
}

fn ui(revision: u64, handler: &str, value: UiValue) -> InputAction {
    InputAction::Send(HostEvent::UiEvent(UiEvent {
        revision,
        handler: serde_json::from_str(&format!("\"{handler}\"")).unwrap(),
        value,
    }))
}

fn pressed(k: Key, shift: bool) -> KeyEvent {
    KeyEvent {
        key: k,
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
    }
}

/// A slot's tree, drawn once by plugin `p` at revision 4, and where it went.
struct Slot {
    tree: RenderNode,
    arranged: Arranged,
    controls: Controls,
}

impl Slot {
    fn new(json: &str) -> Self {
        let tree = tree(json);
        let arranged = arranged(&tree);
        let mut controls = Controls::default();
        assert!(controls.drawn("p", 0, 4, &tree).is_empty());
        Self {
            tree,
            arranged,
            controls,
        }
    }

    fn point(&self, path: &[Identity]) -> Point {
        middle(&self.tree, &self.arranged, path)
    }

    fn click(&mut self, path: &[Identity]) -> Vec<InputAction> {
        let p = self.point(path);
        let mut actions = self.controls.down(&self.tree, &self.arranged, p, false);
        actions.extend(self.controls.up(&self.tree, &self.arranged, p));
        actions
    }

    fn shown(&self, path: &[Identity]) -> RenderNode {
        let shown = self.controls.shown(&self.tree);
        let mut node = &shown;
        for id in path {
            node = node.children.iter().find(|c| c.id == *id).unwrap();
        }
        node.clone()
    }

    fn key(&mut self, k: Key) -> Option<Vec<InputAction>> {
        self.controls.key(&self.tree, pressed(k, false))
    }
}

const BUTTONS: &str = r#"{"type":"Stack","props":{},"children":[
    {"type":"Pressable","key":"row","props":{},"handlers":{"onPress":"1"},"children":[
        {"type":"Text","props":{"value":"Row title"}},
        {"type":"Button","key":"go","props":{"label":"Go"},"handlers":{"onPress":"2"}}]},
    {"type":"Button","key":"off","props":{"label":"Off"}},
    {"type":"Stack","props":{"accessibilityHidden":true},"children":[
        {"type":"Button","key":"hid","props":{"label":"Hidden"},"handlers":{"onPress":"3"}}]}]}"#;

#[test]
fn the_innermost_control_takes_the_point() {
    let s = Slot::new(BUTTONS);
    let go = [key("row"), key("go")];
    assert_eq!(
        control_at(&s.tree, &s.arranged, s.point(&go)),
        Some(go.to_vec())
    );
    assert_eq!(
        control_at(&s.tree, &s.arranged, s.point(&[key("row"), at(0)])),
        Some(vec![key("row")]),
        "the Pressable's text is the Pressable"
    );
    assert_eq!(
        control_at(&s.tree, &s.arranged, s.point(&[key("off")])),
        Some(vec![key("off")]),
        "found even when it takes no input"
    );
    assert_eq!(
        control_at(&s.tree, &s.arranged, Point::new(299.0, 99.0)),
        None
    );
    assert_eq!(
        control_at(&s.tree, &s.arranged, s.point(&[at(2), key("hid")])),
        None,
        "a hidden subtree takes nothing"
    );
}

#[test]
fn boxes_are_half_open_and_the_last_drawn_is_on_top() {
    let s = Slot::new(
        r#"{"type":"Overlay","props":{},"children":[
            {"type":"Button","key":"under","props":{"label":"Under"},"handlers":{"onPress":"1"}},
            {"type":"Button","key":"over","props":{"label":"Over"},"handlers":{"onPress":"2"}}]}"#,
    );
    let frame = located(&s.tree, &s.arranged, &[key("over")])
        .unwrap()
        .1
        .frame;
    let inside = Point::new(frame.x, frame.y);
    assert_eq!(
        control_at(&s.tree, &s.arranged, inside),
        Some(vec![key("over")])
    );
    let past = Point::new(frame.max_x(), frame.y);
    assert_ne!(
        control_at(&s.tree, &s.arranged, past),
        Some(vec![key("over")])
    );
    let before = Point::new(frame.x - 0.5, frame.y);
    assert_ne!(
        control_at(&s.tree, &s.arranged, before),
        Some(vec![key("over")])
    );
    assert_eq!(
        control_at(&s.tree, &s.arranged, Point::new(-1.0, frame.y)),
        None
    );
    let below = Point::new(frame.x, frame.max_y());
    assert_ne!(
        control_at(&s.tree, &s.arranged, below),
        Some(vec![key("over")])
    );
}

#[test]
fn a_menus_items_are_in_its_popup() {
    let mut s = Slot::new(
        r#"{"type":"Menu","props":{"label":"More"},"children":[
            {"type":"MenuItem","key":"a","props":{"label":"A"},"handlers":{"onSelect":"1"}}]}"#,
    );
    let p = s.point(&[]);
    assert_eq!(control_at(&s.tree, &s.arranged, p), Some(vec![]));
    assert_eq!(s.click(&[]), [InputAction::Menu(vec![])]);
}

#[test]
fn a_path_finds_its_node_and_where_it_went() {
    let s = Slot::new(BUTTONS);
    let (node, a) = located(&s.tree, &s.arranged, &[key("row"), key("go")]).unwrap();
    assert!(matches!(node.component, Component::Button(_)));
    assert_eq!(a, &s.arranged.children[0].children[1]);
    assert!(located(&s.tree, &s.arranged, &[key("nope")]).is_none());
    assert_eq!(located(&s.tree, &s.arranged, &[]).unwrap().0, &s.tree);
}

fn slider(min: f64, max: f64, step: Option<f64>) -> SliderProps {
    let step = step.map_or(String::new(), |s| format!(r#","step":{s}"#));
    serde_json::from_str(&format!(r#"{{"value":0,"min":{min},"max":{max}{step}}}"#)).unwrap()
}

/// The track runs between the knob's centres (16 pt knob): in a 116 pt box from 8 to 108.
#[test]
fn a_slider_takes_the_value_under_the_pointer() {
    let r = Rect::new(0.0, 0.0, 116.0, 20.0);
    let s = slider(0.0, 10.0, None);
    assert_eq!(slider_value(&s, r, 8.0, false), 0.0);
    assert_eq!(slider_value(&s, r, 58.0, false), 5.0);
    assert_eq!(slider_value(&s, r, 108.0, false), 10.0);
    assert_eq!(
        slider_value(&s, r, -40.0, false),
        0.0,
        "held within the range"
    );
    assert_eq!(slider_value(&s, r, 400.0, false), 10.0);
    assert_eq!(
        slider_value(&s, r, 28.0, true),
        8.0,
        "mirrored right to left"
    );
    let moved = Rect::new(100.0, 0.0, 116.0, 20.0);
    assert_eq!(
        slider_value(&s, moved, 158.0, false),
        5.0,
        "from its own left"
    );
}

#[test]
fn a_sliders_value_snaps_to_its_step_from_its_minimum() {
    let r = Rect::new(0.0, 0.0, 116.0, 20.0);
    let s = slider(1.0, 11.0, Some(4.0));
    assert_eq!(
        slider_value(&s, r, 8.0 + 10.0 * 2.9, false),
        1.0 + 4.0 * 1.0
    );
    assert_eq!(
        slider_value(&s, r, 108.0, false),
        11.0,
        "a step past the end is held"
    );
    assert_eq!(
        slider_value(&s, r, 58.0, false),
        5.0,
        "6 is nearer 5 than 9"
    );
    let offset = slider(2.0, 10.0, None);
    assert_eq!(
        slider_value(&offset, r, 58.0, false),
        6.0,
        "from its minimum"
    );
    let zero = slider(0.0, 10.0, Some(0.0));
    assert_eq!(
        slider_value(&zero, r, 33.0, false),
        2.5,
        "a step of 0 is none"
    );
}

#[test]
fn a_slider_with_no_room_is_at_its_minimum() {
    let s = slider(2.0, 10.0, None);
    assert_eq!(
        slider_value(&s, Rect::new(0.0, 0.0, 16.0, 20.0), 8.0, false),
        2.0
    );
    assert_eq!(
        slider_value(&s, Rect::new(0.0, 0.0, 10.0, 20.0), 8.0, false),
        2.0
    );
}

#[test]
fn a_click_presses_the_control_it_began_and_ended_on() {
    let mut s = Slot::new(BUTTONS);
    assert_eq!(
        s.click(&[key("row"), key("go")]),
        [ui(4, "2", UiValue::None)]
    );
    assert_eq!(
        s.click(&[key("row"), at(0)]),
        [ui(4, "1", UiValue::None)],
        "a click anywhere in a Pressable presses it"
    );
    let go = s.point(&[key("row"), key("go")]);
    s.controls.down(&s.tree, &s.arranged, go, false);
    assert!(
        s.controls
            .up(&s.tree, &s.arranged, s.point(&[key("off")]))
            .is_empty(),
        "dragged off before letting go"
    );
    assert!(
        s.controls.up(&s.tree, &s.arranged, go).is_empty(),
        "an up with no down"
    );
    assert!(
        s.click(&[key("off")]).is_empty(),
        "a control that takes no input"
    );
}

#[test]
fn a_press_is_sent_with_the_revision_drawn_last() {
    let mut s = Slot::new(BUTTONS);
    s.controls.drawn("p", 0, 9, &s.tree);
    assert_eq!(
        s.click(&[key("row"), key("go")]),
        [ui(9, "2", UiValue::None)]
    );
}

#[test]
fn a_pressable_is_highlighted_while_hovered_and_pressed() {
    let mut s = Slot::new(BUTTONS);
    let row = [key("row")];
    let on = s.point(&[key("row"), at(0)]);
    assert_eq!(s.shown(&row).style.opacity, 1.0);
    s.controls.moved(&s.tree, &s.arranged, Some(on), false);
    assert_eq!(s.shown(&row).style.opacity, HOVERED);
    s.controls.down(&s.tree, &s.arranged, on, false);
    assert_eq!(s.shown(&row).style.opacity, PRESSED);
    let off = s.point(&[key("off")]);
    s.controls.moved(&s.tree, &s.arranged, Some(off), false);
    assert_eq!(
        s.shown(&row).style.opacity,
        1.0,
        "pressed, but the pointer left it"
    );
    s.controls.moved(&s.tree, &s.arranged, None, false);
    assert_eq!(s.shown(&row).style.opacity, 1.0);
    let go = s.point(&[key("row"), key("go")]);
    s.controls.moved(&s.tree, &s.arranged, Some(go), false);
    assert_eq!(
        s.shown(&row).style.opacity,
        1.0,
        "its button is hovered, not it"
    );
}

#[test]
fn a_disabled_pressable_has_no_highlight_and_sends_nothing() {
    let mut s = Slot::new(
        r#"{"type":"Pressable","props":{"disabled":true},"handlers":{"onPress":"1"},"children":[
            {"type":"Text","props":{"value":"Off"}}]}"#,
    );
    let p = s.point(&[]);
    s.controls.moved(&s.tree, &s.arranged, Some(p), false);
    assert_eq!(s.shown(&[]).style.opacity, 1.0);
    assert!(s.click(&[]).is_empty());
}

const TOGGLE: &str =
    r#"{"type":"Toggle","props":{"value":false,"label":"Wifi"},"handlers":{"onChange":"t"}}"#;

fn toggle_value(node: &RenderNode) -> bool {
    match &node.component {
        Component::Toggle(t) => t.value,
        _ => panic!("not a toggle"),
    }
}

#[test]
fn a_toggle_flips_and_holds_until_the_plugin_draws_after_it() {
    let mut s = Slot::new(TOGGLE);
    assert_eq!(s.click(&[]), [ui(4, "t", UiValue::Bool(true))]);
    assert!(toggle_value(&s.shown(&[])), "shown at once");
    s.controls.drawn("p", 0, 4, &s.tree);
    assert!(
        toggle_value(&s.shown(&[])),
        "the tree the event came from is stale"
    );
    s.controls.drawn("p", 0, 5, &s.tree);
    assert!(
        !toggle_value(&s.shown(&[])),
        "a newer tree is the plugin's answer"
    );
}

const SLIDER: &str = r#"{"type":"Slider","props":{"value":0,"min":0,"max":100},"handlers":{"onChange":"c","onCommit":"k"}}"#;

fn slider_shown(node: &RenderNode) -> f64 {
    match &node.component {
        Component::Slider(s) => s.value,
        _ => panic!("not a slider"),
    }
}

#[test]
fn a_slider_jumps_to_the_press_follows_the_drag_and_commits_on_release() {
    let mut s = Slot::new(SLIDER);
    let frame = s.arranged.content;
    let y = frame.y + frame.height / 2.0;
    let x = |share: f64| frame.x + 8.0 + share * (frame.width - 16.0);
    let down = s
        .controls
        .down(&s.tree, &s.arranged, Point::new(x(0.5), y), false);
    let path: Path = vec![];
    assert_eq!(
        down,
        [InputAction::After {
            seconds: notcho_hostkit::controls::THROTTLE,
            path: path.clone(),
            drag: 0
        }]
    );
    assert_eq!(slider_shown(&s.shown(&[])), 50.0);
    assert!(
        s.controls
            .moved(&s.tree, &s.arranged, Some(Point::new(x(0.25), y)), false)
            .is_empty(),
        "a flush is already waiting"
    );
    assert_eq!(slider_shown(&s.shown(&[])), 25.0);
    s.controls.drawn("p", 0, 4, &s.tree);
    assert_eq!(
        slider_shown(&s.shown(&[])),
        25.0,
        "held while it is dragged"
    );
    assert_eq!(
        s.controls.flush_due(&path, 0),
        [ui(4, "c", UiValue::Number(25.0))]
    );
    s.controls
        .moved(&s.tree, &s.arranged, Some(Point::new(x(1.0), y)), false);
    assert_eq!(
        s.controls
            .up(&s.tree, &s.arranged, Point::new(900.0, 900.0)),
        [
            ui(4, "c", UiValue::Number(100.0)),
            ui(4, "k", UiValue::Number(100.0))
        ],
        "released anywhere"
    );
    assert!(s.controls.flush_due(&path, 1).is_empty(), "nothing left");
    assert!(
        s.controls
            .moved(&s.tree, &s.arranged, Some(Point::new(x(0.0), y)), false)
            .is_empty(),
        "no drag once released"
    );
    assert!(
        s.controls.flush_due(&[key("x")], 0).is_empty(),
        "no such slider"
    );
    s.controls.drawn("p", 0, 5, &s.tree);
    assert_eq!(
        slider_shown(&s.shown(&[])),
        0.0,
        "the plugin's value once it drew again"
    );
}

const FIELDS: &str = r#"{"type":"Stack","props":{},"children":[
    {"type":"TextField","key":"a","props":{"value":"Ad"},"handlers":{"onChange":"c","onSubmit":"s"}},
    {"type":"TextField","key":"b","props":{"value":""},"handlers":{"onChange":"d"}},
    {"type":"Button","key":"go","props":{"label":"Go"},"handlers":{"onPress":"g"}}]}"#;

fn text(node: &RenderNode) -> String {
    match &node.component {
        Component::TextField(f) => f.value.clone(),
        _ => panic!("not a field"),
    }
}

#[test]
fn a_click_in_a_text_field_takes_the_keyboard_and_a_click_elsewhere_lets_it_go() {
    let mut s = Slot::new(FIELDS);
    assert_eq!(s.click(&[key("a")]), [InputAction::TextField(true)]);
    assert_eq!(s.controls.focused(), Some(&vec![key("a")]));
    assert!(
        s.click(&[key("b")]).is_empty(),
        "from field to field it keeps it"
    );
    assert_eq!(
        s.click(&[key("go")]),
        [InputAction::TextField(false), ui(4, "g", UiValue::None)]
    );
    s.click(&[key("a")]);
    let nowhere = Point::new(299.0, 99.0);
    assert_eq!(
        s.controls.down(&s.tree, &s.arranged, nowhere, false),
        [InputAction::TextField(false)]
    );
    assert_eq!(s.controls.focused(), None);
}

#[test]
fn typing_edits_the_focused_field_and_return_submits_it() {
    let mut s = Slot::new(FIELDS);
    assert_eq!(s.key(Key::Character('a')), None, "no field has the focus");
    s.click(&[key("a")]);
    assert_eq!(
        s.key(Key::Character('a')),
        Some(vec![ui(4, "c", UiValue::Text("Ada".into()))])
    );
    assert_eq!(text(&s.shown(&[key("a")])), "Ada");
    s.controls.drawn("p", 0, 4, &s.tree);
    assert_eq!(
        text(&s.shown(&[key("a")])),
        "Ada",
        "the tree the change came from is stale"
    );
    assert_eq!(
        s.key(Key::Character(' ')),
        Some(vec![ui(4, "c", UiValue::Text("Ada ".into()))]),
        "Space types in a field"
    );
    assert_eq!(
        s.controls.edit(Edit::Backspace),
        Some(vec![ui(4, "c", UiValue::Text("Ada".into()))])
    );
    assert_eq!(
        s.key(Key::Return),
        Some(vec![ui(4, "s", UiValue::Text("Ada".into()))])
    );
    assert_eq!(s.key(Key::Escape), None, "Escape is the core's");
}

#[test]
fn backspace_in_an_empty_field_does_nothing_and_outside_one_is_left_to_the_panel() {
    let mut s = Slot::new(FIELDS);
    assert_eq!(s.controls.edit(Edit::Backspace), None, "no focus");
    s.click(&[key("b")]);
    assert_eq!(s.controls.edit(Edit::Backspace), Some(vec![]), "empty");
    s.click(&[key("go")]);
    s.key(Key::Tab);
    s.key(Key::Tab);
    s.key(Key::Tab);
    assert_eq!(s.controls.focused(), Some(&vec![key("go")]));
    assert_eq!(
        s.controls.edit(Edit::Backspace),
        None,
        "a button has the focus"
    );
    assert!(!s.controls.editing());
}

#[test]
fn the_arrows_move_the_caret_in_the_focused_field_and_shift_selects() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    assert!(s.controls.editing());
    assert_eq!(
        s.key(Key::Left),
        Some(vec![]),
        "the field's, not the core's"
    );
    assert_eq!(
        s.key(Key::Character('x')),
        Some(vec![ui(4, "c", UiValue::Text("Axd".into()))])
    );
    assert_eq!(
        s.controls.key(&s.tree, pressed(Key::Left, true)),
        Some(vec![])
    );
    assert_eq!(s.key(Key::Right), Some(vec![]), "ends the selection");
    s.controls.key(&s.tree, pressed(Key::Left, true));
    assert_eq!(
        s.key(Key::Character('y')),
        Some(vec![ui(4, "c", UiValue::Text("Ayd".into()))]),
        "typing replaces the selection"
    );
}

#[test]
fn home_end_delete_and_select_all_edit_the_focused_field() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    assert_eq!(s.controls.edit(Edit::Home { select: false }), Some(vec![]));
    assert_eq!(
        s.controls.edit(Edit::Delete),
        Some(vec![ui(4, "c", UiValue::Text("d".into()))])
    );
    s.controls.edit(Edit::SelectAll);
    assert_eq!(
        s.key(Key::Character('z')),
        Some(vec![ui(4, "c", UiValue::Text("z".into()))])
    );
}

#[test]
fn the_plugins_new_value_puts_the_caret_at_its_end() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    s.key(Key::Left);
    s.tree = tree(&FIELDS.replace(r#""value":"Ad""#, r#""value":"Bob""#));
    s.controls.drawn("p", 0, 5, &s.tree);
    assert_eq!(
        s.key(Key::Character('x')),
        Some(vec![ui(5, "c", UiValue::Text("Bobx".into()))])
    );
}

#[test]
fn an_ime_composition_shows_in_the_field_and_sends_its_result() {
    let mut s = Slot::new(FIELDS);
    assert!(!s.controls.compose("に".into()), "no field has the focus");
    s.click(&[key("a")]);
    assert!(s.controls.compose("に".into()));
    assert_eq!(text(&s.shown(&[key("a")])), "Adに");
    s.tree = tree(&FIELDS.replace(r#""value":"Ad""#, r#""value":"Bob""#));
    s.controls.drawn("p", 0, 5, &s.tree);
    assert_eq!(
        text(&s.shown(&[key("a")])),
        "Adに",
        "the composition holds the field"
    );
    assert_eq!(
        s.controls.edit(Edit::Insert("日本".into())),
        Some(vec![ui(5, "c", UiValue::Text("Ad日本".into()))])
    );
    assert_eq!(text(&s.shown(&[key("a")])), "Ad日本");
}

#[test]
fn a_cancelled_composition_lets_the_plugin_draw_the_field_again() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    s.controls.compose("に".into());
    assert!(s.controls.compose(String::new()));
    assert_eq!(text(&s.shown(&[key("a")])), "Ad");
    s.tree = tree(&FIELDS.replace(r#""value":"Ad""#, r#""value":"Bob""#));
    s.controls.drawn("p", 0, 5, &s.tree);
    assert_eq!(text(&s.shown(&[key("a")])), "Bob");
}

#[test]
fn a_move_ends_a_composition_without_sending() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    s.controls.compose("に".into());
    assert_eq!(s.key(Key::Left), Some(vec![]));
    assert_eq!(text(&s.shown(&[key("a")])), "Ad");
}

/// Where the focused field's text starts: the fake measures 8 pt a character, 20 pt a line.
fn text_origin(s: &Slot, path: &[Identity]) -> Point {
    let content = located(&s.tree, &s.arranged, path).unwrap().1.content;
    Point::new(content.x + 6.0, content.y + (content.height - 20.0) / 2.0)
}

#[test]
fn a_click_in_the_focused_field_puts_the_caret_there() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    let origin = text_origin(&s, &[key("a")]);
    let between = Point::new(origin.x + 9.0, origin.y + 5.0);
    assert!(
        s.controls
            .place(&s.tree, &s.arranged, between, &Fake, false, false)
    );
    assert_eq!(
        s.key(Key::Character('x')),
        Some(vec![ui(4, "c", UiValue::Text("Axd".into()))])
    );
    let start = Point::new(origin.x - 3.0, origin.y);
    assert!(
        s.controls
            .place(&s.tree, &s.arranged, start, &Fake, false, true)
    );
    assert_eq!(
        s.key(Key::Character('y')),
        Some(vec![ui(4, "c", UiValue::Text("yd".into()))]),
        "Shift-click selected from the caret"
    );
}

#[test]
fn a_click_ends_a_composition() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    s.controls.compose("に".into());
    let origin = text_origin(&s, &[key("a")]);
    assert!(
        s.controls
            .place(&s.tree, &s.arranged, origin, &Fake, false, false)
    );
    assert_eq!(text(&s.shown(&[key("a")])), "Ad");
    s.tree = tree(&FIELDS.replace(r#""value":"Ad""#, r#""value":"Bob""#));
    s.controls.drawn("p", 0, 5, &s.tree);
    assert_eq!(
        text(&s.shown(&[key("a")])),
        "Bob",
        "nothing holds the field"
    );
}

#[test]
fn a_click_measures_from_the_right_in_a_right_to_left_layout() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    let content = located(&s.tree, &s.arranged, &[key("a")])
        .unwrap()
        .1
        .content;
    let right = Point::new(content.max_x() - 6.0 - 1.0, content.y + 10.0);
    assert!(
        s.controls
            .place(&s.tree, &s.arranged, right, &Fake, true, false)
    );
    assert_eq!(
        s.key(Key::Character('x')),
        Some(vec![ui(4, "c", UiValue::Text("xAd".into()))])
    );
    // The text's other end is 24 pt left of its right edge now.
    let left = Point::new(content.max_x() - 6.0 - 23.0, content.y + 10.0);
    assert!(
        s.controls
            .place(&s.tree, &s.arranged, left, &Fake, true, false)
    );
    assert_eq!(
        s.key(Key::Character('y')),
        Some(vec![ui(4, "c", UiValue::Text("xAdy".into()))])
    );
}

#[test]
fn a_click_places_no_caret_outside_the_focused_field() {
    let mut s = Slot::new(FIELDS);
    let origin = text_origin(&s, &[key("a")]);
    assert!(
        !s.controls
            .place(&s.tree, &s.arranged, origin, &Fake, false, false),
        "no focus"
    );
    s.click(&[key("b")]);
    assert!(
        !s.controls
            .place(&s.tree, &s.arranged, origin, &Fake, false, false),
        "another field's"
    );
    s.click(&[key("go")]);
    s.key(Key::Tab);
    s.key(Key::Tab);
    s.key(Key::Tab);
    assert_eq!(s.controls.focused(), Some(&vec![key("go")]));
    let go = s.point(&[key("go")]);
    assert!(
        !s.controls
            .place(&s.tree, &s.arranged, go, &Fake, false, false),
        "a button has the focus"
    );
}

#[test]
fn the_caret_and_selection_are_drawn_where_the_text_puts_them() {
    let mut s = Slot::new(FIELDS);
    assert_eq!(s.controls.caret(&s.tree, &s.arranged, &Fake, false), None);
    s.click(&[key("a")]);
    let origin = text_origin(&s, &[key("a")]);
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    assert_eq!(
        caret,
        Caret {
            rect: Rect::new(origin.x + 16.0, origin.y, CARET_WIDTH, 20.0),
            selection: None,
            text: Rect::new(origin.x, origin.y, field_width(&s, &[key("a")]), 20.0),
            marquee: None,
        }
    );
    s.controls.key(&s.tree, pressed(Key::Left, true));
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    assert_eq!(caret.rect.x, origin.x + 8.0);
    assert_eq!(
        caret.selection,
        Some(Rect::new(origin.x + 8.0, origin.y, 8.0, 20.0))
    );
    let [r, g, b, a] = palette::named("accent").unwrap();
    assert_eq!(
        caret.ops(),
        [
            Op::Fill {
                rect: caret.selection.unwrap(),
                radius: 0.0,
                color: [r, g, b, a * 0.35],
            },
            Op::Fill {
                rect: caret.rect,
                radius: 0.0,
                color: palette::named("primary").unwrap(),
            },
        ]
    );
}

#[test]
fn the_caret_follows_a_composition_and_a_right_to_left_layout() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    s.controls.compose("にほ".into());
    let origin = text_origin(&s, &[key("a")]);
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    assert_eq!((caret.rect.x, caret.selection), (origin.x + 32.0, None));
    assert_eq!(caret.ops().len(), 1);
    let content = located(&s.tree, &s.arranged, &[key("a")])
        .unwrap()
        .1
        .content;
    let caret = s.controls.caret(&s.tree, &s.arranged, &Fake, true).unwrap();
    assert_eq!(caret.rect.x, content.max_x() - 6.0 - 32.0 - CARET_WIDTH);
}

#[test]
fn an_empty_field_has_its_caret_at_its_start_a_line_high() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("b")]);
    let origin = text_origin(&s, &[key("b")]);
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    assert_eq!(caret.rect, Rect::new(origin.x, origin.y, CARET_WIDTH, 20.0));
}

#[test]
fn no_caret_while_a_button_has_the_focus() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("go")]);
    s.key(Key::Tab);
    s.key(Key::Tab);
    s.key(Key::Tab);
    assert_eq!(s.controls.caret(&s.tree, &s.arranged, &Fake, false), None);
}

#[test]
fn tab_moves_the_focus_in_tree_order_with_a_ring_and_wraps() {
    let mut s = Slot::new(FIELDS);
    assert_eq!(s.key(Key::Tab), Some(vec![InputAction::TextField(true)]));
    assert_eq!(s.controls.focused(), Some(&vec![key("a")]));
    let ring = s.shown(&[key("a")]).style.border.unwrap();
    assert_eq!(
        (ring.width, ring.color),
        (2.0, NotchColor::Named("accent".into()))
    );
    assert_eq!(s.shown(&[key("b")]).style.border, None);
    assert_eq!(s.key(Key::Tab), Some(vec![]));
    assert_eq!(s.key(Key::Tab), Some(vec![InputAction::TextField(false)]));
    assert_eq!(s.controls.focused(), Some(&vec![key("go")]));
    assert_eq!(
        s.controls.key(&s.tree, pressed(Key::Tab, true)),
        Some(vec![InputAction::TextField(true)]),
        "Shift-Tab goes back"
    );
    assert_eq!(s.controls.focused(), Some(&vec![key("b")]));
    let mut none = Slot::new(r#"{"type":"Text","props":{"value":"Hi"}}"#);
    assert_eq!(none.key(Key::Tab), None, "no control to move to");
}

#[test]
fn space_presses_the_focused_control() {
    let mut s = Slot::new(BUTTONS);
    assert_eq!(
        s.key(Key::Character(' ')),
        None,
        "nothing focused: the core's"
    );
    s.key(Key::Tab);
    assert_eq!(
        s.key(Key::Character(' ')),
        Some(vec![ui(4, "1", UiValue::None)])
    );
    assert_eq!(s.key(Key::Character('x')), None);
    assert_eq!(s.key(Key::Return), None, "Return is the core's");
    let mut t = Slot::new(TOGGLE);
    t.key(Key::Tab);
    assert_eq!(
        t.key(Key::Character(' ')),
        Some(vec![ui(4, "t", UiValue::Bool(true))])
    );
}

#[test]
fn a_new_run_or_plugin_draws_the_slot_afresh() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    assert!(
        s.controls.drawn("p", 0, 5, &s.tree).is_empty(),
        "the same run drawing again keeps the field's keyboard"
    );
    assert_eq!(s.controls.focused(), Some(&vec![key("a")]));
    s.key(Key::Character('x'));
    assert_eq!(
        s.controls.drawn("p", 1, 1, &s.tree),
        [InputAction::TextField(false)]
    );
    assert_eq!(s.controls.focused(), None);
    assert_eq!(text(&s.shown(&[key("a")])), "Ad", "the held text went too");
    s.click(&[key("a")]);
    assert_eq!(
        s.controls.drawn("q", 1, 1, &s.tree),
        [InputAction::TextField(false)]
    );
    assert!(s.controls.drawn("q", 1, 2, &s.tree).is_empty());
}

#[test]
fn a_control_gone_from_the_tree_loses_the_focus_hover_and_press() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    let p = s.point(&[key("go")]);
    s.controls.moved(&s.tree, &s.arranged, Some(p), false);
    let fewer = tree(r#"{"type":"Stack","props":{},"children":[]}"#);
    assert_eq!(
        s.controls.drawn("p", 0, 5, &fewer),
        [InputAction::TextField(false)]
    );
    assert_eq!(s.controls.focused(), None);
    let mut b = Slot::new(BUTTONS);
    b.key(Key::Tab);
    let row = b.point(&[key("row"), at(0)]);
    b.controls.down(&b.tree, &b.arranged, row, false);
    assert!(
        b.controls.drawn("p", 0, 5, &fewer).is_empty(),
        "not a field"
    );
    assert_eq!(b.controls.focused(), None);
    assert!(
        b.controls.up(&fewer, &arranged(&fewer), row).is_empty(),
        "its press went"
    );
    let mut d = Slot::new(FIELDS);
    d.click(&[key("a")]);
    let button = tree(
        r#"{"type":"Stack","props":{},"children":[
            {"type":"Button","key":"a","props":{"label":"A"},"handlers":{"onPress":"x"}}]}"#,
    );
    assert_eq!(
        d.controls.drawn("p", 0, 5, &button),
        [InputAction::TextField(false)],
        "the field became a button: it keeps the focus but not the keyboard"
    );
    assert_eq!(d.controls.focused(), Some(&vec![key("a")]));
    // Hover and press stay on a control that stays.
    let mut c = Slot::new(BUTTONS);
    c.controls.down(&c.tree, &c.arranged, row, false);
    c.controls.drawn("p", 0, 5, &c.tree);
    assert_eq!(c.shown(&[key("row")]).style.opacity, PRESSED);
}

#[test]
fn a_kept_control_takes_the_plugins_new_value_and_handlers() {
    let mut s = Slot::new(TOGGLE);
    let on = tree(
        r#"{"type":"Toggle","props":{"value":true,"label":"Wifi"},"handlers":{"onChange":"u"}}"#,
    );
    s.controls.drawn("p", 0, 6, &on);
    assert!(toggle_value(&s.controls.shown(&on)));
    let p = s.point(&[]);
    s.controls.down(&on, &s.arranged, p, false);
    assert_eq!(
        s.controls.up(&on, &s.arranged, p),
        [ui(6, "u", UiValue::Bool(false))]
    );
    let kinds = tree(r#"{"type":"Slider","props":{"value":3,"min":0,"max":9}}"#);
    s.controls.drawn("p", 0, 7, &kinds);
    assert_eq!(
        slider_shown(&s.controls.shown(&kinds)),
        3.0,
        "a new kind, a new input"
    );
}

#[test]
fn assistive_technology_presses_focuses_sets_and_steps_controls() {
    let mut s = Slot::new(
        r#"{"type":"Stack","props":{},"children":[
            {"type":"Button","key":"go","props":{"label":"Go"},"handlers":{"onPress":"g"}},
            {"type":"Slider","key":"v","props":{"value":5,"min":0,"max":10,"step":2},"handlers":{"onChange":"c","onCommit":"k"}},
            {"type":"Slider","key":"w","props":{"value":5,"min":0,"max":10},"handlers":{"onChange":"e"}},
            {"type":"TextField","key":"f","props":{"value":""},"handlers":{"onChange":"t"}},
            {"type":"Button","key":"off","props":{"label":"Off"}}]}"#,
    );
    let (tree, c) = (s.tree.clone(), &mut s.controls);
    assert_eq!(
        c.request(&tree, &[key("go")], Request::Press),
        [ui(4, "g", UiValue::None)]
    );
    assert!(
        c.request(&tree, &[key("off")], Request::Press).is_empty(),
        "takes no input"
    );
    assert!(c.request(&tree, &[key("nope")], Request::Press).is_empty());
    assert_eq!(
        c.request(&tree, &[key("v")], Request::Number(6.9)),
        [
            ui(4, "c", UiValue::Number(6.0)),
            ui(4, "k", UiValue::Number(6.0))
        ],
        "snapped to the step, committed at once"
    );
    assert_eq!(
        c.request(&tree, &[key("v")], Request::Step(true)),
        [
            ui(4, "c", UiValue::Number(8.0)),
            ui(4, "k", UiValue::Number(8.0))
        ]
    );
    assert_eq!(
        c.request(&tree, &[key("w")], Request::Step(false)),
        [ui(4, "e", UiValue::Number(4.0))],
        "a tenth of the range without a step"
    );
    assert_eq!(
        c.request(&tree, &[key("w")], Request::Step(true)),
        [ui(4, "e", UiValue::Number(5.0))]
    );
    assert!(
        c.request(&tree, &[key("go")], Request::Number(1.0))
            .is_empty()
    );
    let mut inert = Slot::new(r#"{"type":"Slider","props":{"value":5,"min":2,"max":12}}"#);
    assert!(
        inert
            .controls
            .request(&inert.tree, &[], Request::Number(9.0))
            .is_empty()
    );
    assert_eq!(
        slider_shown(&inert.shown(&[])),
        5.0,
        "a slider that takes no input doesn't move"
    );
    let mut offset = Slot::new(
        r#"{"type":"Slider","props":{"value":5,"min":2,"max":12},"handlers":{"onChange":"o"}}"#,
    );
    assert_eq!(
        offset
            .controls
            .request(&offset.tree, &[], Request::Step(true)),
        [ui(4, "o", UiValue::Number(6.0))],
        "a tenth of its range, 2 to 12"
    );
    assert!(
        c.request(&tree, &[key("go")], Request::Step(true))
            .is_empty()
    );
    assert_eq!(
        c.request(&tree, &[key("f")], Request::Text("Hi".into())),
        [ui(4, "t", UiValue::Text("Hi".into()))]
    );
    assert!(
        c.request(&tree, &[key("go")], Request::Text("x".into()))
            .is_empty()
    );
    assert_eq!(
        c.request(&tree, &[key("f")], Request::Press),
        [InputAction::TextField(true)],
        "pressing a field focuses it"
    );
    assert_eq!(
        c.key(&tree, pressed(Key::Character('!'), false)),
        Some(vec![ui(4, "t", UiValue::Text("Hi!".into()))]),
        "the caret is at the end of the text Narrator set"
    );
    assert_eq!(
        c.request(&tree, &[key("go")], Request::Focus),
        [InputAction::TextField(false)]
    );
    assert_eq!(c.focused(), Some(&vec![key("go")]));
}

#[test]
fn a_chosen_menu_item_sends_its_select_unless_disabled() {
    let s = Slot::new(
        r#"{"type":"Stack","props":{},"children":[
            {"type":"Menu","key":"m","props":{"label":"More"},"children":[
                {"type":"MenuItem","props":{"label":"A"},"handlers":{"onSelect":"a"}},
                {"type":"MenuItem","props":{"label":"B","disabled":true},"handlers":{"onSelect":"b"}}]},
            {"type":"Button","key":"go","props":{"label":"Go"},"handlers":{"onPress":"g"}}]}"#,
    );
    let m = [key("m")];
    assert_eq!(
        s.controls.choose(&s.tree, &m, 0),
        [ui(4, "a", UiValue::None)]
    );
    assert!(s.controls.choose(&s.tree, &m, 1).is_empty(), "disabled");
    assert!(s.controls.choose(&s.tree, &m, 2).is_empty(), "no such item");
    assert!(
        s.controls.choose(&s.tree, &[key("go")], 0).is_empty(),
        "not a menu"
    );
    assert!(s.controls.choose(&s.tree, &[key("gone")], 0).is_empty());
}

#[test]
fn closing_the_slot_lets_a_focused_field_go() {
    let mut s = Slot::new(FIELDS);
    assert!(s.controls.blur().is_empty());
    s.click(&[key("a")]);
    assert_eq!(s.controls.blur(), [InputAction::TextField(false)]);
    assert_eq!(s.controls.focused(), None);
    s.click(&[key("go")]);
    assert!(
        s.controls.blur().is_empty(),
        "a click on a button takes no focus"
    );
}

#[test]
fn a_highlight_dims_a_hovered_or_pressed_pressable_and_rings_the_focused_control() {
    let s = Slot::new(BUTTONS);
    let shown = |h: Highlight, path: &[Identity]| {
        let mut node = s.shown(path);
        h.apply(&mut node);
        node
    };
    let row = [key("row")];
    let hovered = Highlight {
        hovered: true,
        ..Highlight::default()
    };
    let pressed = Highlight {
        pressed: true,
        ..hovered
    };
    assert_eq!(
        shown(Highlight::default(), &row),
        s.shown(&row),
        "none: as drawn"
    );
    assert_eq!(shown(hovered, &row).style.opacity, HOVERED);
    assert_eq!(shown(pressed, &row).style.opacity, PRESSED);
    assert_eq!(
        shown(
            Highlight {
                pressed: true,
                ..Highlight::default()
            },
            &row
        )
        .style
        .opacity,
        1.0,
        "pressed, but the pointer left it"
    );
    let go = [key("row"), key("go")];
    assert_eq!(
        shown(pressed, &go).style.opacity,
        1.0,
        "only a pressable dims"
    );
    let focused = shown(
        Highlight {
            focused: true,
            ..Highlight::default()
        },
        &go,
    );
    let ring = focused.style.border.unwrap();
    assert_eq!(ring.width, FOCUS_RING);
    assert_eq!(ring.color, NotchColor::Named("accent".into()));
}

/// How wide the field at `path` shows its text: its content less 6 pt each side.
fn field_width(s: &Slot, path: &[Identity]) -> f64 {
    located(&s.tree, &s.arranged, path).unwrap().1.content.width - 12.0
}

fn control(k: Key, shift: bool) -> KeyEvent {
    KeyEvent {
        key: k,
        modifiers: Modifiers {
            control: true,
            shift,
            ..Modifiers::default()
        },
    }
}

#[test]
fn ctrl_arrows_move_the_caret_a_word() {
    let mut s = Slot::new(&FIELDS.replace(r#""value":"Ad""#, r#""value":"Ad hoc""#));
    s.click(&[key("a")]);
    assert_eq!(
        s.controls.key(&s.tree, control(Key::Left, false)),
        Some(vec![])
    );
    assert_eq!(
        s.key(Key::Character('x')),
        Some(vec![ui(4, "c", UiValue::Text("Ad xhoc".into()))])
    );
    s.controls.key(&s.tree, control(Key::Left, false));
    s.controls.key(&s.tree, control(Key::Right, true));
    assert_eq!(s.controls.copied(), Some("xhoc".into()));
}

#[test]
fn copy_takes_the_focused_fields_selection() {
    let mut s = Slot::new(FIELDS);
    assert_eq!(s.controls.copied(), None, "no focus");
    s.click(&[key("a")]);
    assert_eq!(s.controls.copied(), None, "nothing selected");
    s.controls.key(&s.tree, pressed(Key::Left, true));
    assert_eq!(s.controls.copied(), Some("d".into()));
    s.click(&[key("go")]);
    assert_eq!(s.controls.copied(), None, "a button has the focus");
}

#[test]
fn cut_and_paste_change_the_field() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    s.controls.key(&s.tree, pressed(Key::Left, true));
    assert_eq!(
        s.controls.edit(Edit::Cut),
        Some(vec![ui(4, "c", UiValue::Text("A".into()))])
    );
    assert_eq!(
        s.controls.edit(Edit::Paste("b\nc".into())),
        Some(vec![ui(4, "c", UiValue::Text("Abc".into()))])
    );
}

/// Pressed at the field's text start, then dragged to `to`.
fn pressed_in_field(s: &mut Slot) -> Point {
    s.click(&[key("a")]);
    let origin = text_origin(s, &[key("a")]);
    s.controls.down(&s.tree, &s.arranged, origin, false);
    s.controls
        .place(&s.tree, &s.arranged, origin, &Fake, false, false);
    origin
}

#[test]
fn a_drag_from_the_focused_field_selects_to_the_pointer() {
    let mut s = Slot::new(FIELDS);
    let origin = pressed_in_field(&mut s);
    let to = Point::new(origin.x + 9.0, origin.y);
    assert!(s.controls.drag(&s.tree, &s.arranged, to, &Fake, false));
    assert_eq!(s.controls.copied(), Some("A".into()));
    let past = Point::new(999.0, 999.0);
    assert!(s.controls.drag(&s.tree, &s.arranged, past, &Fake, false));
    assert_eq!(
        s.controls.copied(),
        Some("Ad".into()),
        "past its end: to the end"
    );
    s.controls.up(&s.tree, &s.arranged, past);
    assert!(
        !s.controls.drag(&s.tree, &s.arranged, origin, &Fake, false),
        "the button went up"
    );
    assert_eq!(s.controls.copied(), Some("Ad".into()));
}

#[test]
fn a_drag_selects_from_the_right_in_a_right_to_left_layout() {
    let mut s = Slot::new(FIELDS);
    s.click(&[key("a")]);
    let content = located(&s.tree, &s.arranged, &[key("a")])
        .unwrap()
        .1
        .content;
    let start = Point::new(content.max_x() - 6.0, content.y + 10.0);
    s.controls.down(&s.tree, &s.arranged, start, true);
    s.controls
        .place(&s.tree, &s.arranged, start, &Fake, true, false);
    let to = Point::new(start.x - 9.0, start.y);
    assert!(s.controls.drag(&s.tree, &s.arranged, to, &Fake, true));
    assert_eq!(s.controls.copied(), Some("A".into()));
}

#[test]
fn no_drag_selects_once_tab_moved_the_focus_from_the_pressed_field() {
    let mut s = Slot::new(FIELDS);
    let origin = pressed_in_field(&mut s);
    s.key(Key::Tab);
    assert_eq!(s.controls.focused(), Some(&vec![key("b")]));
    assert!(!s.controls.drag(&s.tree, &s.arranged, origin, &Fake, false));
}

#[test]
fn no_drag_selects_without_a_press_in_the_focused_field() {
    let mut s = Slot::new(FIELDS);
    let origin = text_origin(&s, &[key("a")]);
    assert!(
        !s.controls.drag(&s.tree, &s.arranged, origin, &Fake, false),
        "no press"
    );
    s.click(&[key("a")]);
    let go = s.point(&[key("go")]);
    s.controls.down(&s.tree, &s.arranged, go, false);
    assert!(
        !s.controls.drag(&s.tree, &s.arranged, origin, &Fake, false),
        "the press is a button's"
    );
}

#[test]
fn a_double_click_in_the_focused_field_selects_the_word_under_it() {
    let mut s = Slot::new(&FIELDS.replace(r#""value":"Ad""#, r#""value":"Ad hoc""#));
    let origin = text_origin(&s, &[key("a")]);
    let on_d = Point::new(origin.x + 15.0, origin.y);
    assert!(
        !s.controls
            .select_word(&s.tree, &s.arranged, on_d, &Fake, false),
        "no focus"
    );
    s.click(&[key("a")]);
    assert!(
        !s.controls
            .select_word(&s.tree, &s.arranged, s.point(&[key("go")]), &Fake, false),
        "outside the field"
    );
    s.controls.down(&s.tree, &s.arranged, on_d, false);
    assert!(
        s.controls
            .select_word(&s.tree, &s.arranged, on_d, &Fake, false),
        "the right half of the d is on the d"
    );
    assert_eq!(s.controls.copied(), Some("Ad ".into()));
    let on_o = Point::new(origin.x + 36.0, origin.y);
    s.controls.drag(&s.tree, &s.arranged, on_o, &Fake, false);
    assert_eq!(
        s.controls.copied(),
        Some("Ad hoc".into()),
        "a drag goes a word at a time"
    );
}

#[test]
fn a_double_click_measures_from_the_right_in_a_right_to_left_layout() {
    let mut s = Slot::new(&FIELDS.replace(r#""value":"Ad""#, r#""value":"Ad hoc""#));
    s.click(&[key("a")]);
    let content = located(&s.tree, &s.arranged, &[key("a")])
        .unwrap()
        .1
        .content;
    let on_h = Point::new(content.max_x() - 6.0 - 28.0, content.y + 10.0);
    assert!(
        s.controls
            .select_word(&s.tree, &s.arranged, on_h, &Fake, true)
    );
    assert_eq!(s.controls.copied(), Some("hoc".into()));
}

const LONG: &str = r#"{"type":"TextField","key":"a","props":{"value":"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz"},"handlers":{"onChange":"c"}}"#;

/// The long field focused (its caret at its end), its text box, and its text's width.
fn long(right_to_left: bool) -> (Slot, Rect, f64) {
    let mut s = Slot::new(LONG);
    let p = s.point(&[]);
    s.controls.down(&s.tree, &s.arranged, p, right_to_left);
    s.controls.up(&s.tree, &s.arranged, p);
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, right_to_left)
        .unwrap();
    assert!(
        caret.text.width < 52.0 * 8.0,
        "the text is wider than the field"
    );
    (s, caret.text, 52.0 * 8.0)
}

#[test]
fn text_wider_than_the_field_moves_to_keep_the_caret_in_it() {
    let (mut s, text, line) = long(false);
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    let scroll = line - (text.width - CARET_WIDTH);
    assert_eq!(
        caret.rect.max_x(),
        text.max_x(),
        "at its end, at the right edge"
    );
    assert_eq!(
        caret.marquee,
        Some(Scroll {
            shift: -scroll,
            copy: line + text.width,
        })
    );
    s.controls.edit(Edit::Home { select: false });
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    assert_eq!(caret.rect.x, text.x);
    assert_eq!(
        caret.marquee,
        Some(Scroll {
            shift: 0.0,
            copy: line + text.width,
        }),
        "unscrolled, but not cut with an ellipsis"
    );
}

#[test]
fn text_as_wide_as_the_field_moves_for_the_caret_after_it() {
    let (_, text, _) = long(false);
    let chars = (text.width / 8.0) as usize;
    assert_eq!(
        chars as f64 * 8.0,
        text.width,
        "the fake's text fits exactly"
    );
    let field = |n: usize| {
        let mut s = Slot::new(&LONG.replace(
            "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz",
            &"a".repeat(n),
        ));
        s.click(&[]);
        s.controls
            .caret(&s.tree, &s.arranged, &Fake, false)
            .unwrap()
            .marquee
    };
    assert_eq!(
        field(chars),
        Some(Scroll {
            shift: -CARET_WIDTH,
            copy: 2.0 * text.width,
        })
    );
    assert_eq!(field(chars - 1), None, "room for the caret");
}

#[test]
fn a_click_in_scrolled_text_counts_from_where_it_moved() {
    let (mut s, text, line) = long(false);
    let scroll = line - (text.width - CARET_WIDTH);
    // The text's first character starting in view, plus a few points.
    let first = (scroll / 8.0).ceil();
    let at = Point::new(text.x + first * 8.0 - scroll + 3.0, text.y + 5.0);
    assert!(
        s.controls
            .place(&s.tree, &s.arranged, at, &Fake, false, false)
    );
    s.controls.edit(Edit::End { select: true });
    assert_eq!(
        s.controls.copied().map(|c| c.len()),
        Some(52 - first as usize)
    );
}

#[test]
fn the_selection_is_cut_to_the_field() {
    let (mut s, text, _) = long(false);
    s.controls.edit(Edit::SelectAll);
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    let to_caret = Rect::new(text.x, text.y, text.width - CARET_WIDTH, text.height);
    assert_eq!(
        caret.selection,
        Some(to_caret),
        "its start moved out of view"
    );
    s.controls.edit(Edit::End { select: false });
    s.controls.edit(Edit::Home { select: true });
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    assert_eq!(caret.selection, Some(text), "its end out of view");
}

#[test]
fn right_to_left_text_moves_the_other_way() {
    let (mut s, text, line) = long(true);
    let caret = s.controls.caret(&s.tree, &s.arranged, &Fake, true).unwrap();
    let scroll = line - (text.width - CARET_WIDTH);
    assert_eq!(caret.rect.x, text.x, "at its end, at the left edge");
    assert_eq!(
        caret.marquee,
        Some(Scroll {
            shift: text.width - line + scroll,
            copy: -(line + text.width),
        })
    );
}

#[test]
fn the_marquee_goes_on_the_fields_text_alone() {
    let (mut s, text, _) = long(false);
    let caret = s
        .controls
        .caret(&s.tree, &s.arranged, &Fake, false)
        .unwrap();
    let op = |rect| Op::Text {
        rect,
        text: "t".into(),
        font: notcho_hostkit::arrange::Font::CONTROL,
        color: [1.0; 4],
        lines: Some(1),
        right_to_left: false,
        marquee: None,
    };
    let other = Rect::new(0.0, 0.0, 5.0, 5.0);
    let fill = Op::Fill {
        rect: text,
        radius: 0.0,
        color: [1.0; 4],
    };
    let mut ops = vec![fill.clone(), op(other), op(text)];
    caret.scroll(&mut ops);
    let Op::Text { marquee, .. } = &ops[2] else {
        panic!("not text")
    };
    assert_eq!(*marquee, caret.marquee);
    assert_eq!(ops[..2], [fill, op(other)]);
}

#[test]
fn the_caret_shows_then_hides_each_half_period_from_its_last_move() {
    assert_eq!(caret_blink(0.0, Some(0.5), None), (true, Some(0.5)));
    assert_eq!(caret_blink(0.2, Some(0.5), None), (true, Some(0.3)));
    assert_eq!(caret_blink(0.75, Some(0.5), None), (false, Some(0.25)));
    assert_eq!(
        caret_blink(0.5, Some(0.5), None),
        (false, Some(0.5)),
        "off at half"
    );
    assert_eq!(caret_blink(1.0, Some(0.5), None), (true, Some(0.5)));
}

#[test]
fn the_caret_stops_blinking_shown_after_the_systems_timeout() {
    assert_eq!(caret_blink(5.0, Some(0.5), Some(5.0)), (true, None));
    assert_eq!(
        caret_blink(5.75, Some(0.5), Some(5.0)),
        (true, None),
        "shown, though off in the cycle"
    );
    let (on, next) = caret_blink(4.6, Some(0.5), Some(4.9));
    assert!(!on, "off in the cycle");
    assert!(
        (next.unwrap() - 0.3).abs() < 1e-9,
        "the timeout comes first"
    );
    let (on, next) = caret_blink(4.2, Some(0.5), Some(5.0));
    assert!(on);
    assert!((next.unwrap() - 0.3).abs() < 1e-9, "the blink comes first");
    assert_eq!(caret_blink(0.0, Some(0.5), Some(0.0)), (true, None), "none");
}

#[test]
fn the_caret_holds_still_when_the_system_doesnt_blink_it() {
    assert_eq!(
        caret_blink(0.75, None, Some(5.0)),
        (true, None),
        "blink off or Reduce Motion"
    );
    assert_eq!(caret_blink(0.75, Some(0.0), None), (true, None));
    assert_eq!(
        caret_blink(-1.0, Some(0.5), Some(5.0)),
        (true, Some(0.5)),
        "a clock behind"
    );
}

/// The long field pressed at its text's start, `right_to_left` or not, and dragged to `x`.
fn dragged_to(x: impl Fn(Rect) -> f64, right_to_left: bool) -> (Slot, Rect) {
    let (mut s, text, _) = long(right_to_left);
    s.controls.edit(Edit::Home { select: false });
    s.controls.caret(&s.tree, &s.arranged, &Fake, right_to_left);
    let start = if right_to_left {
        text.max_x() - 1.0
    } else {
        text.x + 1.0
    };
    let start = Point::new(start, text.y + 5.0);
    s.controls.down(&s.tree, &s.arranged, start, right_to_left);
    s.controls
        .place(&s.tree, &s.arranged, start, &Fake, right_to_left, false);
    let to = Point::new(x(text), text.y + 5.0);
    assert!(
        s.controls
            .drag(&s.tree, &s.arranged, to, &Fake, right_to_left)
    );
    (s, text)
}

fn selected(s: &Slot) -> usize {
    s.controls.copied().map_or(0, |c| c.len())
}

#[test]
fn a_drag_held_past_the_fields_end_selects_on_a_cluster_at_a_time() {
    let (mut s, _) = dragged_to(|text| text.max_x() + 20.0, false);
    let before = selected(&s);
    assert!(s.controls.auto_scroll(&s.tree, &s.arranged, false));
    assert_eq!(selected(&s), before + 1);
    while s.controls.auto_scroll(&s.tree, &s.arranged, false) {}
    assert_eq!(selected(&s), 52, "it stops at the end");
}

#[test]
fn a_drag_held_past_the_fields_start_selects_back_to_it() {
    let (mut s, text) = dragged_to(|text| text.max_x() + 20.0, false);
    while s.controls.auto_scroll(&s.tree, &s.arranged, false) {}
    s.controls.caret(&s.tree, &s.arranged, &Fake, false);
    let back = Point::new(text.x - 20.0, text.y + 5.0);
    s.controls.drag(&s.tree, &s.arranged, back, &Fake, false);
    let before = selected(&s);
    assert!(before > 0, "the text before the field's start");
    assert!(s.controls.auto_scroll(&s.tree, &s.arranged, false));
    assert_eq!(selected(&s), before - 1, "toward the start");
}

#[test]
fn right_to_left_the_fields_left_edge_is_its_end() {
    let (mut s, _) = dragged_to(|text| text.x - 20.0, true);
    let before = selected(&s);
    assert!(s.controls.auto_scroll(&s.tree, &s.arranged, true));
    assert_eq!(selected(&s), before + 1);
    let (mut s, _) = dragged_to(|text| text.max_x() + 20.0, true);
    assert!(
        !s.controls.auto_scroll(&s.tree, &s.arranged, true),
        "past its start, already there"
    );
}

#[test]
fn no_auto_scroll_inside_the_field_without_a_drag_or_once_released() {
    let (mut s, text) = dragged_to(|text| text.x + 30.0, false);
    assert!(
        !s.controls.auto_scroll(&s.tree, &s.arranged, false),
        "inside"
    );
    let at = Point::new(text.max_x(), text.y + 5.0);
    s.controls.drag(&s.tree, &s.arranged, at, &Fake, false);
    assert!(
        !s.controls.auto_scroll(&s.tree, &s.arranged, false),
        "on its right edge"
    );
    s.controls.edit(Edit::End { select: true });
    s.controls.caret(&s.tree, &s.arranged, &Fake, false);
    let at = Point::new(text.x, text.y + 5.0);
    s.controls.drag(&s.tree, &s.arranged, at, &Fake, false);
    assert!(
        s.controls.copied().is_some(),
        "scrolled: text before the edge"
    );
    assert!(
        !s.controls.auto_scroll(&s.tree, &s.arranged, false),
        "on its left edge"
    );
    let past = Point::new(text.max_x() + 20.0, text.y + 5.0);
    s.controls.drag(&s.tree, &s.arranged, past, &Fake, false);
    s.controls.up(&s.tree, &s.arranged, past);
    assert!(
        !s.controls.auto_scroll(&s.tree, &s.arranged, false),
        "released"
    );
    let start = Point::new(text.x + 1.0, text.y + 5.0);
    s.controls.down(&s.tree, &s.arranged, start, false);
    assert!(
        !s.controls.auto_scroll(&s.tree, &s.arranged, false),
        "pressed again, not dragged"
    );
    let (mut s, _) = dragged_to(|text| text.max_x() + 20.0, false);
    s.controls.blur();
    assert!(
        !s.controls.auto_scroll(&s.tree, &s.arranged, false),
        "the focus moved on"
    );
}

#[test]
fn no_auto_scroll_once_the_field_is_gone_from_the_tree() {
    let mut s = Slot::new(FIELDS);
    let origin = pressed_in_field(&mut s);
    let past = Point::new(origin.x + 999.0, origin.y);
    s.controls.drag(&s.tree, &s.arranged, past, &Fake, false);
    let other = Slot::new(LONG);
    assert!(!s.controls.auto_scroll(&other.tree, &other.arranged, false));
}

#[test]
fn the_focused_fields_selection_is_told_from_its_anchor_to_its_caret() {
    let mut s = Slot::new(FIELDS);
    assert_eq!(s.controls.text_selection(), None, "no focus");
    s.click(&[key("a")]);
    assert_eq!(
        s.controls.text_selection(),
        Some(("Ad".into(), 2, 2)),
        "the caret alone"
    );
    s.controls.key(&s.tree, pressed(Key::Left, true));
    assert_eq!(
        s.controls.text_selection(),
        Some(("Ad".into(), 2, 1)),
        "selected leftward"
    );
    s.controls.edit(Edit::Home { select: false });
    s.controls.edit(Edit::Right { select: true });
    assert_eq!(
        s.controls.text_selection(),
        Some(("Ad".into(), 0, 1)),
        "selected rightward"
    );
    s.controls.compose("xyz".into());
    assert_eq!(
        s.controls.text_selection(),
        Some(("xyzd".into(), 3, 3)),
        "after the composition, in the text shown"
    );
    s.click(&[key("go")]);
    assert_eq!(s.controls.text_selection(), None, "a button has the focus");
}

#[test]
fn each_control_is_placed_in_tree_order_over_its_box() {
    let tree = tree(
        r#"{"type":"Stack","props":{"direction":"row"},"children":[
        {"type":"Pressable","key":"row","props":{"padding":4},"children":[
            {"type":"Button","key":"go","props":{"label":"Go"}}]},
        {"type":"Menu","key":"menu","props":{"label":"More"},"children":[
            {"type":"MenuItem","key":"item","props":{"label":"A"}}]},
        {"type":"Button","key":"thin","props":{"label":"Thin"}},
        {"type":"Stack","key":"pad","props":{"padding":10},"children":[
            {"type":"List","key":"outer","props":{},"children":[
                {"type":"List","key":"inner","props":{},"children":[
                    {"type":"Button","key":"deep","props":{"label":"Deep"}}]}]}]}]}"#,
    );
    let mut a = arranged(&tree);
    a.children[2].content.width = 0.0;
    let placed = controls(&tree, &a);
    let paths: Vec<&Vec<Identity>> = placed.iter().map(|(path, ..)| path).collect();
    assert_eq!(
        paths,
        [
            &vec![key("row")],
            &vec![key("row"), key("go")],
            &vec![key("menu")],
            &vec![key("thin")],
            &vec![key("pad"), key("outer"), key("inner"), key("deep")],
        ],
        "a menu's items are in its popup"
    );
    assert_eq!(
        placed[0].2, a.children[0].frame,
        "a pressable's padding box"
    );
    assert_eq!(placed[1].2, a.children[0].children[0].content);
    assert_eq!(placed[3].3, None, "no width, nothing in sight");
    let deep = &placed[4];
    assert_ne!(placed[0].2, a.children[0].content);
    let bottom = a.children[3].children[0].frame.max_y();
    assert_eq!(
        deep.3,
        Some(Rect::new(
            deep.2.x,
            deep.2.y,
            deep.2.width,
            bottom - deep.2.y
        )),
        "cut by the outer list around the inner"
    );
}
