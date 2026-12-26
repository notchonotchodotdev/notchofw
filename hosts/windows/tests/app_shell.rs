//! The Windows app shell's decisions (spec §15.6, ADR 0025): the files Install Plugin…'s Open
//! dialog chose, and when the islands are raised over a full-screen app.

use notcho_protocol::event::SystemEvent;
use notcho_protocol::geometry::DisplayId;
use notcho_windows::{chosen_files, raises_over_full_screen};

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
