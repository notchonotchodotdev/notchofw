//! The host ports' GTK and D-Bus side (spec §6, ADR 0026), on GTK's main thread: the clipboard,
//! the URL launcher, desktop notifications and the permission prompt's window. Raw toolkit calls
//! only (spec §3.3): notcho-hostkit decides which URLs open (`openable_url`), what a notice says
//! (`NoticeText`) and what the prompt shows and answers (`PermissionSheet`, `PermissionPrompts`),
//! the crate's library a notice's urgency.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use notcho_hostkit::notices::NoticeText;
use notcho_hostkit::prompts::PermissionSheet;
use notcho_linux::notice_body;
use notcho_linux::system::urgency;
use notcho_protocol::wire::Severity;

/// The clipboard's text, to `done`: `None` when it holds none or can't be read.
pub fn read_clipboard(done: impl FnOnce(Option<String>) + 'static) {
    let Some(display) = gdk::Display::default() else {
        return done(None);
    };
    display
        .clipboard()
        .read_text_async(None::<&gio::Cancellable>, move |text| {
            done(text.ok().flatten().map(String::from));
        });
}

pub fn write_clipboard(text: &str) {
    if let Some(display) = gdk::Display::default() {
        display.clipboard().set_text(text);
    }
}

/// Opens `url`, which `openable_url` let through, in the user's browser or mail app.
pub fn open_url(url: &str) {
    gtk::UriLauncher::new(url).launch(None::<&gtk::Window>, None::<&gio::Cancellable>, |opened| {
        if let Err(e) = opened {
            // not localized: stderr
            eprintln!("notcho: a URL wasn't opened: {e}");
        }
    });
}

/// What the notification server can show (`GetCapabilities`), asked once at launch, at most a
/// second; none when no server answers.
pub fn notice_capabilities(bus: &gio::DBusConnection) -> Vec<String> {
    let reply = bus.call_sync(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "GetCapabilities",
        None,
        Some(glib::VariantTy::new("(as)").expect("a valid type")),
        gio::DBusCallFlags::NONE,
        1000,
        None::<&gio::Cancellable>,
    );
    reply
        .inspect_err(|e| eprintln!("notcho: the notification server didn't answer: {e}"))
        .ok()
        .and_then(|reply| reply.child_value(0).get())
        .unwrap_or_default()
}

/// A desktop notification from the app `app` (`org.freedesktop.Notifications`, which needs no
/// installed `.desktop` file, unlike `gio::Notification`), the body as `notice_body` makes it for
/// a server with `capabilities`.
pub fn notify(
    bus: &gio::DBusConnection,
    app: &str,
    text: &NoticeText,
    severity: Severity,
    capabilities: &[String],
) {
    let hints = glib::VariantDict::new(None);
    hints.insert_value("urgency", &urgency(severity).to_variant());
    let args = glib::Variant::tuple_from_iter([
        app.to_variant(),
        0u32.to_variant(),
        "".to_variant(),
        text.title.to_variant(),
        notice_body(&text.body, capabilities).to_variant(),
        Vec::<String>::new().to_variant(),
        hints.end(),
        (-1i32).to_variant(),
    ]);
    bus.call(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(&args),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        None::<&gio::Cancellable>,
        |sent| {
            if let Err(e) = sent {
                // not localized: stderr; the notice's log line was written already
                eprintln!("notcho: a notice wasn't shown: {e}");
            }
        },
    );
}

/// The permission prompt's window: the sheet's text, a check box a permission, the downgrade's
/// acknowledgement, and Cancel and the confirming button. Closing it cancels.
pub struct PromptWindow {
    window: gtk::Window,
}

impl PromptWindow {
    /// `answer` gets the permissions ticked, or `None` when the user cancelled; `cancel` is the
    /// Cancel button's title.
    pub fn open(
        sheet: &PermissionSheet,
        cancel: &str,
        answer: impl Fn(Option<Vec<String>>) + 'static,
    ) -> Self {
        let answer = std::rc::Rc::new(answer);
        let window = gtk::Window::builder()
            .title(&sheet.title)
            .resizable(false)
            .default_width(420)
            .build();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        for side in [
            gtk::Box::set_margin_top,
            gtk::Box::set_margin_bottom,
            gtk::Box::set_margin_start,
            gtk::Box::set_margin_end,
        ] {
            side(&content, 20);
        }
        let label = |text: &str| {
            let label = gtk::Label::new(Some(text));
            label.set_wrap(true);
            label.set_xalign(0.0);
            content.append(&label);
            label
        };
        label(&sheet.title).add_css_class("heading");
        label(&sheet.message);
        let choices: Vec<(String, gtk::CheckButton)> = sheet
            .choices
            .iter()
            .map(|choice| {
                let check = check_button(&choice.label);
                check.set_active(choice.checked);
                content.append(&check);
                (choice.permission.clone(), check)
            })
            .collect();
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(cancel);
        let confirm = gtk::Button::with_label(&sheet.confirm);
        confirm.add_css_class("suggested-action");
        confirm.set_sensitive(sheet.may_confirm(false));
        if let Some(acknowledgement) = &sheet.acknowledgement {
            let check = check_button(acknowledgement);
            let (sheet, confirm) = (sheet.clone(), confirm.clone());
            check.connect_toggled(move |c| confirm.set_sensitive(sheet.may_confirm(c.is_active())));
            content.append(&check);
        }
        buttons.append(&cancel);
        buttons.append(&confirm);
        content.append(&buttons);
        window.set_child(Some(&content));
        let cancelled = answer.clone();
        cancel.connect_clicked(move |_| cancelled(None));
        let closed = answer.clone();
        window.connect_close_request(move |_| {
            closed(None);
            glib::Propagation::Stop
        });
        confirm.connect_clicked(move |_| {
            let ticked = choices
                .iter()
                .filter(|(_, check)| check.is_active())
                .map(|(permission, _)| permission.clone())
                .collect();
            answer(Some(ticked));
        });
        window.present();
        Self { window }
    }

    pub fn close(self) {
        self.window.destroy();
    }
}

/// A check button assistive technology can toggle. GTK 4.18's AT-SPI `Action` lists a check
/// button's own actions, and it has none (only `GtkButton`, `GtkSwitch` and a few others get
/// built-in ones), so it gets `checkbox.toggle` (NOT-525).
pub fn check_button(label: &str) -> gtk::CheckButton {
    let check = gtk::CheckButton::with_label(label);
    let toggle = gio::SimpleAction::new("toggle", None);
    let weak = check.downgrade();
    toggle.connect_activate(move |_, _| {
        if let Some(check) = weak.upgrade() {
            check.set_active(!check.is_active());
        }
    });
    let group = gio::SimpleActionGroup::new();
    group.add_action(&toggle);
    check.insert_action_group("checkbox", Some(&group));
    check
}
