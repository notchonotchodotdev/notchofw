//! The Win32 shell (ADR 0025): starts the core through notcho-ffi and shows one island window per
//! monitor, a topmost tool window across its top with no taskbar or Alt-Tab entry, that lets the
//! mouse through except over the shape. Direct2D draws each notch into a DirectComposition
//! surface, stepped on the compositor clock while it moves. Raw system calls only (spec §3.3):
//! notcho-hostkit's `Panels` decides what each window draws, takes and sends, `FullScreenWatch`
//! when a monitor shows a full-screen app. The other ports only log; NOT-434 to NOT-436 do them.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Instant;
use std::{env, mem, process, ptr};

use notcho_ffi::{
    Clipboard, Core, CoreConfig, LogLevel, LogPort, Notice, Notifier, PermissionPrompt,
    PermissionPrompter, PluginsObserver, Presenter, SettingsObserver, UrlOpener,
};
use notcho_hostkit::displays::{FullScreenWatch, Monitor, Window};
use notcho_hostkit::geometry::{PixelPoint, PixelRect};
use notcho_hostkit::look::NotchColor;
use notcho_hostkit::mouse::MouseAction;
use notcho_hostkit::panels::{Layer, Panels};
use notcho_hostkit::shape::Segment;
use notcho_protocol::event::HostEvent;
use notcho_protocol::frame::StateFrame;
use notcho_protocol::geometry::DisplayId;
use windows::Win32::Foundation::{HMODULE, HWND as ComWindow, POINT as ComPoint};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory,
    ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, DCompositionWaitForCompositorClock, IDCompositionDesktopDevice,
    IDCompositionSurface, IDCompositionTarget, IDCompositionVisual2,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::INFINITE;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_SYSTEM_FOREGROUND, EnumWindows, GWL_EXSTYLE, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    MONITORINFOF_PRIMARY, MSG, OBJID_WINDOW, PM_REMOVE, PeekMessageW, PostMessageW,
    RI_MOUSE_LEFT_BUTTON_DOWN, RegisterClassW, SW_SHOWNOACTIVATE, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, WINEVENT_OUTOFCONTEXT, WM_APP, WM_INPUT, WM_QUIT, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP, WaitMessage,
};

/// A state frame posted from the core's thread; its `LPARAM` owns a boxed `String`.
const WM_STATE: u32 = WM_APP;

thread_local! {
    /// Everything the UI thread's window procedure and hooks reach.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn run() {
    // Before any window, so monitors and windows are in physical pixels (ADR 0025).
    // SAFETY: a constant context; a second call only fails.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let monitors = monitors();
    let primary = monitors
        .first()
        .unwrap_or_else(|| fail("no display connected"));
    let data = notcho_windows::data_dir(env::var_os("LOCALAPPDATA"))
        .unwrap_or_else(|| fail("LOCALAPPDATA isn't set"));
    let windows: Vec<HWND> = monitors.iter().map(|m| island(m.strip())).collect();
    let config = CoreConfig {
        data_dir: data.to_string_lossy().into_owned(),
        host_version: env!("CARGO_PKG_VERSION").to_owned(),
        display: serde_json::to_string(&primary.display_info()).expect("a display serializes"),
        languages: Vec::new(),
        held: false,
    };
    // The frames go to the first window's procedure, on this thread.
    let ports = Arc::new(Ports {
        window: windows[0] as usize,
    });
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
    let scene = Scene::new().unwrap_or_else(|e| fail(&format!("no Direct2D: {e}")));
    let surfaces = monitors
        .iter()
        .zip(&windows)
        .map(|(m, &w)| scene.surface(m, w))
        .collect::<windows::core::Result<_>>()
        .unwrap_or_else(|e| fail(&format!("no composition surface: {e}")));
    listen(windows[0]);
    let mut app = App {
        core,
        panels: Panels::new(monitors.clone()),
        full_screen: FullScreenWatch::default(),
        monitors,
        scene,
        surfaces,
        windows,
        dirty: false,
        last: None,
    };
    app.send(&HostEvent::DisplaysChanged(
        app.monitors.iter().map(Monitor::display_info).collect(),
    ));
    app.check_full_screen();
    APP.set(Some(app));
    let versions = notcho_ffi::versions();
    // not localized: stderr, which the smoke test waits on
    eprintln!(
        "notcho launched: core {}, protocol {:?}, bridge ABI {}",
        versions.core, versions.protocol, versions.bridge_abi
    );
    run_loop();
    APP.take();
}

fn fail(message: &str) -> ! {
    // not localized: stderr, as the app quits
    eprintln!("notcho couldn't start: {message}");
    process::exit(1);
}

/// Handles every message waiting, then steps and draws the notches: on each compositor frame
/// while one moves, else once the next message comes.
fn run_loop() {
    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg` outlives each call.
        while unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_QUIT {
                return;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if with_app(App::tick).unwrap_or(false) {
            // SAFETY: no handles; returns on the next compositor frame.
            unsafe { DCompositionWaitForCompositorClock(None, INFINITE) };
        } else {
            // SAFETY: no arguments.
            unsafe { WaitMessage() };
        }
    }
}

fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with_borrow_mut(|app| app.as_mut().map(f))
}

struct App {
    core: Arc<Core>,
    panels: Panels,
    full_screen: FullScreenWatch,
    monitors: Vec<Monitor>,
    scene: Scene,
    /// One per monitor, in the same order as `windows` and `monitors`.
    surfaces: Vec<Surface>,
    windows: Vec<HWND>,
    /// A frame came since the last drawing.
    dirty: bool,
    /// When the last step ran, while a notch moves.
    last: Option<Instant>,
}

impl App {
    fn send(&self, event: &HostEvent) {
        let json = serde_json::to_string(event).expect("a host event serializes");
        if let Err(e) = self.core.send(json) {
            eprintln!("notcho: an event wasn't sent: {e}");
        }
    }

    fn state(&mut self, json: &str) {
        match serde_json::from_str::<StateFrame>(json) {
            Ok(frame) => {
                let actions = self.panels.apply_state(&frame);
                self.act(actions);
                self.dirty = true;
            }
            Err(e) => eprintln!("notcho: a state frame didn't parse: {e}"),
        }
    }

    fn pointer(&mut self, at: PixelPoint, pressed: bool) {
        let actions = if pressed {
            self.panels.pressed(at)
        } else {
            self.panels.moved(at)
        };
        self.act(actions);
    }

    fn act(&self, actions: Vec<MouseAction>) {
        for action in actions {
            match action {
                MouseAction::TakesMouse { display, takes } => {
                    if let Some(i) = self.monitors.iter().position(|m| *m.id() == display) {
                        click_through(self.windows[i], !takes);
                    }
                }
                MouseAction::Send(event) => self.send(&HostEvent::Pointer(event)),
            }
        }
    }

    /// Steps the springs by the time since the last step and draws; whether a notch still moves.
    fn tick(&mut self) -> bool {
        if !self.dirty && self.last.is_none() {
            return false;
        }
        let now = Instant::now();
        let dt = self.last.map_or(0.0, |last| (now - last).as_secs_f64());
        let moving = self.panels.step(dt);
        for (surface, monitor) in self.surfaces.iter().zip(&self.monitors) {
            let layers = self.panels.layers(monitor.id());
            if let Err(e) = self.scene.draw(surface, &layers) {
                eprintln!("notcho: a notch wasn't drawn: {e}");
            }
        }
        if let Err(e) = unsafe { self.scene.device.Commit() } {
            eprintln!("notcho: the notches weren't committed: {e}");
        }
        self.dirty = false;
        self.last = moving.then_some(now);
        moving
    }

    fn check_full_screen(&mut self) {
        let mut windows: Vec<Window> = Vec::new();
        // SAFETY: `windows` outlives the enumeration, which calls `collect_window` synchronously.
        unsafe { EnumWindows(Some(collect_window), (&raw mut windows) as LPARAM) };
        let events = self
            .full_screen
            .changed(&windows, &self.monitors, process::id());
        for event in events {
            self.send(&HostEvent::System(event));
        }
    }
}

/// Every connected monitor, the primary first: its bounds, work area and scale, named by its
/// device (`\\.\DISPLAY1`).
fn monitors() -> Vec<Monitor> {
    let mut found: Vec<(bool, Monitor)> = Vec::new();
    // SAFETY: `found` outlives the enumeration, which calls `collect_monitor` synchronously.
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(collect_monitor),
            (&raw mut found) as LPARAM,
        )
    };
    found.sort_by_key(|(primary, _)| !primary);
    found.into_iter().map(|(_, m)| m).collect()
}

unsafe extern "system" fn collect_monitor(
    handle: HMONITOR,
    _dc: HDC,
    _clip: *mut RECT,
    found: LPARAM,
) -> i32 {
    let pixels = |r: RECT| PixelRect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
    let (mut dpi, mut dpi_y) = (0, 0);
    // SAFETY: `info` is a MONITORINFOEXW, as its cbSize says; the out-pointers outlive the calls;
    // `found` is the vector `monitors` passed.
    unsafe {
        if GetMonitorInfoW(handle, (&raw mut info).cast()) == 0
            || GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) != 0
        {
            return 1;
        }
        let name = info.szDevice.split(|&c| c == 0).next().unwrap_or_default();
        let monitor = DisplayId::new(String::from_utf16_lossy(name))
            .ok()
            .and_then(|id| {
                Monitor::new(
                    id,
                    pixels(info.monitorInfo.rcMonitor),
                    pixels(info.monitorInfo.rcWork),
                    f64::from(dpi) / 96.0,
                    false,
                )
            });
        if let Some(monitor) = monitor {
            let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
            (*(found as *mut Vec<(bool, Monitor)>)).push((primary, monitor));
        }
    }
    1
}

/// A visible, not minimized, not cloaked top-level window, for the full-screen rule.
unsafe extern "system" fn collect_window(window: HWND, windows: LPARAM) -> i32 {
    // SAFETY: `window` is a live top-level window for the callback's length; the out-pointers
    // outlive the calls; `windows` is the vector `check_full_screen` passed.
    unsafe {
        let mut cloaked = 0u32;
        let mut frame = RECT::default();
        let visible = IsWindowVisible(window) != 0
            && IsIconic(window) == 0
            && DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                mem::size_of::<u32>() as u32,
            ) == 0
            && cloaked == 0;
        // The frame without its invisible resize borders, so a maximized window doesn't cover.
        if !visible
            || DwmGetWindowAttribute(
                window,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut frame).cast(),
                mem::size_of::<RECT>() as u32,
            ) != 0
        {
            return 1;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        let mut class = [0u16; 64];
        let len = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        (*(windows as *mut Vec<Window>)).push(Window {
            owner_pid: pid,
            bounds: PixelRect {
                left: frame.left,
                top: frame.top,
                right: frame.right,
                bottom: frame.bottom,
            },
            is_desktop: notcho_windows::is_desktop(&String::from_utf16_lossy(&class[..len])),
        });
    }
    1
}

/// The island's window over `strip`: topmost, never activated, letting the mouse through until
/// the pointer is on the shape, drawn by DirectComposition (no redirection bitmap), and a tool
/// window, so not in the taskbar or Alt-Tab.
fn island(strip: PixelRect) -> HWND {
    let name: Vec<u16> = "notcho".encode_utf16().chain([0]).collect();
    // SAFETY: `name` outlives the calls; `procedure` is a valid window procedure.
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        // A second monitor's window finds the class already registered.
        RegisterClassW(&class);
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
        window
    }
}

/// Sets or clears `WS_EX_TRANSPARENT`: the window lets the mouse through, or takes it.
fn click_through(window: HWND, through: bool) {
    let flag = WS_EX_TRANSPARENT as isize;
    // SAFETY: `window` is one of the island's windows, alive until the process ends.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let style = if through { style | flag } else { style & !flag };
        SetWindowLongPtrW(window, GWL_EXSTYLE, style);
    }
}

/// The pointer everywhere, through Raw Input even while another app has the foreground (ADR
/// 0025), and the foreground window, for the full-screen rule (ADR 0003).
fn listen(window: HWND) {
    let mouse = RAWINPUTDEVICE {
        // The generic desktop page's mouse (HID usage tables).
        usUsagePage: 0x01,
        usUsage: 0x02,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: window,
    };
    // SAFETY: one device, of its own size; `foreground` is a valid hook procedure.
    unsafe {
        if RegisterRawInputDevices(&mouse, 1, mem::size_of::<RAWINPUTDEVICE>() as u32) == 0 {
            fail("the pointer can't be followed");
        }
        for event in [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_LOCATIONCHANGE] {
            SetWinEventHook(
                event,
                event,
                ptr::null_mut(),
                Some(foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
        }
    }
}

unsafe extern "system" fn foreground(
    _hook: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // Every object's moves come here: only the foreground window's own count.
    // SAFETY: no arguments.
    let moved_other = event == EVENT_OBJECT_LOCATIONCHANGE
        && (object != OBJID_WINDOW || window != unsafe { GetForegroundWindow() });
    if !moved_other {
        with_app(App::check_full_screen);
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_STATE => {
            // SAFETY: `Ports::apply_state` boxed it and gave it up.
            let frame = unsafe { Box::from_raw(lparam as *mut String) };
            with_app(|app| app.state(&frame));
            0
        }
        WM_INPUT => {
            let pressed = left_pressed(lparam as HRAWINPUT);
            let mut at = POINT::default();
            // SAFETY: `at` outlives the call.
            if unsafe { GetCursorPos(&mut at) } != 0 {
                with_app(|app| app.pointer(PixelPoint { x: at.x, y: at.y }, pressed));
            }
            // SAFETY: the system frees the input here.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        // SAFETY: the arguments as the system passed them.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Whether this mouse input is the left button going down.
fn left_pressed(input: HRAWINPUT) -> bool {
    let mut raw = RAWINPUT::default();
    let mut size = mem::size_of::<RAWINPUT>() as u32;
    // SAFETY: `raw` holds `size` bytes; the union is read as the mouse only for mouse input.
    unsafe {
        let read = GetRawInputData(
            input,
            RID_INPUT,
            (&raw mut raw).cast(),
            &mut size,
            mem::size_of::<RAWINPUTHEADER>() as u32,
        );
        read != u32::MAX
            && raw.header.dwType == RIM_TYPEMOUSE
            && u32::from(raw.data.mouse.Anonymous.Anonymous.usButtonFlags)
                & RI_MOUSE_LEFT_BUTTON_DOWN
                != 0
    }
}

/// Direct2D on a hardware Direct3D device, drawing into DirectComposition surfaces.
struct Scene {
    factory: ID2D1Factory1,
    device: IDCompositionDesktopDevice,
}

/// A window's composition surface, the size of its strip, and what keeps it on screen.
struct Surface {
    surface: IDCompositionSurface,
    scale: f64,
    width: u32,
    height: u32,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual2,
}

impl Scene {
    fn new() -> windows::core::Result<Self> {
        let mut d3d = None;
        // SAFETY: COM calls on this thread; the out-pointer outlives the call.
        unsafe {
            let device = |driver, d3d: &mut Option<_>| {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(d3d),
                    None,
                    None,
                )
            };
            // The software rasterizer where there is no GPU, as on a CI runner.
            device(D3D_DRIVER_TYPE_HARDWARE, &mut d3d)
                .or_else(|_| device(D3D_DRIVER_TYPE_WARP, &mut d3d))?;
            let dxgi: IDXGIDevice = d3d.expect("a device on success").cast()?;
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi)?;
            let device = DCompositionCreateDevice2(&d2d)?;
            Ok(Self { factory, device })
        }
    }

    fn surface(&self, monitor: &Monitor, window: HWND) -> windows::core::Result<Surface> {
        let strip = monitor.strip();
        let (width, height) = (
            (strip.right - strip.left) as u32,
            (strip.bottom - strip.top) as u32,
        );
        // SAFETY: COM calls on this thread; `window` is alive until the process ends.
        unsafe {
            let target = self.device.CreateTargetForHwnd(ComWindow(window), true)?;
            let visual = self.device.CreateVisual()?;
            let surface = self.device.CreateSurface(
                width,
                height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?;
            visual.SetContent(&surface)?;
            target.SetRoot(&visual)?;
            Ok(Surface {
                surface,
                scale: monitor.display_info().scale(),
                width,
                height,
                _target: target,
                _visual: visual,
            })
        }
    }

    /// Clears the surface and fills and strokes each layer's shape, back to front, in points at
    /// the monitor's scale.
    fn draw(&self, s: &Surface, layers: &[Layer]) -> windows::core::Result<()> {
        let mut offset = ComPoint::default();
        // SAFETY: COM calls on this thread, between the surface's BeginDraw and EndDraw.
        unsafe {
            let dc: ID2D1DeviceContext = s.surface.BeginDraw(None, &mut offset)?;
            let (x, y) = (offset.x as f32, offset.y as f32);
            // Only inside the update rect: the surface may share its texture.
            let clip = D2D_RECT_F {
                left: x,
                top: y,
                right: x + s.width as f32,
                bottom: y + s.height as f32,
            };
            dc.SetTransform(&Matrix3x2::identity());
            dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            dc.Clear(None);
            let scale = s.scale as f32;
            dc.SetTransform(&(Matrix3x2::scale(scale, scale) * Matrix3x2::translation(x, y)));
            for layer in layers {
                self.fill(&dc, layer)?;
            }
            dc.PopAxisAlignedClip();
            s.surface.EndDraw()
        }
    }

    // shortcut: no shadow under the expanded panel yet; the renderer (NOT-436) adds it.
    fn fill(&self, dc: &ID2D1DeviceContext, layer: &Layer) -> windows::core::Result<()> {
        let point = |p: notcho_hostkit::geometry::Point| Vector2 {
            x: p.x as f32,
            y: p.y as f32,
        };
        // SAFETY: COM calls on this thread, inside the surface's BeginDraw.
        unsafe {
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            for segment in layer.look.shape.outline() {
                match segment {
                    Segment::Move(p) => sink.BeginFigure(point(p), D2D1_FIGURE_BEGIN_FILLED),
                    Segment::Line(p) => sink.AddLine(point(p)),
                    Segment::Cubic(a, b, c) => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: point(a),
                        point2: point(b),
                        point3: point(c),
                    }),
                    Segment::Close => sink.EndFigure(D2D1_FIGURE_END_CLOSED),
                }
            }
            sink.Close()?;
            let fill =
                dc.CreateSolidColorBrush(&color(&layer.look.background, layer.opacity), None)?;
            dc.FillGeometry(&path, &fill, None);
            if let Some(border) = &layer.look.border {
                let stroke =
                    dc.CreateSolidColorBrush(&color(&border.color, layer.opacity), None)?;
                dc.DrawGeometry(&path, &stroke, border.width as f32, None);
            }
        }
        Ok(())
    }
}

fn color(c: &NotchColor, opacity: f64) -> D2D1_COLOR_F {
    // shortcut: a semantic colour draws black until the renderer (NOT-436) maps them to system colours.
    let [r, g, b, a] = match *c {
        NotchColor::Rgba {
            red,
            green,
            blue,
            alpha,
        } => [red, green, blue, alpha],
        NotchColor::Named(_) => [0.0, 0.0, 0.0, 1.0],
    };
    D2D1_COLOR_F {
        r: r as f32,
        g: g as f32,
        b: b as f32,
        a: (a * opacity) as f32,
    }
}

/// The host ports, until NOT-434 gives them native ones: state frames go to the UI thread, logs
/// and notices to stderr, and nothing else is drawn, copied, opened or asked.
struct Ports {
    /// The window whose procedure takes the frames, as an address: a handle is not `Send`.
    window: usize,
}

impl Presenter for Ports {
    /// On the core's thread, which must not wait: posted to the UI thread, which owns the box.
    fn apply_state(&self, frame: String) {
        let frame = Box::into_raw(Box::new(frame));
        // SAFETY: on failure nothing took the box, so it is freed here.
        unsafe {
            if PostMessageW(self.window as HWND, WM_STATE, 0, frame as LPARAM) == 0 {
                drop(Box::from_raw(frame));
            }
        }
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
