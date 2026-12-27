//! The native renderer (spec §10.4–§10.6, ADR 0026): an island's trees in GTK 4. notcho-hostkit
//! decides everything, as for the Windows host: `Arranger` lays each slot out with the text sizes
//! measured here in Pango, `Painter` says what to draw, which a `gtk::Snapshot` draws into one
//! picture over the notch, `elements` what the screen reader finds, and `ControlInput` the
//! controlled inputs. Each control is also a native GTK widget where it is drawn, invisible but for
//! a text field's (whose text GTK draws, IME and caret included), so input, focus and AT-SPI are
//! GTK's. Raw toolkit calls only (spec §3.3); drawn by the corpus snapshots on Linux CI
//! (`examples/corpus`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk, pango};
use notcho_hostkit::arrange::{Arranged, Arranger, Font, Measure, Size, SlotBoxes};
use notcho_hostkit::controls::{ControlAction, ControlInput};
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::elements::{Role, elements};
use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::images::ImageStore;
use notcho_hostkit::interact::Highlight;
use notcho_hostkit::layout::Placement;
use notcho_hostkit::look::NotchLook;
use notcho_hostkit::page_dots::PageDots;
use notcho_hostkit::paint::{Op, Painter, Rgba, fitted};
use notcho_hostkit::palette;
use notcho_hostkit::panels::Layer;
use notcho_hostkit::render::{Identity, RenderNode};
use notcho_hostkit::scroll::Scrolls;
use notcho_hostkit::shape::Segment;
use notcho_hostkit::trees::{Content, Shown};
use notcho_protocol::component::{AccessibilityRole, Component, IconName, TextWeight};
use notcho_protocol::event::HostEvent;
use notcho_protocol::tree::Slot;

use crate::fields::covered;
use crate::icons::{self, STROKE_WIDTH, VIEW_BOX};

/// What an island's controls ask of the app.
pub enum RenderEvent {
    /// For the core.
    Send(HostEvent),
    /// A text field took the keyboard, or let it go (`Keyboard::text_field`).
    TextField(bool),
    /// A control's hover, press or keyboard focus changed: draw its highlight.
    Redraw,
}

pub type Events = Rc<dyn Fn(RenderEvent)>;

/// A plugin's decoded image as the renderer draws it.
#[derive(Clone)]
pub struct Image {
    pub texture: gdk::Texture,
    pub size: Size,
}

/// What every island draws with.
pub struct Context<'a> {
    pub images: &'a ImageStore<Image>,
    pub formatter: &'a dyn TextFormatter,
    /// The hosts' own text: what the page dots and a `Sparkline` read.
    pub text: &'a HostText,
    /// The wall clock, epoch seconds: what a `DateText` shows.
    pub now: f64,
    /// Seconds since the notch began showing what it shows, which animations count from.
    pub elapsed: f64,
    pub reduce_motion: bool,
    pub right_to_left: bool,
}

/// One slot's tree where it goes: offered `area`, placed in it at `placement`, clipped to `clip`.
pub struct SlotTree<'a> {
    pub slot: Slot,
    pub shown: Shown<'a>,
    pub area: Rect,
    pub placement: Placement,
    pub clip: Rect,
}

/// The trees `content` names in `look`'s slots (spec §9.1): each compact tree clipped to its box,
/// the expanded one to the notch's shape.
pub fn slot_trees<'a>(
    look: &NotchLook,
    content: &Content<'a>,
    right_to_left: bool,
) -> Vec<SlotTree<'a>> {
    let boxes = SlotBoxes::new(look);
    let shape = look.shape.frame();
    [
        (
            Slot::CompactLeading,
            content.compact_leading,
            boxes.compact_leading,
            SlotBoxes::COMPACT_LEADING,
            boxes.compact_leading,
        ),
        (
            Slot::CompactTrailing,
            content.compact_trailing,
            boxes.compact_trailing,
            SlotBoxes::COMPACT_TRAILING,
            boxes.compact_trailing,
        ),
        (
            Slot::Expanded,
            content.expanded,
            boxes.expanded,
            SlotBoxes::expanded_placement(right_to_left),
            shape,
        ),
    ]
    .into_iter()
    .filter_map(|(slot, shown, area, placement, clip)| {
        Some(SlotTree {
            slot,
            shown: shown?,
            area,
            placement,
            clip,
        })
    })
    .collect()
}

/// What drawing an island left to do.
#[derive(Debug, Default)]
pub struct Drawn {
    /// Draw again on the next frame: something moves.
    pub moving: bool,
    /// Seconds until a `DateText` shows something else.
    pub tick: Option<f64>,
}

/// One island's drawn notch and trees: a fixed box across the window holding the picture of the
/// notch (its shadow, fill and border) with every slot and the page dots in it, the native controls
/// over it, and an invisible element for each part the screen reader reads and each page dot.
pub struct IslandView {
    pub fixed: gtk::Fixed,
    picture: gtk::Picture,
    controls: HashMap<(&'static str, Vec<Identity>), Control>,
    elements: Vec<gtk::Widget>,
    summary: gtk::Box,
    /// Each slot's plugin and run: a new one starts its controls afresh.
    owners: HashMap<&'static str, (String, u32)>,
    events: Events,
    /// How far the expanded slot's lists are scrolled.
    scrolls: Scrolls,
    /// The expanded slot's tree as last drawn and where it went, scrolled, for the wheel.
    expanded: Option<(RenderNode, Arranged)>,
    /// The page dots as last drawn, under the open panel's frame, for a click.
    dots: Option<(PageDots, Rect)>,
}

impl IslandView {
    pub fn new(events: Events) -> Self {
        let fixed = gtk::Fixed::new();
        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Fill);
        picture.set_can_target(false);
        picture.set_accessible_role(gtk::AccessibleRole::Presentation);
        fixed.put(&picture, 0.0, 0.0);
        let summary: gtk::Box = glib::Object::builder()
            .property("accessible-role", gtk::AccessibleRole::Label)
            .build();
        summary.set_can_target(false);
        fixed.put(&summary, 0.0, 0.0);
        Self {
            fixed,
            picture,
            controls: HashMap::new(),
            elements: Vec::new(),
            summary,
            owners: HashMap::new(),
            events,
            scrolls: Scrolls::default(),
            expanded: None,
            dots: None,
        }
    }

    /// The expanded slot's control that has the keyboard.
    pub fn focused(&self) -> Option<Vec<Identity>> {
        self.controls
            .iter()
            .find(|((slot, _), c)| {
                *slot == Slot::Expanded.name()
                    && (c.widget.has_focus() || c.widget.focus_child().is_some())
            })
            .map(|((_, path), _)| path.clone())
    }

    /// Gives the keyboard to the expanded slot's control at `path`.
    pub fn focus(&self, path: &[Identity]) {
        if let Some(control) = self.controls.get(&(Slot::Expanded.name(), path.to_vec())) {
            control.widget.grab_focus();
        }
    }

    /// The wheel moved `dy` points at `at`: the expanded slot's list there scrolls, if it can;
    /// whether it did, so the island draws again.
    pub fn scroll(&mut self, at: Point, dy: f64) -> bool {
        match &self.expanded {
            Some((tree, arranged)) => self.scrolls.wheel(tree, arranged, at, dy),
            None => false,
        }
    }

    /// What a click at `at` sends the core: the page of the dot there.
    pub fn dot_at(&self, at: Point) -> Option<HostEvent> {
        let (dots, panel) = self.dots.as_ref()?;
        dots.at(*panel, at)
    }

    /// Draws the notch's `layers`, then `slots` in it, in a window `size` big, and `dots` under
    /// the open panel; reads the compact slots as one element over `shape`, the notch's frame.
    pub fn show(
        &mut self,
        layers: &[Layer],
        dots: Option<&PageDots>,
        slots: &[SlotTree],
        shape: Option<Rect>,
        size: (f64, f64),
        context: &Context,
    ) -> Drawn {
        for element in self.elements.drain(..) {
            self.fixed.remove(&element);
        }
        let mut drawn = Drawn::default();
        let snapshot = gtk::Snapshot::new();
        notch(&snapshot, layers);
        self.expanded = None;
        let mut seen = Vec::new();
        let mut fields = Vec::new();
        let mut placed = Vec::new();
        for SlotTree {
            slot,
            shown,
            area,
            placement,
            clip,
        } in slots
        {
            let slot = *slot;
            self.own(slot, shown);
            let tree = self.sync(slot, shown, &mut seen, context);
            let measure = Measurer {
                widget: self.picture.clone().upcast(),
                images: context.images,
                plugin: shown.plugin,
            };
            let mut arranged = Arranger::new(&measure, context.formatter, context.now).arrange(
                &tree,
                *area,
                *placement,
                context.right_to_left,
            );
            if slot == Slot::Expanded {
                self.scrolls.apply(&tree, &mut arranged);
            }
            let painting = Painter {
                measure: &measure,
                formatter: context.formatter,
                now: context.now,
                elapsed: context.elapsed,
                reduce_motion: context.reduce_motion,
                right_to_left: context.right_to_left,
            }
            .paint(&tree, &arranged);
            drawn.moving |= painting.moving;
            drawn.tick = match (drawn.tick, painting.tick) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let mut controls = Vec::new();
            place_controls(&tree, &arranged, &mut Vec::new(), &mut controls);
            fields.extend(
                controls
                    .iter()
                    .filter(|(_, _, field)| *field)
                    .map(|(_, rect, _)| *rect),
            );
            placed.extend(
                controls
                    .into_iter()
                    .map(|(path, rect, _)| ((slot.name(), path), rect)),
            );
            snapshot.push_clip(&grect(*clip));
            let texture = |src: &str| context.images.image(shown.plugin, src).cloned();
            paint(&snapshot, &painting.ops, &measure, &texture, &fields);
            snapshot.pop();
            if slot == Slot::Expanded {
                self.read(&tree, &arranged, context);
                self.expanded = Some((tree, arranged));
            }
        }
        self.dots = dots.cloned().zip(shape);
        if let (Some(dots), Some(panel)) = (dots, shape) {
            let measure = Measurer {
                widget: self.picture.clone().upcast(),
                images: context.images,
                plugin: "",
            };
            paint(&snapshot, &dots.ops(panel), &measure, &|_| None, &[]);
            self.dots(dots, panel, context.text);
        }
        let tree_of = |wanted: Slot| {
            slots
                .iter()
                .find(|s| s.slot == wanted)
                .map(|s| s.shown.tree)
        };
        let summary = RenderNode::compact_summary(
            tree_of(Slot::CompactLeading),
            tree_of(Slot::CompactTrailing),
            context.formatter,
            context.now,
        );
        match (summary, shape) {
            (Some(summary), Some(shape)) if tree_of(Slot::Expanded).is_none() => {
                self.summary.set_visible(true);
                self.summary
                    .update_property(&[gtk::accessible::Property::Label(&summary)]);
                self.summary
                    .set_size_request(shape.width as i32, shape.height as i32);
                self.fixed.move_(&self.summary, shape.x, shape.y);
            }
            _ => self.summary.set_visible(false),
        }
        self.controls.retain(|key, control| {
            let keep = seen.contains(key);
            if !keep {
                self.fixed.remove(&control.widget);
            }
            keep
        });
        for (key, rect) in placed {
            if let Some(control) = self.controls.get(&key) {
                control
                    .widget
                    .set_size_request(rect.width.ceil() as i32, rect.height.ceil() as i32);
                self.fixed.move_(&control.widget, rect.x, rect.y);
                // In tree order: a pressable under the controls it holds.
                control
                    .widget
                    .insert_before(&self.fixed, None::<&gtk::Widget>);
            }
        }
        let (width, height) = size;
        self.fixed.set_size_request(width as i32, height as i32);
        self.picture.set_size_request(width as i32, height as i32);
        let bounds = graphene::Size::new(width as f32, height as f32);
        self.picture
            .set_paintable(snapshot.to_paintable(Some(&bounds)).as_ref());
        drawn
    }

    /// A new owner of `slot` (another plugin, or the plugin's new run) starts its controls afresh.
    fn own(&mut self, slot: Slot, shown: &Shown) {
        let owner = (shown.plugin.to_owned(), shown.run);
        if self.owners.get(slot.name()) != Some(&owner) {
            let gone: Vec<_> = self
                .controls
                .keys()
                .filter(|(s, _)| *s == slot.name())
                .cloned()
                .collect();
            for key in gone {
                let control = self.controls.remove(&key).expect("listed");
                self.fixed.remove(&control.widget);
            }
            self.owners.insert(slot.name(), owner);
            if slot == Slot::Expanded {
                self.scrolls = Scrolls::default();
            }
        }
    }

    /// An invisible button over each page dot, which the screen reader reads as its page of all
    /// and presses to name its page to the core. The pointer passes through it: the window's
    /// click names the page (`dot_at`). Its box is the dot's own (`notcho-dot` drops the theme's
    /// minimum size, which grew it to 36 by 34 off the dot, NOT-525).
    fn dots(&mut self, dots: &PageDots, panel: Rect, text: &HostText) {
        for (i, rect) in dots.rects(panel).into_iter().enumerate() {
            let button = gtk::Button::new();
            button.add_css_class("notcho-dot");
            button.set_opacity(0.0);
            button.set_can_focus(false);
            button.set_can_target(false);
            button.update_property(&[gtk::accessible::Property::Label(&dots.label(i, text))]);
            button.update_state(&[gtk::accessible::State::Selected(Some(i == dots.current()))]);
            let (events, selected) = (self.events.clone(), dots.select(i));
            button.connect_clicked(move |_| {
                if let Some(event) = selected.clone() {
                    events(RenderEvent::Send(event));
                }
            });
            button.set_size_request(rect.width as i32, rect.height as i32);
            self.fixed.put(&button, rect.x, rect.y);
            self.elements.push(button.upcast());
        }
    }

    /// Makes or updates `shown`'s native controls; the tree drawn with the values they hold while
    /// the user interacts (spec §10.5).
    fn sync(
        &mut self,
        slot: Slot,
        shown: &Shown,
        seen: &mut Vec<(&'static str, Vec<Identity>)>,
        context: &Context,
    ) -> RenderNode {
        let mut tree = shown.tree.clone();
        let mut walk = Vec::new();
        self.sync_node(slot, &mut tree, shown.revision, &mut walk, seen, context);
        tree
    }

    fn sync_node(
        &mut self,
        slot: Slot,
        node: &mut RenderNode,
        revision: u64,
        path: &mut Vec<Identity>,
        seen: &mut Vec<(&'static str, Vec<Identity>)>,
        context: &Context,
    ) {
        if node.is_control() {
            let key = (slot.name(), path.clone());
            let kind = node.component.name();
            if self.controls.get(&key).is_some_and(|c| c.kind != kind) {
                let control = self.controls.remove(&key).expect("checked");
                self.fixed.remove(&control.widget);
            }
            let events = self.events.clone();
            let fixed = self.fixed.clone();
            let control = self.controls.entry(key.clone()).or_insert_with(|| {
                let control = Control::new(node, events);
                fixed.put(&control.widget, 0.0, 0.0);
                control
            });
            control.update(node, revision, context.formatter, context.now);
            control.hold(node);
            control.highlight().apply(node);
            seen.push(key);
        }
        // A menu's items are in its popup.
        if !matches!(node.component, Component::Menu(_)) {
            for child in &mut node.children {
                path.push(child.id.clone());
                self.sync_node(slot, child, revision, path, seen, context);
                path.pop();
            }
        }
    }

    /// An invisible element for each part of the expanded slot the screen reader reads.
    fn read(&mut self, tree: &RenderNode, arranged: &Arranged, context: &Context) {
        for element in elements(tree, arranged, context.formatter, context.text, context.now) {
            let widget = element_widget(&element.role);
            if let Some(label) = &element.label {
                widget.update_property(&[gtk::accessible::Property::Label(label)]);
            }
            if let Some(value) = &element.value {
                widget.update_property(&[gtk::accessible::Property::ValueText(value)]);
            }
            if let Some(progress) = element.progress {
                widget.update_property(&[
                    gtk::accessible::Property::ValueMin(0.0),
                    gtk::accessible::Property::ValueMax(1.0),
                    gtk::accessible::Property::ValueNow(progress),
                ]);
            }
            widget.update_state(&[
                gtk::accessible::State::Selected(Some(element.selected)),
                gtk::accessible::State::Disabled(element.dimmed),
            ]);
            widget.set_size_request(element.rect.width as i32, element.rect.height as i32);
            self.fixed.put(&widget, element.rect.x, element.rect.y);
            self.elements.push(widget);
        }
    }
}

/// Each control of `node`'s subtree with where it goes (a pressable its whole frame, others their
/// content) and whether it is a text field.
fn place_controls(
    node: &RenderNode,
    at: &Arranged,
    path: &mut Vec<Identity>,
    out: &mut Vec<(Vec<Identity>, Rect, bool)>,
) {
    if node.is_control() {
        let rect = match node.component {
            Component::Pressable(_) => at.frame,
            _ => at.content,
        };
        out.push((
            path.clone(),
            rect,
            matches!(node.component, Component::TextField(_)),
        ));
    }
    if !matches!(node.component, Component::Menu(_)) {
        for (child, arranged) in node.children.iter().zip(&at.children) {
            path.push(child.id.clone());
            place_controls(child, arranged, path, out);
            path.pop();
        }
    }
}

/// An invisible widget the screen reader finds as `role`, taking no input.
fn element_widget(role: &Role) -> gtk::Widget {
    use gtk::AccessibleRole as R;
    let role = match role {
        Role::Label => R::Label,
        Role::Image | Role::Plugin(AccessibilityRole::Image) => R::Img,
        Role::ProgressBar | Role::Plugin(AccessibilityRole::Progressbar) => R::ProgressBar,
        // `Control` and `List` come only from `all_elements`: this host's controls are GTK's.
        Role::Group | Role::Control | Role::List => R::Group,
        Role::Plugin(AccessibilityRole::Button) => R::Button,
        Role::Plugin(AccessibilityRole::Checkbox) => R::Checkbox,
        Role::Plugin(AccessibilityRole::Radio) => R::Radio,
        Role::Plugin(AccessibilityRole::Tab) => R::Tab,
        Role::Plugin(AccessibilityRole::Link) => R::Link,
        Role::Plugin(AccessibilityRole::Header) => R::Heading,
        Role::Plugin(AccessibilityRole::Adjustable) => R::Slider,
        Role::Plugin(AccessibilityRole::Alert) => R::Alert,
    };
    let widget: gtk::Box = glib::Object::builder()
        .property("accessible-role", role)
        .build();
    widget.set_can_target(false);
    widget.set_can_focus(false);
    widget.upcast()
}

/// One native control and the input it holds while the user interacts.
struct Control {
    kind: &'static str,
    widget: gtk::Widget,
    input: Rc<RefCell<Input>>,
    /// The node as last drawn, for a menu's items and a press's handler.
    node: Rc<RefCell<RenderNode>>,
    revision: Rc<Cell<u64>>,
    /// Set while the plugin's value is put in the widget, so its signal sends nothing.
    updating: Rc<Cell<bool>>,
}

enum Input {
    Toggle(ControlInput<bool>),
    Slider(ControlInput<f64>),
    Field(ControlInput<String>),
    Press,
}

impl Control {
    fn new(node: &RenderNode, events: Events) -> Self {
        let revision = Rc::new(Cell::new(0));
        let handlers = node.handlers.clone();
        let input = Rc::new(RefCell::new(match &node.component {
            Component::Toggle(t) => Input::Toggle(ControlInput::new(t.value, 0, handlers)),
            Component::Slider(s) => Input::Slider(ControlInput::new(s.value, 0, handlers)),
            Component::TextField(f) => {
                Input::Field(ControlInput::new(f.value.clone(), 0, handlers))
            }
            _ => Input::Press,
        }));
        let shared = Rc::new(RefCell::new(node.clone()));
        let updating = Rc::new(Cell::new(false));
        let send = {
            let events = events.clone();
            move |actions: Vec<ControlAction>, input: Rc<RefCell<Input>>| {
                act(actions, &input, &events);
            }
        };
        let press = {
            let (node, events, revision) = (shared.clone(), events.clone(), revision.clone());
            move || {
                if let Some(event) = node.borrow().press(revision.get()) {
                    events(RenderEvent::Send(event));
                }
            }
        };
        let widget: gtk::Widget = match &node.component {
            Component::Button(_) => {
                let button = gtk::Button::new();
                button.connect_clicked(move |_| press());
                button.upcast()
            }
            Component::Pressable(_) => {
                let button = gtk::Button::new();
                button.connect_clicked(move |_| press());
                button.upcast()
            }
            Component::Toggle(_) => {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let label = gtk::Label::new(None);
                let switch = gtk::Switch::new();
                switch.set_valign(gtk::Align::Center);
                row.append(&label);
                row.append(&switch);
                let (input, updating) = (input.clone(), updating.clone());
                switch.connect_active_notify(move |switch| {
                    if updating.get() {
                        return;
                    }
                    let actions = match &mut *input.borrow_mut() {
                        Input::Toggle(toggle) => toggle.change(switch.is_active()),
                        _ => Vec::new(),
                    };
                    send(actions, input.clone());
                });
                row.upcast()
            }
            Component::Slider(_) => {
                let scale = gtk::Scale::new(gtk::Orientation::Horizontal, None::<&gtk::Adjustment>);
                scale.set_draw_value(false);
                let (changed, updating) = (input.clone(), updating.clone());
                let send_changed = send.clone();
                scale.connect_value_changed(move |scale| {
                    if updating.get() {
                        return;
                    }
                    let actions = match &mut *changed.borrow_mut() {
                        Input::Slider(slider) => slider.slide(scale.value()),
                        _ => Vec::new(),
                    };
                    send_changed(actions, changed.clone());
                });
                // A drag is a press until its release: the value is held and committed then.
                let click = gtk::GestureClick::new();
                click.set_propagation_phase(gtk::PropagationPhase::Capture);
                let editing = |on: bool| {
                    let (input, send) = (input.clone(), send.clone());
                    move || {
                        let actions = match &mut *input.borrow_mut() {
                            Input::Slider(slider) => slider.editing(on),
                            _ => Vec::new(),
                        };
                        send(actions, input.clone());
                    }
                };
                let (begin, end, stopped) = (editing(true), editing(false), editing(false));
                click.connect_pressed(move |_, _, _, _| begin());
                click.connect_released(move |_, _, _, _| end());
                click.connect_stopped(move |_| stopped());
                scale.add_controller(click);
                scale.upcast()
            }
            Component::TextField(_) => {
                let entry = gtk::Entry::new();
                let composing = Rc::new(Cell::new(false));
                if let Some(text) = entry.delegate().and_downcast::<gtk::Text>() {
                    let composing = composing.clone();
                    text.connect_local("preedit-changed", false, move |args| {
                        let preedit: String =
                            args.get(1).and_then(|v| v.get().ok()).unwrap_or_default();
                        composing.set(!preedit.is_empty());
                        None
                    });
                }
                let (changed, updating, send_changed) =
                    (input.clone(), updating.clone(), send.clone());
                entry.connect_changed(move |entry| {
                    if updating.get() {
                        return;
                    }
                    let text = entry.text().to_string();
                    let actions = match &mut *changed.borrow_mut() {
                        Input::Field(field) if composing.get() => {
                            field.compose(text);
                            Vec::new()
                        }
                        Input::Field(field) => field.change(text),
                        _ => Vec::new(),
                    };
                    send_changed(actions, changed.clone());
                });
                let submitted = input.clone();
                entry.connect_activate(move |_| {
                    let actions = match &mut *submitted.borrow_mut() {
                        Input::Field(field) => field.submit(),
                        _ => Vec::new(),
                    };
                    send(actions, submitted.clone());
                });
                // The panel takes the keyboard for the field (spec §15.2).
                let focus = gtk::EventControllerFocus::new();
                let (enter, leave) = (events.clone(), events.clone());
                focus.connect_enter(move |_| enter(RenderEvent::TextField(true)));
                focus.connect_leave(move |_| leave(RenderEvent::TextField(false)));
                entry.add_controller(focus);
                let click = gtk::GestureClick::new();
                click.set_propagation_phase(gtk::PropagationPhase::Capture);
                let clicked = events.clone();
                click.connect_pressed(move |_, _, _, _| clicked(RenderEvent::TextField(true)));
                entry.add_controller(click);
                entry.upcast()
            }
            Component::Menu(_) => {
                let menu = gtk::MenuButton::new();
                menu.set_always_show_arrow(false);
                menu.set_popover(Some(&gtk::Popover::new()));
                let (node, events, revision) = (shared.clone(), events.clone(), revision.clone());
                menu.connect_active_notify(move |menu| {
                    if menu.is_active()
                        && let Some(popover) = menu.popover()
                    {
                        popover.set_child(Some(&menu_items(
                            &node.borrow(),
                            &popover,
                            &events,
                            &revision,
                        )));
                    }
                });
                menu.upcast()
            }
            _ => gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast(),
        };
        // The painting draws its hover, press and keyboard focus (`highlight`).
        let redraw = events.clone();
        widget.connect_state_flags_changed(move |widget, old| {
            if (old ^ widget.state_flags()).intersects(HIGHLIGHTED) {
                redraw(RenderEvent::Redraw);
            }
        });
        // Drawn by the painting, which shows what it holds: only a text field draws itself.
        if !matches!(node.component, Component::TextField(_)) {
            widget.set_opacity(0.0);
        } else {
            widget.add_css_class("notcho-field");
        }
        Self {
            kind: node.component.name(),
            widget,
            input,
            node: shared,
            revision,
            updating,
        }
    }

    /// The control as `node` draws it at `revision`: its value, unless the user holds it, its
    /// input and what the screen reader reads of it.
    fn update(
        &mut self,
        node: &RenderNode,
        revision: u64,
        formatter: &dyn TextFormatter,
        now: f64,
    ) {
        *self.node.borrow_mut() = node.clone();
        self.revision.set(revision);
        self.updating.set(true);
        let handlers = node.handlers.clone();
        let mut input = self.input.borrow_mut();
        match (&node.component, &mut *input) {
            (Component::Toggle(toggle), Input::Toggle(state)) => {
                state.drawn(toggle.value, revision, handlers);
                if let Some(switch) = self.widget.last_child().and_downcast::<gtk::Switch>() {
                    switch.set_active(*state.value());
                }
            }
            (Component::Slider(slider), Input::Slider(state)) => {
                state.drawn(slider.value, revision, handlers);
                let scale = self.widget.downcast_ref::<gtk::Scale>().expect("a scale");
                let step = slider.step.unwrap_or(0.0);
                // The same adjustment, so a drag in progress keeps it.
                scale.adjustment().configure(
                    *state.value(),
                    slider.min,
                    slider.max,
                    step,
                    step,
                    0.0,
                );
            }
            (Component::TextField(field), Input::Field(state)) => {
                state.drawn(field.value.clone(), revision, handlers);
                let entry = self.widget.downcast_ref::<gtk::Entry>().expect("an entry");
                entry.set_placeholder_text(field.placeholder.as_deref());
                // The plugin's new value puts the caret at its end; its same value keeps it.
                if entry.text() != *state.value() {
                    entry.set_text(state.value());
                    entry.set_position(-1);
                }
            }
            _ => {}
        }
        drop(input);
        self.updating.set(false);
        self.widget.set_sensitive(node.is_enabled());
        if let Some(text) = node.spoken_text(formatter, now) {
            self.widget
                .update_property(&[gtk::accessible::Property::Label(&text)]);
        }
        if let Some(description) = node.accessibility_description() {
            if let Some(value) = &description.value {
                self.widget
                    .update_property(&[gtk::accessible::Property::ValueText(value)]);
            }
            self.widget
                .update_state(&[gtk::accessible::State::Selected(Some(description.selected))]);
        }
    }

    /// How the widget's state flags say it looks: hovered, pressed, and focused from the keyboard
    /// (GTK's focus-visible; a text field shows its focus however it got it).
    fn highlight(&self) -> Highlight {
        let flags = self.widget.state_flags();
        let field = self.kind == "TextField";
        Highlight {
            hovered: flags.contains(gtk::StateFlags::PRELIGHT),
            pressed: flags.contains(gtk::StateFlags::ACTIVE),
            focused: flags.intersects(gtk::StateFlags::FOCUSED | gtk::StateFlags::FOCUS_WITHIN)
                && (field || flags.contains(gtk::StateFlags::FOCUS_VISIBLE)),
        }
    }

    /// `node` with the value the control holds, which the painting then draws: a toggle flips at
    /// once, a dragged slider follows the pointer, a field shows what is typed.
    fn hold(&self, node: &mut RenderNode) {
        match (&mut node.component, &*self.input.borrow()) {
            (Component::Toggle(toggle), Input::Toggle(state)) => toggle.value = *state.value(),
            (Component::Slider(slider), Input::Slider(state)) => slider.value = *state.value(),
            (Component::TextField(field), Input::Field(state)) => {
                field.value.clone_from(state.value());
            }
            _ => {}
        }
    }
}

/// The state flags a control's highlight follows.
const HIGHLIGHTED: gtk::StateFlags = gtk::StateFlags::PRELIGHT
    .union(gtk::StateFlags::ACTIVE)
    .union(gtk::StateFlags::FOCUSED)
    .union(gtk::StateFlags::FOCUS_WITHIN)
    .union(gtk::StateFlags::FOCUS_VISIBLE);

/// Sends a control's events and schedules its throttled flushes.
fn act(actions: Vec<ControlAction>, input: &Rc<RefCell<Input>>, events: &Events) {
    for action in actions {
        match action {
            ControlAction::Send(event) => events(RenderEvent::Send(event)),
            ControlAction::After { seconds, drag } => {
                let (input, events) = (input.clone(), events.clone());
                glib::timeout_add_local_once(Duration::from_secs_f64(seconds), move || {
                    let actions = match &mut *input.borrow_mut() {
                        Input::Slider(slider) => slider.flush_due(drag),
                        _ => Vec::new(),
                    };
                    act(actions, &input, &events);
                });
            }
        }
    }
}

/// A menu's items as its popup's buttons: destructive ones red, disabled ones dimmed. Choosing one
/// closes the popup and sends its `onSelect` from the tree it was drawn in.
fn menu_items(
    menu: &RenderNode,
    popover: &gtk::Popover,
    events: &Events,
    revision: &Rc<Cell<u64>>,
) -> gtk::Box {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for item in &menu.children {
        let Component::MenuItem(entry) = &item.component else {
            continue;
        };
        let button = gtk::Button::new();
        button.add_css_class("flat");
        if entry.destructive {
            button.add_css_class("error");
        }
        button.set_child(Some(&icon_label(&entry.label, entry.icon.as_ref())));
        button.set_sensitive(item.is_enabled());
        let (event, popover, events) =
            (item.press(revision.get()), popover.clone(), events.clone());
        button.connect_clicked(move |_| {
            popover.popdown();
            if let Some(event) = event.clone() {
                events(RenderEvent::Send(event));
            }
        });
        list.append(&button);
    }
    list
}

/// A menu item's look: its icon and its label.
fn icon_label(label: &str, icon: Option<&IconName>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    if let Some(icon) = icon {
        let snapshot = gtk::Snapshot::new();
        let primary = palette::named("primary").unwrap_or([1.0; 4]);
        draw_icon(
            &snapshot,
            icon.as_str(),
            Rect::new(0.0, 0.0, 16.0, 16.0),
            primary,
        );
        let paintable = snapshot
            .to_paintable(Some(&graphene::Size::new(16.0, 16.0)))
            .unwrap_or_else(|| gdk::Paintable::new_empty(16, 16));
        let image = gtk::Image::from_paintable(Some(&paintable));
        image.set_pixel_size(16);
        image.set_accessible_role(gtk::AccessibleRole::Presentation);
        row.append(&image);
    }
    row.append(&gtk::Label::new(Some(label)));
    row
}

/// Measures text in Pango, in the window's font family, and images by their pixels.
struct Measurer<'a> {
    /// Any widget of the window, for its Pango context.
    widget: gtk::Widget,
    images: &'a ImageStore<Image>,
    plugin: &'a str,
}

impl Measurer<'_> {
    /// `text` in `font`, wrapped at `width` (one line per paragraph without), at most `lines`.
    fn layout(
        &self,
        text: &str,
        font: &Font,
        width: Option<f64>,
        lines: Option<u32>,
    ) -> pango::Layout {
        let layout = self.widget.create_pango_layout(Some(text));
        let mut description = self
            .widget
            .pango_context()
            .font_description()
            .unwrap_or_default();
        description.set_absolute_size(font.size * f64::from(pango::SCALE));
        description.set_weight(match font.weight {
            TextWeight::Regular => pango::Weight::Normal,
            TextWeight::Medium => pango::Weight::Medium,
            TextWeight::Semibold => pango::Weight::Semibold,
            TextWeight::Bold => pango::Weight::Bold,
        });
        layout.set_font_description(Some(&description));
        layout.set_line_spacing(font.line_height as f32);
        if font.tabular {
            let attributes = pango::AttrList::new();
            attributes.insert(pango::AttrFontFeatures::new("tnum 1"));
            layout.set_attributes(Some(&attributes));
        }
        if let Some(width) = width {
            layout.set_width((width * f64::from(pango::SCALE)).ceil() as i32);
            layout.set_wrap(pango::WrapMode::WordChar);
        }
        if let Some(lines) = lines {
            layout.set_height(-(lines as i32));
            layout.set_ellipsize(pango::EllipsizeMode::End);
        }
        layout
    }
}

impl Measure for Measurer<'_> {
    fn text(&self, text: &str, font: &Font, width: Option<f64>, lines: Option<u32>) -> Size {
        // Offered no width: its longest word, as CSS's min-content (Pango then wraps at words).
        let layout = self.layout(text, font, width.map(|w| w.max(1.0)), lines);
        let (_, logical) = layout.pixel_extents();
        Size::new(f64::from(logical.width()), f64::from(logical.height()))
    }

    fn image(&self, src: &str) -> Option<Size> {
        self.images.image(self.plugin, src).map(|i| i.size)
    }
}

fn color(c: Rgba) -> gdk::RGBA {
    gdk::RGBA::new(c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32)
}

fn grect(r: Rect) -> graphene::Rect {
    graphene::Rect::new(r.x as f32, r.y as f32, r.width as f32, r.height as f32)
}

fn rounded(rect: Rect, radius: f64) -> gsk::RoundedRect {
    gsk::RoundedRect::from_rect(grect(rect), radius as f32)
}

fn rounded_path(rect: Rect, radius: f64) -> gsk::Path {
    let builder = gsk::PathBuilder::new();
    builder.add_rounded_rect(&rounded(rect, radius));
    builder.to_path()
}

/// Strokes `path` `width` wide, its ends and joins `round` or square. A width that isn't above 0
/// (a stroke scaled away) draws nothing: GSK refuses it, and its null stroke crashes the app.
fn stroke(snapshot: &gtk::Snapshot, path: &gsk::Path, width: f64, round: bool, c: Rgba) {
    if width.is_nan() || width <= 0.0 {
        return;
    }
    let stroke = gsk::Stroke::new(width as f32);
    if round {
        stroke.set_line_cap(gsk::LineCap::Round);
        stroke.set_line_join(gsk::LineJoin::Round);
    }
    snapshot.append_stroke(path, &stroke, &color(c));
}

fn polyline(points: &[Point], closed: bool) -> gsk::Path {
    let builder = gsk::PathBuilder::new();
    for (i, p) in points.iter().enumerate() {
        if i == 0 {
            builder.move_to(p.x as f32, p.y as f32);
        } else {
            builder.line_to(p.x as f32, p.y as f32);
        }
    }
    if closed {
        builder.close();
    }
    builder.to_path()
}

/// `segments` as a path, each point put `at` its place.
fn outline(segments: &[Segment], at: impl Fn(Point) -> (f64, f64)) -> gsk::Path {
    let builder = gsk::PathBuilder::new();
    for segment in segments {
        match *segment {
            Segment::Move(p) => {
                let (x, y) = at(p);
                builder.move_to(x as f32, y as f32);
            }
            Segment::Line(p) => {
                let (x, y) = at(p);
                builder.line_to(x as f32, y as f32);
            }
            Segment::Cubic(a, b, e) => {
                let ((ax, ay), (bx, by), (ex, ey)) = (at(a), at(b), at(e));
                builder.cubic_to(
                    ax as f32, ay as f32, bx as f32, by as f32, ex as f32, ey as f32,
                );
            }
            Segment::Close => builder.close(),
        }
    }
    builder.to_path()
}

/// Each layer's shape, back to front: the expanded panel's shadow (black at its opacity, blurred
/// by its radius as SwiftUI's `shadow(radius:)` and CSS's blur radius both are), fill and border.
fn notch(snapshot: &gtk::Snapshot, layers: &[Layer]) {
    for layer in layers {
        let look = &layer.look;
        let path = outline(&look.shape.outline(), |p| (p.x, p.y));
        let background = color(look.background.components(layer.opacity));
        match look.shadow {
            Some(shadow) => {
                let black = color([0.0, 0.0, 0.0, shadow.opacity * layer.opacity]);
                snapshot.push_shadow(&[gsk::Shadow::new(black, 0.0, 0.0, shadow.radius as f32)]);
                snapshot.append_fill(&path, gsk::FillRule::Winding, &background);
                snapshot.pop();
            }
            None => snapshot.append_fill(&path, gsk::FillRule::Winding, &background),
        }
        if let Some(border) = &look.border {
            let c = border.color.components(layer.opacity);
            stroke(snapshot, &path, border.width, false, c);
        }
    }
}

/// `name`'s Lucide glyph scaled into `rect` and stroked (and filled, for a filled one) in `c`.
fn draw_icon(snapshot: &gtk::Snapshot, name: &str, rect: Rect, c: Rgba) {
    let Some(glyph) = icons::glyph(name) else {
        return;
    };
    let scale = rect.width.min(rect.height) / VIEW_BOX;
    let path = outline(&glyph.outline, |p| {
        (rect.x + p.x * scale, rect.y + p.y * scale)
    });
    if glyph.filled {
        snapshot.append_fill(&path, gsk::FillRule::Winding, &color(c));
    }
    stroke(snapshot, &path, STROKE_WIDTH * scale, true, c);
}

/// Carries out `ops` on `snapshot`, but for the text of the text fields in `fields`, which their
/// entries draw.
fn paint(
    snapshot: &gtk::Snapshot,
    ops: &[Op],
    measure: &Measurer,
    texture: &dyn Fn(&str) -> Option<Image>,
    fields: &[Rect],
) {
    // How many nodes each open layer pushed.
    let mut layers: Vec<usize> = Vec::new();
    for op in ops {
        match op {
            Op::Begin(layer) => {
                let mut pushed = 0;
                if layer.opacity < 1.0 {
                    snapshot.push_opacity(layer.opacity);
                    pushed += 1;
                }
                if let Some((rect, radius)) = layer.clip {
                    snapshot.push_rounded_clip(&rounded(rect, radius));
                    pushed += 1;
                }
                if let Some((rect, offset)) = layer.shimmer {
                    // The mask until the first pop, then what it masks.
                    snapshot.push_mask(gsk::MaskMode::Alpha);
                    let band = Rect::new(
                        rect.x + offset * rect.width,
                        rect.y,
                        rect.width * 3.0,
                        rect.height,
                    );
                    let dim = gsk::ColorStop::new(0.5, gdk::RGBA::new(0.0, 0.0, 0.0, 0.4));
                    let full = |at: f32| gsk::ColorStop::new(at, gdk::RGBA::BLACK);
                    snapshot.append_linear_gradient(
                        &grect(band),
                        &graphene::Point::new(band.x as f32, band.y as f32),
                        &graphene::Point::new(band.max_x() as f32, band.y as f32),
                        &[full(0.4), dim, full(0.6)],
                    );
                    snapshot.pop();
                    pushed += 1;
                }
                layers.push(pushed);
            }
            Op::End => {
                for _ in 0..layers.pop().unwrap_or(0) {
                    snapshot.pop();
                }
            }
            Op::Fill {
                rect,
                radius,
                color: c,
            } => {
                snapshot.append_fill(
                    &rounded_path(*rect, *radius),
                    gsk::FillRule::Winding,
                    &color(*c),
                );
            }
            Op::Stroke {
                rect,
                radius,
                width,
                color: c,
            } => {
                stroke(snapshot, &rounded_path(*rect, *radius), *width, false, *c);
            }
            Op::Text { rect, .. } if covered(*rect, fields) => {}
            Op::Text {
                rect,
                text,
                font,
                color: c,
                lines,
                right_to_left,
                marquee,
            } => {
                let width = marquee.is_none().then_some(rect.width);
                let layout = measure.layout(
                    text,
                    font,
                    width,
                    if marquee.is_some() { Some(1) } else { *lines },
                );
                if *right_to_left {
                    layout.set_alignment(pango::Alignment::Right);
                }
                snapshot.push_clip(&grect(*rect));
                let at = |x: f64| {
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(x as f32, rect.y as f32));
                    snapshot.append_layout(&layout, &color(*c));
                    snapshot.restore();
                };
                match marquee {
                    Some(scroll) => {
                        at(rect.x + scroll.shift);
                        at(rect.x + scroll.shift + scroll.copy);
                    }
                    None => at(rect.x),
                }
                snapshot.pop();
            }
            Op::Icon {
                rect,
                name,
                color: c,
            } => draw_icon(snapshot, name, *rect, *c),
            Op::Image {
                rect,
                src,
                fit,
                radius,
            } => {
                if let Some(image) = texture(src) {
                    snapshot.push_rounded_clip(&rounded(*rect, *radius));
                    let pixels = (image.size.width, image.size.height);
                    snapshot.append_texture(&image.texture, &grect(fitted(*rect, pixels, *fit)));
                    snapshot.pop();
                }
            }
            Op::Path {
                points,
                closed,
                fill,
                stroke: line,
            } => {
                let path = polyline(points, *closed);
                if let Some(c) = fill {
                    snapshot.append_fill(&path, gsk::FillRule::Winding, &color(*c));
                }
                if let Some((width, c)) = line {
                    stroke(snapshot, &path, *width, true, *c);
                }
            }
            Op::Arc {
                rect,
                from,
                to,
                width,
                color: c,
            } => {
                // The circle inscribed in `rect`, from `from` turns clockwise from the top.
                let centre = Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
                let (rx, ry) = (rect.width / 2.0, rect.height / 2.0);
                let (from, to) = (*from, from + (to - from).min(1.0));
                if to <= from {
                    continue;
                }
                let steps = ((to - from) * 96.0).ceil().max(2.0) as usize;
                let points: Vec<Point> = (0..=steps)
                    .map(|i| {
                        let turn = from + (to - from) * i as f64 / steps as f64;
                        let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
                        Point::new(centre.x + rx * sin, centre.y - ry * cos)
                    })
                    .collect();
                stroke(
                    snapshot,
                    &polyline(&points, to - from >= 1.0),
                    *width,
                    true,
                    *c,
                );
            }
        }
    }
}

/// The style the renderer's controls need: a text field draws only its text and caret, over the
/// field the painting draws.
pub const CSS: &str = "entry.notcho-field { background: none; border: none; box-shadow: none; \
     outline: none; min-height: 0; padding: 0 6px; color: white; }\n\
     button.notcho-dot { min-width: 0; min-height: 0; padding: 0; margin: 0; border: none; }";
