//! The `PluginFiles` port (spec §12.3, §13.5): installing a plugin's code and removing the plugin
//! are all or nothing. The directory adapter and the in-memory fake pass the same contract; the
//! directory adapter also commits with one atomic write and cleans up what a crash left behind.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use notcho_core::installer::{Code, DirPluginFiles, MemoryPluginFiles, PluginFiles};
use notcho_core::kv::{Entries, KvStore};
use notcho_core::package::Package;
use tempfile::TempDir;

const ID: &str = "com.example.focus";

fn package(version: &str) -> Package {
    Package {
        manifest: format!(r#"{{"version":"{version}"}}"#),
        code: format!("export default {{}}; // {version}"),
        source_map: Some("{}".into()),
        assets: BTreeMap::from([
            ("assets/icon.png".into(), b"\x89PNG".to_vec()),
            ("assets/deep er/photo.jpg".into(), b"\xff\xd8".to_vec()),
        ]),
    }
}

/// A root with spaces in it, under a folder that doesn't exist yet.
fn root(dir: &TempDir) -> PathBuf {
    dir.path().join("Application Support").join("plugins dir")
}

fn code(root: &Path) -> PathBuf {
    root.join(ID).join("code")
}

fn current(root: &Path) -> String {
    fs::read_to_string(code(root).join("current")).unwrap()
}

/// What the directory adapter installed for `ID`, read back from disk.
fn on_disk(root: &Path) -> Option<Package> {
    let marker = fs::read_to_string(code(root).join("current")).ok()?;
    let dir = code(root).join(marker);
    let text = |name: &str| fs::read_to_string(dir.join(name));
    let mut assets = BTreeMap::new();
    let mut folders = vec![dir.join("assets")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(&dir).unwrap().to_str().unwrap();
                assets.insert(name.replace('\\', "/"), fs::read(&path).unwrap());
            }
        }
    }
    Some(Package {
        manifest: text("notcho.json").unwrap(),
        code: text("index.js").unwrap(),
        source_map: text("index.js.map").ok(),
        assets,
    })
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Fails the write of any file whose bytes are `disk full`, as a full disk would mid-copy.
fn full_on_marker(file: &mut fs::File, bytes: &[u8]) -> io::Result<()> {
    if bytes == b"disk full" {
        return Err(io::Error::new(io::ErrorKind::StorageFull, "disk full"));
    }
    file.write_all(bytes)
}

/// Fails only the commit: the write of the `current` marker for version 2.
fn full_on_commit(file: &mut fs::File, bytes: &[u8]) -> io::Result<()> {
    if bytes == b"2" {
        return Err(io::Error::new(io::ErrorKind::StorageFull, "disk full"));
    }
    file.write_all(bytes)
}

fn too_big(version: &str) -> Package {
    let mut package = package(version);
    package
        .assets
        .insert("assets/z.png".into(), b"disk full".to_vec());
    package
}

// ---- contract: both adapters behave the same (Liskov) ------------------------------------------

/// `files` fails exactly the replaces whose package holds `assets/z.png` (see [`too_big`]).
fn contract(files: &dyn PluginFiles, read: &dyn Fn() -> Option<Package>) {
    assert_eq!(read(), None);
    files.replace(ID, &package("1.0.0")).unwrap();
    assert_eq!(read(), Some(package("1.0.0")));
    files.replace(ID, &package("2.0.0")).unwrap();
    assert_eq!(read(), Some(package("2.0.0")), "a replace replaces");
    let error = files.replace(ID, &too_big("3.0.0")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert_eq!(
        read(),
        Some(package("2.0.0")),
        "a failed replace changes nothing"
    );
    let mut minimal = package("4.0.0");
    minimal.source_map = None;
    minimal.assets.clear();
    files.replace(ID, &minimal).unwrap();
    assert_eq!(read(), Some(minimal));
}

/// `lock(true)` makes every later remove fail, as a file another process holds open would.
fn remove_contract(
    files: &dyn PluginFiles,
    read: &dyn Fn() -> Option<Package>,
    lock: &dyn Fn(bool),
) {
    files.remove(ID).unwrap();
    assert_eq!(read(), None, "removing what isn't there succeeds");
    files.replace(ID, &package("1.0.0")).unwrap();
    lock(true);
    assert!(files.remove(ID).is_err());
    assert_eq!(
        read(),
        Some(package("1.0.0")),
        "a failed remove changes nothing"
    );
    lock(false);
    files.remove(ID).unwrap();
    assert_eq!(read(), None);
    files.replace(ID, &package("2.0.0")).unwrap();
    assert_eq!(
        read(),
        Some(package("2.0.0")),
        "a removed plugin can be installed again"
    );
}

/// The plugins with installed code, as a sorted list.
fn listed(files: &dyn PluginFiles) -> Vec<String> {
    files.installed().unwrap().into_iter().collect()
}

fn list_contract(files: &dyn PluginFiles) {
    assert!(listed(files).is_empty());
    files.replace(ID, &package("1.0.0")).unwrap();
    files.replace("com.example.a", &package("1.0.0")).unwrap();
    assert_eq!(listed(files), ["com.example.a", ID]);
    files.replace(ID, &package("2.0.0")).unwrap();
    let code = files.code(ID).unwrap();
    assert_eq!(code, Some(code_of(&package("2.0.0"))), "the current one");
    files.remove(ID).unwrap();
    assert_eq!(listed(files), ["com.example.a"]);
    assert_eq!(files.code(ID).unwrap(), None, "nothing installed");
    let mut no_map = package("3.0.0");
    no_map.source_map = None;
    files.replace(ID, &no_map).unwrap();
    assert_eq!(files.code(ID).unwrap(), Some(code_of(&no_map)));
    assert_eq!(files.manifest(ID).unwrap(), Some(no_map.manifest));
    assert_eq!(files.manifest("com.example.none").unwrap(), None);
}

fn code_of(package: &Package) -> Code {
    Code {
        manifest: package.manifest.clone(),
        bundle: package.code.clone(),
        source_map: package.source_map.clone(),
    }
}

/// A plugin's store lives beside its code: an update keeps it, a remove deletes it.
fn store_contract(files: &dyn PluginFiles) {
    let stored = Entries::from([("count".to_owned(), serde_json::json!(3))]);
    files.replace(ID, &package("1.0.0")).unwrap();
    files.store(ID).flush(&stored).unwrap();
    assert_eq!(
        files.store(ID).load().unwrap(),
        stored,
        "the same store again"
    );
    assert!(
        files.store("com.example.a").load().unwrap().is_empty(),
        "one per plugin"
    );
    files.replace(ID, &package("2.0.0")).unwrap();
    assert_eq!(
        files.store(ID).load().unwrap(),
        stored,
        "an update keeps it"
    );
    files.remove(ID).unwrap();
    assert!(
        files.store(ID).load().unwrap().is_empty(),
        "a remove deletes it"
    );
}

#[test]
fn the_fake_passes_the_store_contract() {
    store_contract(&MemoryPluginFiles::default());
}

#[test]
fn the_directory_adapter_passes_the_store_contract() {
    let dir = TempDir::new().unwrap();
    store_contract(&DirPluginFiles::new(root(&dir)));
}

#[test]
fn the_store_is_a_file_beside_the_code() {
    let dir = TempDir::new().unwrap();
    let files = DirPluginFiles::new(root(&dir));
    files.replace(ID, &package("1.0.0")).unwrap();
    files.store(ID).flush(&Entries::new()).unwrap();
    assert_eq!(names(&root(&dir).join(ID)), ["code", "storage.json"]);
}

/// A plugin's assets are read by their package path from the installed version only.
fn asset_contract(files: &dyn PluginFiles) {
    let icon = "assets/icon.png";
    let deep = "assets/deep er/photo.jpg";
    assert_eq!(files.asset(ID, icon).unwrap(), None, "nothing installed");
    files.replace(ID, &package("1.0.0")).unwrap();
    assert_eq!(files.asset(ID, icon).unwrap(), Some(b"\x89PNG".to_vec()));
    assert_eq!(files.asset(ID, deep).unwrap(), Some(b"\xff\xd8".to_vec()));
    assert_eq!(files.asset(ID, "assets/none.png").unwrap(), None);
    assert_eq!(files.asset("com.example.a", icon).unwrap(), None);
    let mut update = package("2.0.0");
    update.assets = BTreeMap::from([(icon.into(), b"GIF89a".to_vec())]);
    files.replace(ID, &update).unwrap();
    assert_eq!(files.asset(ID, icon).unwrap(), Some(b"GIF89a".to_vec()));
    assert_eq!(
        files.asset(ID, deep).unwrap(),
        None,
        "the update dropped it"
    );
    files.remove(ID).unwrap();
    assert_eq!(files.asset(ID, icon).unwrap(), None);
}

/// A plugin's message catalogs are read from the installed version, by language.
fn locales_contract(files: &dyn PluginFiles) {
    assert!(files.locales(ID).unwrap().is_empty(), "nothing installed");
    let mut with = package("1.0.0");
    with.assets.insert("locales/en.json".into(), b"{}".to_vec());
    with.assets
        .insert("locales/pt-BR.json".into(), br#"{"a":"b"}"#.to_vec());
    files.replace(ID, &with).unwrap();
    assert_eq!(
        files.locales(ID).unwrap(),
        BTreeMap::from([
            ("en".to_owned(), b"{}".to_vec()),
            ("pt-BR".to_owned(), br#"{"a":"b"}"#.to_vec())
        ])
    );
    assert!(files.locales("com.example.a").unwrap().is_empty());
    files.replace(ID, &package("2.0.0")).unwrap();
    assert!(
        files.locales(ID).unwrap().is_empty(),
        "the update dropped them"
    );
    assert!(files.locales("../evil").is_err());
}

#[test]
fn a_double_that_keeps_no_catalogs_reads_none() {
    let files = MemoryPluginFiles::default();
    let mut with = package("1.0.0");
    with.assets.insert("locales/en.json".into(), b"{}".to_vec());
    files.replace(ID, &with).unwrap();
    assert!(FailingWhenTooBig(&files).locales(ID).unwrap().is_empty());
}

#[test]
fn the_fake_passes_the_locales_contract() {
    locales_contract(&MemoryPluginFiles::default());
}

#[test]
fn the_directory_adapter_passes_the_locales_contract() {
    let dir = TempDir::new().unwrap();
    locales_contract(&DirPluginFiles::new(root(&dir)));
}

#[test]
fn the_fake_passes_the_asset_contract() {
    asset_contract(&MemoryPluginFiles::default());
}

#[test]
fn the_directory_adapter_passes_the_asset_contract() {
    let dir = TempDir::new().unwrap();
    asset_contract(&DirPluginFiles::new(root(&dir)));
}

/// Ids that aren't one portable folder name, on any OS: each could name a path outside the
/// plugins folder somewhere (spec §13.5), or another plugin's or the adapter's own folder: its
/// trash, an id differing only in case (one folder on a case-insensitive disk), a hidden name.
const BAD_IDS: [&str; 14] = [
    ".removed",
    "COM.EXAMPLE.X",
    "COM.EXAMPLE.FOCUS",
    ".com.example.a",
    "..",
    "../com.example.evil",
    "com.example.a/../../b",
    "com.example/focus",
    "/etc/passwd",
    "C:\\Windows",
    "\\\\server\\share",
    "..\\com.example.evil",
    "",
    "com.example\0.focus",
];

/// Asset paths that leave the plugin's folder or aren't portable, on any OS.
const BAD_PATHS: [&str; 9] = [
    "../../../../../secret.png",
    "assets/../../../../../../secret.png",
    "/etc/passwd",
    "C:\\secret.png",
    "\\\\server\\share\\secret.png",
    "assets\\..\\..\\secret.png",
    "assets//icon.png",
    "",
    "assets/icon\0.png",
];

fn refused<T: std::fmt::Debug>(result: io::Result<T>, what: &str) {
    let error = result.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{what}");
    assert!(
        error.to_string().contains("plugin's folder"),
        "{what}: {error}"
    );
}

/// The port itself refuses an id or asset path that isn't one safe name inside the plugin's
/// folder, whatever its caller checked, and leaves everything as it was.
fn refusal_contract(files: &dyn PluginFiles) {
    files.replace(ID, &package("1.0.0")).unwrap();
    for id in BAD_IDS {
        refused(files.replace(id, &package("1.0.0")), id);
        refused(files.remove(id), id);
        refused(files.code(id), id);
        refused(files.manifest(id), id);
        refused(files.asset(id, "assets/icon.png"), id);
        let store = files.store(id);
        assert!(store.load().is_err(), "{id}");
        assert!(store.flush(&Entries::new()).is_err(), "{id}");
    }
    for path in BAD_PATHS {
        refused(files.asset(ID, path), path);
        let mut bad = package("2.0.0");
        bad.assets.insert(path.into(), b"\x89PNG".to_vec());
        refused(files.replace(ID, &bad), path);
    }
    assert_eq!(listed(files), [ID]);
    assert_eq!(files.code(ID).unwrap(), Some(code_of(&package("1.0.0"))));
}

#[test]
fn the_fake_refuses_ids_and_paths_that_leave_the_plugin_folder() {
    refusal_contract(&MemoryPluginFiles::default());
}

#[test]
fn the_directory_adapter_refuses_ids_and_paths_that_leave_the_plugin_folder() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    fs::create_dir_all(&root).unwrap();
    fs::write(dir.path().join("secret.png"), b"secret").unwrap();
    refusal_contract(&DirPluginFiles::new(&root));
    assert_eq!(
        names(dir.path()),
        ["Application Support", "secret.png"],
        "nothing written outside the root"
    );
    assert_eq!(names(&root), [ID]);
    assert_eq!(
        fs::read(dir.path().join("secret.png")).unwrap(),
        b"secret",
        "nothing outside touched"
    );
}

#[test]
fn the_fake_passes_the_list_contract() {
    list_contract(&MemoryPluginFiles::default());
}

#[test]
fn the_directory_adapter_passes_the_list_contract() {
    let dir = TempDir::new().unwrap();
    list_contract(&DirPluginFiles::new(root(&dir)));
}

#[test]
fn only_folders_with_committed_code_are_listed() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    fs::create_dir_all(root.join("com.example.storage-only")).unwrap();
    fs::create_dir_all(root.join("com.example.corrupt").join("code").join("1")).unwrap();
    fs::write(root.join("com.example.corrupt/code/current"), b"x").unwrap();
    fs::create_dir_all(root.join(".removed").join("com.example.gone").join("code")).unwrap();
    fs::write(root.join("registry.json"), b"{}").unwrap();
    assert_eq!(listed(&files), [ID]);
    for unlisted in ["com.example.storage-only", "com.example.corrupt"] {
        assert_eq!(files.code(unlisted).unwrap(), None, "{unlisted}");
    }
}

#[test]
fn the_fake_passes_the_remove_contract() {
    let files = MemoryPluginFiles::default();
    remove_contract(&files, &|| files.get(ID), &|locked| {
        files.set_locked(locked)
    });
}

#[test]
fn the_directory_adapter_passes_the_remove_contract() {
    let dir = TempDir::new().unwrap();
    let files = DirPluginFiles::new(root(&dir));
    remove_contract(&files, &|| on_disk(&root(&dir)), &|locked| {
        lock_removal(&root(&dir), locked);
    });
}

/// Blocks the folder removed plugins are moved into with a file of the same name.
fn lock_removal(root: &Path, locked: bool) {
    let removed = root.join(".removed");
    _ = fs::remove_dir_all(&removed);
    _ = fs::remove_file(&removed);
    if locked {
        fs::write(&removed, b"").unwrap();
    }
}

#[test]
fn the_fake_passes_the_contract() {
    let files = MemoryPluginFiles::default();
    contract(&FailingWhenTooBig(&files), &|| files.get(ID));
}

#[test]
fn the_directory_adapter_passes_the_contract() {
    let dir = TempDir::new().unwrap();
    let files = DirPluginFiles::with_writer(root(&dir), full_on_marker);
    contract(&files, &|| on_disk(&root(&dir)));
}

/// Makes the fake fail the way the contract expects: full exactly for [`too_big`] packages.
struct FailingWhenTooBig<'a>(&'a MemoryPluginFiles);

impl PluginFiles for FailingWhenTooBig<'_> {
    fn replace(&self, id: &str, package: &Package) -> io::Result<()> {
        self.0.set_full(package.assets.contains_key("assets/z.png"));
        self.0.replace(id, package)
    }

    fn remove(&self, id: &str) -> io::Result<()> {
        self.0.remove(id)
    }

    fn installed(&self) -> io::Result<std::collections::BTreeSet<String>> {
        self.0.installed()
    }

    fn code(&self, id: &str) -> io::Result<Option<Code>> {
        self.0.code(id)
    }

    fn asset(&self, id: &str, path: &str) -> io::Result<Option<Vec<u8>>> {
        self.0.asset(id, path)
    }

    fn store(&self, id: &str) -> std::sync::Arc<dyn KvStore> {
        self.0.store(id)
    }
}

#[test]
fn the_fake_keeps_each_plugin_apart() {
    let files = MemoryPluginFiles::default();
    files.replace(ID, &package("1.0.0")).unwrap();
    files
        .replace("com.example.other", &package("9.0.0"))
        .unwrap();
    assert_eq!(files.get(ID), Some(package("1.0.0")));
    assert_eq!(files.get("com.example.other"), Some(package("9.0.0")));
    files.set_full(true);
    assert!(files.replace("com.example.new", &package("1.0.0")).is_err());
    assert_eq!(files.get("com.example.new"), None);
    files.set_full(false);
    assert!(files.replace("com.example.new", &package("1.0.0")).is_ok());
}

// ---- the directory adapter ---------------------------------------------------------------------

#[test]
fn code_goes_into_a_numbered_folder_named_by_the_current_marker() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    assert_eq!(names(&code(&root)), ["1", "current"]);
    assert_eq!(current(&root), "1");
    assert_eq!(
        names(&code(&root).join("1")),
        ["assets", "index.js", "index.js.map", "notcho.json"]
    );
    files.replace(ID, &package("2.0.0")).unwrap();
    assert_eq!(
        names(&code(&root)),
        ["2", "current"],
        "the old folder is removed"
    );
    assert_eq!(on_disk(&root), Some(package("2.0.0")));
}

#[test]
fn the_rest_of_the_plugin_folder_is_kept() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    fs::write(root.join(ID).join("storage.json"), b"{}").unwrap();
    files.replace(ID, &package("2.0.0")).unwrap();
    assert_eq!(names(&root.join(ID)), ["code", "storage.json"]);
}

#[test]
fn a_full_disk_mid_copy_leaves_the_installed_version_and_no_partial_copy() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::with_writer(&root, full_on_marker);
    files.replace(ID, &package("1.0.0")).unwrap();
    assert!(files.replace(ID, &too_big("2.0.0")).is_err());
    assert_eq!(names(&code(&root)), ["1", "current"]);
    assert_eq!(on_disk(&root), Some(package("1.0.0")));
}

#[test]
fn a_failed_first_install_leaves_nothing_to_load() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::with_writer(&root, full_on_marker);
    assert!(files.replace(ID, &too_big("1.0.0")).is_err());
    assert_eq!(on_disk(&root), None);
    assert!(names(&code(&root)).is_empty());
}

#[test]
fn a_failed_commit_leaves_the_installed_version() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::with_writer(&root, full_on_commit);
    files.replace(ID, &package("1.0.0")).unwrap();
    let error = files.replace(ID, &package("2.0.0")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert_eq!(current(&root), "1");
    assert_eq!(names(&code(&root)), ["1", "current"]);
    assert_eq!(on_disk(&root), Some(package("1.0.0")));
}

#[test]
fn what_a_crash_left_behind_is_cleaned_up_on_the_next_replace() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    // A crash mid-copy leaves a numbered folder; one mid-commit leaves the marker's temp file.
    fs::create_dir_all(code(&root).join("2").join("assets")).unwrap();
    fs::write(code(&root).join("current.tmp"), b"2").unwrap();
    files.replace(ID, &package("2.0.0")).unwrap();
    assert_eq!(names(&code(&root)), ["2", "current"]);
    assert_eq!(on_disk(&root), Some(package("2.0.0")));
}

#[test]
fn a_corrupt_marker_counts_as_nothing_installed() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    fs::create_dir_all(code(&root).join("1")).unwrap();
    fs::write(code(&root).join("current"), b"not a number").unwrap();
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    assert_eq!(names(&code(&root)), ["1", "current"]);
    assert_eq!(current(&root), "1");
    assert_eq!(on_disk(&root), Some(package("1.0.0")));
}

#[test]
fn a_marker_that_cannot_be_read_fails_the_replace_and_touches_nothing() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    fs::create_dir_all(code(&root).join("current")).unwrap();
    // Any write would fail with this, so a failure without it came before writing.
    let files = DirPluginFiles::with_writer(&root, |_, _| Err(io::Error::other("written")));
    let error = files.replace(ID, &package("1.0.0")).unwrap_err();
    assert_ne!(error.to_string(), "written");
    assert_eq!(names(&code(&root)), ["current"]);
}

#[test]
fn a_root_that_cannot_be_created_fails_the_replace() {
    let dir = TempDir::new().unwrap();
    let blocker = dir.path().join("a file");
    fs::write(&blocker, b"").unwrap();
    let files = DirPluginFiles::new(blocker.join("plugins"));
    assert!(files.replace(ID, &package("1.0.0")).is_err());
}

#[test]
fn a_remove_deletes_code_and_storage_and_nothing_else() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    files
        .replace("com.example.other", &package("9.0.0"))
        .unwrap();
    fs::write(root.join(ID).join("storage.json"), b"{}").unwrap();
    files.remove(ID).unwrap();
    assert!(!root.join(ID).exists());
    assert_eq!(names(&root), [".removed", "com.example.other"]);
    assert!(
        names(&root.join(".removed")).is_empty(),
        "nothing is left behind"
    );
}

#[test]
fn a_failed_remove_leaves_code_and_storage() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    fs::write(root.join(ID).join("storage.json"), b"{}").unwrap();
    lock_removal(&root, true);
    assert!(files.remove(ID).is_err());
    assert_eq!(names(&root.join(ID)), ["code", "storage.json"]);
    assert_eq!(on_disk(&root), Some(package("1.0.0")));
}

#[test]
fn a_remove_clears_what_a_crashed_remove_left_behind() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    fs::create_dir_all(root.join(".removed").join(ID).join("code")).unwrap();
    files.replace(ID, &package("1.0.0")).unwrap();
    files.remove(ID).unwrap();
    assert!(names(&root.join(".removed")).is_empty());
    assert!(!root.join(ID).exists());
}

#[test]
fn a_missing_root_is_nothing_to_remove() {
    let dir = TempDir::new().unwrap();
    let files = DirPluginFiles::new(root(&dir));
    files.remove(ID).unwrap();
    assert!(!root(&dir).exists(), "nothing is created");
}

#[cfg(unix)]
#[test]
fn a_root_without_write_access_fails_the_remove_and_touches_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    fs::create_dir_all(root.join(".removed")).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();
    let removed = files.remove(ID);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(removed.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(on_disk(&root), Some(package("1.0.0")));
}

#[cfg(unix)]
#[test]
fn leftovers_that_cannot_be_cleared_fail_the_remove_and_touch_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    let removed = root.join(".removed");
    fs::create_dir_all(removed.join(ID)).unwrap();
    fs::set_permissions(&removed, fs::Permissions::from_mode(0o555)).unwrap();
    let result = files.remove(ID);
    fs::set_permissions(&removed, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(on_disk(&root), Some(package("1.0.0")));
}

#[cfg(unix)]
#[test]
fn a_plugin_folder_that_cannot_be_looked_up_fails_the_remove() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).unwrap();
    let result = files.remove(ID);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(on_disk(&root), Some(package("1.0.0")));
}

#[test]
fn committed_code_missing_a_file_reads_as_an_error() {
    let dir = TempDir::new().unwrap();
    let root = root(&dir);
    let files = DirPluginFiles::new(&root);
    files.replace(ID, &package("1.0.0")).unwrap();
    let installed = code(&root).join(current(&root));
    fs::remove_file(installed.join("index.js")).unwrap();
    assert_eq!(files.code(ID).unwrap_err().kind(), io::ErrorKind::NotFound);
    // The manifest alone is read without the code.
    assert_eq!(files.manifest(ID).unwrap(), Some(package("1.0.0").manifest));
    fs::remove_file(installed.join("notcho.json")).unwrap();
    assert_eq!(files.code(ID).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(
        files.manifest(ID).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}
