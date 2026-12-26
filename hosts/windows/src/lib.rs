//! notcho-windows — the Windows host (ADR 0025). Its decisions are here and in notcho-hostkit,
//! tested on every OS; the Win32 shell in `main.rs` only calls the system.

use std::ffi::OsString;
use std::path::PathBuf;

/// The app's data folder, `notcho` under `%LOCALAPPDATA%` (`local_app_data`); none when that
/// isn't set. The core refuses a relative one.
pub fn data_dir(local_app_data: Option<OsString>) -> Option<PathBuf> {
    local_app_data
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(path).join("notcho"))
}

/// Whether a top-level window of class `class` is the shell's desktop (`Progman`, or a
/// `WorkerW` behind the icons), which covers every monitor but isn't a full-screen app.
pub fn is_desktop(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW")
}
