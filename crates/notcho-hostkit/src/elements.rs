//! What assistive technology finds in a laid-out slot besides its controls (spec §19), for a host
//! that draws the slot itself and must tell its screen reader where each part is: each text,
//! chart and progress view, and each node the plugin describes, read as what it holds. A control
//! is the host's native one, read as itself (`RenderNode::spoken_text`, `accessibility_description`).
//! A host that draws its controls too (Windows, whose AccessKit tree `hosts/windows/src/access.rs`
//! builds from this model) reads them and its lists as elements as well (`all_elements`).

use notcho_protocol::component::{AccessibilityRole, Component};

use crate::arrange::Arranged;
use crate::date_text::TextFormatter;
use crate::geometry::Rect;
use crate::host_text::HostText;
use crate::render::{Identity, RenderNode};

/// What an element is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// A `Text` or `DateText`.
    Label,
    /// A `Sparkline`.
    Image,
    /// A `ProgressBar` or `ProgressRing`.
    ProgressBar,
    /// A node the plugin describes without a role: one element read as what it holds.
    Group,
    /// The plugin's `accessibilityRole`.
    Plugin(AccessibilityRole),
    /// A control without a plugin's role, read as its component (`all_elements` only).
    Control,
    /// A `List`, holding the elements under it (`all_elements` only).
    List,
}

/// One element, where its node is drawn (its padding box), slot-local.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    /// The node's identities from the slot's root down.
    pub path: Vec<Identity>,
    pub rect: Rect,
    pub role: Role,
    /// What it reads (`spoken_text`).
    pub label: Option<String>,
    pub value: Option<String>,
    pub selected: bool,
    pub dimmed: bool,
    /// How full a progress view is, 0–1; `None` when indeterminate or not one.
    pub progress: Option<f64>,
}

/// `node`'s elements in tree order, outside `accessibilityHidden` subtrees.
pub fn elements(
    node: &RenderNode,
    arranged: &Arranged,
    formatter: &dyn TextFormatter,
    text: &HostText,
    now: f64,
) -> Vec<Element> {
    let reading = Reading {
        formatter,
        text,
        now,
        controls: false,
    };
    let mut found = Vec::new();
    walk(node, arranged, &reading, &mut Vec::new(), &mut found);
    found
}

/// `node`'s elements in tree order with its controls and lists, for a host that draws its controls
/// itself: each control one element read as what it holds, dimmed while it takes no input.
pub fn all_elements(
    node: &RenderNode,
    arranged: &Arranged,
    formatter: &dyn TextFormatter,
    text: &HostText,
    now: f64,
) -> Vec<Element> {
    let reading = Reading {
        formatter,
        text,
        now,
        controls: true,
    };
    let mut found = Vec::new();
    walk(node, arranged, &reading, &mut Vec::new(), &mut found);
    found
}

/// How elements are read: in the locale's words at `now`, with the controls or without.
struct Reading<'a> {
    formatter: &'a dyn TextFormatter,
    text: &'a HostText,
    now: f64,
    controls: bool,
}

fn walk(
    node: &RenderNode,
    at: &Arranged,
    reading: &Reading,
    path: &mut Vec<Identity>,
    found: &mut Vec<Element>,
) {
    let (formatter, now, controls) = (reading.formatter, reading.now, reading.controls);
    if node.accessibility.hidden || (node.is_control() && !controls) {
        return;
    }
    let element = |role, value, progress| Element {
        path: path.clone(),
        rect: at.frame,
        role,
        label: node.spoken_text(formatter, now),
        value,
        selected: false,
        dimmed: false,
        progress,
    };
    let control = node.is_control();
    if let Some(description) = node.accessibility_description() {
        let own = if control { Role::Control } else { Role::Group };
        found.push(Element {
            selected: description.selected,
            dimmed: description.dimmed || (control && !node.is_enabled()),
            ..element(
                description.role.map_or(own, Role::Plugin),
                description.value,
                None,
            )
        });
        return;
    }
    if control {
        found.push(Element {
            dimmed: !node.is_enabled(),
            ..element(Role::Control, None, None)
        });
        return;
    }
    if controls && matches!(node.component, Component::List(_)) {
        // Its rows are read one by one, not as its name.
        found.push(Element {
            label: None,
            ..element(Role::List, None, None)
        });
    }
    match &node.component {
        Component::Text(_) | Component::DateText(_) => found.push(element(Role::Label, None, None)),
        Component::Sparkline(_) => found.push(element(
            Role::Image,
            node.accessibility_value(formatter, reading.text),
            None,
        )),
        Component::ProgressBar(bar) => found.push(element(Role::ProgressBar, None, bar.value)),
        Component::ProgressRing(ring) => {
            found.push(element(Role::ProgressBar, None, ring.value));
        }
        _ => {
            for (child, arranged) in node.children.iter().zip(&at.children) {
                path.push(child.id.clone());
                walk(child, arranged, reading, path, found);
                path.pop();
            }
        }
    }
}
