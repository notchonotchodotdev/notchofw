//! What UI Automation is told of an island window (spec §19, ADR 0025): an AccessKit tree, which
//! `accesskit_windows` serves to Narrator, and what Narrator asks of the controls. The compact
//! slots are one element, read as `compact_summary`; the expanded slot is read element by element
//! from notcho-hostkit's model (`elements::all_elements`), where the arranged tree put each, its
//! controls with their state and actions, and the one with the keyboard focus focused.

use std::hash::{DefaultHasher, Hash, Hasher};

use accesskit::{
    Action, ActionData, ActionRequest, Affine, HasPopup, Node, NodeId, Rect as Bounds, Role,
    Toggled, TreeId, TreeInfo, TreeUpdate,
};
use notcho_hostkit::arrange::Arranged;
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::elements::{self, Element, all_elements};
use notcho_hostkit::geometry::Rect;
use notcho_hostkit::interact::{Path, Request, located};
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
    /// The expanded slot's control with the keyboard focus.
    pub focus: Option<&'a [Identity]>,
    /// Physical pixels a point (the monitor's scale).
    pub scale: f64,
}

/// The whole tree for an island window, as AccessKit takes it: every node, and the focused
/// control, else the window.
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
    let mut focus = WINDOW;
    if let Some((root, arranged)) = island.expanded {
        // A list holds its rows; every other element is the window's.
        let mut lists: Vec<(Path, usize)> = Vec::new();
        let mut placed = Vec::new();
        let found = all_elements(root, arranged, formatter, now);
        // Each element's node is in the tree it was found in.
        let found = found
            .into_iter()
            .filter_map(|e| Some((located(root, arranged, &e.path)?.0, e)));
        for (node, element) in found {
            lists.retain(|(list, _)| element.path.starts_with(list));
            let id = node_id(&element.path);
            if island.focus == Some(element.path.as_slice()) {
                focus = id;
            }
            placed.push((id, lists.last().map(|&(_, i)| i)));
            if element.role == elements::Role::List {
                lists.push((element.path.clone(), nodes.len()));
            }
            nodes.push((id, accessible(&element, node)));
        }
        for (id, list) in placed {
            match list {
                Some(i) => nodes[i].1.push_child(id),
                None => window.push_child(id),
            }
        }
    }
    nodes.push((WINDOW, window));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(WINDOW)),
        tree_id: TreeId::ROOT,
        focus,
    }
}

/// One element as UI Automation knows it.
fn accessible(element: &Element, node: &RenderNode) -> Node {
    let role = match &element.role {
        elements::Role::Label => Role::Label,
        elements::Role::Image => Role::Image,
        elements::Role::ProgressBar => Role::ProgressIndicator,
        elements::Role::List => Role::List,
        elements::Role::Group if matches!(node.component, Component::Image(_)) => Role::Image,
        elements::Role::Group => Role::Group,
        elements::Role::Plugin(role) => role_of(*role),
        elements::Role::Control => control_role(&node.component),
    };
    let mut accessible = Node::new(role);
    accessible.set_bounds(bounds(element.rect));
    if let Some(label) = &element.label {
        accessible.set_label(label.as_str());
    }
    if let Some(value) = &element.value {
        accessible.set_value(value.as_str());
    }
    if let Some(progress) = element.progress {
        accessible.set_numeric_value(progress);
        accessible.set_min_numeric_value(0.0);
        accessible.set_max_numeric_value(1.0);
    }
    match &node.component {
        Component::Toggle(toggle) => accessible.set_toggled(Toggled::from(toggle.value)),
        Component::Slider(slider) => {
            accessible.set_numeric_value(slider.value);
            accessible.set_min_numeric_value(slider.min);
            accessible.set_max_numeric_value(slider.max);
            if let Some(step) = slider.step {
                accessible.set_numeric_value_step(step);
            }
        }
        Component::TextField(field) if element.value.is_none() => {
            accessible.set_value(field.value.as_str());
        }
        // A menu's items are in its popup, which it opens.
        Component::Menu(_) => accessible.set_has_popup(HasPopup::Menu),
        _ => {}
    }
    let checked = node.accessibility.state.checked;
    if let (Role::CheckBox | Role::RadioButton, Some(checked)) = (role, checked) {
        accessible.set_toggled(Toggled::from(checked));
    }
    if element.selected {
        accessible.set_selected(true);
    }
    if element.dimmed {
        accessible.set_disabled();
    } else if node.is_control() {
        accessible.add_action(Action::Focus);
        accessible.add_action(Action::Click);
        if let Component::Slider(_) = node.component {
            accessible.add_action(Action::SetValue);
            accessible.add_action(Action::Increment);
            accessible.add_action(Action::Decrement);
        }
        if let Component::TextField(_) = node.component {
            accessible.add_action(Action::SetValue);
        }
    }
    accessible
}

/// What Narrator asks of the expanded slot's `root`: the control it targets and what for; none
/// for an element that isn't a control taking input, or an action the controls don't take.
pub fn request(root: &RenderNode, action: &ActionRequest) -> Option<(Path, Request)> {
    let path = root
        .focus_order()
        .into_iter()
        .find(|path| node_id(path) == action.target_node)?;
    let request = match (action.action, &action.data) {
        (Action::Click, _) => Request::Press,
        (Action::Focus, _) => Request::Focus,
        (Action::Increment, _) => Request::Step(true),
        (Action::Decrement, _) => Request::Step(false),
        (Action::SetValue, Some(ActionData::NumericValue(value))) => Request::Number(*value),
        (Action::SetValue, Some(ActionData::Value(text))) => Request::Text(text.to_string()),
        _ => return None,
    };
    Some((path, request))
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

/// A control's own role.
fn control_role(component: &Component) -> Role {
    match component {
        Component::Toggle(_) => Role::Switch,
        Component::Slider(_) => Role::Slider,
        Component::TextField(_) => Role::TextInput,
        _ => Role::Button,
    }
}

/// A node's id from its identities from the root down: the same node keeps it from tree to tree,
/// so Narrator stays on it. 0 and 1 are the window's and the compact slots'.
pub fn node_id(path: &[Identity]) -> NodeId {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    NodeId(hasher.finish().max(2))
}

fn bounds(r: Rect) -> Bounds {
    Bounds::new(r.x, r.y, r.max_x(), r.max_y())
}
