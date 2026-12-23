//! Uninstalling a plugin (spec §12.3): a running plugin gets `onUnload`, at most 1 s, and is
//! stopped; then its code and storage are deleted and its grants revoked, all or nothing.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use notcho_core::installer::{
    MemoryPluginFiles, PluginFiles, UNLOAD_TIMEOUT, Uninstall, UninstallError, Uninstaller,
};
use notcho_core::package::Package;
use notcho_core::permissions::Permissions;
use notcho_protocol::permission::Permission::*;

const ID: &str = "com.example.focus";
const OTHER: &str = "com.example.other";

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn package() -> Package {
    Package {
        manifest: "{}".into(),
        code: "export default {};".into(),
        source_map: None,
        assets: BTreeMap::new(),
    }
}

struct Setup {
    files: Arc<MemoryPluginFiles>,
    uninstaller: Uninstaller,
    permissions: Permissions,
}

/// `ID` and `OTHER` installed, each granted storage.
fn setup() -> Setup {
    let files = Arc::new(MemoryPluginFiles::default());
    let mut permissions = Permissions::default();
    for id in [ID, OTHER] {
        files.replace(id, &package()).unwrap();
        permissions.set_grants(id, vec![Storage]);
    }
    Setup {
        uninstaller: Uninstaller::new(files.clone()),
        files,
        permissions,
    }
}

impl Setup {
    fn uninstall(&mut self, running: bool, now: Duration) -> Result<Uninstall, UninstallError> {
        self.uninstaller
            .uninstall(ID, running, &mut self.permissions, now)
    }

    fn installed(&self, id: &str) -> bool {
        self.files.get(id).is_some()
    }

    fn assert_gone(&self) {
        assert!(!self.installed(ID));
        assert_eq!(self.permissions.granted(ID), []);
        assert!(self.installed(OTHER), "other plugins are untouched");
        assert_eq!(self.permissions.granted(OTHER), [Storage]);
    }
}

#[test]
fn on_unload_gets_one_second() {
    assert_eq!(UNLOAD_TIMEOUT, Duration::from_secs(1));
}

#[test]
fn a_plugin_that_is_not_running_is_removed_at_once() {
    let mut s = setup();
    assert_eq!(s.uninstall(false, ms(0)), Ok(Uninstall::Removed));
    s.assert_gone();
    assert_eq!(s.uninstaller.deadline(), None);
}

#[test]
fn a_running_plugin_is_unloaded_before_anything_is_deleted() {
    let mut s = setup();
    assert_eq!(
        s.uninstall(true, ms(500)),
        Ok(Uninstall::Unload { deadline: ms(1500) })
    );
    assert!(s.installed(ID), "onUnload may still use its storage");
    assert_eq!(s.permissions.granted(ID), [Storage]);
    assert_eq!(s.uninstaller.deadline(), Some(ms(1500)));
    assert_eq!(s.uninstaller.unloaded(ID, &mut s.permissions), Ok(()));
    s.assert_gone();
    assert_eq!(s.uninstaller.deadline(), None);
}

#[test]
fn a_hung_on_unload_is_cut_off_after_one_second() {
    let mut s = setup();
    s.uninstall(true, ms(0)).unwrap();
    assert_eq!(s.uninstaller.expire(ms(999), &mut s.permissions), []);
    assert!(s.installed(ID));
    assert_eq!(
        s.uninstaller.expire(ms(1000), &mut s.permissions),
        [(ID.to_owned(), Ok(()))]
    );
    s.assert_gone();
    assert_eq!(s.uninstaller.deadline(), None);
    assert_eq!(s.uninstaller.expire(ms(5000), &mut s.permissions), []);
}

#[test]
fn an_answer_after_the_cut_off_is_a_late_answer() {
    let mut s = setup();
    s.uninstall(true, ms(0)).unwrap();
    s.uninstaller.expire(ms(1000), &mut s.permissions);
    assert_eq!(
        s.uninstaller.unloaded(ID, &mut s.permissions),
        Err(UninstallError::NotUninstalling(ID.into()))
    );
}

#[test]
fn uninstalling_again_while_unloading_keeps_the_first_deadline() {
    let mut s = setup();
    s.uninstall(true, ms(0)).unwrap();
    assert_eq!(
        s.uninstall(true, ms(800)),
        Ok(Uninstall::Unload { deadline: ms(1000) })
    );
    assert_eq!(
        s.uninstall(false, ms(900)),
        Ok(Uninstall::Unload { deadline: ms(1000) }),
        "it is still being stopped"
    );
    assert!(s.installed(ID));
}

#[test]
fn several_plugins_unload_at_once_and_the_earliest_deadline_wakes_first() {
    let mut s = setup();
    s.uninstall(true, ms(300)).unwrap();
    s.uninstaller
        .uninstall(OTHER, true, &mut s.permissions, ms(100))
        .unwrap();
    assert_eq!(s.uninstaller.deadline(), Some(ms(1100)));
    assert_eq!(
        s.uninstaller.expire(ms(1100), &mut s.permissions),
        [(OTHER.to_owned(), Ok(()))]
    );
    assert!(s.installed(ID));
    assert_eq!(s.uninstaller.deadline(), Some(ms(1300)));
}

#[test]
fn locked_files_fail_the_uninstall_and_keep_the_plugin_and_its_grants() {
    let mut s = setup();
    s.files.set_locked(true);
    let error = s.uninstall(false, ms(0)).unwrap_err();
    assert!(matches!(&error, UninstallError::Remove { plugin, .. } if plugin == ID));
    assert_eq!(
        error.to_string(),
        "com.example.focus couldn't be removed (locked); nothing was changed"
    );
    assert!(s.installed(ID));
    assert_eq!(s.permissions.granted(ID), [Storage]);
}

#[test]
fn locked_files_fail_the_uninstall_after_unloading_too() {
    let mut s = setup();
    s.files.set_locked(true);
    s.uninstall(true, ms(0)).unwrap();
    assert!(matches!(
        s.uninstaller.unloaded(ID, &mut s.permissions),
        Err(UninstallError::Remove { .. })
    ));
    s.uninstall(true, ms(10)).unwrap();
    let expired = s.uninstaller.expire(ms(1010), &mut s.permissions);
    assert!(matches!(
        expired.as_slice(),
        [(id, Err(UninstallError::Remove { .. }))] if id == ID
    ));
    assert!(s.installed(ID));
    assert_eq!(s.permissions.granted(ID), [Storage]);
    s.files.set_locked(false);
    assert_eq!(
        s.uninstall(false, ms(2000)),
        Ok(Uninstall::Removed),
        "retry"
    );
    s.assert_gone();
}

#[test]
fn missing_files_are_nothing_to_delete_and_the_grants_still_go() {
    let mut s = setup();
    s.files.remove(ID).unwrap();
    assert_eq!(s.uninstall(false, ms(0)), Ok(Uninstall::Removed));
    s.assert_gone();
}

#[test]
fn a_late_answer_reads_as_such() {
    assert_eq!(
        UninstallError::NotUninstalling(ID.into()).to_string(),
        "com.example.focus isn't being uninstalled"
    );
}
