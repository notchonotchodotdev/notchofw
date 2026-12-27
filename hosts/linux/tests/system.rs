//! What logind, the clock and the notification server get and give on Linux (spec §15.4,
//! ADR 0026).

use notcho_linux::system::{
    ScreenLock, SessionLookup, request_path, session_lookup, sleep, urgency,
};
use notcho_protocol::event::SystemEvent;
use notcho_protocol::wire::Severity;

/// logind's `PrepareForSleep`: true before sleeping, false after waking.
#[test]
fn prepare_for_sleep_is_sleep_then_wake() {
    assert_eq!(sleep(true), SystemEvent::WillSleep);
    assert_eq!(sleep(false), SystemEvent::DidWake);
}

/// The session's `Lock` and `Unlock` and its `LockedHint` say the same thing: each change once.
#[test]
fn a_lock_is_sent_once_whichever_source_says_it() {
    let mut lock = ScreenLock::default();
    assert_eq!(lock.locked(false), None, "unlocked at start");
    assert_eq!(lock.locked(true), Some(SystemEvent::ScreenLocked));
    assert_eq!(lock.locked(true), None);
    assert_eq!(lock.locked(false), Some(SystemEvent::ScreenUnlocked));
    assert_eq!(lock.locked(false), None);
}

/// The session the app runs in: the one the environment names, else the process's.
#[test]
fn the_session_is_looked_up_by_its_id_else_by_the_process() {
    assert_eq!(
        session_lookup(Some("c2".to_owned()), 42),
        SessionLookup::Id("c2".to_owned())
    );
    assert_eq!(
        session_lookup(Some(String::new()), 42),
        SessionLookup::Pid(42)
    );
    assert_eq!(session_lookup(None, 42), SessionLookup::Pid(42));
}

#[test]
fn every_notice_is_normal_urgency_so_it_times_out() {
    // A critical one stays until clicked on some servers (wf-panel-pi), however many pile up.
    for severity in [Severity::Info, Severity::Warning, Severity::Error] {
        assert_eq!(urgency(severity), 1, "{severity:?}");
    }
}

/// A portal answers on a request object named from the caller's bus name and a token.
#[test]
fn a_portal_request_s_path_is_named_from_the_bus_name() {
    assert_eq!(
        request_path(":1.42", "notcho_bind"),
        "/org/freedesktop/portal/desktop/request/1_42/notcho_bind"
    );
}
