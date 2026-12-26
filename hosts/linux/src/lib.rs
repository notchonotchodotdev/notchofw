//! notcho-linux — the Linux host (ADR 0026). Its decisions are here and in notcho-hostkit, tested
//! on every OS; the GTK shell in `shell.rs` only calls the system.

use std::ffi::OsString;
use std::path::PathBuf;

use notcho_hostkit::geometry::Rect;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect as WireRect};

/// The app's data folder: `notcho` under `$XDG_DATA_HOME`, or under `$HOME/.local/share` when
/// that isn't set or isn't absolute (the XDG Base Directory spec); none without a home.
pub fn data_dir(xdg_data_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let xdg = xdg_data_home.map(PathBuf::from).filter(|p| p.has_root());
    let home = home.filter(|h| !h.is_empty());
    xdg.or_else(|| home.map(|h| PathBuf::from(h).join(".local").join("share")))
        .map(|data| data.join("notcho"))
}

/// A GTK monitor as the core takes it: its geometry, in GTK's logical pixels, which are the
/// core's points (ADR 0026), at `scale` pixels a point; no notch, and no menu bar, since GTK 4
/// doesn't report the work area. Named by its connector (`DP-1`), else `0`; none for what the
/// core would refuse.
pub fn display(connector: Option<&str>, bounds: Rect, scale: f64) -> Option<DisplayInfo> {
    // shortcut: the one display the app shows so far is named `0` without a connector; NOT-444 names each.
    let id = DisplayId::new(connector.filter(|c| !c.is_empty()).unwrap_or("0")).ok()?;
    let bounds = WireRect::new(bounds.x, bounds.y, bounds.width, bounds.height).ok()?;
    DisplayInfo::new(id, bounds, scale, None, 0.0, false).ok()
}
