//! The plugins the app bundles (spec §15.6): when to install one. The version last offered is
//! remembered per plugin id, so one the user uninstalled is never installed again, by that version
//! or a later one, while a newer bundled version updates one still installed.

use notcho_protocol::manifest::Version;

/// Whether `version` is newer than the version last `offered`, so it is offered and remembered.
#[must_use]
pub fn is_new(version: &Version, offered: Option<&Version>) -> bool {
    offered.is_none_or(|offered| offered < version)
}

/// Whether to install a new `version` (see [`is_new`]) of a bundled plugin: the first one offered
/// unless it is installed, a later one only to update an older one still `installed`. One that is
/// installed at that version or later stays as it is.
#[must_use]
pub fn wanted(offered: Option<&Version>, installed: Option<&Version>, version: &Version) -> bool {
    match installed {
        Some(installed) => installed < version,
        None => offered.is_none(),
    }
}
