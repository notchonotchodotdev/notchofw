//! A `List` scrolls its rows vertically when they are taller than the space the panel gives it
//! (spec §10.5), as SwiftUI's `ScrollView` does on the Mac: the wheel or touchpad over it moves
//! them, held between its first row and its last. The hosts keep one `Scrolls` per slot and apply
//! it to each arrangement before drawing, hit testing and placing controls.

use std::collections::HashMap;

use notcho_protocol::component::Component;

use crate::arrange::Arranged;
use crate::geometry::{Point, Rect};
use crate::interact::{Path, contains};
use crate::render::RenderNode;

/// The points one notch of a wheel without fine steps scrolls.
pub const WHEEL_STEP: f64 = 40.0;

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
}

impl Scrolls {
    /// Moves each list's rows up by its scroll, held within what overflows now; a row out of sight
    /// takes no room, so nothing is drawn or pressed there. A list gone, or that fits, keeps none.
    pub fn apply(&mut self, tree: &RenderNode, arranged: &mut Arranged) {
        self.limits.clear();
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
