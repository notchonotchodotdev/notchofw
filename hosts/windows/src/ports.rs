//! The host ports' Win32 side (spec §6, ADR 0025): the core calls the ports on its own thread,
//! which must not wait, so each posts its call to the UI thread, which owns every window. Raw
//! system calls only (spec §3.3): notcho-hostkit decides which URLs open (`urls`), what a notice
//! says (`notices`), and what the permission prompt shows and answers (`prompts`). The
//! notification-area icon is here too: the notices' toasts come from it, and its menu is the app's
//! (`shell`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{io, mem, ptr};

use notcho_ffi::{
    Clipboard, DeveloperEvents, HandoffEvents, LogFile, LogLevel, LogPort, Notice, Notifier,
    PermissionPrompt, PermissionPrompter, PluginsObserver, Presenter, SettingsObserver, Severity,
    UrlOpener,
};
use notcho_hostkit::developer_settings::DevSession;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::login::LoginItem;
use notcho_hostkit::notices::{NoticeText, fit_utf16};
use notcho_hostkit::prompts::{PermissionSheet, PromptRequest};
use notcho_hostkit::urls::openable_url;
use notcho_protocol::permission::{Replaces, Signer};
use notcho_protocol::wire;
use notcho_windows::resources::ICON_ID;
use notcho_windows::{Hotkey, RUN_KEY, run_command, starts_exe, typed};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError, GlobalFree, HANDLE, HWND, LPARAM, LRESULT,
    RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateFontIndirectW, DT_CALCRECT, DT_WORDBREAK, DeleteObject, DrawTextW, GetDC,
    HBRUSH, HFONT, ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyboardLayout, MAPVK_VK_TO_VSC, MapVirtualKeyExW, RegisterHotKey,
    ToUnicodeEx, UnregisterHotKey,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_TIP, NIIF_ERROR, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
};
use windows_sys::Win32::UI::Shell::{NIF_MESSAGE, NIM_SETVERSION, NOTIFYICON_VERSION_4};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON,
    CreateIconFromResourceEx, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    GetPropW, GetSystemMetrics, HICON, IDCANCEL, IDI_APPLICATION, IDOK, LR_DEFAULTCOLOR, LoadIconW,
    NONCLIENTMETRICSW, PostMessageW, RegisterClassW, RemovePropW, SM_CXSMICON, SM_CYSMICON,
    SPI_GETNONCLIENTMETRICS, SPI_GETWORKAREA, SW_SHOW, SW_SHOWNORMAL, SendMessageW,
    SetForegroundWindow, SetPropW, ShowWindow, SystemParametersInfoW, WM_CLOSE, WM_COMMAND,
    WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_CONTROLPARENT, WS_EX_DLGMODALFRAME,
    WS_EX_TOPMOST, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

/// A port call posted to the UI thread; its `LPARAM` owns a boxed `Call`.
pub const WM_PORT: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP;
/// The notification-area icon's events, to the first island window (`WM_PORT + 1` is the shell's).
pub const WM_TRAY: u32 = WM_PORT + 2;

/// What a port asks of the UI thread, in the order the core called.
pub enum Call {
    State(String),
    Render(String),
    /// A plugin's decoded image: its plugin, `src`, width, height and RGBA pixels.
    Image(String, String, u32, u32, Vec<u8>),
    ForgetImages(String),
    ReadClipboard(u64),
    WriteClipboard(String),
    OpenUrl(String),
    Prompt(PromptRequest),
    DismissPrompt(u64),
    /// A notice, its text made on the window's thread (`notice_text`), which has the host's.
    Notice(Notice),
    /// A control of the prompt `id` was pressed, or its window closed (`IDCANCEL`).
    PromptCommand(u64, u16),
    /// The settings the core reports, every one of them, as JSON.
    Settings(String),
    /// The installed plugins the core reports, as JSON.
    Plugins(String),
    /// The in-app store the core reports, as JSON.
    Store(String),
    /// The text of Settings' search field, which the user changed.
    SettingsTyped(String),
    /// A control of the Settings window was pressed: its rows' generation and its row.
    SettingsRow(u64, usize),
    SettingsClosed,
    /// Files the user opened to install: dropped on the Settings window.
    Opened(Vec<String>),
    /// The app hosts the notch now (it draws), or no longer does (spec §15.8).
    Hosting(bool),
    /// A developer session's first load of a plugin, to approve (spec §13.4).
    DeveloperAsked(DevSession),
    /// A developer session closed: its id.
    DeveloperEnded(String),
    /// The developer connection's listener didn't start: why.
    DeveloperFailed(String),
}

/// The host ports: each call goes to the UI thread through the first island window's queue.
pub struct Ports {
    /// The window whose procedure takes the calls, as an address: a handle is not `Send`.
    pub window: usize,
    /// The rotating log file, which takes lines from any thread.
    pub log: Arc<LogFile>,
}

impl Ports {
    fn post(&self, call: Call) {
        post(self.window as HWND, call);
    }
}

pub fn post(window: HWND, call: Call) {
    let call = Box::into_raw(Box::new(call));
    // SAFETY: on failure nothing took the box, so it is freed here.
    unsafe {
        if PostMessageW(window, WM_PORT, 0, call as LPARAM) == 0 {
            drop(Box::from_raw(call));
            // not localized: stderr
            eprintln!("notcho: a port call was dropped: the UI thread's queue is full");
        }
    }
}

impl Presenter for Ports {
    fn apply_state(&self, frame: String) {
        self.post(Call::State(frame));
    }
    fn render(&self, frame: String) {
        self.post(Call::Render(frame));
    }
    fn image(&self, plugin: String, src: String, width: u32, height: u32, rgba: Vec<u8>) {
        self.post(Call::Image(plugin, src, width, height, rgba));
    }
    fn forget_images(&self, plugin: String) {
        self.post(Call::ForgetImages(plugin));
    }
}

impl Clipboard for Ports {
    fn read_text(&self, request_id: u64) {
        self.post(Call::ReadClipboard(request_id));
    }
    fn write_text(&self, text: String) {
        self.post(Call::WriteClipboard(text));
    }
}

impl UrlOpener for Ports {
    fn open_url(&self, url: String) {
        if openable_url(&url).is_some() {
            self.post(Call::OpenUrl(url));
        } else {
            // not localized: stderr
            eprintln!("notcho: a URL that isn't https: or mailto: wasn't opened");
        }
    }
}

impl PermissionPrompter for Ports {
    fn prompt(&self, r: PermissionPrompt) {
        self.post(Call::Prompt(PromptRequest {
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
        }));
    }
    fn dismiss(&self, request_id: u64) {
        self.post(Call::DismissPrompt(request_id));
    }
}

impl Notifier for Ports {
    fn notify(&self, notice: Notice) {
        self.post(Call::Notice(notice));
    }
}

/// What `notice` shows, in the host's text.
pub fn notice_text(notice: &Notice, text: &HostText) -> NoticeText {
    let severity = match notice.severity {
        Severity::Info => wire::Severity::Info,
        Severity::Warning => wire::Severity::Warning,
        Severity::Error => wire::Severity::Error,
    };
    NoticeText::new(severity, notice.plugin.as_deref(), &notice.message, text)
}

/// The hosting handoff (spec §15.8): whether the app draws, and the notices a guest shows as its
/// own. An app older than the other app sharing the notch shows the notice alone: the Windows
/// host has no updater yet.
impl HandoffEvents for Ports {
    fn hosting(&self, hosting: bool) {
        self.post(Call::Hosting(hosting));
    }
    fn notice(&self, notice: Notice) {
        self.notify(notice);
    }
    fn outdated(&self, notice: Notice) {
        self.notify(notice);
    }
}

impl SettingsObserver for Ports {
    fn settings_changed(&self, settings: String) {
        self.post(Call::Settings(settings));
    }
}

impl PluginsObserver for Ports {
    fn plugins_changed(&self, plugins: String) {
        self.post(Call::Plugins(plugins));
    }

    fn store_changed(&self, store: String) {
        self.post(Call::Store(store));
    }
}

impl DeveloperEvents for Ports {
    fn asked(&self, session: String, plugin: String, name: String) {
        self.post(Call::DeveloperAsked(DevSession {
            id: session,
            plugin,
            name,
        }));
    }
    fn ended(&self, session: String) {
        self.post(Call::DeveloperEnded(session));
    }
}

impl LogPort for Ports {
    fn log(&self, level: LogLevel, plugin: Option<String>, message: String) {
        if level != LogLevel::Debug {
            self.log.log(level, plugin.clone(), message.clone());
        }
        // not localized: stderr
        eprintln!(
            "{level:?} {}: {message}",
            plugin.as_deref().unwrap_or("notcho")
        );
    }
}

/// Launch at login (spec §15.6): the value named for the app's id under the user's Run key
/// (`notcho_windows::RUN_KEY`), starting its executable.
pub struct RunKey {
    name: Vec<u16>,
    exe: PathBuf,
    command: Vec<u16>,
}

impl RunKey {
    pub fn new(id: &str, exe: &Path) -> Self {
        Self {
            name: wide(id),
            exe: exe.to_owned(),
            command: wide(&run_command(exe)),
        }
    }

    /// The value's text; none when it is missing or not a string.
    fn value(&self) -> Option<String> {
        let key = wide(RUN_KEY);
        let read = |buffer: *mut u16, bytes: &mut u32| {
            // SAFETY: NUL-terminated strings that outlive the call; `buffer` is null or holds
            // `bytes` bytes.
            unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    self.name.as_ptr(),
                    RRF_RT_REG_SZ,
                    ptr::null_mut(),
                    buffer.cast(),
                    bytes,
                )
            }
        };
        let mut bytes = 0;
        if read(ptr::null_mut(), &mut bytes) != ERROR_SUCCESS {
            return None;
        }
        let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
        if read(buffer.as_mut_ptr(), &mut bytes) != ERROR_SUCCESS {
            return None;
        }
        buffer.truncate(bytes as usize / 2);
        Some(
            String::from_utf16_lossy(&buffer)
                .trim_end_matches('\0')
                .to_owned(),
        )
    }
}

impl LoginItem for RunKey {
    /// On only while the value starts this executable (`notcho_windows::starts_exe`).
    fn is_on(&self) -> bool {
        self.value()
            .is_some_and(|value| starts_exe(&value, &self.exe))
    }

    /// Writes the value, making the key if it is missing, or deletes it (already gone is off).
    fn set(&self, on: bool) -> io::Result<()> {
        let key = wide(RUN_KEY);
        // SAFETY: NUL-terminated strings and the command's bytes, NUL included, outlive the call.
        let done = unsafe {
            if on {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    self.name.as_ptr(),
                    REG_SZ,
                    self.command.as_ptr().cast(),
                    (self.command.len() * mem::size_of::<u16>()) as u32,
                )
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), self.name.as_ptr())
            }
        };
        match done {
            ERROR_SUCCESS => Ok(()),
            ERROR_FILE_NOT_FOUND if !on => Ok(()),
            error => Err(io::Error::from_raw_os_error(error as i32)),
        }
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The clipboard's text, or `None` when it holds none or another app has it open.
pub fn read_clipboard(owner: HWND) -> Option<String> {
    // SAFETY: the clipboard is open between the calls; the locked memory is read within its
    // `GlobalSize`, up to its first NUL.
    unsafe {
        if OpenClipboard(owner) == 0 {
            return None;
        }
        let handle = GetClipboardData(u32::from(CF_UNICODETEXT));
        let units = if handle.is_null() {
            ptr::null()
        } else {
            GlobalLock(handle).cast::<u16>().cast_const()
        };
        let text = (!units.is_null()).then(|| {
            let all = std::slice::from_raw_parts(units, GlobalSize(handle) / 2);
            let len = all.iter().position(|&u| u == 0).unwrap_or(all.len());
            String::from_utf16_lossy(&all[..len])
        });
        if !units.is_null() {
            GlobalUnlock(handle);
        }
        CloseClipboard();
        text
    }
}

/// Puts `text` on the clipboard as Unicode text.
pub fn write_clipboard(owner: HWND, text: &str) {
    let units = wide(text);
    // SAFETY: the clipboard is open between the calls; the memory holds `units` and, once
    // `SetClipboardData` takes it, belongs to the system.
    let written = unsafe {
        if OpenClipboard(owner) == 0 {
            false
        } else {
            EmptyClipboard();
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
            let target = if memory.is_null() {
                ptr::null_mut()
            } else {
                GlobalLock(memory).cast::<u16>()
            };
            let set = !target.is_null() && {
                ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
                GlobalUnlock(memory);
                !SetClipboardData(u32::from(CF_UNICODETEXT), memory).is_null()
            };
            if !set && !memory.is_null() {
                GlobalFree(memory);
            }
            CloseClipboard();
            set
        }
    };
    if !written {
        // not localized: stderr
        eprintln!("notcho: the clipboard wasn't written: another app has it open");
    }
}

/// Opens an `https:` or `mailto:` URL in the user's browser or mail app.
pub fn open_url(url: &str) {
    let (verb, file) = (wide("open"), wide(url));
    // SAFETY: the strings outlive the call; COM is initialized on this thread.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // It returns a value above 32 on success.
    if result as isize <= 32 {
        // not localized: stderr
        eprintln!("notcho: a URL wasn't opened: {}", result as isize);
    }
}

/// Whether `hotkey` types a character on this thread's keyboard layout, as AltGr+key.
pub fn types_text(hotkey: Hotkey) -> bool {
    let Some(state) = hotkey.altgr_state() else {
        return false;
    };
    let mut text = [0u16; 8];
    // SAFETY: the state and buffer outlive the calls, the buffer's length is its own; flag 4
    // leaves the keyboard's dead-key state as it was (Windows 10 1607 and later).
    let count = unsafe {
        let layout = GetKeyboardLayout(0);
        let scan = MapVirtualKeyExW(hotkey.key, MAPVK_VK_TO_VSC, layout);
        ToUnicodeEx(
            hotkey.key,
            scan,
            state.as_ptr(),
            text.as_mut_ptr(),
            8,
            4,
            layout,
        )
    };
    // A dead key gives its accent as a negative count.
    let count = usize::try_from(count.unsigned_abs()).unwrap_or(0);
    typed(&text[..count.min(text.len())])
}

/// Our one hotkey's id.
const HOTKEY: i32 = 1;

/// Replaces the global hotkey on `window`, whose queue gets its `WM_HOTKEY`, with `hotkey`, or
/// with none. The old one goes first, so a conflict leaves none; `Err` holds `GetLastError`.
pub fn set_hotkey(window: HWND, hotkey: Option<Hotkey>) -> Result<(), u32> {
    // SAFETY: `window` is the first island window, alive until the process ends; unregistering
    // a hotkey not registered only fails.
    unsafe {
        UnregisterHotKey(window, HOTKEY);
        let Some(h) = hotkey else { return Ok(()) };
        if RegisterHotKey(window, HOTKEY, h.modifiers, h.key) == 0 {
            return Err(GetLastError());
        }
    }
    Ok(())
}

/// The notification-area icon: the app's menu opens from it, and the notices show as toasts from
/// it. Removed when dropped.
pub struct Tray {
    window: HWND,
    /// The tooltip: the app's name.
    name: String,
    /// A standalone app's icon (`icon.png` beside its executable), else the executable's own.
    icon: HICON,
}

/// `NIN_SELECT | NINF_KEY`: the icon chosen with the keyboard.
pub const NIN_KEYSELECT: u32 = windows_sys::Win32::UI::Shell::NIN_SELECT | 1;

fn fill(to: &mut [u16], text: &str) {
    let units = fit_utf16(text, to.len());
    to[..units.len()].copy_from_slice(&units);
}

impl Tray {
    /// Adds the icon of the app `name`, whose executable is in `folder`; its events come to
    /// `window` as `WM_TRAY`.
    pub fn new(window: HWND, name: &str, folder: &Path) -> Self {
        let tray = Self {
            window,
            name: name.to_owned(),
            icon: app_icon(&folder.join("icon.png")),
        };
        tray.add();
        tray
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            ..Default::default()
        }
    }

    /// Adds the icon, at launch and again when Explorer restarts (`TaskbarCreated`), with the
    /// events of version 4: the keyboard's too, and where to open the menu.
    pub fn add(&self) {
        let mut data = self.data();
        data.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
        data.uCallbackMessage = WM_TRAY;
        fill(&mut data.szTip, &self.name);
        // SAFETY: `data` is a NOTIFYICONDATAW, as its cbSize says; the icon is the app's, the
        // executable's own (its resource `ICON_ID`) or the system's.
        unsafe {
            data.hIcon = if self.icon.is_null() {
                let own = LoadIconW(
                    GetModuleHandleW(ptr::null()),
                    ptr::without_provenance(usize::from(ICON_ID)),
                );
                if own.is_null() {
                    LoadIconW(ptr::null_mut(), IDI_APPLICATION)
                } else {
                    own
                }
            } else {
                self.icon
            };
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                // not localized: stderr
                eprintln!("notcho: the notification-area icon wasn't added");
                return;
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    }

    pub fn notify(&mut self, text: &NoticeText, severity: Severity) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = match severity {
            Severity::Info => NIIF_INFO,
            Severity::Warning => NIIF_WARNING,
            Severity::Error => NIIF_ERROR,
        };
        fill(&mut data.szInfoTitle, &text.title);
        fill(&mut data.szInfo, &text.body);
        // SAFETY: `data` is a NOTIFYICONDATAW, as its cbSize says.
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } == 0 {
            // not localized: stderr; the notice is in the log already
            eprintln!("notcho: a notice wasn't shown");
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: `data` names the icon `add` added; removing one not added only fails. The
        // app's icon was made by `app_icon`, and isn't used after.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.data());
            if !self.icon.is_null() {
                DestroyIcon(self.icon);
            }
        }
    }
}

/// The PNG at `path` as a small icon (icon images may be PNG since Windows Vista); null when there
/// is none or it can't be read, for the system's.
fn app_icon(path: &Path) -> HICON {
    let Ok(png) = std::fs::read(path) else {
        return ptr::null_mut();
    };
    let Ok(size) = u32::try_from(png.len()) else {
        return ptr::null_mut();
    };
    // SAFETY: `png` outlives the call, which copies the image; 0x30000 is the icon format's version.
    unsafe {
        CreateIconFromResourceEx(
            png.as_ptr(),
            size,
            1,
            0x0003_0000,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )
    }
}

/// The permission prompt's controls: the confirming button is `IDOK`, cancelling `IDCANCEL`.
const ACKNOWLEDGEMENT: u16 = 100;
/// The prompt window's property holding its prompt's id, which its commands carry.
const PROMPT_ID: &str = "notcho prompt id";
const FIRST_CHOICE: u16 = 200;
/// `BST_CHECKED`, a checkbox's ticked state.
const CHECKED: LRESULT = 1;

/// The permission prompt shown: a topmost window with a checkbox per permission, modeless so the
/// notches keep moving. Its controls post their presses to `owner` as `Call::PromptCommand`.
pub struct PromptWindow {
    pub window: HWND,
    sheet: PermissionSheet,
    choices: Vec<HWND>,
    acknowledgement: Option<HWND>,
    confirm: HWND,
    font: HFONT,
}

impl PromptWindow {
    /// Shows `sheet`, the prompt `id`, centred on the primary monitor's work area at `scale`.
    pub fn open(
        id: u64,
        sheet: PermissionSheet,
        owner: HWND,
        scale: f64,
        cancel: &str,
    ) -> Option<Self> {
        let dpi = (scale * 96.0).round() as u32;
        let px = |dips: i32| (f64::from(dips) * scale).round() as i32;
        let (margin, row, width) = (px(16), px(24), px(420));
        let class = wide("notcho prompt");
        let style = WS_CAPTION | WS_SYSMENU;
        let ex_style = WS_EX_TOPMOST | WS_EX_CONTROLPARENT | WS_EX_DLGMODALFRAME;
        // SAFETY: the strings and structures outlive the calls; `procedure` is a valid window
        // procedure; every handle made here is the window's or freed in `close`.
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            // A second prompt finds the class already registered.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                hbrBackground: (COLOR_BTNFACE + 1) as usize as HBRUSH,
                ..Default::default()
            });
            let font = message_font(dpi);
            // The message wraps to the window's width; measure how tall it is.
            let message = wide(&sheet.message);
            let mut bounds = RECT {
                right: width - 2 * margin,
                ..Default::default()
            };
            let dc = GetDC(ptr::null_mut());
            let previous = SelectObject(dc, font);
            DrawTextW(
                dc,
                message.as_ptr(),
                -1,
                &mut bounds,
                DT_CALCRECT | DT_WORDBREAK,
            );
            SelectObject(dc, previous);
            ReleaseDC(ptr::null_mut(), dc);
            let rows = sheet.choices.len() + usize::from(sheet.acknowledgement.is_some());
            let buttons_top = margin + bounds.bottom + margin + rows as i32 * row + margin;
            let mut frame = RECT {
                right: width,
                bottom: buttons_top + px(28) + margin,
                ..Default::default()
            };
            AdjustWindowRectExForDpi(&mut frame, style, 0, ex_style, dpi);
            let mut work = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work).cast(), 0);
            let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
            let title = wide(&sheet.title);
            let window = CreateWindowExW(
                ex_style,
                class.as_ptr(),
                title.as_ptr(),
                style,
                work.left + (work.right - work.left - w) / 2,
                work.top + (work.bottom - work.top - h) / 2,
                w,
                h,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            if window.is_null() {
                DeleteObject(font);
                return None;
            }
            // Where the controls post their presses.
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
                window,
                windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                owner as isize,
            );
            // Prompt ids are the core's request ids, which fit a pointer on 64-bit Windows.
            SetPropW(window, wide(PROMPT_ID).as_ptr(), id as usize as HANDLE);
            let control = |class: &str, text: &str, style: u32, id: u16, x, y, w, h| {
                let (class, text) = (wide(class), wide(text));
                let handle = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    text.as_ptr(),
                    WS_CHILD | WS_VISIBLE | style,
                    x,
                    y,
                    w,
                    h,
                    window,
                    usize::from(id) as _,
                    instance,
                    ptr::null(),
                );
                SendMessageW(handle, WM_SETFONT, font as WPARAM, 0);
                handle
            };
            let inner = width - 2 * margin;
            control(
                "STATIC",
                &sheet.message,
                0,
                0,
                margin,
                margin,
                inner,
                bounds.bottom,
            );
            let mut y = margin + bounds.bottom + margin;
            let mut choices = Vec::new();
            for (i, choice) in sheet.choices.iter().enumerate() {
                let checkbox = BS_AUTOCHECKBOX as u32 | WS_TABSTOP;
                let id = FIRST_CHOICE + i as u16;
                let handle = control("BUTTON", &choice.label, checkbox, id, margin, y, inner, row);
                SendMessageW(handle, BM_SETCHECK, WPARAM::from(choice.checked), 0);
                choices.push(handle);
                y += row;
            }
            let acknowledgement = sheet.acknowledgement.as_deref().map(|text| {
                let checkbox = BS_AUTOCHECKBOX as u32 | WS_TABSTOP;
                control(
                    "BUTTON",
                    text,
                    checkbox,
                    ACKNOWLEDGEMENT,
                    margin,
                    y,
                    inner,
                    row,
                )
            });
            let (button, gap) = (px(88), px(8));
            let confirm = control(
                "BUTTON",
                &sheet.confirm,
                BS_DEFPUSHBUTTON as u32 | WS_TABSTOP,
                IDOK as u16,
                width - margin - 2 * button - gap,
                buttons_top,
                button,
                px(28),
            );
            control(
                "BUTTON",
                cancel,
                BS_PUSHBUTTON as u32 | WS_TABSTOP,
                IDCANCEL as u16,
                width - margin - button,
                buttons_top,
                button,
                px(28),
            );
            EnableWindow(confirm, i32::from(sheet.may_confirm(false)));
            ShowWindow(window, SW_SHOW);
            // Windows may refuse the foreground; the prompt is still topmost and in the taskbar.
            SetForegroundWindow(window);
            Some(Self {
                window,
                sheet,
                choices,
                acknowledgement,
                confirm,
                font,
            })
        }
    }

    fn checked(handle: HWND) -> bool {
        // SAFETY: one of this window's checkboxes.
        unsafe { SendMessageW(handle, BM_GETCHECK, 0, 0) == CHECKED }
    }

    fn acknowledged(&self) -> bool {
        self.acknowledgement.is_some_and(Self::checked)
    }

    /// The acknowledgement was ticked or unticked: the confirming button follows it.
    pub fn acknowledgement_changed(&self) {
        let enabled = self.sheet.may_confirm(self.acknowledged());
        // SAFETY: this window's button.
        unsafe { EnableWindow(self.confirm, i32::from(enabled)) };
    }

    /// The permissions ticked if the user may confirm, else `None`.
    pub fn ticked(&self) -> Option<Vec<String>> {
        self.sheet.may_confirm(self.acknowledged()).then(|| {
            self.sheet
                .choices
                .iter()
                .zip(&self.choices)
                .filter(|&(_, &handle)| Self::checked(handle))
                .map(|(choice, _)| choice.permission.clone())
                .collect()
        })
    }

    pub fn close(self) {
        // SAFETY: the window and font this prompt made, not used again.
        unsafe {
            RemovePropW(self.window, wide(PROMPT_ID).as_ptr());
            DestroyWindow(self.window);
            DeleteObject(self.font);
        }
    }
}

/// The font of message boxes at `dpi`, which the caller deletes.
pub fn message_font(dpi: u32) -> HFONT {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: `metrics` is a NONCLIENTMETRICSW, as its cbSize says.
    unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            (&raw mut metrics).cast(),
            0,
            dpi,
        );
        CreateFontIndirectW(&metrics.lfMessageFont)
    }
}

/// The prompt window's procedure: a press of one of its buttons, or closing it, goes to the
/// owner's queue, so the app handles it outside any message the system sends here.
unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let owner = || {
        // SAFETY: `open` stored the owner window here.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
                window,
                windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
            ) as HWND
        }
    };
    // SAFETY: `open` stored the id here.
    let id = || unsafe { GetPropW(window, wide(PROMPT_ID).as_ptr()) } as usize as u64;
    let (control, notification) = ((wparam & 0xffff) as u16, (wparam >> 16) as u32);
    match message {
        WM_COMMAND if notification == BN_CLICKED => {
            post(owner(), Call::PromptCommand(id(), control));
            0
        }
        WM_CLOSE => {
            post(owner(), Call::PromptCommand(id(), IDCANCEL as u16));
            0
        }
        // SAFETY: the arguments as the system passed them.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Whether `control` is the prompt's acknowledgement checkbox.
pub fn is_acknowledgement(control: u16) -> bool {
    control == ACKNOWLEDGEMENT
}
