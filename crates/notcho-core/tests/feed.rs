//! Update feeds (ADR 0031's amendment, spec §13.6): the signed format, the trust rules it shares
//! with packages, picking the newest version this notcho runs, and checking a download.

use std::io::{Cursor, Write};
use std::time::{Duration, SystemTime};

use notcho_core::feed::{
    FEED_LIMIT, FeedError, FeedFile, Release, Source, check_download, newest, sign_feed,
};
use notcho_core::package::PackageError;
use notcho_core::signature::{
    DeveloperKey, PublicKey, SignatureError, canonical, hash, revoke, rotate,
};
use notcho_core::trust::{Pin, TrustError};
use notcho_protocol::manifest::Version;
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const FOCUS: &str = "com.example.focus";
/// When the test feeds expire, in seconds since 1970 (UTC).
const EXPIRES: u64 = 2_000_000_000;

/// A second before the test feeds expire.
fn now() -> SystemTime {
    at(EXPIRES - 1)
}

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

fn public(n: u8) -> PublicKey {
    key(n).public()
}

fn release(version: &str) -> Release {
    Release {
        version: version.to_owned(),
        notcho: "^1.0.0".to_owned(),
        url: format!("https://example.com/focus-{version}.notchoplugin"),
        sha256: format!("sha256:{}", "a".repeat(64)),
        size: 1000,
    }
}

fn feed(versions: &[Release], n: u8) -> FeedFile {
    sign_feed(FOCUS, versions, EXPIRES, &key(n))
}

fn read(file: &FeedFile) -> Result<Vec<Release>, FeedError> {
    FeedFile::parse(file.to_json().as_bytes())?.verify(FOCUS, &Pin::Key(public(1)), &[], now())
}

#[test]
fn a_signed_feed_reads_back_and_verifies_with_the_pinned_key() {
    let versions = vec![release("1.1.0"), release("1.2.0")];
    let file = feed(&versions, 1);
    assert_eq!(read(&file), Ok(versions));
    let json: Value = serde_json::from_str(&file.to_json()).unwrap();
    assert_eq!(json["v"], 1);
    assert_eq!(json["feed"]["developer"], public(1).to_string());
    assert_eq!(json["feed"]["expires"], EXPIRES, "inside the signed object");
    assert!(json.get("rotations").is_none(), "left out when empty");
}

#[test]
fn a_feed_over_the_limit_or_of_another_version_is_refused_unread() {
    let big = vec![b' '; FEED_LIMIT + 1];
    assert_eq!(FeedFile::parse(&big), Err(FeedError::TooLarge));
    let mut at_limit = feed(&[], 1).to_json();
    at_limit.push_str(&" ".repeat(FEED_LIMIT - at_limit.len()));
    assert!(
        FeedFile::parse(at_limit.as_bytes()).is_ok(),
        "exactly the limit"
    );
    assert_eq!(
        FeedFile::parse(br#"{"v":2,"anything":true}"#),
        Err(FeedError::Newer(2))
    );
    assert!(matches!(
        FeedFile::parse(br#"{"v":"one"}"#),
        Err(FeedError::Malformed(e)) if e.contains("not a version number")
    ));
    assert!(matches!(
        FeedFile::parse(b"not json"),
        Err(FeedError::Malformed(_))
    ));
    assert!(matches!(
        FeedFile::parse(br#"{"v":1}"#),
        Err(FeedError::Malformed(_))
    ));
}

#[test]
fn a_feed_body_that_doesn_t_read_is_refused() {
    let mut file = feed(&[], 1);
    file.feed = json!({ "plugin": FOCUS });
    assert!(matches!(read(&file), Err(FeedError::Malformed(e)) if e.starts_with("feed:")));
}

#[test]
fn a_feed_for_another_plugin_is_refused() {
    let file = sign_feed("com.example.other", &[], EXPIRES, &key(1));
    assert_eq!(
        read(&file),
        Err(FeedError::OtherPlugin("com.example.other".into()))
    );
}

#[test]
fn a_feed_changed_after_signing_is_refused() {
    let mut file = feed(&[release("1.1.0")], 1);
    file.feed["versions"][0]["url"] = json!("https://evil.example/focus.notchoplugin");
    assert_eq!(read(&file), Err(FeedError::BadSignature));
    let mut file = feed(&[], 1);
    file.signature = "not base64!".into();
    assert_eq!(read(&file), Err(FeedError::BadSignature));
}

#[test]
fn a_feed_whose_key_doesn_t_read_is_refused() {
    let mut file = feed(&[], 1);
    file.feed["developer"] = json!("ed25519:short");
    assert_eq!(
        read(&file),
        Err(FeedError::Signature(SignatureError::BadKey(
            "ed25519:short".into()
        )))
    );
}

#[test]
fn a_feed_by_another_key_is_refused_unless_a_rotation_reaches_it() {
    assert_eq!(
        read(&feed(&[], 2)),
        Err(FeedError::Untrusted(TrustError::KeyChanged {
            pinned: public(1),
            signer: public(2),
        }))
    );
    let mut rotated = feed(&[release("2.0.0")], 2);
    rotated.rotations = vec![rotate(&key(1), &public(2))];
    assert_eq!(read(&rotated), Ok(vec![release("2.0.0")]));
    rotated.rotations = vec![rotate(&key(3), &public(2))];
    assert_eq!(
        read(&rotated),
        Err(FeedError::Untrusted(TrustError::KeyChanged {
            pinned: public(1),
            signer: public(2),
        }))
    );
    rotated.rotations = vec![rotate(&key(1), &public(3))];
    assert_eq!(
        read(&rotated),
        Err(FeedError::Signature(SignatureError::BrokenRotation(0)))
    );
}

#[test]
fn a_feed_signed_by_a_revoked_key_is_refused() {
    let file = FeedFile::parse(feed(&[], 1).to_json().as_bytes()).unwrap();
    assert_eq!(
        file.verify(FOCUS, &Pin::Key(public(1)), &[public(1)], now()),
        Err(FeedError::Untrusted(TrustError::Revoked(public(1))))
    );
}

#[test]
fn a_plugin_installed_unsigned_trusts_the_feed_s_key() {
    let file = feed(&[release("1.1.0")], 2);
    assert_eq!(
        file.verify(FOCUS, &Pin::Unsigned, &[], now()),
        Ok(vec![release("1.1.0")])
    );
}

#[test]
fn revocations_ride_outside_the_signature() {
    let mut file = feed(&[], 1);
    file.revocations = vec![revoke(&key(9), &public(9))];
    let read_back = FeedFile::parse(file.to_json().as_bytes()).unwrap();
    assert_eq!(read_back.revocations, file.revocations);
    assert_eq!(
        read_back.verify(FOCUS, &Pin::Key(public(1)), &[], now()),
        Ok(vec![])
    );
}

#[test]
fn an_expired_feed_is_refused_so_an_old_copy_can_t_hold_a_plugin_back() {
    let file = feed(&[release("1.1.0")], 1);
    let verify = |when| file.verify(FOCUS, &Pin::Key(public(1)), &[], at(when));
    assert_eq!(verify(EXPIRES - 1), Ok(vec![release("1.1.0")]));
    assert_eq!(verify(EXPIRES), Err(FeedError::Expired(EXPIRES)));
    assert_eq!(verify(EXPIRES + 86_400), Err(FeedError::Expired(EXPIRES)));
    // A clock before 1970 reads as 1970.
    let before = SystemTime::UNIX_EPOCH - Duration::from_secs(1);
    assert!(
        file.verify(FOCUS, &Pin::Key(public(1)), &[], before)
            .is_ok()
    );
}

#[test]
fn a_feed_without_an_expiry_or_with_its_expiry_moved_is_refused() {
    let mut file = feed(&[], 1);
    file.feed["expires"] = json!(EXPIRES + 1);
    assert_eq!(read(&file), Err(FeedError::BadSignature));
    let key = key(1);
    let mut unexpiring = feed(&[], 1);
    unexpiring.feed.as_object_mut().unwrap().remove("expires");
    let signed = format!("notcho-feed-v1\n{}", canonical(&unexpiring.feed));
    unexpiring.signature = key.sign_raw(signed.as_bytes());
    assert!(
        matches!(read(&unexpiring), Err(FeedError::Malformed(ref e)) if e.contains("expires")),
        "{:?}",
        read(&unexpiring)
    );
}

/// Spoils one field of a release.
type Spoil = fn(&mut Release);

#[test]
fn every_version_must_read_or_the_feed_is_refused() {
    let cases: [(Spoil, &str); 11] = [
        (
            |r| r.version = "1.2".into(),
            "`1.2` is not a semver version",
        ),
        (
            |r| r.version = "v1.2.0".into(),
            "`v1.2.0` is not a semver version",
        ),
        (
            |r| r.notcho = "^1.0.0 or so".into(),
            "is not a semver range",
        ),
        (
            |r| r.url = "http://example.com/f".into(),
            "is not an https URL",
        ),
        (|r| r.url = "not a url".into(), "is not an https URL"),
        (
            |r| r.url = "https://192.168.1.2/f".into(),
            "is not an https URL with a host name",
        ),
        (
            |r| r.url = "https://[::1]/f".into(),
            "is not an https URL with a host name",
        ),
        (
            |r| r.sha256 = format!("sha256:{}", "A".repeat(64)),
            "is not a sha256: hash",
        ),
        (
            |r| r.sha256 = format!("sha1:{}", "a".repeat(64)),
            "is not a sha256: hash",
        ),
        (|r| r.size = 0, "0 bytes is not a package's size"),
        (|r| r.size = 20 * 1024 * 1024 + 1, "is not a package's size"),
    ];
    for (spoil, why) in cases {
        let mut bad = release("1.2.0");
        spoil(&mut bad);
        let file = feed(&[release("1.1.0"), bad], 1);
        assert!(
            matches!(read(&file), Err(FeedError::Malformed(ref e)) if e.starts_with("versions[1]: ") && e.contains(why)),
            "{why}: {:?}",
            read(&file)
        );
    }
    let mut short = release("1.2.0");
    short.sha256 = format!("sha256:{}", "a".repeat(63));
    assert!(read(&feed(&[short], 1)).is_err());
    let mut largest = release("1.2.0");
    largest.size = 20 * 1024 * 1024;
    assert!(read(&feed(&[largest], 1)).is_ok(), "20 MB is allowed");
}

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

#[test]
fn the_newest_version_above_the_installed_one_that_this_notcho_runs_wins() {
    let mut needs_two = release("1.4.0");
    needs_two.notcho = "^2.0.0".into();
    let releases = [
        release("1.1.0"),
        release("1.3.0"),
        release("1.2.0"),
        needs_two,
        release("1.5.0-beta.1"),
        release("0.9.0"),
    ];
    let picked = |installed: &str| {
        newest(&releases, &version(installed), "1.0.0").map(|r| r.version.clone())
    };
    assert_eq!(picked("1.0.0"), Some("1.3.0".into()));
    assert_eq!(picked("1.3.0"), None, "nothing newer runs here");
    assert_eq!(
        picked("1.3.0-beta.1"),
        Some("1.5.0-beta.1".into()),
        "a pre-release only over a pre-release"
    );
    assert_eq!(newest(&[], &version("1.0.0"), "1.0.0"), None);
    let unreadable = [Release {
        version: "nope".into(),
        ..release("1.1.0")
    }];
    assert_eq!(newest(&unreadable, &version("1.0.0"), "1.0.0"), None);
}

fn zip(id: &str, version: &str) -> Vec<u8> {
    let manifest = json!({ "id": id, "version": version }).to_string();
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("notcho.json", manifest.as_str()),
        ("index.js", "export default {}"),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn for_bytes(version: &str, bytes: &[u8]) -> Release {
    Release {
        sha256: hash(bytes),
        size: bytes.len() as u64,
        ..release(version)
    }
}

#[test]
fn a_download_must_be_the_size_hash_plugin_and_version_its_feed_gives() {
    let bytes = zip(FOCUS, "1.1.0");
    let release = for_bytes("1.1.0", &bytes);
    for from in [Source::Feed, Source::Store] {
        assert_eq!(check_download(&release, FOCUS, &bytes, from), Ok(()));

        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(
            check_download(&release, FOCUS, &longer, from),
            Err(FeedError::WrongSize {
                expected: bytes.len() as u64,
                got: longer.len() as u64,
                from
            })
        );
        let mut flipped = bytes.clone();
        flipped[0] ^= 1;
        assert_eq!(
            check_download(&release, FOCUS, &flipped, from),
            Err(FeedError::WrongHash(from))
        );
        assert_eq!(
            check_download(&release, "com.example.other", &bytes, from),
            Err(FeedError::OtherPackage {
                id: FOCUS.into(),
                version: "1.1.0".into(),
                from
            })
        );
        assert_eq!(
            check_download(&for_bytes("1.2.0", &bytes), FOCUS, &bytes, from),
            Err(FeedError::OtherPackage {
                id: FOCUS.into(),
                version: "1.1.0".into(),
                from
            })
        );
        let junk = b"not a zip".to_vec();
        assert!(matches!(
            check_download(&for_bytes("1.1.0", &junk), FOCUS, &junk, from),
            Err(FeedError::Package(_))
        ));
    }
}

#[test]
fn each_refusal_says_what_went_wrong() {
    let cases = [
        (FeedError::TooLarge, "the update feed is over 256 KB"),
        (
            FeedError::Malformed("x".into()),
            "the update feed is not valid: x",
        ),
        (
            FeedError::Newer(2),
            "the update feed is version 2: a newer notcho is needed to read it",
        ),
        (
            FeedError::OtherPlugin("com.example.other".into()),
            "the update feed is for plugin com.example.other",
        ),
        (
            FeedError::Signature(SignatureError::BrokenRotation(0)),
            "the update feed's signature doesn't verify: key rotation 1 doesn't verify",
        ),
        (
            FeedError::BadSignature,
            "the developer's signature doesn't match the update feed",
        ),
        (
            FeedError::Untrusted(TrustError::Revoked(public(1))),
            &format!(
                "the update feed isn't trusted: the key {} was revoked: nothing it signed can be installed",
                public(1).fingerprint()
            ),
        ),
        (
            FeedError::Expired(1_767_225_600),
            "the update feed expired at 1767225600 (seconds since 1970, UTC): it may be an old copy kept to hold the plugin back",
        ),
        (
            FeedError::WrongSize {
                expected: 10,
                got: 11,
                from: Source::Feed,
            },
            "the update is 11 bytes, but its feed says 10",
        ),
        (
            FeedError::WrongSize {
                expected: 10,
                got: 11,
                from: Source::Store,
            },
            "the download is 11 bytes, but the store says 10",
        ),
        (
            FeedError::WrongHash(Source::Feed),
            "the update's SHA-256 isn't the one its feed gives",
        ),
        (
            FeedError::WrongHash(Source::Store),
            "the download's SHA-256 isn't the one the store gives",
        ),
        (
            FeedError::Package(PackageError::Missing("index.js")),
            "the update isn't a valid package: ",
        ),
        (
            FeedError::OtherPackage {
                id: "a.b.c".into(),
                version: "2.0.0".into(),
                from: Source::Feed,
            },
            "the update is a.b.c 2.0.0, not the version its feed gives",
        ),
        (
            FeedError::OtherPackage {
                id: "a.b.c".into(),
                version: "2.0.0".into(),
                from: Source::Store,
            },
            "the download is a.b.c 2.0.0, not the version the store gives",
        ),
    ];
    for (error, text) in cases {
        let shown = error.to_string().replace(['\u{2068}', '\u{2069}'], "");
        assert!(shown.starts_with(text), "{shown} / {text}");
    }
}
