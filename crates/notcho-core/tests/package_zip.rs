//! The zip `PackageArchive` adapter (spec §12.1): it passes the fake's contract, and the package
//! rules hold on real archives built the way attackers build them.

use std::io::{Cursor, Write};

use notcho_core::package::{
    Entry, EntryKind, MemoryArchive, PackageArchive, PackageError, ZipArchive, read_package,
    read_package_file,
};
use zip::unstable::write::FileOptionsExt;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const MANIFEST: &[u8] = br#"{"id":"com.example.focus"}"#;
const CODE: &[u8] = b"export default {};";

fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
}

fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)
}

/// A zip of `files`, each written with its options.
fn zip_of(files: &[(&str, &[u8], SimpleFileOptions)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data, options) in files {
        writer.start_file(*name, *options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A zip of the smallest valid package plus `extra`, stored.
fn package_with(extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut files = vec![
        ("notcho.json", MANIFEST, stored()),
        ("index.js", CODE, stored()),
    ];
    files.extend(extra.iter().map(|(name, data)| (*name, *data, stored())));
    zip_of(&files)
}

fn read(bytes: &[u8]) -> Result<notcho_core::package::Package, PackageError> {
    read_package(&mut ZipArchive::new(bytes))
}

// ---- contract: the fake and the zip reader behave the same (Liskov) ----------------------------

fn contract(archive: &mut dyn PackageArchive) {
    let entries = archive.entries().unwrap();
    let names: Vec<_> = entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind, e.size))
        .collect();
    assert_eq!(
        names,
        [
            ("notcho.json", EntryKind::File, 26),
            ("index.js", EntryKind::File, 18)
        ]
    );
    assert!(entries.iter().all(|e| !e.encrypted));
    assert_eq!(archive.read(1, 100).unwrap(), CODE);
    assert_eq!(
        archive.read(1, 6).unwrap(),
        b"export",
        "reads stop at the limit"
    );
    assert_eq!(archive.read(0, 0).unwrap(), b"");
    assert!(archive.read(2, 100).is_err(), "no such entry");
}

#[test]
fn the_fake_passes_the_contract() {
    contract(&mut MemoryArchive::new([
        ("notcho.json", MANIFEST),
        ("index.js", CODE),
    ]));
}

#[test]
fn the_zip_reader_passes_the_contract() {
    let bytes = package_with(&[]);
    let mut archive = ZipArchive::new(&bytes);
    assert_eq!(archive.size(), bytes.len() as u64);
    contract(&mut archive);
    // Reading first, before listing, works too.
    assert_eq!(ZipArchive::new(&bytes).read(1, 100).unwrap(), CODE);
}

// ---- real archives ------------------------------------------------------------------------------

#[test]
fn a_deflated_package_reads_whole() {
    // Varied bytes, which deflate well under 100:1.
    let icon: Vec<u8> = (0..4096u32).map(|i| (i * 31 % 251) as u8).collect();
    let bytes = zip_of(&[
        ("notcho.json", MANIFEST, deflated()),
        ("index.js", CODE, deflated()),
        ("assets/icon.png", &icon, deflated()),
    ]);
    let package = read(&bytes).unwrap();
    assert_eq!(package.code, std::str::from_utf8(CODE).unwrap());
    assert_eq!(package.assets["assets/icon.png"], icon);
}

#[test]
fn zip_slip_names_are_refused() {
    for name in [
        "../evil.js",
        "/etc/evil.png",
        "C:\\evil.png",
        "assets/../../evil.png",
    ] {
        assert_eq!(
            read(&package_with(&[(name, b"x")])),
            Err(PackageError::UnsafePath(name.to_owned())),
            "{name}"
        );
    }
}

#[test]
fn a_symlink_is_refused() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [("notcho.json", MANIFEST), ("index.js", CODE)] {
        writer.start_file(name, stored()).unwrap();
        writer.write_all(data).unwrap();
    }
    writer
        .add_symlink("assets/a.png", "/etc/passwd", stored())
        .unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    assert_eq!(
        read(&bytes),
        Err(PackageError::Symlink("assets/a.png".to_owned()))
    );
}

#[test]
fn a_directory_entry_is_listed_as_one() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer.add_directory("assets/", stored()).unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    let entries = ZipArchive::new(&bytes).entries().unwrap();
    assert_eq!(entries, [Entry::directory("assets/")]);
}

#[test]
fn a_nested_zip_is_refused() {
    let inner = package_with(&[]);
    assert_eq!(
        read(&package_with(&[("assets/a.png", &inner)])),
        Err(PackageError::NestedArchive("assets/a.png".to_owned()))
    );
}

#[test]
fn duplicate_names_are_refused() {
    // Zip writers refuse duplicates, so rename `assets/b.png` in place, in both headers.
    let bytes = package_with(&[("assets/a.png", b"1"), ("assets/b.png", b"2")]);
    let renamed = replace_all(&bytes, b"assets/b.png", b"assets/A.png");
    assert_eq!(
        read(&renamed),
        Err(PackageError::Duplicate("assets/A.png".to_owned()))
    );
}

#[test]
fn a_ratio_bomb_is_refused_before_it_is_inflated() {
    // 10 MB of zeros deflates to about 10 KB: 1000:1.
    let zeros = vec![0; 10 * 1024 * 1024];
    let bytes = zip_of(&[
        ("notcho.json", MANIFEST, stored()),
        ("index.js", CODE, stored()),
        ("assets/a.png", &zeros, deflated()),
    ]);
    assert_eq!(
        read(&bytes),
        Err(PackageError::RatioTooHigh("assets/a.png".to_owned()))
    );
}

#[test]
fn an_encrypted_entry_is_refused() {
    let encrypted = stored().with_deprecated_encryption(b"password").unwrap();
    let bytes = zip_of(&[
        ("notcho.json", MANIFEST, stored()),
        ("index.js", CODE, stored()),
        ("assets/a.png", b"secret", encrypted),
    ]);
    assert_eq!(
        read(&bytes),
        Err(PackageError::Encrypted("assets/a.png".to_owned()))
    );
}

#[test]
fn a_truncated_or_garbage_archive_is_malformed() {
    let bytes = package_with(&[]);
    for broken in [
        &bytes[..bytes.len() - 10],
        &bytes[..bytes.len() / 2],
        b"",
        b"not a zip",
    ] {
        assert!(
            matches!(read(broken), Err(PackageError::Malformed(_))),
            "{} bytes",
            broken.len()
        );
    }
}

#[test]
fn corrupt_data_is_malformed() {
    // Flip a byte of index.js's data: its CRC no longer matches.
    let bytes = package_with(&[]);
    let corrupt = replace_all(&bytes, CODE, b"export default {}!");
    assert!(matches!(read(&corrupt), Err(PackageError::Malformed(_))));
}

#[test]
fn an_unsupported_compression_method_is_malformed() {
    // Mark every entry bzip2 (method 12), in its local header (offset 8) and its directory
    // header (offset 10).
    let mut bytes = package_with(&[]);
    for (signature, offset) in [(b"PK\x03\x04", 8), (b"PK\x01\x02", 10)] {
        let starts: Vec<_> = bytes
            .windows(4)
            .enumerate()
            .filter(|(_, w)| w == signature)
            .map(|(i, _)| i)
            .collect();
        for start in starts {
            bytes[start + offset..start + offset + 2].copy_from_slice(&12u16.to_le_bytes());
        }
    }
    assert!(matches!(read(&bytes), Err(PackageError::Malformed(_))));
}

#[test]
fn an_empty_archive_has_no_manifest() {
    let bytes = zip_of(&[]);
    assert_eq!(read(&bytes), Err(PackageError::Missing("notcho.json")));
}

/// `bytes` with every `from` replaced by `to`, which has the same length.
fn replace_all(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i + from.len() <= out.len() {
        if &out[i..i + from.len()] == from {
            out[i..i + from.len()].copy_from_slice(to);
            i += from.len();
        } else {
            i += 1;
        }
    }
    assert_ne!(out, bytes, "nothing replaced");
    out
}

// ---- reading the package file ------------------------------------------------------------------

/// A file that is `size` bytes long and counts how much was read from it.
struct CountingFile {
    left: u64,
    read: u64,
}

impl std::io::Read for CountingFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        buf[..n].fill(0);
        self.left -= n as u64;
        self.read += n as u64;
        Ok(n)
    }
}

#[test]
fn a_package_file_is_read_and_checked() {
    let bytes = package_with(&[("assets/icon.png", b"\x89PNG")]);
    let package = read_package_file(&mut Cursor::new(bytes)).unwrap();
    assert_eq!(package.code.as_bytes(), CODE);
    assert_eq!(package.assets.len(), 1);
}

#[test]
fn a_file_over_20_mb_is_refused_after_reading_one_byte_too_many() {
    let mut file = CountingFile {
        left: u64::MAX,
        read: 0,
    };
    assert_eq!(
        read_package_file(&mut file),
        Err(PackageError::CompressedTooLarge)
    );
    assert_eq!(file.read, 20 * 1024 * 1024 + 1);
}

#[test]
fn a_file_of_exactly_20_mb_is_read_to_the_end() {
    let mut file = CountingFile {
        left: 20 * 1024 * 1024,
        read: 0,
    };
    assert!(matches!(
        read_package_file(&mut file),
        Err(PackageError::Malformed(_))
    ));
    assert_eq!(file.read, 20 * 1024 * 1024);
}

#[test]
fn a_file_that_fails_to_read_is_malformed() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("device gone"))
        }
    }
    assert_eq!(
        read_package_file(&mut Broken),
        Err(PackageError::Malformed(
            "the file couldn't be read: device gone".into()
        ))
    );
}

// ---- the directory's size, bounded before it is parsed ------------------------------------------

const RECORD: &[u8] = b"PK\x01\x02";

#[test]
fn the_zip_reader_bounds_its_entries_by_the_record_signatures_in_it() {
    assert_eq!(ZipArchive::new(&package_with(&[])).most_entries(), Some(2));
    assert_eq!(ZipArchive::new(b"").most_entries(), Some(0));
    assert_eq!(MemoryArchive::default().most_entries(), None);
}

#[test]
fn more_than_500_directory_records_are_refused_before_any_is_parsed() {
    // Not even a zip: had its directory been parsed, this would read as malformed.
    assert_eq!(
        read(&RECORD.repeat(501)),
        Err(PackageError::TooManyEntries(501))
    );
    assert!(matches!(
        read(&RECORD.repeat(500)),
        Err(PackageError::Malformed(_))
    ));
}
