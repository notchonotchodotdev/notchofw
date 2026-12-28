//! The app shell's own windows (spec §15.6, ADR 0025): the notification-area icon's menu, the
//! Settings window (its search field kept while the user types in it), Install Plugin…'s Open dialog, About, the uninstall question, and handing the
//! files a second launch opens to the app already running. Raw system calls only (spec §3.3):
//! notcho-hostkit's `MenuItem` and `SettingsPane` decide what they show and do, its `HostText`
//! what they say, and the crate's library reads the Open dialog's choice (`chosen_files`).

use std::time::Duration;
use std::{mem, ptr, thread};

use notcho_hostkit::app_menu::MenuItem;
use notcho_hostkit::plugin_settings::{Row, RowKind};
use notcho_hostkit::scroll::reveal;
use notcho_windows::chosen_files;
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, DeleteObject, GetSysColorBrush, HBRUSH, HDC, HFONT, MapWindowPoints, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{BST_CHECKED, SetScrollInfo};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BN_CLICKED, BN_SETFOCUS, BS_CHECKBOX, BS_NOTIFY, BS_PUSHBUTTON, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, EN_CHANGE, EN_SETFOCUS,
    ES_AUTOHSCROLL, FindWindowW, GWLP_ID, GWLP_USERDATA, GetClientRect, GetPropW, GetScrollInfo,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IDOK,
    MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MF_CHECKED, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MessageBoxW, PostMessageW, RegisterClassW, RemovePropW, SB_BOTTOM, SB_LINEDOWN,
    SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBTRACK, SB_TOP, SB_VERT, SCROLLINFO, SIF_ALL,
    SIF_PAGE, SIF_POS, SIF_RANGE, SM_CXVSCROLL, SPI_GETWORKAREA, SW_ERASE, SW_INVALIDATE,
    SW_SCROLLCHILDREN, SW_SHOW, SWP_NOMOVE, SWP_NOZORDER, ScrollWindowEx, SendMessageW,
    SetForegroundWindow, SetPropW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenuEx, WM_CLOSE, WM_COMMAND,
    WM_COPYDATA, WM_CTLCOLORSTATIC, WM_DROPFILES, WM_MOUSEWHEEL, WM_NULL, WM_SETFONT, WM_VSCROLL,
    WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_ACCEPTFILES, WS_EX_CONTROLPARENT,
    WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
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

/// About (the app `app`, with its version), or the onboarding: `message` under `app`, with OK.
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

/// Whether this is the first launch of the app whose id is `id`: the first holds a mutex named for
/// it for as long as it runs, so a second launch knows even when both start at the same instant.
/// One that can't make the mutex runs, as it would without one.
pub fn first_launch(id: &str) -> bool {
    let name = wide(&format!("Local\\{id}"));
    // SAFETY: the name outlives the call; the handle stays open until the process ends.
    unsafe {
        let mutex = CreateMutexW(ptr::null(), 0, name.as_ptr());
        mutex.is_null() || GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Hands the files a second launch opens (a `.notchoplugin` double-clicked) to the app's first
/// launch, whose island windows have the class `class`, waiting up to ten seconds for it to make
/// them when it started just before.
pub fn hand_to_running(class: &str, files: &[String]) {
    let class = wide(class);
    let running = (0..100).find_map(|_| {
        // SAFETY: the class name outlives the call.
        let window = unsafe { FindWindowW(class.as_ptr(), ptr::null()) };
        if window.is_null() {
            thread::sleep(Duration::from_millis(100));
        }
        (!window.is_null()).then_some(window)
    });
    let Some(running) = running else {
        // not localized: stderr, as the app quits
        return eprintln!("notcho: the app is starting already and didn't take the files");
    };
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
/// it changes only when the core says the setting did. Rows taller than the work area scroll, and
/// a plugin's error is red. Files dropped on it are installed.
pub struct SettingsWindow {
    pub window: HWND,
    /// The rows shown, and each one's control.
    rows: Vec<Row>,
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
                EX_STYLE,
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
                rows: Vec::new(),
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

    /// Makes the controls of `rows` again, the window as tall as they are, or as the work area with
    /// them scrolling, where they were scrolled to; the keyboard stays on the control it was on,
    /// if still there (`Row::same_control`), as a press and the report after it remake them all.
    pub fn show(&mut self, rows: &[Row], generation: u64) {
        let px = |dips: i32| (f64::from(dips) * self.scale).round() as i32;
        let (margin, row, width, indent) = (px(16), px(26), px(460), px(20));
        let content = 2 * margin + rows.len() as i32 * row;
        // SAFETY: the window and controls this one made; each new control is its child.
        unsafe {
            let mut frame = RECT {
                right: width,
                bottom: content,
                ..Default::default()
            };
            AdjustWindowRectExForDpi(&mut frame, STYLE, 0, EX_STYLE, dpi(self.scale));
            let chrome = frame.bottom - frame.top - content;
            let mut work = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work).cast(), 0);
            let view = content.min(work.bottom - work.top - chrome).max(row);
            let mut scroll = SCROLLINFO {
                cbSize: mem::size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE,
                nMax: content - 1,
                nPage: view as u32,
                ..Default::default()
            };
            // The system holds the position within the new range.
            SetScrollInfo(self.window, SB_VERT, &scroll, 1);
            scroll.fMask = SIF_POS;
            GetScrollInfo(self.window, SB_VERT, &mut scroll);
            let bar = if view < content {
                GetSystemMetricsForDpi(SM_CXVSCROLL, dpi(self.scale))
            } else {
                0
            };
            let focus = GetFocus();
            let focused = self
                .controls
                .iter()
                .position(|&control| control == focus)
                .map(|i| (self.rows[i].clone(), self.controls[i]));
            // The field typed in stays, with what was typed, so no key pressed meanwhile is lost.
            let mut typing = focused
                .as_ref()
                .filter(|(row, _)| matches!(row.kind, RowKind::Field(_)))
                .map(|&(_, control)| control);
            let focused = focused.map(|(row, _)| row);
            for control in self.controls.drain(..) {
                if Some(control) != typing {
                    DestroyWindow(control);
                }
            }
            SetPropW(
                self.window,
                wide(GENERATION).as_ptr(),
                generation as usize as HANDLE,
            );
            let instance = GetModuleHandleW(ptr::null());
            for (i, r) in rows.iter().enumerate() {
                let (x, y) = (
                    margin + if r.indent { indent } else { 0 },
                    margin + i as i32 * row - scroll.nPos,
                );
                let kept = typing.filter(|_| matches!(r.kind, RowKind::Field(_)));
                if let Some(control) = kept {
                    typing = None;
                    SetWindowLongPtrW(control, GWLP_ID, (FIRST_ROW + i as u16) as isize);
                    SetWindowPos(
                        control,
                        ptr::null_mut(),
                        x,
                        y,
                        width - margin - x,
                        row - px(2),
                        SWP_NOZORDER,
                    );
                    self.controls.push(control);
                    continue;
                }
                let (class, style) = match r.kind {
                    RowKind::Heading | RowKind::Text | RowKind::Error => ("STATIC", 0),
                    RowKind::Field(_) => ("EDIT", WS_BORDER | ES_AUTOHSCROLL as u32 | WS_TABSTOP),
                    // `BS_NOTIFY`: its focus is told, to scroll it into sight.
                    RowKind::Check { .. } => {
                        ("BUTTON", (BS_CHECKBOX | BS_NOTIFY) as u32 | WS_TABSTOP)
                    }
                    RowKind::Button(_) => {
                        ("BUTTON", (BS_PUSHBUTTON | BS_NOTIFY) as u32 | WS_TABSTOP)
                    }
                };
                let button = matches!(r.kind, RowKind::Button(_));
                let w = if button { px(120) } else { width - margin - x };
                let (class, label) = (wide(class), wide(&r.label));
                let control = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    label.as_ptr(),
                    WS_CHILD | WS_VISIBLE | style,
                    x,
                    y,
                    w,
                    row - px(2),
                    self.window,
                    usize::from(FIRST_ROW + i as u16) as _,
                    instance,
                    ptr::null(),
                );
                SendMessageW(control, WM_SETFONT, self.font as WPARAM, 0);
                if let Some(name) = &r.accessible_label {
                    name_control(control, name);
                }
                if matches!(r.kind, RowKind::Error) {
                    // What `WM_CTLCOLORSTATIC` reads to draw it red.
                    SetWindowLongPtrW(control, GWLP_USERDATA, 1);
                }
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
            if let Some(gone) = typing {
                DestroyWindow(gone);
            }
            let kept = focused.and_then(|was| rows.iter().position(|r| r.same_control(&was)));
            if let Some(i) = kept {
                SetFocus(self.controls[i]);
            }
            self.rows = rows.to_vec();
            SetWindowPos(
                self.window,
                ptr::null_mut(),
                0,
                0,
                frame.right - frame.left + bar,
                chrome + view,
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

/// Gives `control` the name a screen reader says instead of its text (Dynamic Annotation); one
/// that can't be given leaves its text as its name.
fn name_control(control: HWND, name: &str) {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Accessibility::{CAccPropServices, IAccPropServices, PROPID_ACC_NAME};
    use windows::core::HSTRING;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CHILDID_SELF, OBJID_CLIENT};
    // SAFETY: COM is initialised on this thread (the app's); the control is alive.
    unsafe {
        let Ok(services) =
            CoCreateInstance::<_, IAccPropServices>(&CAccPropServices, None, CLSCTX_INPROC_SERVER)
        else {
            return;
        };
        let _ = services.SetHwndPropStr(
            windows::Win32::Foundation::HWND(control),
            OBJID_CLIENT as u32,
            CHILDID_SELF,
            PROPID_ACC_NAME,
            &HSTRING::from(name),
        );
    }
}

const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VSCROLL;
const EX_STYLE: u32 = WS_EX_CONTROLPARENT | WS_EX_ACCEPTFILES;
/// A plugin's error: the system's error red, which reads on the window's face.
const ERROR_RED: u32 = 0x001c_2bc4; // COLORREF 0x00BBGGRR: #c42b1c

/// Scrolls Settings' rows to `position`, held within them, moving the controls with them.
///
/// # Safety
/// `window` is the Settings window.
unsafe fn scroll_to(window: HWND, position: i32) {
    let mut scroll = SCROLLINFO {
        cbSize: mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_POS,
        ..Default::default()
    };
    // SAFETY: the caller's; `scroll` outlives the calls.
    unsafe {
        GetScrollInfo(window, SB_VERT, &mut scroll);
        let was = scroll.nPos;
        scroll.nPos = position;
        SetScrollInfo(window, SB_VERT, &scroll, 1);
        GetScrollInfo(window, SB_VERT, &mut scroll);
        ScrollWindowEx(
            window,
            0,
            was - scroll.nPos,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE,
        );
    }
}

/// Where a scroll bar's `request` (`WM_VSCROLL`'s low word) takes Settings' rows from `scroll`,
/// a row being `line` tall.
fn scrolled(scroll: &SCROLLINFO, request: i32, line: i32) -> i32 {
    match request {
        SB_LINEUP => scroll.nPos - line,
        SB_LINEDOWN => scroll.nPos + line,
        SB_PAGEUP => scroll.nPos - scroll.nPage as i32,
        SB_PAGEDOWN => scroll.nPos + scroll.nPage as i32,
        SB_THUMBTRACK => scroll.nTrackPos,
        SB_TOP => scroll.nMin,
        SB_BOTTOM => scroll.nMax,
        _ => scroll.nPos,
    }
}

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
    // SAFETY: the window's own.
    let line = || unsafe { (26 * GetDpiForWindow(window) / 96) as i32 };
    let scroll = || {
        let mut scroll = SCROLLINFO {
            cbSize: mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            ..Default::default()
        };
        // SAFETY: `scroll` outlives the call.
        unsafe { GetScrollInfo(window, SB_VERT, &mut scroll) };
        scroll
    };
    match message {
        WM_VSCROLL => {
            let to = scrolled(&scroll(), (wparam & 0xffff) as i32, line());
            // SAFETY: this is the Settings window.
            unsafe { scroll_to(window, to) };
            0
        }
        WM_MOUSEWHEEL => {
            // Three rows a notch, as a list box scrolls.
            let notches = f64::from((wparam >> 16) as u16 as i16) / 120.0;
            let to = scroll().nPos - (notches * f64::from(3 * line())).round() as i32;
            // SAFETY: this is the Settings window.
            unsafe { scroll_to(window, to) };
            0
        }
        WM_COMMAND if notification == EN_CHANGE && control >= FIRST_ROW => {
            // SAFETY: `lparam` is the edit control, a child of this window; `text` outlives the call.
            let typed = unsafe {
                let mut text = vec![0u16; GetWindowTextLengthW(lparam as HWND) as usize + 1];
                let length = GetWindowTextW(lparam as HWND, text.as_mut_ptr(), text.len() as i32);
                String::from_utf16_lossy(&text[..length.max(0) as usize])
            };
            post(owner(), Call::SettingsTyped(typed));
            0
        }
        WM_COMMAND if notification == BN_SETFOCUS || notification == EN_SETFOCUS => {
            // The keyboard reached a control: scrolled into sight.
            let (mut frame, mut client) = (RECT::default(), RECT::default());
            // SAFETY: `lparam` is the control, a child of this window; the rects outlive the calls.
            unsafe {
                GetWindowRect(lparam as HWND, &mut frame);
                MapWindowPoints(ptr::null_mut(), window, (&raw mut frame).cast(), 2);
                GetClientRect(window, &mut client);
            }
            let by = reveal(
                f64::from(frame.top),
                f64::from(frame.bottom),
                f64::from(client.bottom),
            );
            // SAFETY: this is the Settings window.
            unsafe { scroll_to(window, scroll().nPos + by as i32) };
            0
        }
        WM_CTLCOLORSTATIC
            // SAFETY: `lparam` is the static control, a child of this window.
            if unsafe { GetWindowLongPtrW(lparam as HWND, GWLP_USERDATA) } == 1 =>
        {
            // SAFETY: `wparam` is the control's device context while it draws.
            unsafe {
                SetTextColor(wparam as HDC, ERROR_RED);
                SetBkMode(wparam as HDC, TRANSPARENT as i32);
                GetSysColorBrush(COLOR_BTNFACE) as LRESULT
            }
        }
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
