//! The GTK shell (ADR 0026): starts the core through notcho-ffi and shows the island's window, a
//! transparent strip across the top of the first monitor that lets every click through: a layer
//! surface on the overlay layer where the compositor has layer-shell, else an undecorated window.
//! Then it runs GTK's main loop until the process is ended. Raw toolkit calls only (spec §3.3):
//! what it decides is in the library and notcho-hostkit. The ports only log for now; drawing, the
//! X11 fallback, the other displays and the native ports are NOT-443 to NOT-445.

use std::env;
use std::process;
use std::sync::Arc;

use gtk::prelude::*;
use gtk::{cairo, gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use notcho_ffi::{
    Clipboard, Core, CoreConfig, LogLevel, LogPort, Notice, Notifier, PermissionPrompt,
    PermissionPrompter, PluginsObserver, Presenter, SettingsObserver, UrlOpener,
};
use notcho_hostkit::displays::STRIP_HEIGHT;
use notcho_hostkit::geometry::Rect;

pub fn run() {
    gtk::init().unwrap_or_else(|e| fail(&e.to_string()));
    let monitor = gdk::Display::default()
        .and_then(|d| d.monitors().item(0))
        .and_downcast::<gdk::Monitor>()
        .unwrap_or_else(|| fail("no display connected"));
    let geometry = monitor.geometry();
    let bounds = Rect::new(
        geometry.x().into(),
        geometry.y().into(),
        geometry.width().into(),
        geometry.height().into(),
    );
    let connector = monitor.connector();
    let display = notcho_linux::display(connector.as_deref(), bounds, monitor.scale())
        .unwrap_or_else(|| fail("the display isn't one the core takes"));
    let data = notcho_linux::data_dir(env::var_os("XDG_DATA_HOME"), env::var_os("HOME"))
        .unwrap_or_else(|| fail("HOME isn't set"));
    let config = CoreConfig {
        data_dir: data.to_string_lossy().into_owned(),
        host_version: env!("CARGO_PKG_VERSION").to_owned(),
        display: serde_json::to_string(&display).expect("a display serializes"),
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
    island(&monitor, geometry.width());
    let versions = notcho_ffi::versions();
    // not localized: stderr, which the smoke test waits on
    eprintln!(
        "notcho launched: core {}, protocol {:?}, bridge ABI {}",
        versions.core, versions.protocol, versions.bridge_abi
    );
    glib::MainLoop::new(None, false).run();
    drop(core);
}

fn fail(message: &str) -> ! {
    // not localized: stderr, as the app quits
    eprintln!("notcho couldn't start: {message}");
    process::exit(1);
}

/// The island's window across the top of `monitor`, `width` wide and the strip's height:
/// transparent, never taking the keyboard, and with an empty input region, so clicks reach what
/// is underneath.
fn island(monitor: &gdk::Monitor, width: i32) {
    let window = gtk::Window::new();
    window.set_title(Some("notcho"));
    window.set_decorated(false);
    window.set_default_size(width, STRIP_HEIGHT as i32);
    let css = gtk::CssProvider::new();
    css.load_from_string("window { background: transparent; }");
    gtk::style_context_add_provider_for_display(
        &monitor.display(),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_namespace(Some("notcho"));
        window.set_monitor(Some(monitor));
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::None);
        for edge in [Edge::Top, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
    }
    window.connect_realize(|window| {
        if let Some(surface) = window.surface() {
            surface.set_input_region(Some(&cairo::Region::create()));
        }
    });
    window.present();
}

/// The host ports, until NOT-444 gives them native ones: logs and notices go to stderr, and
/// nothing is drawn, copied, opened or asked.
struct Ports;

impl Presenter for Ports {
    fn apply_state(&self, _frame: String) {}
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
