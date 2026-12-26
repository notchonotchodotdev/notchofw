//! What assistive technology finds in a laid-out slot besides its controls (spec §19): each text,
//! chart and progress view, and each node the plugin describes, where it is drawn.

mod common;

use common::{Words, arranged, r, tree};
use notcho_hostkit::elements::{Element, Role, elements};
use notcho_hostkit::render::Identity;
use notcho_protocol::component::AccessibilityRole;

fn found(json: &str) -> Vec<Element> {
    let node = tree(json);
    elements(&node, &arranged(&node), &Words, 90.0)
}

fn element(
    path: Vec<Identity>,
    rect: notcho_hostkit::geometry::Rect,
    role: Role,
    label: Option<&str>,
) -> Element {
    Element {
        path,
        rect,
        role,
        label: label.map(Into::into),
        value: None,
        selected: false,
        dimmed: false,
        progress: None,
    }
}

#[test]
fn each_text_is_read_where_it_is_drawn_and_containers_are_not_elements() {
    assert_eq!(
        found(
            r#"{"type":"Stack","props":{},"children":[{"type":"Text","key":"t","props":{"value":"Hi"}},
                {"type":"Stack","props":{},"children":[{"type":"DateText","props":{"style":"clock"}}]}]}"#
        ),
        [
            element(
                vec![Identity::Key("t".into())],
                r(0.0, 0.0, 16.0, 20.0),
                Role::Label,
                Some("Hi")
            ),
            element(
                vec![Identity::Position(1), Identity::Position(0)],
                r(0.0, 20.0, 24.0, 20.0),
                Role::Label,
                Some("t90")
            ),
        ]
    );
}

#[test]
fn icons_images_and_controls_are_left_to_the_host_or_unread() {
    assert!(
        found(
            r#"{"type":"Stack","props":{},"children":[{"type":"Icon","props":{"name":"play"}},
                {"type":"Image","props":{"src":"assets/a.png"}},
                {"type":"Button","props":{"label":"Go"},"handlers":{"onPress":"1"}},
                {"type":"Pressable","props":{},"handlers":{"onPress":"2"},"children":[{"type":"Text","props":{"value":"In"}}]},
                {"type":"Text","props":{"value":"Gone","accessibilityHidden":true}},
                {"type":"Stack","props":{"accessibilityHidden":true},"children":[{"type":"Text","props":{"value":"Gone"}}]}]}"#
        )
        .is_empty()
    );
}

#[test]
fn a_described_node_is_one_element_read_as_what_it_holds() {
    let all = found(
        r#"{"type":"Stack","props":{},"children":[{"type":"Stack","props":{"accessibilityRole":"tab",
            "accessibilityState":{"selected":true,"disabled":true},"accessibilityValue":"2 of 3"},
            "children":[{"type":"Text","props":{"value":"Inbox"}},{"type":"Text","props":{"value":"4"}}]}]}"#,
    );
    assert_eq!(
        all,
        [Element {
            value: Some("2 of 3".into()),
            selected: true,
            dimmed: true,
            ..element(
                vec![Identity::Position(0)],
                r(0.0, 0.0, 40.0, 40.0),
                Role::Plugin(AccessibilityRole::Tab),
                Some("Inbox, 4")
            )
        }]
    );
    let image =
        found(r#"{"type":"Image","props":{"src":"assets/a.png","accessibilityValue":"A cat"}}"#);
    assert_eq!(
        image,
        [Element {
            value: Some("A cat".into()),
            ..element(vec![], r(0.0, 0.0, 30.0, 20.0), Role::Group, None)
        }]
    );
}

#[test]
fn a_sparkline_is_an_image_valued_by_its_range_and_last_value() {
    let all = found(
        r#"{"type":"Stack","props":{},"children":[{"type":"Sparkline","props":{"values":[3,9,1.5]}},
            {"type":"Sparkline","props":{"values":[1],"accessibilityValue":"Steady"}},
            {"type":"Sparkline","props":{"values":[]}}]}"#,
    );
    let values: Vec<_> = all
        .iter()
        .map(|e| (e.role.clone(), e.value.clone()))
        .collect();
    assert_eq!(
        values,
        [
            (
                Role::Image,
                Some("Lowest n1.5, highest n9, last n1.5".into())
            ),
            (Role::Group, Some("Steady".into())),
            (Role::Image, None),
        ]
    );
}

#[test]
fn a_progress_view_says_how_far_along_it_is() {
    let all = found(
        r#"{"type":"Stack","props":{},"children":[{"type":"ProgressBar","props":{"value":0.5}},
            {"type":"ProgressRing","props":{}}]}"#,
    );
    let progress: Vec<_> = all.iter().map(|e| (e.role.clone(), e.progress)).collect();
    assert_eq!(
        progress,
        [(Role::ProgressBar, Some(0.5)), (Role::ProgressBar, None)]
    );
}
