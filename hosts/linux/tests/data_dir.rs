//! Where the app keeps its data (spec §14.1, the XDG Base Directory spec): `notcho` under
//! `$XDG_DATA_HOME`, else under `$HOME/.local/share`, so the smoke test's temporary home is a
//! temporary profile.

use std::ffi::OsString;
use std::path::PathBuf;

use notcho_linux::data_dir;

fn os(s: &str) -> Option<OsString> {
    Some(s.into())
}

#[test]
fn the_data_folder_is_under_xdg_data_home() {
    assert_eq!(
        data_dir(os("/data"), os("/home/me"), "notcho"),
        Some(PathBuf::from("/data/notcho"))
    );
}

#[test]
fn without_xdg_data_home_it_is_under_the_home() {
    let local = Some(PathBuf::from("/home/me/.local/share/notcho"));
    assert_eq!(data_dir(None, os("/home/me"), "notcho"), local);
    assert_eq!(
        data_dir(os(""), os("/home/me"), "notcho"),
        local,
        "set but empty"
    );
    assert_eq!(
        data_dir(os("data"), os("/home/me"), "notcho"),
        local,
        "relative, which the spec says to ignore"
    );
}

#[test]
fn without_a_home_there_is_none() {
    assert_eq!(data_dir(None, None, "notcho"), None);
    assert_eq!(data_dir(None, os(""), "notcho"), None, "set but empty");
}

/// A standalone app keeps its data apart from notcho's (spec §15.8), under its bundle id.
#[test]
fn a_standalone_app_s_folder_is_its_own() {
    assert_eq!(
        data_dir(os("/data"), os("/home/me"), "com.example.weather"),
        Some(PathBuf::from("/data/com.example.weather"))
    );
}
