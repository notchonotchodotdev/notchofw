//! What a notice shows (the `Notifier` port, spec §6): `NotchoHostKit`'s `NoticeText`.

use notcho_protocol::wire::Severity;

use crate::host_text::HostText;

/// A notice as the host shows it: titled by how serious it is, the plugin it is about before
/// its message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeText {
    pub title: String,
    pub body: String,
}

impl NoticeText {
    pub fn new(severity: Severity, plugin: Option<&str>, message: &str, text: &HostText) -> Self {
        let title = match severity {
            Severity::Info => text.say("notice-info"),
            Severity::Warning => text.say("notice-warning"),
            Severity::Error => text.say("notice-error"),
        };
        let body = plugin.map_or_else(|| message.to_owned(), |p| format!("{p}: {message}"));
        Self { title, body }
    }
}

impl NoticeText {
    /// The body as a log line reads it: plain, without the marks that isolate its arguments.
    pub fn log_line(&self) -> String {
        self.body.replace(['\u{2068}', '\u{2069}'], "")
    }
}

/// `text` as NUL-terminated UTF-16 in at most `capacity` units, for a fixed Win32 buffer: whole,
/// or cut at a character with `…`.
pub fn fit_utf16(text: &str, capacity: usize) -> Vec<u16> {
    let Some(room) = capacity.checked_sub(1) else {
        return Vec::new();
    };
    let mut units: Vec<u16> = text.encode_utf16().collect();
    if units.len() > room {
        let mut keep = room.saturating_sub(1);
        // Not between the two halves of a surrogate pair.
        if keep > 0 && (0xD800..0xDC00).contains(&units[keep - 1]) {
            keep -= 1;
        }
        units.truncate(keep);
        units.extend((room > 0).then_some(0x2026));
    }
    units.push(0);
    units
}
