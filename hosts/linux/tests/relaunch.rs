//! One app per id (T-2206a): a later launch hands its files to the running app, or opens its
//! Settings.

use std::path::{Path, PathBuf};

use notcho_linux::relaunch::{Relaunch, absolute, bus_name, handed, owns, relaunched};

#[test]
fn notcho_owns_its_own_name() {
    assert_eq!(bus_name("notcho"), "dev.notchonotcho.Instance.notcho");
}

#[test]
fn a_standalone_app_owns_one_from_its_bundle_id() {
    assert_eq!(
        bus_name("com.example.weather"),
        "dev.notchonotcho.Instance.com.example.weather"
    );
}

#[test]
fn hyphens_and_leading_digits_become_bus_name_elements() {
    assert_eq!(
        bus_name("com.1password.my-app2"),
        "dev.notchonotcho.Instance.com._1password.my_app2"
    );
}

#[test]
fn only_the_name_s_owner_serves_later_launches() {
    assert!(owns(1));
    assert!(owns(4));
    assert!(!owns(3));
    assert!(!owns(2));
}

#[test]
fn files_are_handed_over_absolute() {
    let cwd = Path::new("/home/me/Downloads");
    let files = absolute(
        [
            PathBuf::from("a.notchoplugin"),
            PathBuf::from("/tmp/b.notchoplugin"),
        ],
        cwd,
    );
    assert_eq!(
        files,
        [
            PathBuf::from("/home/me/Downloads/a.notchoplugin"),
            PathBuf::from("/tmp/b.notchoplugin"),
        ]
    );
    assert!(absolute([], cwd).is_empty());
}

#[test]
fn a_later_launch_with_files_installs_them_in_notcho() {
    let files = vec![PathBuf::from("/tmp/a.notchoplugin")];
    assert_eq!(relaunched(files.clone(), true), Relaunch::Install(files));
}

#[test]
fn a_later_launch_without_files_opens_settings() {
    assert_eq!(relaunched(Vec::new(), true), Relaunch::Settings);
}

#[test]
fn a_standalone_app_opens_settings_whatever_it_is_given() {
    let files = vec![PathBuf::from("/tmp/a.notchoplugin")];
    assert_eq!(relaunched(files, false), Relaunch::Settings);
    assert_eq!(relaunched(Vec::new(), false), Relaunch::Settings);
}

/// `Open` is any session bus client's to call: only absolute package paths are taken.
#[test]
fn only_absolute_package_paths_are_taken_from_open() {
    let files = [
        "/home/a/Focus.notchoplugin",
        "/home/a/Timer.NotchoPlugin",
        "relative.notchoplugin",
        "/home/a/notes.txt",
        "/home/a/notchoplugin",
        "",
    ]
    .map(PathBuf::from);
    assert_eq!(handed(files.to_vec()), files[..2].to_vec());
}
