//! The `PluginFiles` port: where an installed plugin's code and storage live (spec §13.5). A
//! replace and a remove are all or nothing, so a failed install, update or uninstall leaves what
//! was there before.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use notcho_protocol::manifest::check_id;

use crate::atomic::{Writer, replace, sibling};
use crate::kv::{Entries, FileKvStore, KvError, KvStore, MemoryKvStore};
use crate::package::{Package, is_safe, locale_of};

/// The marker file naming the folder that holds the installed version.
const CURRENT: &str = "current";
/// Where a remove moves a plugin's folder before deleting it. Not a valid plugin id.
const REMOVED: &str = ".removed";
/// A plugin's store, beside its `code/` folder.
const STORAGE: &str = "storage.json";

/// What a plugin runs from: its installed manifest, bundle and source map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub manifest: String,
    pub bundle: String,
    pub source_map: Option<String>,
}

/// Every method refuses, with [`io::ErrorKind::InvalidInput`], an `id` that isn't one portable
/// folder name or an asset path that would leave the plugin's folder, whatever its caller checked
/// (spec §13.5); [`PluginFiles::store`] gives a store whose every call fails so.
pub trait PluginFiles: Send + Sync {
    /// Makes `package` plugin `id`'s code, in place of any version installed before: all of it
    /// or, on error, none of it.
    fn replace(&self, id: &str, package: &Package) -> io::Result<()>;
    /// Deletes plugin `id`'s code and storage: all of it or, on error, none of it. A plugin that
    /// isn't there is removed already.
    fn remove(&self, id: &str) -> io::Result<()>;
    /// The ids of every plugin whose code is installed, whatever else lies beside them.
    fn installed(&self) -> io::Result<BTreeSet<String>>;
    /// Plugin `id`'s installed code; `None` if none is installed.
    fn code(&self, id: &str) -> io::Result<Option<Code>>;
    /// Plugin `id`'s installed manifest alone; `None` if none is installed.
    fn manifest(&self, id: &str) -> io::Result<Option<String>> {
        Ok(self.code(id)?.map(|code| code.manifest))
    }
    /// The bytes of the installed plugin `id`'s asset at `path`, its path in the package, which
    /// the caller has checked with [`crate::package::is_asset`]; `None` if there is none.
    fn asset(&self, id: &str, path: &str) -> io::Result<Option<Vec<u8>>>;
    /// Plugin `id`'s store, which an update keeps and a remove deletes.
    fn store(&self, id: &str) -> Arc<dyn KvStore>;
    /// The installed plugin `id`'s message catalogs (`locales/<tag>.json`), by language; none if
    /// it isn't installed. A test double that serves no catalogs needn't implement it.
    fn locales(&self, _id: &str) -> io::Result<Locales> {
        Ok(Locales::new())
    }
}

/// A plugin's message catalogs' bytes, by language.
pub type Locales = BTreeMap<String, Vec<u8>>;

/// The catalogs among a package's files, by language.
fn locales_in<'a>(files: impl Iterator<Item = (&'a str, &'a [u8])>) -> Locales {
    files
        .filter_map(|(path, bytes)| Some((locale_of(path)?.to_owned(), bytes.to_vec())))
        .collect()
}

/// The real adapter. Plugin `id`'s code is in `<root>/<id>/code/<n>/`, where `<n>` is the number
/// in `<root>/<id>/code/current`. A replace writes the next numbered folder, then commits by
/// replacing `current` atomically, then removes the old folder; anything else under `code/` is
/// what a crash left and is removed first. The rest of `<root>/<id>/` (storage) is not touched.
/// A remove renames `<root>/<id>/` to `<root>/.removed/<id>/`, the one step that removes the
/// plugin, then deletes that (ADR 0009).
#[derive(Debug)]
pub struct DirPluginFiles {
    root: PathBuf,
    write: Writer,
}

impl DirPluginFiles {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_writer(root, |file, bytes| file.write_all(bytes))
    }

    /// `write` writes each file's bytes; the seam tests use to fill the disk.
    pub fn with_writer(root: impl Into<PathBuf>, write: Writer) -> Self {
        Self {
            root: root.into(),
            write,
        }
    }

    fn write_files(&self, dir: &Path, package: &Package) -> io::Result<()> {
        let texts = [
            ("notcho.json", Some(&package.manifest)),
            ("index.js", Some(&package.code)),
            ("index.js.map", package.source_map.as_ref()),
        ];
        let texts = texts
            .into_iter()
            .filter_map(|(name, text)| Some((name, text?.as_bytes())));
        let assets = package
            .assets
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()));
        for (name, bytes) in texts.chain(assets) {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap_or(dir))?;
            let mut file = fs::File::create(&path)?;
            (self.write)(&mut file, bytes)?;
            file.sync_all()?;
        }
        Ok(())
    }
}

/// `id` if it is a valid plugin id (lowercase, no empty segment), so it names one portable folder
/// that is neither another plugin's (by case, on a case-insensitive disk) nor [`REMOVED`].
fn checked_id(id: &str) -> io::Result<&str> {
    checked("plugin id", id, check_id(id).is_ok())
}

/// `path` if it stays inside the plugin's folder and is portable.
fn checked_path(path: &str) -> io::Result<&str> {
    checked("asset path", path, is_safe(path))
}

fn checked<'a>(what: &str, text: &'a str, safe: bool) -> io::Result<&'a str> {
    if safe {
        return Ok(text);
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "{what} `{}` would leave the plugin's folder or isn't portable",
            text.escape_debug()
        ),
    ))
}

/// Refuses `package` for plugin `id` unless every name it writes stays in the plugin's folder.
fn check(id: &str, package: &Package) -> io::Result<()> {
    checked_id(id)?;
    package
        .assets
        .keys()
        .try_for_each(|path| checked_path(path).map(drop))
}

/// The store of a refused id: every call fails with why.
#[derive(Debug)]
struct Refused(String);

impl Refused {
    fn error(&self) -> KvError {
        KvError::Io(io::Error::new(io::ErrorKind::InvalidInput, self.0.clone()))
    }
}

impl KvStore for Refused {
    fn load(&self) -> Result<Entries, KvError> {
        Err(self.error())
    }

    fn flush(&self, _: &Entries) -> Result<(), KvError> {
        Err(self.error())
    }
}

/// Plugin `id`'s store from `make`, or one that refuses every call if `id` is refused.
fn store_or_refused(id: &str, make: impl FnOnce(&str) -> Arc<dyn KvStore>) -> Arc<dyn KvStore> {
    checked_id(id).map_or_else(|e| Arc::new(Refused(e.to_string())), make)
}

/// `Ok(None)` when the path doesn't exist; every other error passes through.
fn unless_missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

impl PluginFiles for DirPluginFiles {
    fn replace(&self, id: &str, package: &Package) -> io::Result<()> {
        check(id, package)?;
        let code = self.root.join(id).join("code");
        fs::create_dir_all(&code)?;
        let current = unless_missing(fs::read_to_string(code.join(CURRENT)))?
            .and_then(|n| n.parse::<u64>().ok());
        let keep = current.map(|n| n.to_string());
        for entry in fs::read_dir(&code)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == CURRENT || keep.as_deref().is_some_and(|k| name == k) {
                continue;
            }
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
            }
        }
        let next = current.map_or(1, |n| n + 1).to_string();
        let dir = code.join(&next);
        let marker = code.join(CURRENT);
        let written = self
            .write_files(&dir, package)
            .and_then(|()| replace(&marker, next.as_bytes(), self.write));
        if written.is_err() {
            // Best effort: what is left is cleaned up by the next replace.
            _ = fs::remove_dir_all(&dir);
            _ = fs::remove_file(sibling(&marker, ".tmp"));
        }
        written?;
        if let Some(old) = keep {
            _ = fs::remove_dir_all(code.join(old));
        }
        Ok(())
    }

    fn remove(&self, id: &str) -> io::Result<()> {
        let folder = self.root.join(checked_id(id)?);
        if unless_missing(fs::symlink_metadata(&folder))?.is_none() {
            return Ok(());
        }
        let removed = self.root.join(REMOVED);
        fs::create_dir_all(&removed)?;
        // Windows can't rename a folder over one that exists: clear what a crash left first.
        let trash = removed.join(id);
        unless_missing(fs::remove_dir_all(&trash))?;
        fs::rename(&folder, &trash)?;
        // Best effort: what is left is cleared by the next remove of this plugin.
        _ = fs::remove_dir_all(&trash);
        Ok(())
    }

    fn installed(&self) -> io::Result<BTreeSet<String>> {
        let Some(entries) = unless_missing(fs::read_dir(&self.root))? else {
            return Ok(BTreeSet::new());
        };
        let mut ids = BTreeSet::new();
        for entry in entries {
            let entry = entry?;
            // A name that isn't UTF-8 can't be a plugin id.
            if let (Some(_), Ok(id)) = (committed(&entry.path()), entry.file_name().into_string()) {
                ids.insert(id);
            }
        }
        Ok(ids)
    }

    fn code(&self, id: &str) -> io::Result<Option<Code>> {
        let Some(dir) = committed(&self.root.join(checked_id(id)?)) else {
            return Ok(None);
        };
        Ok(Some(Code {
            manifest: fs::read_to_string(dir.join("notcho.json"))?,
            bundle: fs::read_to_string(dir.join("index.js"))?,
            source_map: unless_missing(fs::read_to_string(dir.join("index.js.map")))?,
        }))
    }

    fn manifest(&self, id: &str) -> io::Result<Option<String>> {
        committed(&self.root.join(checked_id(id)?))
            .map(|dir| fs::read_to_string(dir.join("notcho.json")))
            .transpose()
    }

    fn asset(&self, id: &str, path: &str) -> io::Result<Option<Vec<u8>>> {
        let path = checked_path(path)?;
        let Some(dir) = committed(&self.root.join(checked_id(id)?)) else {
            return Ok(None);
        };
        unless_missing(fs::read(dir.join(path)))
    }

    fn locales(&self, id: &str) -> io::Result<Locales> {
        let Some(dir) = committed(&self.root.join(checked_id(id)?)) else {
            return Ok(Locales::new());
        };
        let mut files = Vec::new();
        for entry in unless_missing(fs::read_dir(dir.join("locales")))?
            .into_iter()
            .flatten()
        {
            let entry = entry?;
            let name = format!("locales/{}", entry.file_name().to_string_lossy());
            files.push((name, fs::read(entry.path())?));
        }
        Ok(locales_in(
            files.iter().map(|(p, b)| (p.as_str(), b.as_slice())),
        ))
    }

    fn store(&self, id: &str) -> Arc<dyn KvStore> {
        store_or_refused(id, |id| {
            Arc::new(FileKvStore::new(self.root.join(id).join(STORAGE)))
        })
    }
}

/// The folder holding the code installed in `plugin` (a `<root>/<id>/`), if any. A missing or
/// unreadable marker means nothing is installed (ADR 0009).
fn committed(plugin: &Path) -> Option<PathBuf> {
    let code = plugin.join("code");
    let marker = fs::read_to_string(code.join(CURRENT)).ok()?;
    let dir = code.join(marker.parse::<u64>().ok()?.to_string());
    dir.is_dir().then_some(dir)
}

/// The in-memory fake. [`Self::set_full`] makes every replace fail, as a full disk does, and
/// [`Self::set_locked`] every remove, as files another process holds open do.
#[derive(Debug, Default)]
pub struct MemoryPluginFiles {
    plugins: Mutex<BTreeMap<String, Package>>,
    stores: Mutex<BTreeMap<String, Arc<MemoryKvStore>>>,
    full: AtomicBool,
    locked: AtomicBool,
}

impl MemoryPluginFiles {
    /// Plugin `id`'s installed code.
    pub fn get(&self, id: &str) -> Option<Package> {
        self.plugins().get(id).cloned()
    }

    pub fn set_full(&self, full: bool) {
        self.full.store(full, Ordering::Relaxed);
    }

    pub fn set_locked(&self, locked: bool) {
        self.locked.store(locked, Ordering::Relaxed);
    }

    fn plugins(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Package>> {
        lock(&self.plugins)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PluginFiles for MemoryPluginFiles {
    fn replace(&self, id: &str, package: &Package) -> io::Result<()> {
        if self.full.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "disk full"));
        }
        check(id, package)?;
        self.plugins().insert(id.to_owned(), package.clone());
        Ok(())
    }

    fn remove(&self, id: &str) -> io::Result<()> {
        if self.locked.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "locked"));
        }
        checked_id(id)?;
        self.plugins().remove(id);
        lock(&self.stores).remove(id);
        Ok(())
    }

    fn installed(&self) -> io::Result<BTreeSet<String>> {
        Ok(self.plugins().keys().cloned().collect())
    }

    fn code(&self, id: &str) -> io::Result<Option<Code>> {
        Ok(self.get(checked_id(id)?).map(|package| Code {
            manifest: package.manifest,
            bundle: package.code,
            source_map: package.source_map,
        }))
    }

    fn asset(&self, id: &str, path: &str) -> io::Result<Option<Vec<u8>>> {
        let path = checked_path(path)?;
        Ok(self
            .get(checked_id(id)?)
            .and_then(|mut package| package.assets.remove(path)))
    }

    fn store(&self, id: &str) -> Arc<dyn KvStore> {
        store_or_refused(id, |id| {
            lock(&self.stores).entry(id.to_owned()).or_default().clone()
        })
    }

    fn locales(&self, id: &str) -> io::Result<Locales> {
        let assets = self
            .get(checked_id(id)?)
            .map(|p| p.assets)
            .unwrap_or_default();
        Ok(locales_in(
            assets.iter().map(|(p, b)| (p.as_str(), b.as_slice())),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::unless_missing;
    use std::io;

    // Other errors come only from OS permission tricks the Windows runner can't stage, so the rule is tested here.
    #[test]
    fn only_a_missing_path_is_tolerated() {
        assert_eq!(unless_missing(Ok(7)).unwrap(), Some(7));
        assert_eq!(
            unless_missing::<()>(Err(io::ErrorKind::NotFound.into())).unwrap(),
            None
        );
        let denied = unless_missing::<()>(Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(denied.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }
}
