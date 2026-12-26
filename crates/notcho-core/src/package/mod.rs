//! Reading a `.notchoplugin` (spec §12.1). The [`PackageArchive`] port lists an archive's entries
//! and reads them; [`read_package`] checks every archive rule on what it lists before it reads
//! anything, so an untrusted package can't make the core inflate more than 50 MB or write outside
//! the plugin's folder. [`ZipArchive`] is the real adapter, [`MemoryArchive`] the fake.

mod memory;
mod zip;

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io::Read;

use notcho_protocol::manifest::WINDOWS_DEVICE_NAMES;
use unicode_normalization::UnicodeNormalization;

use crate::l10n::{self, Message};
use crate::signature::SignatureError;

pub use memory::MemoryArchive;
pub use zip::ZipArchive;

/// The largest package file, in bytes.
pub const MAX_COMPRESSED: u64 = 20 * 1024 * 1024;
/// The most a package may unpack to, in bytes.
pub const MAX_UNCOMPRESSED: u64 = 50 * 1024 * 1024;
/// The most entries a package may hold.
pub const MAX_ENTRIES: usize = 500;
const MAX_RATIO: u64 = 100;

const MANIFEST: &str = "notcho.json";
const CODE: &str = "index.js";
const SOURCE_MAP: &str = "index.js.map";
/// The developer's signature (ADR 0031).
const SIGNATURE: &str = "notcho.sig";
const ASSETS: &str = "assets";
const LOCALES: &str = "locales";
/// The image formats `Image` shows (spec §10.5).
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// How each archive format we refuse to nest starts, at `offset`.
const ARCHIVE_SIGNATURES: [(usize, &[u8]); 10] = [
    (0, b"PK\x03\x04"),         // zip
    (0, b"PK\x05\x06"),         // empty zip
    (0, b"\x1f\x8b"),           // gzip
    (0, b"7z\xbc\xaf\x27\x1c"), // 7-Zip
    (0, b"Rar!\x1a\x07"),       // RAR
    (0, b"\xfd7zXZ\x00"),       // xz
    (0, b"\x28\xb5\x2f\xfd"),   // zstd
    (4, b"1AY&SY"),             // bzip2, after `BZh` and the block size
    (257, b"ustar\0"),          // POSIX tar
    (257, b"ustar  \0"),        // GNU tar
];

/// What an entry is, as the archive records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
}

/// One entry, as the archive's directory lists it. Nothing here is trusted: the sizes are what
/// the archive claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The path, as stored; a directory's ends in `/`.
    pub name: String,
    pub kind: EntryKind,
    pub compressed_size: u64,
    pub size: u64,
    pub encrypted: bool,
}

impl Entry {
    /// A plain file of `size` bytes, stored uncompressed.
    #[must_use]
    pub fn file(name: &str, size: u64) -> Self {
        Self {
            name: name.to_owned(),
            kind: EntryKind::File,
            compressed_size: size,
            size,
            encrypted: false,
        }
    }

    /// A directory; `name` ends in `/`.
    #[must_use]
    pub fn directory(name: &str) -> Self {
        Self {
            kind: EntryKind::Directory,
            ..Self::file(name, 0)
        }
    }
}

/// Why the archive itself couldn't be read: not an archive, truncated, corrupt data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveError(pub String);

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ArchiveError {}

/// An archive of a plugin package (spec §3.2).
pub trait PackageArchive {
    /// The archive's own size, in bytes.
    fn size(&self) -> u64;

    /// At most how many entries [`Self::entries`] can list, known without listing them, so a
    /// directory of a million records is refused before it is parsed; `None` if unknown.
    fn most_entries(&self) -> Option<usize> {
        None
    }

    /// Every entry, in the archive's order.
    fn entries(&mut self) -> Result<Vec<Entry>, ArchiveError>;

    /// The contents of entry `index` (in [`Self::entries`]' order), but at most `limit` bytes.
    fn read(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, ArchiveError>;
}

/// A package's files, checked against spec §12.1. The manifest is not validated yet (§12.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub manifest: String,
    pub code: String,
    pub source_map: Option<String>,
    /// Each image under `assets/` and each message catalog under `locales/`, by its path in the
    /// package.
    pub assets: BTreeMap<String, Vec<u8>>,
}

/// Why a package was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageError {
    /// The archive is not a valid zip, is cut short or corrupt, or an entry isn't the size its
    /// header says.
    Malformed(String),
    CompressedTooLarge,
    UncompressedTooLarge,
    TooManyEntries(usize),
    /// The entry inflates more than 100 times: a zip bomb.
    RatioTooHigh(String),
    Encrypted(String),
    Symlink(String),
    /// Absolute, with `..`, `.` or empty segments, a backslash, a `:` or a control character.
    UnsafePath(String),
    NestedArchive(String),
    /// The second of two names that are the same after case folding and NFC.
    Duplicate(String),
    /// Not one of the files a package may hold.
    UnexpectedFile(String),
    Missing(&'static str),
    NotUtf8(String),
    /// `notcho.sig` doesn't verify (ADR 0031).
    Signature(SignatureError),
}

impl PackageError {
    /// Why the package was refused, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        let named = |message: Message, name: &str| message.arg("name", name);
        match self {
            Self::Malformed(reason) => {
                Message::new("package-malformed").arg("error", reason.as_str())
            }
            Self::CompressedTooLarge => Message::new("package-compressed-too-large"),
            Self::UncompressedTooLarge => Message::new("package-uncompressed-too-large"),
            Self::TooManyEntries(count) => Message::new("package-too-many-entries")
                .arg("count", *count as u64)
                .arg("most", MAX_ENTRIES as u64),
            Self::RatioTooHigh(name) => {
                named(Message::new("package-ratio-too-high"), name).arg("ratio", MAX_RATIO)
            }
            Self::Encrypted(name) => named(Message::new("package-encrypted"), name),
            Self::Symlink(name) => named(Message::new("package-symlink"), name),
            Self::UnsafePath(name) => {
                named(Message::new("package-unsafe-path"), &format!("{name:?}"))
            }
            Self::NestedArchive(name) => named(Message::new("package-nested-archive"), name),
            Self::Duplicate(name) => named(Message::new("package-duplicate"), name),
            Self::UnexpectedFile(name) => named(Message::new("package-unexpected-file"), name),
            Self::Missing(name) => named(Message::new("package-missing"), name),
            Self::NotUtf8(name) => named(Message::new("package-not-utf8"), name),
            Self::Signature(e) => Message::new("package-signature").arg("error", e.message()),
        }
    }
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for PackageError {}

impl From<SignatureError> for PackageError {
    fn from(error: SignatureError) -> Self {
        Self::Signature(error)
    }
}

impl From<ArchiveError> for PackageError {
    fn from(error: ArchiveError) -> Self {
        Self::Malformed(error.0)
    }
}

/// Checks `archive` against every rule of spec §12.1 and reads its files. Sizes, names and kinds
/// are checked on the listing first; each file is then read only up to its declared size, so
/// memory stays within the 50 MB limit whatever the archive claims.
pub fn read_package(archive: &mut dyn PackageArchive) -> Result<Package, PackageError> {
    read_package_and_signature(archive).map(|(package, _)| package)
}

/// [`read_package`], also returning `notcho.sig`'s bytes when the package holds one; they are
/// checked by [`crate::signature::verify`], not here.
pub fn read_package_and_signature(
    archive: &mut dyn PackageArchive,
) -> Result<(Package, Option<Vec<u8>>), PackageError> {
    if archive.size() > MAX_COMPRESSED {
        return Err(PackageError::CompressedTooLarge);
    }
    if let Some(most) = archive.most_entries().filter(|&most| most > MAX_ENTRIES) {
        return Err(PackageError::TooManyEntries(most));
    }
    let entries = archive.entries()?;
    if entries.len() > MAX_ENTRIES {
        return Err(PackageError::TooManyEntries(entries.len()));
    }
    let mut seen = HashSet::new();
    let mut total: u64 = 0;
    for entry in &entries {
        check(entry)?;
        if !seen.insert(folded(entry.name.trim_end_matches('/'))) {
            return Err(PackageError::Duplicate(entry.name.clone()));
        }
        total = total.saturating_add(entry.size);
    }
    if total > MAX_UNCOMPRESSED {
        return Err(PackageError::UncompressedTooLarge);
    }
    for required in [MANIFEST, CODE] {
        if !entries.iter().any(|e| e.name == required) {
            return Err(PackageError::Missing(required));
        }
    }
    let mut package = Package {
        manifest: String::new(),
        code: String::new(),
        source_map: None,
        assets: BTreeMap::new(),
    };
    let mut signature = None;
    for (index, entry) in entries.iter().enumerate() {
        if entry.kind == EntryKind::Directory {
            continue;
        }
        let data = archive.read(index, entry.size.saturating_add(1))?;
        if data.len() as u64 != entry.size {
            return Err(PackageError::Malformed(format!(
                "{} is not the size its header says",
                entry.name
            )));
        }
        if is_archive(&data) {
            return Err(PackageError::NestedArchive(entry.name.clone()));
        }
        let text =
            |data| String::from_utf8(data).map_err(|_| PackageError::NotUtf8(entry.name.clone()));
        match entry.name.as_str() {
            MANIFEST => package.manifest = text(data)?,
            CODE => package.code = text(data)?,
            SOURCE_MAP => package.source_map = Some(text(data)?),
            SIGNATURE => signature = Some(data),
            name => {
                if let Some(why) = locale_of(name).and_then(|_| catalog_problem(&data)) {
                    return Err(PackageError::Malformed(format!("{name}: {why}")));
                }
                package.assets.insert(entry.name.clone(), data);
            }
        }
    }
    Ok((package, signature))
}

/// Reads a package file and checks it like [`read_package`]. At most 20 MB and one byte are read,
/// so a file too large is refused without holding more of it.
pub fn read_package_file(file: &mut dyn Read) -> Result<Package, PackageError> {
    read_package_file_and_signature(file).map(|(package, _)| package)
}

/// [`read_package_file`], also returning `notcho.sig`'s bytes as [`read_package_and_signature`].
pub fn read_package_file_and_signature(
    file: &mut dyn Read,
) -> Result<(Package, Option<Vec<u8>>), PackageError> {
    let mut bytes = Vec::new();
    file.take(MAX_COMPRESSED + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| PackageError::Malformed(format!("the file couldn't be read: {e}")))?;
    read_package_and_signature(&mut ZipArchive::new(&bytes))
}

/// Every file of `package` by its path in the archive, as a signature lists them (ADR 0031).
#[must_use]
pub fn files(package: &Package) -> BTreeMap<&str, &[u8]> {
    let mut files = BTreeMap::from([
        (MANIFEST, package.manifest.as_bytes()),
        (CODE, package.code.as_bytes()),
    ]);
    if let Some(map) = &package.source_map {
        files.insert(SOURCE_MAP, map.as_bytes());
    }
    for (path, data) in &package.assets {
        files.insert(path, data);
    }
    files
}

/// The rules one entry's listing must meet on its own.
fn check(entry: &Entry) -> Result<(), PackageError> {
    let name = &entry.name;
    if entry.encrypted {
        return Err(PackageError::Encrypted(name.clone()));
    }
    if entry.kind == EntryKind::Symlink {
        return Err(PackageError::Symlink(name.clone()));
    }
    let path = match entry.kind {
        EntryKind::Directory => name.strip_suffix('/').unwrap_or(name),
        _ => name,
    };
    if !is_safe(path) {
        return Err(PackageError::UnsafePath(name.clone()));
    }
    if !is_allowed(path, entry.kind) {
        return Err(PackageError::UnexpectedFile(name.clone()));
    }
    if entry.size > entry.compressed_size.saturating_mul(MAX_RATIO) {
        return Err(PackageError::RatioTooHigh(name.clone()));
    }
    Ok(())
}

/// Whether `path` is relative, stays inside the package, and is portable: no `.`, `..` or empty
/// segments, no `\` (a separator on Windows), `:` (a drive or a stream) or control characters,
/// and no segment Windows can't create.
pub(crate) fn is_safe(path: &str) -> bool {
    !path
        .chars()
        .any(|c| c == '\\' || c == ':' || c.is_control())
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !is_windows_reserved(part))
}

/// Whether Windows refuses `part` as a file name: a device name whatever its extension or case
/// (`con.png`, `COM1`), or a name ending in `.` or a space.
fn is_windows_reserved(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end();
    part.ends_with(['.', ' ']) || WINDOWS_DEVICE_NAMES.contains(&stem.to_lowercase().as_str())
}

/// Whether `path` names an image a package may hold under `assets/` (spec §12.1), the only
/// files an `Image` src may read.
pub fn is_asset(path: &str) -> bool {
    path.starts_with("assets/") && is_safe(path) && is_allowed(path, EntryKind::File)
}

/// The language of a message catalog at `path`, `locales/<BCP 47 tag>.json` (spec §12.1).
#[must_use]
pub fn locale_of(path: &str) -> Option<&str> {
    let tag = path.strip_prefix("locales/")?.strip_suffix(".json")?;
    (!tag.contains('/') && is_safe(path) && tag.parse::<unic_langid::LanguageIdentifier>().is_ok())
        .then_some(tag)
}

/// Why `data` isn't a message catalog: a JSON object of strings, by message id.
fn catalog_problem(data: &[u8]) -> Option<String> {
    match serde_json::from_slice::<serde_json::Value>(data) {
        Err(e) => Some(e.to_string()),
        Ok(serde_json::Value::Object(messages)) => messages
            .iter()
            .find(|(_, message)| !message.is_string())
            .map(|(id, _)| format!("`{id}` is not a string")),
        Ok(_) => Some("not an object of messages".to_owned()),
    }
}

/// Whether a package may hold an entry of `kind` at `path` (spec §12.1).
fn is_allowed(path: &str, kind: EntryKind) -> bool {
    let in_assets = path
        .strip_prefix(ASSETS)
        .and_then(|rest| rest.strip_prefix('/'));
    match kind {
        EntryKind::Directory => path == ASSETS || path == LOCALES || in_assets.is_some(),
        _ => {
            matches!(path, MANIFEST | CODE | SOURCE_MAP | SIGNATURE)
                || locale_of(path).is_some()
                || in_assets
                    .and_then(|p| p.rsplit_once('.'))
                    .is_some_and(|(_, extension)| {
                        IMAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
                    })
        }
    }
}

/// `name` as case-insensitive, normalising file systems compare it.
// shortcut: lower-casing is Unicode's simple case folding, not full folding (`ß` stays apart
// from `ss`); move to full folding if a file system that folds fully is ever a target.
fn folded(name: &str) -> String {
    name.to_lowercase().nfc().collect()
}

/// Whether `data` starts like an archive.
fn is_archive(data: &[u8]) -> bool {
    ARCHIVE_SIGNATURES.iter().any(|(offset, signature)| {
        data.get(*offset..)
            .is_some_and(|rest| rest.starts_with(signature))
    })
}
