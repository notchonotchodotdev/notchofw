//! What UI Automation is told of an island window (spec §19, ADR 0025): an AccessKit tree, which
//! `accesskit_windows` serves to Narrator, and what Narrator asks of the controls. The compact
//! slots are one element, read as `compact_summary`; the expanded slot is read element by element
//! from notcho-hostkit's model (`elements::all_elements`), where the arranged tree put each, its
//! controls with their state and actions, and the one with the keyboard focus focused. The page
//! dots under the open panel are buttons, and an alert's text a live region Narrator reads. A
//! text field's text is in text runs, a grapheme cluster a character, so Narrator reads it by
//! character and word, and the focused field's selection and caret are told in them. What a list
//! holds scrolls into view when Narrator asks.

use std::hash::{DefaultHasher, Hash, Hasher};

use accesskit::{
    Action, ActionData, ActionRequest, Affine, HasPopup, Live, Node, NodeId, Rect as Bounds, Role,
    TextPosition, TextSelection, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use notcho_hostkit::arrange::Arranged;
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::elements::{self, Element, all_elements};
use notcho_hostkit::geometry::Rect;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::interact::{Path, Request, located};
use notcho_hostkit::page_dots::PageDots;
use notcho_hostkit::render::{Identity, RenderNode};
use notcho_hostkit::text_edit::{boundaries, word_starts};
use notcho_protocol::component::{AccessibilityRole, Component};

/// The window's node; it holds the slots'.
pub const WINDOW: NodeId = NodeId(0);
/// The compact slots' one element.
pub const COMPACT: NodeId = NodeId(1);
/// The live regions an alert's text is read from, one after the other.
const ANNOUNCEMENTS: u64 = 2;
/// The first page dot's; the dots follow it.
const FIRST_DOT: u64 = ANNOUNCEMENTS + 2;
/// The elements' ids start past every page dot's.
const FIRST_ELEMENT: u64 = FIRST_DOT + u16::MAX as u64 + 1;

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
    /// The page dots under the open panel, and the panel's frame.
    pub dots: Option<(&'a PageDots, Rect)>,
    /// The last alert's text to read, kept until the next, and how many came before.
    pub announcement: Option<(&'a str, u64)>,
    /// The focused text field's text as it shows it, with the IME's composition, and its
    /// selection: where it started and where the caret is, byte offsets into that text
    /// (`Controls::text_selection`).
    pub selection: Option<(String, usize, usize)>,
}

/// The whole tree for an island window, as AccessKit takes it: every node, and the focused
/// control, else the window.
pub fn tree(
    island: &Island,
    formatter: &dyn TextFormatter,
    text: &HostText,
    now: f64,
) -> TreeUpdate {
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
        let found = all_elements(root, arranged, formatter, text, now);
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
            let list = lists.last().map(|&(_, i)| i);
            placed.push((id, list));
            if element.role == elements::Role::List {
                lists.push((element.path.clone(), nodes.len()));
            }
            let mut accessible = accessible(&element, node);
            if list.is_some() {
                // The list scrolls it into view (`Scrolls::scroll_into_view`).
                accessible.add_action(Action::ScrollIntoView);
            }
            if let Component::TextField(field) = &node.component {
                let path = &element.path;
                let shown = (island.focus == Some(path.as_slice()))
                    .then_some(island.selection.as_ref())
                    .flatten();
                // The runs hold what the field shows, which the selection counts in.
                let text = shown.map_or(field.value.as_str(), |(text, ..)| text.as_str());
                let characters = characters(text);
                if let Some(&(_, anchor, focus)) = shown {
                    accessible.set_text_selection(TextSelection {
                        anchor: position(path, &characters, anchor),
                        focus: position(path, &characters, focus),
                    });
                }
                let runs = text_runs(text, &characters, element.rect);
                for (i, run) in runs.into_iter().enumerate() {
                    accessible.push_child(run_id(path, i));
                    nodes.push((run_id(path, i), run));
                }
            }
            nodes.push((id, accessible));
        }
        for (id, list) in placed {
            match list {
                Some(i) => nodes[i].1.push_child(id),
                None => window.push_child(id),
            }
        }
    }
    if let Some((dots, panel)) = island.dots {
        for (i, rect) in dots.rects(panel).into_iter().enumerate() {
            let mut button = Node::new(Role::Button);
            button.set_label(dots.label(i, text));
            button.set_bounds(bounds(rect));
            if i == dots.current() {
                button.set_selected(true);
            }
            button.add_action(Action::Click);
            window.push_child(dot_id(i));
            nodes.push((dot_id(i), button));
        }
    }
    if let Some((text, n)) = island.announcement {
        let mut live = Node::new(Role::Label);
        live.set_label(text);
        live.set_live(Live::Assertive);
        window.push_child(announcement_id(n));
        nodes.push((announcement_id(n), live));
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

/// The most characters a text run holds: its word starts are a byte each.
const RUN: usize = u8::MAX as usize;

/// `text`'s characters as its text runs count them: each grapheme cluster, or each code point
/// of one too long for a byte; their byte offsets and lengths.
fn characters(text: &str) -> Vec<(usize, u8)> {
    boundaries(text)
        .windows(2)
        .flat_map(|w| match u8::try_from(w[1] - w[0]) {
            Ok(length) => vec![(w[0], length)],
            Err(_) => text[w[0]..w[1]]
                .char_indices()
                .map(|(i, c)| (w[0] + i, c.len_utf8() as u8))
                .collect(),
        })
        .collect()
}

/// A text field's text runs, in its box `rect`: `RUN` characters each, the last fewer; one,
/// empty, for an empty field's caret.
fn text_runs(text: &str, characters: &[(usize, u8)], rect: Rect) -> Vec<Node> {
    let starts = word_starts(text);
    let chunks: Vec<&[(usize, u8)]> = if characters.is_empty() {
        vec![&[]]
    } else {
        characters.chunks(RUN).collect()
    };
    chunks
        .into_iter()
        .map(|run| {
            let from = run.first().map_or(0, |c| c.0);
            let to = run.last().map_or(0, |c| c.0 + usize::from(c.1));
            let mut node = Node::new(Role::TextRun);
            node.set_bounds(bounds(rect));
            node.set_value(&text[from..to]);
            node.set_character_lengths(run.iter().map(|c| c.1).collect::<Vec<u8>>());
            let words = run
                .iter()
                .enumerate()
                .filter(|(_, c)| starts.contains(&c.0));
            node.set_word_starts(words.map(|(j, _)| j as u8).collect::<Vec<u8>>());
            node
        })
        .collect()
}

/// Where byte `offset` of the text field at `path` is in its runs of `characters`.
fn position(path: &[Identity], characters: &[(usize, u8)], offset: usize) -> TextPosition {
    let k = characters
        .iter()
        .position(|c| c.0 >= offset)
        .unwrap_or(characters.len());
    let run = (k / RUN).min(characters.len().saturating_sub(1) / RUN);
    TextPosition {
        node: run_id(path, run),
        character_index: k - run * RUN,
    }
}

/// The id of text run `run` of the text field at `path`.
fn run_id(path: &[Identity], run: usize) -> NodeId {
    let mut hasher = DefaultHasher::new();
    (path, run).hash(&mut hasher);
    NodeId(hasher.finish().max(FIRST_ELEMENT))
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

/// The node in the expanded slot's `root` Narrator asked to scroll into view; none for another
/// action or a node not there.
pub fn scroll_target(root: &RenderNode, action: &ActionRequest) -> Option<Path> {
    fn find(node: &RenderNode, path: &mut Path, id: NodeId) -> Option<Path> {
        if node_id(path) == id {
            return Some(path.clone());
        }
        node.children.iter().find_map(|child| {
            path.push(child.id.clone());
            let found = find(child, path, id);
            path.pop();
            found
        })
    }
    (action.action == Action::ScrollIntoView)
        .then(|| find(root, &mut Vec::new(), action.target_node))
        .flatten()
}

/// The page dot Narrator clicked, by its place; none for another node or action.
pub fn dot(action: &ActionRequest) -> Option<usize> {
    let index = action.target_node.0.checked_sub(FIRST_DOT)?;
    (action.action == Action::Click && index < FIRST_ELEMENT - FIRST_DOT).then_some(index as usize)
}

/// The live region of announcement `n`: a node new to the tree each time, which Narrator reads
/// even when its text is the last one's.
pub fn announcement_id(n: u64) -> NodeId {
    NodeId(ANNOUNCEMENTS + n % 2)
}

/// Page dot `index`'s id.
pub fn dot_id(index: usize) -> NodeId {
    NodeId(FIRST_DOT + index as u64)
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
/// so Narrator stays on it. The ids below are the window's, the compact slots', the
/// announcements' and the page dots'.
pub fn node_id(path: &[Identity]) -> NodeId {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    NodeId(hasher.finish().max(FIRST_ELEMENT))
}

fn bounds(r: Rect) -> Bounds {
    Bounds::new(r.x, r.y, r.max_x(), r.max_y())
}
