//! What a screen reader reads and where Tab goes (spec §19, §15.2): `NotchoHostKit`'s
//! `Accessibility` and `RenderNode.isEnabled`.

use notcho_protocol::component::{AccessibilityRole, Component};

use crate::date_text::{TextFormatter, date_text};
use crate::render::{Identity, RenderNode};

/// What assistive technology is told of a node besides what it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibilityDescription {
    pub role: Option<AccessibilityRole>,
    pub selected: bool,
    pub dimmed: bool,
    pub value: Option<String>,
}

impl RenderNode {
    /// What a screen reader reads for the node: its `accessibilityLabel`, else its text content (a
    /// `Text`, a `DateText`, a `Button`'s or `Toggle`'s label, a `TextField`'s placeholder), else
    /// its children's, in tree order. Nothing for an `accessibilityHidden` subtree or a node with
    /// no text.
    pub fn spoken_text(&self, formatter: &dyn TextFormatter, now: f64) -> Option<String> {
        if self.accessibility.hidden {
            return None;
        }
        if let Some(label) = &self.accessibility.label {
            return Some(label.clone());
        }
        match &self.component {
            Component::Text(text) => text
                .value
                .clone()
                .or_else(|| text.format.as_ref().map(|f| formatter.format(f))),
            Component::DateText(text) => Some(date_text(text, now, formatter)),
            Component::Button(button) => button.label.clone(),
            Component::Menu(menu) => menu.label.clone(),
            Component::MenuItem(item) => Some(item.label.clone()),
            Component::Toggle(toggle) => Some(toggle.label.clone()),
            Component::TextField(field) => field.placeholder.clone(),
            _ => joined(self.children.iter().map(|c| c.spoken_text(formatter, now))),
        }
    }

    /// The compact slots as a screen reader reads them: one element, the leading slot then the
    /// trailing.
    pub fn compact_summary(
        leading: Option<&RenderNode>,
        trailing: Option<&RenderNode>,
        formatter: &dyn TextFormatter,
        now: f64,
    ) -> Option<String> {
        joined(
            [leading, trailing]
                .into_iter()
                .flatten()
                .map(|n| n.spoken_text(formatter, now)),
        )
    }

    /// What assistive technology is told of the node besides what it reads: its role, whether it
    /// is selected (`selected`, or `checked` on a checkbox or radio), dimmed and its value. `None`
    /// when it is hidden (`accessibilityHidden` wins) or sets none of them. `disabled` dims only a
    /// node that isn't a control: a control reads its own state (spec §10.5).
    pub fn accessibility_description(&self) -> Option<AccessibilityDescription> {
        let a = &self.accessibility;
        if a.hidden || (a.role.is_none() && a.state == Default::default() && a.value.is_none()) {
            return None;
        }
        let checkable = matches!(
            a.role,
            Some(AccessibilityRole::Checkbox | AccessibilityRole::Radio)
        );
        Some(AccessibilityDescription {
            role: a.role,
            selected: a.state.selected == Some(true)
                || (checkable && a.state.checked == Some(true)),
            dimmed: a.state.disabled == Some(true) && !self.is_control(),
            value: a.value.clone(),
        })
    }

    /// The components that take input.
    pub fn is_control(&self) -> bool {
        matches!(
            self.component,
            Component::Button(_)
                | Component::Toggle(_)
                | Component::Slider(_)
                | Component::TextField(_)
                | Component::Pressable(_)
                | Component::Menu(_)
        )
    }

    /// Whether the control takes input: it has a handler, and isn't a disabled `Pressable` or
    /// `MenuItem`; a `Menu` while it has an item that is. The core drops handler names a component
    /// doesn't take (spec §10.2), so any handler is its own.
    pub fn is_enabled(&self) -> bool {
        match &self.component {
            Component::Pressable(p) if p.disabled => false,
            Component::MenuItem(p) if p.disabled => false,
            Component::Menu(_) => self.children.iter().any(Self::is_enabled),
            _ => !self.handlers.is_empty(),
        }
    }

    /// The controls Tab moves between, in tree order: each enabled `Button`, `Toggle`, `Slider`,
    /// `TextField`, `Menu` (not its items, which are in its popup) and `Pressable` (before what it holds) outside an `accessibilityHidden`
    /// subtree, as the identities from the root down.
    pub fn focus_order(&self) -> Vec<Vec<Identity>> {
        if self.accessibility.hidden {
            return Vec::new();
        }
        let own = (self.is_control() && self.is_enabled()).then(Vec::new);
        own.into_iter()
            .chain(self.children.iter().flat_map(|child| {
                child.focus_order().into_iter().map(|mut path| {
                    path.insert(0, child.id.clone());
                    path
                })
            }))
            .collect()
    }

    /// Where Tab (or Shift-Tab, `backward`) moves focus from `current`, wrapping around; from no
    /// control, or one the tree no longer has, to the first (or last). `None` when there are none.
    pub fn next_focus(
        &self,
        current: Option<&[Identity]>,
        backward: bool,
    ) -> Option<Vec<Identity>> {
        let mut order = self.focus_order();
        let count = order.len();
        let index = current.and_then(|c| order.iter().position(|path| path == c));
        let next = match (index, backward) {
            (None, false) => 0,
            (None, true) => count.checked_sub(1)?,
            (Some(i), false) => (i + 1) % count,
            (Some(i), true) => (i + count - 1) % count,
        };
        order.get_mut(next).map(std::mem::take)
    }
}

/// `parts` joined with commas; `None` when there are none.
fn joined(parts: impl Iterator<Item = Option<String>>) -> Option<String> {
    let parts: Vec<String> = parts.flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}
