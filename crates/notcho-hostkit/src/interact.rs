//! The expanded slot's controls taking input where the host draws them itself (spec §10.3, §10.5,
//! §19), as SwiftUI's controls do on the Mac: which control the pointer is on, the press, hover and
//! keyboard focus, a slider's value under the pointer, and the values the user holds
//! (`ControlInput`). The Windows host draws with Direct2D, so it has no native controls.

use std::collections::HashMap;
use std::mem;

use notcho_protocol::component::{Component, SliderProps};
use notcho_protocol::event::{HostEvent, Key, KeyEvent};

use crate::arrange::{Arranged, Font, Measure, metrics};
use crate::controls::{ControlAction, ControlInput};
use crate::geometry::{Point, Rect};
use crate::look::{Border, NotchColor};
use crate::paint::{Op, Scroll, field_text};
use crate::palette;
use crate::render::{Identity, RenderNode};
use crate::text_edit::{Edit, TextEdit};

/// A node's identities from the root down, the root's own left out (`focus_order`'s paths).
pub type Path = Vec<Identity>;

/// A `Pressable`'s opacity while hovered and while pressed (spec §10.5).
pub const HOVERED: f64 = 0.8;
pub const PRESSED: f64 = 0.6;
/// The ring around the control with the keyboard focus.
pub const FOCUS_RING: f64 = 2.0;
/// The text caret's width, and the selection's opacity over the accent colour.
pub const CARET_WIDTH: f64 = 1.0;
const SELECTION: f64 = 0.35;

/// The innermost control whose box (its padding box) holds `at`, outside `accessibilityHidden`
/// subtrees, the last drawn on top; a `Menu`'s items are in its popup. It takes the press even
/// when it takes no input, so a control inside a `Pressable` keeps its own.
pub fn control_at(node: &RenderNode, arranged: &Arranged, at: Point) -> Option<Path> {
    // A list clips what overflows it: a row scrolled partly out takes no press outside it.
    let clipped = matches!(node.component, Component::List(_)) && !contains(arranged.frame, at);
    if node.accessibility.hidden || clipped {
        return None;
    }
    if !node.is_control() || matches!(node.component, Component::Pressable(_)) {
        let inner = node
            .children
            .iter()
            .zip(&arranged.children)
            .rev()
            .find_map(|(child, a)| {
                let mut path = control_at(child, a, at)?;
                path.insert(0, child.id.clone());
                Some(path)
            });
        if inner.is_some() {
            return inner;
        }
    }
    (node.is_control() && contains(arranged.frame, at)).then(Vec::new)
}

/// Each control's path, node and box (a `Pressable`'s padding box, another's content box), in
/// tree order, with the part of it in sight: a `List` clips what overflows it, so a row scrolled
/// partly out shows, and takes the pointer, only inside it, and one wholly out nowhere (`None`).
/// A `Menu`'s items are in its popup.
pub fn controls<'a>(
    node: &'a RenderNode,
    arranged: &Arranged,
) -> Vec<(Path, &'a RenderNode, Rect, Option<Rect>)> {
    let mut out = Vec::new();
    placed(node, arranged, &mut Vec::new(), None, &mut out);
    out
}

fn placed<'a>(
    node: &'a RenderNode,
    at: &Arranged,
    path: &mut Path,
    clip: Option<Rect>,
    out: &mut Vec<(Path, &'a RenderNode, Rect, Option<Rect>)>,
) {
    if node.is_control() {
        let rect = match node.component {
            Component::Pressable(_) => at.frame,
            _ => at.content,
        };
        let shown = clip.map_or(rect, |clip| cut(rect, clip));
        let visible = (shown.width > 0.0 && shown.height > 0.0).then_some(shown);
        out.push((path.clone(), node, rect, visible));
    }
    if matches!(node.component, Component::Menu(_)) {
        return;
    }
    let clip = match node.component {
        Component::List(_) => Some(clip.map_or(at.frame, |clip| cut(at.frame, clip))),
        _ => clip,
    };
    for (child, arranged) in node.children.iter().zip(&at.children) {
        path.push(child.id.clone());
        placed(child, arranged, path, clip, out);
        path.pop();
    }
}

/// The part of `r` inside `clip`; empty where they don't meet.
fn cut(r: Rect, clip: Rect) -> Rect {
    let (x, y) = (r.x.max(clip.x), r.y.max(clip.y));
    let width = (r.max_x().min(clip.max_x()) - x).max(0.0);
    let height = (r.max_y().min(clip.max_y()) - y).max(0.0);
    Rect::new(x, y, width, height)
}

/// The node at `path` and where it went.
pub fn located<'a>(
    node: &'a RenderNode,
    arranged: &'a Arranged,
    path: &[Identity],
) -> Option<(&'a RenderNode, &'a Arranged)> {
    let Some((first, rest)) = path.split_first() else {
        return Some((node, arranged));
    };
    let i = node.children.iter().position(|c| c.id == *first)?;
    located(&node.children[i], arranged.children.get(i)?, rest)
}

/// The value a slider drawn in `r` (its content box) shows with the pointer at `x`: along its
/// track, which runs between the knob's centres at either end, mirrored right to left, then
/// snapped to its step and held within its range.
pub fn slider_value(slider: &SliderProps, r: Rect, x: f64, right_to_left: bool) -> f64 {
    let knob = metrics::SLIDER_KNOB;
    let track = (r.width - knob).max(0.0);
    let along = if track > 0.0 {
        ((x - r.x - knob / 2.0) / track).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let along = if right_to_left { 1.0 - along } else { along };
    stepped(slider, slider.min + along * (slider.max - slider.min))
}

/// `value` snapped to the slider's step from its minimum, within its range.
fn stepped(slider: &SliderProps, value: f64) -> f64 {
    let snapped = match slider.step.filter(|s| *s > 0.0) {
        Some(step) => slider.min + ((value - slider.min) / step).round() * step,
        None => value,
    };
    snapped.clamp(slider.min, slider.max)
}

/// Whether `p` is in `r`, its top and left edges in, its bottom and right out.
pub(crate) fn contains(r: Rect, p: Point) -> bool {
    p.x >= r.x && p.x < r.max_x() && p.y >= r.y && p.y < r.max_y()
}

/// How a control looks for the pointer and the keyboard, whichever toolkit tracks them: the Windows
/// host's `Controls`, or GTK's state flags on the Linux host's native widgets.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Highlight {
    /// The pointer is on it.
    pub hovered: bool,
    /// A press began on it; it shows only while the pointer is still on it.
    pub pressed: bool,
    /// It has the keyboard focus.
    pub focused: bool,
}

impl Highlight {
    /// A hovered `Pressable` dims (more while pressed), and the focused control gets a ring.
    pub fn apply(self, node: &mut RenderNode) {
        if self.hovered && matches!(node.component, Component::Pressable(_)) {
            node.style.opacity *= if self.pressed { PRESSED } else { HOVERED };
        }
        if self.focused {
            node.style.border = Some(Border {
                width: FOCUS_RING,
                color: NotchColor::Named("accent".into()),
            });
        }
    }
}

/// What the host does for the controls.
#[derive(Debug, Clone, PartialEq)]
pub enum InputAction {
    Send(HostEvent),
    /// Call `flush_due(path, drag)` after `seconds`: a slider's throttle.
    After {
        seconds: f64,
        path: Path,
        drag: u64,
    },
    /// Open the `Menu` at `path`'s popup; a chosen item's `press` is sent.
    Menu(Path),
    /// A text field took the keyboard, or let it go (`Keyboard::text_field`).
    TextField(bool),
}

/// What assistive technology asks of a control.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Press a button, a `Pressable` or a toggle, open a menu, or focus a text field.
    Press,
    Focus,
    /// Set a slider to a value, or a text field to a text.
    Number(f64),
    Text(String),
    /// Move a slider one step up or down: its `step`, else a tenth of its range.
    Step(bool),
}

/// Where the focused text field's caret and selection go, in points, and how its text moves to
/// keep the caret in view.
#[derive(Debug, Clone, PartialEq)]
pub struct Caret {
    pub rect: Rect,
    /// Cut to the field's text box.
    pub selection: Option<Rect>,
    /// The field's text box.
    pub text: Rect,
    /// Its text, wider than the box, drawn unwrapped and moved; none while it fits.
    pub marquee: Option<Scroll>,
}

impl Caret {
    /// The field's text among the painted `ops` moved as `marquee` says.
    pub fn scroll(&self, ops: &mut [Op]) {
        for op in ops {
            if let Op::Text { rect, marquee, .. } = op
                && *rect == self.text
            {
                *marquee = self.marquee;
            }
        }
    }

    /// The selection, in the accent colour, then the caret, in the primary.
    pub fn ops(&self) -> Vec<Op> {
        let [r, g, b, a] = palette::named("accent").expect("a palette colour");
        let selection = self.selection.map(|rect| Op::Fill {
            rect,
            radius: 0.0,
            color: [r, g, b, a * SELECTION],
        });
        let caret = Op::Fill {
            rect: self.rect,
            radius: 0.0,
            color: palette::named("primary").expect("a palette colour"),
        };
        selection.into_iter().chain([caret]).collect()
    }
}

/// Whether the caret shows `age` seconds after it last moved, blinking on and off for `half`
/// seconds each (the system's blink time) until `timeout` seconds (the system's caret timeout;
/// `None`: never), then shown; and the seconds until that changes. Steady with no blink (`None`:
/// the system's is off, or Reduce Motion is on).
pub fn caret_blink(age: f64, half: Option<f64>, timeout: Option<f64>) -> (bool, Option<f64>) {
    let age = age.max(0.0);
    let Some(half) = half.filter(|h| *h > 0.0) else {
        return (true, None);
    };
    let left = timeout.map_or(f64::INFINITY, |t| t - age);
    if left <= 0.0 {
        return (true, None);
    }
    let phase = age % (2.0 * half);
    if phase < half {
        (true, Some((half - phase).min(left)))
    } else {
        (false, Some((2.0 * half - phase).min(left)))
    }
}

/// How often a drag held past a text field's edge selects one more cluster, in seconds.
pub const AUTO_SCROLL: f64 = 0.05;

/// What a press in a text field does: put the caret, select to it (Shift, or a drag), or select
/// the word (a double-click).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Click {
    Place,
    Extend,
    Word,
}

/// A held value, by the kind of control; a text field's edits too.
#[derive(Debug)]
enum Held {
    Toggle(ControlInput<bool>),
    Slider(ControlInput<f64>),
    Field(ControlInput<String>, TextEdit),
}

/// The expanded slot's controls on one display.
#[derive(Debug, Default)]
pub struct Controls {
    /// The plugin and run whose tree it is: a new one draws the slot afresh, state dropped.
    owner: Option<(String, u32)>,
    revision: u64,
    held: HashMap<Path, Held>,
    hovered: Option<Path>,
    pressed: Option<Path>,
    focused: Option<Path>,
    /// Where the pointer last dragged the pressed text field's selection to.
    dragged: Option<Point>,
}

impl Controls {
    /// `plugin`'s run `run` drew `tree` at `revision`: each control's value is the plugin's again
    /// unless the user holds it; a control gone loses its state, and a text field gone with the
    /// keyboard lets it go.
    pub fn drawn(
        &mut self,
        plugin: &str,
        run: u32,
        revision: u64,
        tree: &RenderNode,
    ) -> Vec<InputAction> {
        let owner = Some((plugin.to_owned(), run));
        let mut actions = Vec::new();
        if self.owner != owner {
            if self.editing() {
                actions.push(InputAction::TextField(false));
            }
            *self = Self {
                owner,
                ..Self::default()
            };
        }
        self.revision = revision;
        let editing = self.editing();
        let mut old = mem::take(&mut self.held);
        let mut controls = Vec::new();
        collect(tree, &mut Vec::new(), &mut controls);
        for (path, node) in &controls {
            let handlers = node.handlers.clone();
            let held = match (&node.component, old.remove(path)) {
                (Component::Toggle(t), Some(Held::Toggle(mut input))) => {
                    input.drawn(t.value, revision, handlers);
                    Held::Toggle(input)
                }
                (Component::Toggle(t), _) => {
                    Held::Toggle(ControlInput::new(t.value, revision, handlers))
                }
                (Component::Slider(s), Some(Held::Slider(mut input))) => {
                    input.drawn(s.value, revision, handlers);
                    Held::Slider(input)
                }
                (Component::Slider(s), _) => {
                    Held::Slider(ControlInput::new(s.value, revision, handlers))
                }
                (Component::TextField(f), Some(Held::Field(mut input, mut edit))) => {
                    input.drawn(f.value.clone(), revision, handlers);
                    if !edit.composing() {
                        edit.redrawn(input.value());
                    }
                    Held::Field(input, edit)
                }
                (Component::TextField(f), _) => Held::Field(
                    ControlInput::new(f.value.clone(), revision, handlers),
                    TextEdit::new(f.value.clone()),
                ),
                _ => continue,
            };
            self.held.insert(path.clone(), held);
        }
        let order = tree.focus_order();
        let gone = |path: &Option<Path>| path.as_ref().is_some_and(|p| !order.contains(p));
        if gone(&self.focused) {
            self.focused = None;
        }
        if editing && !self.editing() {
            actions.push(InputAction::TextField(false));
        }
        if gone(&self.hovered) {
            self.hovered = None;
        }
        if gone(&self.pressed) {
            self.pressed = None;
        }
        actions
    }

    /// `tree` as the host draws it and tells assistive technology: the values the user holds, a
    /// `Pressable`'s highlight, and a ring around the control with the keyboard focus.
    pub fn shown(&self, tree: &RenderNode) -> RenderNode {
        let mut shown = tree.clone();
        self.show(&mut shown, &mut Vec::new());
        shown
    }

    fn show(&self, node: &mut RenderNode, path: &mut Path) {
        match (&mut node.component, self.held.get(path.as_slice())) {
            (Component::Toggle(t), Some(Held::Toggle(input))) => t.value = *input.value(),
            (Component::Slider(s), Some(Held::Slider(input))) => s.value = *input.value(),
            (Component::TextField(f), Some(Held::Field(input, _))) => {
                f.value.clone_from(input.value())
            }
            _ => {}
        }
        let at = |p: &Option<Path>| p.as_deref() == Some(path.as_slice());
        Highlight {
            hovered: at(&self.hovered),
            pressed: at(&self.pressed),
            focused: at(&self.focused),
        }
        .apply(node);
        for child in &mut node.children {
            path.push(child.id.clone());
            self.show(child, path);
            path.pop();
        }
    }

    /// The slot closed or went: the keyboard focus leaves its controls.
    pub fn blur(&mut self) -> Vec<InputAction> {
        self.focus(None)
    }

    /// The control with the keyboard focus, for assistive technology.
    pub fn focused(&self) -> Option<&Path> {
        self.focused.as_ref()
    }

    /// The pointer moved to `at` over the slot, or left it (`None`); a slider being dragged
    /// follows it.
    pub fn moved(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        at: Option<Point>,
        right_to_left: bool,
    ) -> Vec<InputAction> {
        self.hovered = at.and_then(|at| enabled_at(tree, arranged, at));
        let (Some(at), Some(path)) = (at, self.pressed.clone()) else {
            return Vec::new();
        };
        let slider = located(tree, arranged, &path).map(|(node, a)| (&node.component, a));
        match (slider, self.held.get_mut(&path)) {
            (Some((Component::Slider(slider), a)), Some(Held::Slider(input))) => {
                let value = slider_value(slider, a.content, at.x, right_to_left);
                scheduled(input.slide(value), &path)
            }
            _ => Vec::new(),
        }
    }

    /// The left button went down at `at`: the control there is pressed; a slider jumps there and
    /// starts dragging, a text field takes the keyboard, and one that had it lets it go.
    pub fn down(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        at: Point,
        right_to_left: bool,
    ) -> Vec<InputAction> {
        let hit = enabled_at(tree, arranged, at);
        self.dragged = None;
        self.hovered.clone_from(&hit);
        self.pressed.clone_from(&hit);
        let mut actions = Vec::new();
        let Some(path) = hit else {
            actions.extend(self.focus(None));
            return actions;
        };
        match self.held.get_mut(&path) {
            Some(Held::Slider(input)) => {
                input.editing(true);
                actions.extend(self.focus(None));
                actions.extend(self.moved(tree, arranged, Some(at), right_to_left));
            }
            Some(Held::Field(..)) => actions.extend(self.focus(Some(path))),
            _ => actions.extend(self.focus(None)),
        }
        actions
    }

    /// The left button went up at `at`: the press lands if it is still on the control it began
    /// on; a slider's drag ends wherever it is.
    pub fn up(&mut self, tree: &RenderNode, arranged: &Arranged, at: Point) -> Vec<InputAction> {
        self.dragged = None;
        let Some(path) = self.pressed.take() else {
            return Vec::new();
        };
        if let Some(Held::Slider(input)) = self.held.get_mut(&path) {
            return scheduled(input.editing(false), &path);
        }
        if enabled_at(tree, arranged, at).as_ref() != Some(&path) {
            return Vec::new();
        }
        self.activate(tree, &path)
    }

    /// A key the panel got: Tab moves the focus between the controls in tree order; Space presses
    /// the focused control; while a text field has the focus, a typed character goes into it at
    /// the caret, the arrows move the caret (selecting with Shift) and Return submits it. `None`
    /// leaves the key to `Keyboard`.
    pub fn key(&mut self, tree: &RenderNode, key: KeyEvent) -> Option<Vec<InputAction>> {
        if key.key == Key::Tab {
            let next = tree.next_focus(self.focused.as_deref(), key.modifiers.shift)?;
            return Some(self.focus(Some(next)));
        }
        let path = self.focused.clone()?;
        let select = key.modifiers.shift;
        match (self.held.get_mut(&path), key.key) {
            (Some(Held::Field(..)), Key::Character(c)) => self.edit(Edit::Insert(c.into())),
            (Some(Held::Field(..)), Key::Left) if key.modifiers.control => {
                self.edit(Edit::WordLeft { select })
            }
            (Some(Held::Field(..)), Key::Right) if key.modifiers.control => {
                self.edit(Edit::WordRight { select })
            }
            (Some(Held::Field(..)), Key::Left) => self.edit(Edit::Left { select }),
            (Some(Held::Field(..)), Key::Right) => self.edit(Edit::Right { select }),
            (Some(Held::Field(input, _)), Key::Return) => Some(scheduled(input.submit(), &path)),
            (_, Key::Character(' ')) => Some(self.activate(tree, &path)),
            _ => None,
        }
    }

    /// An edit of the focused text field: a change sends `onChange`, and any edit ends an IME
    /// composition. `None` when no text field has the focus, so the key is the panel's.
    pub fn edit(&mut self, edit: Edit) -> Option<Vec<InputAction>> {
        let path = self.focused.clone()?;
        let Some(Held::Field(input, field)) = self.held.get_mut(&path) else {
            return None;
        };
        if field.apply(edit) {
            return Some(scheduled(input.change(field.text().to_owned()), &path));
        }
        // A composition the edit ended shows the text again.
        input.uncompose(field.text().to_owned());
        Some(Vec::new())
    }

    /// The focused text field's selected text, for Ctrl+C and Ctrl+X; none when nothing is.
    pub fn copied(&self) -> Option<String> {
        let Some(Held::Field(_, field)) = self.focused.as_ref().and_then(|p| self.held.get(p))
        else {
            return None;
        };
        Some(field.selected().to_owned()).filter(|s| !s.is_empty())
    }

    /// The focused text field's text as it shows it (`TextEdit::shown`, the IME's composition
    /// in it) and its selection for assistive technology: where it started and where the caret
    /// is, byte offsets into that text; none while no text field has the focus.
    pub fn text_selection(&self) -> Option<(String, usize, usize)> {
        let Some(Held::Field(_, field)) = self.focused.as_ref().and_then(|p| self.held.get(p))
        else {
            return None;
        };
        let (shown, caret, selection) = field.shown();
        let anchor = if selection.start == caret {
            selection.end
        } else {
            selection.start
        };
        Some((shown, anchor, caret))
    }

    /// The IME composes `preedit` in the focused text field, shown and held there, not sent;
    /// empty when it is cancelled. Whether a text field has the focus.
    pub fn compose(&mut self, preedit: String) -> bool {
        let Some(Held::Field(input, field)) =
            self.focused.as_ref().and_then(|p| self.held.get_mut(p))
        else {
            return false;
        };
        field.compose(preedit);
        if field.composing() {
            input.compose(field.shown().0);
        } else {
            input.uncompose(field.text().to_owned());
        }
        true
    }

    /// A click at `at` in the focused text field puts its caret there, or selects to there with
    /// Shift (`select`), given how `measure` measures its text, and ends a composition; whether
    /// it was in that field.
    pub fn place(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        at: Point,
        measure: &dyn Measure,
        right_to_left: bool,
        select: bool,
    ) -> bool {
        let click = if select { Click::Extend } else { Click::Place };
        self.click(tree, arranged, at, measure, right_to_left, click)
    }

    /// A double-click at `at` in the focused text field selects the word there
    /// (`Edit::SelectWord`), given how `measure` measures its text; whether it was in that field.
    pub fn select_word(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        at: Point,
        measure: &dyn Measure,
        right_to_left: bool,
    ) -> bool {
        self.click(tree, arranged, at, measure, right_to_left, Click::Word)
    }

    fn click(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        at: Point,
        measure: &dyn Measure,
        right_to_left: bool,
        click: Click,
    ) -> bool {
        let Some(path) = self.focused.clone() else {
            return false;
        };
        let inside = located(tree, arranged, &path).is_some_and(|(_, a)| contains(a.frame, at));
        inside && self.put(tree, arranged, &path, at, measure, right_to_left, click)
    }

    /// The pointer, pressed in the focused text field, moved to `at`: it selects from where the
    /// press put the caret to there, past the field's ends to them; whether it did.
    pub fn drag(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        at: Point,
        measure: &dyn Measure,
        right_to_left: bool,
    ) -> bool {
        match self.pressed.clone() {
            Some(path) if self.focused.as_ref() == Some(&path) => {
                self.dragged = Some(at);
                self.put(
                    tree,
                    arranged,
                    &path,
                    at,
                    measure,
                    right_to_left,
                    Click::Extend,
                )
            }
            _ => false,
        }
    }

    /// Every `AUTO_SCROLL` seconds while a drag in the focused text field is held past its text
    /// box's edge: the selection takes one more cluster that way, and the text moves to show it.
    /// Whether it did; not at the text's end, nor inside the box.
    pub fn auto_scroll(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        right_to_left: bool,
    ) -> bool {
        let (Some(path), Some(at)) = (self.pressed.as_ref(), self.dragged) else {
            return false;
        };
        if self.focused.as_ref() != Some(path) {
            return false;
        }
        let (Some((_, a)), Some(Held::Field(_, field))) =
            (located(tree, arranged, path), self.held.get_mut(path))
        else {
            return false;
        };
        let text = field_text(a.content, 0.0);
        let toward_end = if at.x > text.max_x() {
            !right_to_left
        } else if at.x < text.x {
            right_to_left
        } else {
            return false;
        };
        let caret = field.caret();
        field.apply(if toward_end {
            Edit::Right { select: true }
        } else {
            Edit::Left { select: true }
        });
        field.caret() != caret
    }

    /// The caret of the text field at `path` goes to `at`, selecting with `select`, and a
    /// composition ends; whether it is a text field.
    #[allow(clippy::too_many_arguments)]
    fn put(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        path: &[Identity],
        at: Point,
        measure: &dyn Measure,
        right_to_left: bool,
        click: Click,
    ) -> bool {
        let (Some((_, a)), Some(Held::Field(input, field))) =
            (located(tree, arranged, path), self.held.get_mut(path))
        else {
            return false;
        };
        let width = |text: &str| measure.text(text, &Font::CONTROL, None, Some(1)).width;
        let text = field_text(a.content, line(measure, &field.shown().0));
        let along = if right_to_left {
            text.max_x() - at.x
        } else {
            at.x - text.x
        };
        let x = along + field.scrolled();
        field.apply(match click {
            Click::Word => Edit::SelectWord {
                index: field.cluster_at(x, &width),
            },
            click => Edit::Place {
                index: field.index_at(x, &width),
                select: click == Click::Extend,
            },
        });
        input.uncompose(field.text().to_owned());
        true
    }

    /// Where the focused text field's caret and selection are drawn, given how `measure`
    /// measures its text; none while no text field has the focus.
    pub fn caret(
        &mut self,
        tree: &RenderNode,
        arranged: &Arranged,
        measure: &dyn Measure,
        right_to_left: bool,
    ) -> Option<Caret> {
        let path = self.focused.as_ref()?;
        let (_, a) = located(tree, arranged, path)?;
        let Some(Held::Field(_, field)) = self.held.get_mut(path) else {
            return None;
        };
        let (shown, caret, selection) = field.shown();
        let line = line(measure, &shown);
        let text = field_text(a.content, line);
        let width = |end: usize| {
            measure
                .text(&shown[..end], &Font::CONTROL, None, Some(1))
                .width
        };
        let full = width(shown.len());
        // The caret takes the last points after the text.
        let room = text.width - CARET_WIDTH;
        let scroll = field.scroll(width(caret), full, room);
        // The caret's edge, and the side of it the caret is drawn on.
        let x = |end: usize| {
            let along = width(end) - scroll;
            if right_to_left {
                text.max_x() - along
            } else {
                text.x + along
            }
        };
        let left = if right_to_left { CARET_WIDTH } else { 0.0 };
        let (toward, start) = if right_to_left {
            (-1.0, text.width - full)
        } else {
            (1.0, 0.0)
        };
        Some(Caret {
            rect: Rect::new(x(caret) - left, text.y, CARET_WIDTH, line),
            selection: (!selection.is_empty()).then(|| {
                let (a, b) = (x(selection.start), x(selection.end));
                let (from, to) = (a.min(b).max(text.x), a.max(b).min(text.max_x()));
                Rect::new(from, text.y, (to - from).max(0.0), line)
            }),
            text,
            marquee: (full > room).then_some(Scroll {
                shift: start - toward * scroll,
                copy: toward * (full + text.width),
            }),
        })
    }

    /// What assistive technology asks of the control at `path`; nothing for one that takes no
    /// input.
    pub fn request(
        &mut self,
        tree: &RenderNode,
        path: &[Identity],
        request: Request,
    ) -> Vec<InputAction> {
        if !tree.focus_order().iter().any(|p| p == path) {
            return Vec::new();
        }
        let path = path.to_vec();
        let slider = match located_node(tree, &path).map(|n| &n.component) {
            Some(Component::Slider(s)) => Some(s.clone()),
            _ => None,
        };
        match (request, self.held.get_mut(&path), slider) {
            (Request::Press, Some(Held::Field(..)), _) | (Request::Focus, ..) => {
                self.focus(Some(path))
            }
            (Request::Press, ..) => self.activate(tree, &path),
            (Request::Number(value), Some(Held::Slider(input)), Some(slider)) => {
                scheduled(input.slide(stepped(&slider, value)), &path)
            }
            (Request::Step(up), Some(Held::Slider(input)), Some(slider)) => {
                let step = slider.step.unwrap_or((slider.max - slider.min) / 10.0);
                let value = input.value() + if up { step } else { -step };
                scheduled(input.slide(stepped(&slider, value)), &path)
            }
            (Request::Text(text), Some(Held::Field(input, field)), _) => {
                field.redrawn(&text);
                scheduled(input.change(text), &path)
            }
            _ => Vec::new(),
        }
    }

    /// The throttle's time came for the flush `drag` of the slider at `path` scheduled.
    pub fn flush_due(&mut self, path: &[Identity], drag: u64) -> Vec<InputAction> {
        match self.held.get_mut(path) {
            Some(Held::Slider(input)) => scheduled(input.flush_due(drag), path),
            _ => Vec::new(),
        }
    }

    /// The user chose item `item` of the popup the `Menu` at `path` opened: its `onSelect`;
    /// nothing for a disabled item or a menu gone.
    pub fn choose(&self, tree: &RenderNode, path: &[Identity], item: usize) -> Vec<InputAction> {
        located_node(tree, path)
            .filter(|menu| matches!(menu.component, Component::Menu(_)))
            .and_then(|menu| menu.children.get(item)?.press(self.revision))
            .map(InputAction::Send)
            .into_iter()
            .collect()
    }

    /// A press lands on the control at `path`:a button or `Pressable` sends `onPress`, a toggle
    /// flips, a menu opens.
    fn activate(&mut self, tree: &RenderNode, path: &[Identity]) -> Vec<InputAction> {
        let node = located_node(tree, path);
        match (node.map(|n| &n.component), self.held.get_mut(path)) {
            (Some(Component::Toggle(_)), Some(Held::Toggle(input))) => {
                let flipped = !input.value();
                scheduled(input.change(flipped), path)
            }
            (Some(Component::Menu(_)), _) => vec![InputAction::Menu(path.to_vec())],
            _ => node
                .and_then(|n| n.press(self.revision))
                .map(InputAction::Send)
                .into_iter()
                .collect(),
        }
    }

    /// The keyboard focus moves to `path`, or off the controls; a text field it leaves or reaches
    /// lets the keyboard go or takes it.
    fn focus(&mut self, path: Option<Path>) -> Vec<InputAction> {
        let was = self.editing();
        self.focused = path;
        match (was, self.editing()) {
            (true, false) => vec![InputAction::TextField(false)],
            (false, true) => vec![InputAction::TextField(true)],
            _ => Vec::new(),
        }
    }

    /// Whether a text field has the focus.
    pub fn editing(&self) -> bool {
        let focused = self.focused.as_ref().and_then(|path| self.held.get(path));
        matches!(focused, Some(Held::Field(..)))
    }
}

/// A line of a text field's text: `text`'s, or a space's while it is empty.
fn line(measure: &dyn Measure, text: &str) -> f64 {
    let sample = if text.is_empty() { " " } else { text };
    measure.text(sample, &Font::CONTROL, None, Some(1)).height
}

/// The control at `at`, if it takes input.
fn enabled_at(tree: &RenderNode, arranged: &Arranged, at: Point) -> Option<Path> {
    control_at(tree, arranged, at)
        .filter(|path| located_node(tree, path).is_some_and(RenderNode::is_enabled))
}

fn located_node<'a>(node: &'a RenderNode, path: &[Identity]) -> Option<&'a RenderNode> {
    let Some((first, rest)) = path.split_first() else {
        return Some(node);
    };
    located_node(node.children.iter().find(|c| c.id == *first)?, rest)
}

/// Every node under `node`, with its path.
fn collect<'a>(node: &'a RenderNode, path: &mut Path, found: &mut Vec<(Path, &'a RenderNode)>) {
    found.push((path.clone(), node));
    for child in &node.children {
        path.push(child.id.clone());
        collect(child, path, found);
        path.pop();
    }
}

/// A control's actions as the host's, its throttle's flushes naming it.
fn scheduled(actions: Vec<ControlAction>, path: &[Identity]) -> Vec<InputAction> {
    actions
        .into_iter()
        .map(|action| match action {
            ControlAction::Send(event) => InputAction::Send(event),
            ControlAction::After { seconds, drag } => InputAction::After {
                seconds,
                path: path.to_vec(),
                drag,
            },
        })
        .collect()
}
