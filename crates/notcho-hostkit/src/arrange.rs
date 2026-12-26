//! Where each node of a slot's tree goes (spec §10.5, §10.6), for the hosts that draw the trees
//! themselves (ADR 0025, ADR 0026): SwiftUI's layout of `NotchoViews`' `NodeView` on the Mac, the
//! same steps over `StackPlan`, so the Windows and Linux renderers place the corpus as it does.
//! Text is measured by the host (`Measure`), in its fonts; every other size is decided here.
//!
//! A node is offered a size (`Proposal`, either side unspecified for its ideal size) and answers
//! with its own, from the outside in: its padding, its `minWidth` and `maxWidth`, filling its
//! stack's width or height when the plan says so, its `width` and `height`, then its component.

use std::cell::RefCell;
use std::collections::HashMap;

use notcho_protocol::component::{
    ButtonVariant, Component, Direction, ImageSrc, StackProps, TextStyle, TextWeight,
};

use crate::date_text::{TextFormatter, date_text};
use crate::geometry::Rect;
use crate::layout::{Cross, Lengths, Placement, StackPlan};
use crate::look::NotchLook;
use crate::render::RenderNode;

/// A width and a height in points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// The size a node is offered; `None` on a side asks for its ideal size there.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Proposal {
    pub width: Option<f64>,
    pub height: Option<f64>,
}

impl Proposal {
    pub const fn new(width: Option<f64>, height: Option<f64>) -> Self {
        Self { width, height }
    }

    fn inset(self, by: f64) -> Self {
        let less = |side: Option<f64>| side.map(|s| (s - 2.0 * by).max(0.0));
        Self::new(less(self.width), less(self.height))
    }
}

/// A text's font: its size, line height (a multiple of the size), weight and digits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Font {
    pub size: f64,
    pub line_height: f64,
    pub weight: TextWeight,
    /// Digits of one width.
    pub tabular: bool,
}

impl Font {
    /// A `Text` style at a weight, as the simulator's stylesheet sizes it (the node's weight
    /// replaces the style's own, as on the Mac).
    pub fn text(style: TextStyle, weight: TextWeight, tabular: bool) -> Self {
        let (size, line_height) = match style {
            TextStyle::LargeTitle => (26.0, 1.2),
            TextStyle::Title => (22.0, 1.2),
            TextStyle::Headline | TextStyle::Body => (15.0, 1.3),
            TextStyle::Callout => (14.0, 1.3),
            TextStyle::Subheadline => (13.0, 1.3),
            TextStyle::Footnote => (12.0, 1.3),
            TextStyle::Caption => (11.0, 1.3),
        };
        Self {
            size,
            line_height,
            weight,
            tabular,
        }
    }

    /// A control's label: a button's, a menu's, a toggle's and a text field's.
    pub const CONTROL: Self = Self {
        size: 13.0,
        line_height: 1.3,
        weight: TextWeight::Regular,
        tabular: false,
    };
}

/// What a host measures for the layout.
pub trait Measure {
    /// The size `text` takes in `font`, wrapped at `width` (on one line when `None`) and cut to
    /// `lines` lines. Offered no width (`Some(0.0)`), its longest word, as CSS's min-content.
    fn text(&self, text: &str, font: &Font, width: Option<f64>, lines: Option<u32>) -> Size;
    /// The size of an `Image`'s pixels from `src`, once they arrived; one pixel a point.
    fn image(&self, src: &str) -> Option<Size>;
}

/// The controls' sizes, which the host draws in them (`paint`).
pub mod metrics {
    /// A button's label inset, sideways and up and down; a plain one has none.
    pub const BUTTON_PADDING: (f64, f64) = (10.0, 4.0);
    pub const BUTTON_RADIUS: f64 = 6.0;
    /// A button's or menu's icon, and its gap to the label.
    pub const LABEL_ICON: f64 = 14.0;
    pub const LABEL_GAP: f64 = 4.0;
    /// A toggle's switch, and its gap after the label.
    pub const SWITCH: (f64, f64) = (36.0, 20.0);
    pub const TOGGLE_GAP: f64 = 8.0;
    /// The ideal width of the controls that take what they are offered.
    pub const IDEAL_WIDTH: f64 = 100.0;
    pub const SLIDER_HEIGHT: f64 = 20.0;
    /// A slider's knob; its track runs between the knob's centres at either end.
    pub const SLIDER_KNOB: f64 = 16.0;
    pub const FIELD_HEIGHT: f64 = 24.0;
    pub const FIELD_INSET: f64 = 6.0;
    pub const BAR_HEIGHT: f64 = 6.0;
    /// A `Sparkline` the layout doesn't size.
    pub const SPARKLINE: (f64, f64) = (64.0, 20.0);
    /// A shape SwiftUI is offered no size for (an `Image`'s placeholder): its ideal side.
    pub const SHAPE_IDEAL: f64 = 10.0;
}

/// Where a node and its children went, in the coordinates of the box the tree was arranged in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arranged {
    /// Its padding box, which the box style fills, borders and clips.
    pub frame: Rect,
    /// Where its component draws: inside its padding, at its `width` and `height`.
    pub content: Rect,
    /// One per child, in order; a `Menu`'s items, drawn in its popup, are empty.
    pub children: Vec<Arranged>,
}

/// Whether a node fills its stack's width or height (`StackPlan`'s entries).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
struct Fills {
    width: bool,
    height: bool,
}

type Key = (usize, u64, u64, Fills);

/// Arranges trees, measuring text through the host and formatting it as it draws.
pub struct Arranger<'a> {
    measure: &'a dyn Measure,
    formatter: &'a dyn TextFormatter,
    now: f64,
    /// Sizes already asked for, by node, proposal and fills (a node has one parent, so one axis):
    /// a stack asks each child up to four times, which nesting would multiply.
    sizes: RefCell<HashMap<Key, Size>>,
}

impl<'a> Arranger<'a> {
    /// `now`, in epoch seconds, is the time a `DateText` shows.
    pub fn new(measure: &'a dyn Measure, formatter: &'a dyn TextFormatter, now: f64) -> Self {
        Self {
            measure,
            formatter,
            now,
            sizes: RefCell::new(HashMap::new()),
        }
    }

    /// `root` offered `area`'s size and placed in it at `placement`; with `right_to_left`, what it
    /// holds is mirrored inside it (spec §10.6), as SwiftUI lays out a right-to-left view.
    pub fn arrange(
        &self,
        root: &RenderNode,
        area: Rect,
        placement: Placement,
        right_to_left: bool,
    ) -> Arranged {
        let offer = Proposal::new(Some(area.width), Some(area.height));
        let size = self.size(root, offer, Fills::default(), Direction::Column);
        let at = aligned(area, size, placement);
        let mut arranged = self.place(root, at, offer, Fills::default(), Direction::Column);
        if right_to_left {
            let frame = arranged.frame;
            for child in &mut arranged.children {
                mirror(child, frame);
            }
            arranged.content = mirrored(arranged.content, frame);
        }
        arranged
    }

    /// The size `node` takes when offered `p` (its padding box).
    fn size(&self, node: &RenderNode, p: Proposal, fills: Fills, axis: Direction) -> Size {
        let bits = |side: Option<f64>| side.map_or(u64::MAX, f64::to_bits);
        let key = (
            std::ptr::from_ref(node) as usize,
            bits(p.width),
            bits(p.height),
            fills,
        );
        if let Some(size) = self.sizes.borrow().get(&key) {
            return *size;
        }
        let pad = node.layout.padding.unwrap_or(0.0);
        let inner = p.inset(pad);
        let bounds = node.layout.width_bounds();
        let offer = Proposal::new(bounds.offer(inner.width), inner.height);
        let s = self.filled(node, offer, fills, axis);
        let size = Size::new(
            bounds.width(s.width, inner.width) + 2.0 * pad,
            s.height + 2.0 * pad,
        );
        self.sizes.borrow_mut().insert(key, size);
        size
    }

    /// SwiftUI's `frame(maxWidth: .infinity)` (or height) on a node its stack fills with: the
    /// offer, or its own size where that is larger.
    fn filled(&self, node: &RenderNode, p: Proposal, fills: Fills, axis: Direction) -> Size {
        let s = self.fixed(node, p, axis);
        let fill = |on: bool, offer: Option<f64>, own: f64| match offer {
            Some(offer) if on => offer.max(own),
            _ => own,
        };
        Size::new(
            fill(fills.width, p.width, s.width),
            fill(fills.height, p.height, s.height),
        )
    }

    /// The node's `width` and `height`: its component is offered them.
    fn fixed(&self, node: &RenderNode, p: Proposal, axis: Direction) -> Size {
        let (width, height) = (node.layout.clamped_width(), node.layout.height);
        let s = self.component(node, fixed_offer(node, p), axis);
        Size::new(width.unwrap_or(s.width), height.unwrap_or(s.height))
    }

    /// The component's own size when offered `p`.
    fn component(&self, node: &RenderNode, p: Proposal, axis: Direction) -> Size {
        use metrics::*;
        let offered = |side: Option<f64>, ideal: f64| side.unwrap_or(ideal);
        match &node.component {
            Component::Stack(stack) => self.stack(stack, &node.children, p).0,
            Component::Pressable(_) => self.stack(&default_stack(), &node.children, p).0,
            Component::List(_) => {
                let column = self
                    .stack(&default_stack(), &node.children, list_offer(p))
                    .0;
                Size::new(
                    offered(p.width, column.width),
                    column.height.min(p.height.unwrap_or(f64::INFINITY)),
                )
            }
            // A `MenuItem` has no children, so no size: its `Menu` draws it in its popup.
            Component::Overlay(_) | Component::MenuItem(_) => node
                .children
                .iter()
                .map(|c| self.size(c, p, Fills::default(), Direction::Column))
                .fold(Size::default(), |a, b| {
                    Size::new(a.width.max(b.width), a.height.max(b.height))
                }),
            Component::Spacer(spacer) => {
                let least = spacer.min_length.unwrap_or(0.0);
                match axis {
                    Direction::Row => Size::new(offered(p.width, least).max(least), 0.0),
                    Direction::Column => Size::new(0.0, offered(p.height, least).max(least)),
                }
            }
            Component::Divider(_) => match axis {
                Direction::Row => Size::new(1.0, offered(p.height, 0.0)),
                Direction::Column => Size::new(offered(p.width, 0.0), 1.0),
            },
            Component::Text(text) => {
                let font = Font::text(text.style, text.weight, text.tabular_digits);
                let content = self.text(node).unwrap_or_default();
                if text.marquee.is_some() {
                    let line = self.measure.text(&content, &font, None, Some(1));
                    let width = line.width.min(p.width.unwrap_or(f64::INFINITY));
                    return Size::new(width, line.height);
                }
                let lines = text.lines.map(|l| l.get());
                self.measure.text(&content, &font, p.width, lines)
            }
            Component::DateText(text) => {
                let font = Font::text(text.text_style, text.weight, text.tabular_digits);
                let content = self.text(node).unwrap_or_default();
                self.measure.text(&content, &font, p.width, None)
            }
            Component::Icon(icon) => Size::new(icon.size, icon.size),
            Component::Image(image) => {
                let (ImageSrc::Package(src) | ImageSrc::Remote(src)) = &image.src;
                let pixels = self.measure.image(src);
                match (node.layout.is_sized(), pixels) {
                    (true, pixels) => Size::new(
                        offered(p.width, pixels.map_or(SHAPE_IDEAL, |s| s.width)),
                        offered(p.height, pixels.map_or(SHAPE_IDEAL, |s| s.height)),
                    ),
                    (false, pixels) => pixels.unwrap_or_default(),
                }
            }
            Component::Button(button) => self.labelled(
                button.label.as_deref(),
                button.icon.is_some(),
                button.variant != ButtonVariant::Plain,
            ),
            Component::Menu(menu) => {
                self.labelled(menu.label.as_deref(), menu.icon.is_some(), true)
            }
            Component::Toggle(toggle) => {
                let label = self
                    .measure
                    .text(&toggle.label, &Font::CONTROL, None, Some(1));
                Size::new(
                    label.width + TOGGLE_GAP + SWITCH.0,
                    label.height.max(SWITCH.1),
                )
            }
            Component::Slider(_) => Size::new(offered(p.width, IDEAL_WIDTH), SLIDER_HEIGHT),
            Component::TextField(_) => Size::new(offered(p.width, IDEAL_WIDTH), FIELD_HEIGHT),
            Component::ProgressBar(_) => Size::new(offered(p.width, IDEAL_WIDTH), BAR_HEIGHT),
            Component::ProgressRing(ring) => Size::new(ring.size, ring.size),
            Component::Sparkline(_) => Size::new(
                match node.layout.width {
                    Some(_) => offered(p.width, SHAPE_IDEAL),
                    None => SPARKLINE.0,
                },
                match node.layout.height {
                    Some(_) => offered(p.height, SHAPE_IDEAL),
                    None => SPARKLINE.1,
                },
            ),
        }
    }

    /// A button's or menu's look: its icon, its label or both, inset unless `padded` is off.
    fn labelled(&self, label: Option<&str>, icon: bool, padded: bool) -> Size {
        use metrics::*;
        let text = label.map(|l| self.measure.text(l, &Font::CONTROL, None, Some(1)));
        let icon = icon.then_some(LABEL_ICON);
        let gap = if text.is_some() && icon.is_some() {
            LABEL_GAP
        } else {
            0.0
        };
        let (x, y) = if padded { BUTTON_PADDING } else { (0.0, 0.0) };
        Size::new(
            text.map_or(0.0, |t| t.width) + icon.unwrap_or(0.0) + gap + 2.0 * x,
            text.map_or(0.0, |t| t.height).max(icon.unwrap_or(0.0)) + 2.0 * y,
        )
    }

    /// What a `Text` or `DateText` shows now.
    pub fn text(&self, node: &RenderNode) -> Option<String> {
        match &node.component {
            Component::Text(text) => Some(
                text.value
                    .clone()
                    .or_else(|| text.format.as_ref().map(|f| self.formatter.format(f)))
                    .unwrap_or_default(),
            ),
            Component::DateText(text) => Some(date_text(text, self.now, self.formatter)),
            _ => None,
        }
    }

    /// A stack's size, plan and lengths when offered `p`, as the Mac's `FlexLayout` measures
    /// them: each child's own size is its ideal one, or what it takes of the whole stack when that
    /// is more, unless it grows; its smallest is what it takes when offered none.
    fn stack(
        &self,
        stack: &StackProps,
        children: &[RenderNode],
        p: Proposal,
    ) -> (Size, StackPlan, Lengths) {
        let plan = StackPlan::new(stack, children);
        let row = stack.direction == Direction::Row;
        let axis = stack.direction;
        let available = if row { p.width } else { p.height };
        let along = |s: Size| if row { s.width } else { s.height };
        let across = |s: Size| if row { s.height } else { s.width };
        let size_of = |i: usize, length: Option<f64>| {
            let entry = &plan.entries[i];
            let fills = Fills {
                width: entry.fills_width,
                height: entry.fills_height,
            };
            self.size(&children[i], offer(row, length, p), fills, axis)
        };
        let bases: Vec<f64> = (0..children.len())
            .map(|i| {
                let ideal = along(size_of(i, None));
                if plan.entries[i].grow > 0.0 {
                    ideal
                } else {
                    ideal.max(along(size_of(i, available)))
                }
            })
            .collect();
        let minimums: Vec<f64> = (0..children.len())
            .map(|i| along(size_of(i, Some(0.0))))
            .collect();
        let lengths = plan.lengths(&bases, &minimums, available);
        let cross = (0..children.len())
            .map(|i| across(size_of(i, Some(lengths.children[i]))))
            .fold(0.0, f64::max);
        let total: f64 = lengths.children.iter().chain(&lengths.gaps).sum();
        let size = if row {
            Size::new(total, cross)
        } else {
            Size::new(cross, total)
        };
        (size, plan, lengths)
    }

    /// `node` placed with its top left at `at`, offered `p`.
    fn place(
        &self,
        node: &RenderNode,
        at: (f64, f64),
        p: Proposal,
        fills: Fills,
        axis: Direction,
    ) -> Arranged {
        let size = self.size(node, p, fills, axis);
        let frame = Rect::new(at.0, at.1, size.width, size.height);
        let pad = node.layout.padding.unwrap_or(0.0);
        let inner = Rect::new(
            frame.x + pad,
            frame.y + pad,
            (frame.width - 2.0 * pad).max(0.0),
            (frame.height - 2.0 * pad).max(0.0),
        );
        let placement = node.placement();
        let offer = Proposal::new(
            node.layout.width_bounds().offer(p.inset(pad).width),
            p.inset(pad).height,
        );
        let filled = self.filled(node, offer, fills, axis);
        let filled = aligned_rect(inner, filled, placement);
        let fixed = self.fixed(node, offer, axis);
        let fixed = aligned_rect(filled, fixed, placement);
        let p = fixed_offer(node, offer);
        let own = self.component(node, p, axis);
        let content = aligned_rect(fixed, own, placement);
        let children = self.place_children(node, content, p);
        Arranged {
            frame,
            content,
            children,
        }
    }

    fn place_children(&self, node: &RenderNode, content: Rect, p: Proposal) -> Vec<Arranged> {
        match &node.component {
            Component::Stack(stack) => self.place_stack(stack, &node.children, content, p),
            Component::Pressable(_) => {
                self.place_stack(&default_stack(), &node.children, content, p)
            }
            Component::List(_) => {
                self.place_stack(&default_stack(), &node.children, content, list_offer(p))
            }
            Component::Overlay(_) => node
                .children
                .iter()
                .map(|child| {
                    let size = self.size(child, p, Fills::default(), Direction::Column);
                    let at = aligned(content, size, node.placement());
                    self.place(child, at, p, Fills::default(), Direction::Column)
                })
                .collect(),
            _ => node.children.iter().map(|_| Arranged::default()).collect(),
        }
    }

    /// A stack's children placed in order with the gaps between them, across the stack by the
    /// plan's `cross`, as the Mac's `FlexLayout.placeSubviews`.
    fn place_stack(
        &self,
        stack: &StackProps,
        children: &[RenderNode],
        content: Rect,
        p: Proposal,
    ) -> Vec<Arranged> {
        let (_, plan, lengths) = self.stack(stack, children, p);
        let row = stack.direction == Direction::Row;
        let fraction = fraction(plan.cross);
        let mut position = 0.0;
        plan.entries
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                position += lengths.gaps[i];
                let fills = Fills {
                    width: entry.fills_width,
                    height: entry.fills_height,
                };
                let offer = offer(row, Some(lengths.children[i]), p);
                let size = self.size(&children[i], offer, fills, stack.direction);
                let at = if row {
                    (
                        content.x + position,
                        content.y + (content.height - size.height) * fraction,
                    )
                } else {
                    (
                        content.x + (content.width - size.width) * fraction,
                        content.y + position,
                    )
                };
                position += lengths.children[i];
                self.place(&children[i], at, offer, fills, stack.direction)
            })
            .collect()
    }
}

/// The boxes a notch's trees go in, display-local (spec §9.1): the compact slots beside the notch,
/// each tree at its outer edge and centred up and down, and the expanded slot inset 16 × 24 pt in
/// the shape, its tree at the top start, as the Mac's `SlotsView` places them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotBoxes {
    pub compact_leading: Rect,
    pub compact_trailing: Rect,
    pub expanded: Rect,
}

impl SlotBoxes {
    pub fn new(look: &NotchLook) -> Self {
        let shape = look.shape.frame();
        let local = |r: Rect| Rect::new(shape.x + r.x, shape.y + r.y, r.width, r.height);
        Self {
            compact_leading: local(look.compact_slots.leading),
            compact_trailing: local(look.compact_slots.trailing),
            expanded: Rect::new(
                shape.x + 24.0,
                shape.y + 16.0,
                (shape.width - 48.0).max(0.0),
                (shape.height - 32.0).max(0.0),
            ),
        }
    }

    pub const COMPACT_LEADING: Placement = Placement::new(Cross::Start, Cross::Center);
    pub const COMPACT_TRAILING: Placement = Placement::new(Cross::End, Cross::Center);

    /// At the top start: the right in a right-to-left language.
    pub fn expanded_placement(right_to_left: bool) -> Placement {
        let start = if right_to_left {
            Cross::End
        } else {
            Cross::Start
        };
        Placement::new(start, Cross::Start)
    }
}

/// A `Pressable`'s and a `List`'s children are laid out as a `Stack` with the defaults: a column,
/// at the start, with no spacing.
fn default_stack() -> StackProps {
    serde_json::from_str("{}").expect("every stack prop has a default")
}

/// A `List` scrolls its rows: they are offered its width and their own height.
fn list_offer(p: Proposal) -> Proposal {
    Proposal::new(p.width, None)
}

/// What a node's component is offered inside its `width` and `height`.
fn fixed_offer(node: &RenderNode, p: Proposal) -> Proposal {
    Proposal::new(
        node.layout.clamped_width().or(p.width),
        node.layout.height.or(p.height),
    )
}

/// A child's offer in a stack: `length` along it, the stack's own offer across it.
fn offer(row: bool, length: Option<f64>, p: Proposal) -> Proposal {
    if row {
        Proposal::new(length, p.height)
    } else {
        Proposal::new(p.width, length)
    }
}

fn fraction(cross: Cross) -> f64 {
    match cross {
        Cross::Start => 0.0,
        Cross::Center => 0.5,
        Cross::End => 1.0,
    }
}

/// Where something `size` big goes in `area` at `placement`; it may stick out.
fn aligned(area: Rect, size: Size, placement: Placement) -> (f64, f64) {
    (
        area.x + (area.width - size.width) * fraction(placement.horizontal),
        area.y + (area.height - size.height) * fraction(placement.vertical),
    )
}

fn aligned_rect(area: Rect, size: Size, placement: Placement) -> Rect {
    let (x, y) = aligned(area, size, placement);
    Rect::new(x, y, size.width, size.height)
}

fn mirrored(r: Rect, around: Rect) -> Rect {
    Rect::new(
        2.0 * around.x + around.width - r.x - r.width,
        r.y,
        r.width,
        r.height,
    )
}

fn mirror(arranged: &mut Arranged, around: Rect) {
    arranged.frame = mirrored(arranged.frame, around);
    arranged.content = mirrored(arranged.content, around);
    for child in &mut arranged.children {
        mirror(child, around);
    }
}
