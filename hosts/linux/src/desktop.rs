//! The app's place on the desktop (spec §15.6, ADR 0026): its desktop entry, which opens plugin
//! packages, the MIME type that names them, its icon, the entry XDG autostart starts at login, where
//! each goes under the XDG base directories, the program they start, whether a package installed
//! them, and the tray icon's picture.

use std::ffi::OsString;
use std::path::PathBuf;
use std::{fs, io};

use notcho_hostkit::login::LoginItem;

/// The MIME type of a plugin package, `*.notchoplugin`.
pub const PACKAGE_TYPE: &str = "application/x-notchoplugin";
/// notcho's desktop entry's file name, as a package installs it; also its id on the desktop. A
/// standalone app's is `<bundle id>.desktop` (`Places::new`).
pub const ENTRY: &str = "notcho.desktop";

/// `$XDG_<name>_HOME` when it is set and absolute, else `fallback` under `$HOME` (the XDG Base
/// Directory spec); none without a home.
pub fn xdg_home(xdg: Option<OsString>, home: Option<OsString>, fallback: &str) -> Option<PathBuf> {
    let xdg = xdg.map(PathBuf::from).filter(|p| p.has_root());
    let home = home.filter(|h| !h.is_empty());
    xdg.or_else(|| home.map(|h| PathBuf::from(h).join(fallback)))
}

/// The program the desktop and autostart entries start: the AppImage file when running from one
/// (`$APPIMAGE`, which its runtime sets, absolute), since `exe` is then inside a mount that goes
/// when it quits; else `exe`.
pub fn program(exe: PathBuf, appimage: Option<OsString>) -> PathBuf {
    appimage
        .map(PathBuf::from)
        .filter(|p| p.has_root())
        .unwrap_or(exe)
}

/// Where a package installs the app's desktop entry: `applications/notcho.desktop` under each
/// absolute folder of `$XDG_DATA_DIRS`, or of `/usr/local/share:/usr/share` when it is unset or
/// empty (the XDG Base Directory spec). Split on `:` on every OS, as XDG does.
pub fn system_entries(data_dirs: Option<OsString>) -> Vec<PathBuf> {
    let dirs = data_dirs
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.to_string_lossy()
        .split(':')
        .map(PathBuf::from)
        .filter(|d| d.has_root())
        .map(|d| d.join("applications").join(ENTRY))
        .collect()
}

/// What the app does with its own desktop entry, MIME type and icon at launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    /// Writes them where they differ from this build's.
    Write,
    /// Removes the user's copies, which would hide the ones a package installed.
    RemoveOwn,
    /// Leaves them be: a standalone app opens no packages (spec §15.8).
    Nothing,
}

/// The registration of an app that `manages_plugins` (notcho) or not (a standalone app), when a
/// package installed notcho's entry (`packaged`, one of `system_entries` exists) or not.
pub fn registration(manages_plugins: bool, packaged: bool) -> Registration {
    match (manages_plugins, packaged) {
        (false, _) => Registration::Nothing,
        (true, true) => Registration::RemoveOwn,
        (true, false) => Registration::Write,
    }
}

/// `program` as one argument of a desktop entry's `Exec` (the Desktop Entry spec): quoted, with
/// `"`, `` ` ``, `$` and `\` escaped inside the quotes, and `%` doubled.
pub fn exec_argument(program: &str) -> String {
    let mut quoted = String::from("\"");
    for c in program.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                // The entry's value is unescaped first, so the quoting backslash is written twice.
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// The app's desktop entry, starting `program`: it opens the plugin packages it is given.
pub fn desktop_entry(program: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=notcho\nComment=Small plugins in the top of \
         your screen\nExec={} %F\nIcon=notcho\nTerminal=false\nCategories=Utility;\n\
         MimeType={PACKAGE_TYPE};\n",
        exec_argument(program)
    )
}

/// The autostart entry that starts `program`, the app `name`, at login.
pub fn autostart_entry(program: &str, name: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec={}\nTerminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_argument(program)
    )
}

/// Launch at login: the autostart entry `entry` at `path` (`Places::autostart`), on while it is
/// there (XDG Autostart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Autostart {
    pub path: PathBuf,
    pub entry: String,
}

impl LoginItem for Autostart {
    fn is_on(&self) -> bool {
        self.path.is_file()
    }

    /// Writes the entry, making its folder, or removes it (already gone is off).
    fn set(&self, on: bool) -> io::Result<()> {
        if on {
            self.path.parent().map_or(Ok(()), fs::create_dir_all)?;
            return fs::write(&self.path, &self.entry);
        }
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            done => done,
        }
    }
}

/// The shared MIME database's description of a plugin package.
pub const MIME_PACKAGE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-notchoplugin">
    <comment>notcho plugin</comment>
    <sub-class-of type="application/zip"/>
    <glob pattern="*.notchoplugin"/>
  </mime-type>
</mime-info>
"#;

/// The app's icon, scalable: the tray's island, a white-outlined black capsule.
pub const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 22 22"><rect x="2.1" y="6.5" width="17.8" height="9" rx="4.5" fill="#000" stroke="#fff" stroke-width="2"/></svg>
"##;

/// Where the desktop files go under `data` (`$XDG_DATA_HOME`) and `config` (`$XDG_CONFIG_HOME`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// The app's entry, `applications/<id>.desktop`, the file name being its id on the desktop.
    pub entry: PathBuf,
    /// The MIME package, `mime/packages/notcho.xml`.
    pub mime: PathBuf,
    /// The database folder `update-mime-database` rebuilds.
    pub mime_database: PathBuf,
    /// notcho's icon, `icons/hicolor/scalable/apps/notcho.svg`.
    pub icon: PathBuf,
    /// The autostart entry, `autostart/<id>.desktop`.
    pub autostart: PathBuf,
}

impl Places {
    /// The places of the app `id`: `notcho`, or a standalone app's bundle id (spec §15.8).
    pub fn new(data: PathBuf, config: PathBuf, id: &str) -> Self {
        let mime_database = data.join("mime");
        let entry = format!("{id}.desktop");
        Self {
            entry: data.join("applications").join(&entry),
            mime: mime_database.join("packages").join("notcho.xml"),
            mime_database,
            icon: data
                .join("icons")
                .join("hicolor")
                .join("scalable")
                .join("apps")
                .join("notcho.svg"),
            autostart: config.join("autostart").join(entry),
        }
    }
}

/// GdkPixbuf's RGBA pixels, `width` × `height` in rows `stride` bytes apart, as the ARGB
/// StatusNotifierItem's `IconPixmap` takes; empty when the rows don't fit `rgba`.
pub fn argb(rgba: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let rows = height
        .checked_sub(1)
        .map_or(0, |last| last * stride + width * 4);
    if rgba.len() < rows {
        return Vec::new();
    }
    (0..height)
        .flat_map(|y| rgba[y * stride..y * stride + width * 4].as_chunks::<4>().0)
        .flat_map(|&[r, g, b, a]| [a, r, g, b])
        .collect()
}

/// The tray icon's picture `size` pixels square, as StatusNotifierItem's `IconPixmap` takes it
/// (ARGB, 32 bits a pixel in network byte order): the island, a white capsule outline with a
/// black inside, across its middle.
pub fn tray_pixmap(size: u32) -> Vec<u8> {
    let s = f64::from(size);
    let (half_height, half_width) = (s * 0.25, s * 0.45);
    let radius = half_height;
    let line = (s / 11.0).max(1.0);
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // Distance outside the capsule centred in the square: negative inside.
            let (dx, dy) = (
                (f64::from(x) + 0.5 - s / 2.0).abs() - (half_width - radius),
                (f64::from(y) + 0.5 - s / 2.0).abs(),
            );
            let outside = dx.max(0.0).hypot(dy) - radius;
            let argb: [u8; 4] = if outside > 0.0 {
                [0, 0, 0, 0]
            } else if outside > -line {
                [255, 255, 255, 255]
            } else {
                [255, 0, 0, 0]
            };
            pixels.extend(argb);
        }
    }
    pixels
}
