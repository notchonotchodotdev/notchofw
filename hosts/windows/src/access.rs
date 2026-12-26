//! What UI Automation is told of an island window (spec §19, ADR 0025): an AccessKit tree, which
//! `accesskit_windows` serves to Narrator. The compact slots are one element, read as
//! `compact_summary`; the expanded slot is read element by element, each node with its role,
//! name, value and state from notcho-hostkit's accessibility model, where the arranged tree put it.

use std::hash::{DefaultHasher, Hash, Hasher};

use accesskit::{
    Affine, HasPopup, Node, NodeId, Rect as Bounds, Role, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use notcho_hostkit::arrange::Arranged;
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::geometry::Rect;
use notcho_hostkit::render::{Identity, RenderNode};
use notcho_protocol::component::{AccessibilityRole, Component};

/// The window's node; it holds the slots'.
pub const WINDOW: NodeId = NodeId(0);
/// The compact slots' one element.
pub const COMPACT: NodeId = NodeId(1);

/// What one island window shows assistive technology.
pub struct Island<'a> {
    /// The compact slots as read together, and the box around them, in points.
    pub compact: Option<(String, Rect)>,
    /// The expanded slot's tree and where it went, in points.
    pub expanded: Option<(&'a RenderNode, &'a Arranged)>,
    /// Physical pixels a point (the monitor's scale).
    pub scale: f64,
}

/// The whole tree for an island window, as AccessKit takes it: every node, the window focused
/// (its controls take no keyboard focus yet).
pub fn tree(island: &Island, formatter: &dyn TextFormatter, now: f64) -> TreeUpdate {
    let mut nodes = Vec::new();
    let mut window = Node::new(Role::Window);
    window.set_transform(Affine::scale(island.scale));
    if let Some((summary, area)) = &island.compact {
        let mut compact = Node::new(Role::Group);
        compact.set_label(summary.as_str());
        compact.set_bounds(bounds(*area));
        window.push_child(COMPACT);
        nodes.push((COMPACT, compact));
    }
    if let Some((root, arranged)) = island.expanded {
        let mut path = Vec::new();
        let ids = element(root, arranged, &mut path, formatter, now, &mut nodes);
        for id in ids {
            window.push_child(id);
        }
    }
    nodes.push((WINDOW, window));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(WINDOW)),
        tree_id: TreeId::ROOT,
        focus: WINDOW,
    }
}

/// The node's element and its children's, as ids of the nodes it added; none for a hidden
/// subtree. A container that tells nothing of itself isn't an element: its children stand in.
fn element(
    node: &RenderNode,
    arranged: &Arranged,
    path: &mut Vec<Identity>,
    formatter: &dyn TextFormatter,
    now: f64,
    nodes: &mut Vec<(NodeId, Node)>,
) -> Vec<NodeId> {
    if node.accessibility.hidden {
        return Vec::new();
    }
    path.push(node.id.clone());
    let description = node.accessibility_description();
    // A node that tells something of itself is one element, read as what it holds (§19), a group
    // unless it names its role.
    let role = description
        .as_ref()
        .and_then(|d| d.role)
        .map(role_of)
        .or_else(|| own_role(&node.component))
        .or_else(|| description.as_ref().map(|_| Role::Group));
    // Each element but a list is read as what it holds: a `Pressable` as its children's text; a
    // menu's items are in its popup.
    let leaf = role.is_some_and(|r| r != Role::List);
    let children: Vec<NodeId> = if leaf {
        Vec::new()
    } else {
        node.children
            .iter()
            .zip(&arranged.children)
            .flat_map(|(child, a)| element(child, a, path, formatter, now, nodes))
            .collect()
    };
    let Some(role) = role else {
        path.pop();
        return children;
    };
    let id = id(path);
    path.pop();
    let mut element = Node::new(role);
    element.set_bounds(bounds(arranged.frame));
    if let Some(label) = node.spoken_text(formatter, now) {
        element.set_label(label);
    }
    if let Some(value) = node.accessibility_value(formatter) {
        element.set_value(value);
    }
    let checked = node.accessibility.state.checked;
    match &node.component {
        Component::Toggle(toggle) => element.set_toggled(Toggled::from(toggle.value)),
        Component::Slider(slider) => {
            element.set_numeric_value(slider.value);
            element.set_min_numeric_value(slider.min);
            element.set_max_numeric_value(slider.max);
            if let Some(step) = slider.step {
                element.set_numeric_value_step(step);
            }
        }
        Component::TextField(field) if node.accessibility.value.is_none() => {
            element.set_value(field.value.as_str());
        }
        // A menu's items are in its popup, which it opens.
        Component::Menu(_) => element.set_has_popup(HasPopup::Menu),
        Component::ProgressBar(p) => progress(&mut element, p.value),
        Component::ProgressRing(p) => progress(&mut element, p.value),
        _ => {}
    }
    if let (Role::CheckBox | Role::RadioButton, Some(checked)) = (role, checked) {
        element.set_toggled(Toggled::from(checked));
    }
    if description.as_ref().is_some_and(|d| d.selected) {
        element.set_selected(true);
    }
    let dimmed = description.as_ref().is_some_and(|d| d.dimmed);
    if dimmed || (node.is_control() && !node.is_enabled()) {
        element.set_disabled();
    }
    element.set_children(children);
    nodes.push((id, element));
    vec![id]
}

fn progress(element: &mut Node, value: Option<f64>) {
    if let Some(value) = value {
        element.set_numeric_value(value);
        element.set_min_numeric_value(0.0);
        element.set_max_numeric_value(1.0);
    }
}

/// The plugin's `accessibilityRole` as UI Automation knows it.
fn role_of(role: AccessibilityRole) -> Role {
    match role {
        AccessibilityRole::Button => Role::Button,
        AccessibilityRole::Checkbox => Role::CheckBox,
        AccessibilityRole::Radio => Role::RadioButton,
        AccessibilityRole::Tab => Role::Tab,
        AccessibilityRole::Link => Role::Link,
        AccessibilityRole::Header => Role::Heading,
        AccessibilityRole::Image => Role::Image,
        AccessibilityRole::Progressbar => Role::ProgressIndicator,
        AccessibilityRole::Adjustable => Role::Slider,
        AccessibilityRole::Alert => Role::Alert,
    }
}

/// A component's own role; `None` for a container or decoration, which isn't read itself.
fn own_role(component: &Component) -> Option<Role> {
    Some(match component {
        Component::Text(_) | Component::DateText(_) => Role::Label,
        Component::Image(_) | Component::Sparkline(_) => Role::Image,
        Component::Button(_) | Component::Pressable(_) | Component::Menu(_) => Role::Button,
        Component::Toggle(_) => Role::Switch,
        Component::Slider(_) => Role::Slider,
        Component::TextField(_) => Role::TextInput,
        Component::ProgressBar(_) | Component::ProgressRing(_) => Role::ProgressIndicator,
        Component::List(_) => Role::List,
        Component::Stack(_)
        | Component::Overlay(_)
        | Component::Spacer(_)
        | Component::Divider(_)
        | Component::Icon(_)
        | Component::MenuItem(_) => return None,
    })
}

/// A node's id from its identities from the root down: the same node keeps it from tree to tree,
/// so Narrator stays on it. 0 and 1 are the window's and the compact slots'.
fn id(path: &[Identity]) -> NodeId {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    NodeId(hasher.finish().max(2))
}

fn bounds(r: Rect) -> Bounds {
    Bounds::new(r.x, r.y, r.max_x(), r.max_y())
}
