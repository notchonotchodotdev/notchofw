//! The `Blobs` contract (spec §3.2, Liskov): the in-memory fake and the folder adapter both pass
//! it. The adapter's own test writes to a temporary folder.
#![cfg(not(loom))]

mod support;

use notcho_marketplace::adapters::FsBlobs;
use notcho_marketplace::ports::Blobs;
use support::MemoryBlobs;

async fn contract(blobs: &dyn Blobs) {
    let path = "quarantine/abc.notchoplugin";
    assert_eq!(blobs.get(path).await.unwrap(), None);
    blobs.put(path, b"first").await.unwrap();
    assert_eq!(
        blobs.get(path).await.unwrap().as_deref(),
        Some(&b"first"[..])
    );
    // A path keeps what it was first given.
    blobs.put(path, b"second").await.unwrap();
    assert_eq!(
        blobs.get(path).await.unwrap().as_deref(),
        Some(&b"first"[..])
    );
    blobs.put("quarantine/def", b"").await.unwrap();
    assert_eq!(
        blobs.get("quarantine/def").await.unwrap().as_deref(),
        Some(&b""[..])
    );
}

#[tokio::test]
async fn the_memory_blobs_pass_the_contract() {
    contract(&MemoryBlobs::default()).await;
}

#[tokio::test]
async fn a_folder_passes_the_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(&FsBlobs::new(dir.path().join("blobs"))).await;
    let kept = std::fs::read(dir.path().join("blobs/quarantine/abc.notchoplugin")).unwrap();
    assert_eq!(kept, b"first");
    // Nothing half-written is left beside it.
    let names: Vec<_> = std::fs::read_dir(dir.path().join("blobs/quarantine"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[tokio::test]
async fn a_folder_that_cannot_be_written_fails() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("file");
    std::fs::write(&root, b"not a folder").unwrap();
    let blobs = FsBlobs::new(root);
    assert!(blobs.put("quarantine/abc", b"x").await.is_err());
    // Windows reads a path through a file as not found, so only Unix fails the read.
    if cfg!(unix) {
        assert!(blobs.get("quarantine/abc").await.is_err());
    }
}

#[tokio::test]
async fn reading_a_folder_as_a_blob_fails() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("quarantine").join("abc")).unwrap();
    let blobs = FsBlobs::new(dir.path().to_owned());
    assert!(blobs.get("quarantine/abc").await.is_err());
}

#[tokio::test]
async fn each_write_has_its_own_temporary_file() {
    // What another writer of the same path left half-written is never the file renamed into place.
    let dir = tempfile::tempdir().unwrap();
    let blobs = FsBlobs::new(dir.path().to_owned());
    std::fs::create_dir_all(dir.path().join("quarantine/.quarantine_abc.part")).unwrap();
    blobs.put("quarantine/abc", b"whole").await.unwrap();
    assert_eq!(
        blobs.get("quarantine/abc").await.unwrap().as_deref(),
        Some(&b"whole"[..])
    );
}
