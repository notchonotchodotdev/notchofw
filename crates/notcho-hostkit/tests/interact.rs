//! The expanded slot's controls taking input where the host draws them (spec §10.3, §10.5, §19):
//! what the pointer is on, presses, hover and keyboard focus, a slider under the pointer, and the
//! values the user holds.

mod common;

use common::{arranged, tree};
use notcho_hostkit::arrange::Arranged;
use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::interact::{
    Controls, FOCUS_RING, HOVERED, Highlight, InputAction, PRESSED, Path, Request, control_at,
    located, slider_value,
};
use notcho_hostkit::look::NotchColor;
use notcho_hostkit::render::{Identity, RenderNode};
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
        s.controls.erase(),
        [ui(4, "c", UiValue::Text("Ada".into()))]
    );
    assert_eq!(
        s.key(Key::Return),
        Some(vec![ui(4, "s", UiValue::Text("Ada".into()))])
    );
    assert_eq!(s.key(Key::Escape), None, "Escape is the core's");
    assert_eq!(s.key(Key::Left), None);
}

#[test]
fn backspace_in_an_empty_field_or_outside_one_does_nothing() {
    let mut s = Slot::new(FIELDS);
    assert!(s.controls.erase().is_empty(), "no focus");
    s.click(&[key("b")]);
    assert!(s.controls.erase().is_empty(), "empty");
    s.click(&[key("go")]);
    s.key(Key::Tab);
    s.key(Key::Tab);
    s.key(Key::Tab);
    assert_eq!(s.controls.focused(), Some(&vec![key("go")]));
    assert!(s.controls.erase().is_empty(), "a button has the focus");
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
