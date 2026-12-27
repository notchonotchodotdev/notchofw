//! What UI Automation is told of an island window (spec §19, ADR 0025): the AccessKit tree.

use accesskit::{
    Action, ActionData, ActionRequest, HasPopup, Live, Node, NodeId, Role, TextPosition,
    TextSelection, Toggled, TreeId, TreeUpdate,
};
use notcho_hostkit::arrange::{Arranger, Font, Measure, Size};
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::geometry::Rect;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::interact::Request;
use notcho_hostkit::layout::{Cross, Placement};
use notcho_hostkit::page_dots::PageDots;
use notcho_hostkit::render::{Identity, RenderNode};
use notcho_protocol::component::{RelativeUnit, TextFormat};
use notcho_protocol::frame::VisiblePlugins;
use notcho_protocol::tree::{Mode, Slot, validate};
use notcho_windows::access::{
    COMPACT, Island, WINDOW, announcement_id, dot, dot_id, node_id, request, scroll_target, tree,
};

struct Fake;

impl Measure for Fake {
    fn text(&self, text: &str, font: &Font, _: Option<f64>, _: Option<u32>) -> Size {
        Size::new(text.chars().count() as f64 * font.size / 2.0, font.size)
    }

    fn image(&self, _: &str) -> Option<Size> {
        None
    }
}

impl TextFormatter for Fake {
    fn format(&self, format: &TextFormat) -> String {
        match format {
            TextFormat::Number { value, .. } => value.to_string(),
            _ => "formatted".into(),
        }
    }

    fn time(&self, _: f64) -> String {
        "12:00".into()
    }

    fn relative(&self, _: i64, _: RelativeUnit) -> String {
        "soon".into()
    }
}

/// The tree for an island whose expanded slot shows `json`.
fn expanded(json: &str) -> TreeUpdate {
    let root = RenderNode::new(
        &validate(Slot::Expanded, json, Mode::Production)
            .unwrap()
            .root
            .unwrap(),
    );
    let arranged = Arranger::new(&Fake, &Fake, 0.0).arrange(
        &root,
        Rect::new(10.0, 20.0, 300.0, 100.0),
        Placement::new(Cross::Start, Cross::Start),
        false,
    );
    tree(
        &Island {
            compact: None,
            expanded: Some((&root, &arranged)),
            focus: None,
            scale: 2.0,
            dots: None,
            announcement: None,
            selection: None,
        },
        &Fake,
        &HostText::new(&[]),
        0.0,
    )
}

fn node(update: &TreeUpdate, id: NodeId) -> &Node {
    &update.nodes.iter().find(|(i, _)| *i == id).unwrap().1
}

/// The window's elements, in order.
fn elements(update: &TreeUpdate) -> Vec<&Node> {
    node(update, WINDOW)
        .children()
        .iter()
        .map(|&id| node(update, id))
        .collect()
}

fn only(update: &TreeUpdate) -> &Node {
    let elements = elements(update);
    assert_eq!(elements.len(), 1, "{:?}", update.nodes);
    elements[0]
}

#[test]
fn the_window_is_the_focused_root_scaled_to_its_pixels() {
    let update = tree(
        &Island {
            compact: None,
            expanded: None,
            focus: None,
            scale: 1.5,
            dots: None,
            announcement: None,
            selection: None,
        },
        &Fake,
        &HostText::new(&[]),
        0.0,
    );
    assert_eq!(update.tree.as_ref().unwrap().root, WINDOW);
    assert_eq!(update.focus, WINDOW);
    let window = node(&update, WINDOW);
    assert_eq!(window.role(), Role::Window);
    assert_eq!(
        window.transform().unwrap().as_coeffs(),
        [1.5, 0.0, 0.0, 1.5, 0.0, 0.0]
    );
    assert!(window.children().is_empty());
}

#[test]
fn the_compact_slots_are_one_element_read_together() {
    let update = tree(
        &Island {
            compact: Some(("Focus, 12:00".into(), Rect::new(1.0, 2.0, 30.0, 10.0))),
            expanded: None,
            focus: None,
            scale: 1.0,
            dots: None,
            announcement: None,
            selection: None,
        },
        &Fake,
        &HostText::new(&[]),
        0.0,
    );
    let compact = node(&update, COMPACT);
    assert_eq!(node(&update, WINDOW).children(), [COMPACT]);
    assert_eq!(
        (compact.role(), compact.label()),
        (Role::Group, Some("Focus, 12:00"))
    );
    let b = compact.bounds().unwrap();
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (1.0, 2.0, 31.0, 12.0));
}

#[test]
fn the_expanded_slot_is_read_element_by_element_through_its_containers() {
    let update = expanded(
        r#"{"type":"Stack","props":{"padding":4},"children":[
            {"type":"Text","props":{"value":"Focus"}},
            {"type":"Icon","props":{"name":"play"}},
            {"type":"Stack","props":{},"children":[{"type":"Text","props":{"format":{"number":{"value":3}}}}]}]}"#,
    );
    let elements = elements(&update);
    let read: Vec<_> = elements.iter().map(|n| (n.role(), n.label())).collect();
    assert_eq!(
        read,
        [(Role::Label, Some("Focus")), (Role::Label, Some("3"))]
    );
    let b = elements[0].bounds().unwrap();
    assert_eq!((b.x0, b.y0), (14.0, 24.0), "where it was arranged");
}

#[test]
fn a_hidden_subtree_isnt_read() {
    let update = expanded(
        r#"{"type":"Stack","props":{"accessibilityHidden":true},"children":[{"type":"Text","props":{"value":"secret"}}]}"#,
    );
    assert!(elements(&update).is_empty());
}

#[test]
fn ids_follow_the_node_from_tree_to_tree_and_differ_between_nodes() {
    let json = r#"{"type":"Stack","props":{},"children":[{"type":"Text","key":"a","props":{"value":"A"}},{"type":"Text","key":"b","props":{"value":"B"}}]}"#;
    let ids = |update: &TreeUpdate| node(update, WINDOW).children().to_vec();
    let first = ids(&expanded(json));
    assert_eq!(first, ids(&expanded(json)));
    assert_ne!(first[0], first[1]);
    assert!(
        first.iter().all(|id| id.0 > dot_id(u16::MAX as usize).0),
        "not the window's, the compact slots', the announcement's or a page dot's"
    );
    let moved = r#"{"type":"Stack","props":{},"children":[{"type":"Text","key":"b","props":{"value":"B"}},{"type":"Text","key":"a","props":{"value":"A"}}]}"#;
    assert_eq!(
        ids(&expanded(moved)),
        [first[1], first[0]],
        "a keyed node keeps its id"
    );
}

#[test]
fn controls_take_their_roles_names_and_values() {
    let toggle = expanded(
        r#"{"type":"Toggle","props":{"value":true,"label":"Wifi"},"handlers":{"onChange":"h"}}"#,
    );
    let t = only(&toggle);
    assert_eq!(
        (t.role(), t.label(), t.toggled()),
        (Role::Switch, Some("Wifi"), Some(Toggled::True))
    );
    assert!(!t.is_disabled());

    let slider = expanded(
        r#"{"type":"Slider","props":{"value":3,"min":0,"max":10,"step":1,"accessibilityLabel":"Volume"},"handlers":{"onChange":"h"}}"#,
    );
    let s = only(&slider);
    assert_eq!((s.role(), s.label()), (Role::Slider, Some("Volume")));
    assert_eq!(
        (
            s.numeric_value(),
            s.min_numeric_value(),
            s.max_numeric_value(),
            s.numeric_value_step()
        ),
        (Some(3.0), Some(0.0), Some(10.0), Some(1.0))
    );
    let continuous = expanded(r#"{"type":"Slider","props":{"value":3,"min":0,"max":10}}"#);
    assert_eq!(only(&continuous).numeric_value_step(), None);

    let field = expanded(
        r#"{"type":"TextField","props":{"value":"Ada","placeholder":"Name"},"handlers":{"onChange":"h"}}"#,
    );
    let f = only(&field);
    assert_eq!(
        (f.role(), f.label(), f.value()),
        (Role::TextInput, Some("Name"), Some("Ada"))
    );
    let valued =
        expanded(r#"{"type":"TextField","props":{"value":"Ada","accessibilityValue":"Ada L."}}"#);
    assert_eq!(only(&valued).value(), Some("Ada L."));

    let menu = expanded(
        r#"{"type":"Menu","props":{"label":"More"},"children":[{"type":"MenuItem","props":{"label":"A"},"handlers":{"onSelect":"h"}}]}"#,
    );
    let m = only(&menu);
    assert_eq!(
        (m.role(), m.label(), m.children().len()),
        (Role::Button, Some("More"), 0)
    );
    assert_eq!(m.has_popup(), Some(HasPopup::Menu));
}

#[test]
fn a_control_that_takes_no_input_is_disabled() {
    let button = expanded(r#"{"type":"Button","props":{"label":"Go"}}"#);
    let b = only(&button);
    assert_eq!(
        (b.role(), b.label(), b.is_disabled()),
        (Role::Button, Some("Go"), true)
    );
    let enabled =
        expanded(r#"{"type":"Button","props":{"label":"Go"},"handlers":{"onPress":"h"}}"#);
    assert!(!only(&enabled).is_disabled());
}

#[test]
fn a_pressable_is_one_button_read_as_what_it_holds() {
    let update = expanded(
        r#"{"type":"Pressable","props":{},"handlers":{"onPress":"h"},"children":[{"type":"Text","props":{"value":"Open"}},{"type":"Text","props":{"value":"now"}}]}"#,
    );
    let p = only(&update);
    assert_eq!(
        (p.role(), p.label(), p.children().len()),
        (Role::Button, Some("Open, now"), 0)
    );
}

#[test]
fn a_list_holds_its_rows() {
    let update = expanded(
        r#"{"type":"List","props":{},"children":[{"type":"Text","props":{"value":"A"}},{"type":"Divider","props":{}}]}"#,
    );
    let list = only(&update);
    assert_eq!((list.role(), list.children().len()), (Role::List, 1));
    assert_eq!(node(&update, list.children()[0]).label(), Some("A"));
}

#[test]
fn progress_reads_its_share_unless_indeterminate() {
    let bar = expanded(r#"{"type":"ProgressBar","props":{"value":0.25}}"#);
    let b = only(&bar);
    assert_eq!(
        (
            b.role(),
            b.numeric_value(),
            b.min_numeric_value(),
            b.max_numeric_value()
        ),
        (Role::ProgressIndicator, Some(0.25), Some(0.0), Some(1.0))
    );
    let ring = expanded(r#"{"type":"ProgressRing","props":{"value":0.5}}"#);
    assert_eq!(only(&ring).numeric_value(), Some(0.5));
    let spinning = expanded(r#"{"type":"ProgressRing","props":{}}"#);
    assert_eq!(only(&spinning).numeric_value(), None);
}

#[test]
fn a_sparkline_is_an_image_read_as_its_summary() {
    let update = expanded(r#"{"type":"Sparkline","props":{"values":[3,9,1,4]}}"#);
    let s = only(&update);
    assert_eq!(
        (s.role(), s.value()),
        (
            Role::Image,
            Some("Lowest \u{2068}1\u{2069}, highest \u{2068}9\u{2069}, last \u{2068}4\u{2069}")
        )
    );
}

#[test]
fn the_plugins_role_state_and_value_are_told() {
    let checkbox = expanded(
        r#"{"type":"Stack","props":{"accessibilityRole":"checkbox","accessibilityState":{"checked":true}},"children":[{"type":"Text","props":{"value":"Done"}}]}"#,
    );
    let c = only(&checkbox);
    assert_eq!(
        (c.role(), c.label(), c.toggled(), c.is_selected()),
        (
            Role::CheckBox,
            Some("Done"),
            Some(Toggled::True),
            Some(true)
        )
    );
    let radio = expanded(
        r#"{"type":"Stack","props":{"accessibilityRole":"radio","accessibilityState":{"checked":false}}}"#,
    );
    assert_eq!(only(&radio).toggled(), Some(Toggled::False));
    let unchecked = expanded(r#"{"type":"Stack","props":{"accessibilityRole":"checkbox"}}"#);
    assert_eq!(only(&unchecked).toggled(), None);
    let tab = expanded(
        r#"{"type":"Stack","props":{"accessibilityRole":"tab","accessibilityState":{"selected":true,"disabled":true},"accessibilityValue":"1 of 3"}}"#,
    );
    let t = only(&tab);
    assert_eq!(
        (t.role(), t.is_selected(), t.is_disabled(), t.value()),
        (Role::Tab, Some(true), true, Some("1 of 3"))
    );
    let checked_link = expanded(
        r#"{"type":"Text","props":{"value":"x","accessibilityRole":"link","accessibilityState":{"checked":true}}}"#,
    );
    assert_eq!(
        only(&checked_link).toggled(),
        None,
        "checked only with checkbox or radio"
    );
    let roles = [
        ("button", Role::Button),
        ("header", Role::Heading),
        ("image", Role::Image),
        ("progressbar", Role::ProgressIndicator),
        ("adjustable", Role::Slider),
        ("alert", Role::Alert),
        ("link", Role::Link),
    ];
    for (name, role) in roles {
        let update = expanded(&format!(
            r#"{{"type":"Stack","props":{{"accessibilityRole":"{name}"}}}}"#
        ));
        assert_eq!(only(&update).role(), role, "{name}");
    }
    let image =
        expanded(r#"{"type":"Image","props":{"src":"assets/a.png","accessibilityValue":"A cat"}}"#);
    assert_eq!(
        (only(&image).role(), only(&image).value()),
        (Role::Image, Some("A cat"))
    );
    let date = expanded(r#"{"type":"DateText","props":{"style":"clock"}}"#);
    assert_eq!(only(&date).label(), Some("12:00"));
}

#[test]
fn a_node_with_a_state_or_value_but_no_role_is_a_group_read_as_what_it_holds() {
    let update = expanded(
        r#"{"type":"Stack","props":{"accessibilityValue":"3 of 5"},"children":[{"type":"Text","props":{"value":"Step"}}]}"#,
    );
    let g = only(&update);
    assert_eq!(
        (g.role(), g.label(), g.value(), g.children().len()),
        (Role::Group, Some("Step"), Some("3 of 5"), 0)
    );
}

#[test]
fn a_node_with_nothing_to_read_still_tells_its_role() {
    let update = expanded(r#"{"type":"Overlay","props":{"accessibilityRole":"image"}}"#);
    let o = only(&update);
    assert_eq!((o.role(), o.label()), (Role::Image, None));
}

const CONTROLS: &str = r#"{"type":"Stack","props":{},"children":[
    {"type":"Button","key":"go","props":{"label":"Go"},"handlers":{"onPress":"h"}},
    {"type":"Slider","key":"v","props":{"value":3,"min":0,"max":10},"handlers":{"onChange":"h"}},
    {"type":"TextField","key":"f","props":{"value":""},"handlers":{"onChange":"h"}},
    {"type":"Button","key":"off","props":{"label":"Off"}},
    {"type":"Text","key":"t","props":{"value":"Hi"}}]}"#;

fn root(json: &str) -> RenderNode {
    RenderNode::new(
        &validate(Slot::Expanded, json, Mode::Production)
            .unwrap()
            .root
            .unwrap(),
    )
}

fn path(name: &str) -> Vec<Identity> {
    vec![Identity::Key(name.into())]
}

/// The control with the keyboard focus is UI Automation's focus; with none, the window.
#[test]
fn the_focused_control_is_focused() {
    let root = root(CONTROLS);
    let arranged = Arranger::new(&Fake, &Fake, 0.0).arrange(
        &root,
        Rect::new(0.0, 0.0, 300.0, 200.0),
        Placement::new(Cross::Start, Cross::Start),
        false,
    );
    let focused = |focus: Option<&[Identity]>| {
        tree(
            &Island {
                compact: None,
                expanded: Some((&root, &arranged)),
                focus,
                scale: 1.0,
                dots: None,
                announcement: None,
                selection: None,
            },
            &Fake,
            &HostText::new(&[]),
            0.0,
        )
        .focus
    };
    assert_eq!(focused(Some(&path("f"))), node_id(&path("f")));
    assert_eq!(focused(None), WINDOW);
    assert_eq!(focused(Some(&path("gone"))), WINDOW, "not an element");
}

/// Each control that takes input offers what Narrator may do with it; one that doesn't, nothing.
#[test]
fn controls_offer_their_actions() {
    let update = expanded(CONTROLS);
    let actions = |name: &str| {
        let n = node(&update, node_id(&path(name)));
        [
            Action::Click,
            Action::Focus,
            Action::SetValue,
            Action::Increment,
            Action::Decrement,
        ]
        .map(|a| n.supports_action(a))
    };
    assert_eq!(actions("go"), [true, true, false, false, false]);
    assert_eq!(actions("v"), [true, true, true, true, true]);
    assert_eq!(actions("f"), [true, true, true, false, false]);
    assert_eq!(actions("off"), [false; 5]);
    assert_eq!(actions("t"), [false; 5], "a text isn't a control");
}

fn asked(action: Action, target: &str, data: Option<ActionData>) -> ActionRequest {
    ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: node_id(&path(target)),
        data,
    }
}

/// What Narrator asks of a control, as the controls take it.
#[test]
fn narrators_actions_are_the_controls_requests() {
    let root = root(CONTROLS);
    let ask = |action, target, data| request(&root, &asked(action, target, data));
    assert_eq!(
        ask(Action::Click, "go", None),
        Some((path("go"), Request::Press))
    );
    assert_eq!(
        ask(Action::Focus, "f", None),
        Some((path("f"), Request::Focus))
    );
    assert_eq!(
        ask(Action::Increment, "v", None),
        Some((path("v"), Request::Step(true)))
    );
    assert_eq!(
        ask(Action::Decrement, "v", None),
        Some((path("v"), Request::Step(false)))
    );
    assert_eq!(
        ask(Action::SetValue, "v", Some(ActionData::NumericValue(4.0))),
        Some((path("v"), Request::Number(4.0)))
    );
    assert_eq!(
        ask(Action::SetValue, "f", Some(ActionData::Value("Hi".into()))),
        Some((path("f"), Request::Text("Hi".into())))
    );
    assert_eq!(
        ask(Action::SetValue, "f", None),
        None,
        "a value without one"
    );
    assert_eq!(ask(Action::ScrollIntoView, "go", None), None);
    assert_eq!(ask(Action::Click, "off", None), None, "takes no input");
    assert_eq!(ask(Action::Click, "t", None), None, "not a control");
}

/// A list holds only the rows under it; what follows it is the window's again.
#[test]
fn what_follows_a_list_is_outside_it() {
    let update = expanded(
        r#"{"type":"Stack","props":{},"children":[
            {"type":"List","key":"l","props":{},"children":[{"type":"Text","props":{"value":"A"}}]},
            {"type":"Text","key":"after","props":{"value":"B"}}]}"#,
    );
    let read: Vec<_> = elements(&update).iter().map(|n| n.role()).collect();
    assert_eq!(read, [Role::List, Role::Label]);
    assert_eq!(node(&update, node_id(&path("after"))).label(), Some("B"));
}

fn dots() -> PageDots {
    PageDots::new(&VisiblePlugins {
        page: Some("b".into()),
        pages: vec!["a".into(), "b".into(), "c".into()],
        ..VisiblePlugins::default()
    })
    .unwrap()
}

/// The page dots are buttons under the panel, read as their page of all, the visible one
/// selected (spec §9.2, §19).
#[test]
fn the_page_dots_are_buttons_read_as_their_page() {
    let dots = dots();
    let panel = Rect::new(0.0, 0.0, 200.0, 100.0);
    let update = tree(
        &Island {
            compact: None,
            expanded: None,
            focus: None,
            scale: 1.0,
            dots: Some((&dots, panel)),
            announcement: None,
            selection: None,
        },
        &Fake,
        &HostText::new(&[]),
        0.0,
    );
    assert_eq!(
        node(&update, WINDOW).children(),
        [dot_id(0), dot_id(1), dot_id(2)]
    );
    for (i, rect) in dots.rects(panel).into_iter().enumerate() {
        let button = node(&update, dot_id(i));
        assert_eq!(button.role(), Role::Button);
        assert_eq!(
            button.label(),
            Some(dots.label(i, &HostText::new(&[])).as_str())
        );
        assert_eq!(button.is_selected(), (i == 1).then_some(true));
        assert!(button.supports_action(Action::Click));
        let b = button.bounds().unwrap();
        assert_eq!(
            (b.x0, b.y0, b.x1, b.y1),
            (rect.x, rect.y, rect.max_x(), rect.max_y())
        );
    }
}

/// Clicking a dot with Narrator names its page; nothing else is a dot.
#[test]
fn narrator_clicks_a_page_dot() {
    let click = |target, action| ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: target,
        data: None,
    };
    assert_eq!(dot(&click(dot_id(2), Action::Click)), Some(2));
    assert_eq!(dot(&click(dot_id(0), Action::Click)), Some(0));
    assert_eq!(dot(&click(dot_id(1), Action::Focus)), None);
    assert_eq!(dot(&click(announcement_id(1), Action::Click)), None);
    assert_eq!(dot(&click(COMPACT, Action::Click)), None);
    assert_eq!(dot(&click(node_id(&path("go")), Action::Click)), None);
    // As many dots as a u16 counts, then the elements' ids.
    let last = dot_id(u16::MAX as usize);
    assert_eq!(dot(&click(last, Action::Click)), Some(u16::MAX as usize));
    assert_eq!(dot(&click(NodeId(last.0 + 1), Action::Click)), None);
}

/// An alert's text is a live region, which Narrator reads when it appears (spec §9.4 item 7,
/// §19); each announcement's is a new node, so the same text is read again.
#[test]
fn an_announcement_is_a_new_live_region_each_time() {
    let island = |n| {
        tree(
            &Island {
                compact: None,
                expanded: None,
                focus: None,
                scale: 1.0,
                dots: None,
                announcement: Some(("Timer done", n)),
                selection: None,
            },
            &Fake,
            &HostText::new(&[]),
            0.0,
        )
    };
    let (first, second) = (island(1), island(2));
    assert_ne!(announcement_id(1), announcement_id(2));
    assert_eq!(announcement_id(1), announcement_id(3));
    assert_eq!(node(&first, WINDOW).children(), [announcement_id(1)]);
    assert_eq!(node(&second, WINDOW).children(), [announcement_id(2)]);
    let live = node(&first, announcement_id(1));
    assert_eq!(
        (live.role(), live.label(), live.live()),
        (Role::Label, Some("Timer done"), Some(Live::Assertive))
    );
    assert!(
        [announcement_id(1), announcement_id(2)]
            .iter()
            .all(|id| id.0 > COMPACT.0 && id.0 < dot_id(0).0)
    );
}

/// The tree for a text field holding `value`, focused with `selection`, and the field's node.
fn field(value: &str, selection: Option<(usize, usize)>) -> (TreeUpdate, NodeId) {
    field_showing(
        value,
        selection.map(|(anchor, caret)| (value.to_owned(), anchor, caret)),
    )
}

/// The tree for a text field holding `value`, focused showing `selection`'s text with its
/// selection, and the field's node.
fn field_showing(value: &str, selection: Option<(String, usize, usize)>) -> (TreeUpdate, NodeId) {
    let json = format!(
        r#"{{"type":"Stack","props":{{}},"children":[{{"type":"TextField","key":"f","props":{{"value":{}}},"handlers":{{"onChange":"h"}}}}]}}"#,
        serde_json::to_string(value).unwrap()
    );
    let root = root(&json);
    let arranged = Arranger::new(&Fake, &Fake, 0.0).arrange(
        &root,
        Rect::new(0.0, 0.0, 300.0, 200.0),
        Placement::new(Cross::Start, Cross::Start),
        false,
    );
    let update = tree(
        &Island {
            compact: None,
            expanded: Some((&root, &arranged)),
            focus: Some(&path("f")),
            scale: 1.0,
            dots: None,
            announcement: None,
            selection,
        },
        &Fake,
        &HostText::new(&[]),
        0.0,
    );
    (update, node_id(&path("f")))
}

/// The field's text runs.
fn runs(update: &TreeUpdate, field: NodeId) -> Vec<&Node> {
    node(update, field)
        .children()
        .iter()
        .map(|&id| node(update, id))
        .collect()
}

#[test]
fn a_text_fields_text_is_a_run_of_its_clusters_and_words() {
    let (update, f) = field("Ada lovelace", None);
    let runs = runs(&update, f);
    assert_eq!(runs.len(), 1);
    let run = runs[0];
    assert_eq!(run.role(), Role::TextRun);
    assert_eq!(run.value(), Some("Ada lovelace"));
    assert_eq!(run.character_lengths(), [1; 12]);
    assert_eq!(run.word_starts(), [0, 4]);
    assert_eq!(run.bounds(), node(&update, f).bounds(), "the field's box");
    assert_eq!(node(&update, f).text_selection(), None, "none told");
}

#[test]
fn a_cluster_is_one_character_and_one_too_long_for_a_length_its_characters() {
    let (update, f) = field("e\u{301}\u{1F44D}\u{1F3FD}", None);
    assert_eq!(runs(&update, f)[0].character_lengths(), [3, 8]);
    let zalgo = format!("a{}", "\u{301}".repeat(200));
    let (update, f) = field(&zalgo, None);
    let lengths = runs(&update, f)[0].character_lengths().to_vec();
    assert_eq!(lengths.len(), 201);
    assert_eq!(lengths[..2], [1, 2]);
}

#[test]
fn text_past_255_characters_goes_on_in_the_next_run() {
    let (update, f) = field(&"ab ".repeat(100), Some((3, 300)));
    let runs = runs(&update, f);
    let lengths: Vec<usize> = runs.iter().map(|r| r.character_lengths().len()).collect();
    assert_eq!(lengths, [255, 45]);
    assert_eq!(runs[1].value(), Some("ab ".repeat(15).as_str()));
    assert_eq!(
        runs[1].word_starts(),
        (0..15).map(|w| w * 3).collect::<Vec<u8>>()
    );
    assert_ne!(
        node_id(&path("f")),
        update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::TextRun)
            .unwrap()
            .0
    );
    let run = node(&update, f).children()[1];
    let end = TextPosition {
        node: run,
        character_index: 45,
    };
    assert_eq!(
        node(&update, f).text_selection(),
        Some(&TextSelection {
            anchor: TextPosition {
                node: node(&update, f).children()[0],
                character_index: 3,
            },
            focus: end
        }),
        "the end, in the last run"
    );
}

#[test]
fn an_empty_field_has_an_empty_run_for_its_caret() {
    let (update, f) = field("", Some((0, 0)));
    let runs = runs(&update, f);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].value(), Some(""));
    assert!(runs[0].character_lengths().is_empty());
    let start = TextPosition {
        node: node(&update, f).children()[0],
        character_index: 0,
    };
    assert_eq!(
        node(&update, f).text_selection(),
        Some(&TextSelection {
            anchor: start,
            focus: start
        })
    );
}

#[test]
fn the_focused_fields_selection_is_told_in_characters() {
    let (update, f) = field("e\u{301}tre", Some((7, 0)));
    let run = node(&update, f).children()[0];
    assert_eq!(
        node(&update, f).text_selection(),
        Some(&TextSelection {
            anchor: TextPosition {
                node: run,
                character_index: 4
            },
            focus: TextPosition {
                node: run,
                character_index: 0
            },
        })
    );
    let full = "a".repeat(255);
    let (update, f) = field(&full, Some((255, 255)));
    assert_eq!(runs(&update, f).len(), 1);
    assert_eq!(
        node(&update, f)
            .text_selection()
            .map(|s| s.focus.character_index),
        Some(255),
        "at the end of a full run"
    );
}

#[test]
fn the_focused_fields_runs_hold_the_text_it_shows() {
    // Typed ahead of the plugin's value, with an IME composing `日本` after it: the runs and
    // the selection both count in what the field shows.
    let (update, f) = field_showing("Ada", Some(("Ada 日本".into(), 10, 10)));
    let runs = runs(&update, f);
    assert_eq!(runs[0].value(), Some("Ada 日本"));
    assert_eq!(runs[0].character_lengths(), [1, 1, 1, 1, 3, 3]);
    let end = TextPosition {
        node: node(&update, f).children()[0],
        character_index: 6,
    };
    assert_eq!(
        node(&update, f).text_selection(),
        Some(&TextSelection {
            anchor: end,
            focus: end
        })
    );
}

#[test]
fn a_field_without_the_focus_tells_no_selection() {
    let root = root(CONTROLS);
    let arranged = Arranger::new(&Fake, &Fake, 0.0).arrange(
        &root,
        Rect::new(0.0, 0.0, 300.0, 200.0),
        Placement::new(Cross::Start, Cross::Start),
        false,
    );
    let update = tree(
        &Island {
            compact: None,
            expanded: Some((&root, &arranged)),
            focus: Some(&path("go")),
            scale: 1.0,
            dots: None,
            announcement: None,
            selection: Some(("typed".into(), 0, 0)),
        },
        &Fake,
        &HostText::new(&[]),
        0.0,
    );
    let f = node_id(&path("f"));
    assert_eq!(runs(&update, f).len(), 1, "its text is still read");
    assert_ne!(
        runs(&update, f)[0].value(),
        Some("typed"),
        "not the focused one's"
    );
    assert_eq!(node(&update, f).text_selection(), None);
}

/// What a list holds scrolls into view when Narrator asks; the list and what is outside it don't.
#[test]
fn what_a_list_holds_scrolls_into_view() {
    let json = r#"{"type":"Stack","props":{},"children":[
        {"type":"List","key":"l","props":{},"children":[
            {"type":"Stack","key":"row","props":{},"children":[{"type":"Text","key":"t","props":{"value":"A"}}]}]},
        {"type":"Text","key":"after","props":{"value":"B"}}]}"#;
    let update = expanded(json);
    let row = vec![Identity::Key("l".into()), Identity::Key("row".into())];
    let mut text = row.clone();
    text.push(Identity::Key("t".into()));
    let scrolls =
        |path: &[Identity]| node(&update, node_id(path)).supports_action(Action::ScrollIntoView);
    assert!(scrolls(&text), "in a row");
    assert!(!scrolls(&path("l")), "the list");
    assert!(!scrolls(&path("after")), "after it");

    let root = root(json);
    let asked_of = |path: &[Identity], action| ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: node_id(path),
        data: None,
    };
    assert_eq!(
        scroll_target(&root, &asked_of(&text, Action::ScrollIntoView)),
        Some(text.clone())
    );
    assert_eq!(scroll_target(&root, &asked_of(&text, Action::Click)), None);
    assert_eq!(
        scroll_target(&root, &asked_of(&path("gone"), Action::ScrollIntoView)),
        None
    );
}
