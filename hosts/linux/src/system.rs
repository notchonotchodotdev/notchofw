//! What logind, the clock and the notification server get and give on Linux (spec §15.4,
//! ADR 0026). Sleep, wake, lock, unlock and clock changes are forwarded at once, as on macOS.

use notcho_protocol::event::SystemEvent;
use notcho_protocol::wire::Severity;

/// logind's `PrepareForSleep`: `starting` before sleeping, not after waking.
pub fn sleep(starting: bool) -> SystemEvent {
    if starting {
        SystemEvent::WillSleep
    } else {
        SystemEvent::DidWake
    }
}

/// Whether the screen is locked, heard from the session's `Lock` and `Unlock` signals and its
/// `LockedHint`, which say the same thing: each change is sent once. Unlocked at start.
#[derive(Debug, Default)]
pub struct ScreenLock {
    locked: bool,
}

impl ScreenLock {
    pub fn locked(&mut self, locked: bool) -> Option<SystemEvent> {
        if locked == self.locked {
            return None;
        }
        self.locked = locked;
        Some(if locked {
            SystemEvent::ScreenLocked
        } else {
            SystemEvent::ScreenUnlocked
        })
    }
}

/// How logind is asked for the app's session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionLookup {
    /// `GetSession`, by `XDG_SESSION_ID`.
    Id(String),
    /// `GetSessionByPID`, by the app's process.
    Pid(u32),
}

/// The session the environment names, else the process's.
pub fn session_lookup(xdg_session_id: Option<String>, pid: u32) -> SessionLookup {
    xdg_session_id
        .filter(|id| !id.is_empty())
        .map_or(SessionLookup::Pid(pid), SessionLookup::Id)
}

/// The notification's urgency hint (the Desktop Notifications spec): normal for every notice, an
/// error too, so each times out at the server's default. A critical one stays until clicked on
/// some servers (wf-panel-pi), and one failed install would stay up for good.
pub fn urgency(_severity: Severity) -> u8 {
    1
}

/// The object a portal answers a call on (`org.freedesktop.portal.Request`): named from the
/// caller's unique bus name, without its colon and with dots as underscores, and the call's token.
pub fn request_path(unique_name: &str, token: &str) -> String {
    let sender = unique_name.trim_start_matches(':').replace('.', "_");
    format!("/org/freedesktop/portal/desktop/request/{sender}/{token}")
}
