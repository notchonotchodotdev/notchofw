//! The GTK shell (ADR 0026): starts the core through notcho-ffi and shows one island window per
//! monitor, a transparent strip across its top that takes the pointer only over the shape (its
//! input region). It is a layer surface where the compositor has layer-shell; elsewhere GTK runs on
//! X11 (Xwayland on GNOME) and the window is override-redirect, placed and raised by the host. A
//! cairo drawing area draws each notch, stepped on the frame clock while it moves. Raw toolkit
//! calls only (spec §3.3): notcho-hostkit's `Panels` decides what each window draws, takes and
//! sends, `FullScreenWatch` when a monitor shows a full-screen app (X11 only: Wayland shows a
//! client no other windows, and the `Top` layer sits under a full-screen one). The other ports
//! only log; NOT-444 and NOT-445 do them.

use std::cell::RefCell;
use std::os::fd::AsRawFd;
use std::process;
use std::rc::Rc;
use std::sync::Arc;
use std::{env, iter};

use gdk4_x11::{X11Display, X11Surface};
use gtk::prelude::*;
use gtk::{cairo, gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, LayerShell};
use notcho_ffi::{
    Clipboard, Core, CoreConfig, LogLevel, LogPort, Notice, Notifier, PermissionPrompt,
    PermissionPrompter, PluginsObserver, Presenter, SettingsObserver, UrlOpener,
};
use notcho_hostkit::click_through::Pointer;
use notcho_hostkit::displays::{FullScreenWatch, Monitor, STRIP_HEIGHT, Window};
use notcho_hostkit::geometry::{PixelRect, Point, Rect};
use notcho_hostkit::mouse::MouseAction;
use notcho_hostkit::panels::{Layer, Panels};
use notcho_hostkit::shape::Segment;
use notcho_protocol::event::HostEvent;
use notcho_protocol::frame::StateFrame;
use notcho_protocol::geometry::DisplayId;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection as Wayland, Dispatch, QueueHandle};
use x11rb::connection::Connection as _;
use x11rb::errors::ReplyError;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, EventMask,
    StackMode,
};
use x11rb::rust_connection::RustConnection;

thread_local! {
    /// Everything GTK's handlers reach, on the main thread.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn run() {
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
    let data = notcho_linux::data_dir(env::var_os("XDG_DATA_HOME"), env::var_os("HOME"))
        .unwrap_or_else(|| fail("HOME isn't set"));
    let config = CoreConfig {
        data_dir: data.to_string_lossy().into_owned(),
        host_version: env!("CARGO_PKG_VERSION").to_owned(),
        display: serde_json::to_string(&primary).expect("a display serializes"),
        languages: Vec::new(),
        held: false,
    };
    let ports = Arc::new(Ports);
    let core = Core::new(
        config,
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports.clone(),
        ports,
    )
    .unwrap_or_else(|e| fail(&e.to_string()));
    let x11 = display.is::<X11Display>().then(X11::connect).flatten();
    css(&display);
    let islands = monitors
        .iter()
        .map(|(gdk, m)| island(gdk, m, x11.clone()))
        .collect();
    let mut app = App {
        core,
        panels: Panels::new(monitors.iter().map(|(_, m)| m.clone()).collect()),
        full_screen: FullScreenWatch::default(),
        monitors: monitors.into_iter().map(|(_, m)| m).collect(),
        islands,
        x11,
        ticking: false,
        last: None,
    };
    app.send(&HostEvent::DisplaysChanged(
        app.monitors.iter().map(Monitor::display_info).collect(),
    ));
    if let Some(x11) = app.x11.clone() {
        x11.listen();
        app.x11_check(&x11);
    }
    APP.set(Some(app));
    let versions = notcho_ffi::versions();
    // not localized: stderr, which the smoke test waits on
    eprintln!(
        "notcho launched: core {}, protocol {:?}, bridge ABI {}",
        versions.core, versions.protocol, versions.bridge_abi
    );
    glib::MainLoop::new(None, false).run();
    APP.take();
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

fn css(display: &gdk::Display) {
    let css = gtk::CssProvider::new();
    css.load_from_string("window { background: transparent; }");
    gtk::style_context_add_provider_for_display(
        display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// One monitor's window and what it draws in.
struct Island {
    window: gtk::Window,
    area: gtk::DrawingArea,
}

impl Island {
    fn xid(&self) -> Option<u32> {
        let surface = self.window.surface().and_downcast::<X11Surface>()?;
        // An X11 window id is 29 bits wide (the X protocol), whatever `c_ulong`'s width.
        Some(surface.xid() as u32)
    }
}

/// The island's window across the top of `gdk`, the strip's height: transparent, never taking
/// the keyboard, and taking the pointer only inside its input region. A layer surface on the
/// `Top` layer, so a full-screen window covers it; on X11, override-redirect over `monitor`'s
/// strip, so no window manager places, decorates or lists it.
fn island(gdk: &gdk::Monitor, monitor: &Monitor, x11: Option<Rc<X11>>) -> Island {
    let geometry = gdk.geometry();
    let window = gtk::Window::new();
    window.set_title(Some("notcho"));
    window.set_decorated(false);
    window.set_default_size(geometry.width(), geometry.height().min(STRIP_HEIGHT as i32));
    // shortcut: always the `Top` layer ("hide in full screen" on, its default); NOT-444 follows the setting with `Overlay`.
    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_namespace(Some("notcho"));
        window.set_monitor(Some(gdk));
        window.set_layer(gtk4_layer_shell::Layer::Top);
        window.set_keyboard_mode(KeyboardMode::None);
        for edge in [Edge::Top, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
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
    let area = gtk::DrawingArea::new();
    let id = monitor.id().clone();
    area.set_draw_func(move |_, cr, _, _| {
        if let Some(layers) = with_app(|app| app.panels.layers(&id)) {
            draw(cr, &layers);
        }
    });
    window.set_child(Some(&area));
    pointer(&window, monitor.id());
    window.present();
    Island { window, area }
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
    let motion = gtk::EventControllerMotion::new();
    let (enter, moved) = (at.clone(), at.clone());
    motion.connect_enter(move |_, x, y| {
        with_app(|app| app.pointer(|p| p.moved_on(enter(x, y))));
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
    click.connect_pressed(move |_, _, x, y| {
        with_app(|app| app.pointer(|p| p.pressed_on(at(x, y))));
    });
    window.add_controller(click);
}

/// Fills and strokes each layer's shape, back to front, in points: GTK scales to the output.
// shortcut: no shadow under the expanded panel yet; the renderer (NOT-445) adds it.
fn draw(cr: &cairo::Context, layers: &[Layer]) {
    for layer in layers {
        for segment in layer.look.shape.outline() {
            match segment {
                Segment::Move(p) => cr.move_to(p.x, p.y),
                Segment::Line(p) => cr.line_to(p.x, p.y),
                Segment::Cubic(a, b, c) => cr.curve_to(a.x, a.y, b.x, b.y, c.x, c.y),
                Segment::Close => cr.close_path(),
            }
        }
        let [r, g, b, a] = layer.look.background.components(layer.opacity);
        cr.set_source_rgba(r, g, b, a);
        let drawn = match &layer.look.border {
            Some(border) => cr.fill_preserve().and_then(|()| {
                let [r, g, b, a] = border.color.components(layer.opacity);
                cr.set_source_rgba(r, g, b, a);
                cr.set_line_width(border.width);
                cr.stroke()
            }),
            None => cr.fill(),
        };
        if let Err(e) = drawn {
            eprintln!("notcho: a notch wasn't drawn: {e}");
        }
    }
}

struct App {
    core: Arc<Core>,
    panels: Panels,
    full_screen: FullScreenWatch,
    /// In the same order as `islands`.
    monitors: Vec<Monitor>,
    islands: Vec<Island>,
    /// While GTK runs on X11.
    x11: Option<Rc<X11>>,
    /// A tick callback is stepping the notches.
    ticking: bool,
    /// The frame time of the last step, in µs.
    last: Option<i64>,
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
        if let Some(i) = self.monitors.iter().position(|m| *m.id() == frame.display) {
            self.input_region(i);
        }
        self.animate();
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
        if self.ticking {
            return;
        }
        self.ticking = true;
        self.last = None;
        self.islands[0].area.add_tick_callback(|_, clock| {
            let time = clock.frame_time();
            with_app(|app| app.tick(time)).unwrap_or(glib::ControlFlow::Break)
        });
    }

    fn tick(&mut self, time: i64) -> glib::ControlFlow {
        let dt = self.last.map_or(0.0, |last| (time - last) as f64 / 1e6);
        let moving = self.panels.step(dt);
        for island in &self.islands {
            island.area.queue_draw();
        }
        self.last = Some(time);
        self.ticking = moving;
        if moving {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    }

    /// The X server's events: another window activated (raise ours above it, check full screen)
    /// or the active one moved or resized (check full screen). Replies read while checking can
    /// queue more events, so it reads again until none is left.
    fn x11_events(&mut self) {
        let Some(x11) = self.x11.clone() else {
            return;
        };
        while iter::from_fn(|| x11.conn.poll_for_event().ok().flatten())
            .fold(false, |seen, event| seen | x11.relevant(&event))
        {
            self.x11_check(&x11);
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

/// The host ports, until NOT-444 gives them native ones: state frames go to GTK's main context,
/// logs and notices to stderr, and nothing else is drawn, copied, opened or asked.
struct Ports;

impl Presenter for Ports {
    /// On the core's thread, which must not wait: handed to the main context.
    fn apply_state(&self, frame: String) {
        glib::MainContext::default().invoke(move || {
            with_app(|app| app.state(&frame));
        });
    }
    fn render(&self, _frame: String) {}
    fn image(&self, _plugin: String, _src: String, _width: u32, _height: u32, _rgba: Vec<u8>) {}
    fn forget_images(&self, _plugin: String) {}
}

impl Clipboard for Ports {
    fn read_text(&self, _request_id: u64) {}
    fn write_text(&self, _text: String) {}
}

impl UrlOpener for Ports {
    fn open_url(&self, _url: String) {}
}

impl PermissionPrompter for Ports {
    fn prompt(&self, _request: PermissionPrompt) {}
    fn dismiss(&self, _request_id: u64) {}
}

impl Notifier for Ports {
    fn notify(&self, notice: Notice) {
        eprintln!("{:?}: {}", notice.severity, notice.message);
    }
}

impl SettingsObserver for Ports {
    fn settings_changed(&self, _settings: String) {}
}

impl PluginsObserver for Ports {
    fn plugins_changed(&self, _plugins: String) {}
}

impl LogPort for Ports {
    fn log(&self, level: LogLevel, plugin: Option<String>, message: String) {
        eprintln!(
            "{level:?} {}: {message}",
            plugin.as_deref().unwrap_or("notcho")
        );
    }
}
