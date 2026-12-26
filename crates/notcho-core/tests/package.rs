//! The package rules (spec §12.1), checked on the in-memory `PackageArchive` fake: every rule
//! rejects the package before anything is read that the rule could have stopped.

use notcho_core::package::{
    ArchiveError, Entry, EntryKind, MemoryArchive, Package, PackageArchive, PackageError,
    read_package,
};
use notcho_protocol::manifest::WINDOWS_DEVICE_NAMES;

const MANIFEST: &[u8] = br#"{"id":"com.example.focus"}"#;
const CODE: &[u8] = b"export default {};";

const MB: u64 = 1024 * 1024;

/// The smallest valid package, plus `extra` files.
fn archive_with(extra: &[(&str, &[u8])]) -> MemoryArchive {
    let mut files = vec![("notcho.json", MANIFEST), ("index.js", CODE)];
    files.extend_from_slice(extra);
    MemoryArchive::new(files)
}

fn read(mut archive: MemoryArchive) -> Result<Package, PackageError> {
    read_package(&mut archive)
}

fn unsafe_path(name: &str) -> Result<Package, PackageError> {
    Err(PackageError::UnsafePath(name.to_owned()))
}

#[test]
fn a_valid_package_reads_whole() {
    let package = read(archive_with(&[
        ("index.js.map", b"{}"),
        ("assets/icon.png", b"\x89PNG"),
        ("assets/deep/photo.JPG", b"\xff\xd8"),
    ]))
    .unwrap();
    assert_eq!(package.manifest, std::str::from_utf8(MANIFEST).unwrap());
    assert_eq!(package.code, std::str::from_utf8(CODE).unwrap());
    assert_eq!(package.source_map.as_deref(), Some("{}"));
    let assets: Vec<_> = package
        .assets
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    assert_eq!(
        assets,
        [
            ("assets/deep/photo.JPG", &b"\xff\xd8"[..]),
            ("assets/icon.png", b"\x89PNG")
        ]
    );
    let minimal = read(archive_with(&[])).unwrap();
    assert_eq!(minimal.source_map, None);
    assert!(minimal.assets.is_empty());
}

#[test]
fn the_signature_file_name_is_reserved_and_ignored_until_signing_lands() {
    // ADR 0031: a 1.0 reader accepts a signed package and installs it as unsigned.
    let package = read(archive_with(&[("notcho.sig", br#"{"v":1}"#)])).unwrap();
    assert_eq!(package, read(archive_with(&[])).unwrap());
    let mut archive = archive_with(&[]);
    archive.push(Entry::directory("notcho.sig/"), b"");
    assert_eq!(
        read(archive),
        Err(PackageError::UnexpectedFile("notcho.sig/".to_owned()))
    );
    for name in ["assets/notcho.sig", "notcho.SIG", "notcho.sig.json"] {
        assert!(read(archive_with(&[(name, b"x")])).is_err(), "{name}");
    }
}

#[test]
fn directories_under_assets_are_allowed_and_nothing_else() {
    let mut archive = archive_with(&[]);
    archive.push(Entry::directory("assets/"), b"");
    archive.push(Entry::directory("assets/deep/"), b"");
    assert!(read(archive).is_ok());
    let mut archive = archive_with(&[]);
    archive.push(Entry::directory("src/"), b"");
    assert_eq!(
        read(archive),
        Err(PackageError::UnexpectedFile("src/".to_owned()))
    );
}

#[test]
fn message_catalogs_under_locales_are_read_with_the_package_files() {
    let package = read(archive_with(&[
        ("locales/en.json", br#"{"greeting":"Hello, {name}"}"#),
        ("locales/pt-BR.json", b"{}"),
    ]))
    .unwrap();
    let paths: Vec<_> = package.assets.keys().map(String::as_str).collect();
    assert_eq!(paths, ["locales/en.json", "locales/pt-BR.json"]);
    let mut archive = archive_with(&[("locales/fr.json", b"{}")]);
    archive.push(Entry::directory("locales/"), b"");
    assert!(read(archive).is_ok());
}

#[test]
fn a_catalog_must_be_named_by_a_language_and_hold_an_object_of_strings() {
    for name in [
        "locales/en.txt",
        "locales/deep/en.json",
        "locales/not a tag.json",
        "locales/.json",
        "locale/en.json",
    ] {
        assert_eq!(
            read(archive_with(&[(name, b"{}")])),
            Err(PackageError::UnexpectedFile(name.to_owned())),
            "{name}"
        );
    }
    // Dev loads ask before the package rules see the path.
    assert_eq!(notcho_core::package::locale_of("locales/con.json"), None);
    assert_eq!(
        notcho_core::package::locale_of("locales/pt-BR.json"),
        Some("pt-BR")
    );
    let mut archive = archive_with(&[]);
    archive.push(Entry::directory("locales/deep/"), b"");
    assert_eq!(
        read(archive),
        Err(PackageError::UnexpectedFile("locales/deep/".to_owned()))
    );
    for catalog in [&b"{"[..], b"[]", br#"{"a":1}"#, b"\xff"] {
        let refused = read(archive_with(&[("locales/en.json", catalog)]));
        assert!(
            matches!(&refused, Err(PackageError::Malformed(why)) if why.starts_with("locales/en.json")),
            "{refused:?}"
        );
    }
}

#[test]
fn every_path_that_escapes_or_is_not_portable_is_refused() {
    for name in [
        "../index.js",
        "assets/../../evil.png",
        "assets/./a.png",
        "assets//a.png",
        "/index.js",
        "\\index.js",
        "C:\\evil.png",
        "C:/evil.png",
        "assets\\a.png",
        "assets/a.png:stream",
        "assets/a\u{0}.png",
        "assets/a\n.png",
        "",
    ] {
        assert_eq!(
            read(archive_with(&[(name, b"x")])),
            unsafe_path(name),
            "{name:?}"
        );
    }
}

#[test]
fn windows_reserved_names_are_refused_in_any_case_and_with_any_extension() {
    for name in [
        "assets/con.png",
        "assets/CON.png",
        "assets/Aux.png",
        "assets/nul.tar.png",
        "assets/prn/a.png",
        "assets/com1.png",
        "assets/LPT9.png",
        "assets/com\u{b9}.png",
        "assets/lpt\u{b3}.png",
        "assets/conin$.png",
        "assets/CONOUT$.png",
        "assets/con .png",
        "assets/a.png.",
        "assets/a.png ",
        "assets/dir./a.png",
    ] {
        assert_eq!(
            read(archive_with(&[(name, b"x")])),
            unsafe_path(name),
            "{name:?}"
        );
    }
    let mut archive = archive_with(&[]);
    archive.push(Entry::directory("assets/aux/"), b"");
    assert_eq!(read(archive), unsafe_path("assets/aux/"));
}

#[test]
fn every_device_name_the_manifest_refuses_is_refused_in_a_path() {
    // One list for the plugin id and the package paths (spec §12.1, §12.2).
    for device in WINDOWS_DEVICE_NAMES {
        let upper = device.to_uppercase();
        for name in [
            format!("assets/{device}.png"),
            format!("assets/{upper}.png"),
            format!("assets/{device}/a.png"),
        ] {
            assert_eq!(
                read(archive_with(&[(&name, b"x")])),
                unsafe_path(&name),
                "{name:?}"
            );
        }
    }
}

#[test]
fn names_that_only_start_like_a_reserved_one_are_fine() {
    for name in [
        "assets/console.png",
        "assets/con-icon.png",
        "assets/com0.png",
        "assets/com10.png",
        "assets/lpt.png",
        "assets/nully.png",
        "assets/my con.png",
        "assets/icon.con.png",
    ] {
        assert!(read(archive_with(&[(name, b"x")])).is_ok(), "{name:?}");
    }
}

#[test]
fn a_symlink_is_refused() {
    let mut archive = archive_with(&[]);
    archive.push(
        Entry {
            kind: EntryKind::Symlink,
            ..Entry::file("assets/link.png", 3)
        },
        b"../",
    );
    assert_eq!(
        read(archive),
        Err(PackageError::Symlink("assets/link.png".to_owned()))
    );
}

#[test]
fn a_nested_archive_is_refused_whatever_its_name() {
    for magic in [
        &b"PK\x03\x04rest"[..],
        b"PK\x05\x06",
        b"\x1f\x8b\x08",
        b"7z\xbc\xaf\x27\x1c",
        b"Rar!\x1a\x07",
        b"\xfd7zXZ\x00",
        b"BZh91AY&SY",
        b"\x28\xb5\x2f\xfd",
    ] {
        assert_eq!(
            read(archive_with(&[("assets/a.png", magic)])),
            Err(PackageError::NestedArchive("assets/a.png".to_owned())),
            "{magic:?}"
        );
    }
    let mut tar = vec![b'a'; 512];
    tar[257..263].copy_from_slice(b"ustar\0");
    assert_eq!(
        read(archive_with(&[("assets/a.gif", &tar)])),
        Err(PackageError::NestedArchive("assets/a.gif".to_owned()))
    );
    // Text that only starts like a signature is fine.
    assert!(
        read(archive_with(&[
            ("assets/a.png", b"PK"),
            ("index.js.map", b"BZh")
        ]))
        .is_ok()
    );
}

#[test]
fn duplicate_names_are_refused_also_after_case_folding_and_nfc() {
    for (first, second) in [
        ("assets/a.png", "assets/a.png"),
        ("assets/A.png", "assets/a.png"),
        ("assets/\u{e9}.png", "assets/e\u{301}.png"),
        ("assets/\u{c9}.png", "assets/e\u{301}.png"),
    ] {
        assert_eq!(
            read(archive_with(&[(first, b"1"), (second, b"2")])),
            Err(PackageError::Duplicate(second.to_owned())),
            "{first} {second}"
        );
    }
    let mut archive = archive_with(&[]);
    archive.push(Entry::directory("assets/x/"), b"");
    archive.push(Entry::directory("assets/X/"), b"");
    assert_eq!(
        read(archive),
        Err(PackageError::Duplicate("assets/X/".to_owned()))
    );
}

#[test]
fn five_hundred_entries_are_allowed_and_501_are_not() {
    let names: Vec<String> = (0..498).map(|i| format!("assets/{i}.png")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    assert!(read(archive_with(&files)).is_ok());
    let mut archive = archive_with(&files);
    archive.push(Entry::file("assets/last.png", 1), b"x");
    assert_eq!(read(archive), Err(PackageError::TooManyEntries(501)));
}

#[test]
fn fifty_mb_uncompressed_is_allowed_and_one_byte_more_is_not() {
    let room = 50 * MB - (MANIFEST.len() + CODE.len()) as u64;
    let mut archive = archive_with(&[]);
    archive.push(
        Entry {
            compressed_size: room,
            ..Entry::file("assets/big.png", room)
        },
        &vec![0; room as usize],
    );
    assert!(read(archive).is_ok());
    let mut archive = archive_with(&[]);
    // Declared sizes are checked before anything is read, so this needs no 50 MB of data.
    archive.push(
        Entry {
            compressed_size: room + 1,
            ..Entry::file("assets/big.png", room + 1)
        },
        b"",
    );
    assert_eq!(read(archive), Err(PackageError::UncompressedTooLarge));
    let mut archive = archive_with(&[]);
    archive.push(
        Entry {
            compressed_size: u64::MAX,
            ..Entry::file("assets/a.png", u64::MAX)
        },
        b"",
    );
    archive.push(
        Entry {
            compressed_size: u64::MAX,
            ..Entry::file("assets/b.png", u64::MAX)
        },
        b"",
    );
    assert_eq!(
        read(archive),
        Err(PackageError::UncompressedTooLarge),
        "no overflow"
    );
}

#[test]
fn twenty_mb_compressed_is_allowed_and_one_byte_more_is_not() {
    let mut archive = archive_with(&[]);
    archive.size = 20 * MB;
    assert!(read(archive).is_ok());
    let mut archive = archive_with(&[]);
    archive.size = 20 * MB + 1;
    assert_eq!(read(archive), Err(PackageError::CompressedTooLarge));
}

#[test]
fn a_ratio_over_100_to_1_is_a_bomb() {
    let at_limit = Entry {
        compressed_size: 10,
        ..Entry::file("assets/a.png", 1000)
    };
    let mut archive = archive_with(&[]);
    archive.push(at_limit.clone(), &[0; 1000]);
    assert!(read(archive).is_ok());
    for bomb in [
        Entry {
            compressed_size: 10,
            ..Entry::file("assets/a.png", 1001)
        },
        Entry {
            compressed_size: 0,
            ..Entry::file("assets/a.png", 1)
        },
    ] {
        let mut archive = archive_with(&[]);
        archive.push(bomb, b"");
        assert_eq!(
            read(archive),
            Err(PackageError::RatioTooHigh("assets/a.png".to_owned()))
        );
    }
    // An empty file stored in no bytes is fine.
    let mut archive = archive_with(&[]);
    archive.push(
        Entry {
            compressed_size: 0,
            ..Entry::file("assets/a.png", 0)
        },
        b"",
    );
    assert!(read(archive).is_ok());
}

#[test]
fn an_entry_whose_data_differs_from_its_declared_size_is_malformed() {
    for data in [&b"four"[..], b"two", b"three"] {
        let mut archive = archive_with(&[]);
        archive.push(Entry::file("assets/a.png", 3), data);
        let outcome = read(archive);
        if data.len() == 3 {
            assert!(outcome.is_ok());
        } else {
            assert_eq!(
                outcome,
                Err(PackageError::Malformed(
                    "assets/a.png is not the size its header says".to_owned()
                ))
            );
        }
    }
}

#[test]
fn an_encrypted_entry_is_refused() {
    let mut archive = archive_with(&[]);
    archive.push(
        Entry {
            encrypted: true,
            ..Entry::file("assets/a.png", 1)
        },
        b"x",
    );
    assert_eq!(
        read(archive),
        Err(PackageError::Encrypted("assets/a.png".to_owned()))
    );
}

#[test]
fn an_empty_archive_has_no_manifest() {
    assert_eq!(
        read(MemoryArchive::new([])),
        Err(PackageError::Missing("notcho.json"))
    );
}

#[test]
fn the_manifest_and_the_code_are_required() {
    assert_eq!(
        read(MemoryArchive::new([("index.js", CODE)])),
        Err(PackageError::Missing("notcho.json"))
    );
    assert_eq!(
        read(MemoryArchive::new([("notcho.json", MANIFEST)])),
        Err(PackageError::Missing("index.js"))
    );
    // A directory by that name is no file.
    let mut archive = MemoryArchive::new([("notcho.json", MANIFEST)]);
    archive.push(Entry::directory("index.js/"), b"");
    assert_eq!(
        read(archive),
        Err(PackageError::UnexpectedFile("index.js/".to_owned()))
    );
}

#[test]
fn an_extra_file_is_refused() {
    for name in [
        "README.md",
        "Index.js",
        "notcho.json.bak",
        "assets/notes.txt",
        "assets/icon.svg",
        "assets/png",
        "assets",
        "src/index.js",
    ] {
        assert_eq!(
            read(archive_with(&[(name, b"x")])),
            Err(PackageError::UnexpectedFile(name.to_owned())),
            "{name}"
        );
    }
}

#[test]
fn text_files_must_be_utf8() {
    for name in ["notcho.json", "index.js", "index.js.map"] {
        let mut files = vec![("notcho.json", MANIFEST), ("index.js", CODE)];
        files.retain(|(file, _)| *file != name);
        files.push((name, b"\xff\xfe"));
        assert_eq!(
            read(MemoryArchive::new(files)),
            Err(PackageError::NotUtf8(name.to_owned())),
            "{name}"
        );
    }
}

#[test]
fn archive_failures_are_malformed_packages() {
    struct Broken {
        list: bool,
    }
    impl PackageArchive for Broken {
        fn size(&self) -> u64 {
            1
        }
        fn entries(&mut self) -> Result<Vec<Entry>, ArchiveError> {
            if self.list {
                Ok(vec![
                    Entry::file("notcho.json", 1),
                    Entry::file("index.js", 1),
                ])
            } else {
                Err(ArchiveError("truncated".to_owned()))
            }
        }
        fn read(&mut self, _: usize, _: u64) -> Result<Vec<u8>, ArchiveError> {
            Err(ArchiveError("bad data".to_owned()))
        }
    }
    let malformed = |reason: &str| Err(PackageError::Malformed(reason.to_owned()));
    assert_eq!(
        read_package(&mut Broken { list: false }),
        malformed("truncated")
    );
    assert_eq!(
        read_package(&mut Broken { list: true }),
        malformed("bad data")
    );
}

#[test]
fn every_error_says_what_is_wrong() {
    let name = || "assets/a.png".to_owned();
    for (error, message) in [
        (
            PackageError::Malformed("bad".to_owned()),
            "not a valid package: bad",
        ),
        (
            PackageError::CompressedTooLarge,
            "the package is over 20 MB",
        ),
        (
            PackageError::UncompressedTooLarge,
            "the package unpacks to over 50 MB",
        ),
        (
            PackageError::TooManyEntries(501),
            "the package has 501 entries, at most 500 are allowed",
        ),
        (
            PackageError::RatioTooHigh(name()),
            "assets/a.png compresses more than 100:1",
        ),
        (PackageError::Encrypted(name()), "assets/a.png is encrypted"),
        (PackageError::Symlink(name()), "assets/a.png is a symlink"),
        (
            PackageError::UnsafePath(name()),
            "\"assets/a.png\" is not a safe relative path",
        ),
        (
            PackageError::NestedArchive(name()),
            "assets/a.png is an archive",
        ),
        (
            PackageError::Duplicate(name()),
            "assets/a.png is in the package twice",
        ),
        (
            PackageError::UnexpectedFile(name()),
            "assets/a.png is not allowed: a package holds notcho.json, index.js, index.js.map and \
             assets/ images (PNG, JPEG, GIF, WebP)",
        ),
        (
            PackageError::Missing("index.js"),
            "the package has no index.js",
        ),
        (
            PackageError::NotUtf8(name()),
            "assets/a.png is not UTF-8 text",
        ),
    ] {
        assert_eq!(error.to_string(), message);
    }
    assert_eq!(ArchiveError("why".to_owned()).to_string(), "why");
}

/// The asset-name corpus, shared with `notcho pack`: see its `$comment`.
const ASSET_NAMES: &str =
    include_str!("../../notcho-protocol/tests/fixtures/asset-name-corpus.json");

#[test]
fn asset_names_follow_the_corpus_shared_with_the_cli() {
    let corpus: serde_json::Value = serde_json::from_str(ASSET_NAMES).expect("valid JSON");
    let names = |list: &str| -> Vec<String> {
        corpus[list]
            .as_array()
            .expect("a list")
            .iter()
            .map(|name| format!("assets/{}", name.as_str().expect("a name")))
            .collect()
    };
    for name in names("refuse") {
        assert_eq!(
            read(archive_with(&[(&name, b"x")])),
            unsafe_path(&name),
            "{name:?}"
        );
    }
    for name in names("accept") {
        let package = read(archive_with(&[(&name, b"x")]));
        assert!(
            package.is_ok_and(|p| p.assets.contains_key(&name)),
            "{name:?}"
        );
    }
}
