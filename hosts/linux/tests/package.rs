//! What the Linux packages install (spec §22, ADR 0026): the .deb's control file, and the desktop
//! entry, MIME type, icon and copyright the app's own module makes.

use std::fs;
use std::path::{Path, PathBuf};

use notcho_linux::desktop::{ICON, MIME_PACKAGE, desktop_entry};
use notcho_linux::package::{
    PROGRAM, appimage_files, control, deb_files, deb_name, debian_version, write,
};

#[test]
fn a_prerelease_sorts_before_its_release_in_debian() {
    assert_eq!(debian_version("1.2.0"), "1.2.0");
    assert_eq!(debian_version("1.2.0-rc.1"), "1.2.0~rc.1");
    assert_eq!(
        debian_version("0.0.0-dryrun.7-b"),
        "0.0.0~dryrun.7-b",
        "only the first hyphen starts the prerelease"
    );
}

#[test]
fn the_deb_is_named_for_its_debian_version_and_architecture() {
    assert_eq!(
        deb_name("1.2.0-rc.1", "arm64"),
        "notcho_1.2.0~rc.1_arm64.deb"
    );
}

#[test]
fn the_control_file_names_the_package_its_version_and_what_it_links() {
    let control = control(
        "1.2.0-rc.1",
        "amd64",
        "libc6 (>= 2.39), libgtk-4-1 (>= 4.14.0)",
    );
    assert!(control.starts_with("Package: notcho\nVersion: 1.2.0~rc.1\nArchitecture: amd64\n"));
    assert!(control.contains("\nMaintainer: "));
    assert!(control.contains("\nDepends: libc6 (>= 2.39), libgtk-4-1 (>= 4.14.0)\n"));
    assert!(control.contains("\nDescription: "));
    assert!(control.ends_with('\n'));
    for line in control.lines() {
        assert!(!line.is_empty(), "no blank line ends the paragraph early");
    }
}

#[test]
fn a_control_file_without_dependencies_has_no_depends_field() {
    assert!(!control("1.0.0", "amd64", "").contains("Depends"));
    assert!(!control("1.0.0", "amd64", " \n").contains("Depends"));
}

fn find(files: &[(PathBuf, String)], path: &str) -> String {
    files
        .iter()
        .find(|(p, _)| p == Path::new(path))
        .map(|(_, text)| text.clone())
        .unwrap_or_else(|| panic!("{path} isn't packaged"))
}

#[test]
fn the_deb_installs_the_apps_own_desktop_files_for_everyone() {
    let files = deb_files("1.0.0", "amd64", "libc6");
    assert_eq!(
        find(&files, "DEBIAN/control"),
        control("1.0.0", "amd64", "libc6")
    );
    assert_eq!(
        find(&files, "usr/share/applications/notcho.desktop"),
        desktop_entry(PROGRAM)
    );
    assert_eq!(
        find(&files, "usr/share/mime/packages/notcho.xml"),
        MIME_PACKAGE
    );
    assert_eq!(
        find(&files, "usr/share/icons/hicolor/scalable/apps/notcho.svg"),
        ICON
    );
    assert_eq!(
        PROGRAM, "/usr/lib/notcho/notcho",
        "off PATH, where notcho is the CLI"
    );
}

#[test]
fn the_copyright_covers_notcho_and_the_system_libraries_it_links() {
    let copyright = find(
        &deb_files("1.0.0", "amd64", ""),
        "usr/share/doc/notcho/copyright",
    );
    assert!(copyright.starts_with(
        "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n"
    ));
    assert!(copyright.contains("\nLicense: MIT or Apache-2.0\n"));
    for named in ["THIRD_PARTY_NOTICES", "GTK", "LGPL"] {
        assert!(copyright.contains(named), "{named}");
    }
}

#[test]
fn an_appimage_has_its_entry_and_icon_at_its_top() {
    let files = appimage_files();
    assert_eq!(find(&files, "notcho.desktop"), desktop_entry("notcho"));
    assert_eq!(find(&files, "notcho.svg"), ICON);
    assert_eq!(files.len(), 2);
}

#[test]
fn writing_makes_the_folders_and_replaces_what_is_there() {
    let root = std::env::temp_dir().join(format!("notcho-package-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("a")).unwrap();
    fs::write(root.join("a/b"), "old").unwrap();
    let files = vec![
        (PathBuf::from("a/b"), "new".to_owned()),
        (PathBuf::from("c/d/e"), "deep".to_owned()),
    ];
    write(&root, &files).unwrap();
    assert_eq!(fs::read_to_string(root.join("a/b")).unwrap(), "new");
    assert_eq!(fs::read_to_string(root.join("c/d/e")).unwrap(), "deep");
    fs::write(root.join("f"), "a file").unwrap();
    assert!(
        write(&root, &[(PathBuf::from("f/g"), String::new())]).is_err(),
        "a file in the way fails"
    );
    fs::remove_dir_all(&root).unwrap();
}
