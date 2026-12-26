//! Where the app keeps its data (spec §14.1): `%LOCALAPPDATA%\notcho`, so the smoke test's
//! temporary `LOCALAPPDATA` is a temporary profile.

use std::ffi::OsString;
use std::path::PathBuf;

use notcho_windows::data_dir;

#[test]
fn the_data_folder_is_under_local_app_data() {
    let local = PathBuf::from("C:")
        .join("Users")
        .join("me")
        .join("AppData")
        .join("Local");
    assert_eq!(
        data_dir(Some(local.clone().into())),
        Some(local.join("notcho"))
    );
}

#[test]
fn without_local_app_data_there_is_none() {
    assert_eq!(data_dir(None), None);
    assert_eq!(data_dir(Some(OsString::new())), None, "set but empty");
}
