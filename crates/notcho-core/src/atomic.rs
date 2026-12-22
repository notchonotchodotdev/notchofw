//! Whole-file replacement shared by the file-backed stores: write `<path>.tmp` in the same
//! directory, fsync it, rename it over `<path>`. A crash leaves the old file or the new one.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

/// Writes the bytes into the temp file; the seam tests use to crash mid-write.
pub type Writer = fn(&mut File, &[u8]) -> io::Result<()>;

/// `<path><suffix>`, next to `path`.
pub(crate) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    name.into()
}

/// Replaces `path` with `bytes`, creating missing directories. Callers serialise their own calls.
pub(crate) fn replace(path: &Path, bytes: &[u8], write: Writer) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(Path::new("")))?;
    let temp = sibling(path, ".tmp");
    let mut file = File::create(&temp)?;
    write(&mut file, bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path)
}
