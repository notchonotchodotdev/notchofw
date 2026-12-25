//! How a `Stack` lays out its children (spec §10.5, §10.6), as the simulator's flex box does:
//! `NotchoHostKit`'s `StackPlan`, `Placement` and `WidthBounds`.

use notcho_protocol::component::{Align, Component, Direction, Justify, OverlayAlign, StackProps};

use crate::render::{Identity, Layout, RenderNode};

/// A stack's children in order with the gaps between them. A stack is as large as its children;
/// `justify` places them in a box larger than that (`placement`), except `between`, whose flexible
/// gaps spread them, so such a stack fills its axis.
#[derive(Debug, Clone, PartialEq)]
pub struct StackPlan {
    pub entries: Vec<Entry>,
    /// Where children sit across the stack.
    pub cross: Cross,
    /// `align: stretch`: each child fills the stack across.
    pub stretches: bool,
}

/// One child, drawn by its identity, so it keeps its state while the plan around it changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub index: usize,
    pub id: Identity,
    /// The gap before it: `None` for none.
    pub gap: Option<Gap>,
    /// Its share of the free space along the stack: its `grow`, 1 for a `Spacer`.
    pub grow: f64,
    /// The length it grows to at most: a row's child's `maxWidth`.
    pub maximum: Option<f64>,
    /// It fills the stack's width or height: a growing child along the stack, every child without
    /// its own size across it under `align: stretch`.
    pub fills_width: bool,
    pub fills_height: bool,
}

/// Space of at least `length` between two children, which takes a share of the free space when
/// `flexible`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gap {
    pub length: f64,
    pub flexible: bool,
}

/// Where content sits in a box larger than it needs, along one axis; start is leading, so it
/// follows the layout direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cross {
    Start,
    Center,
    End,
}

/// Each child's length along a stack and the gap before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Lengths {
    pub children: Vec<f64>,
    pub gaps: Vec<f64>,
}

impl StackPlan {
    /// `children` are the stack's; a child grows when it has a `grow` above 0 or is a `Spacer`. The
    /// free space goes to growing children when there are any, so `between` spreads the children
    /// only when none grows; otherwise `spacing` alone separates them.
    pub fn new(stack: &StackProps, children: &[RenderNode]) -> Self {
        let grows = children.iter().any(|c| c.grow() > 0.0);
        let between = !grows && stack.justify == Justify::Between && children.len() > 1;
        let row = stack.direction == Direction::Row;
        let (cross, stretches) = match stack.align {
            Align::Start => (Cross::Start, false),
            Align::Center => (Cross::Center, false),
            Align::End => (Cross::End, false),
            Align::Stretch => (Cross::Center, true),
        };
        let entries = children
            .iter()
            .enumerate()
            .map(|(index, child)| {
                let grows = child.grow() > 0.0;
                let gap = (index > 0 && (stack.spacing > 0.0 || between)).then_some(Gap {
                    length: stack.spacing,
                    flexible: between,
                });
                Entry {
                    index,
                    id: child.id.clone(),
                    gap,
                    grow: child.grow(),
                    maximum: child.layout.max_width.filter(|_| row),
                    fills_width: if row {
                        grows
                    } else {
                        stretches && child.layout.clamped_width().is_none()
                    },
                    fills_height: if row {
                        stretches && child.layout.height.is_none()
                    } else {
                        grows
                    },
                }
            })
            .collect();
        Self {
            entries,
            cross,
            stretches,
        }
    }

    /// Each child's length along the stack and the gap before it, as the simulator's flex box
    /// resolves them (spec §10.6), for children `bases` long at their own size and never shorter
    /// than `minimums`, in a stack `available` long. With no length (an ideal size) or an infinite
    /// one, each child keeps its size. With room, growing children share the free space by their
    /// `grow` (grows adding up to under 1 share only that fraction, as in CSS), one that reaches
    /// its maximum stopping there, or else `between`'s gaps share it equally. Short of room, each
    /// child gives up a share of the overflow in proportion to its size, one that reaches its
    /// minimum stopping there.
    pub fn lengths(&self, bases: &[f64], minimums: &[f64], available: Option<f64>) -> Lengths {
        let mut gaps: Vec<f64> = self
            .entries
            .iter()
            .map(|e| e.gap.map_or(0.0, |g| g.length))
            .collect();
        let Some(available) = available.filter(|a| a.is_finite()) else {
            return Lengths {
                children: bases.to_vec(),
                gaps,
            };
        };
        let free = available - gaps.iter().sum::<f64>() - bases.iter().sum::<f64>();
        if free < 0.0 {
            let frozen = vec![false; bases.len()];
            return Lengths {
                children: shrunk(bases, minimums, -free, frozen),
                gaps,
            };
        }
        if self.entries.iter().any(|e| e.grow > 0.0) {
            let frozen = vec![None; bases.len()];
            return Lengths {
                children: self.grown(bases, free, frozen),
                gaps,
            };
        }
        let flexible: Vec<usize> = (0..gaps.len())
            .filter(|&i| self.entries[i].gap.is_some_and(|g| g.flexible))
            .collect();
        for &index in &flexible {
            gaps[index] += free / flexible.len() as f64;
        }
        Lengths {
            children: bases.to_vec(),
            gaps,
        }
    }

    /// `bases` grown by their shares of `free`, those passing their maximum frozen there and the
    /// rest grown again (CSS's flexible lengths): grows adding up to under 1 take no more than that
    /// fraction of `free`.
    fn grown(&self, bases: &[f64], free: f64, mut frozen: Vec<Option<f64>>) -> Vec<f64> {
        let grow: f64 = (0..bases.len())
            .filter(|&i| frozen[i].is_none())
            .map(|i| self.entries[i].grow)
            .sum();
        let taken: f64 = (0..bases.len())
            .filter_map(|i| frozen[i].map(|f| f - bases[i]))
            .sum();
        let left = free - taken;
        let room = if grow < 1.0 {
            left.min(free * grow)
        } else {
            left
        };
        let lengths: Vec<f64> = (0..bases.len())
            .map(|i| {
                frozen[i].unwrap_or_else(|| {
                    let share = if grow > 0.0 {
                        room * self.entries[i].grow / grow
                    } else {
                        0.0
                    };
                    bases[i] + share
                })
            })
            .collect();
        let mut over = false;
        for (i, entry) in self.entries.iter().enumerate() {
            if let (None, Some(maximum)) = (frozen[i], entry.maximum)
                && lengths[i] > maximum
            {
                frozen[i] = Some(maximum);
                over = true;
            }
        }
        if over {
            self.grown(bases, free, frozen)
        } else {
            lengths
        }
    }

    /// Where `stack`'s children sit in a box larger than they need: `justify` along the stack,
    /// `align` across it (`between` and `stretch` at the start, as they fill it).
    pub fn placement(stack: &StackProps) -> Placement {
        let along = match stack.justify {
            Justify::Start | Justify::Between => Cross::Start,
            Justify::Center => Cross::Center,
            Justify::End => Cross::End,
        };
        let across = match stack.align {
            Align::Start | Align::Stretch => Cross::Start,
            Align::Center => Cross::Center,
            Align::End => Cross::End,
        };
        match stack.direction {
            Direction::Row => Placement::new(along, across),
            Direction::Column => Placement::new(across, along),
        }
    }
}

/// `bases` shrunk by `overflow` in proportion to each, those reaching their minimum frozen there
/// and the rest shrunk again (CSS's flexible lengths).
fn shrunk(bases: &[f64], minimums: &[f64], overflow: f64, mut frozen: Vec<bool>) -> Vec<f64> {
    let open: Vec<usize> = (0..bases.len()).filter(|&i| !frozen[i]).collect();
    let weight: f64 = open.iter().map(|&i| bases[i]).sum();
    let given: f64 = (0..bases.len())
        .filter(|&i| frozen[i])
        .map(|i| bases[i] - minimums[i])
        .sum();
    let short = overflow - given;
    let mut lengths: Vec<f64> = (0..bases.len())
        .map(|i| if frozen[i] { minimums[i] } else { bases[i] })
        .collect();
    if weight <= 0.0 {
        return lengths;
    }
    let mut below = false;
    for &i in &open {
        if bases[i] - short * bases[i] / weight < minimums[i] {
            frozen[i] = true;
            below = true;
        }
    }
    if below {
        return shrunk(bases, minimums, overflow, frozen);
    }
    for i in open {
        lengths[i] = bases[i] - short * bases[i] / weight;
    }
    lengths
}

/// Where a node's content sits in a box larger than it needs, horizontally then vertically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub horizontal: Cross,
    pub vertical: Cross,
}

impl Placement {
    pub const fn new(horizontal: Cross, vertical: Cross) -> Self {
        Self {
            horizontal,
            vertical,
        }
    }
}

impl From<OverlayAlign> for Placement {
    /// Start and end follow the layout direction.
    fn from(align: OverlayAlign) -> Self {
        use Cross::{Center, End, Start};
        match align {
            OverlayAlign::TopStart => Self::new(Start, Start),
            OverlayAlign::Top => Self::new(Center, Start),
            OverlayAlign::TopEnd => Self::new(End, Start),
            OverlayAlign::Start => Self::new(Start, Center),
            OverlayAlign::Center => Self::new(Center, Center),
            OverlayAlign::End => Self::new(End, Center),
            OverlayAlign::BottomStart => Self::new(Start, End),
            OverlayAlign::Bottom => Self::new(Center, End),
            OverlayAlign::BottomEnd => Self::new(End, End),
        }
    }
}

impl RenderNode {
    /// A stack's children by its `justify` and `align`, an overlay's by its `align` (spec §10.5),
    /// as the simulator's one-cell grid places them in its whole box; anything else at the top
    /// start, as CSS puts a box's content.
    pub fn placement(&self) -> Placement {
        match &self.component {
            Component::Stack(stack) => StackPlan::placement(stack),
            Component::Overlay(overlay) => overlay.align.into(),
            _ => Placement::new(Cross::Start, Cross::Start),
        }
    }

    /// Its share of its stack's free space: 1 for a `Spacer`.
    pub fn grow(&self) -> f64 {
        match self.component {
            Component::Spacer(_) => 1.0,
            _ => self.layout.grow.unwrap_or(0.0),
        }
    }
}

/// `minWidth` and `maxWidth` as CSS applies them to a box without a `width`. The content is drawn
/// with the offer it was measured with, never re-offered its own width, which a stack shares out
/// unevenly and so truncates a one-line text that has room (NOT-425).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidthBounds {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl WidthBounds {
    /// The width offered to the content: `proposed` held between the bounds; `None` (its ideal
    /// width) stays `None`.
    pub fn offer(self, proposed: Option<f64>) -> Option<f64> {
        proposed.map(|p| {
            p.max(self.min.unwrap_or(0.0))
                .min(self.max.unwrap_or(f64::INFINITY))
        })
    }

    /// The box's width around content `content` wide when it is `offered` a width, as CSS's
    /// shrink-to-fit width: the content's, no wider than offered, held between the bounds
    /// (`minWidth` winning); a `maxWidth` never grows it (spec §10.6). Unbounded, it is the
    /// content's.
    pub fn width(self, content: f64, offered: Option<f64>) -> f64 {
        if self.min.is_none() && self.max.is_none() {
            return content;
        }
        content
            .min(offered.unwrap_or(content))
            .min(self.max.unwrap_or(f64::INFINITY))
            .max(self.min.unwrap_or(0.0))
    }
}

impl Layout {
    /// The `width` held between `minWidth` and `maxWidth`, as CSS holds it (`minWidth` wins over a
    /// smaller `maxWidth`); `None` when there is none.
    pub fn clamped_width(&self) -> Option<f64> {
        self.width.map(|w| {
            w.min(self.max_width.unwrap_or(f64::INFINITY))
                .max(self.min_width.unwrap_or(0.0))
        })
    }

    /// It has a `width` or a `height`; an unsized `Image` takes its pixels' size, as an `<img>`
    /// does.
    pub fn is_sized(&self) -> bool {
        self.width.is_some() || self.height.is_some()
    }

    /// The bounds a node without a `width` keeps; one with a `width` has them in `clamped_width`.
    pub fn width_bounds(&self) -> WidthBounds {
        if self.clamped_width().is_some() {
            WidthBounds {
                min: None,
                max: None,
            }
        } else {
            WidthBounds {
                min: self.min_width,
                max: self.max_width,
            }
        }
    }
}
