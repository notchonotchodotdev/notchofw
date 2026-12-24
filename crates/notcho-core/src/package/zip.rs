//! The zip `PackageArchive` adapter (ADR 0008), over the package's bytes. Only stored and
//! deflated entries can be read; any other method reads as an error.

use std::io::{Cursor, Read};

use super::{ArchiveError, Entry, EntryKind, PackageArchive};

/// How a central directory record starts.
const RECORD_SIGNATURE: &[u8] = b"PK\x01\x02";

/// A zip archive in memory. Its directory is parsed only when first needed, after the caller
/// could check [`PackageArchive::size`].
pub struct ZipArchive<'a> {
    bytes: &'a [u8],
    zip: Option<zip::ZipArchive<Cursor<&'a [u8]>>>,
}

impl<'a> ZipArchive<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, zip: None }
    }

    fn zip(&mut self) -> Result<&mut zip::ZipArchive<Cursor<&'a [u8]>>, ArchiveError> {
        if self.zip.is_none() {
            self.zip = Some(zip::ZipArchive::new(Cursor::new(self.bytes)).map_err(invalid)?);
        }
        Ok(self.zip.as_mut().expect("parsed above"))
    }
}

impl PackageArchive for ZipArchive<'_> {
    fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    /// How many central directory record signatures the bytes hold: each record the zip reader
    /// parses must start with one, so no directory, whatever its end record claims, lists more.
    fn most_entries(&self) -> Option<usize> {
        Some(
            self.bytes
                .windows(RECORD_SIGNATURE.len())
                .filter(|window| *window == RECORD_SIGNATURE)
                .count(),
        )
    }

    fn entries(&mut self) -> Result<Vec<Entry>, ArchiveError> {
        let zip = self.zip()?;
        (0..zip.len())
            .map(|index| {
                // Raw: listed without decrypting or inflating anything.
                let file = zip.by_index_raw(index).map_err(invalid)?;
                let kind = if file.is_symlink() {
                    EntryKind::Symlink
                } else if file.is_dir() {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                };
                Ok(Entry {
                    name: file.name().map_err(invalid)?.into_owned(),
                    kind,
                    compressed_size: file.compressed_size(),
                    size: file.size(),
                    encrypted: file.encrypted(),
                })
            })
            .collect()
    }

    fn read(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, ArchiveError> {
        let file = self.zip()?.by_index(index).map_err(invalid)?;
        let mut data = Vec::new();
        file.take(limit).read_to_end(&mut data).map_err(invalid)?;
        Ok(data)
    }
}

fn invalid(error: impl std::fmt::Display) -> ArchiveError {
    ArchiveError(error.to_string())
}
