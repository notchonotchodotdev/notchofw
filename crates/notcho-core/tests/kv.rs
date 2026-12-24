//! The `KvStore` port (spec §3.2, §11.5): the file adapter and the in-memory fake pass the same
//! contract suite; the file adapter also survives crashes, corruption and I/O errors.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use notcho_core::kv::{Entries, FileKvStore, KvError, KvStore, MemoryKvStore};
use serde_json::json;
use tempfile::TempDir;

fn entries(pairs: &[(&str, serde_json::Value)]) -> Entries {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

/// A store path under a directory that doesn't exist yet, with spaces in it.
fn store_path(dir: &TempDir) -> PathBuf {
    dir.path()
        .join("plugin data")
        .join("com.example two")
        .join("store file.json")
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

// ---- contract: every KvStore behaves the same (Liskov) -----------------------------------------

fn contract(store: Arc<dyn KvStore>) {
    assert_eq!(
        store.load().unwrap(),
        Entries::new(),
        "a new store is empty"
    );

    let first = entries(&[("count", json!(3)), ("list", json!([1, "two", null]))]);
    store.flush(&first).unwrap();
    assert_eq!(store.load().unwrap(), first, "a flush is read back");

    let second = entries(&[("count", json!(4))]);
    store.flush(&second).unwrap();
    assert_eq!(
        store.load().unwrap(),
        second,
        "a flush replaces the whole snapshot"
    );

    let unicode = entries(&[
        ("café", json!("naïve")),
        ("日本語のキー", json!({ "絵文字": "🎉" })),
        ("👨‍👩‍👧", json!(1)),
        ("שלום", json!(true)),
        ("e\u{301}", json!("combining accent stays as written")),
    ]);
    store.flush(&unicode).unwrap();
    assert_eq!(store.load().unwrap(), unicode, "unicode keys round-trip");

    store.flush(&Entries::new()).unwrap();
    assert_eq!(
        store.load().unwrap(),
        Entries::new(),
        "flushing nothing empties it"
    );

    let writers: Vec<_> = (0..8)
        .map(|i| {
            let store = Arc::clone(&store);
            thread::spawn(move || {
                let snapshot: Entries = (0..50).map(|k| (format!("key {k}"), json!(i))).collect();
                for _ in 0..10 {
                    store.flush(&snapshot).unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    let last = store.load().unwrap();
    assert_eq!(last.len(), 50, "concurrent flushes don't interleave");
    let winner = &last["key 0"];
    assert!(
        last.values().all(|v| v == winner),
        "one flush wins whole: {last:?}"
    );
}

#[test]
fn the_memory_fake_passes_the_contract() {
    contract(Arc::new(MemoryKvStore::default()));
}

#[test]
fn the_file_adapter_passes_the_contract() {
    let dir = TempDir::new().unwrap();
    contract(Arc::new(FileKvStore::new(store_path(&dir))));
}

// ---- file adapter --------------------------------------------------------------------------------

#[test]
fn a_flush_creates_missing_directories_and_survives_a_restart() {
    let dir = TempDir::new().unwrap();
    let path = store_path(&dir);
    let data = entries(&[("k", json!("v"))]);

    assert_eq!(FileKvStore::new(&path).load().unwrap(), Entries::new());
    FileKvStore::new(&path).flush(&data).unwrap();

    assert_eq!(FileKvStore::new(&path).load().unwrap(), data);
    assert!(
        !sibling(&path, ".tmp").exists(),
        "the temp file is renamed away"
    );
}

fn crash_halfway(file: &mut fs::File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(&bytes[..bytes.len() / 2])?;
    Err(io::Error::other("crashed mid-write"))
}

#[test]
fn a_crash_mid_write_leaves_the_temp_file_and_keeps_the_old_value() {
    let dir = TempDir::new().unwrap();
    let path = store_path(&dir);
    let old = entries(&[("version", json!("old"))]);
    FileKvStore::new(&path).flush(&old).unwrap();

    let crashing = FileKvStore::with_writer(&path, crash_halfway);
    let new = entries(&[("version", json!("new")), ("more", json!([1, 2, 3]))]);
    let err = crashing.flush(&new).unwrap_err();
    assert!(
        matches!(&err, KvError::Io(e) if e.to_string() == "crashed mid-write"),
        "{err:?}"
    );

    let temp = sibling(&path, ".tmp");
    assert!(
        !fs::read(&temp).unwrap().is_empty(),
        "the half-written temp file is left behind"
    );
    let restarted = FileKvStore::new(&path);
    assert_eq!(restarted.load().unwrap(), old, "the old value survives");

    restarted.flush(&new).unwrap();
    assert_eq!(
        restarted.load().unwrap(),
        new,
        "the next flush replaces the stale temp file"
    );
    assert!(!temp.exists());
}

fn assert_recovers_from(contents: &[u8]) {
    let dir = TempDir::new().unwrap();
    let path = store_path(&dir);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, contents).unwrap();
    let store = FileKvStore::new(&path);

    let backup = sibling(&path, ".corrupt");
    match store.load().unwrap_err() {
        KvError::Corrupt { backup: b, .. } => assert_eq!(b, backup),
        other => panic!("expected Corrupt, got {other:?}"),
    }
    assert_eq!(
        fs::read(&backup).unwrap(),
        contents,
        "the corrupt file is kept as a backup"
    );
    assert_eq!(
        store.load().unwrap(),
        Entries::new(),
        "the store starts empty"
    );

    let fresh = entries(&[("k", json!(1))]);
    store.flush(&fresh).unwrap();
    assert_eq!(store.load().unwrap(), fresh);
}

#[test]
fn a_corrupt_file_is_backed_up_and_the_store_starts_empty() {
    assert_recovers_from(b"{\"truncated\": ");
    assert_recovers_from(b"[1, 2, 3]");
    assert_recovers_from(&[0xff, 0xfe, 0x00]);
    // No data predates versioning, so a bare, unversioned object is corrupt rather than v0.
    assert_recovers_from(br#"{"k": 1}"#);
    assert_recovers_from(br#"{"schemaVersion": 0, "entries": {}}"#);
    assert_recovers_from(br#"{"schemaVersion": "1", "entries": {}}"#);
    assert_recovers_from(br#"{"schemaVersion": -1, "entries": {}}"#);
    assert_recovers_from(br#"{"schemaVersion": 1}"#);
    assert_recovers_from(br#"{"schemaVersion": 1, "entries": [1]}"#);
}

#[test]
fn the_file_holds_a_schema_version_and_the_entries() {
    let dir = TempDir::new().unwrap();
    let path = store_path(&dir);
    let data = entries(&[("k", json!({ "nested": [1, 2] }))]);
    FileKvStore::new(&path).flush(&data).unwrap();

    let on_disk: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        on_disk,
        json!({ "schemaVersion": 1, "entries": { "k": { "nested": [1, 2] } } })
    );
    assert_eq!(FileKvStore::new(&path).load().unwrap(), data);
}

#[test]
fn a_file_from_a_newer_version_is_reported_and_left_alone() {
    let dir = TempDir::new().unwrap();
    let path = store_path(&dir);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let newer = r#"{"schemaVersion": 2, "entries": {"k": 1}, "extra": true}"#;
    fs::write(&path, newer).unwrap();
    let store = FileKvStore::new(&path);

    let err = store.load().unwrap_err();
    assert!(matches!(err, KvError::UnsupportedVersion(2)), "{err:?}");
    assert_eq!(
        err.to_string(),
        "store schema version 2 is newer than this notcho supports (1)"
    );
    assert!(matches!(store.load(), Err(KvError::UnsupportedVersion(2))));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        newer,
        "the file is untouched"
    );
    assert!(
        !sibling(&path, ".corrupt").exists(),
        "and not backed up as corrupt"
    );
}

#[test]
fn a_second_corruption_replaces_the_old_backup() {
    let dir = TempDir::new().unwrap();
    let path = store_path(&dir);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let store = FileKvStore::new(&path);

    fs::write(&path, "first").unwrap();
    store.load().unwrap_err();
    fs::write(&path, "second").unwrap();
    store.load().unwrap_err();

    assert_eq!(
        fs::read_to_string(sibling(&path, ".corrupt")).unwrap(),
        "second"
    );
}

#[test]
fn errors_say_what_happened() {
    let dir = TempDir::new().unwrap();
    let path = store_path(&dir);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "nope").unwrap();
    let corrupt = FileKvStore::new(&path).load().unwrap_err();
    let text = corrupt.to_string();
    assert!(
        text.starts_with("corrupt store, backed up to ")
            && text.contains("store file.json.corrupt"),
        "{text}"
    );
    assert!(
        text.contains("expected ident"),
        "names the parse error: {text}"
    );

    let io = KvError::Io(io::Error::other("disk on fire"));
    assert_eq!(io.to_string(), "store I/O failed: disk on fire");
}

#[test]
fn an_unreadable_location_is_an_io_error() {
    let dir = TempDir::new().unwrap();
    // A directory where the store file should be: reading it fails on every platform.
    let path = dir.path().join("a dir, not a file");
    fs::create_dir(&path).unwrap();
    let store = FileKvStore::new(&path);
    assert!(matches!(store.load(), Err(KvError::Io(_))));
    assert!(matches!(store.flush(&Entries::new()), Err(KvError::Io(_))));
}

#[cfg(unix)]
#[test]
fn permission_denied_is_reported_and_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let path = store_path(&dir);
    let old = entries(&[("k", json!("old"))]);
    FileKvStore::new(&path).flush(&old).unwrap();
    let parent = path.parent().unwrap();

    fs::set_permissions(parent, fs::Permissions::from_mode(0o555)).unwrap();
    let flushed = FileKvStore::new(&path).flush(&entries(&[("k", json!("new"))]));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let loaded = FileKvStore::new(&path).load();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    fs::set_permissions(parent, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(
        matches!(&flushed, Err(KvError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied),
        "{flushed:?}"
    );
    assert!(
        matches!(&loaded, Err(KvError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied),
        "{loaded:?}"
    );
    assert_eq!(FileKvStore::new(&path).load().unwrap(), old);
}
