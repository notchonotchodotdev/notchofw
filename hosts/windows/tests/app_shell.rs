//! The Windows app shell's decisions (spec §15.6, ADR 0025): the files Install Plugin…'s Open
//! dialog chose, those a second launch hands the running app, and when the islands are raised
//! over a full-screen app.

use std::ffi::OsString;

use notcho_protocol::event::SystemEvent;
use notcho_protocol::geometry::DisplayId;
use notcho_windows::{chosen_files, handed_files, opened_files, raises_over_full_screen};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn one_file_chosen_is_its_whole_path() {
    let one = wide("C:\\Users\\me\\Downloads\\focus.notchoplugin\0\0");
    assert_eq!(
        chosen_files(&one),
        ["C:\\Users\\me\\Downloads\\focus.notchoplugin"]
    );
}

#[test]
fn several_chosen_are_the_folder_then_each_name() {
    let several = wide("C:\\Users\\me\\Downloads\0a.notchoplugin\0b.notchoplugin\0\0");
    assert_eq!(
        chosen_files(&several),
        [
            "C:\\Users\\me\\Downloads\\a.notchoplugin",
            "C:\\Users\\me\\Downloads\\b.notchoplugin"
        ]
    );
    let root = wide("C:\\\0a.notchoplugin\0b.notchoplugin\0\0");
    assert_eq!(
        chosen_files(&root),
        ["C:\\a.notchoplugin", "C:\\b.notchoplugin"],
        "a drive's root ends in its separator"
    );
}

#[test]
fn none_chosen_is_none() {
    assert!(chosen_files(&wide("\0\0")).is_empty());
    assert!(chosen_files(&[]).is_empty());
}

/// The running app has a working folder of its own, so a later launch's files go to it absolute.
#[test]
fn a_later_launch_hands_on_its_files_absolute_from_its_own_folder() {
    let here = std::env::current_dir().unwrap();
    let elsewhere = here.join("b.notchoplugin");
    assert_eq!(
        opened_files([
            OsString::from("a.notchoplugin"),
            elsewhere.clone().into_os_string(),
        ]),
        [
            here.join("a.notchoplugin").to_string_lossy(),
            elsewhere.to_string_lossy()
        ]
    );
    assert_eq!(
        opened_files([OsString::new()]),
        [""],
        "none to make absolute"
    );
    assert!(opened_files([]).is_empty());
}

/// Any process can send the window a `WM_COPYDATA` with the tag, so the running app takes only
/// packages' paths from it, and none ill-formed.
#[test]
fn the_running_app_takes_only_packages_handed_to_it() {
    let mut units = wide("C:\\a.notchoplugin\0C:\\b.NotchoPlugin\0C:\\evil.exe\0");
    units.extend([0xD800]);
    units.extend(wide(
        ".notchoplugin\0C:\\c.notchoplugin\0\0C:\\after.notchoplugin\0",
    ));
    assert_eq!(
        handed_files(&units),
        [
            "C:\\a.notchoplugin",
            "C:\\b.NotchoPlugin",
            "C:\\c.notchoplugin"
        ]
    );
    assert!(handed_files(&wide("notchoplugin\0\0")).is_empty());
    assert!(handed_files(&[]).is_empty());
}

fn full_screen(on: bool) -> SystemEvent {
    SystemEvent::FullScreenChanged {
        display: DisplayId::new("1").unwrap(),
        on,
    }
}

/// With hide in full screen off, the notch stays over a full-screen app, which may be topmost
/// itself; with it on, the core hides the notch.
#[test]
fn a_full_screen_app_raises_the_islands_only_while_they_don_t_hide() {
    assert!(raises_over_full_screen(
        &[full_screen(false), full_screen(true)],
        false
    ));
    assert!(!raises_over_full_screen(&[full_screen(true)], true));
    assert!(!raises_over_full_screen(&[full_screen(false)], false));
    assert!(!raises_over_full_screen(&[SystemEvent::DidWake], false));
    assert!(!raises_over_full_screen(&[], false));
}
