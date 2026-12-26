//! The shell's desktop windows don't make a monitor full screen (spec §15.4, ADR 0003): on
//! Windows they are the `Progman` window and the `WorkerW` ones behind the icons.

use notcho_windows::is_desktop;

#[test]
fn the_shells_desktop_windows_are_the_desktop() {
    assert!(is_desktop("Progman"));
    assert!(is_desktop("WorkerW"));
}

#[test]
fn any_other_window_class_is_an_app() {
    for class in [
        "",
        "Chrome_WidgetWin_1",
        "progman",
        "Shell_TrayWnd",
        "WorkerWx",
    ] {
        assert!(!is_desktop(class), "{class}");
    }
}
