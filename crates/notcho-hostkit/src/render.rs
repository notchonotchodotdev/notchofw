//! A slot's tree as a host draws it (spec §10.1, §10.5): `NotchoHostKit`'s `RenderNode`, read
//! from the protocol's validated `Node`, so the props a component shares are read once here.

use std::collections::BTreeMap;

use notcho_protocol::component::{
    AccessibilityRole, AccessibilityState, Color, Component, HandlerId, ImageSrc,
};
use notcho_protocol::tree::Node;

use crate::look::{Border, NotchColor};

/// Who a node is among its siblings: its key, or its position without one (the core has already
/// dropped a key that repeats a sibling's, spec §10.2). A view keeps its state while its identity
/// stays.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Identity {
    Key(String),
    Position(usize),
}

/// One node of a slot's tree, every shared prop read and defaulted (spec §10.5, §10.6).
#[derive(Debug, Clone, PartialEq)]
pub struct RenderNode {
    pub id: Identity,
    /// The component and its own props, defaults applied.
    pub component: Component,
    pub layout: Layout,
    /// A container's box style, and every component's opacity.
    pub style: BoxStyle,
    pub accessibility: Accessibility,
    /// Handler name → handler id (spec §10.3).
    pub handlers: BTreeMap<String, HandlerId>,
    pub children: Vec<RenderNode>,
}

/// The layout props every component takes (spec §10.6), in points; `None` when left out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Layout {
    pub padding: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub min_width: Option<f64>,
    pub max_width: Option<f64>,
    /// The share of its `Stack`'s free space.
    pub grow: Option<f64>,
}

/// The box style props (spec §10.5): a container's background, corner radius and border, and
/// every component's opacity, defaults applied.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxStyle {
    pub background: Option<NotchColor>,
    /// Above half the shorter side, a capsule.
    pub radius: f64,
    /// Drawn inside the box; `None` for none, as when the width is 0.
    pub border: Option<Border>,
    pub opacity: f64,
}

impl Default for BoxStyle {
    fn default() -> Self {
        Self {
            background: None,
            radius: 0.0,
            border: None,
            opacity: 1.0,
        }
    }
}

impl BoxStyle {
    /// The colour of a border given only a width.
    pub fn default_border_color() -> NotchColor {
        NotchColor::Named("tertiary".into())
    }

    /// A rounded box clips its children to its corners; a square one clips nothing.
    pub fn clips(&self) -> bool {
        self.radius > 0.0
    }

    fn new(
        background: Option<&Color>,
        radius: Option<f64>,
        border_color: Option<&Color>,
        border_width: Option<f64>,
        opacity: f64,
    ) -> Self {
        // A colour alone draws 1 pt; a width alone, the default colour.
        let width = border_width.unwrap_or(if border_color.is_some() { 1.0 } else { 0.0 });
        Self {
            background: background.map(NotchColor::from),
            radius: radius.unwrap_or(0.0),
            border: (width > 0.0).then(|| Border {
                width,
                color: border_color.map_or_else(Self::default_border_color, NotchColor::from),
            }),
            opacity,
        }
    }
}

/// What assistive technology is told of a node (spec §19).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Accessibility {
    /// An interactive component's `accessibilityLabel`.
    pub label: Option<String>,
    pub hidden: bool,
    pub role: Option<AccessibilityRole>,
    pub state: AccessibilityState,
    pub value: Option<String>,
}

/// `$e` with `$p` bound to the props of any component: the props every component shares have the
/// same names in each.
macro_rules! with_props {
    ($component:expr, $p:ident => $e:expr) => {
        match $component {
            Component::Stack($p) => $e,
            Component::Overlay($p) => $e,
            Component::Spacer($p) => $e,
            Component::Divider($p) => $e,
            Component::Text($p) => $e,
            Component::DateText($p) => $e,
            Component::Icon($p) => $e,
            Component::Image($p) => $e,
            Component::Button($p) => $e,
            Component::Toggle($p) => $e,
            Component::Slider($p) => $e,
            Component::ProgressBar($p) => $e,
            Component::ProgressRing($p) => $e,
            Component::TextField($p) => $e,
            Component::List($p) => $e,
            Component::Pressable($p) => $e,
            Component::Sparkline($p) => $e,
            Component::Menu($p) => $e,
            Component::MenuItem($p) => $e,
        }
    };
}

impl RenderNode {
    /// A slot's tree.
    pub fn new(root: &Node) -> Self {
        Self::at(root, 0)
    }

    fn at(node: &Node, position: usize) -> Self {
        let component = &node.component;
        let layout = with_props!(component, p => Layout {
            padding: p.padding,
            width: p.width,
            height: p.height,
            min_width: p.min_width,
            max_width: p.max_width,
            grow: p.grow,
        });
        let opacity = with_props!(component, p => p.opacity).unwrap_or(1.0);
        let style = match component {
            Component::Stack(p) => BoxStyle::new(
                p.background.as_ref(),
                p.radius,
                p.border_color.as_ref(),
                p.border_width,
                opacity,
            ),
            Component::Overlay(p) => BoxStyle::new(
                p.background.as_ref(),
                p.radius,
                p.border_color.as_ref(),
                p.border_width,
                opacity,
            ),
            _ => BoxStyle {
                opacity,
                ..BoxStyle::default()
            },
        };
        let label = match component {
            Component::Button(p) => p.accessibility_label.clone(),
            Component::Toggle(p) => p.accessibility_label.clone(),
            Component::Slider(p) => p.accessibility_label.clone(),
            Component::TextField(p) => p.accessibility_label.clone(),
            Component::Pressable(p) => p.accessibility_label.clone(),
            Component::Menu(p) => p.accessibility_label.clone(),
            _ => None,
        };
        let accessibility = with_props!(component, p => Accessibility {
            label,
            hidden: p.accessibility_hidden,
            role: p.accessibility_role,
            state: p.accessibility_state.clone(),
            value: p.accessibility_value.clone(),
        });
        Self {
            id: node
                .key
                .clone()
                .map_or(Identity::Position(position), Identity::Key),
            component: component.clone(),
            layout,
            style,
            accessibility,
            handlers: node.handlers.clone(),
            children: node
                .children
                .iter()
                .enumerate()
                .map(|(index, child)| Self::at(child, index))
                .collect(),
        }
    }

    /// The `src` of every `Image` in the tree, depth first.
    pub fn image_sources(&self) -> Vec<&str> {
        let mut sources = Vec::new();
        if let Component::Image(image) = &self.component {
            let (ImageSrc::Package(src) | ImageSrc::Remote(src)) = &image.src;
            sources.push(src.as_str());
        }
        sources.extend(self.children.iter().flat_map(Self::image_sources));
        sources
    }
}

/// Languages written right to left in CLDR, by their language subtag.
const RIGHT_TO_LEFT_LANGUAGES: [&str; 19] = [
    "ar", "arc", "ckb", "dv", "fa", "he", "iw", "ks", "lrc", "mzn", "nqo", "pnb", "ps", "sd",
    "syr", "ug", "ur", "yi", "ji",
];

/// Scripts written right to left, by their script subtag, lower case.
const RIGHT_TO_LEFT_SCRIPTS: [&str; 7] = ["adlm", "arab", "hebr", "nkoo", "rohg", "syrc", "thaa"];

/// Whether rows run right to left (spec §10.6): when the user's first preferred language (a BCP 47
/// or POSIX tag) is written right to left: by its script subtag when it has one, else by its
/// language's usual script.
pub fn right_to_left(language: Option<&str>) -> bool {
    let Some(language) = language else {
        return false;
    };
    let mut subtags = language.split(['-', '_']).map(str::to_ascii_lowercase);
    let primary = subtags.next().unwrap_or_default();
    match subtags.find(|s| s.len() == 4) {
        Some(script) => RIGHT_TO_LEFT_SCRIPTS.contains(&script.as_str()),
        None => RIGHT_TO_LEFT_LANGUAGES.contains(&primary.as_str()),
    }
}
