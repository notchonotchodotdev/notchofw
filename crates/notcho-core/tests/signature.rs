//! Package signatures (ADR 0031, spec §13.6): what `notcho pack` signs and what the core checks,
//! on the in-memory archive fake. The fixtures are a good package, a tampered file, an extra file,
//! a missing file, the wrong key and a signature over a form that isn't canonical.

use notcho_core::package::{
    Entry, MemoryArchive, Package, PackageError, read_package_and_signature,
};
use notcho_core::signature::{
    Countersignature, DeveloperKey, PublicKey, SIGNATURE_LIMIT, SignatureError, SignatureFile,
    Verified, canonical, countersign, revoke, rotate, sign, sign_account_link, verify,
};
use serde_json::json;

const MANIFEST: &str = r#"{"id":"com.example.focus","version":"1.2.0"}"#;
const CODE: &[u8] = b"export default {};";
const ICON: &[u8] = b"\x89PNG";

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

/// The files of a package, then `notcho.sig` holding `signature` if there is one.
fn read(files: &[(&str, &[u8])], signature: Option<&str>) -> (Package, Option<Vec<u8>>) {
    let mut archive = MemoryArchive::new(files.iter().copied());
    if let Some(signature) = signature {
        archive.push(
            Entry::file("notcho.sig", signature.len() as u64),
            signature.as_bytes(),
        );
    }
    read_package_and_signature(&mut archive).unwrap()
}

fn files() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("notcho.json", MANIFEST.as_bytes()),
        ("index.js", CODE),
        ("assets/icon.png", ICON),
    ]
}

/// The package of `files()` signed by `key(1)`.
fn signed() -> SignatureFile {
    let (package, _) = read(&files(), None);
    sign(&package, "com.example.focus", "1.2.0", &key(1))
}

/// Verifies `signature` against the package of `files`.
fn check(files: &[(&str, &[u8])], signature: &str) -> Result<Verified, SignatureError> {
    let (package, sig) = read(files, Some(signature));
    verify(&package, &sig.unwrap(), &[])
}

#[test]
fn a_package_without_notcho_sig_reads_without_a_signature() {
    let (package, signature) = read(&files(), None);
    assert_eq!(package.code.as_bytes(), CODE);
    assert_eq!(signature, None);
}

#[test]
fn a_good_package_verifies_with_its_developer_key() {
    let verified = check(&files(), &signed().to_json()).unwrap();
    assert_eq!(verified.developer, key(1).public());
    assert_eq!(verified.chain, [key(1).public()]);
    assert_eq!(verified.marketplace, None);
    assert_eq!(verified.unknown_countersigner, None);
}

#[test]
fn the_statement_lists_every_file_but_the_signature_by_its_sha256() {
    let file = signed();
    assert_eq!(file.v, 1);
    assert_eq!(
        file.statement,
        json!({
            "plugin": "com.example.focus",
            "version": "1.2.0",
            "developer": key(1).public().to_string(),
            "files": {
                "assets/icon.png": "sha256:0f4636c78f65d3639ece5a064b5ae753e3408614a14fb18ab4d7540d2c248543",
                "index.js": "sha256:9f085b1079ab38f776bbb3930dfd067a838ca3e0483aff8625f88837e8ed964c",
                "notcho.json": "sha256:cfe0b46d3388f2ffc4d4705ded718ef7fe0c23d6c8046635a289623eeac6ee3a",
            },
        })
    );
    assert!(file.rotations.is_empty());
    assert_eq!(file.countersignature, None);
}

#[test]
fn the_source_map_is_signed_too() {
    let mut with_map = files();
    with_map.push(("index.js.map", b"{}"));
    let (package, _) = read(&with_map, None);
    let file = sign(&package, "com.example.focus", "1.2.0", &key(1));
    assert!(file.statement["files"]["index.js.map"].is_string());
    check(&with_map, &file.to_json()).unwrap();
}

#[test]
fn signing_is_deterministic_and_round_trips_through_json() {
    let json = signed().to_json();
    assert_eq!(json, signed().to_json());
    assert_eq!(SignatureFile::parse(json.as_bytes()).unwrap(), signed());
}

#[test]
fn a_tampered_file_is_refused_by_name() {
    let mut tampered = files();
    tampered[1] = ("index.js", b"export default {evil: 1};");
    assert_eq!(
        check(&tampered, &signed().to_json()),
        Err(SignatureError::Tampered("index.js".to_owned()))
    );
}

#[test]
fn an_extra_file_is_refused_by_name() {
    let mut extra = files();
    extra.push(("assets/extra.png", ICON));
    assert_eq!(
        check(&extra, &signed().to_json()),
        Err(SignatureError::Unlisted("assets/extra.png".to_owned()))
    );
}

#[test]
fn a_missing_file_is_refused_by_name() {
    let mut missing = files();
    missing.remove(2);
    assert_eq!(
        check(&missing, &signed().to_json()),
        Err(SignatureError::Missing("assets/icon.png".to_owned()))
    );
}

#[test]
fn a_statement_listing_notcho_sig_itself_is_refused() {
    let mut file = signed();
    file.statement["files"]["notcho.sig"] = json!("sha256:00");
    assert_eq!(
        check(&files(), &file.to_json()),
        Err(SignatureError::Missing("notcho.sig".to_owned()))
    );
}

#[test]
fn a_signature_by_another_key_is_refused() {
    // Signed by key 2, but naming key 1 as the developer.
    let (package, _) = read(&files(), None);
    let mut file = sign(&package, "com.example.focus", "1.2.0", &key(2));
    file.statement["developer"] = json!(key(1).public().to_string());
    assert_eq!(
        check(&files(), &file.to_json()),
        Err(SignatureError::BadSignature)
    );
}

#[test]
fn a_changed_statement_breaks_the_signature() {
    let mut file = signed();
    file.statement["extra"] = json!("signed fields can't be added");
    assert_eq!(
        check(&files(), &file.to_json()),
        Err(SignatureError::BadSignature)
    );
}

#[test]
fn a_signature_over_a_form_that_isnt_canonical_is_refused() {
    let file = signed();
    let pretty = serde_json::to_string_pretty(&file.statement).unwrap();
    let mut bad = file.clone();
    bad.signature = key(1).sign_raw(format!("notcho-package-v1\n{pretty}").as_bytes());
    assert_eq!(
        check(&files(), &bad.to_json()),
        Err(SignatureError::BadSignature)
    );
    // Without the prefix, a signature made for another purpose doesn't pass either.
    let mut unprefixed = file.clone();
    unprefixed.signature = key(1).sign_raw(canonical(&file.statement).as_bytes());
    assert_eq!(
        check(&files(), &unprefixed.to_json()),
        Err(SignatureError::BadSignature)
    );
}

#[test]
fn the_file_layout_of_notcho_sig_doesnt_matter() {
    let pretty = serde_json::to_string_pretty(&signed()).unwrap();
    check(&files(), &pretty).unwrap();
}

#[test]
fn the_plugin_and_version_signed_must_be_the_manifests() {
    let (package, _) = read(&files(), None);
    let other = sign(&package, "com.example.other", "1.2.0", &key(1));
    assert_eq!(
        check(&files(), &other.to_json()),
        Err(SignatureError::OtherPlugin {
            signed: "com.example.other".to_owned(),
            manifest: "com.example.focus".to_owned()
        })
    );
    let older = sign(&package, "com.example.focus", "1.1.0", &key(1));
    assert_eq!(
        check(&files(), &older.to_json()),
        Err(SignatureError::OtherVersion {
            signed: "1.1.0".to_owned(),
            manifest: "1.2.0".to_owned()
        })
    );
    // A manifest without an id or a version matches no statement.
    let mut unreadable = files();
    unreadable[0] = ("notcho.json", b"[]");
    let (package, _) = read(&unreadable, None);
    let file = sign(&package, "com.example.focus", "1.2.0", &key(1));
    assert_eq!(
        check(&unreadable, &file.to_json()),
        Err(SignatureError::OtherPlugin {
            signed: "com.example.focus".to_owned(),
            manifest: String::new()
        })
    );
}

#[test]
fn notcho_sig_must_parse_and_be_version_1() {
    for json in [
        "not json",
        r#"{"v":1}"#,
        "[]",
        r#"{"v":"1"}"#,
        r#"{"v":-1}"#,
    ] {
        let got = check(&files(), json);
        assert!(
            matches!(got, Err(SignatureError::Malformed(_))),
            "{json}: {got:?}"
        );
    }
    let mut newer = serde_json::to_value(signed()).unwrap();
    newer["v"] = json!(2);
    assert_eq!(
        check(&files(), &newer.to_string()),
        Err(SignatureError::Newer(2))
    );
}

#[test]
fn a_statement_of_the_wrong_shape_is_malformed() {
    for statement in [
        json!("text"),
        json!({"plugin": "com.example.focus"}),
        json!({"plugin": 1, "version": "1.2.0", "developer": "x", "files": {}}),
        json!({"plugin": "a", "version": "1", "developer": "x", "files": {"a": 1}}),
    ] {
        let mut file = signed();
        file.statement = statement;
        let got = check(&files(), &file.to_json());
        assert!(matches!(got, Err(SignatureError::Malformed(_))), "{got:?}");
    }
}

#[test]
fn notcho_sig_is_at_most_64_kb() {
    assert_eq!(SIGNATURE_LIMIT, 65_536);
    assert!(matches!(
        SignatureFile::parse(&[b' '; 65_536]),
        Err(SignatureError::Malformed(_))
    ));
    assert_eq!(
        SignatureFile::parse(&[b' '; 65_537]),
        Err(SignatureError::TooLarge)
    );
    let mut file = serde_json::to_value(signed()).unwrap();
    file["padding"] = json!("x".repeat(SIGNATURE_LIMIT));
    assert_eq!(
        check(&files(), &file.to_string()),
        Err(SignatureError::TooLarge)
    );
}

#[test]
fn unreadable_keys_and_signatures_are_refused() {
    for developer in [
        "rsa:AAAA",
        "ed25519:!!!",
        "ed25519:AAAA",
        // A point not on the curve.
        "ed25519:AgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        let mut file = signed();
        file.statement["developer"] = json!(developer);
        assert_eq!(
            check(&files(), &file.to_json()),
            Err(SignatureError::BadKey(developer.to_owned())),
            "{developer}"
        );
    }
    for signature in ["!!!", "AAAA"] {
        let mut file = signed();
        file.signature = signature.to_owned();
        assert_eq!(
            check(&files(), &file.to_json()),
            Err(SignatureError::BadSignature),
            "{signature}"
        );
    }
}

#[test]
fn a_key_reads_and_prints_as_ed25519_base64url_with_a_fingerprint() {
    let public = key(1).public();
    let text = public.to_string();
    assert_eq!(text, "ed25519:iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w");
    assert_eq!(text.parse::<PublicKey>(), Ok(public));
    assert_eq!(public.fingerprint(), "3475 0f98 bd59 fcfc");
    assert_eq!(key(7).seed(), [7; 32]);
}

#[test]
fn a_rotation_chain_ends_at_the_developer() {
    let (package, _) = read(&files(), None);
    let mut file = sign(&package, "com.example.focus", "1.2.0", &key(3));
    file.rotations = vec![
        rotate(&key(1), &key(2).public()),
        rotate(&key(2), &key(3).public()),
    ];
    let verified = check(&files(), &file.to_json()).unwrap();
    assert_eq!(verified.developer, key(3).public());
    assert_eq!(
        verified.chain,
        [key(1).public(), key(2).public(), key(3).public()]
    );
}

#[test]
fn a_broken_rotation_chain_is_refused() {
    let (package, _) = read(&files(), None);
    let base = sign(&package, "com.example.focus", "1.2.0", &key(3));
    let broken = |rotations| {
        let mut file = base.clone();
        file.rotations = rotations;
        check(&files(), &file.to_json())
    };
    // The last link doesn't reach the developer.
    assert_eq!(
        broken(vec![rotate(&key(1), &key(2).public())]),
        Err(SignatureError::BrokenRotation(0))
    );
    // A gap between links.
    assert_eq!(
        broken(vec![
            rotate(&key(1), &key(2).public()),
            rotate(&key(4), &key(3).public()),
        ]),
        Err(SignatureError::BrokenRotation(1))
    );
    // A link not signed by its `from` key.
    let mut forged = rotate(&key(2), &key(3).public());
    forged.from = key(1).public().to_string();
    assert_eq!(broken(vec![forged]), Err(SignatureError::BrokenRotation(0)));
    // Unreadable keys in a link.
    let mut unreadable = rotate(&key(2), &key(3).public());
    unreadable.from = "ed25519:x".to_owned();
    assert_eq!(
        broken(vec![unreadable]),
        Err(SignatureError::BadKey("ed25519:x".to_owned()))
    );
    // A rotation signature replayed as a package signature fails.
    let mut replayed = base.clone();
    replayed.signature = rotate(&key(3), &key(3).public()).signature;
    assert_eq!(
        check(&files(), &replayed.to_json()),
        Err(SignatureError::BadSignature)
    );
}

#[test]
fn a_known_marketplace_countersignature_must_verify_and_is_named() {
    let market = key(9);
    let markets = [("notcho marketplace".to_owned(), market.public())];
    let (package, sig) = {
        let mut file = signed();
        file.countersignature = Some(countersign(&file, &market));
        read(&files(), Some(&file.to_json()))
    };
    let verified = verify(&package, &sig.unwrap(), &markets).unwrap();
    assert_eq!(verified.marketplace.as_deref(), Some("notcho marketplace"));

    // The developer's signature replayed as the marketplace's fails.
    let mut forged = signed();
    forged.countersignature = Some(Countersignature {
        key: market.public().to_string(),
        signature: forged.signature.clone(),
    });
    let (package, sig) = read(&files(), Some(&forged.to_json()));
    assert_eq!(
        verify(&package, &sig.unwrap(), &markets),
        Err(SignatureError::BadCountersignature(
            "notcho marketplace".to_owned()
        ))
    );
}

#[test]
fn an_unknown_countersignature_is_ignored_and_reported() {
    let mut file = signed();
    file.countersignature = Some(Countersignature {
        key: key(8).public().to_string(),
        signature: "not checked".to_owned(),
    });
    let verified = check(&files(), &file.to_json()).unwrap();
    assert_eq!(verified.marketplace, None);
    assert_eq!(
        verified.unknown_countersigner,
        Some(key(8).public().to_string())
    );
}

#[test]
fn a_revocation_signs_its_own_prefix() {
    let revocation = revoke(&key(1), &key(1).public());
    assert_eq!(revocation.revoked, key(1).public().to_string());
    assert!(revocation.verify_by(&key(1).public()));
    assert!(!revocation.verify_by(&key(2).public()));
    // A rotation's signature can't pass as a revocation.
    let mut replayed = revocation.clone();
    replayed.signature = rotate(&key(1), &key(1).public()).signature;
    assert!(!replayed.verify_by(&key(1).public()));
}

#[test]
fn canonical_json_sorts_keys_by_utf16_and_drops_whitespace() {
    let value = json!({
        "b": [1, true, null, "é\u{1}\n\"\\/"],
        "a": {"z": "", "\u{e000}": 1, "\u{1f600}": 2},
    });
    assert_eq!(
        canonical(&value),
        "{\"a\":{\"z\":\"\",\"\u{1f600}\":2,\"\u{e000}\":1},\"b\":[1,true,null,\"é\\u0001\\n\\\"\\\\/\"]}"
    );
}

#[test]
fn errors_say_which_check_failed() {
    let cases = [
        (SignatureError::TooLarge, "notcho.sig is over 64 KB"),
        (
            SignatureError::Malformed("bad".to_owned()),
            "notcho.sig is not a valid signature: bad",
        ),
        (
            SignatureError::Newer(2),
            "notcho.sig is version 2: a newer notcho is needed to check it",
        ),
        (
            SignatureError::Missing("a.png".to_owned()),
            "the signature lists a.png, which the package doesn't hold",
        ),
        (
            SignatureError::Unlisted("a.png".to_owned()),
            "a.png is in the package but not in its signature",
        ),
        (
            SignatureError::Tampered("index.js".to_owned()),
            "index.js changed after the package was signed",
        ),
        (
            SignatureError::OtherPlugin {
                signed: "a".to_owned(),
                manifest: "b".to_owned(),
            },
            "the signature is for plugin a, but the manifest's id is b",
        ),
        (
            SignatureError::OtherVersion {
                signed: "1".to_owned(),
                manifest: "2".to_owned(),
            },
            "the signature is for version 1, but the manifest's version is 2",
        ),
        (
            SignatureError::BadKey("k".to_owned()),
            "k is not an Ed25519 public key",
        ),
        (
            SignatureError::BadSignature,
            "the developer's signature doesn't match the package",
        ),
        (
            SignatureError::BrokenRotation(1),
            "key rotation 2 doesn't verify",
        ),
        (
            SignatureError::BadCountersignature("m".to_owned()),
            "m's countersignature doesn't verify",
        ),
    ];
    for (error, text) in cases {
        assert_eq!(error.to_string(), text);
        assert_eq!(
            PackageError::from(error.clone()).to_string(),
            format!("not a validly signed package: {text}")
        );
    }
}

#[test]
fn an_account_link_signs_the_prefix_and_the_canonical_account_and_nonce() {
    let developer = key(1);
    let signature = sign_account_link(&developer, "acc-1", "n0nce");
    assert_eq!(
        signature,
        developer.sign_raw(b"notcho-account-v1\n{\"account\":\"acc-1\",\"nonce\":\"n0nce\"}")
    );
    assert!(
        developer
            .public()
            .verifies_account_link("acc-1", "n0nce", &signature)
    );
}

#[test]
fn an_account_link_verifies_only_for_its_key_account_and_nonce() {
    let developer = key(1);
    let public = developer.public();
    let signature = sign_account_link(&developer, "acc-1", "n0nce");
    assert!(
        !key(2)
            .public()
            .verifies_account_link("acc-1", "n0nce", &signature)
    );
    assert!(!public.verifies_account_link("acc-2", "n0nce", &signature));
    assert!(!public.verifies_account_link("acc-1", "other", &signature));
    assert!(!public.verifies_account_link("acc-1", "n0nce", "not base64!"));
    // The same statement without the prefix (or under another purpose's) is not a link.
    let bare = developer.sign_raw(br#"{"account":"acc-1","nonce":"n0nce"}"#);
    assert!(!public.verifies_account_link("acc-1", "n0nce", &bare));
}
