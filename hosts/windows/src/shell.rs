//! The Win32 shell (ADR 0025): starts the core through notcho-ffi and shows one island window per
//! monitor, a topmost tool window across its top with no taskbar or Alt-Tab entry, that lets the
//! mouse through except over the shape. Direct2D draws each notch into a DirectComposition
//! surface, stepped on the compositor clock while it moves. The system's messages (sleep and wake,
//! lock and unlock, the clock, the monitors, the appearance, the hotkey) come to the windows.
//! Raw system calls only (spec §3.3): notcho-hostkit's `Panels` decides what each window draws,
//! takes and sends, `FullScreenWatch` when a monitor shows a full-screen app and `DisplaysWatch`
//! when the displays changed; the crate's library what each message means (`change`), the
//! appearance and the hotkey. The ports' calls arrive here from `ports`. The plugins' trees are
//! kept by notcho-hostkit's `Trees` and their images by its `ImageStore`, arranged and painted by
//! its `Arranger` and `Painter`, drawn by the crate's `direct2d` and told to Narrator through
//! AccessKit (`access`), with an alert's text as `Alerts` says. The expanded slot's lists scroll
//! with the wheel (`Scrolls`), its text fields edit with the caret, the selection and the IME's
//! composition (`Controls` and `text_edit`), and the page dots under the open panel
//! (`PageDots`) name their page. The app shell (spec §15.6) is the notification-area icon's menu, the
//! Settings window and the files the user opens, in `dialogs`, decided by notcho-hostkit's
//! `MenuItem`, `SettingsPane` and `packages`, and applied settings by its `SettingsApplier`. A
//! standalone app (spec §15.8) is the same executable beside a `notcho-app.json`, which
//! notcho-hostkit's `AppMode` reads; every app takes part in the hosting handoff through
//! notcho-ffi's `Handoff`, drawing only while it hosts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{self, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use std::{env, fs, mem, process, ptr, slice};

use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use accesskit_windows::{Adapter, QueuedEvents};
use notcho_ffi::{
    Core, CoreConfig, CoreError, DeveloperListener, Handoff, HandoffApp, LogFile, LogLevel,
};
use notcho_hostkit::alerts::Alerts;
use notcho_hostkit::app_menu::{CoreCommand, MenuItem};
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::arrange::{Arranged, Arranger, Size, SlotBoxes};
use notcho_hostkit::developer_settings::DeveloperConnection;
use notcho_hostkit::displays::{DisplaysWatch, FullScreenWatch, Monitor, Window, monitor_at};
use notcho_hostkit::geometry::{PixelPoint, PixelRect, Point, Rect};
use notcho_hostkit::host_text::{HostText, Message};
use notcho_hostkit::images::{ImageStore, premultiplied_bgra};
use notcho_hostkit::interact::{AUTO_SCROLL, Controls, InputAction, Path, caret_blink};
use notcho_hostkit::keyboard::{KeyAction, Keyboard};
use notcho_hostkit::login::{LoginItem, switch};
use notcho_hostkit::look::{NotchColor, NotchLook};
use notcho_hostkit::mouse::MouseAction;
use notcho_hostkit::notices::NoticeText;
use notcho_hostkit::onboarding::{Onboarding, Step};
use notcho_hostkit::packages::{is_package, not_a_package, not_installed};
use notcho_hostkit::page_dots::PageDots;
use notcho_hostkit::paint::Painter;
use notcho_hostkit::panels::{Layer, Panels};
use notcho_hostkit::plugin_settings::{InstalledPlugin, PaneAction, Row, RowKind, SettingsPane};
use notcho_hostkit::prompts::{PermissionPrompts, PermissionSheet, PromptAction};
use notcho_hostkit::render::RenderNode;
use notcho_hostkit::scroll::{Scrolls, WHEEL_STEP};
use notcho_hostkit::settings::{HostSettings, SettingChange, SettingsApplier};
use notcho_hostkit::shape::Segment;
use notcho_hostkit::store_settings::Store;
use notcho_hostkit::text_edit::Edit;
use notcho_hostkit::trees::Trees;
use notcho_protocol::event::{Appearance, HostEvent, KeyEvent, Modifiers, RequestId};
use notcho_protocol::frame::{StateFrame, VisiblePlugins};
use notcho_protocol::geometry::DisplayId;
use notcho_protocol::tree::Slot;
use notcho_protocol::wire;
use notcho_windows::access::{self, Island};
use notcho_windows::direct2d::{self, Canvas, Measurer};
use notcho_windows::format::Icu;
use notcho_windows::keys::{Clip, Typed, clipboard_key, edit_key, give_back, key_down, took_from};
use notcho_windows::{
    Change, Hotkey, appearance, change, dark, hotkey_problem, multi_string, opened_files,
    raises_over_full_screen,
};
use windows::Win32::Foundation::{HMODULE, HWND as ComWindow, POINT as ComPoint};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Bitmap,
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
use windows_sys::Win32::Globalization::{
    GetUserDefaultLocaleName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW, ScreenToClient,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
};
use windows_sys::Win32::System::Threading::INFINITE;
use windows_sys::Win32::UI::Accessibility::{
    HCF_HIGHCONTRASTON, HIGHCONTRASTW, HWINEVENTHOOK, SetWinEventHook,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::Ime::{
    CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_RESULTSTR, IME_COMPOSITION_STRING,
    ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext,
    ImmSetCompositionWindow, NI_COMPOSITIONSTR,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_DBLCLKS, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
    EnumWindows, GWL_EXSTYLE, GetCaretBlinkTime, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowThreadProcessId, HWND_TOPMOST, IDCANCEL, IDOK, IsDialogMessageW,
    IsIconic, IsWindow, IsWindowVisible, KillTimer, MF_GRAYED, MF_STRING, MONITORINFOF_PRIMARY,
    MSG, OBJID_WINDOW, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage,
    RI_MOUSE_LEFT_BUTTON_DOWN, RegisterClassW, RegisterWindowMessageW, SPI_GETCARETTIMEOUT,
    SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenuEx, TranslateMessage,
    WA_INACTIVE, WINEVENT_OUTOFCONTEXT, WM_ACTIVATE, WM_CHAR, WM_CONTEXTMENU, WM_COPYDATA,
    WM_GETOBJECT, WM_HOTKEY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_INPUT, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NULL, WM_QUIT, WM_SETFOCUS, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WaitMessage,
};

use windows_sys::Win32::UI::Shell::NIN_SELECT;

use crate::dialogs::{self, SettingsWindow};
use crate::ports::{
    self, Call, NIN_KEYSELECT, Ports, PromptWindow, RunKey, Tray, WM_PORT, WM_TRAY,
};
use notcho_hostkit::render::Identity;

// The library decides on Win32's values by number: they are the system's.
const _: () = {
    use notcho_windows::win32 as lib;
    use windows_sys::Win32::Foundation as f;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse as kb;
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    assert!(WM_TRAY != WM_ACCESS);
    assert!(lib::WM_SETTINGCHANGE == wm::WM_SETTINGCHANGE);
    assert!(lib::WM_TIMECHANGE == wm::WM_TIMECHANGE);
    assert!(lib::WM_DISPLAYCHANGE == wm::WM_DISPLAYCHANGE);
    assert!(lib::WM_POWERBROADCAST == wm::WM_POWERBROADCAST);
    assert!(lib::WM_WTSSESSION_CHANGE == wm::WM_WTSSESSION_CHANGE);
    assert!(lib::WM_DPICHANGED == wm::WM_DPICHANGED);
    assert!(lib::PBT_APMSUSPEND == wm::PBT_APMSUSPEND);
    assert!(lib::PBT_APMRESUMEAUTOMATIC == wm::PBT_APMRESUMEAUTOMATIC);
    assert!(lib::WTS_SESSION_LOCK == wm::WTS_SESSION_LOCK);
    assert!(lib::WTS_SESSION_UNLOCK == wm::WTS_SESSION_UNLOCK);
    assert!(lib::SPI_SETWORKAREA == wm::SPI_SETWORKAREA);
    assert!(lib::SPI_SETHIGHCONTRAST == wm::SPI_SETHIGHCONTRAST);
    assert!(lib::SPI_SETCLIENTAREAANIMATION == wm::SPI_SETCLIENTAREAANIMATION);
    assert!(lib::MOD_ALT == kb::MOD_ALT);
    assert!(lib::MOD_CONTROL == kb::MOD_CONTROL);
    assert!(lib::MOD_SHIFT == kb::MOD_SHIFT);
    assert!(lib::MOD_WIN == kb::MOD_WIN);
    assert!(lib::MOD_NOREPEAT == kb::MOD_NOREPEAT);
    assert!(lib::VK_F1 == kb::VK_F1 as u32);
    assert!(lib::VK_SHIFT == kb::VK_SHIFT as usize);
    assert!(lib::VK_CONTROL == kb::VK_CONTROL as usize);
    assert!(lib::VK_MENU == kb::VK_MENU as usize);
    assert!(lib::ERROR_HOTKEY_ALREADY_REGISTERED == f::ERROR_HOTKEY_ALREADY_REGISTERED);
    use notcho_windows::keys::vk;
    assert!(vk::VK_TAB == kb::VK_TAB as u32);
    assert!(vk::VK_RETURN == kb::VK_RETURN as u32);
    assert!(vk::VK_ESCAPE == kb::VK_ESCAPE as u32);
    assert!(vk::VK_LEFT == kb::VK_LEFT as u32);
    assert!(vk::VK_RIGHT == kb::VK_RIGHT as u32);
    assert!(vk::VK_F1 == kb::VK_F1 as u32);
    assert!(vk::VK_F24 == kb::VK_F24 as u32);
    assert!(vk::VK_BACK == kb::VK_BACK as u32);
    assert!(vk::VK_HOME == kb::VK_HOME as u32);
    assert!(vk::VK_END == kb::VK_END as u32);
    assert!(vk::VK_DELETE == kb::VK_DELETE as u32);
    assert!(vk::VK_A == kb::VK_A as u32);
    assert!(vk::VK_C == kb::VK_C as u32);
    assert!(vk::VK_V == kb::VK_V as u32);
    assert!(vk::VK_X == kb::VK_X as u32);
    assert!(vk::VK_INSERT == kb::VK_INSERT as u32);
};

/// Narrator's action requests, posted from UI Automation's threads to the window they are for.
const WM_ACCESS: u32 = WM_PORT + 1;
/// `WinUser.h`'s, which `windows-sys` puts in its `Win32_UI_Controls` feature.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// The first of the timers a slider's throttle sets on the first window; `TICK` is below.
const THROTTLES: usize = 2;

/// The first window's timer for a `DateText`'s next tick.
const TICK: usize = 1;

thread_local! {
    /// Everything the UI thread's window procedure and hooks reach.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn run() {
    // notcho, or a standalone app around one plugin, as the config beside the executable says.
    let exe = env::current_exe().unwrap_or_else(|_| fail("the app's folder isn't known"));
    let folder = exe
        .parent()
        .map(path::Path::to_path_buf)
        .unwrap_or_else(|| fail("the app's folder isn't known"));
    let mode = AppMode::beside(&folder).unwrap_or_else(|e| fail(&e.to_string()));

    // The files opened (a `.notchoplugin` double-clicked) go to the app if it is running already.
    let opened = opened_files(env::args_os().skip(1));
    // A second launch hands its files to the first, by the island windows' class: the app's id.
    if !dialogs::first_launch(mode.id()) {
        return dialogs::hand_to_running(mode.id(), &opened);
    }
    // Before any window, so monitors and windows are in physical pixels (ADR 0025).
    // SAFETY: a constant context; a second call only fails.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // For `ShellExecuteW`, which may reach shell extensions through COM.
    // SAFETY: once, on this thread, before any COM call.
    unsafe {
        CoInitializeEx(
            ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    let monitors = monitors();
    let primary = monitors
        .first()
        .unwrap_or_else(|| fail("no display connected"));
    let data = notcho_windows::data_dir(env::var_os("LOCALAPPDATA"), mode.id())
        .unwrap_or_else(|| fail("LOCALAPPDATA isn't set"));
    let windows: Vec<HWND> = monitors
        .iter()
        .map(|m| island(m.strip(), mode.id()))
        .collect();
    let languages = preferred_languages();
    let text = HostText::new(&languages);
    let config = CoreConfig {
        data_dir: data.to_string_lossy().into_owned(),
        // The executable is the runtime, so its version is too, whatever the app's own (§15.8).
        host_version: env!("CARGO_PKG_VERSION").to_owned(),
        display: serde_json::to_string(&primary.display_info()).expect("a display serializes"),
        languages,
        // Every app draws once it hosts (spec §15.8): one notch, whichever notcho apps run.
        held: true,
    };
    let logs = data.join("Logs");
    let log = LogFile::new(logs.to_string_lossy().into_owned());
    // The port calls go to the first window's procedure, on this thread.
    let ports = Arc::new(Ports {
        window: windows[0] as usize,
        log: log.clone(),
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
    let scene = Scene::new().unwrap_or_else(|e| fail(&format!("no Direct2D: {e}")));
    let surfaces = monitors
        .iter()
        .zip(&windows)
        .map(|(m, &w)| scene.surface(m, w))
        .collect::<windows::core::Result<_>>()
        .unwrap_or_else(|e| fail(&format!("no composition surface: {e}")));
    listen(windows[0]);
    let adapters = windows.iter().map(|&w| adapter(w)).collect();
    let mut app = App {
        core,
        panels: Panels::new(monitors.clone()),
        full_screen: FullScreenWatch::default(),
        displays: DisplaysWatch::default(),
        appearance: None,
        settings: SettingsApplier::default(),
        hides_in_full_screen: HostSettings::default().hides_in_full_screen,
        text,
        pane: SettingsPane::default(),
        settings_window: None,
        rows: Vec::new(),
        generation: 0,
        ask_uninstall: None,
        // SAFETY: a NUL-terminated name.
        taskbar_created: unsafe { RegisterWindowMessageW(ports::wide("TaskbarCreated").as_ptr()) },
        monitors,
        scene,
        surfaces,
        tray: Tray::new(windows[0], mode.name(), &folder),
        accessible: vec![None; windows.len()],
        windows,
        adapters,
        trees: Trees::default(),
        images: ImageStore::default(),
        formatter: Icu::new(""),
        shown: HashMap::new(),
        dirty: false,
        last: None,
        prompts: PermissionPrompts::default(),
        prompt: None,
        keyboard: Keyboard::default(),
        typed: Typed::default(),
        caret_moved: Instant::now(),
        took_from: None,
        controls: HashMap::new(),
        expanded: HashMap::new(),
        scrolls: HashMap::new(),
        dots: HashMap::new(),
        carets: HashMap::new(),
        alerts: Alerts::default(),
        announcement: None,
        throttles: HashMap::new(),
        next_throttle: THROTTLES,
        menu: None,
        raise: Vec::new(),
        bundled: mode.bundled_plugin(&folder),
        onboarding: Onboarding::default(),
        welcome: false,
        login: RunKey::new(mode.id(), &exe),
        mode,
        handoff,
        log,
    };
    app.pane.set_developer(Box::new(developer), &app.mode);
    if let Some(displays) = app.displays.changed(&app.monitors) {
        app.send(&HostEvent::DisplaysChanged(displays));
    }
    app.check_full_screen();
    app.check_appearance();
    app.open_packages(opened);
    // notcho offers Focus once the user is onboarded (`settings`): its prompt follows the onboarding.
    if !app.mode.onboards() {
        app.offer_bundled();
    }
    APP.set(Some(app));
    let versions = notcho_ffi::versions();
    // not localized: stderr, which the smoke test waits on
    eprintln!(
        "notcho launched: core {}, protocol {:?}, bridge ABI {}",
        versions.core, versions.protocol, versions.bridge_abi
    );
    run_loop();
    // Hands the plugin back, or stops hosting, so the others elect at once.
    if let Some(handoff) = with_app(|app| app.handoff.take()).flatten() {
        handoff.stop();
    }
    with_app(|app| {
        // Deletes `developer.json`, so `notcho dev --app` doesn't find a stale port.
        if let Some(developer) = app.pane.developer() {
            developer.quit();
        }
        app.log.flush();
    });
    APP.take();
}

/// Settings → Developer's port (spec §13.4): notcho-ffi's listener, writing `developer.json` in
/// the data folder while the connection is on, its sessions posted through `events`, and the log
/// file, selected in File Explorer.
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
            // Posted: the app is busy with the setting that started it.
            Err(e) => ports::post(
                self.events.window as HWND,
                Call::DeveloperFailed(e.to_string()),
            ),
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
        use std::os::windows::process::CommandExt;
        let file = self.logs.join("notcho.log");
        // While there is no log file yet, its folder opens.
        let shown = if file.exists() {
            process::Command::new("explorer")
                .raw_arg(format!("/select,\"{}\"", file.display()))
                .spawn()
        } else {
            fs::create_dir_all(&self.logs)
                .and_then(|()| process::Command::new("explorer").arg(&self.logs).spawn())
        };
        if let Err(e) = shown {
            // not localized: stderr
            eprintln!("notcho: the logs weren't shown: {e}");
        }
    }
}

/// Elects among the notcho apps running (spec §15.8, ADR 0030): a standalone app hands its plugin
/// to the host and notcho joins it, and each draws once it hosts. The shared folder is in the
/// user's profile. A handoff that can't start hosts alone (the core decides), and is logged.
fn start_handoff(
    core: &Arc<Core>,
    mode: &AppMode,
    folder: &path::Path,
    ports: Arc<Ports>,
) -> Option<Arc<Handoff>> {
    let app = HandoffApp {
        name: mode.name().to_owned(),
        bundle_id: mode.id().to_owned(),
        home: env::var("USERPROFILE").ok().filter(|home| !home.is_empty()),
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
            // Tab, Enter and Esc move through and answer the permission prompt, and Tab and Space
            // through Settings.
            let dialogs = with_app(|app| {
                let prompt = app.prompt.as_ref().map(|p| p.window);
                [prompt, app.settings_window.as_ref().map(|s| s.window)]
            });
            // SAFETY: each window is alive while the app holds it.
            if dialogs
                .into_iter()
                .flatten()
                .flatten()
                .any(|window| unsafe { IsDialogMessageW(window, &msg) } != 0)
            {
                continue;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let (moving, events) = with_app(App::tick).unwrap_or_default();
        // Outside the app: Narrator may ask for the tree again as they are raised.
        for events in events {
            events.raise();
        }
        if moving {
            // SAFETY: no handles; returns on the next compositor frame.
            unsafe { DCompositionWaitForCompositorClock(None, INFINITE) };
        } else {
            // SAFETY: no arguments.
            unsafe { WaitMessage() };
        }
    }
}

/// None before the app starts, and for a message sent while it is busy, such as a window's
/// `WM_DPICHANGED` as a re-layout moves it: that re-layout reads every monitor anyway.
fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f))
}

struct App {
    core: Arc<Core>,
    panels: Panels,
    full_screen: FullScreenWatch,
    displays: DisplaysWatch,
    /// The appearance last sent.
    appearance: Option<Appearance>,
    /// Which settings the host applies changed (the hotkey, hide in full screen).
    settings: SettingsApplier,
    hides_in_full_screen: bool,
    /// The app shell's text, in the user's language.
    text: HostText,
    /// Settings' rows, and the plugins the icon's menu lists.
    pane: SettingsPane,
    settings_window: Option<SettingsWindow>,
    /// The rows the Settings window shows, and their generation, which a press carries: one from
    /// rows made again since is ignored.
    rows: Vec<Row>,
    generation: u64,
    /// The uninstall question to ask once the app is free: its message box runs a modal loop.
    ask_uninstall: Option<String>,
    /// Explorer's message that it restarted, which drops the icon.
    taskbar_created: u32,
    monitors: Vec<Monitor>,
    scene: Scene,
    /// One per monitor, in the same order as `windows` and `monitors`.
    surfaces: Vec<Surface>,
    windows: Vec<HWND>,
    /// A frame came since the last drawing.
    dirty: bool,
    /// When the last step ran, while a notch moves.
    last: Option<Instant>,
    prompts: PermissionPrompts,
    /// The permission prompt shown, if any.
    prompt: Option<PromptWindow>,
    tray: Tray,
    /// One per window: what Narrator reads of it, and the tree it was last told.
    adapters: Vec<Adapter>,
    accessible: Vec<Option<TreeUpdate>>,
    trees: Trees,
    /// The plugins' images as bitmaps with their size, within the core's budget (§20).
    images: ImageStore<(ID2D1Bitmap, Size)>,
    /// The locale's words and digits, made again when the locale changes.
    formatter: Icu,
    /// What each notch shows and since when: its animations count from then.
    shown: HashMap<DisplayId, (VisiblePlugins, Instant)>,
    /// Which panel holds the keyboard (notcho-hostkit's `Keyboard`).
    keyboard: Keyboard,
    typed: Typed,
    /// When the focused text field's caret last moved: it shows then, and blinks from there.
    caret_moved: Instant,
    /// The window the keyboard was taken from, which gets it back on collapse.
    took_from: Option<usize>,
    /// Each display's expanded slot's controls (notcho-hostkit's `Controls`), and its tree as last
    /// drawn with where it went, which the pointer is checked against.
    controls: HashMap<DisplayId, Controls>,
    expanded: HashMap<DisplayId, (RenderNode, Arranged)>,
    /// How far each display's expanded slot's lists are scrolled, for its plugin and run: a new
    /// one starts at the top.
    scrolls: HashMap<DisplayId, ((String, u32), Scrolls)>,
    /// The page dots under each display's open panel, and the panel's frame.
    dots: HashMap<DisplayId, (PageDots, Rect)>,
    /// Where each display's focused text field's caret is, for the IME's windows.
    carets: HashMap<DisplayId, Rect>,
    /// What to announce of an alert (spec §19), and the last announced with how many were, which
    /// the first window keeps as a live region.
    alerts: Alerts,
    announcement: Option<(String, u64)>,
    /// The sliders' throttles waiting, by timer.
    throttles: HashMap<usize, (DisplayId, Path, u64)>,
    next_throttle: usize,
    /// A menu to open once the app is free: its popup runs a modal loop of its own.
    menu: Option<MenuAsk>,
    /// Narrator's focus events, raised outside the app.
    raise: Vec<QueuedEvents>,
    /// notcho, or a standalone app (spec §15.8).
    mode: AppMode,
    /// The package offered at launch, beside the executable: Focus, or a standalone app's own.
    bundled: PathBuf,
    /// When notcho shows the onboarding and offers Focus (spec §15.6).
    onboarding: Onboarding,
    /// The onboarding is to show, outside the app.
    welcome: bool,
    /// Launch at login, the app's value under the Run key.
    login: RunKey,
    /// Who of the notcho apps running hosts the notch, until the app quits.
    handoff: Option<Arc<Handoff>>,
    /// The rotating log file, in the data folder's `Logs`.
    log: Arc<LogFile>,
}

/// A `Menu`'s popup to show: its items, where, and whose.
struct MenuAsk {
    window: HWND,
    display: DisplayId,
    path: Path,
    items: Vec<(String, bool)>,
    at: POINT,
}

impl App {
    fn send(&self, event: &HostEvent) {
        let json = serde_json::to_string(event).expect("a host event serializes");
        if let Err(e) = self.core.send(json) {
            eprintln!("notcho: an event wasn't sent: {e}");
        }
    }

    /// A port's call, on this thread in the order the core made them.
    fn call(&mut self, call: Call) {
        match call {
            Call::State(json) => self.state(&json),
            Call::Render(json) => self.render(&json),
            Call::Image(plugin, src, width, height, rgba) => {
                self.image(&plugin, &src, width, height, &rgba);
            }
            Call::ForgetImages(plugin) => {
                self.images.forget(&plugin);
                self.dirty = true;
            }
            Call::ReadClipboard(id) => self.send(&HostEvent::ClipboardText {
                request_id: RequestId(id),
                text: ports::read_clipboard(self.windows[0]),
            }),
            Call::WriteClipboard(text) => ports::write_clipboard(self.windows[0], &text),
            Call::OpenUrl(url) => ports::open_url(&url),
            Call::Prompt(request) => {
                let actions = self.prompts.ask(request);
                self.prompting(actions);
            }
            Call::DismissPrompt(id) => {
                let actions = self.prompts.dismiss(id);
                self.prompting(actions);
            }
            Call::Notice(notice) => {
                let text = ports::notice_text(&notice, &self.text);
                self.notify(&text, notice.severity);
            }
            Call::PromptCommand(id, control) => self.prompt_command(id, control),
            Call::Settings(json) => self.settings(&json),
            Call::Plugins(json) => match InstalledPlugin::list(&json) {
                Some(plugins) => {
                    self.pane.set_plugins(plugins);
                    self.show_settings();
                }
                // not localized: stderr
                None => eprintln!("notcho: the plugin list didn't parse"),
            },
            Call::Store(json) => match Store::parse(&json) {
                Some(store) => {
                    self.pane.set_store(store);
                    self.show_settings();
                }
                // not localized: stderr
                None => eprintln!("notcho: the store didn't parse"),
            },
            Call::SettingsTyped(typed) => {
                if let Some(command) = self.pane.typed(&typed) {
                    self.run(command);
                }
            }
            Call::SettingsRow(generation, row) => self.settings_row(generation, row),
            Call::SettingsClosed => {
                if let Some(window) = self.settings_window.take() {
                    window.close();
                }
            }
            Call::Opened(files) => self.open_packages(files),
            Call::Hosting(hosting) => {
                let actions = self.panels.set_drawing(hosting);
                self.act(actions);
                self.dirty = true;
            }
            Call::DeveloperAsked(session) => {
                // Settings comes forward to ask, unless it was denied.
                if self.pane.developer().is_some_and(|d| d.asked(session)) {
                    self.show_settings();
                    self.open_settings();
                }
            }
            Call::DeveloperEnded(session) => {
                if let Some(developer) = self.pane.developer() {
                    developer.ended(&session);
                }
                self.show_settings();
            }
            Call::DeveloperFailed(error) => {
                let message = Message::new("developer-failed").arg("error", error);
                let message = self.text.render(&message);
                let text = NoticeText::new(wire::Severity::Error, None, &message, &self.text);
                self.notify_error(&text);
                if let Some(off) = self.pane.developer().map(|d| d.failed()) {
                    self.run(off);
                }
            }
        }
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

    /// The settings the core reports: each the host applies itself the first time, then when it
    /// changes (notcho-hostkit's `SettingsApplier`).
    fn settings(&mut self, json: &str) {
        let Some(settings) = HostSettings::from_json(json) else {
            // not localized: stderr
            return eprintln!("notcho: the settings didn't parse");
        };
        if self.mode.onboards() {
            match self.onboarding.reported(settings.onboarded) {
                Some(Step::Show) => self.welcome = true,
                Some(Step::Offer) => self.offer_bundled(),
                None => {}
            }
        }
        self.pane.set_settings(&settings);
        for change in self.settings.apply(settings) {
            match change {
                SettingChange::Hotkey(hotkey) => {
                    self.set_hotkey(hotkey.as_ref().and_then(Hotkey::from_setting));
                }
                SettingChange::HidesInFullScreen(hides) => {
                    self.hides_in_full_screen = hides;
                    if !hides {
                        self.raise_islands();
                    }
                }
            }
        }
        self.show_settings();
    }

    /// The user pressed the onboarding's OK: the setting goes on, and Focus is offered.
    fn got_it(&mut self) {
        let (command, offer) = self.onboarding.got_it();
        self.run(command);
        if offer.is_some() {
            self.offer_bundled();
        }
    }

    /// Replaces the global hotkey; a problem is a warning notice.
    fn set_hotkey(&mut self, hotkey: Option<Hotkey>) {
        // AltGr+key types a character on many layouts: registered, the user couldn't type it.
        let typing = hotkey.is_some_and(ports::types_text);
        let registered = ports::set_hotkey(self.windows[0], hotkey.filter(|_| !typing));
        if let Some(problem) =
            hotkey.and_then(|h| hotkey_problem(&h, typing, registered, &self.text))
        {
            let text = NoticeText::new(wire::Severity::Warning, None, &problem, &self.text);
            self.notify(&text, notcho_ffi::Severity::Warning);
        }
    }

    /// Raises the islands over everything again: a full-screen app may be topmost itself.
    fn raise_islands(&self) {
        for (&window, monitor) in self.windows.iter().zip(&self.monitors) {
            place(window, monitor.strip());
        }
    }

    /// Asks the core for a change the app shell made; one it refuses at once is an error notice.
    fn run(&mut self, command: CoreCommand) {
        let core = &self.core;
        let result = match command {
            CoreCommand::Enable(plugin) => core.enable(plugin),
            CoreCommand::Disable(plugin) => core.disable(plugin),
            CoreCommand::Uninstall(plugin) => core.uninstall(plugin),
            CoreCommand::Grant {
                plugin,
                permissions,
            } => core.grant(plugin, permissions),
            CoreCommand::SetSetting { key, value } => core.set_setting(key, value),
            CoreCommand::CheckForUpdates => core.check_for_updates(),
            CoreCommand::OpenStore => core.open_store(),
            CoreCommand::SearchStore { text, category } => core.search_store(text, category),
            CoreCommand::InstallFromStore(plugin) => core.install_from_store(plugin),
            CoreCommand::OpenLicense { plugin, restore } => core.open_license(plugin, restore),
        };
        if let Err(e) = result {
            let text = NoticeText::new(wire::Severity::Error, None, &describe(&e), &self.text);
            self.notify_error(&text);
        }
    }

    fn notify_error(&mut self, text: &NoticeText) {
        self.notify(text, notcho_ffi::Severity::Error);
    }

    /// A notice's log lines, and a toast.
    fn notify(&mut self, text: &NoticeText, severity: notcho_ffi::Severity) {
        // not localized: stderr, the notice's log line
        eprintln!("{severity:?} {}", text.log_line());
        let level = match severity {
            notcho_ffi::Severity::Info => LogLevel::Info,
            notcho_ffi::Severity::Warning => LogLevel::Warn,
            notcho_ffi::Severity::Error => LogLevel::Error,
        };
        self.log.notice(level, None, text.log_line());
        self.tray.notify(text, severity);
    }

    /// Installs each file the user opened, in order; one that isn't a package, or that the core
    /// refuses at once, is an error notice naming it. The prompts come in the same order.
    fn open_packages(&mut self, files: Vec<String>) {
        // A standalone app installs none (spec §15.8).
        if !self.mode.manages_plugins() {
            return;
        }
        for file in files {
            let path = std::path::Path::new(&file);
            let refused = if is_package(path) {
                let installed = self.core.install(file.clone());
                installed
                    .err()
                    .map(|e| not_installed(path, &describe(&e), &self.text))
            } else {
                Some(not_a_package(path, &self.text))
            };
            if let Some(notice) = refused {
                self.notify_error(&notice);
            }
        }
    }

    /// The icon's menu, each item with its title.
    fn menu_entries(&self) -> Vec<(String, MenuItem)> {
        let developer = self.pane.developer_connection();
        MenuItem::items_in(self.pane.plugins(), &self.mode, developer)
            .into_iter()
            .map(|item| (item.title_in(&self.text, &self.mode), item))
            .collect()
    }

    /// Opens Settings, or brings it forward.
    fn open_settings(&mut self) {
        if let Some(settings) = &self.settings_window {
            // SAFETY: the Settings window, alive while the app holds it.
            unsafe { SetForegroundWindow(settings.window) };
            return;
        }
        self.rows = self.settings_rows();
        self.generation += 1;
        let scale = self.monitors[0].display_info().scale();
        let title = self.mode.settings_title(&self.text);
        self.settings_window =
            SettingsWindow::open(&title, &self.rows, self.generation, self.windows[0], scale);
        if let Some(command) = self.pane.opening(&self.mode) {
            self.run(command);
        }
    }

    /// Shows the settings and plugins as last reported, while Settings is open.
    fn show_settings(&mut self) {
        if self.settings_window.is_none() {
            return;
        }
        self.rows = self.settings_rows();
        self.generation += 1;
        if let Some(settings) = &mut self.settings_window {
            settings.show(&self.rows, self.generation);
        }
    }

    /// Settings' rows, launch at login as the Run key has it now.
    fn settings_rows(&mut self) -> Vec<Row> {
        self.pane.set_launch_at_login(self.login.is_on());
        self.pane.rows_in(&self.text, &self.mode)
    }

    /// Switches launch at login; a change Windows refuses is an error notice.
    fn switch_login(&mut self) {
        if let Some(problem) = switch(&self.login, &self.text) {
            let text = NoticeText::new(wire::Severity::Error, None, &problem, &self.text);
            self.notify_error(&text);
        }
        self.show_settings();
    }

    /// A press in Settings; one from rows made again since is ignored.
    fn settings_row(&mut self, generation: u64, row: usize) {
        let action = match self.rows.get(row).map(|r| &r.kind) {
            Some(RowKind::Check { action, .. } | RowKind::Button(action))
                if generation == self.generation =>
            {
                action.clone()
            }
            _ => return,
        };
        if action == PaneAction::LaunchAtLogin {
            return self.switch_login();
        }
        match self.pane.act(&action) {
            Some(command) => self.run(command),
            None => {
                self.ask_uninstall = self.pane.uninstall_question(&self.text);
                // A developer session was answered or disconnected: its rows change.
                self.show_settings();
            }
        }
    }

    /// The user answered the uninstall question.
    fn uninstall_answered(&mut self, confirmed: bool) {
        if !confirmed {
            return self.pane.cancel_uninstall();
        }
        if let Some(command) = self.pane.confirm_uninstall() {
            self.run(command);
        }
    }

    /// The window the app shell's dialogs belong to: Settings while it is open.
    fn dialog_owner(&self) -> HWND {
        self.settings_window
            .as_ref()
            .map_or(self.windows[0], |s| s.window)
    }

    /// The hotkey was pressed: the notch opens on the display the pointer is on (§15.3).
    fn hotkey_pressed(&self) {
        let mut at = POINT::default();
        // SAFETY: `at` outlives the call.
        if unsafe { GetCursorPos(&mut at) } == 0 {
            return;
        }
        if let Some(monitor) = monitor_at(&self.monitors, PixelPoint { x: at.x, y: at.y }) {
            self.send(&HostEvent::Hotkey {
                display: monitor.id().clone(),
            });
        }
    }

    fn changed(&mut self, change: Change) {
        match change {
            Change::System(event) => self.send(&HostEvent::System(event)),
            Change::Displays => self.relayout(),
            Change::Appearance => self.check_appearance(),
        }
    }

    fn check_appearance(&mut self) {
        let now = read_appearance();
        if self.appearance.as_ref() != Some(&now) {
            self.formatter = Icu::new(&now.locale);
            self.text = HostText::new(&now.languages);
            self.dirty = true;
            self.send(&HostEvent::AppearanceChanged(now.clone()));
            self.appearance = Some(now);
        }
    }

    /// Reads the monitors again; when the displays changed, a window per monitor across its top,
    /// keeping the first (the ports' and the tray's), and tells the core.
    fn relayout(&mut self) {
        let monitors = monitors();
        let Some(displays) = self.displays.changed(&monitors) else {
            return;
        };
        self.surfaces.truncate(monitors.len());
        self.adapters.truncate(monitors.len());
        self.accessible.truncate(monitors.len());
        for window in self.windows.split_off(monitors.len()) {
            // SAFETY: an island window, its surface dropped above.
            unsafe { DestroyWindow(window) };
        }
        for (i, monitor) in monitors.iter().enumerate() {
            let strip = monitor.strip();
            match self.windows.get(i) {
                Some(&window) => {
                    place(window, strip);
                    if let Err(e) = self.scene.resize(&mut self.surfaces[i], monitor) {
                        eprintln!("notcho: a notch's surface wasn't resized: {e}");
                    }
                }
                None => {
                    let window = island(strip, self.mode.id());
                    let surface = self
                        .scene
                        .surface(monitor, window)
                        .unwrap_or_else(|e| fail(&format!("no composition surface: {e}")));
                    self.windows.push(window);
                    self.surfaces.push(surface);
                    self.adapters.push(adapter(window));
                    self.accessible.push(None);
                }
            }
        }
        let actions = self.panels.set_monitors(monitors.clone());
        self.monitors = monitors;
        self.act(actions);
        self.send(&HostEvent::DisplaysChanged(displays));
        self.check_full_screen();
        self.dirty = true;
    }

    /// A command from the prompt `id`'s window; a late one from a prompt closed since is ignored.
    fn prompt_command(&mut self, id: u64, control: u16) {
        let Some(prompt) = self.prompt.as_ref().filter(|_| self.prompts.shows(id)) else {
            return;
        };
        let answer = match i32::from(control) {
            IDOK => match prompt.ticked() {
                Some(ticked) => Some(ticked),
                // Enter on a downgrade not acknowledged yet.
                None => return,
            },
            IDCANCEL => None,
            _ if ports::is_acknowledgement(control) => return prompt.acknowledgement_changed(),
            _ => return,
        };
        if let Some(prompt) = self.prompt.take() {
            prompt.close();
        }
        let actions = self.prompts.answer(id, answer);
        self.prompting(actions);
    }

    fn prompting(&mut self, actions: Vec<PromptAction>) {
        for action in actions {
            match action {
                PromptAction::Show(request) => {
                    let (id, sheet) = (request.id, PermissionSheet::new(&request, &self.text));
                    let scale = self.monitors[0].display_info().scale();
                    let cancel = self.text.say("cancel");
                    self.prompt = PromptWindow::open(id, sheet, self.windows[0], scale, &cancel);
                    if self.prompt.is_none() {
                        // not localized: stderr
                        eprintln!("notcho: the permission prompt couldn't be shown");
                        let actions = self.prompts.answer(id, None);
                        self.prompting(actions);
                    }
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

    fn state(&mut self, json: &str) {
        match serde_json::from_str::<StateFrame>(json) {
            Ok(frame) => {
                let actions = self.panels.apply_state(&frame);
                self.act(actions);
                self.alerts.state(&frame);
                let keys = self.keyboard.state(&frame);
                self.keys(keys);
                self.announce();
                self.dirty = true;
            }
            Err(e) => eprintln!("notcho: a state frame didn't parse: {e}"),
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
                self.announce();
                self.dirty = true;
            }
            Ok(None) => {}
            Err(e) => eprintln!("notcho: a render frame didn't parse: {e}"),
        }
    }

    /// Narrator reads an alert's page the first time it reads anything (spec §19): the first
    /// window's live region takes its text.
    fn announce(&mut self) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        if let Some(text) = self.alerts.announcement(&self.trees, &self.formatter, now) {
            let n = self.announcement.as_ref().map_or(0, |(_, n)| n + 1);
            self.announcement = Some((text, n));
        }
    }

    /// A plugin's decoded image, kept as a bitmap within the budget.
    fn image(&mut self, plugin: &str, src: &str, width: u32, height: u32, rgba: &[u8]) {
        let Some(bgra) = premultiplied_bgra(width, height, rgba) else {
            eprintln!("notcho: an image's pixels don't match its size");
            return;
        };
        match self.scene.canvas.bitmap(width, height, &bgra) {
            Ok(bitmap) => {
                let size = Size::new(f64::from(width), f64::from(height));
                self.images.put(plugin, src, (bitmap, size), bgra.len());
                self.dirty = true;
            }
            Err(e) => eprintln!("notcho: an image wasn't kept: {e}"),
        }
    }

    /// `WM_GETOBJECT` on island `window`: its tree for UI Automation, built when first asked.
    fn get_object(
        &mut self,
        window: HWND,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<impl Into<accesskit_windows::LRESULT> + use<>> {
        let i = self.windows.iter().position(|&w| w == window)?;
        let mut initial = Initial(Some(self.accessible[i].clone().unwrap_or_else(|| {
            access::tree(
                &Island {
                    compact: None,
                    expanded: None,
                    focus: None,
                    scale: 1.0,
                    dots: None,
                    announcement: None,
                    selection: None,
                },
                &self.formatter,
                &self.text,
                0.0,
            )
        })));
        self.adapters[i].handle_wm_getobject(
            accesskit_windows::WPARAM(wparam),
            accesskit_windows::LPARAM(lparam),
            &mut initial,
        )
    }

    fn pointer(&mut self, at: PixelPoint, pressed: bool) {
        let actions = if pressed {
            self.panels.pressed(at)
        } else {
            self.panels.moved(at)
        };
        self.act(actions);
    }

    /// The display of island `window`.
    fn display_of(&self, window: HWND) -> Option<DisplayId> {
        let i = self.windows.iter().position(|&w| w == window)?;
        Some(self.monitors[i].id().clone())
    }

    fn window_of(&self, display: &DisplayId) -> Option<HWND> {
        let i = self.monitors.iter().position(|m| m.id() == display)?;
        self.windows.get(i).copied()
    }

    /// Takes the keyboard for a panel, or gives it back to the window it came from (ADR 0025): the
    /// window may activate only while it holds it.
    fn keys(&mut self, actions: Vec<KeyAction>) {
        for action in actions {
            match action {
                KeyAction::BecomeKey(display) => {
                    let Some(window) = self.window_of(&display) else {
                        continue;
                    };
                    let ours: Vec<usize> = self.windows.iter().map(|&w| w as usize).collect();
                    // SAFETY: no arguments.
                    let foreground = unsafe { GetForegroundWindow() } as usize;
                    self.took_from = took_from(foreground, &ours).or(self.took_from);
                    activates(window, true);
                    // SAFETY: an island window. The process that got the hotkey or the click may
                    // take the foreground.
                    unsafe {
                        SetForegroundWindow(window);
                        SetFocus(window);
                    }
                    self.focus_changed(window, true);
                }
                KeyAction::ResignKey(display) => {
                    let Some(window) = self.window_of(&display) else {
                        continue;
                    };
                    activates(window, false);
                    self.focus_changed(window, false);
                    // SAFETY: no arguments.
                    let foreground = unsafe { GetForegroundWindow() } as usize;
                    let back = give_back(self.took_from.take(), foreground, window as usize);
                    // SAFETY: a window handle checked to be one still.
                    if let Some(back) = back.map(|w| w as HWND) {
                        unsafe {
                            if IsWindow(back) != 0 {
                                SetForegroundWindow(back);
                            }
                        }
                    }
                }
                KeyAction::Send(event) => self.send(&event),
            }
        }
    }

    /// A key island `window` got: to the core while its panel holds the keyboard; whether it was
    /// sent. Tab stays in the panel.
    fn key(&mut self, window: HWND, key: KeyEvent) -> bool {
        let Some(display) = self.display_of(window) else {
            return false;
        };
        if let (Some(controls), Some((tree, _))) =
            (self.controls.get_mut(&display), self.expanded.get(&display))
            && let Some(actions) = controls.key(tree, key)
        {
            self.caret_moved = Instant::now();
            self.input(&display, actions);
            return true;
        }
        match self.keyboard.pressed(&display, key) {
            Some(event) => {
                self.send(&event);
                true
            }
            None => false,
        }
    }

    /// An editing key in island `window`: the focused text field's; whether it took it.
    fn edit(&mut self, window: HWND, edit: Edit) -> bool {
        let Some(display) = self.display_of(window) else {
            return false;
        };
        let actions = self.controls.get_mut(&display).and_then(|c| c.edit(edit));
        let took = actions.is_some();
        self.caret_moved = Instant::now();
        self.input(&display, actions.unwrap_or_default());
        took
    }

    /// A clipboard key in island `window`: the focused text field's selection copied or cut, or
    /// the clipboard's text pasted; whether a text field has the keyboard.
    fn clip(&mut self, window: HWND, clip: Clip) -> bool {
        let Some(display) = self.display_of(window) else {
            return false;
        };
        let Some(controls) = self.controls.get_mut(&display).filter(|c| c.editing()) else {
            return false;
        };
        let owner = self.windows[0];
        if clip != Clip::Paste
            && let Some(text) = controls.copied()
        {
            ports::write_clipboard(owner, &text);
        }
        let edit = match clip {
            Clip::Copy => return true,
            Clip::Cut => Edit::Cut,
            Clip::Paste => match ports::read_clipboard(owner) {
                Some(text) => Edit::Paste(text),
                None => return true,
            },
        };
        self.edit(window, edit)
    }

    /// The IME composes `preedit` in island `window`'s focused text field, or ended (empty);
    /// whether a text field has the keyboard.
    fn compose(&mut self, window: HWND, preedit: String) -> bool {
        let Some(display) = self.display_of(window) else {
            return false;
        };
        let composed = self
            .controls
            .get_mut(&display)
            .is_some_and(|c| c.compose(preedit));
        self.dirty |= composed;
        self.caret_moved = Instant::now();
        composed
    }

    /// Whether island `window`'s focused control is a text field, and where its caret is, in
    /// the window's pixels.
    fn caret(&self, window: HWND) -> Option<POINT> {
        let i = self.windows.iter().position(|&w| w == window)?;
        let display = self.monitors[i].id();
        if !self.controls.get(display).is_some_and(Controls::editing) {
            return None;
        }
        let scale = self.monitors[i].display_info().scale();
        let caret = self.carets.get(display).copied().unwrap_or_default();
        Some(POINT {
            x: (caret.x * scale).round() as i32,
            y: (caret.y * scale).round() as i32,
        })
    }

    /// The wheel moved `delta` (120 a notch, away from the user positive) at `at`, island
    /// `window`'s client pixels: the expanded slot's list there scrolls.
    fn wheel(&mut self, window: HWND, at: (i32, i32), delta: f64) {
        let Some(i) = self.windows.iter().position(|&w| w == window) else {
            return;
        };
        let display = self.monitors[i].id().clone();
        let scale = self.monitors[i].display_info().scale();
        let point = Point::new(f64::from(at.0) / scale, f64::from(at.1) / scale);
        if let (Some((_, scrolls)), Some((tree, arranged))) =
            (self.scrolls.get_mut(&display), self.expanded.get(&display))
        {
            self.dirty |= scrolls.wheel(tree, arranged, point, -delta / 120.0 * WHEEL_STEP);
        }
    }

    /// The pointer in island `window`, at `at` in its client pixels, or gone from it: on the
    /// expanded slot's controls.
    fn mouse(&mut self, window: HWND, message: u32, at: (i32, i32)) {
        let Some(i) = self.windows.iter().position(|&w| w == window) else {
            return;
        };
        let display = self.monitors[i].id().clone();
        let scale = self.monitors[i].display_info().scale();
        let point = Point::new(f64::from(at.0) / scale, f64::from(at.1) / scale);
        let right_to_left = self.appearance.as_ref().is_some_and(|a| a.right_to_left);
        let dot = self
            .dots
            .get(&display)
            .filter(|_| matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK))
            .and_then(|(dots, panel)| dots.at(*panel, point));
        if let Some(event) = dot {
            return self.send(&event);
        }
        let (Some(controls), Some((tree, arranged))) =
            (self.controls.get_mut(&display), self.expanded.get(&display))
        else {
            return;
        };
        let actions = match message {
            // The second press of a double-click comes as `WM_LBUTTONDBLCLK` alone.
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let actions = controls.down(tree, arranged, point, right_to_left);
                let measure = Measurer {
                    canvas: &self.scene.canvas,
                    images: &|_| None,
                };
                if message == WM_LBUTTONDBLCLK {
                    controls.select_word(tree, arranged, point, &measure, right_to_left);
                } else {
                    let shift = modifiers().shift;
                    controls.place(tree, arranged, point, &measure, right_to_left, shift);
                }
                self.caret_moved = Instant::now();
                actions
            }
            WM_LBUTTONUP => controls.up(tree, arranged, point),
            WM_MOUSELEAVE => controls.moved(tree, arranged, None, right_to_left),
            _ => {
                let measure = Measurer {
                    canvas: &self.scene.canvas,
                    images: &|_| None,
                };
                if controls.drag(tree, arranged, point, &measure, right_to_left) {
                    self.caret_moved = Instant::now();
                }
                controls.moved(tree, arranged, Some(point), right_to_left)
            }
        };
        self.input(&display, actions);
        self.dirty = true;
    }

    /// A slider's throttle `timer` came.
    fn throttled(&mut self, timer: usize) {
        // SAFETY: the first island window, which set it.
        unsafe { KillTimer(self.windows[0], timer) };
        let Some((display, path, drag)) = self.throttles.remove(&timer) else {
            return;
        };
        let actions = self
            .controls
            .get_mut(&display)
            .map(|c| c.flush_due(&path, drag))
            .unwrap_or_default();
        self.input(&display, actions);
    }

    /// Narrator asked something of a control in island `window`.
    fn access(&mut self, window: HWND, request: &ActionRequest) {
        let Some(display) = self.display_of(window) else {
            return;
        };
        if let Some(i) = access::dot(request) {
            if let Some(event) = self.dots.get(&display).and_then(|(dots, _)| dots.select(i)) {
                self.send(&event);
            }
            return;
        }
        let (Some(controls), Some((tree, _))) =
            (self.controls.get_mut(&display), self.expanded.get(&display))
        else {
            return;
        };
        if let (Some(path), Some((_, scrolls))) = (
            access::scroll_target(tree, request),
            self.scrolls.get_mut(&display),
        ) {
            self.dirty |= scrolls.scroll_into_view(&path);
            return;
        }
        if let Some((path, request)) = access::request(tree, request) {
            let actions = controls.request(tree, &path, request);
            self.input(&display, actions);
            self.dirty = true;
        }
    }

    /// The item the user chose in a menu's popup, if any.
    fn chosen(&mut self, display: &DisplayId, path: &[Identity], item: Option<usize>) {
        let (Some(controls), Some((tree, _)), Some(item)) =
            (self.controls.get(display), self.expanded.get(display), item)
        else {
            return;
        };
        let actions = controls.choose(tree, path, item);
        self.input(display, actions);
    }

    /// Island `window` got or lost the keyboard: Narrator follows it.
    fn focus_changed(&mut self, window: HWND, focused: bool) {
        if let Some(i) = self.windows.iter().position(|&w| w == window) {
            self.raise
                .extend(self.adapters[i].update_window_focus_state(focused));
            self.dirty = true;
        }
    }

    /// What the controls of `display`'s expanded slot asked for.
    fn input(&mut self, display: &DisplayId, actions: Vec<InputAction>) {
        for action in actions {
            match action {
                InputAction::Send(event) => self.send(&event),
                InputAction::After {
                    seconds,
                    path,
                    drag,
                } => {
                    let timer = self.next_throttle;
                    self.next_throttle += 1;
                    self.throttles.insert(timer, (display.clone(), path, drag));
                    // SAFETY: the first island window, alive while the app runs.
                    unsafe {
                        SetTimer(
                            self.windows[0],
                            timer,
                            (seconds * 1_000.0).ceil() as u32,
                            None,
                        )
                    };
                }
                InputAction::Menu(path) => self.ask_menu(display, path),
                InputAction::TextField(focused) => {
                    let actions = self.keyboard.text_field(display, focused);
                    self.keys(actions);
                }
            }
        }
        self.dirty = true;
    }

    /// Keeps the `Menu` at `path`'s popup to open under it once the app is free.
    fn ask_menu(&mut self, display: &DisplayId, path: Path) {
        let Some(i) = self.monitors.iter().position(|m| m.id() == display) else {
            return;
        };
        let Some((tree, arranged)) = self.expanded.get(display) else {
            return;
        };
        let Some((menu, at)) = notcho_hostkit::interact::located(tree, arranged, &path) else {
            return;
        };
        let scale = self.monitors[i].display_info().scale();
        let strip = self.monitors[i].strip();
        let items = menu
            .children
            .iter()
            .map(|item| match &item.component {
                notcho_protocol::component::Component::MenuItem(props) => {
                    (props.label.clone(), item.is_enabled())
                }
                _ => (String::new(), false),
            })
            .collect();
        self.menu = Some(MenuAsk {
            window: self.windows[i],
            display: display.clone(),
            path,
            items,
            at: POINT {
                x: strip.left + (at.frame.x * scale).round() as i32,
                y: strip.top + (at.frame.max_y() * scale).round() as i32,
            },
        });
    }

    /// The system took the keyboard from island `window` (a click in another app).
    fn deactivated(&mut self, window: HWND) {
        if let Some(display) = self.display_of(window) {
            let actions = self.keyboard.resigned(&display);
            self.keys(actions);
        }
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

    /// Steps the springs by the time since the last step and draws the notches and their trees;
    /// whether anything still moves, and Narrator's events for the trees that changed.
    fn tick(&mut self) -> (bool, Vec<QueuedEvents>) {
        if !self.dirty && self.last.is_none() {
            return (false, Vec::new());
        }
        let now = Instant::now();
        let dt = self.last.map_or(0.0, |last| (now - last).as_secs_f64());
        let mut moving = self.panels.step(dt);
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        let (reduce_motion, right_to_left) = self
            .appearance
            .as_ref()
            .map_or((false, false), |a| (a.reduce_motion, a.right_to_left));
        // SAFETY: no arguments. Milliseconds on and off; `INFINITE` when the caret doesn't blink.
        let blink_ms = unsafe { GetCaretBlinkTime() };
        let blink = (blink_ms != u32::MAX && !reduce_motion).then(|| f64::from(blink_ms) / 1000.0);
        let mut timeout_ms: u32 = 0;
        // SAFETY: the out-pointer outlives the call; a failed read leaves the caret blinking on.
        let read = unsafe {
            SystemParametersInfoW(SPI_GETCARETTIMEOUT, 0, (&raw mut timeout_ms).cast(), 0)
        };
        let blink_timeout = (read != 0).then(|| f64::from(timeout_ms) / 1000.0);
        let mut tick: Option<f64> = None;
        // A drag held past a text field's edge selects on.
        // shortcut: it steps each tick, so faster while something else animates; time it apart
        // if that shows.
        for (display, controls) in &mut self.controls {
            if let Some((tree, arranged)) = self.expanded.get(display)
                && controls.auto_scroll(tree, arranged, right_to_left)
            {
                self.caret_moved = now;
                tick = Some(AUTO_SCROLL);
            }
        }
        let mut events = mem::take(&mut self.raise);
        let mut input = Vec::new();
        for (i, monitor) in self.monitors.iter().enumerate() {
            let layers = self.panels.layers(monitor.id());
            let visible = self.panels.visible(monitor.id());
            // The expanded slot as its controls show it: the values the user holds, the highlight
            // and the focus ring.
            let shown = match self.trees.content(&visible).expanded {
                Some(s) => {
                    let controls = self.controls.entry(monitor.id().clone()).or_default();
                    let actions = controls.drawn(s.plugin, s.run, s.revision, s.tree);
                    input.push((monitor.id().clone(), actions));
                    let owner = (s.plugin.to_owned(), s.run);
                    let scrolls = self.scrolls.entry(monitor.id().clone()).or_default();
                    if scrolls.0 != owner {
                        *scrolls = (owner, Scrolls::default());
                    }
                    Some(controls.shown(s.tree))
                }
                None => {
                    // Closed: it opens afresh, and a text field that had the keyboard lets it go.
                    if let Some(mut controls) = self.controls.remove(monitor.id()) {
                        input.push((monitor.id().clone(), controls.blur()));
                    }
                    self.expanded.remove(monitor.id());
                    self.scrolls.remove(monitor.id());
                    None
                }
            };
            let dots = PageDots::new(&visible);
            // Owned: the controls are lent mutably below, to scroll the focused field.
            let focus = self
                .controls
                .get(monitor.id())
                .and_then(Controls::focused)
                .cloned();
            let since = match self.shown.get(monitor.id()) {
                Some((shown, since)) if *shown == visible => *since,
                _ => {
                    self.shown
                        .insert(monitor.id().clone(), (visible.clone(), now));
                    now
                }
            };
            let frame = Frame {
                canvas: &self.scene.canvas,
                trees: &self.trees,
                images: &self.images,
                formatter: &self.formatter,
                text: &self.text,
                now: wall,
                elapsed: (now - since).as_secs_f64(),
                reduce_motion,
                right_to_left,
                scale: monitor.display_info().scale(),
                blink,
                blink_timeout,
                caret_age: (now - self.caret_moved).as_secs_f64(),
            };
            let mut drawn = Drawn::default();
            let expanded = Expanded {
                shown: shown.as_ref(),
                focus: focus.as_deref(),
                controls: self.controls.get_mut(monitor.id()),
                scrolls: self.scrolls.get_mut(monitor.id()).map(|(_, s)| s),
                dots: dots.as_ref(),
                announcement: self
                    .announcement
                    .as_ref()
                    .filter(|_| i == 0)
                    .map(|(text, n)| (text.as_str(), *n)),
            };
            let result = self.scene.draw(&self.surfaces[i], &layers, |dc| {
                drawn = match layers.last() {
                    Some(layer) => frame.slots(dc, &layer.look, &visible, expanded)?,
                    None => Drawn::default(),
                };
                Ok(())
            });
            if let Err(e) = result {
                eprintln!("notcho: a notch wasn't drawn: {e}");
            }
            moving |= drawn.moving;
            tick = match (tick, drawn.tick) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            match (dots, drawn.panel) {
                (Some(dots), Some(panel)) => {
                    self.dots.insert(monitor.id().clone(), (dots, panel));
                }
                _ => {
                    self.dots.remove(monitor.id());
                }
            }
            match drawn.caret {
                Some(caret) => self.carets.insert(monitor.id().clone(), caret),
                None => self.carets.remove(monitor.id()),
            };
            let update = drawn.access.unwrap_or_else(|| {
                access::tree(
                    &Island {
                        compact: None,
                        expanded: None,
                        focus: None,
                        scale: frame.scale,
                        dots: None,
                        announcement: None,
                        selection: None,
                    },
                    &self.formatter,
                    &self.text,
                    wall,
                )
            });
            if self.accessible[i].as_ref() != Some(&update) {
                events.extend(self.adapters[i].update_if_active(|| update.clone()));
                self.accessible[i] = Some(update);
            }
            if let (Some(tree), Some(arranged)) = (shown, drawn.arranged) {
                self.expanded.insert(monitor.id().clone(), (tree, arranged));
            }
        }
        for (display, actions) in input {
            self.input(&display, actions);
        }
        if let Err(e) = unsafe { self.scene.device.Commit() } {
            eprintln!("notcho: the notches weren't committed: {e}");
        }
        // SAFETY: the first island window, alive while the app runs; a later call replaces it.
        unsafe {
            KillTimer(self.windows[0], TICK);
            if let Some(seconds) = tick {
                SetTimer(
                    self.windows[0],
                    TICK,
                    (seconds * 1_000.0).ceil() as u32,
                    None,
                );
            }
        }
        self.dirty = false;
        self.last = moving.then_some(now);
        (moving, events)
    }

    fn check_full_screen(&mut self) {
        let mut windows: Vec<Window> = Vec::new();
        // SAFETY: `windows` outlives the enumeration, which calls `collect_window` synchronously.
        unsafe { EnumWindows(Some(collect_window), (&raw mut windows) as LPARAM) };
        let events = self
            .full_screen
            .changed(&windows, &self.monitors, process::id());
        if raises_over_full_screen(&events, self.hides_in_full_screen) {
            self.raise_islands();
        }
        for event in events {
            self.send(&HostEvent::System(event));
        }
    }
}

/// Why the core refused a command, for the user: its message, localized, when it has one.
fn describe(error: &CoreError) -> String {
    match error {
        CoreError::InvalidCommand { message } => message.clone(),
        other => other.to_string(),
    }
}

/// The system's appearance (spec §15.5): client area animations, high contrast, the regional
/// format, the preferred languages and whether apps are dark.
fn read_appearance() -> Appearance {
    let mut animations = 1i32;
    let mut contrast = HIGHCONTRASTW {
        cbSize: mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // `LOCALE_NAME_MAX_LENGTH`.
    let mut locale = [0u16; 85];
    let mut light = 0u32;
    let mut size = mem::size_of::<u32>() as u32;
    let key: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        .encode_utf16()
        .chain([0])
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme".encode_utf16().chain([0]).collect();
    // SAFETY: each out-pointer outlives its call and holds what the call says; a failed read
    // leaves its default (animations on, no high contrast, no locale, light).
    let (animations, high_contrast, locale, light) = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&raw mut animations).cast(),
            0,
        );
        let contrast_read = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&raw mut contrast).cast(),
            0,
        ) != 0;
        // The length with its NUL, or 0.
        let len = GetUserDefaultLocaleName(locale.as_mut_ptr(), locale.len() as i32);
        let read = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut light).cast(),
            &mut size,
        ) == 0;
        (
            animations != 0,
            contrast_read && contrast.dwFlags & HCF_HIGHCONTRASTON != 0,
            String::from_utf16_lossy(&locale[..(len.max(1) - 1) as usize]),
            read.then_some(light),
        )
    };
    appearance(
        animations,
        high_contrast,
        locale,
        preferred_languages(),
        dark(light),
    )
}

/// The user's preferred display languages, BCP 47, the first preferred first; none when they
/// can't be read.
fn preferred_languages() -> Vec<String> {
    let (mut count, mut size) = (0u32, 0u32);
    // SAFETY: the first call only measures; the second fills `size` units of `buffer`.
    unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, ptr::null_mut(), &mut size)
            == 0
        {
            return Vec::new();
        }
        let mut buffer = vec![0u16; size as usize];
        if GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            buffer.as_mut_ptr(),
            &mut size,
        ) == 0
        {
            return Vec::new();
        }
        multi_string(&buffer)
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
fn island(strip: PixelRect, class: &str) -> HWND {
    let name = ports::wide(class);
    // SAFETY: `name` outlives the calls; `procedure` is a valid window procedure.
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = WNDCLASSW {
            // A double-click in a text field selects a word.
            style: CS_DBLCLKS,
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

/// Moves an island window over its monitor's new strip, topmost, without activating it.
fn place(window: HWND, strip: PixelRect) {
    // SAFETY: `window` is one of the island's windows.
    unsafe {
        SetWindowPos(
            window,
            HWND_TOPMOST,
            strip.left,
            strip.top,
            strip.right - strip.left,
            strip.bottom - strip.top,
            SWP_NOACTIVATE,
        )
    };
}

/// Sets or clears `WS_EX_TRANSPARENT`: the window lets the mouse through, or takes it.
fn click_through(window: HWND, through: bool) {
    extended_style(window, WS_EX_TRANSPARENT, through);
}

/// Clears or sets `WS_EX_NOACTIVATE`: the window may activate while its panel holds the keyboard.
fn activates(window: HWND, activates: bool) {
    extended_style(window, WS_EX_NOACTIVATE, !activates);
}

fn extended_style(window: HWND, flag: u32, on: bool) {
    let flag = flag as isize;
    // SAFETY: `window` is one of the island's windows, alive until the process ends.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let style = if on { style | flag } else { style & !flag };
        SetWindowLongPtrW(window, GWL_EXSTYLE, style);
    }
}

/// The modifiers held now, the Windows key as command.
fn modifiers() -> Modifiers {
    // SAFETY: no pointers; the high bit is set while the key is down.
    let down = |vk: u16| unsafe { GetKeyState(i32::from(vk)) } < 0;
    Modifiers {
        control: down(VK_CONTROL),
        option: down(VK_MENU),
        shift: down(VK_SHIFT),
        command: down(VK_LWIN) || down(VK_RWIN),
    }
}

/// The IME's composition, or its result (`which`), in island `window`.
fn composition(window: HWND, which: IME_COMPOSITION_STRING) -> String {
    // SAFETY: the window's input context, released below; the buffer holds the bytes asked for.
    unsafe {
        let ime = ImmGetContext(window);
        if ime.is_null() {
            return String::new();
        }
        let bytes = ImmGetCompositionStringW(ime, which, ptr::null_mut(), 0).max(0);
        let mut text = vec![0u16; bytes as usize / 2];
        ImmGetCompositionStringW(ime, which, text.as_mut_ptr().cast(), bytes as u32);
        ImmReleaseContext(window, ime);
        String::from_utf16_lossy(&text)
    }
}

/// Puts the IME's windows at `caret`, island `window`'s client pixels.
fn place_ime(window: HWND, caret: POINT) {
    let form = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: caret,
        rcArea: RECT::default(),
    };
    // SAFETY: the window's input context, released below; `form` outlives the call.
    unsafe {
        let ime = ImmGetContext(window);
        if !ime.is_null() {
            ImmSetCompositionWindow(ime, &form);
            ImmReleaseContext(window, ime);
        }
    }
}

/// The pointer everywhere, through Raw Input even while another app has the foreground (ADR
/// 0025), the foreground window, for the full-screen rule (ADR 0003), and the session's lock and
/// unlock. The other system messages come to every top-level window unasked.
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
        if WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) == 0 {
            // not localized: stderr
            eprintln!("notcho: screen lock and unlock won't be seen");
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
        WM_PORT => {
            // SAFETY: `ports::post` boxed it and gave it up.
            let call = unsafe { Box::from_raw(lparam as *mut Call) };
            with_app(|app| app.call(*call));
            ask_uninstall();
            welcome();
            0
        }
        WM_TRAY => {
            tray_event(window, wparam, lparam);
            0
        }
        WM_COPYDATA => {
            // SAFETY: a `WM_COPYDATA`'s `lParam`.
            if let Some(files) = unsafe { dialogs::handed(lparam) } {
                with_app(|app| app.open_packages(files));
            }
            1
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
        WM_HOTKEY => {
            with_app(|app| app.hotkey_pressed());
            0
        }
        WM_KEYDOWN | WM_CHAR => {
            let sent = with_app(|app| {
                if message == WM_KEYDOWN
                    && let Some(clip) = clipboard_key(wparam as u32, modifiers())
                    && app.clip(window, clip)
                {
                    return true;
                }
                if message == WM_KEYDOWN
                    && let Some(edit) = edit_key(wparam as u32, modifiers())
                    && app.edit(window, edit)
                {
                    return true;
                }
                let key = if message == WM_KEYDOWN {
                    key_down(wparam as u32, modifiers())
                } else {
                    app.typed.unit(wparam as u16, modifiers())
                };
                key.is_some_and(|key| app.key(window, key))
            });
            open_menu();
            if sent == Some(true) {
                return 0;
            }
            // SAFETY: the arguments as the system passed them.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        // The IME composes in the focused text field, which shows it (no composition window of
        // its own); its candidates open at the caret.
        WM_IME_STARTCOMPOSITION => match with_app(|app| app.caret(window)).flatten() {
            Some(caret) => {
                place_ime(window, caret);
                0
            }
            // SAFETY: the arguments as the system passed them.
            None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        },
        WM_IME_COMPOSITION => {
            let flags = lparam as IME_COMPOSITION_STRING;
            let result = (flags & GCS_RESULTSTR != 0).then(|| composition(window, GCS_RESULTSTR));
            // Neither: the composition was emptied.
            let preedit = match (flags & GCS_COMPSTR != 0, result.is_some()) {
                (true, _) => Some(composition(window, GCS_COMPSTR)),
                (false, true) => None,
                (false, false) => Some(String::new()),
            };
            let took = with_app(|app| {
                let inserted = result.is_some_and(|text| app.edit(window, Edit::Insert(text)));
                let composed = preedit.is_some_and(|text| app.compose(window, text));
                inserted || composed
            });
            if took == Some(true) {
                if let Some(caret) = with_app(|app| app.caret(window)).flatten() {
                    place_ime(window, caret);
                }
                return 0;
            }
            // SAFETY: the arguments as the system passed them.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_IME_ENDCOMPOSITION => {
            if with_app(|app| app.compose(window, String::new())) == Some(true) {
                return 0;
            }
            // SAFETY: the arguments as the system passed them.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_MOUSEWHEEL => {
            // Screen pixels, signed, and the wheel's turn in the high word of `wParam`.
            let mut at = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            let delta = f64::from((wparam >> 16) as u16 as i16);
            // SAFETY: an island window; `at` outlives the call.
            unsafe { ScreenToClient(window, &mut at) };
            with_app(|app| app.wheel(window, (at.x, at.y), delta));
            0
        }
        WM_ACTIVATE if (wparam & 0xFFFF) as u32 == WA_INACTIVE => {
            with_app(|app| app.deactivated(window));
            0
        }
        WM_TIMER if wparam == TICK => {
            with_app(|app| app.dirty = true);
            0
        }
        WM_TIMER if wparam >= THROTTLES => {
            with_app(|app| app.throttled(wparam));
            0
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_MOUSELEAVE => {
            // Client pixels, signed: `GET_X_LPARAM` and `GET_Y_LPARAM`.
            let at = (i32::from(lparam as i16), i32::from((lparam >> 16) as i16));
            // SAFETY: an island window; a drag keeps the pointer until the button goes up.
            unsafe {
                match message {
                    WM_MOUSEMOVE => {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: window,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut track);
                    }
                    WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                        SetCapture(window);
                        // A click ends a composition: the IME drops it, and the field shows its
                        // text again before the click places the caret.
                        let ime = ImmGetContext(window);
                        if !ime.is_null() {
                            ImmNotifyIME(ime, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                            ImmReleaseContext(window, ime);
                        }
                    }
                    WM_LBUTTONUP => {
                        ReleaseCapture();
                    }
                    _ => {}
                }
            }
            with_app(|app| app.mouse(window, message, at));
            open_menu();
            0
        }
        WM_ACCESS => {
            // SAFETY: `Actions::do_action` boxed it and gave it up.
            let request = unsafe { Box::from_raw(lparam as *mut ActionRequest) };
            with_app(|app| app.access(window, &request));
            open_menu();
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            with_app(|app| app.focus_changed(window, message == WM_SETFOCUS));
            // SAFETY: the arguments as the system passed them.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_GETOBJECT => {
            // Out of the app: answering may send `WM_GETOBJECT` again.
            match with_app(|app| app.get_object(window, wparam, lparam)).flatten() {
                Some(result) => result.into().0,
                // SAFETY: the arguments as the system passed them.
                None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
            }
        }
        _ => {
            let area = (message == WM_SETTINGCHANGE && lparam != 0)
                // SAFETY: `WM_SETTINGCHANGE`'s `lParam`, when set, is a NUL-terminated name.
                .then(|| unsafe { wide_str(lparam as *const u16) });
            with_app(|app| {
                if message == app.taskbar_created {
                    app.tray.add();
                }
                let first = app.windows[0] == window;
                if let Some(change) = change(message, wparam, area.as_deref(), first) {
                    app.changed(change);
                }
            });
            // SAFETY: the arguments as the system passed them.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
    }
}

/// A NUL-terminated UTF-16 string.
///
/// # Safety
/// `p` points to one.
unsafe fn wide_str(p: *const u16) -> String {
    // SAFETY: the caller's.
    unsafe {
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(slice::from_raw_parts(p, len))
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
    canvas: Canvas,
}

/// A window's composition surface, the size of its strip, and what keeps it on screen.
struct Surface {
    surface: IDCompositionSurface,
    scale: f64,
    width: u32,
    height: u32,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual2,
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
            let canvas = Canvas::new(&factory, &d2d)?;
            Ok(Self {
                factory,
                device,
                canvas,
            })
        }
    }

    fn surface(&self, monitor: &Monitor, window: HWND) -> windows::core::Result<Surface> {
        // SAFETY: COM calls on this thread; `window` is alive until it is destroyed, after the
        // surface is dropped.
        unsafe {
            let target = self.device.CreateTargetForHwnd(ComWindow(window), true)?;
            let visual = self.device.CreateVisual()?;
            target.SetRoot(&visual)?;
            let (surface, width, height) = self.content(monitor, &visual)?;
            Ok(Surface {
                surface,
                scale: monitor.display_info().scale(),
                width,
                height,
                _target: target,
                visual,
            })
        }
    }

    /// A new surface for a window whose monitor changed: its strip's size, at its scale.
    fn resize(&self, s: &mut Surface, monitor: &Monitor) -> windows::core::Result<()> {
        (s.surface, s.width, s.height) = self.content(monitor, &s.visual)?;
        s.scale = monitor.display_info().scale();
        Ok(())
    }

    /// A surface the size of `monitor`'s strip, shown by `visual`.
    fn content(
        &self,
        monitor: &Monitor,
        visual: &IDCompositionVisual2,
    ) -> windows::core::Result<(IDCompositionSurface, u32, u32)> {
        let strip = monitor.strip();
        let (width, height) = (
            (strip.right - strip.left) as u32,
            (strip.bottom - strip.top) as u32,
        );
        // SAFETY: COM calls on this thread.
        unsafe {
            let surface = self.device.CreateSurface(
                width,
                height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?;
            visual.SetContent(&surface)?;
            Ok((surface, width, height))
        }
    }

    /// Clears the surface, fills and strokes each layer's shape back to front, then draws `slots`,
    /// in points at the monitor's scale.
    fn draw(
        &self,
        s: &Surface,
        layers: &[Layer],
        slots: impl FnOnce(&ID2D1DeviceContext) -> windows::core::Result<()>,
    ) -> windows::core::Result<()> {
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
            slots(&dc)?;
            dc.PopAxisAlignedClip();
            s.surface.EndDraw()
        }
    }

    /// The layer's shape: its shadow (only the expanded panel casts one), fill and border.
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
            if let Some(shadow) = layer.look.shadow {
                self.canvas.shadow(
                    dc,
                    &path.cast()?,
                    shadow.radius,
                    shadow.opacity * layer.opacity,
                )?;
            }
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
    let [r, g, b, a] = c.components(opacity);
    D2D1_COLOR_F {
        r: r as f32,
        g: g as f32,
        b: b as f32,
        a: a as f32,
    }
}

/// What a frame's trees are drawn with on one display.
struct Frame<'a> {
    canvas: &'a Canvas,
    trees: &'a Trees,
    images: &'a ImageStore<(ID2D1Bitmap, Size)>,
    formatter: &'a Icu,
    /// The host's own text: what the page dots and a `Sparkline` read.
    text: &'a HostText,
    /// The wall clock, epoch seconds, for `DateText`.
    now: f64,
    /// Since the notch started showing what it shows.
    elapsed: f64,
    reduce_motion: bool,
    right_to_left: bool,
    scale: f64,
    /// How long the caret shows, then hides; none when it holds still.
    blink: Option<f64>,
    /// After how long the caret stops blinking, shown; none: never.
    blink_timeout: Option<f64>,
    /// Since the caret last moved.
    caret_age: f64,
}

/// What drawing a display's trees left to do.
#[derive(Default)]
struct Drawn {
    moving: bool,
    tick: Option<f64>,
    access: Option<TreeUpdate>,
    /// Where the expanded slot's tree went, its lists scrolled.
    arranged: Option<Arranged>,
    /// The focused text field's caret, in points.
    caret: Option<Rect>,
    /// The open panel's frame, when page dots were drawn under it.
    panel: Option<Rect>,
}

/// What a display's expanded slot shows beyond its tree: the controls' values and focus, the
/// lists' scroll, the page dots, and an alert's text for Narrator.
struct Expanded<'a> {
    shown: Option<&'a RenderNode>,
    focus: Option<&'a [Identity]>,
    controls: Option<&'a mut Controls>,
    scrolls: Option<&'a mut Scrolls>,
    dots: Option<&'a PageDots>,
    announcement: Option<(&'a str, u64)>,
}

impl Frame<'_> {
    /// The trees `visible` names, in the slots of `look` (spec §9.1): each compact slot clipped to
    /// its box (§10.5), the expanded slot to the shape's frame with its lists scrolled and the
    /// focused text field's caret; the page dots under the open panel.
    fn slots(
        &self,
        dc: &ID2D1DeviceContext,
        look: &NotchLook,
        visible: &VisiblePlugins,
        mut extra: Expanded,
    ) -> windows::core::Result<Drawn> {
        let content = self.trees.content(visible);
        let boxes = SlotBoxes::new(look);
        let mut drawn = Drawn::default();
        let mut expanded = None;
        let slots = [
            (
                content.compact_leading,
                boxes.compact_leading,
                SlotBoxes::COMPACT_LEADING,
                true,
            ),
            (
                content.compact_trailing,
                boxes.compact_trailing,
                SlotBoxes::COMPACT_TRAILING,
                true,
            ),
            (
                content.expanded,
                boxes.expanded,
                SlotBoxes::expanded_placement(self.right_to_left),
                false,
            ),
        ];
        for (slot, area, placement, compact) in slots {
            let Some(mut slot) = slot else { continue };
            if let (false, Some(tree)) = (compact, extra.shown) {
                slot.tree = tree;
            }
            let shown = slot;
            let size = |src: &str| self.images.image(shown.plugin, src).map(|(_, size)| *size);
            let measure = Measurer {
                canvas: self.canvas,
                images: &size,
            };
            let mut arranged = Arranger::new(&measure, self.formatter, self.now).arrange(
                shown.tree,
                area,
                placement,
                self.right_to_left,
            );
            if let (false, Some(scrolls)) = (compact, extra.scrolls.as_deref_mut()) {
                scrolls.apply(shown.tree, &mut arranged);
            }
            let painting = Painter {
                measure: &measure,
                formatter: self.formatter,
                now: self.now,
                elapsed: self.elapsed,
                reduce_motion: self.reduce_motion,
                right_to_left: self.right_to_left,
            }
            .paint(shown.tree, &arranged);
            drawn.moving |= painting.moving;
            drawn.tick = match (drawn.tick, painting.tick) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let mut ops = painting.ops;
            if let (false, Some(scrolls)) = (compact, extra.scrolls.as_deref()) {
                ops.extend(scrolls.indicators(self.right_to_left));
            }
            let caret = extra
                .controls
                .as_deref_mut()
                .filter(|_| !compact)
                .and_then(|c| c.caret(shown.tree, &arranged, &measure, self.right_to_left));
            if let Some(caret) = caret {
                caret.scroll(&mut ops);
                let (on, next) = caret_blink(self.caret_age, self.blink, self.blink_timeout);
                let mut caret_ops = caret.ops();
                if !on {
                    // The caret is the last; the selection stays.
                    caret_ops.pop();
                }
                ops.extend(caret_ops);
                drawn.tick = match (drawn.tick, next) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                drawn.caret = Some(caret.rect);
            }
            direct2d::push_clip(dc, if compact { area } else { look.shape.frame() });
            let bitmap = |src: &str| self.images.image(shown.plugin, src).map(|(b, _)| b.clone());
            let result = self.canvas.draw(dc, &ops, &bitmap);
            // SAFETY: pushed above, inside the surface's BeginDraw.
            unsafe { dc.PopAxisAlignedClip() };
            result?;
            if !compact {
                expanded = Some((shown.tree, arranged));
            }
        }
        let summary = RenderNode::compact_summary(
            content.compact_leading.map(|s| s.tree),
            content.compact_trailing.map(|s| s.tree),
            self.formatter,
            self.now,
        );
        let (l, t) = (boxes.compact_leading, boxes.compact_trailing);
        let around = Rect::new(l.x, l.y, t.max_x() - l.x, l.height.max(t.height));
        if let Some(dots) = extra.dots {
            let panel = look.shape.frame();
            self.canvas.draw(dc, &dots.ops(panel), &|_| None)?;
            drawn.panel = Some(panel);
        }
        drawn.access = Some(access::tree(
            &Island {
                compact: summary.map(|s| (s, around)),
                expanded: expanded.as_ref().map(|(tree, arranged)| (*tree, arranged)),
                focus: extra.focus,
                scale: self.scale,
                dots: extra.dots.zip(drawn.panel),
                announcement: extra.announcement,
                selection: extra.controls.as_deref().and_then(Controls::text_selection),
            },
            self.formatter,
            self.text,
            self.now,
        ));
        drawn.arranged = expanded.map(|(_, arranged)| arranged);
        Ok(drawn)
    }
}

/// An island window's UI Automation adapter: its tree is built on the first `WM_GETOBJECT`.
fn adapter(window: HWND) -> Adapter {
    Adapter::new(
        accesskit_windows::HWND(window.cast()),
        false,
        Actions {
            window: window as usize,
        },
    )
}

/// The tree an adapter starts with.
struct Initial(Option<TreeUpdate>);

impl ActivationHandler for Initial {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.take()
    }
}

/// Narrator's actions, which come on UI Automation's threads: posted to the island window they are
/// for, as the ports' calls are.
struct Actions {
    window: usize,
}

impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        let request = Box::into_raw(Box::new(request));
        // SAFETY: the window's procedure takes the box back; if the post fails, it is freed here.
        unsafe {
            if PostMessageW(self.window as HWND, WM_ACCESS, 0, request as LPARAM) == 0 {
                drop(Box::from_raw(request));
            }
        }
    }
}

/// Shows a menu's popup and waits for the user's choice: outside the app, as the popup runs a
/// modal loop that handles the windows' messages.
fn show_menu(ask: &MenuAsk) -> Option<usize> {
    // SAFETY: a menu made, shown and destroyed here, owned by an island window.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (i, (label, enabled)) in ask.items.iter().enumerate() {
            let label: Vec<u16> = label.encode_utf16().chain([0]).collect();
            let flags = if *enabled {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            };
            AppendMenuW(menu, flags, i + 1, label.as_ptr());
        }
        // The popup closes on a click outside it only while its owner is the foreground window.
        SetForegroundWindow(ask.window);
        let chosen = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            ask.at.x,
            ask.at.y,
            ask.window,
            ptr::null(),
        );
        PostMessageW(ask.window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        usize::try_from(chosen).ok()?.checked_sub(1)
    }
}

/// The icon's event: a click, the keyboard or its context menu opens the menu, where it says.
fn tray_event(window: HWND, wparam: WPARAM, lparam: LPARAM) {
    let event = (lparam & 0xFFFF) as u32;
    if !matches!(event, WM_CONTEXTMENU | NIN_SELECT | NIN_KEYSELECT) {
        return;
    }
    // `GET_X_LPARAM` and `GET_Y_LPARAM` of `wParam`: screen pixels, signed.
    let at = POINT {
        x: i32::from(wparam as i16),
        y: i32::from((wparam >> 16) as i16),
    };
    let Some(entries) = with_app(|app| app.menu_entries()) else {
        return;
    };
    let chosen = dialogs::tray_menu(window, &entries, at);
    if let Some((_, item)) = chosen.and_then(|i| entries.into_iter().nth(i)) {
        menu_chosen(window, item);
    }
}

/// Does what the menu's `item` says, its dialogs outside the app.
fn menu_chosen(window: HWND, item: MenuItem) {
    match item {
        MenuItem::Settings => {
            with_app(App::open_settings);
        }
        MenuItem::InstallPlugin => {
            if let Some(kind) = with_app(|app| app.text.say("package-filter")) {
                let files = dialogs::choose_packages(window, &kind);
                with_app(|app| app.open_packages(files));
            }
        }
        MenuItem::EnablePlugin => {
            with_app(|app| app.offer_bundled());
        }
        MenuItem::About => {
            let about = with_app(|app| {
                let version = app.mode.version(env!("CARGO_PKG_VERSION"));
                let version = Message::new("about-version").arg("version", version);
                (app.mode.name().to_owned(), app.text.render(&version))
            });
            if let Some((name, message)) = about {
                dialogs::about(window, &name, &message);
            }
        }
        // SAFETY: no handles.
        MenuItem::Quit => unsafe { PostQuitMessage(0) },
        item => {
            if let Some(command) = item.command() {
                with_app(|app| app.run(command));
            }
        }
    }
}

/// Asks the uninstall question Settings asked for, if it did, outside the app.
fn ask_uninstall() {
    let ask = with_app(|app| {
        let question = app.ask_uninstall.take()?;
        let detail = app.text.say("settings-uninstall-detail");
        Some((app.dialog_owner(), question, detail))
    });
    if let Some((owner, question, detail)) = ask.flatten() {
        let confirmed = dialogs::confirm(owner, &question, &detail);
        with_app(|app| app.uninstall_answered(confirmed));
    }
}

/// Shows the onboarding the settings asked for, if they did, outside the app (spec §15.6).
fn welcome() {
    let ask = with_app(|app| {
        let intro = app.text.say("onboarding-intro");
        let focus = app.text.say("onboarding-focus");
        let title = app.text.say("onboarding-title");
        mem::take(&mut app.welcome)
            .then(|| (app.dialog_owner(), title, format!("{intro}\n\n{focus}")))
    });
    if let Some((owner, title, message)) = ask.flatten() {
        dialogs::about(owner, &title, &message);
        with_app(App::got_it);
    }
}

/// Opens the menu a control asked for, if one did, outside the app.
fn open_menu() {
    if let Some(ask) = with_app(|app| app.menu.take()).flatten() {
        let item = show_menu(&ask);
        with_app(|app| app.chosen(&ask.display, &ask.path, item));
    }
}
