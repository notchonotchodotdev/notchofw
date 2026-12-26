//! What the system tells the island's windows, as host events (spec §15.4, §15.5, ADR 0025):
//! `NotchoHostKit`'s `SystemMonitor` and `observeAppearance`, from Win32's messages and settings.

use notcho_protocol::bridge::ColorScheme;
use notcho_protocol::event::{Appearance, SystemEvent};
use notcho_windows::{Change, appearance, change, dark, multi_string};

const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_TIMECHANGE: u32 = 0x001E;
const WM_DISPLAYCHANGE: u32 = 0x007E;
const WM_POWERBROADCAST: u32 = 0x0218;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WM_DPICHANGED: u32 = 0x02E0;

fn system(event: SystemEvent) -> Option<Change> {
    Some(Change::System(event))
}

#[test]
fn sleep_wake_lock_unlock_and_the_clock_are_forwarded() {
    let cases = [
        (WM_POWERBROADCAST, 0x4, system(SystemEvent::WillSleep)),
        (WM_POWERBROADCAST, 0x12, system(SystemEvent::DidWake)),
        (WM_WTSSESSION_CHANGE, 0x7, system(SystemEvent::ScreenLocked)),
        (
            WM_WTSSESSION_CHANGE,
            0x8,
            system(SystemEvent::ScreenUnlocked),
        ),
        (WM_TIMECHANGE, 0, system(SystemEvent::ClockChanged)),
    ];
    for (message, wparam, expected) in cases {
        assert_eq!(
            change(message, wparam, None, true),
            expected,
            "{message:#x} {wparam:#x}"
        );
    }
}

/// Every window gets the broadcasts: only the first one's count, so each is sent once.
#[test]
fn only_the_first_windows_system_messages_count() {
    for (message, wparam) in [
        (WM_POWERBROADCAST, 0x4),
        (WM_POWERBROADCAST, 0x12),
        (WM_WTSSESSION_CHANGE, 0x7),
        (WM_TIMECHANGE, 0),
    ] {
        assert_eq!(change(message, wparam, None, false), None, "{message:#x}");
    }
}

/// A resume by the user also sends `PBT_APMRESUMESUSPEND` after `PBT_APMRESUMEAUTOMATIC`, which
/// comes on every resume: one wake each. Other power and session events say nothing.
#[test]
fn other_power_and_session_events_are_ignored() {
    for (message, wparam) in [
        (WM_POWERBROADCAST, 0x7),
        (WM_POWERBROADCAST, 0xA),
        (WM_POWERBROADCAST, 0x8013),
        (WM_WTSSESSION_CHANGE, 0x1),
        (WM_WTSSESSION_CHANGE, 0x5),
        (0x0200, 0),
    ] {
        assert_eq!(
            change(message, wparam, None, true),
            None,
            "{message:#x} {wparam:#x}"
        );
    }
}

/// A display added, removed or re-moded, a scale changed, or the taskbar moved (the work area):
/// the monitors are read again on any window, since `DisplaysWatch` sends only a change.
#[test]
fn display_changes_on_any_window_read_the_monitors_again() {
    for first in [true, false] {
        assert_eq!(
            change(WM_DISPLAYCHANGE, 32, None, first),
            Some(Change::Displays)
        );
        assert_eq!(
            change(WM_DPICHANGED, 0x0090_0090, None, first),
            Some(Change::Displays)
        );
        assert_eq!(
            change(WM_SETTINGCHANGE, 0x2F, None, first),
            Some(Change::Displays)
        );
    }
}

/// Client area animation (Reduce Motion), high contrast, the regional format (`intl`) and light
/// or dark mode (`ImmersiveColorSet`) read the appearance again; it is sent only when it changed.
#[test]
fn appearance_settings_read_the_appearance_again() {
    for (wparam, area) in [
        (0x1043, None),
        (0x43, None),
        (0, Some("intl")),
        (0, Some("ImmersiveColorSet")),
    ] {
        assert_eq!(
            change(WM_SETTINGCHANGE, wparam, area, false),
            Some(Change::Appearance),
            "{wparam:#x} {area:?}"
        );
    }
}

#[test]
fn other_settings_are_ignored() {
    for (wparam, area) in [
        (0, None),
        (0, Some("Environment")),
        (0, Some("Policy")),
        (0x0014, None),
        (0x2F, Some("intl")),
        (usize::MAX, None),
    ] {
        let expected = (wparam == 0x2F).then_some(Change::Displays);
        assert_eq!(
            change(WM_SETTINGCHANGE, wparam, area, true),
            expected,
            "{wparam:#x} {area:?}"
        );
    }
}

#[test]
fn the_appearance_is_the_protocols() {
    let languages = vec!["fr-CA".to_owned(), "en-US".to_owned()];
    assert_eq!(
        appearance(true, false, "fr-CA".into(), languages.clone(), false),
        Appearance {
            reduce_motion: false,
            increase_contrast: false,
            locale: "fr-CA".into(),
            right_to_left: false,
            languages,
            color_scheme: ColorScheme::Light,
        }
    );
}

/// Animations off is Reduce Motion, so the core asks for `crossFade` (§15.5); high contrast is
/// Increase Contrast.
#[test]
fn no_animations_reduce_motion_and_high_contrast_increases_it() {
    let a = appearance(false, true, "en-US".into(), Vec::new(), true);
    assert!(a.reduce_motion);
    assert!(a.increase_contrast);
    assert_eq!(a.color_scheme, ColorScheme::Dark);
}

/// The renderer's rule on the first preferred language, as on macOS, so the core and the trees
/// agree on the direction; the regional format doesn't decide it.
#[test]
fn right_to_left_follows_the_first_preferred_language() {
    let rtl = |languages: &[&str]| {
        let languages = languages.iter().map(|l| (*l).to_owned()).collect();
        appearance(true, false, "en-US".into(), languages, false).right_to_left
    };
    assert!(rtl(&["ar-SA", "en-US"]));
    assert!(rtl(&["he-IL"]));
    assert!(!rtl(&["en-US", "ar-SA"]));
    assert!(!rtl(&[]));
}

fn wide(multi: &str) -> Vec<u16> {
    multi.encode_utf16().collect()
}

/// `GetUserPreferredUILanguages`' list: names each ended by a NUL, the list by another.
#[test]
fn the_preferred_languages_are_read_from_a_multi_string() {
    assert_eq!(multi_string(&wide("fr-CA\0en-US\0\0")), ["fr-CA", "en-US"]);
    assert_eq!(multi_string(&wide("en-US\0\0")), ["en-US"]);
    assert!(multi_string(&wide("\0")).is_empty());
    assert!(multi_string(&[]).is_empty());
    assert_eq!(
        multi_string(&wide("de-DE\0\0ignored\0\0")),
        ["de-DE"],
        "the list ends at the empty name"
    );
    assert_eq!(multi_string(&wide("ja-JP")), ["ja-JP"], "unterminated");
}

/// `AppsUseLightTheme` under `HKCU\…\Themes\Personalize`: 0 is dark; missing (before Windows 10's
/// dark mode, or never set) is light.
#[test]
fn dark_mode_is_apps_not_using_the_light_theme() {
    assert!(dark(Some(0)));
    assert!(!dark(Some(1)));
    assert!(!dark(None));
}
