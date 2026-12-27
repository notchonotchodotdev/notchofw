//! The plugin packages the user opens (spec §15.6, `NotchoHostKit`'s `PackageOpener`): with
//! Install Plugin…, or by opening a `.notchoplugin` file. A file that isn't one, or one the core
//! refuses at once, is an error notice naming the file; a corrupt package is the core's own notice.

use std::path::Path;

use notcho_protocol::wire::Severity;

use crate::host_text::{HostText, Message};
use crate::notices::NoticeText;

pub const EXTENSION: &str = "notchoplugin";

pub fn is_package(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

pub fn not_a_package(path: &Path, text: &HostText) -> NoticeText {
    let reason = text.say("package-not-a-package");
    not_installed(path, &reason, text)
}

/// `path` couldn't be installed, for `reason`.
pub fn not_installed(path: &Path, reason: &str, text: &HostText) -> NoticeText {
    let file = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let message = Message::new("package-not-installed")
        .arg("file", file.into_owned())
        .arg("reason", reason);
    NoticeText::new(Severity::Error, None, &text.render(&message), text)
}
