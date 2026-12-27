//! The page dots under the open panel (spec §9.2): `NotchoHostKit`'s `PageDots` and the SwiftUI
//! view that draws them. One per page, in the core's order, 6 pt dots 6 pt apart, 5 pt above the
//! panel's bottom edge; the visible page's opaque, the others faint. A click names its page.

use notcho_protocol::event::HostEvent;
use notcho_protocol::frame::VisiblePlugins;

use crate::geometry::{Point, Rect};
use crate::host_text::{HostText, Message};
use crate::interact::contains;
use crate::paint::Op;
use crate::palette;

const DOT: f64 = 6.0;
const GAP: f64 = 6.0;
const ABOVE: f64 = 5.0;
/// A dot of a page not showing.
const FAINT: f64 = 0.35;

#[derive(Debug, Clone, PartialEq)]
pub struct PageDots {
    pages: Vec<String>,
    /// The visible page's place in `pages`.
    current: usize,
}

impl PageDots {
    /// None for a single page or none, and when the visible page isn't among them.
    pub fn new(visible: &VisiblePlugins) -> Option<Self> {
        let page = visible.page.as_ref()?;
        let current = visible.pages.iter().position(|p| p == page)?;
        (visible.pages.len() > 1).then(|| Self {
            pages: visible.pages.clone(),
            current,
        })
    }

    /// The visible page's dot.
    pub fn current(&self) -> usize {
        self.current
    }

    /// Each dot's box under `panel`, the open panel's frame.
    pub fn rects(&self, panel: Rect) -> Vec<Rect> {
        let n = self.pages.len() as f64;
        let start = panel.x + (panel.width - (n * DOT + (n - 1.0) * GAP)) / 2.0;
        let y = panel.max_y() - ABOVE - DOT;
        (0..self.pages.len())
            .map(|i| Rect::new(start + i as f64 * (DOT + GAP), y, DOT, DOT))
            .collect()
    }

    /// The dots as drawing steps, in the primary colour.
    pub fn ops(&self, panel: Rect) -> Vec<Op> {
        let [r, g, b, a] = palette::named("primary").expect("a palette colour");
        self.rects(panel)
            .into_iter()
            .enumerate()
            .map(|(i, rect)| Op::Fill {
                rect,
                radius: DOT / 2.0,
                color: [r, g, b, if i == self.current { a } else { a * FAINT }],
            })
            .collect()
    }

    /// What a click at `at` sends the core: the page of the dot there.
    pub fn at(&self, panel: Rect, at: Point) -> Option<HostEvent> {
        self.select(self.rects(panel).iter().position(|r| contains(*r, at))?)
    }

    /// What pressing dot `index` (its accessible button, on `rects(panel)[index]`) sends the core.
    pub fn select(&self, index: usize) -> Option<HostEvent> {
        Some(HostEvent::SelectPage {
            plugin: self.pages.get(index)?.clone(),
        })
    }

    /// What a screen reader reads for dot `index`.
    pub fn label(&self, index: usize, text: &HostText) -> String {
        text.render(
            &Message::new("page-dot")
                .arg("page", index as u64 + 1)
                .arg("pages", self.pages.len() as u64),
        )
    }
}
