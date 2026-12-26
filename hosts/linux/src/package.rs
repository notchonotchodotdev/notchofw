//! What the Linux packages install (spec §22, ADR 0026): the .deb's control file and, from the
//! app's own `desktop` module, the desktop entry, MIME type and icon it would write itself, so the
//! packages install exactly that; and the copyright, which covers the system libraries it links.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::desktop::{ICON, MIME_PACKAGE, Places, desktop_entry};

/// Where the packages put the app: a folder of its own, off `PATH`, where `notcho` is the CLI (§18).
pub const PROGRAM: &str = "/usr/lib/notcho/notcho";

/// The packages' `copyright`, in Debian's machine-readable format.
const COPYRIGHT: &str = "\
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: notcho
Source: https://github.com/notchonotchodotdev/notchofw

Files: *
Copyright: the notcho contributors
License: MIT or Apache-2.0
 notcho is dual-licensed under the MIT licence and the Apache License 2.0, in
 LICENSE-MIT and LICENSE-APACHE beside this file. The Rust crates built into it
 are listed with their licences in THIRD_PARTY_NOTICES, beside it too.
 .
 It links GTK 4 and the libraries GTK uses (GLib, Pango, Cairo, gdk-pixbuf,
 Graphene, HarfBuzz and others, most under the LGPL 2.1 or later) as the
 system's shared libraries. notcho's packages don't contain them: the .deb
 depends on the distribution's packages and the AppImage uses the system's, so
 each can be replaced or rebuilt on its own, as the LGPL asks. Their licences
 and sources come with them (/usr/share/doc/<package>/copyright).
";

/// A release version as Debian orders it: the `-` before a prerelease is `~`, which sorts before
/// the release.
pub fn debian_version(version: &str) -> String {
    version.replacen('-', "~", 1)
}

/// The .deb's file name.
pub fn deb_name(version: &str, arch: &str) -> String {
    format!("notcho_{}_{arch}.deb", debian_version(version))
}

/// The .deb's `DEBIAN/control`, for Debian's `arch`, depending on `depends` (what
/// `dpkg-shlibdeps` finds the app links; none leaves the field out).
pub fn control(version: &str, arch: &str, depends: &str) -> String {
    let depends = depends.trim();
    let depends = if depends.is_empty() {
        String::new()
    } else {
        format!("Depends: {depends}\n")
    };
    format!(
        "Package: notcho\nVersion: {}\nArchitecture: {arch}\n\
         Maintainer: notcho <https://github.com/notchonotchodotdev/notchofw>\n{depends}\
         Section: utils\nPriority: optional\n\
         Description: small plugins at the top of your screen\n \
         notcho shows plugins in a floating island at the top centre of each display.\n",
        debian_version(version)
    )
}

/// What the .deb installs besides the app and its notices, by path under the package's root.
pub fn deb_files(version: &str, arch: &str, depends: &str) -> Vec<(PathBuf, String)> {
    let places = Places::new(PathBuf::from("usr/share"), PathBuf::new(), "notcho");
    vec![
        ("DEBIAN/control".into(), control(version, arch, depends)),
        (places.entry, desktop_entry(PROGRAM)),
        (places.mime, MIME_PACKAGE.to_owned()),
        (places.icon, ICON.to_owned()),
        (
            "usr/share/doc/notcho/copyright".into(),
            COPYRIGHT.to_owned(),
        ),
    ]
}

/// What an AppImage's folder holds at its top, beside the .deb's files: its desktop entry and icon.
pub fn appimage_files() -> Vec<(PathBuf, String)> {
    vec![
        ("notcho.desktop".into(), desktop_entry("notcho")),
        ("notcho.svg".into(), ICON.to_owned()),
    ]
}

/// Writes `files` under `root`, making their folders.
pub fn write(root: &Path, files: &[(PathBuf, String)]) -> io::Result<()> {
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap_or(root))?;
        fs::write(path, text)?;
    }
    Ok(())
}
