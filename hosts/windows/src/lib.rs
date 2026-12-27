//! notcho-windows — the Windows host (ADR 0025). Its decisions are here and in notcho-hostkit,
//! tested on every OS; the Win32 shell in `shell.rs` only calls the system.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use notcho_hostkit::host_text::{HostText, Message};
use notcho_hostkit::packages::is_package;
use notcho_hostkit::render::right_to_left;
use notcho_hostkit::settings;
use notcho_protocol::bridge::ColorScheme;
use notcho_protocol::event::{Appearance, SystemEvent};

/// The Win32 messages and values the host decides on, as `WinUser.h` defines them; the shell
/// checks each against `windows-sys` when it builds.
pub mod win32 {
    pub const WM_SETTINGCHANGE: u32 = 0x001A;
    pub const WM_TIMECHANGE: u32 = 0x001E;
    pub const WM_DISPLAYCHANGE: u32 = 0x007E;
    pub const WM_POWERBROADCAST: u32 = 0x0218;
    pub const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
    pub const WM_DPICHANGED: u32 = 0x02E0;
    pub const PBT_APMSUSPEND: u32 = 0x4;
    pub const PBT_APMRESUMEAUTOMATIC: u32 = 0x12;
    pub const WTS_SESSION_LOCK: u32 = 0x7;
    pub const WTS_SESSION_UNLOCK: u32 = 0x8;
    pub const SPI_SETWORKAREA: u32 = 0x002F;
    pub const SPI_SETHIGHCONTRAST: u32 = 0x0043;
    pub const SPI_SETCLIENTAREAANIMATION: u32 = 0x1043;
    pub const MOD_ALT: u32 = 0x1;
    pub const MOD_CONTROL: u32 = 0x2;
    pub const MOD_SHIFT: u32 = 0x4;
    pub const MOD_WIN: u32 = 0x8;
    pub const MOD_NOREPEAT: u32 = 0x4000;
    pub const VK_SHIFT: usize = 0x10;
    pub const VK_CONTROL: usize = 0x11;
    pub const VK_MENU: usize = 0x12;
    pub const VK_F1: u32 = 0x70;
    pub const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
}

use win32::*;

pub mod access;
#[cfg(all(windows, not(loom)))]
pub mod direct2d;
#[cfg(all(windows, not(loom)))]
pub mod format;
pub mod icons;
pub mod keys;
pub mod resources;

/// The user's Run key, under `HKEY_CURRENT_USER`: launch at login (spec §15.6) is a value there,
/// named for the app's id.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// What the Run value starts: the executable `exe`, quoted, as its path may hold spaces.
pub fn run_command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Whether the Run value `value` starts `exe` (as `run_command` writes it, ignoring case as
/// Windows paths do): a value left by another copy or a moved install is off.
pub fn starts_exe(value: &str, exe: &Path) -> bool {
    value.to_lowercase() == run_command(exe).to_lowercase()
}

/// The app's data folder, `id` (`notcho`, or a standalone app's bundle id, spec §15.8) under
/// `%LOCALAPPDATA%` (`local_app_data`); none when that isn't set. The core refuses a relative one.
pub fn data_dir(local_app_data: Option<OsString>, id: &str) -> Option<PathBuf> {
    local_app_data
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(path).join(id))
}

/// Whether a top-level window of class `class` is the shell's desktop (`Progman`, or a
/// `WorkerW` behind the icons), which covers every monitor but isn't a full-screen app.
pub fn is_desktop(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW")
}

/// What a message to an island window asks of the host (spec §15.4, `NotchoHostKit`'s
/// `SystemChange`).
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Sent at once.
    System(SystemEvent),
    /// Read the monitors again; `DisplaysWatch` sends them if they changed.
    Displays,
    /// Read the appearance again, and send it if it changed.
    Appearance,
}

/// The change `message` with `wparam` brings; `area` is `WM_SETTINGCHANGE`'s section name, and
/// `first` whether the message came to the first island window. Every top-level window gets the
/// broadcasts, so only the first one's system events count; reading the monitors or the
/// appearance again on each sends nothing new. A wake is `PBT_APMRESUMEAUTOMATIC`, sent on every
/// resume (a resume by the user adds `PBT_APMRESUMESUSPEND`).
pub fn change(message: u32, wparam: usize, area: Option<&str>, first: bool) -> Option<Change> {
    let wparam = u32::try_from(wparam).ok()?;
    let system = match (message, wparam) {
        (WM_POWERBROADCAST, PBT_APMSUSPEND) => SystemEvent::WillSleep,
        (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC) => SystemEvent::DidWake,
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => SystemEvent::ScreenLocked,
        (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => SystemEvent::ScreenUnlocked,
        (WM_TIMECHANGE, _) => SystemEvent::ClockChanged,
        (WM_DISPLAYCHANGE | WM_DPICHANGED, _) | (WM_SETTINGCHANGE, SPI_SETWORKAREA) => {
            return Some(Change::Displays);
        }
        (WM_SETTINGCHANGE, SPI_SETCLIENTAREAANIMATION | SPI_SETHIGHCONTRAST) => {
            return Some(Change::Appearance);
        }
        (WM_SETTINGCHANGE, 0) if matches!(area, Some("intl" | "ImmersiveColorSet")) => {
            return Some(Change::Appearance);
        }
        _ => return None,
    };
    first.then_some(Change::System(system))
}

/// The appearance the core is sent (spec §15.5): Reduce Motion when client area `animations` are
/// off, Increase Contrast in `high_contrast`, and right to left by the renderer's rule on the
/// first preferred language, as on macOS, so the core and the trees agree.
pub fn appearance(
    animations: bool,
    high_contrast: bool,
    locale: String,
    languages: Vec<String>,
    dark: bool,
) -> Appearance {
    Appearance {
        reduce_motion: !animations,
        increase_contrast: high_contrast,
        locale,
        right_to_left: right_to_left(languages.first().map(String::as_str)),
        languages,
        color_scheme: if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        },
    }
}

/// A list of strings each ended by a NUL, up to an empty one: `GetUserPreferredUILanguages`' and
/// the Open dialog's.
pub fn multi_string(multi: &[u16]) -> Vec<String> {
    multi
        .split(|&c| c == 0)
        .take_while(|name| !name.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// Whether apps are in dark mode: `AppsUseLightTheme` is 0; missing is light.
pub fn dark(apps_use_light_theme: Option<u32>) -> bool {
    apps_use_light_theme == Some(0)
}

/// The global hotkey as `RegisterHotKey` takes it (spec §15.2, ADR 0007): `MOD_` flags, never
/// repeating while held, and a virtual key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub modifiers: u32,
    pub key: u32,
}

/// The modifiers' flags and names, in the order Windows shows them; command is the Windows key.
const MODIFIERS: [(u32, &str); 4] = [
    (MOD_CONTROL, "Ctrl"),
    (MOD_ALT, "Alt"),
    (MOD_SHIFT, "Shift"),
    (MOD_WIN, "Win"),
];

/// Ctrl and Alt, which many layouts read as AltGr.
const ALTGR: u32 = MOD_CONTROL | MOD_ALT;

impl Hotkey {
    /// The `hotkey` setting as notcho-hostkit's `HostSettings` read it; none when its key can't be
    /// a hotkey: a letter, a digit or F1–F20.
    pub fn from_setting(hotkey: &settings::Hotkey) -> Option<Self> {
        let key = hotkey.key.to_ascii_uppercase();
        let m = hotkey.modifiers;
        let modifiers = [m.control, m.option, m.shift, m.command]
            .into_iter()
            .zip(MODIFIERS)
            .filter(|(held, _)| *held)
            .fold(MOD_NOREPEAT, |flags, (_, (flag, _))| flags | flag);
        let function = key
            .strip_prefix('F')
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|n| (1..=20).contains(n));
        let key = match (function, key.as_bytes()) {
            (Some(n), _) => VK_F1 + n - 1,
            // Letters and digits are their own virtual keys.
            (None, &[c]) if c.is_ascii_alphanumeric() => u32::from(c),
            _ => return None,
        };
        Some(Self { modifiers, key })
    }

    /// The keyboard state `ToUnicodeEx` reads to tell whether the hotkey types a character: on
    /// many layouts Ctrl+Alt is AltGr (Polish AltGr+N is ń), which registering it would take
    /// from the user. Only a hotkey of Ctrl and Alt without Win can be AltGr; Shift stays held.
    pub fn altgr_state(&self) -> Option<[u8; 256]> {
        if self.modifiers & MOD_WIN != 0 || self.modifiers & ALTGR != ALTGR {
            return None;
        }
        let mut state = [0; 256];
        state[VK_CONTROL] = 0x80;
        state[VK_MENU] = 0x80;
        if self.modifiers & MOD_SHIFT != 0 {
            state[VK_SHIFT] = 0x80;
        }
        Some(state)
    }
}

/// Whether what `ToUnicodeEx` gave types something: a character that isn't a control one.
pub fn typed(text: &[u16]) -> bool {
    char::decode_utf16(text.iter().copied()).any(|c| c.is_ok_and(|c| !c.is_control()))
}

/// `Ctrl+Alt+N`, as Windows shows a shortcut.
impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (flag, name) in MODIFIERS {
            if self.modifiers & flag != 0 {
                write!(f, "{name}+")?;
            }
        }
        match self.key.checked_sub(VK_F1) {
            Some(n) => write!(f, "F{}", n + 1),
            None => write!(f, "{}", char::from_u32(self.key).unwrap_or('?')),
        }
    }
}

/// What the user is told about `hotkey`, if anything: it types a character on the keyboard
/// layout (`typing`), so it wasn't registered, or its registration failed.
pub fn hotkey_problem(
    hotkey: &Hotkey,
    typing: bool,
    registered: Result<(), u32>,
    text: &HostText,
) -> Option<String> {
    if typing {
        let message = Message::new("hotkey-types").arg("hotkey", hotkey.to_string());
        return Some(text.render(&message));
    }
    registered
        .err()
        .map(|error| hotkey_conflict(hotkey, error, text))
}

/// What the user is told when `RegisterHotKey` fails with `error`: another app or Windows holds
/// it (which macOS can't tell), or anything else, with its code.
pub fn hotkey_conflict(hotkey: &Hotkey, error: u32, text: &HostText) -> String {
    let message = if error == ERROR_HOTKEY_ALREADY_REGISTERED {
        Message::new("hotkey-taken")
    } else {
        Message::new("hotkey-failed").arg("error", error.to_string())
    };
    text.render(&message.arg("hotkey", hotkey.to_string()))
}

/// The files Install Plugin…'s Open dialog chose, from its buffer: one file's whole path, or the
/// folder then each name chosen in it.
pub fn chosen_files(buffer: &[u16]) -> Vec<String> {
    let mut names = multi_string(buffer);
    if names.len() < 2 {
        return names;
    }
    let folder = names.remove(0);
    let folder = folder.trim_end_matches('\\');
    names
        .iter()
        .map(|name| format!("{folder}\\{name}"))
        .collect()
}

/// The files a launch was given (its arguments after the program), absolute from its own working
/// folder, since the app already running that it hands them to has its own.
pub fn opened_files(args: impl IntoIterator<Item = OsString>) -> Vec<String> {
    args.into_iter()
        .map(|file| {
            std::path::absolute(&file)
                .map_or(file, PathBuf::into_os_string)
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// The files a later launch handed the running app, from its `WM_COPYDATA`'s units, which any
/// process could have sent: only the well-formed packages' paths.
pub fn handed_files(units: &[u16]) -> Vec<String> {
    units
        .split(|&c| c == 0)
        .take_while(|name| !name.is_empty())
        .filter_map(|name| String::from_utf16(name).ok())
        .filter(|name| is_package(std::path::Path::new(name)))
        .collect()
}

/// Whether the islands are raised over a monitor's full-screen app, which may be topmost itself:
/// while hide in full screen is off. While it is on, the core hides the notch.
pub fn raises_over_full_screen(events: &[SystemEvent], hides: bool) -> bool {
    !hides
        && events
            .iter()
            .any(|e| matches!(e, SystemEvent::FullScreenChanged { on: true, .. }))
}
