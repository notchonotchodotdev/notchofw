//! The app's place on the desktop (spec §15.6, ADR 0026): its desktop entry, which opens plugin
//! packages, the MIME type that names them, the entry XDG autostart starts at login, where each
//! goes under the XDG base directories, and the tray icon's picture.

use std::ffi::OsString;
use std::path::PathBuf;

/// The MIME type of a plugin package, `*.notchoplugin`.
pub const PACKAGE_TYPE: &str = "application/x-notchoplugin";
/// The desktop entry's file name, which is also the app's id on the desktop.
pub const ENTRY: &str = "notcho.desktop";

/// `$XDG_<name>_HOME` when it is set and absolute, else `fallback` under `$HOME` (the XDG Base
/// Directory spec); none without a home.
pub fn xdg_home(xdg: Option<OsString>, home: Option<OsString>, fallback: &str) -> Option<PathBuf> {
    let xdg = xdg.map(PathBuf::from).filter(|p| p.has_root());
    let home = home.filter(|h| !h.is_empty());
    xdg.or_else(|| home.map(|h| PathBuf::from(h).join(fallback)))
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
         your screen\nExec={} %F\nTerminal=false\nCategories=Utility;\nMimeType={PACKAGE_TYPE};\n",
        exec_argument(program)
    )
}

/// The autostart entry that starts `program` at login.
pub fn autostart_entry(program: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=notcho\nExec={}\nTerminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_argument(program)
    )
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

/// Where the desktop files go under `data` (`$XDG_DATA_HOME`) and `config` (`$XDG_CONFIG_HOME`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// The app's entry, `applications/notcho.desktop`.
    pub entry: PathBuf,
    /// The MIME package, `mime/packages/notcho.xml`.
    pub mime: PathBuf,
    /// The database folder `update-mime-database` rebuilds.
    pub mime_database: PathBuf,
    /// The autostart entry, `autostart/notcho.desktop`.
    pub autostart: PathBuf,
}

impl Places {
    pub fn new(data: PathBuf, config: PathBuf) -> Self {
        let mime_database = data.join("mime");
        Self {
            entry: data.join("applications").join(ENTRY),
            mime: mime_database.join("packages").join("notcho.xml"),
            mime_database,
            autostart: config.join("autostart").join(ENTRY),
        }
    }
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
