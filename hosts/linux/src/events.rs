//! What the system says, over D-Bus through gio and a timerfd (spec §15.4, §15.5, ADR 0026):
//! logind's sleep, wake, lock and unlock, timedated's time zone, the clock being set, the Settings
//! portal's appearance, and the GlobalShortcuts portal's hotkey. Raw calls only (spec §3.3): each
//! value goes to the handler it is given, and the crate's library decides what it means.

use std::cell::RefCell;
use std::os::fd::{AsRawFd, OwnedFd};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use glib::prelude::*;
use gtk::{gio, glib};
use notcho_linux::appearance::NAMESPACE;
use notcho_linux::system::{SessionLookup, request_path};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};

const LOGIND: &str = "org.freedesktop.login1";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Subscriptions end when dropped: the app keeps them.
pub type Subscriptions = Rc<RefCell<Vec<gio::SignalSubscription>>>;

fn log(what: &str, e: &glib::Error) {
    // not localized: stderr
    eprintln!("notcho: {what}: {e}");
}

/// logind's `PrepareForSleep` (`true` before sleeping), and the app's session's `Lock`,
/// `Unlock` and `LockedHint`, each to `locked`.
pub fn logind(
    system: &gio::DBusConnection,
    session: SessionLookup,
    keep: &Subscriptions,
    sleep: impl Fn(bool) + 'static,
    locked: impl Fn(bool) + 'static,
) {
    keep.borrow_mut().push(system.subscribe_to_signal(
        Some(LOGIND),
        Some("org.freedesktop.login1.Manager"),
        Some("PrepareForSleep"),
        Some("/org/freedesktop/login1"),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some((starting,)) = signal.parameters.get::<(bool,)>() {
                sleep(starting);
            }
        },
    ));
    let (method, args) = match session {
        SessionLookup::Id(id) => ("GetSession", (id,).to_variant()),
        SessionLookup::Pid(pid) => ("GetSessionByPID", (pid,).to_variant()),
    };
    let (bus, keep) = (system.clone(), keep.clone());
    system.call(
        Some(LOGIND),
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
        method,
        Some(&args),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        None::<&gio::Cancellable>,
        move |reply| {
            let path = match reply {
                Ok(reply) => reply.child_value(0).str().map(str::to_owned),
                Err(e) => return log("the screen lock can't be followed", &e),
            };
            let Some(path) = path else { return };
            let locked = Rc::new(locked);
            let mut subscriptions = keep.borrow_mut();
            for (member, value) in [("Lock", true), ("Unlock", false)] {
                let locked = locked.clone();
                subscriptions.push(bus.subscribe_to_signal(
                    Some(LOGIND),
                    Some("org.freedesktop.login1.Session"),
                    Some(member),
                    Some(&path),
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |_| locked(value),
                ));
            }
            subscriptions.push(bus.subscribe_to_signal(
                Some(LOGIND),
                Some(PROPERTIES),
                Some("PropertiesChanged"),
                Some(&path),
                Some("org.freedesktop.login1.Session"),
                gio::DBusSignalFlags::NONE,
                move |signal| {
                    let changed = glib::VariantDict::new(Some(&signal.parameters.child_value(1)));
                    if let Ok(Some(hint)) = changed.lookup::<bool>("LockedHint") {
                        locked(hint);
                    }
                },
            ));
        },
    );
}

/// timedated's time zone changing, to `changed`.
pub fn time_zone(system: &gio::DBusConnection, keep: &Subscriptions, changed: impl Fn() + 'static) {
    keep.borrow_mut().push(system.subscribe_to_signal(
        Some("org.freedesktop.timedate1"),
        Some(PROPERTIES),
        Some("PropertiesChanged"),
        Some("/org/freedesktop/timedate1"),
        Some("org.freedesktop.timedate1"),
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let dict = glib::VariantDict::new(Some(&signal.parameters.child_value(1)));
            let invalidated = signal.parameters.child_value(2).get::<Vec<String>>();
            if dict.contains("Timezone")
                || invalidated.is_some_and(|i| i.iter().any(|p| p == "Timezone"))
            {
                changed();
            }
        },
    ));
}

/// The wall clock being set, to `changed`: a timerfd far in the future that the kernel cancels
/// when the clock jumps (`TFD_TIMER_CANCEL_ON_SET`), armed again each time.
pub fn clock(changed: impl Fn() + 'static) {
    let timer = timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    );
    let timer = match timer.and_then(|fd| arm(&fd).map(|()| fd)) {
        Ok(fd) => fd,
        // not localized: stderr
        Err(e) => return eprintln!("notcho: the clock can't be followed: {e}"),
    };
    glib_unix::unix_fd_add_local(timer.as_raw_fd(), glib::IOCondition::IN, move |_, _| {
        let mut expirations = [0u8; 8];
        if rustix::io::read(&timer, &mut expirations) == Err(rustix::io::Errno::CANCELED) {
            if let Err(e) = arm(&timer) {
                // not localized: stderr
                eprintln!("notcho: the clock can't be followed: {e}");
                return glib::ControlFlow::Break;
            }
            changed();
        }
        glib::ControlFlow::Continue
    });
}

fn arm(timer: &OwnedFd) -> rustix::io::Result<()> {
    let never = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: i64::MAX,
            tv_nsec: 0,
        },
    };
    let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
    timerfd_settime(timer, flags, &never).map(drop)
}

/// The Settings portal's `org.freedesktop.appearance`: each value read now and each change, to
/// `set` (namespace, key, the value when it is a number), then `done` once read.
pub fn appearance(
    session: &gio::DBusConnection,
    keep: &Subscriptions,
    set: impl Fn(&str, &str, Option<u32>) + 'static,
    done: impl Fn() + 'static,
) {
    let (set, done) = (Rc::new(set), Rc::new(done));
    let (changed, changed_done) = (set.clone(), done.clone());
    keep.borrow_mut().push(session.subscribe_to_signal(
        Some(PORTAL),
        Some("org.freedesktop.portal.Settings"),
        Some("SettingChanged"),
        Some(PORTAL_PATH),
        Some(NAMESPACE),
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let p = signal.parameters;
            let (namespace, key) = (p.child_value(0), p.child_value(1));
            let (Some(namespace), Some(key)) = (namespace.str(), key.str()) else {
                return;
            };
            let value = p.child_value(2).as_variant().and_then(|v| v.get::<u32>());
            changed(namespace, key, value);
            changed_done();
        },
    ));
    session.call(
        Some(PORTAL),
        PORTAL_PATH,
        "org.freedesktop.portal.Settings",
        "ReadAll",
        Some(&(vec![NAMESPACE],).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        None::<&gio::Cancellable>,
        move |reply| {
            let all = match reply {
                Ok(reply) => reply.child_value(0),
                Err(e) => return log("the appearance portal wasn't read", &e),
            };
            for entry in all.iter() {
                let Some(namespace) = entry.child_value(0).str().map(str::to_owned) else {
                    continue;
                };
                for setting in entry.child_value(1).iter() {
                    let (key, value) = (setting.child_value(0), setting.child_value(1));
                    let value = value.as_variant().and_then(|v| v.get::<u32>());
                    set(&namespace, key.str().unwrap_or_default(), value);
                }
            }
            done();
        },
    );
}

/// The GlobalShortcuts portal's session holding the hotkey; closed when dropped, and an answer
/// that comes after is dropped too.
pub struct Shortcut {
    bus: gio::DBusConnection,
    held: Rc<RefCell<Held>>,
}

#[derive(Default)]
struct Held {
    session: Option<String>,
    _activated: Option<gio::SignalSubscription>,
}

impl Drop for Shortcut {
    fn drop(&mut self) {
        if let Some(session) = self.held.borrow_mut().session.take() {
            close(&self.bus, &session);
        }
    }
}

fn close(bus: &gio::DBusConnection, session: &str) {
    bus.call(
        Some(PORTAL),
        session,
        "org.freedesktop.portal.Session",
        "Close",
        None,
        None,
        gio::DBusCallFlags::NONE,
        -1,
        None::<&gio::Cancellable>,
        |_| {},
    );
}

/// Why the portal didn't bind the hotkey.
pub enum Unbound {
    /// No GlobalShortcuts portal.
    Missing,
    /// The user declined, or the portal refused.
    Declined,
}

/// Binds the hotkey with the GlobalShortcuts portal, offering `trigger` (the user confirms it
/// in the desktop's own dialog, which says it does `description`): `pressed` on each activation,
/// `failed` if it isn't bound.
pub fn shortcut(
    bus: &gio::DBusConnection,
    trigger: String,
    description: String,
    pressed: impl Fn() + 'static,
    failed: impl FnOnce(Unbound) + 'static,
) -> Shortcut {
    let shortcut = Shortcut {
        bus: bus.clone(),
        held: Rc::default(),
    };
    let held = Rc::downgrade(&shortcut.held);
    let still_held = held.clone();
    let failed = move |unbound| {
        if still_held.strong_count() > 0 {
            failed(unbound);
        }
    };
    let bus2 = bus.clone();
    request(
        bus,
        "CreateSession",
        |token| {
            let options = glib::VariantDict::new(None);
            options.insert_value("handle_token", &token.to_variant());
            options.insert_value("session_handle_token", &token.to_variant());
            glib::Variant::tuple_from_iter([options.end()])
        },
        move |answer| {
            let handle = match answer {
                Answer::Missing => return failed(Unbound::Missing),
                Answer::Response(0, results) => results
                    .lookup_value("session_handle", None)
                    .and_then(|v| v.str().map(str::to_owned)),
                Answer::Response(..) => None,
            };
            let Some(handle) = handle else {
                return failed(Unbound::Declined);
            };
            // The hotkey changed while the portal answered.
            let Some(held) = held.upgrade() else {
                return close(&bus2, &handle);
            };
            let ours = handle.clone();
            *held.borrow_mut() = Held {
                session: Some(handle.clone()),
                _activated: Some(bus2.subscribe_to_signal(
                    Some(PORTAL),
                    Some("org.freedesktop.portal.GlobalShortcuts"),
                    Some("Activated"),
                    Some(PORTAL_PATH),
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |signal| {
                        if signal.parameters.child_value(0).str() == Some(ours.as_str()) {
                            pressed();
                        }
                    },
                )),
            };
            bind(&bus2, &handle, &trigger, &description, failed);
        },
    );
    shortcut
}

fn bind(
    bus: &gio::DBusConnection,
    session: &str,
    trigger: &str,
    description: &str,
    failed: impl FnOnce(Unbound) + 'static,
) {
    let Ok(session) = glib::variant::ObjectPath::try_from(session.to_owned()) else {
        return failed(Unbound::Declined);
    };
    let details = glib::VariantDict::new(None);
    details.insert_value("description", &description.to_variant());
    details.insert_value("preferred_trigger", &trigger.to_variant());
    let entry = glib::Variant::tuple_from_iter(["open".to_variant(), details.end()]);
    let shortcuts = glib::Variant::array_from_iter_with_type(entry.type_(), [entry.clone()]);
    request(
        bus,
        "BindShortcuts",
        move |token| {
            let options = glib::VariantDict::new(None);
            options.insert_value("handle_token", &token.to_variant());
            glib::Variant::tuple_from_iter([
                session.to_variant(),
                shortcuts,
                "".to_variant(),
                options.end(),
            ])
        },
        move |answer| {
            let bound = match answer {
                Answer::Missing => return failed(Unbound::Missing),
                Answer::Response(0, results) => results
                    .lookup_value("shortcuts", None)
                    .is_some_and(|all| all.iter().any(|s| s.child_value(0).str() == Some("open"))),
                Answer::Response(..) => false,
            };
            if !bound {
                failed(Unbound::Declined);
            }
        },
    );
}

enum Answer {
    /// The call failed: no such portal.
    Missing,
    /// The request's `Response`: its code (0 when done) and results.
    Response(u32, glib::VariantDict),
}

/// Calls a GlobalShortcuts method that answers on a request object, listening on that object
/// first so the answer can't be missed; `args` builds the arguments from the request's token.
fn request(
    bus: &gio::DBusConnection,
    method: &str,
    args: impl FnOnce(&str) -> glib::Variant,
    answered: impl FnOnce(Answer) + 'static,
) {
    static TOKENS: AtomicU32 = AtomicU32::new(0);
    let token = format!("notcho{}", TOKENS.fetch_add(1, Ordering::Relaxed));
    let unique = bus.unique_name().unwrap_or_default();
    let path = request_path(&unique, &token);
    let answered = Rc::new(RefCell::new(Some(answered)));
    let subscription: Rc<RefCell<Option<gio::SignalSubscription>>> = Rc::default();
    let (on_response, held) = (answered.clone(), subscription.clone());
    *subscription.borrow_mut() = Some(bus.subscribe_to_signal(
        Some(PORTAL),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&path),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let p = signal.parameters;
            let code = p.child_value(0).get::<u32>().unwrap_or(2);
            let results = glib::VariantDict::new(Some(&p.child_value(1)));
            if let Some(answered) = on_response.borrow_mut().take() {
                answered(Answer::Response(code, results));
            }
            held.borrow_mut().take();
        },
    ));
    bus.call(
        Some(PORTAL),
        PORTAL_PATH,
        "org.freedesktop.portal.GlobalShortcuts",
        method,
        Some(&args(&token)),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        None::<&gio::Cancellable>,
        move |reply| {
            if let Err(e) = reply {
                log("the GlobalShortcuts portal wasn't reached", &e);
                subscription.borrow_mut().take();
                if let Some(answered) = answered.borrow_mut().take() {
                    answered(Answer::Missing);
                }
            }
        },
    );
}
