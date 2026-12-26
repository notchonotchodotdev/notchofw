//! notcho-linux — the Linux host (ADR 0026). Its decisions are here and in notcho-hostkit, tested
//! on every OS; the GTK shell in `shell.rs` only calls the system.

pub mod appearance;
pub mod fields;
pub mod format;
pub mod hotkeys;
pub mod icons;
pub mod keys;
#[cfg(all(target_os = "linux", not(loom)))]
pub mod render;
pub mod system;

use std::ffi::OsString;
use std::path::PathBuf;

use notcho_hostkit::displays::Monitor;
use notcho_hostkit::geometry::{PixelRect, Rect};
use notcho_protocol::geometry::DisplayId;

/// The app's data folder: `notcho` under `$XDG_DATA_HOME`, or under `$HOME/.local/share` when
/// that isn't set or isn't absolute (the XDG Base Directory spec); none without a home.
pub fn data_dir(xdg_data_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let xdg = xdg_data_home.map(PathBuf::from).filter(|p| p.has_root());
    let home = home.filter(|h| !h.is_empty());
    xdg.or_else(|| home.map(|h| PathBuf::from(h).join(".local").join("share")))
        .map(|data| data.join("notcho"))
}

/// A GTK monitor (the `index`th) as the core takes it: its geometry, in GTK's logical pixels,
/// which are the core's points (ADR 0026), at `scale` pixels a point, rounded to its pixels. No
/// notch, and no menu bar, since GTK 4 doesn't report the work area. Named by its connector
/// (`DP-1`), else its index; none for what the core would refuse.
pub fn monitor(connector: Option<&str>, index: u32, bounds: Rect, scale: f64) -> Option<Monitor> {
    let index = index.to_string();
    let id = DisplayId::new(connector.filter(|c| !c.is_empty()).unwrap_or(&index)).ok()?;
    let px = |v: f64| (v * scale).round() as i32;
    let rect = PixelRect {
        left: px(bounds.x),
        top: px(bounds.y),
        right: px(bounds.max_x()),
        bottom: px(bounds.max_y()),
    };
    Monitor::new(id, rect, rect, scale, false)
}
