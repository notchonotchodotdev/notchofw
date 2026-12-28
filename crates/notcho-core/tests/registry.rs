//! The plugin registry (spec §12.3, §13.2): which plugins are installed and enabled, which were
//! disabled by crashes, and their grants, kept across restarts. At most 32 are enabled.

use std::collections::BTreeMap;
use std::sync::Arc;

use notcho_core::installer::{DirPluginFiles, MemoryPluginFiles, PluginFiles};
use notcho_core::kv::{Entries, FileKvStore, KvError, KvStore, MemoryKvStore};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::package::Package;
use notcho_core::permissions::{Permissions, PermissionsChanged};
use notcho_core::registry::{Entry, MAX_ENABLED, Registry, RegistryError};
use notcho_protocol::permission::Permission::*;
use serde_json::json;
use tempfile::TempDir;

const ID: &str = "com.example.focus";

fn package() -> Package {
    Package {
        manifest: "{}".into(),
        code: "export default {};".into(),
        source_map: None,
        assets: BTreeMap::new(),
    }
}

fn plugin(n: usize) -> String {
    format!("com.example.p{n:02}")
}

struct Setup {
    store: Arc<MemoryKvStore>,
    files: Arc<MemoryPluginFiles>,
    logger: CapturingLogger,
    permissions: Permissions,
}

fn setup() -> Setup {
    Setup {
        store: Arc::new(MemoryKvStore::default()),
        files: Arc::new(MemoryPluginFiles::default()),
        logger: CapturingLogger::new(Level::Debug),
        permissions: Permissions::default(),
    }
}

impl Setup {
    fn install_files(&self, id: &str) {
        self.files.replace(id, &package()).unwrap();
    }

    fn load(&mut self) -> Registry {
        Registry::load(
            self.store.clone(),
            self.files.as_ref(),
            &self.logger,
            &mut self.permissions,
        )
        .unwrap()
    }

    /// `ID` installed and granted storage, as the installer leaves it.
    fn with_one(&mut self) -> Registry {
        self.install_files(ID);
        let mut registry = self.load();
        registry.add(ID, vec![Storage], None).unwrap();
        registry
    }

    fn stored(&self) -> Entries {
        self.store.load().unwrap()
    }

    fn logs(&self) -> Vec<(Level, Option<String>, String)> {
        self.logger
            .records()
            .into_iter()
            .map(|r| (r.level, r.plugin, r.message))
            .collect()
    }
}

#[test]
fn at_most_32_plugins_are_enabled() {
    assert_eq!(MAX_ENABLED, 32);
}

#[test]
fn an_added_plugin_is_enabled_with_its_grants_and_stored() {
    let mut s = setup();
    let registry = s.with_one();
    let entry = Entry {
        enabled: true,
        granted: vec![Storage],
        crashed: None,
        developer: None,
        declined: None,
        license: None,
    };
    assert_eq!(registry.get(ID), Some(&entry));
    assert_eq!(registry.enabled().collect::<Vec<_>>(), [ID]);
    assert_eq!(
        s.stored(),
        Entries::from([(ID.into(), json!({"enabled": true, "granted": ["storage"]}))])
    );
}

#[test]
fn entries_and_grants_survive_a_restart() {
    let mut s = setup();
    let mut registry = s.with_one();
    registry.disable(ID).unwrap();
    s.permissions = Permissions::default();
    let registry = s.load();
    assert_eq!(registry.get(ID).map(|e| e.enabled), Some(false));
    assert_eq!(s.permissions.granted(ID), [Storage], "grants are restored");
    assert_eq!(registry.entries().len(), 1);
}

#[test]
fn adding_again_replaces_the_grants_and_keeps_the_rest() {
    let mut s = setup();
    let mut registry = s.with_one();
    registry.crashed(ID, "boom".into()).unwrap();
    registry.add(ID, vec![Network], None).unwrap();
    assert_eq!(
        registry.get(ID),
        Some(&Entry {
            enabled: false,
            granted: vec![Network],
            crashed: Some("boom".into()),
            developer: None,
            declined: None,
            license: None,
        })
    );
}

#[test]
fn enabling_the_33rd_plugin_is_refused() {
    let mut s = setup();
    for n in 0..=MAX_ENABLED {
        s.install_files(&plugin(n));
    }
    let mut registry = s.load();
    for n in 0..MAX_ENABLED {
        assert!(registry.add(&plugin(n), vec![], None).unwrap().enabled);
    }
    let last = plugin(MAX_ENABLED);
    assert!(
        !registry.add(&last, vec![], None).unwrap().enabled,
        "the 33rd is installed disabled"
    );
    let error = registry.enable(&last).unwrap_err();
    assert!(matches!(error, RegistryError::TooManyEnabled));
    assert_eq!(
        error.to_string(),
        "at most 32 plugins can be enabled: disable one first"
    );
    assert_eq!(registry.enabled().count(), MAX_ENABLED);
    registry.enable(&plugin(0)).unwrap();
    assert_eq!(
        registry.enabled().count(),
        MAX_ENABLED,
        "enabling an enabled plugin is no change"
    );
    registry.disable(&plugin(0)).unwrap();
    registry.enable(&last).unwrap();
    assert!(registry.get(&last).unwrap().enabled);
}

#[test]
fn a_crash_disables_the_plugin_and_re_enabling_clears_it() {
    let mut s = setup();
    let mut registry = s.with_one();
    registry
        .crashed(ID, "TypeError: x is undefined".into())
        .unwrap();
    let entry = registry.get(ID).unwrap();
    assert!(!entry.enabled);
    assert_eq!(entry.crashed.as_deref(), Some("TypeError: x is undefined"));
    assert_eq!(registry.enabled().count(), 0);
    registry.enable(ID).unwrap();
    assert_eq!(registry.get(ID).unwrap().crashed, None);
    assert!(registry.get(ID).unwrap().enabled);
}

#[test]
fn the_crash_survives_a_restart() {
    let mut s = setup();
    let mut registry = s.with_one();
    registry.crashed(ID, "boom".into()).unwrap();
    let registry = s.load();
    assert_eq!(registry.get(ID).unwrap().crashed.as_deref(), Some("boom"));
}

#[test]
fn changing_grants_stores_them_and_tells_the_plugin() {
    let mut s = setup();
    let mut registry = s.with_one();
    s.permissions.set_grants(ID, vec![Storage]);
    let changed = registry
        .set_grants(ID, vec![Storage, Network], &mut s.permissions)
        .unwrap();
    assert_eq!(
        changed,
        Some(PermissionsChanged {
            plugin: ID.into(),
            granted: vec![Storage, Network],
        })
    );
    assert_eq!(s.permissions.granted(ID), [Storage, Network]);
    assert_eq!(s.stored()[ID]["granted"], json!(["storage", "network"]));
}

#[test]
fn removing_drops_the_entry() {
    let mut s = setup();
    let mut registry = s.with_one();
    registry.remove(ID).unwrap();
    assert_eq!(registry.get(ID), None);
    assert!(s.stored().is_empty());
    registry.remove(ID).unwrap();
}

#[test]
fn unknown_plugins_are_not_installed() {
    let mut s = setup();
    let mut registry = s.load();
    let unknown = "com.example.unknown";
    for result in [
        registry.enable(unknown),
        registry.disable(unknown),
        registry.crashed(unknown, "boom".into()),
        registry
            .set_grants(unknown, vec![], &mut s.permissions)
            .map(drop),
    ] {
        let error = result.unwrap_err();
        assert!(matches!(&error, RegistryError::NotInstalled(id) if id == unknown));
        assert_eq!(error.to_string(), "com.example.unknown isn't installed");
    }
    assert!(s.stored().is_empty());
}

#[test]
fn entries_for_deleted_folders_are_cleaned() {
    let mut s = setup();
    let mut registry = s.with_one();
    s.install_files("com.example.kept");
    registry.add("com.example.kept", vec![], None).unwrap();
    s.files.remove(ID).unwrap();
    s.permissions = Permissions::default();
    let registry = s.load();
    assert_eq!(registry.get(ID), None);
    assert_eq!(s.permissions.granted(ID), []);
    assert_eq!(s.stored().keys().collect::<Vec<_>>(), ["com.example.kept"]);
    assert!(s.logs().contains(&(
        Level::Info,
        Some(ID.into()),
        "registry entry without installed code removed".into()
    )));
}

#[test]
fn folders_without_an_entry_are_ignored_and_logged() {
    let mut s = setup();
    s.install_files(ID);
    let registry = s.load();
    assert_eq!(registry.get(ID), None);
    assert_eq!(registry.entries().len(), 0);
    assert_eq!(
        s.logs(),
        [(
            Level::Warn,
            Some(ID.into()),
            "plugin folder without a registry entry ignored".into()
        )]
    );
    assert!(s.stored().is_empty(), "nothing to clean, nothing written");
}

#[test]
fn an_unreadable_entry_is_dropped_and_logged() {
    let mut s = setup();
    s.install_files(ID);
    s.store
        .flush(&Entries::from([(ID.into(), json!({"enabled": "yes"}))]))
        .unwrap();
    let registry = s.load();
    assert_eq!(registry.get(ID), None);
    assert!(s.stored().is_empty());
    let logs = s.logs();
    assert_eq!(logs[0].0, Level::Warn);
    assert!(
        logs[0].2.starts_with("unreadable registry entry removed: "),
        "{logs:?}"
    );
}

#[test]
fn a_registry_with_too_many_enabled_keeps_the_first_32() {
    let mut s = setup();
    let mut stored = Entries::new();
    for n in 0..MAX_ENABLED + 2 {
        s.install_files(&plugin(n));
        stored.insert(plugin(n), json!({"enabled": true, "granted": []}));
    }
    s.store.flush(&stored).unwrap();
    let registry = s.load();
    assert_eq!(registry.enabled().count(), MAX_ENABLED);
    assert!(!registry.get(&plugin(MAX_ENABLED)).unwrap().enabled);
    assert_eq!(
        s.stored()[&plugin(MAX_ENABLED + 1)]["enabled"],
        json!(false)
    );
}

/// A store whose load fails with the error its function makes.
struct BrokenStore(fn() -> KvError);

impl KvStore for BrokenStore {
    fn load(&self) -> Result<Entries, KvError> {
        Err(self.0())
    }

    fn flush(&self, _: &Entries) -> Result<(), KvError> {
        unreachable!("nothing loaded, nothing to save")
    }
}

fn load_broken(s: &mut Setup, error: fn() -> KvError) -> Result<Registry, RegistryError> {
    Registry::load(
        Arc::new(BrokenStore(error)),
        s.files.as_ref(),
        &s.logger,
        &mut s.permissions,
    )
}

#[test]
fn a_corrupt_registry_starts_empty_and_is_logged() {
    let mut s = setup();
    let registry = load_broken(&mut s, || KvError::Corrupt {
        backup: "registry.json.corrupt".into(),
        reason: "bad".into(),
    })
    .unwrap();
    assert_eq!(registry.entries().len(), 0);
    assert_eq!(s.logs()[0].0, Level::Error);
    assert!(s.logs()[0].2.starts_with("corrupt store"));
}

#[test]
fn a_registry_that_cannot_be_read_fails_the_load() {
    let mut s = setup();
    let error = load_broken(&mut s, || KvError::UnsupportedVersion(2))
        .err()
        .unwrap();
    assert!(matches!(
        error,
        RegistryError::Store(KvError::UnsupportedVersion(2))
    ));
    assert!(error.to_string().starts_with("the plugin registry: "));
}

#[test]
fn a_failed_save_changes_nothing() {
    let mut s = setup();
    s.install_files(ID);
    let store = Arc::new(MemoryKvStore::default());
    store
        .flush(&Entries::from([(
            ID.into(),
            json!({"enabled": true, "granted": []}),
        )]))
        .unwrap();
    let flaky = Arc::new(FlakyStore(store, std::sync::atomic::AtomicBool::new(false)));
    let mut registry = Registry::load(
        flaky.clone(),
        s.files.as_ref(),
        &s.logger,
        &mut s.permissions,
    )
    .unwrap();
    flaky.1.store(true, std::sync::atomic::Ordering::Relaxed);
    let before = registry.entries().clone();
    assert!(matches!(registry.disable(ID), Err(RegistryError::Store(_))));
    assert!(matches!(
        registry.add("com.example.new", vec![], None),
        Err(RegistryError::Store(_))
    ));
    assert!(
        registry
            .set_grants(ID, vec![Storage], &mut s.permissions)
            .is_err()
    );
    assert_eq!(
        s.permissions.granted(ID),
        [],
        "grants change only once stored"
    );
    assert!(registry.remove(ID).is_err());
    assert_eq!(registry.entries(), &before);
    assert_eq!(
        registry.revision(),
        4,
        "a save that fails moves the revision: what the manager keeps beside it may have changed"
    );
}

/// The revision moves with every change, so a caller can tell when to list the plugins again.
#[test]
fn every_change_moves_the_revision_and_reading_does_not() {
    let mut s = setup();
    s.install_files(ID);
    let mut registry = s.load();
    assert_eq!(registry.revision(), 0);
    let mut moved = |registry: &mut Registry, change: &dyn Fn(&mut Registry, &mut Permissions)| {
        let before = registry.revision();
        change(registry, &mut s.permissions);
        assert_eq!(registry.revision(), before + 1);
    };
    moved(&mut registry, &|r, _| {
        _ = r.add(ID, vec![Storage], None).unwrap()
    });
    moved(&mut registry, &|r, _| r.disable(ID).unwrap());
    moved(&mut registry, &|r, _| r.enable(ID).unwrap());
    moved(&mut registry, &|r, _| r.crashed(ID, "boom".into()).unwrap());
    moved(&mut registry, &|r, p| {
        _ = r.set_grants(ID, vec![], p).unwrap()
    });
    moved(&mut registry, &|r, _| r.remove(ID).unwrap());
    let revision = registry.revision();
    _ = (
        registry.get(ID),
        registry.entries(),
        registry.enabled().count(),
    );
    assert_eq!(registry.revision(), revision);
}

/// A memory store whose flushes fail while the flag is set.
struct FlakyStore(Arc<MemoryKvStore>, std::sync::atomic::AtomicBool);

impl KvStore for FlakyStore {
    fn load(&self) -> Result<Entries, KvError> {
        self.0.load()
    }

    fn flush(&self, entries: &Entries) -> Result<(), KvError> {
        if self.1.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(KvError::Io(std::io::Error::other("disk full")));
        }
        self.0.flush(entries)
    }
}

#[test]
fn a_folder_list_that_cannot_be_read_fails_the_load() {
    let dir = TempDir::new().unwrap();
    let blocker = dir.path().join("a file");
    std::fs::write(&blocker, b"").unwrap();
    let files = DirPluginFiles::new(&blocker);
    let error = Registry::load(
        Arc::new(MemoryKvStore::default()),
        &files,
        &CapturingLogger::new(Level::Debug),
        &mut Permissions::default(),
    )
    .err()
    .unwrap();
    assert!(matches!(error, RegistryError::Files(_)));
    assert!(error.to_string().starts_with("the plugin folders: "));
}

#[test]
fn the_real_adapters_keep_the_registry_across_a_restart() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("plugins dir");
    let files = DirPluginFiles::new(&root);
    let store = || Arc::new(FileKvStore::new(dir.path().join("plugin registry.json")));
    let logger = CapturingLogger::new(Level::Debug);
    let mut registry =
        Registry::load(store(), &files, &logger, &mut Permissions::default()).unwrap();
    files.replace(ID, &package()).unwrap();
    registry.add(ID, vec![Storage, OpenUrl], None).unwrap();
    let mut permissions = Permissions::default();
    let registry = Registry::load(store(), &files, &logger, &mut permissions).unwrap();
    assert!(registry.get(ID).unwrap().enabled);
    assert_eq!(permissions.granted(ID), [Storage, OpenUrl]);
    assert!(logger.records().is_empty());
}

#[test]
fn a_cleaning_load_that_cannot_save_fails_and_restores_no_grants() {
    let mut s = setup();
    s.install_files(ID);
    let store = Arc::new(MemoryKvStore::default());
    store
        .flush(&Entries::from([
            (ID.into(), json!({"enabled": true, "granted": ["storage"]})),
            (
                "com.example.gone".into(),
                json!({"enabled": true, "granted": []}),
            ),
        ]))
        .unwrap();
    let flaky = Arc::new(FlakyStore(store, std::sync::atomic::AtomicBool::new(true)));
    let error = Registry::load(flaky, s.files.as_ref(), &s.logger, &mut s.permissions)
        .err()
        .unwrap();
    assert!(matches!(error, RegistryError::Store(KvError::Io(_))));
    assert_eq!(s.permissions.granted(ID), []);
}

#[test]
fn fields_from_a_newer_notcho_are_tolerated() {
    let mut s = setup();
    s.install_files(ID);
    s.store
        .flush(&Entries::from([(
            ID.into(),
            json!({"enabled": true, "granted": [], "pinned": true}),
        )]))
        .unwrap();
    assert!(s.load().get(ID).unwrap().enabled);
}

#[test]
fn a_grant_this_build_does_not_know_is_dropped_and_logged_and_the_entry_kept() {
    let mut s = setup();
    s.install_files(ID);
    let stored = Entries::from([(
        ID.into(),
        json!({"enabled": true, "granted": ["storage", "camera", "network"], "crashed": "boom"}),
    )]);
    s.store.flush(&stored).unwrap();
    let registry = s.load();
    assert_eq!(
        registry.get(ID),
        Some(&Entry {
            enabled: true,
            granted: vec![Storage, Network],
            crashed: Some("boom".into()),
            developer: None,
            declined: None,
            license: None,
        })
    );
    assert_eq!(s.permissions.granted(ID), [Storage, Network]);
    assert_eq!(
        s.logs(),
        [(
            Level::Warn,
            Some(ID.into()),
            r#"unknown permission "camera" dropped from the grants"#.into()
        )]
    );
    assert_eq!(
        s.stored(),
        stored,
        "not rewritten: a newer notcho reads the grant again"
    );
}

#[test]
fn an_entry_whose_grants_are_all_unknown_is_kept_with_none() {
    let mut s = setup();
    s.install_files(ID);
    s.store
        .flush(&Entries::from([(
            ID.into(),
            json!({"enabled": false, "granted": ["camera", 42]}),
        )]))
        .unwrap();
    let registry = s.load();
    assert_eq!(registry.get(ID).unwrap().granted, []);
    assert!(!registry.get(ID).unwrap().enabled);
    let logged: Vec<String> = s.logs().into_iter().map(|(_, _, m)| m).collect();
    assert_eq!(
        logged,
        [
            r#"unknown permission "camera" dropped from the grants"#,
            "unknown permission 42 dropped from the grants",
        ]
    );
}

mod signing {
    //! ADR 0031: the registry pins each signed plugin's developer key and keeps revocations.

    use super::*;
    use notcho_core::signature::{DeveloperKey, revoke};
    use notcho_core::trust::Pin;

    fn key(n: u8) -> DeveloperKey {
        DeveloperKey::from_seed([n; 32])
    }

    #[test]
    fn an_install_pins_its_developer_key_and_an_update_moves_it() {
        let mut s = setup();
        s.install_files(ID);
        let mut registry = s.load();
        let first = key(1).public().to_string();
        registry.add(ID, vec![], Some(first.clone())).unwrap();
        assert_eq!(s.stored()[ID]["developer"], first.as_str());
        assert_eq!(s.load().pins().pin(ID), Pin::Key(key(1).public()));
        registry
            .add(ID, vec![], Some(key(2).public().to_string()))
            .unwrap();
        assert_eq!(registry.pins().pin(ID), Pin::Key(key(2).public()));
        assert_eq!(registry.pins().pin("com.example.other"), Pin::NotInstalled);
    }

    #[test]
    fn an_unsigned_plugin_has_no_developer_stored() {
        let mut s = setup();
        let registry = s.with_one();
        assert_eq!(registry.pins().pin(ID), Pin::Unsigned);
        assert_eq!(s.stored()[ID].get("developer"), None);
    }

    #[test]
    fn a_self_signed_or_marketplace_revocation_is_kept_across_restarts() {
        let mut s = setup();
        let mut registry = s.with_one();
        let kept = registry.revoke(revoke(&key(1), &key(1).public()), &[]);
        assert!(kept.unwrap(), "a new one");
        let market = key(9).public();
        registry
            .revoke(revoke(&key(9), &key(2).public()), &[market])
            .unwrap();
        let revoked = vec![key(1).public(), key(2).public()];
        assert_eq!(registry.pins().revoked, revoked);
        let reloaded = s.load();
        assert_eq!(reloaded.revoked(), revoked);
        assert_eq!(
            reloaded.get(ID).map(|e| e.granted.clone()),
            Some(vec![Storage])
        );
        // Revoking a key twice keeps one revocation.
        let revision = registry.revision();
        let kept = registry.revoke(revoke(&key(1), &key(1).public()), &[]);
        assert!(!kept.unwrap(), "not a new one");
        assert_eq!(registry.revoked(), revoked);
        assert_eq!(registry.revision(), revision);
    }

    #[test]
    fn a_revocation_by_anyone_else_is_refused() {
        let mut s = setup();
        let mut registry = s.with_one();
        let error = registry
            .revoke(revoke(&key(3), &key(1).public()), &[key(9).public()])
            .unwrap_err();
        assert!(
            matches!(&error, RegistryError::Revocation(k) if *k == key(1).public().to_string())
        );
        assert_eq!(
            error.to_string(),
            format!(
                "the revocation of {} isn't signed by that key or a marketplace",
                key(1).public()
            )
        );
        let mut unreadable = revoke(&key(1), &key(1).public());
        unreadable.revoked = "ed25519:x".to_owned();
        assert!(matches!(
            registry.revoke(unreadable, &[]),
            Err(RegistryError::Revocation(_))
        ));
        assert!(registry.revoked().is_empty());
        assert_eq!(s.stored().get("#revocations"), None);
    }

    #[test]
    fn unreadable_revocations_are_dropped_and_logged_and_unknown_keys_skipped() {
        let mut s = setup();
        s.store
            .flush(&Entries::from([("#revocations".into(), json!("nope"))]))
            .unwrap();
        let registry = s.load();
        assert!(registry.revoked().is_empty());
        assert!(s.stored().is_empty());
        assert!(
            s.logs()[0]
                .2
                .starts_with("unreadable revocations removed: ")
        );

        let mut s = setup();
        let kept = revoke(&key(1), &key(1).public());
        s.store
            .flush(&Entries::from([(
                "#revocations".into(),
                json!([kept, { "revoked": "ed25519:x", "signature": "" }]),
            )]))
            .unwrap();
        assert_eq!(s.load().revoked(), [key(1).public()]);
    }
}

mod blocks {
    //! A marketplace's version blocks (ADR 0031's 2026-12-27 amendment): kept beside the revoked
    //! keys when a marketplace signed them, and handed to the installer with the pins.

    use super::*;
    use notcho_core::catalog::{block, unblock};
    use notcho_core::signature::DeveloperKey;

    fn key(n: u8) -> DeveloperKey {
        DeveloperKey::from_seed([n; 32])
    }

    #[test]
    fn a_marketplace_s_block_is_kept_across_restarts_and_given_with_the_pins() {
        let mut s = setup();
        let mut registry = s.with_one();
        let market = [key(8).public(), key(9).public()];
        let kept = block(&key(9), ID, "1.3.0", "malware", 0);
        assert!(registry.block(kept.clone(), &market).unwrap(), "a new one");
        assert_eq!(registry.blocks(), std::slice::from_ref(&kept));
        assert_eq!(registry.pins().blocks, std::slice::from_ref(&kept));
        assert_eq!(s.load().blocks(), std::slice::from_ref(&kept));
        assert_eq!(
            s.load().get(ID).map(|e| e.granted.clone()),
            Some(vec![Storage]),
            "the entries are kept"
        );
        // The same block again is not a new one; another range of the plugin is.
        let revision = registry.revision();
        assert!(!registry.block(kept.clone(), &market).unwrap());
        assert_eq!(registry.revision(), revision);
        let other = block(&key(9), ID, "1.4.0", "malware", 0);
        assert!(registry.block(other.clone(), &market).unwrap());
        assert_eq!(s.load().blocks(), [kept, other]);
    }

    #[test]
    fn a_block_no_marketplace_signed_is_refused() {
        let mut s = setup();
        let mut registry = s.with_one();
        let error = registry
            .block(block(&key(3), ID, "*", "malware", 0), &[key(9).public()])
            .unwrap_err();
        assert!(matches!(&error, RegistryError::Block(plugin) if plugin == ID));
        assert_eq!(
            error.to_string().replace(['\u{2068}', '\u{2069}'], ""),
            format!("the block of {ID} isn't signed by a marketplace")
        );
        assert!(registry.blocks().is_empty());
        assert_eq!(s.stored().get("#blocks"), None);
    }

    #[test]
    fn a_marketplace_s_unblock_drops_its_block_and_keeps_a_replay_of_it_out() {
        let mut s = setup();
        let mut registry = s.with_one();
        let market = [key(8).public(), key(9).public()];
        let lifted = block(&key(9), ID, "1.3.0", "malware", 1);
        let other = block(&key(9), ID, "1.4.0", "malware", 2);
        registry.block(lifted.clone(), &market).unwrap();
        registry.block(other.clone(), &market).unwrap();
        let unblocked = unblock(&key(8), &lifted);
        assert!(
            registry.unblock(unblocked.clone(), &market).unwrap(),
            "a new one"
        );
        assert_eq!(registry.blocks(), std::slice::from_ref(&other));
        assert_eq!(registry.pins().blocks, std::slice::from_ref(&other));
        assert_eq!(s.load().blocks(), std::slice::from_ref(&other));
        assert_eq!(s.load().unblocks(), std::slice::from_ref(&unblocked));

        // The same unblock again changes nothing; an older list replaying the block doesn't keep it.
        let revision = registry.revision();
        assert!(!registry.unblock(unblocked.clone(), &market).unwrap());
        assert!(!registry.block(lifted.clone(), &market).unwrap());
        assert!(
            !s.load().block(lifted, &market).unwrap(),
            "after a restart too"
        );
        assert_eq!(registry.revision(), revision);
        // A block of the same versions made again later is another block.
        let again = block(&key(9), ID, "1.3.0", "malware", 3);
        assert!(registry.block(again.clone(), &market).unwrap());
        assert_eq!(registry.blocks(), [other, again]);
    }

    #[test]
    fn an_unblock_that_arrives_before_its_block_keeps_the_block_out() {
        let mut s = setup();
        let mut registry = s.with_one();
        let market = [key(9).public()];
        let lifted = block(&key(9), ID, "1.3.0", "malware", 1);
        assert!(
            registry
                .unblock(unblock(&key(9), &lifted), &market)
                .unwrap()
        );
        assert!(!registry.block(lifted, &market).unwrap());
        assert!(registry.blocks().is_empty());
    }

    #[test]
    fn an_unblock_no_marketplace_signed_is_refused() {
        let mut s = setup();
        let mut registry = s.with_one();
        let market = [key(9).public()];
        let kept = block(&key(9), ID, "*", "malware", 1);
        registry.block(kept.clone(), &market).unwrap();
        let error = registry
            .unblock(unblock(&key(3), &kept), &market)
            .unwrap_err();
        assert!(matches!(&error, RegistryError::Unblock(plugin) if plugin == ID));
        assert_eq!(
            error.to_string().replace(['\u{2068}', '\u{2069}'], ""),
            format!("the unblock of {ID} isn't signed by a marketplace")
        );
        assert_eq!(registry.blocks(), [kept]);
        assert!(registry.unblocks().is_empty());
        assert_eq!(s.stored().get("#unblocks"), None);
    }

    #[test]
    fn unreadable_unblocks_are_dropped_and_logged() {
        let mut s = setup();
        s.store
            .flush(&Entries::from([("#unblocks".into(), json!("nope"))]))
            .unwrap();
        let registry = s.load();
        assert!(registry.unblocks().is_empty());
        assert!(s.stored().is_empty());
        assert!(s.logs()[0].2.starts_with("unreadable unblocks removed: "));
    }

    #[test]
    fn unreadable_blocks_are_dropped_and_logged() {
        let mut s = setup();
        s.store
            .flush(&Entries::from([("#blocks".into(), json!("nope"))]))
            .unwrap();
        let registry = s.load();
        assert!(registry.blocks().is_empty());
        assert!(s.stored().is_empty());
        assert!(s.logs()[0].2.starts_with("unreadable blocks removed: "));
    }
}

mod licenses {
    //! License tokens in the registry (ADR 0033 §4): each plugin's token beside its entry, the
    //! license revocations a license key signed, and the latest wall-clock time seen.

    use super::*;
    use notcho_core::license::revoke_license;
    use notcho_core::signature::DeveloperKey;

    fn key(n: u8) -> DeveloperKey {
        DeveloperKey::from_seed([n; 32])
    }

    #[test]
    fn a_plugin_s_token_is_kept_with_its_entry_until_cleared() {
        let mut s = setup();
        let mut registry = s.with_one();
        registry.set_license(ID, Some("{}".to_owned())).unwrap();
        assert_eq!(s.stored()[ID]["license"], "{}");
        assert_eq!(
            s.load().get(ID).and_then(|e| e.license.clone()).as_deref(),
            Some("{}")
        );
        // An update keeps it.
        registry.add(ID, vec![Storage], None).unwrap();
        assert_eq!(s.stored()[ID]["license"], "{}");
        registry.set_license(ID, None).unwrap();
        assert_eq!(s.stored()[ID].get("license"), None);
        assert!(matches!(
            registry.set_license("com.example.none", None),
            Err(RegistryError::NotInstalled(_))
        ));
    }

    #[test]
    fn a_license_revocation_a_license_key_signed_is_kept_across_restarts() {
        let mut s = setup();
        let mut registry = s.with_one();
        let keys = [key(6).public(), key(7).public()];
        let revocation = revoke_license(&key(7), "lic_1", "refunded");
        assert!(registry.revoke_license(revocation.clone(), &keys).unwrap());
        assert_eq!(registry.revoked_licenses(), ["lic_1"]);
        assert_eq!(s.load().revoked_licenses(), ["lic_1"]);
        assert_eq!(s.load().revoked(), [], "no key is revoked");
        let revision = registry.revision();
        assert!(!registry.revoke_license(revocation, &keys).unwrap());
        assert_eq!(registry.revision(), revision, "kept once");
    }

    #[test]
    fn a_license_revocation_no_license_key_signed_is_refused() {
        let mut s = setup();
        let mut registry = s.with_one();
        let error = registry
            .revoke_license(revoke_license(&key(3), "lic_1", "x"), &[key(7).public()])
            .unwrap_err();
        assert!(matches!(&error, RegistryError::LicenseRevocation(id) if id == "lic_1"));
        assert_eq!(
            error.to_string().replace(['\u{2068}', '\u{2069}'], ""),
            "the revocation of license lic_1 isn't signed by a license key"
        );
        assert!(registry.revoked_licenses().is_empty());
        assert_eq!(s.stored().get("#license-revocations"), None);
    }

    #[test]
    fn the_latest_time_seen_only_moves_forward_and_is_kept() {
        let mut s = setup();
        let mut registry = s.with_one();
        assert_eq!(registry.seen(), 0);
        assert_eq!(registry.see(200).unwrap(), 200);
        assert_eq!(s.stored()["#seen"], 200);
        let revision = registry.revision();
        assert_eq!(registry.see(100).unwrap(), 200, "a clock wound back");
        assert_eq!(registry.see(200).unwrap(), 200);
        assert_eq!(registry.revision(), revision, "nothing to save");
        assert_eq!(s.load().seen(), 200);
        assert_eq!(
            s.load().get(ID).map(|e| e.granted.clone()),
            Some(vec![Storage])
        );
    }

    #[test]
    fn unreadable_license_revocations_or_time_are_dropped_and_logged() {
        let mut s = setup();
        s.store
            .flush(&Entries::from([
                ("#license-revocations".into(), json!("nope")),
                ("#seen".into(), json!("nope")),
            ]))
            .unwrap();
        let registry = s.load();
        assert!(registry.revoked_licenses().is_empty());
        assert_eq!(registry.seen(), 0);
        assert!(s.stored().is_empty());
        let logs: Vec<_> = s.logs().into_iter().map(|log| log.2).collect();
        assert!(
            logs.iter()
                .any(|l| l.starts_with("unreadable license revocations removed: ")),
            "{logs:?}"
        );
        assert!(
            logs.iter()
                .any(|l| l.starts_with("unreadable seen time removed: ")),
            "{logs:?}"
        );
    }
}
