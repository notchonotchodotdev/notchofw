//! One app per id (spec §15.6, ADR 0026): the first launch owns a name on the session bus, and a
//! later launch hands it its files over D-Bus and quits, as opening a package from the file
//! manager does while the app runs. Launched again without one, the app opens Settings, which is
//! the way in on a desktop without a tray.

use std::path::{Path, PathBuf};

use notcho_hostkit::packages::is_package;

/// The interface the app serves for its later launches.
pub const INTERFACE: &str = "dev.notchonotcho.Instance";
/// The object serving it.
pub const OBJECT_PATH: &str = "/dev/notchonotcho/Instance";

/// The session bus name the app `id` (`notcho`, or a standalone app's bundle id) owns while it
/// runs: under `INTERFACE`, each part of the id a bus name element (`-` as `_`, which an id never
/// has; `_` before a leading digit). An id too long for a bus name gets none from the bus.
pub fn bus_name(id: &str) -> String {
    let parts = id.split('.').map(|part| {
        let part = part.replace('-', "_");
        if part.starts_with(|c: char| c.is_ascii_digit()) {
            format!("_{part}")
        } else {
            part
        }
    });
    std::iter::once(INTERFACE.to_owned())
        .chain(parts)
        .collect::<Vec<_>>()
        .join(".")
}

/// Whether `RequestName`'s `reply` made this launch the name's owner: it is the primary owner
/// (1), or already was (4); not when another launch owns it (3, or 2 queued behind it).
pub fn owns(reply: u32) -> bool {
    matches!(reply, 1 | 4)
}

/// The files a launch was given, absolute from its working folder `cwd`, since the app it hands
/// them to has its own.
pub fn absolute(files: impl IntoIterator<Item = PathBuf>, cwd: &Path) -> Vec<PathBuf> {
    files.into_iter().map(|file| cwd.join(file)).collect()
}

/// The files a later launch handed over `Open`, which any client of the session bus may call:
/// only the absolute paths of packages, as a launch hands them. Absolute as Linux has it (from
/// `/`), whatever OS runs the tests.
pub fn handed(files: Vec<PathBuf>) -> Vec<PathBuf> {
    files
        .into_iter()
        .filter(|file| file.has_root() && is_package(file))
        .collect()
}

/// What the running app does for a later launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relaunch {
    /// Installs the packages it was given.
    Install(Vec<PathBuf>),
    /// Opens Settings.
    Settings,
}

/// A later launch with `files`: notcho installs them; without any, or in a standalone app, which
/// installs none (spec §15.8), Settings opens.
pub fn relaunched(files: Vec<PathBuf>, manages_plugins: bool) -> Relaunch {
    if files.is_empty() || !manages_plugins {
        Relaunch::Settings
    } else {
        Relaunch::Install(files)
    }
}
