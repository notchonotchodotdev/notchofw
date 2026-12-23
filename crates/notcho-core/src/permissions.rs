//! Grants and the check on every host call (spec §13.1, §11.3). The manifest declares, the user
//! grants, and [`Permissions::check`] refuses a call whose permission is missing either, or that
//! needs a user gesture and comes more than [`GESTURE_WINDOW`] after the plugin's last handler.

use std::collections::BTreeMap;
use std::time::Duration;

use notcho_protocol::bridge::{HostApi, HostError, HostErrorName};
use notcho_protocol::permission::Permission;

/// How long after a handler starts its plugin may call a gesture-gated API.
pub const GESTURE_WINDOW: Duration = Duration::from_secs(1);

/// A plugin's grants changed; the plugin gets a `permissions` event with what it now has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionsChanged {
    pub plugin: String,
    pub granted: Vec<Permission>,
}

/// Every plugin's grants and the start of its latest user gesture, on the monotonic clock.
#[derive(Debug, Default)]
pub struct Permissions {
    grants: BTreeMap<String, Vec<Permission>>,
    gestures: BTreeMap<String, Duration>,
}

impl Permissions {
    /// What the user granted `plugin`.
    pub fn granted(&self, plugin: &str) -> &[Permission] {
        self.grants.get(plugin).map_or(&[], Vec::as_slice)
    }

    /// Replaces `plugin`'s grants. The event is `None` when the set is the same as before.
    pub fn set_grants(
        &mut self,
        plugin: &str,
        granted: Vec<Permission>,
    ) -> Option<PermissionsChanged> {
        let before = self.granted(plugin);
        let same = before.len() == granted.len() && granted.iter().all(|p| before.contains(p));
        self.grants.insert(plugin.to_owned(), granted.clone());
        (!same).then(|| PermissionsChanged {
            plugin: plugin.to_owned(),
            granted,
        })
    }

    /// Drops everything kept for `plugin`, for an uninstall. No event: the plugin is gone.
    pub fn forget(&mut self, plugin: &str) {
        self.grants.remove(plugin);
        self.gestures.remove(plugin);
    }

    /// A handler of `plugin`'s started at `now`. A nested handler extends the window; one that
    /// started earlier never shortens it.
    pub fn user_gesture(&mut self, plugin: &str, now: Duration) {
        let latest = self.gestures.entry(plugin.to_owned()).or_insert(now);
        *latest = (*latest).max(now);
    }

    /// Whether `plugin`, whose manifest declares `declared`, may call `api` at `now`. A call that
    /// passed runs to the end even if a grant is revoked meanwhile.
    pub fn check(
        &self,
        plugin: &str,
        declared: &[Permission],
        api: HostApi,
        now: Duration,
    ) -> Result<(), HostError> {
        let Some(permission) = api.permission() else {
            return Ok(());
        };
        let name = permission.as_str();
        if !declared.contains(&permission) {
            return Err(refuse(
                HostErrorName::PermissionNotDeclaredError,
                format!("add `{name}` to permissions in notcho.json"),
            ));
        }
        if !self.granted(plugin).contains(&permission) {
            return Err(refuse(
                HostErrorName::PermissionDeniedError,
                format!("the user has not granted `{name}`"),
            ));
        }
        let in_window = |start: &Duration| now.saturating_sub(*start) < GESTURE_WINDOW;
        if needs_gesture(permission) && !self.gestures.get(plugin).is_some_and(in_window) {
            return Err(refuse(
                HostErrorName::GestureRequiredError,
                format!(
                    "`{}` needs a user gesture: call it within 1 s of a handler running",
                    api.name()
                ),
            ));
        }
        Ok(())
    }
}

fn needs_gesture(permission: Permission) -> bool {
    matches!(
        permission,
        Permission::ClipboardRead | Permission::ClipboardWrite | Permission::OpenUrl
    )
}

fn refuse(name: HostErrorName, message: String) -> HostError {
    HostError { name, message }
}
