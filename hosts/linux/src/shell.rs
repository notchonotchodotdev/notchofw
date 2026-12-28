//! The GTK shell (ADR 0026): starts the core through notcho-ffi and shows one island window per
//! monitor, a transparent strip across its top that takes the pointer only over the shape (its
//! input region). It is a layer surface where the compositor has layer-shell; elsewhere GTK runs on
//! X11 (Xwayland on GNOME) and the window is override-redirect, placed and raised by the host. The
//! renderer's picture draws each notch, stepped on the frame clock while it moves. The windows
//! follow the monitors as they come, go and rescale. Raw toolkit calls only (spec §3.3):
//! notcho-hostkit's `Panels` decides what each window draws, takes and sends, `FullScreenWatch`
//! when a monitor shows a full-screen app (X11 only: Wayland shows a client no other windows, and
//! the `Top` layer sits under a full-screen one, `Overlay` while "hide in full screen" is off),
//! `Keyboard` when a panel takes the keyboard, and `SettingsApplier` what the settings change. The
//! ports' calls arrive here on GTK's main thread and go to `ports`, the system's events come from
//! `events`; the crate's library decides the hotkey's grabs and display, the appearance, the lock
//! and sleep events, a panel's keys and the locale's words. The render frames fold into
//! notcho-hostkit's `Trees`, and the library's renderer (`render`) draws the trees each notch shows
//! over it, the plugins' images kept in an `ImageStore`; `Alerts` says what to announce. The app
//! shell (spec §15.6) is the tray icon (`status_item`) and Settings (`settings_window`) over
//! notcho-hostkit's `MenuItem` and `SettingsPane`, the plugin packages it is given or the user
//! chooses (`packages`), the rotating log file, and the desktop entry, MIME type and autostart
//! entry the library writes (`desktop`), in the host's own words (`HostText`). A standalone app
//! (spec §15.8) is the same executable beside a `notcho-app.json`, which notcho-hostkit's `AppMode`
//! reads; every app takes part in the hosting handoff through notcho-ffi's `Handoff`, drawing only
//! while it hosts.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::CStr;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{env, iter};
use std::{fs, io, process, thread};

use gdk4_x11::{X11Display, X11Surface};
use gtk::prelude::*;
use gtk::{cairo, gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, LayerShell};
use notcho_ffi::{
    Clipboard, Core, CoreConfig, DeveloperEvents, DeveloperListener, Handoff, HandoffApp,
    HandoffEvents, LogFile, LogLevel, LogPort, Notice, Notifier, PermissionPrompt,
    PermissionPrompter, PluginsObserver, Presenter, SettingsObserver, Severity, UrlOpener,
};
use notcho_hostkit::alerts::Alerts;
use notcho_hostkit::app_menu::{CoreCommand, MenuItem};
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::arrange::Size;
use notcho_hostkit::click_through::Pointer;
use notcho_hostkit::developer_settings::{DevSession, DeveloperConnection};
use notcho_hostkit::displays::{FullScreenWatch, Monitor, STRIP_HEIGHT, Window, monitor_at};
use notcho_hostkit::geometry::{PixelPoint, PixelRect, Point, Rect};
use notcho_hostkit::host_text::{HostText, Message};
use notcho_hostkit::images::{ImageStore, premultiplied_bgra};
use notcho_hostkit::keyboard::{KeyAction, Keyboard};
use notcho_hostkit::login::{LoginItem, switch};
use notcho_hostkit::mouse::MouseAction;
use notcho_hostkit::notices::NoticeText;
use notcho_hostkit::onboarding::{Onboarding, Step};
use notcho_hostkit::packages::{is_package, not_a_package, not_installed};
use notcho_hostkit::page_dots::PageDots;
use notcho_hostkit::panels::Panels;
use notcho_hostkit::plugin_settings::{InstalledPlugin, SettingsPane};
use notcho_hostkit::prompts::{PermissionPrompts, PermissionSheet, PromptAction, PromptRequest};
use notcho_hostkit::render::right_to_left;
use notcho_hostkit::scroll::WHEEL_STEP;
use notcho_hostkit::settings::{HostSettings, Hotkey, SettingChange, SettingsApplier};
use notcho_hostkit::store_settings::Store;
use notcho_hostkit::trees::Trees;
use notcho_hostkit::urls::openable_url;
use notcho_linux::appearance::{PortalAppearance, appearance, languages};
use notcho_linux::desktop::{
    Autostart, ICON, MIME_PACKAGE, PACKAGE_TYPE, Places, Registration, autostart_entry,
    desktop_entry, program, registration, system_entries, xdg_home,
};
use notcho_linux::format::{Formatter, twelve_hour};
use notcho_linux::hotkeys::{
    HotkeyConflict, HotkeyRoute, Recorded, hotkey_display, hotkey_route, keycode, keysym,
    portal_trigger, recorded, x11_grabs,
};
use notcho_linux::keys::key_event;
use notcho_linux::relaunch::{self, Relaunch, relaunched};
use notcho_linux::render::{self, Context, Image, IslandView, RenderEvent};
use notcho_linux::system::{ScreenLock, session_lookup, sleep};
use notcho_linux::tray::{MenuEntry, entries};
use notcho_protocol::event::{HostEvent, Modifiers, RequestId, SystemEvent};
use notcho_protocol::frame::{StateFrame, VisiblePlugins};
use notcho_protocol::geometry::{DisplayId, DisplayInfo};
use notcho_protocol::permission::{Replaces, Signer};
use notcho_protocol::tree::Slot;
use notcho_protocol::wire;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection as Wayland, Dispatch, QueueHandle};
use x11rb::connection::Connection as _;
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, EventMask,
    GrabMode, InputFocus, ModMask, StackMode,
};
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::RustConnection;
use x11rb::{CURRENT_TIME, NONE};

use crate::events::{self, Shortcut, Subscriptions, Unbound};
use crate::instance;
use crate::ports::{self, PromptWindow};
use crate::settings_window::{Ask, SettingsWindow};
use crate::status_item::{Pixmap, StatusItem};

/// The longest a layer surface keeps the keyboard exclusively, in case the compositor never
/// reports it active (NOT-525).
const EXCLUSIVE_FOR: Duration = Duration::from_millis(250);

thread_local! {
    /// Everything GTK's handlers reach, on the main thread.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn run() {
    // notcho, or a standalone app around one plugin, as the config beside the executable says.
    let folder = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| fail("the app's folder isn't known"));
    let mode = AppMode::beside(&folder).unwrap_or_else(|e| fail(&e.to_string()));
    // AT-SPI names the app by its program name, "Unnamed" without one (NOT-523).
    glib::set_prgname(Some(mode.name()));
    glib::set_application_name(mode.name());
    let bus = |kind| {
        gio::bus_get_sync(kind, None::<&gio::Cancellable>)
            .inspect_err(|e| eprintln!("notcho: the {kind:?} D-Bus wasn't reached: {e}"))
            .ok()
    };
    // The packages the file manager opened the app with, for this app or the one running.
    let files = relaunch::absolute(
        env::args_os().skip(1).map(PathBuf::from),
        &env::current_dir().unwrap_or_default(),
    );
    let session = bus(gio::BusType::Session);
    // One app per id: a later launch hands its files to the app running, and quits.
    if let Some(bus) = &session {
        let opened = |files| {
            with_app(|app| app.relaunched(files));
        };
        if !instance::claim(bus, mode.id(), &files, opened) {
            return;
        }
    }
    // Before GTK starts: X11 (Xwayland on a Wayland session) unless the compositor has
    // layer-shell (ADR 0026), so GNOME gets an override-redirect window.
    if !has_layer_shell() {
        gdk::set_allowed_backends("x11");
    }
    gtk::init().unwrap_or_else(|e| fail(&e.to_string()));
    let display = gdk::Display::default().unwrap_or_else(|| fail("no display connected"));
    let monitors = monitors(&display);
    let primary = monitors
        .first()
        .map(|(_, m)| m.display_info())
        .unwrap_or_else(|| fail("no display connected"));
    let data = notcho_linux::data_dir(env::var_os("XDG_DATA_HOME"), env::var_os("HOME"), mode.id())
        .unwrap_or_else(|| fail("HOME isn't set"));
    let xdg = |name, fallback| {
        xdg_home(env::var_os(name), env::var_os("HOME"), fallback)
            .unwrap_or_else(|| fail("HOME isn't set"))
    };
    let logs = xdg("XDG_STATE_HOME", ".local/state").join(mode.id());
    let places = Places::new(
        xdg("XDG_DATA_HOME", ".local/share"),
        xdg("XDG_CONFIG_HOME", ".config"),
        mode.id(),
    );
    let log = LogFile::new(logs.to_string_lossy().into_owned());
    let config = CoreConfig {
        data_dir: data.to_string_lossy().into_owned(),
        // The executable is the runtime, so its version is too, whatever the app's own (§15.8).
        host_version: env!("CARGO_PKG_VERSION").to_owned(),
        display: serde_json::to_string(&primary).expect("a display serializes"),
        languages: languages(variable),
        // Every app draws once it hosts (spec §15.8): one notch, whichever notcho apps run.
        held: true,
    };
    let ports = Arc::new(Ports { log: log.clone() });
    let core = Core::new(
        config,
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
    )
    .unwrap_or_else(|e| fail(&e.to_string()));
    let developer = Developer {
        core: core.clone(),
        folder: data.to_string_lossy().into_owned(),
        logs,
        events: ports.clone(),
        listener: None,
    };
    let handoff = start_handoff(&core, &mode, &folder, ports);
    let x11 = display.is::<X11Display>().then(X11::connect).flatten();
    let main_loop = glib::MainLoop::new(None, false);
    css(&display);
    let mut app = App {
        core,
        panels: Panels::new(Vec::new()),
        full_screen: FullScreenWatch::default(),
        keyboard: Keyboard::default(),
        monitors: Vec::new(),
        outputs: Vec::new(),
        reported: Vec::new(),
        islands: Vec::new(),
        x11,
        ticking: false,
        last: None,
        settings: SettingsApplier::default(),
        hides_in_full_screen: true,
        shortcut: None,
        hovered: None,
        prompts: PermissionPrompts::default(),
        prompt: None,
        lock: ScreenLock::default(),
        portal: PortalAppearance::default(),
        session: session.clone(),
        system: bus(gio::BusType::System),
        notice_capabilities: session
            .as_ref()
            .map(ports::notice_capabilities)
            .unwrap_or_default(),
        subscriptions: Subscriptions::default(),
        trees: Trees::default(),
        alerts: Alerts::default(),
        images: ImageStore::default(),
        shown: HashMap::new(),
        formatter: formatter(&languages(variable)),
        // Read once from the environment, as the text and the locale's words are (spec §15.6).
        right_to_left: right_to_left(languages(variable).first().map(String::as_str)),
        ticks: HashMap::new(),
        main_loop: main_loop.clone(),
        log,
        places,
        text: HostText::new(&languages(variable)),
        pane: SettingsPane::default(),
        tray: None,
        settings_window: None,
        bundled: mode.bundled_plugin(&folder),
        onboarding: Onboarding::default(),
        icon: folder.join("icon.png"),
        mode,
        handoff,
    };
    app.pane.set_developer(Box::new(developer), &app.mode);
    app.show(monitors);
    app.register_desktop();
    if let Some(x11) = app.x11.clone() {
        x11.listen();
        app.x11_check(&x11);
    }
    app.appearance_changed();
    let (system, session, keep) = (
        app.system.clone(),
        app.session.clone(),
        app.subscriptions.clone(),
    );
    APP.set(Some(app));
    follow(&display, system.as_ref(), session.as_ref(), &keep);
    with_app(|app| {
        app.tray = app.session.as_ref().and_then(|bus| {
            let choose = |item| {
                with_app(|app| app.chose(item));
            };
            let activate = || {
                with_app(App::open_settings);
            };
            let icon = (app.mode.name(), app_pixmap(&app.icon));
            StatusItem::new(bus, app.menu(), icon, choose, activate)
        });
        // The packages the file manager opened the app with: the core is ready.
        app.open_packages(files);
        // notcho offers Focus once the user is onboarded (`settings`): its prompt follows the
        // onboarding.
        if !app.mode.onboards() {
            app.offer_bundled();
        }
    });
    let versions = notcho_ffi::versions();
    // not localized: stderr, which the smoke test waits on
    eprintln!(
        "notcho launched: core {}, protocol {:?}, bridge ABI {}",
        versions.core, versions.protocol, versions.bridge_abi
    );
    main_loop.run();
    APP.take();
}

/// Elects among the notcho apps running (spec §15.8, ADR 0030): a standalone app hands its plugin
/// to the host and notcho joins it, and each draws once it hosts. The shared folder is in `$HOME`.
/// A handoff that can't start hosts alone (the core decides), and is logged.
fn start_handoff(
    core: &Arc<Core>,
    mode: &AppMode,
    folder: &Path,
    ports: Arc<Ports>,
) -> Option<Arc<Handoff>> {
    let app = HandoffApp {
        name: mode.name().to_owned(),
        bundle_id: mode.id().to_owned(),
        home: variable("HOME").filter(|home| !home.is_empty()),
        package: mode
            .handoff_package(folder)
            .map(|path| path.to_string_lossy().into_owned()),
        development: mode.is_development_build(),
    };
    Handoff::start(core.clone(), app, ports)
        // not localized: stderr
        .inspect_err(|e| eprintln!("notcho: the hosting handoff didn't start: {e}"))
        .ok()
}

/// A standalone app's tray picture, `icon.png` beside its executable, 22 pixels square; `None`
/// for notcho's own, or when it can't be read.
fn app_pixmap(path: &Path) -> Option<Pixmap> {
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_file_at_size(path, 22, 22).ok()?;
    let pixbuf = if pixbuf.has_alpha() {
        pixbuf
    } else {
        pixbuf.add_alpha(false, 0, 0, 0).ok()?
    };
    let (width, height) = (pixbuf.width(), pixbuf.height());
    let pixels = pixbuf.read_pixel_bytes();
    let argb = notcho_linux::desktop::argb(
        &pixels,
        usize::try_from(width).ok()?,
        usize::try_from(height).ok()?,
        usize::try_from(pixbuf.rowstride()).ok()?,
    );
    (!argb.is_empty()).then_some((width, height, argb))
}

fn variable(name: &str) -> Option<String> {
    env::var(name).ok()
}

/// Hears what changes outside the app: the monitors (deferred, since GTK says so from inside its
/// own handlers), logind, the time zone and the clock, and the appearance.
fn follow(
    display: &gdk::Display,
    system: Option<&gio::DBusConnection>,
    session: Option<&gio::DBusConnection>,
    keep: &Subscriptions,
) {
    let list = display.monitors();
    let changed = || {
        glib::idle_add_local_once(|| {
            with_app(App::monitors_changed);
        });
    };
    let rescaled = move |monitor: &gdk::Monitor| {
        monitor.connect_notify_local(None, move |_, _| changed());
    };
    for monitor in list.iter::<gdk::Monitor>().flatten() {
        rescaled(&monitor);
    }
    list.connect_items_changed(move |list, at, _, added| {
        for i in at..at + added {
            if let Some(monitor) = list.item(i).and_downcast::<gdk::Monitor>() {
                rescaled(&monitor);
            }
        }
        changed();
    });
    let system_event = |event| {
        with_app(|app| app.send(&HostEvent::System(event)));
    };
    if let Some(system) = system {
        events::logind(
            system,
            session_lookup(variable("XDG_SESSION_ID"), process::id()),
            keep,
            move |starting| system_event(sleep(starting)),
            move |locked| {
                with_app(|app| app.locked(locked));
            },
        );
        events::time_zone(system, keep, move || {
            system_event(SystemEvent::ClockChanged)
        });
    }
    events::clock(move || system_event(SystemEvent::ClockChanged));
    if let Some(settings) = gtk::Settings::default() {
        settings.connect_gtk_enable_animations_notify(|_| {
            with_app(App::appearance_changed);
        });
    }
    if let Some(session) = session {
        events::appearance(
            session,
            keep,
            |namespace, key, value| {
                with_app(|app| app.portal.set(namespace, key, value));
            },
            || {
                with_app(App::appearance_changed);
            },
        );
    }
}

fn fail(message: &str) -> ! {
    // not localized: stderr, as the app quits
    eprintln!("notcho couldn't start: {message}");
    process::exit(1);
}

/// `None` while a handler already holds the app (a signal GTK emits from inside another).
fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Whether the Wayland compositor has layer-shell: one registry round trip, false off Wayland.
fn has_layer_shell() -> bool {
    struct Globals(bool);
    impl Dispatch<WlRegistry, ()> for Globals {
        fn event(
            globals: &mut Self,
            _: &WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Wayland,
            _: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global { interface, .. } = event {
                globals.0 |= interface == "zwlr_layer_shell_v1";
            }
        }
    }
    let Ok(wayland) = Wayland::connect_to_env() else {
        return false;
    };
    let mut queue = wayland.new_event_queue();
    let _registry = wayland.display().get_registry(&queue.handle(), ());
    let mut globals = Globals(false);
    queue.roundtrip(&mut globals).is_ok() && globals.0
}

/// Every connected monitor, in GTK's order (Wayland has no primary): the first is the one plugins
/// load with.
fn monitors(display: &gdk::Display) -> Vec<(gdk::Monitor, Monitor)> {
    let list = display.monitors();
    (0..list.n_items())
        .filter_map(|i| {
            let gdk = list.item(i).and_downcast::<gdk::Monitor>()?;
            let g = gdk.geometry();
            let bounds = Rect::new(
                g.x().into(),
                g.y().into(),
                g.width().into(),
                g.height().into(),
            );
            let monitor =
                notcho_linux::monitor(gdk.connector().as_deref(), i, bounds, gdk.scale())?;
            Some((gdk, monitor))
        })
        .collect()
}

/// The locale's number marks and clock (`nl_langinfo`, after GTK set the locale from the
/// environment), and GLib's `strftime` in the local time zone, read again at each draw.
fn formatter(languages: &[String]) -> Formatter {
    // SAFETY: nl_langinfo returns a NUL-terminated string the C library owns, valid until the
    // next call on this thread; it is copied at once.
    let info = |item| {
        unsafe { CStr::from_ptr(libc::nl_langinfo(item)) }
            .to_string_lossy()
            .into_owned()
    };
    Formatter {
        decimal: info(libc::RADIXCHAR),
        group: info(libc::THOUSEP),
        twelve_hour: twelve_hour(&info(libc::T_FMT)),
        strftime: Box::new(|at, pattern| {
            glib::DateTime::from_unix_local(at.floor() as i64)
                .and_then(|time| time.format(pattern))
                .map(|text| text.to_string())
                .unwrap_or_default()
        }),
        text: HostText::new(languages),
    }
}

/// The wall clock, in epoch seconds.
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// The notch is always dark (spec §10.5): its controls take GTK's dark style.
fn css(display: &gdk::Display) {
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(true);
    }
    let css = gtk::CssProvider::new();
    css.load_from_string(&format!(
        // Only the islands: Settings and the dialogs keep the theme's background.
        "window.notcho-island {{ background: transparent; }}\n{}",
        render::CSS
    ));
    gtk::style_context_add_provider_for_display(
        display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// One monitor's window and what it draws in: the notch and the trees it shows.
struct Island {
    window: gtk::Window,
    view: IslandView,
}

impl Island {
    fn xid(&self) -> Option<u32> {
        let surface = self.window.surface().and_downcast::<X11Surface>()?;
        // An X11 window id is 29 bits wide (the X protocol), whatever `c_ulong`'s width.
        Some(surface.xid() as u32)
    }

    /// The `Top` layer, which a full-screen window covers, while "hide in full screen" is on;
    /// `Overlay` while it is off. Nothing for an X11 window.
    fn hide_in_full_screen(&self, hides: bool) {
        if self.window.is_layer_window() {
            let layer = if hides {
                gtk4_layer_shell::Layer::Top
            } else {
                gtk4_layer_shell::Layer::Overlay
            };
            self.window.set_layer(layer);
        }
    }

    /// Takes the keyboard: exclusively on a layer surface, which the compositor focuses at once
    /// (on demand it would wait for the next click), on demand again once it has it (`is-active`)
    /// or after `EXCLUSIVE_FOR` at the latest, so a click elsewhere takes it away; straight on
    /// demand when it has it already, as no `is-active` change would come to end the exclusive
    /// grab (NOT-525). By `SetInputFocus` on X11, where the window manager never focuses an
    /// unmanaged window.
    fn take_keyboard(&self, x11: Option<&X11>) {
        if self.window.is_layer_window() {
            if self.window.is_active() {
                self.window.set_keyboard_mode(KeyboardMode::OnDemand);
            } else {
                self.window.set_keyboard_mode(KeyboardMode::Exclusive);
                let window = self.window.downgrade();
                glib::timeout_add_local_once(EXCLUSIVE_FOR, move || {
                    if let Some(window) = window.upgrade()
                        && window.keyboard_mode() == KeyboardMode::Exclusive
                    {
                        window.set_keyboard_mode(KeyboardMode::OnDemand);
                    }
                });
            }
        }
        if let (Some(x11), Some(xid)) = (x11, self.xid()) {
            x11.focus(xid);
        }
        self.window.present();
    }

    fn give_keyboard_back(&self, x11: Option<&X11>) {
        if self.window.is_layer_window() {
            self.window.set_keyboard_mode(KeyboardMode::None);
        }
        if let Some(x11) = x11 {
            x11.give_focus_back();
        }
    }
}

/// The island's window across the top of `gdk`, the strip's height: transparent, taking the
/// keyboard only while its panel is focused, and the pointer only inside its input region. A
/// layer surface, on the layer "hide in full screen" picks; on X11, override-redirect over
/// `monitor`'s strip, so no window manager places, decorates or lists it.
fn island(gdk: &gdk::Monitor, monitor: &Monitor, x11: Option<Rc<X11>>, hides: bool) -> Island {
    let geometry = gdk.geometry();
    let window = gtk::Window::new();
    window.set_title(Some("notcho"));
    window.add_css_class("notcho-island");
    window.set_decorated(false);
    window.set_default_size(geometry.width(), geometry.height().min(STRIP_HEIGHT as i32));
    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_namespace(Some("notcho"));
        window.set_monitor(Some(gdk));
        window.set_keyboard_mode(KeyboardMode::None);
        for edge in [Edge::Top, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        // At the output's top edge, over a top panel as the Mac's notch is over the menu bar,
        // not below the panel's exclusive zone (ADR 0026).
        window.set_exclusive_zone(-1);
    }
    let strip = monitor.strip();
    let placed = x11.clone();
    window.connect_realize(move |window| {
        let Some(surface) = window.surface() else {
            return;
        };
        surface.set_input_region(Some(&cairo::Region::create()));
        let xid = surface.downcast_ref::<X11Surface>().map(|s| s.xid() as u32);
        if let (Some(x11), Some(xid)) = (&x11, xid) {
            x11.unmanage(xid);
        }
    });
    // After GTK has mapped it, where GTK would leave it at the root's origin.
    window.connect_map(move |window| {
        let xid = window
            .surface()
            .and_downcast::<X11Surface>()
            .map(|s| s.xid() as u32);
        if let (Some(x11), Some(xid)) = (&placed, xid) {
            x11.place(xid, strip);
        }
    });
    // A click in another app, or on Wayland anywhere outside the island, which the app never
    // sees: the panel collapses (ADR 0026).
    let id = monitor.id().clone();
    window.connect_is_active_notify(move |window| {
        if !window.is_active() {
            with_app(|app| app.resigned(&id));
        } else if window.is_layer_window() && window.keyboard_mode() == KeyboardMode::Exclusive {
            window.set_keyboard_mode(KeyboardMode::OnDemand);
        }
    });
    let events: render::Events = {
        let display = monitor.id().clone();
        Rc::new(move |event| {
            // Later on the main loop: a control's signal can come while the app draws it.
            let display = display.clone();
            glib::idle_add_local_once(move || {
                with_app(|app| app.render_event(&display, event));
            });
        })
    };
    let view = IslandView::new(events);
    window.set_child(Some(&view.fixed));
    pointer(&window, monitor.id());
    keys(&window, monitor.id());
    let island = Island { window, view };
    island.hide_in_full_screen(hides);
    island.window.present();
    island
}

/// Hover and clicks on the window, display-local: the window's origin is its monitor's.
fn pointer(window: &gtk::Window, display: &DisplayId) {
    let at = {
        let display = display.clone();
        move |x, y| Pointer {
            display: display.clone(),
            location: Point::new(x, y),
        }
    };
    // In the capture phase, so the core hears what the slots' controls take too.
    let motion = gtk::EventControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (enter, moved) = (at.clone(), at.clone());
    motion.connect_enter(move |_, x, y| {
        with_app(|app| {
            app.hovered = Some(enter(x, y).display);
            app.pointer(|p| p.moved_on(enter(x, y)));
        });
    });
    motion.connect_motion(move |_, x, y| {
        with_app(|app| app.pointer(|p| p.moved_on(moved(x, y))));
    });
    let left = display.clone();
    motion.connect_leave(move |_| {
        with_app(|app| app.pointer(|p| p.left(&left)));
    });
    window.add_controller(motion);
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let pressed = display.clone();
    click.connect_pressed(move |_, _, x, y| {
        with_app(|app| {
            app.pointer(|p| p.pressed_on(at(x, y)));
            app.clicked(&pressed, Point::new(x, y));
        });
    });
    window.add_controller(click);
    // The wheel or touchpad scrolls the expanded slot's list under the pointer.
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    let id = display.clone();
    scroll.connect_scroll(move |scroll, _, dy| {
        let Some((x, y)) = scroll.current_event().and_then(|e| e.position()) else {
            return glib::Propagation::Proceed;
        };
        let step = match scroll.unit() {
            gdk::ScrollUnit::Wheel => WHEEL_STEP,
            _ => 1.0,
        };
        let at = Point::new(x, y);
        if with_app(|app| app.scroll(&id, at, dy * step)).unwrap_or(false) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(scroll);
}

/// The panel's keys: Tab and Shift-Tab move between the expanded slot's controls in tree order
/// (before GTK's own focus moves), and Escape, Return and the arrows a control doesn't take go to
/// the core while the panel holds the keyboard.
fn keys(window: &gtk::Window, display: &DisplayId) {
    let tabs = gtk::EventControllerKey::new();
    tabs.set_propagation_phase(gtk::PropagationPhase::Capture);
    let id = display.clone();
    tabs.connect_key_pressed(move |_, key, _, state| {
        let backward =
            key == gdk::Key::ISO_Left_Tab || state.contains(gdk::ModifierType::SHIFT_MASK);
        let tab = matches!(
            key,
            gdk::Key::Tab | gdk::Key::ISO_Left_Tab | gdk::Key::KP_Tab
        );
        let moved = tab && with_app(|app| app.tab(&id, backward)).unwrap_or(false);
        if moved {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(tabs);
    let keys = gtk::EventControllerKey::new();
    let id = display.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        let modifiers = Modifiers {
            control: state.contains(gdk::ModifierType::CONTROL_MASK),
            option: state.contains(gdk::ModifierType::ALT_MASK),
            shift: state.contains(gdk::ModifierType::SHIFT_MASK),
            command: state.contains(gdk::ModifierType::SUPER_MASK),
        };
        let sent = key
            .name()
            .and_then(|name| key_event(&name, modifiers))
            .and_then(|event| with_app(|app| app.key(&id, event)))
            .unwrap_or(false);
        if sent {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);
}

struct App {
    core: Arc<Core>,
    panels: Panels,
    full_screen: FullScreenWatch,
    keyboard: Keyboard,
    /// In the same order as `islands`.
    monitors: Vec<Monitor>,
    /// GTK's monitors, in the same order: a window is bound to its output.
    outputs: Vec<gdk::Monitor>,
    /// The displays last sent in `displaysChanged`.
    reported: Vec<DisplayInfo>,
    islands: Vec<Island>,
    /// While GTK runs on X11.
    x11: Option<Rc<X11>>,
    /// A tick callback is stepping the notches.
    ticking: bool,
    /// The frame time of the last step, in µs.
    last: Option<i64>,
    settings: SettingsApplier,
    hides_in_full_screen: bool,
    /// The GlobalShortcuts portal's session holding the hotkey.
    shortcut: Option<Shortcut>,
    /// The display the pointer was last on our window of: where the hotkey opens on Wayland.
    hovered: Option<DisplayId>,
    prompts: PermissionPrompts,
    prompt: Option<PromptWindow>,
    lock: ScreenLock,
    portal: PortalAppearance,
    session: Option<gio::DBusConnection>,
    system: Option<gio::DBusConnection>,
    /// What the notification server can show, asked once at launch.
    notice_capabilities: Vec<String>,
    subscriptions: Subscriptions,
    trees: Trees,
    /// What to announce of the alert showing.
    alerts: Alerts,
    images: ImageStore<Image>,
    /// What each display's notch shows, and since when: its animations count from then.
    shown: HashMap<DisplayId, (VisiblePlugins, Instant)>,
    formatter: Formatter,
    right_to_left: bool,
    /// Each display's next `DateText` tick.
    ticks: HashMap<DisplayId, glib::SourceId>,
    main_loop: glib::MainLoop,
    log: Arc<LogFile>,
    places: Places,
    text: HostText,
    /// Settings' rows, from the settings and plugins the core reported last.
    pane: SettingsPane,
    tray: Option<StatusItem>,
    /// Made when first opened.
    settings_window: Option<SettingsWindow>,
    /// notcho, or a standalone app (spec §15.8).
    mode: AppMode,
    /// The package offered at launch, beside the executable: Focus, or a standalone app's own.
    bundled: PathBuf,
    /// When notcho shows the onboarding and offers Focus (spec §15.6).
    onboarding: Onboarding,
    /// A standalone app's picture, beside its executable.
    icon: PathBuf,
    /// Who of the notcho apps running hosts the notch, until the app quits.
    handoff: Option<Arc<Handoff>>,
}

impl App {
    fn send(&self, event: &HostEvent) {
        let json = serde_json::to_string(event).expect("a host event serializes");
        if let Err(e) = self.core.send(json) {
            eprintln!("notcho: an event wasn't sent: {e}");
        }
    }

    fn state(&mut self, json: &str) {
        let frame = match serde_json::from_str::<StateFrame>(json) {
            Ok(frame) => frame,
            Err(e) => return eprintln!("notcho: a state frame didn't parse: {e}"),
        };
        let actions = self.panels.apply_state(&frame);
        self.act(actions);
        self.alerts.state(&frame);
        let keys = self.keyboard.state(&frame);
        self.keys(keys);
        if let Some(i) = self.monitors.iter().position(|m| *m.id() == frame.display) {
            self.input_region(i);
        }
        self.animate();
        self.draw_all();
        self.announce();
    }

    /// Tells the screen reader an alert's page the first time it reads anything (spec §19).
    fn announce(&mut self) {
        let Some(text) = self
            .alerts
            .announcement(&self.trees, &self.formatter, now())
        else {
            return;
        };
        if let Some(island) = self.islands.first() {
            island
                .window
                .announce(&text, gtk::AccessibleAnnouncementPriority::High);
        }
    }

    /// A render frame: its plugin's trees replace the last, and the images they show are now the
    /// most recently used.
    fn render(&mut self, json: &str) {
        match self.trees.apply(json) {
            Ok(Some(plugin)) => {
                for slot in Slot::ALL {
                    if let Some(tree) = self.trees.tree(&plugin, slot) {
                        self.images.shown(&plugin, &tree.image_sources());
                    }
                }
                self.draw_all();
                self.announce();
            }
            Ok(None) => {}
            Err(e) => eprintln!("notcho: a render frame didn't parse: {e}"),
        }
    }

    /// The decoded pixels of `plugin`'s image `src`, kept for its `Image` nodes.
    fn image(&mut self, plugin: &str, src: &str, width: u32, height: u32, rgba: &[u8]) {
        let Some(bgra) = premultiplied_bgra(width, height, rgba) else {
            return eprintln!("notcho: an image's pixels don't match its size");
        };
        let bytes = bgra.len();
        let texture = gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::B8g8r8a8Premultiplied,
            &glib::Bytes::from_owned(bgra),
            width as usize * 4,
        );
        let image = Image {
            texture: texture.upcast(),
            size: Size::new(f64::from(width), f64::from(height)),
        };
        self.images.put(plugin, src, image, bytes);
        self.draw_all();
    }

    fn forget_images(&mut self, plugin: &str) {
        self.images.forget(plugin);
        self.draw_all();
    }

    /// Draws every display's trees, stepping on the frame clock while any of them moves; true
    /// while one does.
    fn draw_all(&mut self) -> bool {
        let mut moving = false;
        for i in 0..self.islands.len() {
            moving |= self.draw_slots(i);
        }
        if moving {
            self.animate();
        }
        moving
    }

    /// Draws what the `i`th display's notch shows where the notch is now, and again at its next
    /// `DateText` tick; true while something in it moves.
    fn draw_slots(&mut self, i: usize) -> bool {
        let id = self.monitors[i].id().clone();
        let visible = self.panels.visible(&id);
        let since = match self.shown.get(&id) {
            Some((shown, since)) if *shown == visible => *since,
            _ => {
                let now = Instant::now();
                self.shown.insert(id.clone(), (visible.clone(), now));
                now
            }
        };
        let layers = self.panels.layers(&id);
        let look = layers.last().map(|l| l.look.clone());
        let dots = PageDots::new(&visible);
        let reduce_motion = !gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
        let context = Context {
            images: &self.images,
            formatter: &self.formatter,
            text: &self.text,
            now: now(),
            elapsed: since.elapsed().as_secs_f64(),
            reduce_motion,
            right_to_left: self.right_to_left,
        };
        let island = &mut self.islands[i];
        let size = (
            f64::from(island.window.width()),
            f64::from(island.window.height()),
        );
        let content = self.trees.content(&visible);
        let slots = look
            .as_ref()
            .map(|look| render::slot_trees(look, &content, self.right_to_left))
            .unwrap_or_default();
        let shape = look.as_ref().map(|look| look.shape.frame());
        let drawn = island
            .view
            .show(&layers, dots.as_ref(), &slots, shape, size, &context);
        if let Some(tick) = self.ticks.remove(&id) {
            tick.remove();
        }
        if let Some(seconds) = drawn.tick {
            let display = id.clone();
            let source =
                glib::timeout_add_local_once(Duration::from_secs_f64(seconds), move || {
                    with_app(|app| {
                        app.ticks.remove(&display);
                        if let Some(i) = app.monitors.iter().position(|m| *m.id() == display) {
                            app.draw_slots(i);
                        }
                    });
                });
            self.ticks.insert(id, source);
        }
        drawn.moving
    }

    fn render_event(&mut self, display: &DisplayId, event: RenderEvent) {
        match event {
            RenderEvent::Send(event) => self.send(&event),
            RenderEvent::TextField(focused) => {
                let actions = self.keyboard.text_field(display, focused);
                self.keys(actions);
            }
            RenderEvent::Redraw => self.redraw(display),
        }
    }

    fn redraw(&mut self, display: &DisplayId) {
        if let Some(i) = self.monitors.iter().position(|m| m.id() == display) {
            self.draw_slots(i);
        }
    }

    /// The wheel over `display`'s window: whether a list scrolled.
    fn scroll(&mut self, display: &DisplayId, at: Point, dy: f64) -> bool {
        let Some(i) = self.monitors.iter().position(|m| m.id() == display) else {
            return false;
        };
        let scrolled = self.islands[i].view.scroll(at, dy);
        if scrolled {
            self.draw_slots(i);
        }
        scrolled
    }

    /// Tab in `display`'s panel: focus moves to the expanded slot's next control in tree order.
    fn tab(&mut self, display: &DisplayId, backward: bool) -> bool {
        let Some(i) = self.monitors.iter().position(|m| m.id() == display) else {
            return false;
        };
        let visible = self.panels.visible(display);
        let Some(shown) = self.trees.content(&visible).expanded else {
            return false;
        };
        let tree = shown.tree;
        let view = &self.islands[i].view;
        let Some(next) = tree.next_focus(view.focused().as_deref(), backward) else {
            return false;
        };
        view.focus(&next);
        true
    }

    /// A press on `display`'s notch: inside the open panel it takes the keyboard, and on a page
    /// dot it selects the dot's page. The window decides rather than the dot's invisible button,
    /// which a redraw between press and release would replace, losing the click (NOT-525).
    fn clicked(&mut self, display: &DisplayId, at: Point) {
        let actions = self.keyboard.clicked(display);
        self.keys(actions);
        let Some(i) = self.monitors.iter().position(|m| m.id() == display) else {
            return;
        };
        if let Some(event) = self.islands[i].view.dot_at(at) {
            self.send(&event);
        }
    }

    /// A key the panel's controls left: to the core while the panel holds the keyboard.
    fn key(&mut self, display: &DisplayId, event: notcho_protocol::event::KeyEvent) -> bool {
        match self.keyboard.pressed(display, event) {
            Some(event) => {
                self.send(&event);
                true
            }
            None => false,
        }
    }

    /// A window per monitor, made again for a new layout, and the displays reported when they
    /// changed.
    fn show(&mut self, monitors: Vec<(gdk::Monitor, Monitor)>) {
        for island in self.islands.drain(..) {
            island.window.destroy();
        }
        self.islands = monitors
            .iter()
            .map(|(gdk, m)| island(gdk, m, self.x11.clone(), self.hides_in_full_screen))
            .collect();
        (self.outputs, self.monitors) = monitors.into_iter().unzip();
        let ids = self.monitors.iter().map(|m| m.id().clone()).collect();
        self.pane.set_displays(ids);
        self.shell_changed();
        let gone = self.panels.set_monitors(self.monitors.clone());
        self.act(gone);
        for i in 0..self.islands.len() {
            self.input_region(i);
        }
        // The old windows' tick callback went with them.
        self.ticking = false;
        self.animate();
        self.draw_all();
        let reported: Vec<DisplayInfo> = self.monitors.iter().map(Monitor::display_info).collect();
        if reported != self.reported {
            self.send(&HostEvent::DisplaysChanged(reported.clone()));
            self.reported = reported;
        }
    }

    /// A monitor came, went, moved or rescaled; nothing changes while the outputs and the layout
    /// are the same.
    fn monitors_changed(&mut self) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let now = monitors(&display);
        let same = now
            .iter()
            .map(|(gdk, m)| (gdk, m))
            .eq(self.outputs.iter().zip(&self.monitors));
        if same {
            return;
        }
        self.show(now);
        if let Some(x11) = self.x11.clone() {
            self.x11_check(&x11);
        }
    }

    fn keys(&self, actions: Vec<KeyAction>) {
        let island = |display: &DisplayId| {
            let i = self.monitors.iter().position(|m| m.id() == display)?;
            self.islands.get(i)
        };
        for action in actions {
            match action {
                KeyAction::BecomeKey(d) => {
                    if let Some(island) = island(&d) {
                        island.take_keyboard(self.x11.as_deref());
                    }
                }
                KeyAction::ResignKey(d) => {
                    if let Some(island) = island(&d) {
                        island.give_keyboard_back(self.x11.as_deref());
                    }
                }
                KeyAction::Send(event) => self.send(&event),
            }
        }
    }

    fn resigned(&mut self, display: &DisplayId) {
        let actions = self.keyboard.resigned(display);
        self.keys(actions);
    }

    fn locked(&mut self, locked: bool) {
        if let Some(event) = self.lock.locked(locked) {
            self.send(&HostEvent::System(event));
        }
    }

    fn appearance_changed(&mut self) {
        let animations = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
        let now = appearance(&self.portal, animations, variable);
        self.send(&HostEvent::AppearanceChanged(now));
    }

    fn settings(&mut self, json: &str) {
        let Some(settings) = HostSettings::from_json(json) else {
            return eprintln!("notcho: the settings didn't parse");
        };
        if self.mode.onboards() {
            match self.onboarding.reported(settings.onboarded) {
                Some(Step::Show) => self.welcome(),
                Some(Step::Offer) => self.offer_bundled(),
                None => {}
            }
        }
        self.pane.set_settings(&settings);
        let name = settings.hotkey.as_ref().map(notcho_linux::hotkeys::name);
        self.pane.set_hotkey_name(name);
        for change in self.settings.apply(settings) {
            match change {
                SettingChange::Hotkey(hotkey) => self.set_hotkey(hotkey),
                SettingChange::HidesInFullScreen(hides) => {
                    self.hides_in_full_screen = hides;
                    for island in &self.islands {
                        island.hide_in_full_screen(hides);
                    }
                }
            }
        }
        self.shell_changed();
    }

    /// The onboarding (spec §15.6); Got it, or Escape, turns the setting on and offers Focus.
    fn welcome(&self) {
        let dialog = gtk::AlertDialog::builder()
            .message(self.text.say("onboarding-title"))
            .detail(format!(
                "{}\n\n{}",
                self.text.say("onboarding-intro"),
                self.text.say("onboarding-focus")
            ))
            .buttons([self.text.say("onboarding-got-it")])
            .cancel_button(0)
            .default_button(0)
            .build();
        dialog.choose(None::<&gtk::Window>, None::<&gio::Cancellable>, |chose| {
            if chose.is_ok() {
                with_app(App::got_it);
            }
        });
    }

    fn got_it(&mut self) {
        let (command, offer) = self.onboarding.got_it();
        self.run(command);
        if offer.is_some() {
            self.offer_bundled();
        }
    }

    /// Replaces the hotkey; the old one goes first, so a conflict leaves none registered.
    fn set_hotkey(&mut self, hotkey: Option<Hotkey>) {
        if let Some(x11) = &self.x11 {
            x11.ungrab();
        }
        self.shortcut = None;
        self.pane.set_hotkey_problem(None);
        let Some(hotkey) = hotkey else {
            return;
        };
        let route = hotkey_route(variable("WAYLAND_DISPLAY"), self.x11.is_some());
        let conflict = match (route, &self.x11, &self.session) {
            (Some(HotkeyRoute::X11), Some(x11), _) => x11.grab(&hotkey).err(),
            (Some(HotkeyRoute::Portal), _, Some(bus)) => {
                let trigger = portal_trigger(&hotkey).unwrap_or_default();
                let held = hotkey.clone();
                let failed = move |unbound| {
                    let conflict = match unbound {
                        Unbound::Missing => HotkeyConflict::Unavailable,
                        Unbound::Declined => HotkeyConflict::Declined,
                    };
                    with_app(|app| app.conflict(conflict, &held));
                };
                let pressed = || {
                    with_app(App::hotkey_pressed);
                };
                let open = self.text.say("shortcut-open");
                self.shortcut = Some(events::shortcut(bus, trigger, open, pressed, failed));
                None
            }
            _ => Some(HotkeyConflict::Unavailable),
        };
        if let Some(conflict) = conflict {
            self.conflict(conflict, &hotkey);
        }
    }

    /// Told as a notice, and shown in Settings under the hotkey until another is registered.
    fn conflict(&mut self, conflict: HotkeyConflict, hotkey: &Hotkey) {
        let message = conflict.message(hotkey, &self.text);
        let text = NoticeText::new(wire::Severity::Warning, None, &message, &self.text);
        self.notice(&text, wire::Severity::Warning);
        self.pane.set_hotkey_problem(Some(message));
        self.shell_changed();
    }

    /// The hotkey opens the notch on the display the user is on: the pointer's on X11, the one
    /// last hovered on Wayland.
    fn hotkey_pressed(&mut self) {
        let on = match &self.x11 {
            Some(x11) => x11
                .pointer()
                .and_then(|p| monitor_at(&self.monitors, p))
                .map(|m| m.id().clone()),
            None => self.hovered.clone(),
        };
        if let Some(display) = hotkey_display(on.as_ref(), &self.monitors) {
            self.send(&HostEvent::Hotkey { display });
        }
    }

    /// A notice's log lines, and a desktop notification.
    fn notice(&self, text: &NoticeText, severity: wire::Severity) {
        // not localized: stderr, the notice's log line
        eprintln!("{severity:?} {}", text.log_line());
        let level = match severity {
            wire::Severity::Info => LogLevel::Info,
            wire::Severity::Warning => LogLevel::Warn,
            wire::Severity::Error => LogLevel::Error,
        };
        self.log.notice(level, None, text.log_line());
        if let Some(bus) = &self.session {
            ports::notify(
                bus,
                self.mode.name(),
                text,
                severity,
                &self.notice_capabilities,
            );
        }
    }

    /// The core's list of installed plugins; one that doesn't parse is logged and dropped.
    fn plugins_changed(&mut self, json: &str) {
        let Some(plugins) = InstalledPlugin::list(json) else {
            return eprintln!("notcho: the plugin list didn't parse");
        };
        self.pane.set_plugins(plugins);
        self.shell_changed();
    }

    /// The core's store; one that doesn't parse is logged and dropped.
    fn store_changed(&mut self, json: &str) {
        let Some(store) = Store::parse(json) else {
            return eprintln!("notcho: the store didn't parse");
        };
        self.pane.set_store(store);
        self.shell_changed();
    }

    /// The tray menu's items and their dbusmenu entries.
    fn menu(&self) -> (Vec<MenuItem>, Vec<MenuEntry>) {
        let developer = self.pane.developer_connection();
        let items = MenuItem::items_in(self.pane.plugins(), &self.mode, developer);
        let entries = entries(&items, &self.text, &self.mode);
        (items, entries)
    }

    /// The tray menu and Settings show the plugins and settings as the core reports them.
    fn shell_changed(&self) {
        if let Some(tray) = &self.tray {
            tray.set_items(self.menu());
        }
        if let Some(window) = &self.settings_window {
            let rows = self.pane.rows_in(&self.text, &self.mode);
            window.update(rows, self.autostart().is_on(), self.pane.recording());
        }
    }

    /// The app hosts the notch now, or no longer does (spec §15.8): it draws only while it does.
    fn hosting(&mut self, hosting: bool) {
        let actions = self.panels.set_drawing(hosting);
        self.act(actions);
        for i in 0..self.islands.len() {
            self.input_region(i);
        }
        self.animate();
        self.draw_all();
    }

    /// Offers the bundled plugin: Focus once, a standalone app's whenever it isn't installed, even
    /// once declined (spec §15.6, §15.8); a package that is missing or can't be read is logged.
    fn offer_bundled(&self) {
        let package = &self.bundled;
        let path = package.to_string_lossy().into_owned();
        if let Err(e) = self
            .core
            .install_bundled(path, self.mode.offers_plugin_again())
        {
            // not localized: stderr
            eprintln!(
                "notcho: the bundled plugin {} wasn't offered: {e}",
                package.display()
            );
        }
    }

    /// An item of the tray menu.
    fn chose(&mut self, item: MenuItem) {
        if let Some(command) = item.command() {
            return self.run(command);
        }
        match item {
            MenuItem::Settings => self.open_settings(),
            MenuItem::InstallPlugin => choose_packages(&self.text),
            MenuItem::About => self.about(),
            MenuItem::EnablePlugin => self.offer_bundled(),
            MenuItem::Quit => self.quit(),
            _ => {}
        }
    }

    fn open_settings(&mut self) {
        let title = self.mode.settings_title(&self.text);
        let launches_at_login = self.autostart().is_on();
        let window = self.settings_window.get_or_insert_with(|| {
            SettingsWindow::new(
                &self.text,
                &title,
                Rc::new(|ask| {
                    // Later on the main loop: a control's signal can come while the app updates it.
                    glib::idle_add_local_once(move || {
                        with_app(|app| app.asked(ask));
                    });
                }),
            )
        });
        window.update(
            self.pane.rows_in(&self.text, &self.mode),
            launches_at_login,
            self.pane.recording(),
        );
        window.present();
        if let Some(command) = self.pane.opening(&self.mode) {
            self.run(command);
        }
    }

    fn asked(&mut self, ask: Ask) {
        match ask {
            Ask::Pane(action) => match self.pane.act(&action) {
                Some(command) => self.run(command),
                None => {
                    self.confirm_uninstall();
                    // Recording starts or stops: the button says so.
                    self.shell_changed();
                }
            },
            Ask::Key(name, held) => {
                let command = match recorded(&name) {
                    Recorded::Modifier => return,
                    Recorded::Escape => {
                        self.pane.cancel_recording();
                        None
                    }
                    Recorded::Key(key) => self.pane.record(&key, held),
                };
                if let Some(command) = command {
                    self.run(command);
                }
                self.shell_changed();
            }
            Ask::Typed(typed) => {
                if let Some(command) = self.pane.typed(&typed) {
                    self.run(command);
                }
            }
            Ask::LaunchAtLogin => {
                if let Some(problem) = switch(&self.autostart(), &self.text) {
                    let text = NoticeText::new(wire::Severity::Error, None, &problem, &self.text);
                    self.notice(&text, wire::Severity::Error);
                }
                self.shell_changed();
            }
        }
    }

    /// Launch at login: the app's autostart entry.
    fn autostart(&self) -> Autostart {
        Autostart {
            path: self.places.autostart.clone(),
            entry: autostart_entry(&own_program().to_string_lossy(), self.mode.name()),
        }
    }

    /// A session's first load of a plugin: Settings comes forward to ask, unless it was denied.
    fn developer_asked(&mut self, session: DevSession) {
        if self.pane.developer().is_some_and(|d| d.asked(session)) {
            self.open_settings();
        }
    }

    fn developer_ended(&mut self, session: &str) {
        if let Some(developer) = self.pane.developer() {
            developer.ended(session);
        }
        self.shell_changed();
    }

    /// The listener didn't start (its folder can't be written, or no port is free): a notice,
    /// and the connection is turned off.
    fn developer_failed(&mut self, error: &str) {
        let message = Message::new("developer-failed").arg("error", error);
        let message = self.text.render(&message);
        let text = NoticeText::new(wire::Severity::Error, None, &message, &self.text);
        self.notice(&text, wire::Severity::Error);
        if let Some(off) = self.pane.developer().map(|d| d.failed()) {
            self.run(off);
        }
    }

    /// Asks before an uninstall Settings started; the answer goes to the pane.
    fn confirm_uninstall(&self) {
        let (Some(window), Some(question)) = (
            &self.settings_window,
            self.pane.uninstall_question(&self.text),
        ) else {
            return;
        };
        let detail = self.text.say("settings-uninstall-detail");
        let buttons = [self.text.say("cancel"), self.text.say("settings-uninstall")];
        window.confirm(&question, &detail, buttons, |confirmed| {
            with_app(|app| {
                if !confirmed {
                    return app.pane.cancel_uninstall();
                }
                if let Some(command) = app.pane.confirm_uninstall() {
                    app.run(command);
                }
            });
        });
    }

    fn about(&self) {
        let about = gtk::AboutDialog::new();
        about.set_program_name(Some(self.mode.name()));
        about.set_version(Some(self.mode.version(env!("CARGO_PKG_VERSION"))));
        about.set_website(Some("https://notchonotcho.dev"));
        about.present();
    }

    /// Asks the core; a refusal is logged (the core reports its own notices).
    fn run(&self, command: CoreCommand) {
        let done = match command {
            CoreCommand::Enable(plugin) => self.core.enable(plugin),
            CoreCommand::Disable(plugin) => self.core.disable(plugin),
            CoreCommand::Uninstall(plugin) => self.core.uninstall(plugin),
            CoreCommand::Grant {
                plugin,
                permissions,
            } => self.core.grant(plugin, permissions),
            CoreCommand::SetSetting { key, value } => self.core.set_setting(key, value),
            CoreCommand::CheckForUpdates => self.core.check_for_updates(),
            CoreCommand::OpenStore => self.core.open_store(),
            CoreCommand::SearchStore { text, category } => self.core.search_store(text, category),
            CoreCommand::InstallFromStore(plugin) => self.core.install_from_store(plugin),
            CoreCommand::OpenLicense { plugin, restore } => self.core.open_license(plugin, restore),
        };
        if let Err(e) = done {
            eprintln!("notcho: the core refused a change: {e}");
        }
    }

    /// A later launch of the app (`relaunch`): notcho installs its packages, else Settings opens.
    fn relaunched(&mut self, files: Vec<PathBuf>) {
        match relaunched(files, self.mode.manages_plugins()) {
            Relaunch::Install(files) => self.open_packages(files),
            Relaunch::Settings => self.open_settings(),
        }
    }

    /// Installs each package in turn; a file that isn't one, or one the core refuses at once, is
    /// an error notice naming it.
    fn open_packages(&self, paths: Vec<PathBuf>) {
        // A standalone app installs none (spec §15.8).
        if !self.mode.manages_plugins() {
            return;
        }
        for path in paths {
            let failed = if is_package(&path) {
                let installed = self.core.install(path.to_string_lossy().into_owned());
                installed
                    .err()
                    .map(|e| not_installed(&path, &e.to_string(), &self.text))
            } else {
                Some(not_a_package(&path, &self.text))
            };
            if let Some(text) = failed {
                self.notice(&text, wire::Severity::Error);
            }
        }
    }

    /// The desktop entry that opens plugin packages, the MIME type that names them and the icon,
    /// written when they differ from what this build would write, and the databases told. When a
    /// package installed them for everyone, the user's own copies, which would hide them, go. A
    /// standalone app does neither (`registration`).
    fn register_desktop(&self) {
        let places = [&self.places.entry, &self.places.mime, &self.places.icon];
        let mut changed = false;
        let packaged = system_entries(env::var_os("XDG_DATA_DIRS"))
            .iter()
            .any(|entry| entry.exists());
        let registration = registration(self.mode.manages_plugins(), packaged);
        if registration == Registration::Nothing {
            return;
        }
        if registration == Registration::RemoveOwn {
            for path in places {
                changed |= fs::remove_file(path).is_ok();
            }
        } else {
            let entry = desktop_entry(&own_program().to_string_lossy());
            for (path, text) in places.into_iter().zip([entry.as_str(), MIME_PACKAGE, ICON]) {
                if fs::read_to_string(path).ok().as_deref() == Some(text) {
                    continue;
                }
                match write(path, text) {
                    Ok(()) => changed = true,
                    // not localized: stderr
                    Err(e) => eprintln!("notcho: {} wasn't written: {e}", path.display()),
                }
            }
        }
        if changed {
            let database = self.places.mime_database.clone();
            let applications = self.places.entry.parent().map(Path::to_path_buf);
            // Off the main thread: the tools may take a moment, and may be missing.
            thread::spawn(move || {
                let _ = process::Command::new("update-mime-database")
                    .arg(&database)
                    .status();
                if let Some(applications) = applications {
                    let _ = process::Command::new("update-desktop-database")
                        .arg(applications)
                        .status();
                }
            });
        }
    }

    fn quit(&mut self) {
        // Hands the plugin back, or stops hosting, so the others elect at once.
        if let Some(handoff) = self.handoff.take() {
            handoff.stop();
        }
        // Deletes `developer.json`, so `notcho dev --app` doesn't find a stale port.
        if let Some(developer) = self.pane.developer() {
            developer.quit();
        }
        self.core.shutdown();
        self.log.flush();
        self.main_loop.quit();
    }

    fn read_clipboard(&self, id: u64) {
        ports::read_clipboard(move |text| {
            with_app(|app| {
                app.send(&HostEvent::ClipboardText {
                    request_id: RequestId(id),
                    text,
                });
            });
        });
    }

    fn prompting(&mut self, actions: Vec<PromptAction>) {
        for action in actions {
            match action {
                PromptAction::Show(request) => {
                    let id = request.id;
                    let answer = move |ticked| {
                        with_app(|app| app.answered(id, ticked));
                    };
                    let sheet = PermissionSheet::new(&request, &self.text);
                    let cancel = self.text.say("cancel");
                    self.prompt = Some(PromptWindow::open(&sheet, &cancel, answer));
                }
                PromptAction::Close => {
                    if let Some(prompt) = self.prompt.take() {
                        prompt.close();
                    }
                }
                PromptAction::Send(event) => self.send(&event),
            }
        }
    }

    fn answered(&mut self, id: u64, ticked: Option<Vec<String>>) {
        // A late answer to a prompt already gone leaves the one shown now alone.
        if !self.prompts.shows(id) {
            return;
        }
        if let Some(prompt) = self.prompt.take() {
            prompt.close();
        }
        let actions = self.prompts.answer(id, ticked);
        self.prompting(actions);
    }

    fn pointer(&mut self, event: impl FnOnce(&mut Panels) -> Vec<MouseAction>) {
        let actions = event(&mut self.panels);
        self.act(actions);
    }

    /// The input region already is the shape, so a window needn't switch to take the mouse.
    fn act(&self, actions: Vec<MouseAction>) {
        for action in actions {
            if let MouseAction::Send(event) = action {
                self.send(&HostEvent::Pointer(event));
            }
        }
    }

    /// The window takes the pointer over the shape its notch moves to. GDK's region is in the
    /// surface's logical pixels, so the shape is rasterized at 1 and GDK scales it (ADR 0026).
    fn input_region(&self, i: usize) {
        let Some(surface) = self.islands[i].window.surface() else {
            return;
        };
        let rows: Vec<cairo::RectangleInt> = self
            .panels
            .input_region(self.monitors[i].id(), 1.0)
            .into_iter()
            .map(|s| cairo::RectangleInt::new(s.start, s.row, s.end - s.start, 1))
            .collect();
        surface.set_input_region(Some(&cairo::Region::create_rectangles(&rows)));
    }

    /// Steps and draws on the first window's frame clock until every notch has settled.
    fn animate(&mut self) {
        let Some(first) = self.islands.first().filter(|_| !self.ticking) else {
            return;
        };
        first.view.fixed.add_tick_callback(|_, clock| {
            let time = clock.frame_time();
            with_app(|app| app.tick(time)).unwrap_or(glib::ControlFlow::Break)
        });
        self.ticking = true;
        self.last = None;
    }

    fn tick(&mut self, time: i64) -> glib::ControlFlow {
        let dt = self.last.map_or(0.0, |last| (time - last) as f64 / 1e6);
        let mut moving = self.panels.step(dt);
        // The notch and its trees follow the shape as it moves and grows, and their animations step.
        moving |= self.draw_all();
        self.last = Some(time);
        self.ticking = moving;
        if moving {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    }

    /// The X server's events: the hotkey pressed, another window activated (raise ours above
    /// it, check full screen) or the active one moved or resized (check full screen). Replies
    /// read while checking can queue more events, so it reads again until none is left.
    fn x11_events(&mut self) {
        let Some(x11) = self.x11.clone() else {
            return;
        };
        loop {
            let events: Vec<Event> =
                iter::from_fn(|| x11.conn.poll_for_event().ok().flatten()).collect();
            if events.is_empty() {
                return;
            }
            if events.iter().any(|e| x11.pressed(e)) {
                self.hotkey_pressed();
            }
            if events.iter().any(|e| x11.relevant(e)) {
                self.x11_check(&x11);
            }
        }
    }

    /// Raises the windows and checks full screen.
    fn x11_check(&mut self, x11: &X11) {
        for xid in self.islands.iter().filter_map(Island::xid) {
            x11.raise(xid);
        }
        let windows: Vec<Window> = x11.active().into_iter().collect();
        let events = self
            .full_screen
            .changed(&windows, &self.monitors, process::id());
        for event in events {
            self.send(&HostEvent::System(event));
        }
    }
}

/// The host's own connection to the X server GTK uses, for what GTK 4 has no API for (ADR 0026).
struct X11 {
    conn: RustConnection,
    root: u32,
    active_window: Atom,
    pid: Atom,
    window_type: Atom,
    desktop: Atom,
    /// The hotkey's key code while it is grabbed.
    grabbed: Cell<Option<u8>>,
    /// The window that had the keyboard before a panel took it.
    focused: Cell<Option<u32>>,
}

impl X11 {
    fn connect() -> Option<Rc<Self>> {
        let connected = (|| -> Result<Self, Box<dyn std::error::Error>> {
            let (conn, screen) = x11rb::connect(None)?;
            let root = conn.setup().roots[screen].root;
            let atom = |name: &[u8]| -> Result<Atom, ReplyError> {
                Ok(conn.intern_atom(false, name)?.reply()?.atom)
            };
            Ok(Self {
                active_window: atom(b"_NET_ACTIVE_WINDOW")?,
                pid: atom(b"_NET_WM_PID")?,
                window_type: atom(b"_NET_WM_WINDOW_TYPE")?,
                desktop: atom(b"_NET_WM_WINDOW_TYPE_DESKTOP")?,
                conn,
                root,
                grabbed: Cell::new(None),
                focused: Cell::new(None),
            })
        })();
        connected
            .inspect_err(|e| eprintln!("notcho: the X server wasn't reached: {e}"))
            .ok()
            .map(Rc::new)
    }

    /// Override-redirect, set before GTK maps the window: the window manager leaves it alone.
    fn unmanage(&self, window: u32) {
        let unmanaged = ChangeWindowAttributesAux::new().override_redirect(1);
        let done = (|| -> Result<(), ReplyError> {
            // Checked, so the server has it before GTK's own connection maps the window.
            self.conn
                .change_window_attributes(window, &unmanaged)?
                .check()
        })();
        if let Err(e) = done {
            eprintln!("notcho: the island's window is managed: {e}");
        }
    }

    /// Over `strip`, in the root window's pixels, above every other window.
    fn place(&self, window: u32, strip: PixelRect) {
        let at = ConfigureWindowAux::new()
            .x(strip.left)
            .y(strip.top)
            .width((strip.right - strip.left) as u32)
            .height((strip.bottom - strip.top) as u32)
            .stack_mode(StackMode::ABOVE);
        self.configure(window, &at);
    }

    fn raise(&self, window: u32) {
        self.configure(
            window,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        );
    }

    fn configure(&self, window: u32, aux: &ConfigureWindowAux) {
        let done = self
            .conn
            .configure_window(window, aux)
            .and_then(|_| self.conn.flush());
        if let Err(e) = done {
            eprintln!("notcho: the island's window wasn't placed: {e}");
        }
    }

    /// Hears the active window change.
    fn listen(&self) {
        let root = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        if let Err(e) = self
            .conn
            .change_window_attributes(self.root, &root)
            .and_then(|_| self.conn.flush())
        {
            eprintln!("notcho: the active window can't be followed: {e}");
        }
        glib_unix::unix_fd_add_local(
            self.conn.stream().as_raw_fd(),
            glib::IOCondition::IN,
            |_, _| {
                with_app(App::x11_events);
                glib::ControlFlow::Continue
            },
        );
    }

    /// Grabs the hotkey on the root window, with and without the lock keys: `Taken` when
    /// another client holds it (`BadAccess`), so none of it stays grabbed.
    fn grab(&self, hotkey: &Hotkey) -> Result<(), HotkeyConflict> {
        let setup = self.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(ReplyError::from)
            .and_then(|cookie| cookie.reply());
        let code = keysym(&hotkey.key)
            .zip(map.ok())
            .and_then(|(sym, map)| keycode(sym, min, map.keysyms_per_keycode, &map.keysyms))
            .ok_or(HotkeyConflict::Unavailable)?;
        self.grabbed.set(Some(code));
        for mask in x11_grabs(hotkey.modifiers) {
            let grabbed = self
                .conn
                .grab_key(
                    true,
                    self.root,
                    ModMask::from(mask),
                    code,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .map_err(ReplyError::from)
                .and_then(|cookie| cookie.check());
            if let Err(e) = grabbed {
                self.ungrab();
                return Err(match e {
                    ReplyError::X11Error(e) if e.error_kind == ErrorKind::Access => {
                        HotkeyConflict::Taken
                    }
                    _ => HotkeyConflict::Unavailable,
                });
            }
        }
        Ok(())
    }

    fn ungrab(&self) {
        if let Some(code) = self.grabbed.take() {
            let done = self
                .conn
                .ungrab_key(code, self.root, ModMask::ANY)
                .and_then(|_| self.conn.flush());
            if let Err(e) = done {
                eprintln!("notcho: the hotkey wasn't released: {e}");
            }
        }
    }

    fn pressed(&self, event: &Event) -> bool {
        matches!(event, Event::KeyPress(e) if Some(e.detail) == self.grabbed.get())
    }

    /// Where the pointer is, in the root window's pixels.
    fn pointer(&self) -> Option<PixelPoint> {
        let at = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some(PixelPoint {
            x: at.root_x.into(),
            y: at.root_y.into(),
        })
    }

    /// Gives `window` the keyboard, keeping the window that had it.
    fn focus(&self, window: u32) {
        let had = self
            .conn
            .get_input_focus()
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        self.focused
            .set(had.map(|f| f.focus).filter(|&w| w != NONE && w != window));
        let done = self
            .conn
            .set_input_focus(InputFocus::PARENT, window, CURRENT_TIME)
            .and_then(|_| self.conn.flush());
        if let Err(e) = done {
            eprintln!("notcho: the panel didn't take the keyboard: {e}");
        }
    }

    /// Back to the window that had the keyboard, else wherever the pointer is.
    fn give_focus_back(&self) {
        let (focus, to) = match self.focused.take() {
            Some(window) => (InputFocus::PARENT, window),
            None => (
                InputFocus::POINTER_ROOT,
                u32::from(InputFocus::POINTER_ROOT),
            ),
        };
        let done = self
            .conn
            .set_input_focus(focus, to, CURRENT_TIME)
            .and_then(|_| self.conn.flush());
        if let Err(e) = done {
            eprintln!("notcho: the keyboard wasn't given back: {e}");
        }
    }

    fn relevant(&self, event: &Event) -> bool {
        match event {
            Event::PropertyNotify(e) => e.atom == self.active_window,
            Event::ConfigureNotify(_) => true,
            _ => false,
        }
    }

    /// The active window, for the full-screen rule (ADR 0003), heard from again when it moves or
    /// resizes; none without a window manager.
    fn active(&self) -> Option<Window> {
        let read = || -> Result<Option<Window>, ReplyError> {
            let c = &self.conn;
            let property = |window, name, kind: AtomEnum, length| {
                c.get_property(false, window, name, kind, 0, length)
            };
            let active = property(self.root, self.active_window, AtomEnum::WINDOW, 1)?.reply()?;
            let Some(window) = active
                .value32()
                .and_then(|mut v| v.next())
                .filter(|&w| w != 0)
            else {
                return Ok(None);
            };
            let moves = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
            c.change_window_attributes(window, &moves)?;
            let size = c.get_geometry(window)?.reply()?;
            let at = c.translate_coordinates(window, self.root, 0, 0)?.reply()?;
            let pid = property(window, self.pid, AtomEnum::CARDINAL, 1)?.reply()?;
            let kinds = property(window, self.window_type, AtomEnum::ATOM, 16)?.reply()?;
            let (left, top) = (i32::from(at.dst_x), i32::from(at.dst_y));
            Ok(Some(Window {
                owner_pid: pid.value32().and_then(|mut v| v.next()).unwrap_or(0),
                bounds: PixelRect {
                    left,
                    top,
                    right: left + i32::from(size.width),
                    bottom: top + i32::from(size.height),
                },
                is_desktop: kinds
                    .value32()
                    .is_some_and(|mut v| v.any(|k| k == self.desktop)),
            }))
        };
        read()
            .inspect_err(|e| eprintln!("notcho: the active window wasn't read: {e}"))
            .ok()
            .flatten()
    }
}

/// The host ports. The core calls them on its own thread, which must not wait: each call goes to
/// GTK's main context, in the order called, where the app carries it out; log lines go straight
/// to the log file, which takes them from any thread.
struct Ports {
    log: Arc<LogFile>,
}

fn on_main(call: impl FnOnce(&mut App) + Send + 'static) {
    glib::MainContext::default().invoke(move || {
        with_app(call);
    });
}

impl Presenter for Ports {
    fn apply_state(&self, frame: String) {
        on_main(move |app| app.state(&frame));
    }
    fn render(&self, frame: String) {
        on_main(move |app| app.render(&frame));
    }
    fn image(&self, plugin: String, src: String, width: u32, height: u32, rgba: Vec<u8>) {
        on_main(move |app| app.image(&plugin, &src, width, height, &rgba));
    }
    fn forget_images(&self, plugin: String) {
        on_main(move |app| app.forget_images(&plugin));
    }
}

impl Clipboard for Ports {
    fn read_text(&self, request_id: u64) {
        on_main(move |app| app.read_clipboard(request_id));
    }
    fn write_text(&self, text: String) {
        on_main(move |_| ports::write_clipboard(&text));
    }
}

impl UrlOpener for Ports {
    fn open_url(&self, url: String) {
        if openable_url(&url).is_some() {
            on_main(move |_| ports::open_url(&url));
        } else {
            // not localized: stderr
            eprintln!("notcho: a URL that isn't https: or mailto: wasn't opened");
        }
    }
}

impl PermissionPrompter for Ports {
    fn prompt(&self, r: PermissionPrompt) {
        let request = PromptRequest {
            id: r.id,
            name: r.name,
            author: r.author,
            version: r.version,
            permissions: r.permissions,
            replaces: r.replaces.map(|x| Replaces {
                version: x.version,
                downgrade: x.downgrade,
                paid: x.paid,
            }),
            preselected: r.preselected,
            signer: r.signer.map(|s| Signer {
                fingerprint: s.fingerprint,
                marketplace: s.marketplace,
                newly_signed: s.newly_signed,
            }),
        };
        on_main(move |app| {
            let actions = app.prompts.ask(request);
            app.prompting(actions);
        });
    }
    fn dismiss(&self, request_id: u64) {
        on_main(move |app| {
            let actions = app.prompts.dismiss(request_id);
            app.prompting(actions);
        });
    }
}

impl Notifier for Ports {
    fn notify(&self, notice: Notice) {
        let severity = match notice.severity {
            Severity::Info => wire::Severity::Info,
            Severity::Warning => wire::Severity::Warning,
            Severity::Error => wire::Severity::Error,
        };
        on_main(move |app| {
            let text = NoticeText::new(
                severity,
                notice.plugin.as_deref(),
                &notice.message,
                &app.text,
            );
            app.notice(&text, severity);
        });
    }
}

/// The hosting handoff (spec §15.8): whether the app draws, and the notices a guest shows as its
/// own. An app older than the other app sharing the notch shows the notice alone: the Linux host
/// has no updater yet.
impl HandoffEvents for Ports {
    fn hosting(&self, hosting: bool) {
        on_main(move |app| app.hosting(hosting));
    }
    fn notice(&self, notice: Notice) {
        self.notify(notice);
    }
    fn outdated(&self, notice: Notice) {
        self.notify(notice);
    }
}

impl DeveloperEvents for Ports {
    fn asked(&self, session: String, plugin: String, name: String) {
        let session = DevSession {
            id: session,
            plugin,
            name,
        };
        on_main(move |app| app.developer_asked(session));
    }
    fn ended(&self, session: String) {
        on_main(move |app| app.developer_ended(&session));
    }
}

/// Settings → Developer's port (spec §13.4): notcho-ffi's listener, writing `developer.json` in
/// the data folder while the connection is on, its sessions heard through `events`, and the log
/// file, shown in the file manager.
struct Developer {
    core: Arc<Core>,
    folder: String,
    logs: PathBuf,
    events: Arc<Ports>,
    listener: Option<Arc<DeveloperListener>>,
}

impl DeveloperConnection for Developer {
    fn start(&mut self) {
        let events = self.events.clone();
        match DeveloperListener::start(self.folder.clone(), self.core.clone(), events) {
            Ok(listener) => self.listener = Some(listener),
            Err(e) => {
                let error = e.to_string();
                // Later on the main loop: the app is busy with the setting that started it.
                glib::idle_add_local_once(move || {
                    with_app(|app| app.developer_failed(&error));
                });
            }
        }
    }
    fn stop(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.stop();
        }
    }
    fn answer(&mut self, session: &str, plugin: &str, approved: bool) {
        if let Some(listener) = &self.listener {
            listener.answer(session.to_owned(), plugin.to_owned(), approved);
        }
    }
    fn disconnect(&mut self, session: &str) {
        if let Some(listener) = &self.listener {
            listener.disconnect(session.to_owned());
        }
    }
    fn reveal_logs(&mut self) {
        let file = gio::File::for_path(self.logs.join("notcho.log"));
        gtk::FileLauncher::new(Some(&file)).open_containing_folder(
            None::<&gtk::Window>,
            None::<&gio::Cancellable>,
            |opened| {
                if let Err(e) = opened {
                    // not localized: stderr
                    eprintln!("notcho: the logs weren't shown: {e}");
                }
            },
        );
    }
}

impl SettingsObserver for Ports {
    fn settings_changed(&self, settings: String) {
        on_main(move |app| app.settings(&settings));
    }
}

impl PluginsObserver for Ports {
    fn plugins_changed(&self, plugins: String) {
        on_main(move |app| app.plugins_changed(&plugins));
    }

    fn store_changed(&self, store: String) {
        on_main(move |app| app.store_changed(&store));
    }
}

impl LogPort for Ports {
    fn log(&self, level: LogLevel, plugin: Option<String>, message: String) {
        if level != LogLevel::Debug {
            self.log.log(level, plugin.clone(), message.clone());
        }
        eprintln!(
            "{level:?} {}: {message}",
            plugin.as_deref().unwrap_or("notcho")
        );
    }
}

/// Writes `text` to `path`, making its folder.
fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, text)
}

/// Install Plugin…: the packages the user picks are installed.
fn choose_packages(text: &HostText) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&text.say("package-filter")));
    filter.add_pattern("*.notchoplugin");
    filter.add_mime_type(PACKAGE_TYPE);
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(text.say("menu-install-plugin"))
        .filters(&filters)
        .default_filter(&filter)
        .build();
    dialog.open_multiple(None::<&gtk::Window>, None::<&gio::Cancellable>, |chosen| {
        let Ok(files) = chosen else { return };
        let paths: Vec<PathBuf> = files
            .iter::<gio::File>()
            .filter_map(|f| f.ok()?.path())
            .collect();
        with_app(|app| app.open_packages(paths));
    });
}

/// What the desktop and autostart entries start: this executable, or the AppImage it runs from.
fn own_program() -> PathBuf {
    program(
        env::current_exe().unwrap_or_default(),
        env::var_os("APPIMAGE"),
    )
}
