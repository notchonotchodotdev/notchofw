//! What a notice shows (spec §6, the `Notifier` port): `NotchoHostKit`'s `NoticeText`, as the
//! Windows host's notification-area balloon takes it, in fixed UTF-16 buffers.

use notcho_hostkit::host_text::HostText;
use notcho_hostkit::notices::{NoticeText, fit_utf16};
use notcho_protocol::wire::Severity;

#[test]
fn the_title_says_how_serious_it_is() {
    let title = |severity| NoticeText::new(severity, None, "m", &HostText::new(&[])).title;
    assert_eq!(title(Severity::Info), "notcho");
    assert_eq!(title(Severity::Warning), "notcho warning");
    assert_eq!(title(Severity::Error), "notcho error");
}

#[test]
fn the_body_names_the_plugin_it_is_about() {
    let notice = NoticeText::new(
        Severity::Error,
        Some("com.example.p"),
        "it crashed",
        &HostText::new(&[]),
    );
    assert_eq!(notice.body, "com.example.p: it crashed");
    assert_eq!(
        NoticeText::new(Severity::Info, None, "installed", &HostText::new(&[])).body,
        "installed"
    );
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[test]
fn a_text_that_fits_is_copied_whole_with_its_terminator() {
    assert_eq!(fit_utf16("abc", 64), utf16("abc"));
    assert_eq!(fit_utf16("abc", 4), utf16("abc"));
    assert_eq!(fit_utf16("", 1), utf16(""));
}

#[test]
fn a_longer_text_is_cut_with_an_ellipsis() {
    assert_eq!(fit_utf16("abcd", 4), utf16("ab…"));
    let cut = fit_utf16(&"x".repeat(300), 256);
    assert_eq!(cut.len(), 256);
    assert_eq!(cut[254..], [0x2026, 0]);
}

#[test]
fn a_cut_never_splits_a_surrogate_pair() {
    // "a😀b" is a, a pair, b: five units with the terminator; four leave room for "a…".
    assert_eq!(fit_utf16("a😀b", 4), utf16("a…"));
    assert_eq!(fit_utf16("a😀b", 5), utf16("a😀b"));
    assert_eq!(fit_utf16("😀😀", 4), utf16("😀…"));
    assert_eq!(fit_utf16("😀😀", 3), utf16("…"));
}

#[test]
fn a_buffer_too_small_for_an_ellipsis_keeps_only_what_fits() {
    assert_eq!(fit_utf16("abc", 2), utf16("…"));
    assert_eq!(fit_utf16("abc", 1), utf16(""));
    assert_eq!(fit_utf16("abc", 0), Vec::<u16>::new());
}

#[test]
fn a_log_line_drops_the_isolation_marks() {
    let notice = NoticeText::new(
        Severity::Warning,
        None,
        "The hotkey \u{2068}Ctrl+Alt+N\u{2069} can't be registered.",
        &HostText::new(&[]),
    );
    assert_eq!(
        notice.log_line(),
        "The hotkey Ctrl+Alt+N can't be registered."
    );
}
