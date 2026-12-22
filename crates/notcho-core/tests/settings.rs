//! The `SettingsRepo` port (spec §3.2, §21): settings carry a schema version and are migrated
//! forward; a newer file makes the app read-only, a corrupt one is backed up, unknown fields stay.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use notcho_core::settings::{
    FileSettingsRepo, Loaded, MIGRATIONS, MemorySettingsRepo, Migration, SCHEMA_VERSION, Settings,
    SettingsError, SettingsRepo, Warning,
};
use serde_json::{Value, json};
use tempfile::TempDir;

fn settings(value: Value) -> Settings {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

/// A settings path under a directory that doesn't exist yet, with spaces in it.
fn settings_path(dir: &TempDir) -> PathBuf {
    dir.path().join("app support").join("settings file.json")
}

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn on_disk(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

// ---- contract: every SettingsRepo behaves the same (Liskov) ------------------------------------

fn contract(repo: Arc<dyn SettingsRepo>) {
    let fresh = repo.load().unwrap();
    assert_eq!(
        fresh,
        Loaded::default(),
        "nothing saved yet gives the defaults"
    );
    assert!(!fresh.read_only());

    let first =
        settings(json!({ "hotkey": "cmd+shift+n", "plugins": { "focus": { "on": true } } }));
    repo.save(&first).unwrap();
    assert_eq!(repo.load().unwrap().settings, first, "a save is read back");

    let second = settings(json!({ "compactWidth": 180 }));
    repo.save(&second).unwrap();
    assert_eq!(
        repo.load().unwrap().settings,
        second,
        "a save replaces the whole document"
    );
}

#[test]
fn the_memory_fake_passes_the_contract() {
    contract(Arc::new(MemorySettingsRepo::default()));
}

#[test]
fn the_file_adapter_passes_the_contract() {
    let dir = TempDir::new().unwrap();
    contract(Arc::new(FileSettingsRepo::new(settings_path(&dir))));
}

// ---- file adapter ------------------------------------------------------------------------------

#[test]
fn a_missing_file_gives_the_defaults_and_a_save_creates_it() {
    let dir = TempDir::new().unwrap();
    let path = settings_path(&dir);

    assert_eq!(
        FileSettingsRepo::new(&path).load().unwrap(),
        Loaded::default()
    );
    FileSettingsRepo::new(&path)
        .save(&settings(json!({ "launchAtLogin": true })))
        .unwrap();

    assert_eq!(
        on_disk(&path),
        json!({ "schemaVersion": SCHEMA_VERSION, "launchAtLogin": true }),
        "the file is the settings plus their schema version"
    );
    assert!(!sibling(&path, ".tmp").exists(), "written atomically");
}

#[test]
fn the_current_version_is_one_per_migration() {
    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(MIGRATIONS.len() as u64, SCHEMA_VERSION);
}

#[test]
fn a_v0_file_is_migrated_to_v1_on_load_and_written_back_on_save() {
    for v0 in [
        r#"{"hotkey": "cmd+n", "unknown": [1, {"deep": null}]}"#,
        r#"{"schemaVersion": 0, "hotkey": "cmd+n", "unknown": [1, {"deep": null}]}"#,
    ] {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        write(&path, v0);
        let repo = FileSettingsRepo::new(&path);

        let loaded = repo.load().unwrap();
        let expected = settings(json!({ "hotkey": "cmd+n", "unknown": [1, { "deep": null }] }));
        assert_eq!(
            loaded,
            Loaded {
                settings: expected.clone(),
                warning: None
            },
            "{v0}"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            v0,
            "loading writes nothing"
        );

        repo.save(&loaded.settings).unwrap();
        let mut v1 = expected;
        v1.insert("schemaVersion".to_owned(), json!(1));
        assert_eq!(on_disk(&path), Value::Object(v1));
    }
}

fn rename_hotkey(mut s: Settings) -> Settings {
    if let Some(v) = s.remove("hotkey") {
        s.insert("shortcut".to_owned(), v);
    }
    s
}

fn mark(step: &'static str) -> impl Fn(Settings) -> Settings {
    move |mut s| {
        let trail = s.entry("trail").or_insert_with(|| json!([]));
        trail.as_array_mut().unwrap().push(json!(step));
        s
    }
}

const CHAIN: &[Migration] = &[
    |s| mark("0→1")(s),
    |s| mark("1→2")(rename_hotkey(s)),
    |s| mark("2→3")(s),
];

#[test]
fn migrations_run_in_order_from_the_file_version_to_the_current_one() {
    let cases = [
        (
            r#"{"hotkey": "h", "keep": 1}"#,
            json!(["0→1", "1→2", "2→3"]),
        ),
        (
            r#"{"schemaVersion": 1, "hotkey": "h", "keep": 1}"#,
            json!(["1→2", "2→3"]),
        ),
        (
            r#"{"schemaVersion": 2, "shortcut": "h", "keep": 1}"#,
            json!(["2→3"]),
        ),
        (
            r#"{"schemaVersion": 3, "shortcut": "h", "keep": 1}"#,
            json!(null),
        ),
    ];
    for (file, trail) in cases {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        write(&path, file);
        let repo = FileSettingsRepo::with_migrations(&path, CHAIN);

        let loaded = repo.load().unwrap();
        assert_eq!(loaded.warning, None, "{file}");
        assert_eq!(loaded.settings["shortcut"], "h", "{file}");
        assert_eq!(loaded.settings["keep"], 1, "untouched fields stay: {file}");
        assert!(!loaded.settings.contains_key("hotkey"), "{file}");
        assert_eq!(
            loaded.settings.get("trail").cloned().unwrap_or(Value::Null),
            trail,
            "{file}"
        );

        repo.save(&loaded.settings).unwrap();
        assert_eq!(on_disk(&path)["schemaVersion"], 3, "{file}");
    }
}

#[test]
fn a_newer_file_is_used_read_only_and_never_overwritten() {
    let dir = TempDir::new().unwrap();
    let path = settings_path(&dir);
    let newer = r#"{"schemaVersion": 2, "hotkey": "cmd+n", "fromTheFuture": {"x": 1}}"#;
    write(&path, newer);
    let repo = FileSettingsRepo::new(&path);

    let loaded = repo.load().unwrap();
    assert_eq!(
        loaded,
        Loaded {
            settings: settings(json!({ "hotkey": "cmd+n", "fromTheFuture": { "x": 1 } })),
            warning: Some(Warning::NewerVersion(2)),
        },
        "its settings are used as they are"
    );
    assert!(loaded.read_only());
    assert_eq!(
        Warning::NewerVersion(2).to_string(),
        "settings schema version 2 is newer than this Notcho supports (1); changes won't be saved"
    );

    let err = repo.save(&loaded.settings).unwrap_err();
    assert!(matches!(err, SettingsError::ReadOnly(2)), "{err:?}");
    assert_eq!(
        err.to_string(),
        "settings schema version 2 is newer than this Notcho supports (1); not saved"
    );
    let err = FileSettingsRepo::new(&path)
        .save(&Settings::new())
        .unwrap_err();
    assert!(
        matches!(err, SettingsError::ReadOnly(2)),
        "even without a load first: {err:?}"
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        newer,
        "the file is untouched"
    );
    assert!(!sibling(&path, ".corrupt").exists());
}

fn assert_recovers_from(contents: &[u8], reason: &str) {
    let dir = TempDir::new().unwrap();
    let path = settings_path(&dir);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, contents).unwrap();
    let repo = FileSettingsRepo::new(&path);

    let loaded = repo.load().unwrap();
    let backup = sibling(&path, ".corrupt");
    match &loaded.warning {
        Some(Warning::Corrupt {
            backup: b,
            reason: r,
        }) => {
            assert_eq!(b, &backup);
            assert!(r.contains(reason), "{r:?} should say {reason:?}");
        }
        other => panic!("expected Corrupt, got {other:?}"),
    }
    assert_eq!(loaded.settings, Settings::new(), "the defaults");
    assert!(!loaded.read_only(), "a corrupt file doesn't block saving");
    assert_eq!(
        fs::read(&backup).unwrap(),
        contents,
        "the corrupt file is kept as a backup"
    );
    assert_eq!(
        repo.load().unwrap(),
        Loaded::default(),
        "the next load is clean"
    );

    let fresh = settings(json!({ "k": 1 }));
    repo.save(&fresh).unwrap();
    assert_eq!(repo.load().unwrap().settings, fresh);
}

#[test]
fn a_corrupt_file_gives_the_defaults_and_is_backed_up() {
    assert_recovers_from(b"{\"truncated\": ", "EOF while parsing");
    assert_recovers_from(&[0xff, 0xfe, 0x00], "expected value");
    assert_recovers_from(b"[1, 2, 3]", "not a JSON object");
    assert_recovers_from(b"null", "not a JSON object");
    assert_recovers_from(
        br#"{"schemaVersion": "1"}"#,
        r#"schemaVersion "1" is not a version"#,
    );
    assert_recovers_from(
        br#"{"schemaVersion": -1}"#,
        "schemaVersion -1 is not a version",
    );
    assert_recovers_from(
        br#"{"schemaVersion": 1.5}"#,
        "schemaVersion 1.5 is not a version",
    );
    assert_recovers_from(
        br#"{"schemaVersion": null}"#,
        "schemaVersion null is not a version",
    );
}

#[test]
fn a_corrupt_file_on_disk_is_replaced_by_a_save() {
    let dir = TempDir::new().unwrap();
    let path = settings_path(&dir);
    write(&path, "not json");
    let repo = FileSettingsRepo::new(&path);
    repo.save(&settings(json!({ "k": 1 }))).unwrap();
    assert_eq!(on_disk(&path), json!({ "schemaVersion": 1, "k": 1 }));
}

#[test]
fn the_schema_version_key_is_reserved() {
    let dir = TempDir::new().unwrap();
    let path = settings_path(&dir);
    let repo = FileSettingsRepo::new(&path);
    repo.save(&settings(json!({ "schemaVersion": 99, "k": 1 })))
        .unwrap();
    assert_eq!(on_disk(&path), json!({ "schemaVersion": 1, "k": 1 }));
    assert_eq!(repo.load().unwrap().settings, settings(json!({ "k": 1 })));
}

#[test]
fn errors_and_warnings_say_what_happened() {
    let corrupt = Warning::Corrupt {
        backup: PathBuf::from("dir/settings.json.corrupt"),
        reason: "not a JSON object".to_owned(),
    };
    assert_eq!(
        corrupt.to_string(),
        "corrupt settings, backed up to dir/settings.json.corrupt and reset: not a JSON object"
    );
    let io = SettingsError::Io(io::Error::other("disk on fire"));
    assert_eq!(io.to_string(), "settings I/O failed: disk on fire");
}

#[test]
fn an_unreadable_location_is_an_io_error() {
    let dir = TempDir::new().unwrap();
    // A directory where the settings file should be: reading it fails on every platform.
    let path = dir.path().join("a dir, not a file");
    fs::create_dir(&path).unwrap();
    let repo = FileSettingsRepo::new(&path);
    assert!(matches!(repo.load(), Err(SettingsError::Io(_))));
    assert!(matches!(
        repo.save(&Settings::new()),
        Err(SettingsError::Io(_))
    ));
}

#[cfg(unix)]
#[test]
fn a_corrupt_file_that_cant_be_backed_up_is_an_io_error() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let path = settings_path(&dir);
    write(&path, "not json");
    let parent = path.parent().unwrap();

    fs::set_permissions(parent, fs::Permissions::from_mode(0o555)).unwrap();
    let loaded = FileSettingsRepo::new(&path).load();
    fs::set_permissions(parent, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(
        matches!(&loaded, Err(SettingsError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied),
        "{loaded:?}"
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "not json",
        "nothing is lost"
    );
}
