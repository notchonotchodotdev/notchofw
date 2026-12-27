//! The app's place on the desktop (spec §15.6): its desktop entry and MIME type, which open plugin
//! packages, its autostart entry, where each goes, and the tray icon's picture.

use std::ffi::OsString;
use std::path::PathBuf;

use notcho_hostkit::login::LoginItem;
use notcho_linux::desktop::{
    Autostart, ENTRY, ICON, MIME_PACKAGE, PACKAGE_TYPE, Places, Registration, argb,
    autostart_entry, desktop_entry, exec_argument, program, registration, system_entries,
    tray_pixmap, xdg_home,
};

fn os(s: &str) -> Option<OsString> {
    Some(s.into())
}

#[test]
fn an_xdg_folder_is_its_variable_when_absolute_else_under_home() {
    assert_eq!(
        xdg_home(os("/x/state"), os("/home/u"), ".local/state"),
        Some(PathBuf::from("/x/state"))
    );
    assert_eq!(
        xdg_home(os("relative"), os("/home/u"), ".local/state"),
        Some(PathBuf::from("/home/u/.local/state")),
        "a relative one is ignored"
    );
    assert_eq!(
        xdg_home(None, os("/home/u"), ".config"),
        Some(PathBuf::from("/home/u/.config"))
    );
    assert_eq!(xdg_home(None, os(""), ".config"), None, "an empty home");
    assert_eq!(xdg_home(None, None, ".config"), None);
}

#[test]
fn a_program_is_one_quoted_exec_argument() {
    assert_eq!(
        exec_argument("/opt/notcho/notcho"),
        r#""/opt/notcho/notcho""#
    );
    assert_eq!(
        exec_argument("/home/a b/notcho"),
        r#""/home/a b/notcho""#,
        "a space stays inside the quotes"
    );
    assert_eq!(
        exec_argument(r#"/x/"q"/`b`/$v/\s/100%"#),
        r#""/x/\\"q\\"/\\`b\\`/\\$v/\\\s/100%%""#,
        "reserved characters escaped, the backslash written twice, % doubled"
    );
}

#[test]
fn the_desktop_entry_opens_packages_with_the_program() {
    let entry = desktop_entry("/opt/n b/notcho");
    assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
    assert!(entry.contains("\nName=notcho\n"));
    assert!(entry.contains("\nExec=\"/opt/n b/notcho\" %F\n"));
    assert!(entry.contains(&format!("\nMimeType={PACKAGE_TYPE};\n")));
}

#[test]
fn the_autostart_entry_starts_the_program_at_login() {
    let entry = autostart_entry("/opt/notcho", "notcho");
    assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
    assert!(entry.contains("\nExec=\"/opt/notcho\"\n"));
    assert!(entry.contains("\nX-GNOME-Autostart-enabled=true\n"));
    assert!(entry.contains("\nName=notcho\n"));
}

/// A standalone app (spec §15.8) starts at login under its own name and entry, beside notcho's.
#[test]
fn a_standalone_app_s_entries_are_its_own() {
    let entry = autostart_entry("/opt/weather/Weather", "Weather");
    assert!(entry.contains("\nName=Weather\n"));
    let places = Places::new("/d".into(), "/c".into(), "com.example.weather");
    assert_eq!(
        places.autostart,
        PathBuf::from("/c/autostart/com.example.weather.desktop")
    );
    assert_eq!(
        places.entry,
        PathBuf::from("/d/applications/com.example.weather.desktop")
    );
}

/// A standalone app's tray icon is its own picture, which GdkPixbuf gives as RGBA rows that may be
/// padded; StatusNotifierItem takes ARGB.
#[test]
fn rgba_rows_become_the_tray_s_argb() {
    let rgba = [
        1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 9, 10, 11, 12, 13, 14, 15, 16, 0, 0,
    ];
    assert_eq!(
        argb(&rgba, 2, 2, 10),
        [4, 1, 2, 3, 8, 5, 6, 7, 12, 9, 10, 11, 16, 13, 14, 15]
    );
    assert_eq!(
        argb(&rgba[..18], 2, 2, 10).len(),
        16,
        "the last row needs no padding"
    );
    assert!(
        argb(&rgba[..17], 2, 2, 10).is_empty(),
        "too short for its rows"
    );
    assert!(argb(&rgba[..9], 2, 2, 10).is_empty());
}

#[test]
fn the_mime_type_names_notchoplugin_files() {
    assert!(MIME_PACKAGE.contains(&format!(r#"<mime-type type="{PACKAGE_TYPE}">"#)));
    assert!(MIME_PACKAGE.contains(r#"<glob pattern="*.notchoplugin"/>"#));
}

#[test]
fn each_file_goes_under_its_xdg_folder() {
    let places = Places::new("/d".into(), "/c".into(), "notcho");
    assert_eq!(
        places.entry,
        PathBuf::from("/d/applications/notcho.desktop")
    );
    assert_eq!(places.mime, PathBuf::from("/d/mime/packages/notcho.xml"));
    assert_eq!(places.mime_database, PathBuf::from("/d/mime"));
    assert_eq!(
        places.icon,
        PathBuf::from("/d/icons/hicolor/scalable/apps/notcho.svg")
    );
    assert_eq!(
        places.autostart,
        PathBuf::from("/c/autostart/notcho.desktop")
    );
}

/// The pixel at `(x, y)` of a `size`-square ARGB picture.
fn pixel(pixels: &[u8], size: usize, x: usize, y: usize) -> [u8; 4] {
    let at = (y * size + x) * 4;
    pixels[at..at + 4].try_into().unwrap()
}

#[test]
fn the_tray_icon_is_a_white_outlined_black_capsule_on_clear() {
    let pixels = tray_pixmap(22);
    assert_eq!(pixels.len(), 22 * 22 * 4);
    assert_eq!(pixel(&pixels, 22, 0, 0), [0, 0, 0, 0], "clear corner");
    assert_eq!(pixel(&pixels, 22, 11, 2), [0, 0, 0, 0], "clear above it");
    assert_eq!(pixel(&pixels, 22, 11, 11), [255, 0, 0, 0], "black inside");
    assert_eq!(
        pixel(&pixels, 22, 11, 6),
        [255, 255, 255, 255],
        "its top edge white"
    );
    assert_eq!(
        pixel(&pixels, 22, 2, 11),
        [255, 255, 255, 255],
        "its left edge white"
    );
    assert_eq!(pixel(&pixels, 22, 0, 11), [0, 0, 0, 0], "clear beside it");
    assert_eq!(
        pixel(&pixels, 22, 11, 5),
        [255, 255, 255, 255],
        "its edge is in"
    );
    assert_eq!(
        pixel(&pixels, 22, 11, 7),
        [255, 0, 0, 0],
        "the line ends inside"
    );
    for y in 0..22 {
        for x in 0..22 {
            let mirrored = (pixel(&pixels, 22, 21 - x, y), pixel(&pixels, 22, x, 21 - y));
            let at = pixel(&pixels, 22, x, y);
            assert_eq!(mirrored, (at, at), "symmetric at {x}, {y}");
        }
    }
}

#[test]
fn the_desktop_entry_shows_the_apps_icon() {
    assert!(desktop_entry("/opt/notcho").contains("\nIcon=notcho\n"));
}

#[test]
fn the_icon_is_a_scalable_white_outlined_black_capsule() {
    assert!(ICON.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
    assert!(ICON.contains("fill=\"#000\""));
    assert!(ICON.contains("stroke=\"#fff\""));
    assert!(ICON.ends_with("</svg>\n"));
}

#[test]
fn from_an_appimage_the_program_is_the_appimage_file() {
    let exe = PathBuf::from("/tmp/.mount_notchoX/usr/lib/notcho/notcho");
    assert_eq!(
        program(exe.clone(), os("/home/u/notcho-1.2.0-x86_64.AppImage")),
        PathBuf::from("/home/u/notcho-1.2.0-x86_64.AppImage"),
        "its mount is gone after it quits"
    );
    assert_eq!(program(exe.clone(), None), exe);
    assert_eq!(program(exe.clone(), os("")), exe, "an empty one");
    assert_eq!(
        program(exe.clone(), os("notcho.AppImage")),
        exe,
        "a relative one"
    );
}

#[test]
fn a_package_installs_the_entry_under_the_xdg_data_dirs() {
    let entry = |dir: &str| PathBuf::from(dir).join("applications").join(ENTRY);
    assert_eq!(
        system_entries(os("/usr/share:relative:/opt/x/share")),
        vec![entry("/usr/share"), entry("/opt/x/share")],
        "a relative one is ignored"
    );
    assert_eq!(
        system_entries(None),
        vec![entry("/usr/local/share"), entry("/usr/share")]
    );
    assert_eq!(
        system_entries(os("")),
        vec![entry("/usr/local/share"), entry("/usr/share")],
        "an empty one is unset"
    );
}

/// notcho registers its desktop entry, MIME type and icon unless a package installed its entry
/// (then the user's copies go); a standalone app (spec §15.8) opens no packages, so it registers
/// nothing and removes nothing, packaged or not.
#[test]
fn only_notcho_registers_and_only_when_no_package_did() {
    assert_eq!(registration(true, false), Registration::Write);
    assert_eq!(registration(true, true), Registration::RemoveOwn);
    assert_eq!(registration(false, false), Registration::Nothing);
    assert_eq!(registration(false, true), Registration::Nothing);
}

/// A standalone app run from an AppImage starts at login as the AppImage, under its own name and
/// entry, which never is notcho's packaged one.
#[test]
fn a_standalone_app_image_starts_at_login_as_itself() {
    let exe = program(
        "/tmp/.mount_x/Weather".into(),
        Some("/apps/Weather.AppImage".into()),
    );
    let entry = autostart_entry(&exe.to_string_lossy(), "Weather");
    assert!(entry.contains("\nExec=\"/apps/Weather.AppImage\"\n"));
    assert!(entry.contains("\nName=Weather\n"));
    let places = Places::new("/d".into(), "/c".into(), "com.example.weather");
    assert_ne!(places.entry.file_name(), Some(ENTRY.as_ref()));
    assert_eq!(
        Places::new("/d".into(), "/c".into(), "notcho")
            .entry
            .file_name(),
        Some(ENTRY.as_ref()),
        "notcho's own is the one a package installs"
    );
}

/// Launch at login is the autostart entry (XDG Autostart): on while it is there.
#[test]
fn launch_at_login_writes_the_autostart_entry_and_removes_it() {
    let config = tempfile::tempdir().unwrap();
    let path = config.path().join("autostart").join("notcho.desktop");
    let item = Autostart {
        path: path.clone(),
        entry: "[Desktop Entry]\n".into(),
    };
    assert!(!item.is_on());
    item.set(true).unwrap();
    assert!(item.is_on(), "its folder made");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[Desktop Entry]\n");
    item.set(false).unwrap();
    assert!(!item.is_on());
    item.set(false).unwrap();
    assert!(!item.is_on(), "already gone is off");
}

#[test]
fn launch_at_login_says_why_it_can_t_change() {
    let config = tempfile::tempdir().unwrap();
    // A file where the autostart folder goes.
    std::fs::write(config.path().join("autostart"), "").unwrap();
    let item = Autostart {
        path: config.path().join("autostart").join("notcho.desktop"),
        entry: String::new(),
    };
    assert!(item.set(true).is_err());
    // Windows, where the tests also run, reports a path through a file as not found.
    if cfg!(unix) {
        assert!(item.set(false).is_err(), "not a missing entry");
    }
    let folder = Autostart {
        path: config.path().to_owned(),
        entry: String::new(),
    };
    assert!(folder.set(true).is_err(), "a folder in its place");
    assert!(
        folder.set(false).is_err(),
        "a folder isn't removed as an entry"
    );
}
