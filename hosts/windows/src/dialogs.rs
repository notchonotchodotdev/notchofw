//! The app shell's own windows (spec §15.6, ADR 0025): the notification-area icon's menu, the
//! Settings window, Install Plugin…'s Open dialog, About, the uninstall question, and handing the
//! files a second launch opens to the app already running. Raw system calls only (spec §3.3):
//! notcho-hostkit's `MenuItem` and `SettingsPane` decide what they show and do, its `HostText`
//! what they say, and the crate's library reads the Open dialog's choice (`chosen_files`).

use std::{mem, ptr};

use notcho_hostkit::app_menu::MenuItem;
use notcho_hostkit::plugin_settings::{Row, RowKind};
use notcho_windows::chosen_files;
use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, DeleteObject, HBRUSH, HFONT};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::BST_CHECKED;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BN_CLICKED, BS_CHECKBOX, BS_PUSHBUTTON, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyMenu, DestroyWindow, FindWindowW, GWLP_USERDATA, GetPropW,
    GetWindowLongPtrW, IDOK, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MF_CHECKED,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, MessageBoxW, PostMessageW, RegisterClassW, RemovePropW,
    SPI_GETWORKAREA, SW_SHOW, SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetForegroundWindow,
    SetPropW, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TPM_NONOTIFY,
    TPM_RETURNCMD, TrackPopupMenuEx, WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_DROPFILES, WM_NULL,
    WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_ACCEPTFILES, WS_EX_CONTROLPARENT,
    WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::ports::{Call, message_font, post, wide};

/// The title of the app's message boxes. not localized: the brand
const APP: &str = "notcho";

/// Shows the icon's menu at `at` and waits for the user's choice, an index of `entries`: outside
/// the app, as the popup runs a modal loop that handles the windows' messages.
pub fn tray_menu(window: HWND, entries: &[(String, MenuItem)], at: POINT) -> Option<usize> {
    // SAFETY: a menu made, shown and destroyed here, owned by an island window.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (i, (title, item)) in entries.iter().enumerate() {
            let title = wide(title);
            let mut flags = match item {
                MenuItem::Separator => MF_SEPARATOR,
                _ => MF_STRING,
            };
            if item.is_checked() {
                flags |= MF_CHECKED;
            }
            if !item.is_enabled() {
                flags |= MF_GRAYED;
            }
            AppendMenuW(menu, flags, i + 1, title.as_ptr());
        }
        // The popup closes on a click outside it only while its owner is the foreground window.
        SetForegroundWindow(window);
        let chosen = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            at.x,
            at.y,
            window,
            ptr::null(),
        );
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        usize::try_from(chosen).ok()?.checked_sub(1)
    }
}

/// Install Plugin…'s Open dialog: the packages chosen, none when cancelled. `kind` names the file
/// type in its filter.
pub fn choose_packages(owner: HWND, kind: &str) -> Vec<String> {
    // not localized: the filter's pattern
    let filter: Vec<u16> = format!("{kind} (*.notchoplugin)\0*.notchoplugin\0\0")
        .encode_utf16()
        .collect();
    // Room for many names in one folder.
    let mut buffer = vec![0u16; 32 * 1024];
    let mut dialog = OPENFILENAMEW {
        lStructSize: mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_ALLOWMULTISELECT | OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: the filter and buffer outlive the call, the buffer's length is its own.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return Vec::new();
    }
    chosen_files(&buffer)
}

/// About: the app `app`, with its version.
pub fn about(owner: HWND, app: &str, message: &str) {
    let (text, title) = (wide(message), wide(app));
    // SAFETY: the strings outlive the call.
    unsafe {
        MessageBoxW(
            owner,
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        )
    };
}

/// Asks `question`, explained by `detail`; whether the user confirmed.
pub fn confirm(owner: HWND, question: &str, detail: &str) -> bool {
    let (text, title) = (wide(&format!("{question}\n\n{detail}")), wide(APP));
    // SAFETY: the strings outlive the call.
    let answer = unsafe {
        MessageBoxW(
            owner,
            text.as_ptr(),
            title.as_ptr(),
            MB_OKCANCEL | MB_ICONWARNING,
        )
    };
    answer == IDOK
}

/// The `COPYDATASTRUCT` id of a second launch's files.
const OPENED: usize = 0x6E6F_7463;

/// Hands the files a second launch opens (a `.notchoplugin` double-clicked) to the app already
/// running, whose island windows have the class `class`; whether one was running.
// shortcut: two launches at the same instant both start; a named mutex would settle it, if that
// ever matters.
pub fn hand_to_running(class: &str, files: &[String]) -> bool {
    let class = wide(class);
    // SAFETY: the class name outlives the call.
    let running = unsafe { FindWindowW(class.as_ptr(), ptr::null()) };
    if running.is_null() {
        return false;
    }
    let mut units: Vec<u16> = files
        .iter()
        .flat_map(|file| file.encode_utf16().chain([0]))
        .collect();
    units.push(0);
    let data = COPYDATASTRUCT {
        dwData: OPENED,
        cbData: (units.len() * 2) as u32,
        lpData: units.as_mut_ptr().cast(),
    };
    // SAFETY: `data` and its units outlive the call, which copies them to the other process.
    unsafe { SendMessageW(running, WM_COPYDATA, 0, (&raw const data) as LPARAM) };
    true
}

/// A second launch's files, from a `WM_COPYDATA`'s `lparam`: none for data without its tag, and
/// only the packages' paths of data with it.
///
/// # Safety
/// `lparam` is a `WM_COPYDATA`'s.
pub unsafe fn handed(lparam: LPARAM) -> Option<Vec<String>> {
    // SAFETY: the caller's; the system keeps the data alive while the message is handled.
    unsafe {
        let data = &*(lparam as *const COPYDATASTRUCT);
        if data.dwData != OPENED || data.lpData.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(data.lpData.cast::<u16>(), data.cbData as usize / 2);
        Some(notcho_windows::handed_files(units))
    }
}

/// The first row's control id; each row's is its index after it.
const FIRST_ROW: u16 = 100;
/// The window's property holding its rows' generation, which its presses carry.
const GENERATION: &str = "notcho settings generation";

/// The Settings window: a column of notcho-hostkit's `SettingsPane` rows, a native control each,
/// made again whenever the rows change. A checkbox shows what the core reports, not the click, so
/// it changes only when the core says the setting did. Files dropped on it are installed.
pub struct SettingsWindow {
    pub window: HWND,
    controls: Vec<HWND>,
    font: HFONT,
    scale: f64,
}

impl SettingsWindow {
    /// Shows `rows` titled `title`, centred on the primary monitor's work area at `scale`; its
    /// controls post their presses to `owner` as `Call::SettingsRow`.
    pub fn open(
        title: &str,
        rows: &[Row],
        generation: u64,
        owner: HWND,
        scale: f64,
    ) -> Option<Self> {
        let class = wide("notcho settings");
        let title = wide(title);
        // SAFETY: the strings outlive the calls; `procedure` is a valid window procedure; the
        // font is the window's, freed in `close`.
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            // A second opening finds the class already registered.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                hbrBackground: (COLOR_BTNFACE + 1) as usize as HBRUSH,
                ..Default::default()
            });
            let window = CreateWindowExW(
                WS_EX_CONTROLPARENT | WS_EX_ACCEPTFILES,
                class.as_ptr(),
                title.as_ptr(),
                STYLE,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            if window.is_null() {
                return None;
            }
            SetWindowLongPtrW(window, GWLP_USERDATA, owner as isize);
            let mut settings = Self {
                window,
                controls: Vec::new(),
                font: message_font(dpi(scale)),
                scale,
            };
            settings.show(rows, generation);
            let mut frame = RECT::default();
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(window, &mut frame);
            let mut work = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work).cast(), 0);
            let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
            SetWindowPos(
                window,
                ptr::null_mut(),
                work.left + (work.right - work.left - w) / 2,
                work.top + ((work.bottom - work.top - h) / 2).max(0),
                0,
                0,
                windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOSIZE | SWP_NOZORDER,
            );
            ShowWindow(window, SW_SHOW);
            SetForegroundWindow(window);
            Some(settings)
        }
    }

    /// Makes the controls of `rows` again, the window as tall as they are.
    // shortcut: no scrolling; a list taller than the work area is cut off, until plugin lists
    // grow that long.
    pub fn show(&mut self, rows: &[Row], generation: u64) {
        let px = |dips: i32| (f64::from(dips) * self.scale).round() as i32;
        let (margin, row, width, indent) = (px(16), px(26), px(460), px(20));
        // SAFETY: the window and controls this one made; each new control is its child.
        unsafe {
            for control in self.controls.drain(..) {
                DestroyWindow(control);
            }
            SetPropW(
                self.window,
                wide(GENERATION).as_ptr(),
                generation as usize as HANDLE,
            );
            let instance = GetModuleHandleW(ptr::null());
            for (i, r) in rows.iter().enumerate() {
                let (class, style) = match r.kind {
                    RowKind::Heading | RowKind::Text | RowKind::Error => ("STATIC", 0),
                    RowKind::Check { .. } => ("BUTTON", BS_CHECKBOX as u32 | WS_TABSTOP),
                    RowKind::Button(_) => ("BUTTON", BS_PUSHBUTTON as u32 | WS_TABSTOP),
                };
                let x = margin + if r.indent { indent } else { 0 };
                let button = matches!(r.kind, RowKind::Button(_));
                let w = if button { px(120) } else { width - margin - x };
                let (class, label) = (wide(class), wide(&r.label));
                let control = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    label.as_ptr(),
                    WS_CHILD | WS_VISIBLE | style,
                    x,
                    margin + i as i32 * row,
                    w,
                    row - px(2),
                    self.window,
                    usize::from(FIRST_ROW + i as u16) as _,
                    instance,
                    ptr::null(),
                );
                SendMessageW(control, WM_SETFONT, self.font as WPARAM, 0);
                if let RowKind::Check { on: true, .. } = r.kind {
                    SendMessageW(
                        control,
                        windows_sys::Win32::UI::WindowsAndMessaging::BM_SETCHECK,
                        BST_CHECKED as WPARAM,
                        0,
                    );
                }
                self.controls.push(control);
            }
            let mut frame = RECT {
                right: width,
                bottom: 2 * margin + rows.len() as i32 * row,
                ..Default::default()
            };
            AdjustWindowRectExForDpi(
                &mut frame,
                STYLE,
                0,
                WS_EX_CONTROLPARENT | WS_EX_ACCEPTFILES,
                dpi(self.scale),
            );
            SetWindowPos(
                self.window,
                ptr::null_mut(),
                0,
                0,
                frame.right - frame.left,
                frame.bottom - frame.top,
                SWP_NOMOVE | SWP_NOZORDER,
            );
        }
    }

    pub fn close(self) {
        // SAFETY: the window and font this one made, not used again.
        unsafe {
            RemovePropW(self.window, wide(GENERATION).as_ptr());
            DestroyWindow(self.window);
            DeleteObject(self.font);
        }
    }
}

const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

fn dpi(scale: f64) -> u32 {
    (scale * 96.0).round() as u32
}

/// The files dropped, then the drop freed.
///
/// # Safety
/// `drop` is a `WM_DROPFILES`'s.
unsafe fn dropped(drop: HDROP) -> Vec<String> {
    // SAFETY: the caller's; each name is read into a buffer of the length the first call gave.
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, ptr::null_mut(), 0);
        let files = (0..count)
            .map(|i| {
                let len = DragQueryFileW(drop, i, ptr::null_mut(), 0);
                let mut name = vec![0u16; len as usize + 1];
                DragQueryFileW(drop, i, name.as_mut_ptr(), len + 1);
                String::from_utf16_lossy(&name[..len as usize])
            })
            .collect();
        DragFinish(drop);
        files
    }
}

/// The Settings window's procedure: a press of one of its controls, a drop or closing it goes to
/// the owner's queue, so the app handles it outside any message the system sends here.
unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `open` stored the owner window here.
    let owner = || unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as HWND };
    let (control, notification) = ((wparam & 0xffff) as u16, (wparam >> 16) as u32);
    match message {
        WM_COMMAND if notification == BN_CLICKED && control >= FIRST_ROW => {
            // SAFETY: `show` stored the generation here.
            let generation = unsafe { GetPropW(window, wide(GENERATION).as_ptr()) } as usize;
            let row = usize::from(control - FIRST_ROW);
            post(owner(), Call::SettingsRow(generation as u64, row));
            0
        }
        WM_DROPFILES => {
            // SAFETY: a `WM_DROPFILES`'s `wParam` is its drop.
            let files = unsafe { dropped(wparam as HDROP) };
            post(owner(), Call::Opened(files));
            0
        }
        WM_CLOSE => {
            post(owner(), Call::SettingsClosed);
            0
        }
        // SAFETY: the arguments as the system passed them.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
