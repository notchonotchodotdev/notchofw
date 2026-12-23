//! The in-memory `PackageArchive` fake: entries and their data, as a test lists them.

use super::{ArchiveError, Entry, PackageArchive};

/// An archive held as a list of entries, each with the data it reads as. An entry's declared
/// sizes and its data may disagree, as in a lying archive.
#[derive(Debug, Clone, Default)]
pub struct MemoryArchive {
    /// The archive's own size; [`MemoryArchive::new`] sets it to the files' total.
    pub size: u64,
    pub entries: Vec<(Entry, Vec<u8>)>,
}

impl MemoryArchive {
    /// An archive of plain `files`, stored uncompressed.
    #[must_use]
    pub fn new<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Self {
        let mut archive = Self::default();
        for (name, data) in files {
            archive.push(Entry::file(name, data.len() as u64), data);
            archive.size += data.len() as u64;
        }
        archive
    }

    /// Adds `entry`, which reads as `data`. The archive's size stays as it is.
    pub fn push(&mut self, entry: Entry, data: &[u8]) {
        self.entries.push((entry, data.to_vec()));
    }
}

impl PackageArchive for MemoryArchive {
    fn size(&self) -> u64 {
        self.size
    }

    fn entries(&mut self) -> Result<Vec<Entry>, ArchiveError> {
        Ok(self
            .entries
            .iter()
            .map(|(entry, _)| entry.clone())
            .collect())
    }

    fn read(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, ArchiveError> {
        let (_, data) = self
            .entries
            .get(index)
            .ok_or_else(|| ArchiveError(format!("no entry {index}")))?;
        let end = usize::try_from(limit).map_or(data.len(), |limit| limit.min(data.len()));
        Ok(data[..end].to_vec())
    }
}
