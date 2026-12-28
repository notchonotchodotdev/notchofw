//! Settings (spec §15.6, ADR 0026): one GTK window drawing notcho-hostkit's `SettingsPane` rows as
//! native controls (headings, texts, a plugin's last error, check buttons, the display choices as
//! one group of radio buttons, buttons, and the store's search field, which is kept while the rows
//! are made again so what the user types isn't lost), then the
//! Linux host's own launch at login. The rows follow the core's reports: when only
//! the ticks changed, in place, so the keyboard focus stays where it was. Raw toolkit calls only
//! (spec §3.3): what a control asks is the row's `PaneAction`, sent through `Run`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gio;
use gtk::prelude::*;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::plugin_settings::{PaneAction, Row, RowKind};
use notcho_linux::hotkeys::unshifted;
use notcho_protocol::event::Modifiers;

/// What the window asks of the app.
pub enum Ask {
    Pane(PaneAction),
    /// A key pressed while the hotkey is recorded: its GDK name and the modifiers held.
    Key(String, Modifiers),
    /// The search field's text, which the user changed.
    Typed(String),
    /// Start at login, or no longer (XDG autostart).
    LaunchAtLogin,
}

pub type Run = Rc<dyn Fn(Ask)>;

pub struct SettingsWindow {
    window: gtk::Window,
    rows: gtk::Box,
    login: gtk::CheckButton,
    /// The rows shown, each one's control, and its check button.
    shown: RefCell<Vec<(Row, gtk::Widget, Option<gtk::CheckButton>)>>,
    /// Set while a report is put in the controls, so their signals send nothing.
    updating: Rc<Cell<bool>>,
    /// Set while the hotkey is recorded: the window's keys go to it, not to its controls.
    recording: Rc<Cell<bool>>,
    run: Run,
}

impl SettingsWindow {
    pub fn new(text: &HostText, title: &str, run: Run) -> Self {
        let window = gtk::Window::new();
        window.set_title(Some(title));
        window.set_default_size(480, 520);
        window.set_hide_on_close(true);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        column.set_margin_top(18);
        column.set_margin_bottom(18);
        column.set_margin_start(18);
        column.set_margin_end(18);
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 8);
        column.append(&rows);
        column.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let updating = Rc::new(Cell::new(false));
        let login = crate::ports::check_button(&text.say("settings-launch-at-login"));
        let (sent, held) = (run.clone(), updating.clone());
        login.connect_toggled(move |_| {
            if !held.get() {
                sent(Ask::LaunchAtLogin);
            }
        });
        column.append(&login);
        let recording = Rc::new(Cell::new(false));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (sent, held) = (run.clone(), recording.clone());
        keys.connect_key_pressed(move |_, key, code, state| {
            let Some(pressed) = key.name().filter(|_| held.get()) else {
                return gtk::glib::Propagation::Proceed;
            };
            // The hardware key's symbols in every group and level, for its unshifted Latin name.
            let mapped: Vec<(i32, String)> = (gtk::gdk::Display::default())
                .and_then(|display| display.map_keycode(code))
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(at, symbol)| Some((at.level(), symbol.name()?.to_string())))
                .collect();
            let name = unshifted(&pressed, &mapped);
            let modifiers = Modifiers {
                control: state.contains(gtk::gdk::ModifierType::CONTROL_MASK),
                option: state.contains(gtk::gdk::ModifierType::ALT_MASK),
                shift: state.contains(gtk::gdk::ModifierType::SHIFT_MASK),
                command: state.contains(gtk::gdk::ModifierType::SUPER_MASK),
            };
            sent(Ask::Key(name.to_owned(), modifiers));
            gtk::glib::Propagation::Stop
        });
        window.add_controller(keys);
        let scrolled = gtk::ScrolledWindow::new();
        scrolled.set_hscrollbar_policy(gtk::PolicyType::Never);
        scrolled.set_child(Some(&column));
        window.set_child(Some(&scrolled));
        Self {
            window,
            rows,
            login,
            shown: RefCell::new(Vec::new()),
            updating,
            recording,
            run,
        }
    }

    pub fn present(&self) {
        self.window.present();
    }

    /// Shows `rows`, whether the app starts at login, and whether the hotkey is being recorded.
    pub fn update(&self, rows: Vec<Row>, launches_at_login: bool, recording: bool) {
        self.recording.set(recording);
        self.updating.set(true);
        self.login.set_active(launches_at_login);
        let mut shown = self.shown.borrow_mut();
        if same_controls(&shown, &rows) {
            for ((_, _, check), row) in shown.iter().zip(&rows) {
                if let (Some(check), RowKind::Check { on, .. }) = (check, &row.kind) {
                    check.set_active(*on);
                }
            }
        } else {
            // A move or the recorder rebuilds the rows: the keyboard stays on the control pressed, if
            // still there.
            let focused = shown
                .iter()
                // A field's focus is on its text inside it.
                .find(|(_, widget, _)| widget.has_focus() || widget.focus_child().is_some())
                .map(|(row, ..)| row.clone());
            let mut field = shown
                .iter()
                .find(|(row, ..)| matches!(row.kind, RowKind::Field(_)))
                .map(|(_, widget, _)| widget.clone());
            while let Some(child) = self.rows.first_child() {
                self.rows.remove(&child);
            }
            let mut displays: Option<gtk::CheckButton> = None;
            *shown = rows
                .iter()
                .map(|row| {
                    let kept = field.take_if(|_| matches!(row.kind, RowKind::Field(_)));
                    let (widget, check) = kept.map_or_else(|| self.control(row), |w| (w, None));
                    let display = |kind: &RowKind| {
                        matches!(
                            kind,
                            RowKind::Check {
                                action: PaneAction::Display(_),
                                ..
                            }
                        )
                    };
                    if let Some(check) = check.as_ref().filter(|_| display(&row.kind)) {
                        match &displays {
                            Some(first) => check.set_group(Some(first)),
                            None => displays = Some(check.clone()),
                        }
                    }
                    if row.indent {
                        widget.set_margin_start(24);
                    }
                    self.rows.append(&widget);
                    (row.clone(), widget, check)
                })
                .collect();
            if let Some((_, widget, _)) = shown
                .iter()
                .find(|(row, ..)| focused.as_ref().is_some_and(|f| row.same_control(f)))
            {
                // A field keeps its caret rather than selecting what was typed.
                match widget.downcast_ref::<gtk::Entry>() {
                    Some(entry) => entry.grab_focus_without_selecting(),
                    None => widget.grab_focus(),
                };
            }
        }
        for ((shown, ..), row) in shown.iter_mut().zip(rows) {
            *shown = row;
        }
        self.updating.set(false);
    }

    fn control(&self, row: &Row) -> (gtk::Widget, Option<gtk::CheckButton>) {
        let label = |class: Option<&str>| {
            // A section's title is a heading a screen reader jumps between (NOT-523).
            let role = match row.kind {
                RowKind::Heading => gtk::AccessibleRole::Heading,
                _ => gtk::AccessibleRole::Label,
            };
            let label: gtk::Label = gtk::glib::Object::builder()
                .property("label", &row.label)
                .property("accessible-role", role)
                .build();
            if role == gtk::AccessibleRole::Heading {
                label.update_property(&[gtk::accessible::Property::Level(2)]);
            }
            label.set_xalign(0.0);
            label.set_wrap(true);
            if let Some(class) = class {
                label.add_css_class(class);
            }
            label.upcast::<gtk::Widget>()
        };
        match &row.kind {
            RowKind::Heading => (label(Some("heading")), None),
            RowKind::Text => (label(Some("dim-label")), None),
            RowKind::Error => (label(Some("error")), None),
            RowKind::Check { on, action } => {
                let check = crate::ports::check_button(&row.label);
                check.set_active(*on);
                let (run, updating, action) =
                    (self.run.clone(), self.updating.clone(), action.clone());
                // A display choice is a radio button: only the one turned on asks.
                let radio = matches!(action, PaneAction::Display(_));
                check.connect_toggled(move |check| {
                    if !updating.get() && (check.is_active() || !radio) {
                        run(Ask::Pane(action.clone()));
                    }
                });
                (check.clone().upcast(), Some(check))
            }
            RowKind::Field(_) => {
                let entry = gtk::Entry::new();
                entry.set_text(&row.label);
                if let Some(name) = &row.accessible_label {
                    entry.set_placeholder_text(Some(name));
                    entry.update_property(&[gtk::accessible::Property::Label(name)]);
                }
                let (run, updating) = (self.run.clone(), self.updating.clone());
                entry.connect_changed(move |entry| {
                    if !updating.get() {
                        run(Ask::Typed(entry.text().to_string()));
                    }
                });
                (entry.upcast(), None)
            }
            RowKind::Button(action) => {
                let button = gtk::Button::with_label(&row.label);
                if let Some(name) = &row.accessible_label {
                    button.update_property(&[gtk::accessible::Property::Label(name)]);
                }
                button.set_halign(gtk::Align::Start);
                let (run, action) = (self.run.clone(), action.clone());
                button.connect_clicked(move |_| run(Ask::Pane(action.clone())));
                (button.upcast(), None)
            }
        }
    }

    /// Asks `question`, `detail` under it; `done` hears whether the user chose `confirm`.
    pub fn confirm(
        &self,
        question: &str,
        detail: &str,
        [cancel, confirm]: [String; 2],
        done: impl FnOnce(bool) + 'static,
    ) {
        let dialog = gtk::AlertDialog::builder()
            .message(question)
            .detail(detail)
            .buttons([cancel, confirm])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        dialog.choose(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |chose| {
                done(chose == Ok(1));
            },
        );
    }
}

/// Whether `rows` has the controls shown, in order, only their ticks maybe changed.
fn same_controls(shown: &[(Row, gtk::Widget, Option<gtk::CheckButton>)], rows: &[Row]) -> bool {
    shown.len() == rows.len()
        && shown.iter().zip(rows).all(|((a, ..), b)| {
            // The same control, and the same words: a label that changes is made again.
            a.same_control(b)
                && Row {
                    kind: a.kind.clone(),
                    ..b.clone()
                } == *a
        })
}
