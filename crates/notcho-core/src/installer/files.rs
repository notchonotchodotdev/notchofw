//! The `PluginFiles` port: where an installed plugin's code lives (spec §13.5). A replace is all
//! or nothing, so a failed install or update leaves the version before it.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::atomic::{Writer, replace, sibling};
use crate::package::Package;

/// The marker file naming the folder that holds the installed version.
const CURRENT: &str = "current";

pub trait PluginFiles: Send + Sync {
    /// Makes `package` plugin `id`'s code, in place of any version installed before: all of it
    /// or, on error, none of it. `id` comes from a validated manifest, so it is a safe file name.
    fn replace(&self, id: &str, package: &Package) -> io::Result<()>;
}

/// The real adapter. Plugin `id`'s code is in `<root>/<id>/code/<n>/`, where `<n>` is the number
/// in `<root>/<id>/code/current`. A replace writes the next numbered folder, then commits by
/// replacing `current` atomically, then removes the old folder; anything else under `code/` is
/// what a crash left and is removed first. The rest of `<root>/<id>/` (storage) is not touched.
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

impl PluginFiles for DirPluginFiles {
    fn replace(&self, id: &str, package: &Package) -> io::Result<()> {
        let code = self.root.join(id).join("code");
        fs::create_dir_all(&code)?;
        let current = match fs::read_to_string(code.join(CURRENT)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            read => read?.parse::<u64>().ok(),
        };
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
}

/// The in-memory fake. [`Self::set_full`] makes every replace fail, as a full disk does.
#[derive(Debug, Default)]
pub struct MemoryPluginFiles {
    plugins: Mutex<BTreeMap<String, Package>>,
    full: AtomicBool,
}

impl MemoryPluginFiles {
    /// Plugin `id`'s installed code.
    pub fn get(&self, id: &str) -> Option<Package> {
        self.plugins().get(id).cloned()
    }

    pub fn set_full(&self, full: bool) {
        self.full.store(full, Ordering::Relaxed);
    }

    fn plugins(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Package>> {
        self.plugins.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl PluginFiles for MemoryPluginFiles {
    fn replace(&self, id: &str, package: &Package) -> io::Result<()> {
        if self.full.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "disk full"));
        }
        self.plugins().insert(id.to_owned(), package.clone());
        Ok(())
    }
}
