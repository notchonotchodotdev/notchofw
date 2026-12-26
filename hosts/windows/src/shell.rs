//! The Win32 shell (ADR 0025): starts the core through notcho-ffi and shows the island's window,
//! a topmost, click-through tool window across the top of the primary monitor, with no taskbar or
//! Alt-Tab entry, then runs the message loop until the process is ended. Raw system calls only
//! (spec §3.3): what it decides is in the library and notcho-hostkit. The ports only log for now;
//! drawing, the other displays and the native ports are NOT-433 to NOT-435.

use std::sync::Arc;
use std::{env, mem, process, ptr};

use notcho_ffi::{
    Clipboard, Core, CoreConfig, LogLevel, LogPort, Notice, Notifier, PermissionPrompt,
    PermissionPrompter, PluginsObserver, Presenter, SettingsObserver, UrlOpener,
};
use notcho_hostkit::displays::Monitor;
use notcho_hostkit::geometry::PixelRect;
use notcho_protocol::geometry::DisplayId;
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFOEXW, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW,
    SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

pub fn run() {
    // Before any window, so monitors and windows are in physical pixels (ADR 0025).
    // SAFETY: a constant context; a second call only fails.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let monitor = primary().unwrap_or_else(|| fail("no display connected"));
    let data = notcho_windows::data_dir(env::var_os("LOCALAPPDATA"))
        .unwrap_or_else(|| fail("LOCALAPPDATA isn't set"));
    let config = CoreConfig {
        data_dir: data.to_string_lossy().into_owned(),
        host_version: env!("CARGO_PKG_VERSION").to_owned(),
        display: serde_json::to_string(&monitor.display_info()).expect("a display serializes"),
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
    island(monitor.strip());
    let versions = notcho_ffi::versions();
    // not localized: stderr, which the smoke test waits on
    eprintln!(
        "notcho launched: core {}, protocol {:?}, bridge ABI {}",
        versions.core, versions.protocol, versions.bridge_abi
    );
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives each call.
    while unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(core);
}

fn fail(message: &str) -> ! {
    // not localized: stderr, as the app quits
    eprintln!("notcho couldn't start: {message}");
    process::exit(1);
}

/// The primary monitor: its bounds, work area and scale, named by its device (`\\.\DISPLAY1`).
fn primary() -> Option<Monitor> {
    let pixels = |r: RECT| PixelRect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
    let (mut dpi, mut dpi_y) = (0, 0);
    // SAFETY: `info` is a MONITORINFOEXW, as its cbSize says; the out-pointers outlive the calls.
    unsafe {
        let handle = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if GetMonitorInfoW(handle, (&raw mut info).cast()) == 0
            || GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) != 0
        {
            return None;
        }
    }
    let name = info.szDevice.split(|&c| c == 0).next().unwrap_or_default();
    Monitor::new(
        DisplayId::new(String::from_utf16_lossy(name)).ok()?,
        pixels(info.monitorInfo.rcMonitor),
        pixels(info.monitorInfo.rcWork),
        f64::from(dpi) / 96.0,
        false,
    )
}

/// The island's window over `strip`: topmost, never activated, ignoring the mouse, drawn later by
/// DirectComposition (no redirection bitmap), and a tool window, so not in the taskbar or Alt-Tab.
fn island(strip: PixelRect) {
    let name: Vec<u16> = "notcho".encode_utf16().chain([0]).collect();
    // SAFETY: `name` outlives both calls; DefWindowProcW is a valid window procedure.
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            fail("the island's window class wasn't registered");
        }
        let window = CreateWindowExW(
            WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_LAYERED
                | WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TRANSPARENT,
            name.as_ptr(),
            name.as_ptr(),
            WS_POPUP,
            strip.left,
            strip.top,
            strip.right - strip.left,
            strip.bottom - strip.top,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if window.is_null() {
            fail("the island's window wasn't created");
        }
        ShowWindow(window, SW_SHOWNOACTIVATE);
    }
}

/// The host ports, until NOT-434 gives them native ones: logs and notices go to stderr, and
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
