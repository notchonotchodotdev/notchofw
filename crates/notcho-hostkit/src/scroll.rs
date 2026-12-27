//! A `List` scrolls its rows vertically when they are taller than the space the panel gives it
//! (spec §10.5), as SwiftUI's `ScrollView` does on the Mac: the wheel or touchpad over it moves
//! them, held between its first row and its last, and assistive technology scrolls a row into
//! view (`scroll_into_view`). A bar at its trailing edge shows where it is (`indicators`). The
//! hosts keep one `Scrolls` per slot and apply it to each arrangement before drawing, hit testing
//! and placing controls.

use std::collections::HashMap;

use notcho_protocol::component::Component;

use crate::arrange::Arranged;
use crate::geometry::{Point, Rect};
use crate::interact::{Path, contains};
use crate::paint::Op;
use crate::palette;
use crate::render::{Identity, RenderNode};

/// The points one notch of a wheel without fine steps scrolls.
pub const WHEEL_STEP: f64 = 40.0;

/// How wide a list's scroll bar is, and how far from its edge.
pub const INDICATOR: f64 = 3.0;

/// How far to scroll a view `view` tall so a control from `top` to `bottom` in it shows: its top
/// above the view or when it is taller than the view, its bottom below it, else not at all.
pub fn reveal(top: f64, bottom: f64, view: f64) -> f64 {
    (bottom - view).max(0.0).min(top)
}

#[derive(Debug, Default, Clone)]
pub struct Scrolls {
    /// How far each list's rows moved up.
    offsets: HashMap<Path, f64>,
    /// How far each list's rows can move: how much taller they are than it, at the last `apply`.
    limits: HashMap<Path, f64>,
    /// Where each list that overflows showed its rows, at the last `apply`.
    views: HashMap<Path, Rect>,
    /// Where each row of a list that overflows is, from its list's top, unscrolled.
    rows: HashMap<Path, (f64, f64)>,
}

impl Scrolls {
    /// Moves each list's rows up by its scroll, held within what overflows now; a row out of sight
    /// takes no room, so nothing is drawn or pressed there. A list gone, or that fits, keeps none.
    pub fn apply(&mut self, tree: &RenderNode, arranged: &mut Arranged) {
        self.limits.clear();
        self.views.clear();
        self.rows.clear();
        self.walk(tree, arranged, &mut Vec::new());
        let limits = &self.limits;
        self.offsets.retain(|path, _| limits.contains_key(path));
    }

    fn walk(&mut self, node: &RenderNode, a: &mut Arranged, path: &mut Path) {
        let list = matches!(node.component, Component::List(_));
        let content = a.content;
        if list {
            let bottom = a
                .children
                .iter()
                .map(|c| c.frame.max_y())
                .fold(content.y, f64::max);
            let limit = bottom - content.max_y();
            if limit > 0.0 {
                self.limits.insert(path.clone(), limit);
                self.views.insert(path.clone(), content);
                for (child, arranged) in node.children.iter().zip(&a.children) {
                    let mut row = path.clone();
                    row.push(child.id.clone());
                    let frame = arranged.frame;
                    let rows = (frame.y - content.y, frame.max_y() - content.y);
                    self.rows.insert(row, rows);
                }
                let offset = self.offsets.get(path).map_or(0.0, |o| o.clamp(0.0, limit));
                self.offsets.insert(path.clone(), offset);
                for child in &mut a.children {
                    moved(child, -offset);
                }
            }
        }
        for (child, arranged) in node.children.iter().zip(&mut a.children) {
            path.push(child.id.clone());
            self.walk(child, arranged, path);
            path.pop();
        }
        if self.limits.contains_key(path.as_slice()) {
            for child in &mut a.children {
                if child.frame.max_y() <= content.y || child.frame.y >= content.max_y() {
                    collapse(child, content.y);
                }
            }
        }
    }

    /// The wheel moved `dy` points at `at` (down positive, as the content moves up): the innermost
    /// list there that overflows scrolls. Whether one moved, so the host draws again.
    pub fn wheel(&mut self, tree: &RenderNode, arranged: &Arranged, at: Point, dy: f64) -> bool {
        let Some(path) = self.list_at(tree, arranged, at, &mut Vec::new()) else {
            return false;
        };
        let limit = self.limits[&path];
        let offset = self.offsets.entry(path).or_default();
        let next = (*offset + dy).clamp(0.0, limit);
        let moved = next != *offset;
        *offset = next;
        moved
    }

    /// Assistive technology asked to show the node at `path`: each list that overflows around it
    /// scrolls as little as shows its row holding it, as of the last `apply`. Whether one moved.
    pub fn scroll_into_view(&mut self, path: &[Identity]) -> bool {
        let mut moved = false;
        for (list, offset) in &mut self.offsets {
            let row = path
                .get(..list.len() + 1)
                .filter(|row| row.starts_with(list));
            let Some(&(top, bottom)) = row.and_then(|row| self.rows.get(row)) else {
                continue;
            };
            let view = self.views[list].height;
            let next = (*offset + reveal(top - *offset, bottom - *offset, view))
                .clamp(0.0, self.limits[list]);
            moved |= next != *offset;
            *offset = next;
        }
        moved
    }

    /// A bar at the trailing edge of each list that overflows, as long along it as the share of
    /// its rows in sight and as far down as it is scrolled, as of the last `apply`.
    /// shortcut: a list partly scrolled out of a list around it draws its bar uncut; clip it to
    /// the outer list if nested scrolling lists show up.
    pub fn indicators(&self, right_to_left: bool) -> Vec<Op> {
        let color = palette::named("tertiary").expect("a palette colour");
        self.views
            .iter()
            .map(|(list, view)| {
                let limit = self.limits[list];
                let length = view.height * view.height / (view.height + limit);
                let x = if right_to_left {
                    view.x + INDICATOR
                } else {
                    view.max_x() - 2.0 * INDICATOR
                };
                let y = view.y + (view.height - length) * self.offsets[list] / limit;
                Op::Fill {
                    rect: Rect::new(x, y, INDICATOR, length),
                    radius: INDICATOR / 2.0,
                    color,
                }
            })
            .collect()
    }

    fn list_at(&self, node: &RenderNode, a: &Arranged, at: Point, path: &mut Path) -> Option<Path> {
        if !contains(a.frame, at) {
            return None;
        }
        let inner = node
            .children
            .iter()
            .zip(&a.children)
            .find_map(|(child, arranged)| {
                path.push(child.id.clone());
                let found = self.list_at(child, arranged, at, path);
                path.pop();
                found
            });
        inner.or_else(|| {
            self.limits
                .contains_key(path.as_slice())
                .then(|| path.clone())
        })
    }
}

fn moved(a: &mut Arranged, dy: f64) {
    a.frame.y += dy;
    a.content.y += dy;
    for child in &mut a.children {
        moved(child, dy);
    }
}

fn collapse(a: &mut Arranged, y: f64) {
    a.frame = Rect::new(a.frame.x, y, a.frame.width, 0.0);
    a.content = Rect::new(a.content.x, y, a.content.width, 0.0);
    for child in &mut a.children {
        collapse(child, y);
    }
}
