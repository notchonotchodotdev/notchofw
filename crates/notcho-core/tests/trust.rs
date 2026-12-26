//! Trusting a package (ADR 0031, spec §13.6): trust on first install, then the same key or one its
//! rotations reach; unsigned updates of a pinned plugin, other keys and revoked keys are refused.

use notcho_core::package::{Entry, MemoryArchive, Package, read_package_and_signature};
use notcho_core::signature::{
    DeveloperKey, PublicKey, SignatureError, SignatureFile, rotate, sign,
};
use notcho_core::trust::{Pin, Signed, TrustError, check, check_package};

const MANIFEST: &str = r#"{"id":"com.example.focus","version":"1.2.0"}"#;

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

fn public(n: u8) -> PublicKey {
    key(n).public()
}

fn package() -> Package {
    let mut archive = MemoryArchive::new([
        ("notcho.json", MANIFEST.as_bytes()),
        ("index.js", b"export default {};".as_slice()),
    ]);
    read_package_and_signature(&mut archive).unwrap().0
}

/// `package()` signed by key `n`, reaching it from the first of `chain` by rotations.
fn signed_by(n: u8, chain: &[u8]) -> SignatureFile {
    let mut file = sign(&package(), "com.example.focus", "1.2.0", &key(n));
    let mut keys = chain.to_vec();
    keys.push(n);
    file.rotations = keys
        .windows(2)
        .map(|pair| rotate(&key(pair[0]), &public(pair[1])))
        .collect();
    file
}

fn trust(
    file: Option<&SignatureFile>,
    pin: &Pin,
    revoked: &[PublicKey],
) -> Result<Option<Signed>, TrustError> {
    let json = file.map(SignatureFile::to_json);
    check_package(
        &package(),
        json.as_deref().map(str::as_bytes),
        pin,
        revoked,
        &[],
    )
}

fn verified(n: u8, newly_signed: bool) -> Result<Option<Signed>, TrustError> {
    Ok(Some(Signed {
        developer: public(n),
        marketplace: None,
        newly_signed,
    }))
}

#[test]
fn a_first_install_trusts_its_key_or_installs_unsigned() {
    assert_eq!(
        trust(Some(&signed_by(1, &[])), &Pin::NotInstalled, &[]),
        verified(1, false)
    );
    assert_eq!(trust(None, &Pin::NotInstalled, &[]), Ok(None));
}

#[test]
fn an_unsigned_plugin_takes_an_unsigned_update_or_becomes_signed() {
    assert_eq!(trust(None, &Pin::Unsigned, &[]), Ok(None));
    assert_eq!(
        trust(Some(&signed_by(1, &[])), &Pin::Unsigned, &[]),
        verified(1, true)
    );
}

#[test]
fn a_pinned_plugin_takes_updates_by_its_key() {
    assert_eq!(
        trust(Some(&signed_by(1, &[])), &Pin::Key(public(1)), &[]),
        verified(1, false)
    );
}

#[test]
fn a_pinned_plugin_takes_updates_by_a_key_its_rotations_reach() {
    let pinned_first = Pin::Key(public(1));
    assert_eq!(
        trust(Some(&signed_by(3, &[1, 2])), &pinned_first, &[]),
        verified(3, false)
    );
    // A host pinned to a later key of the chain accepts it too.
    assert_eq!(
        trust(Some(&signed_by(3, &[1, 2])), &Pin::Key(public(2)), &[]),
        verified(3, false)
    );
}

#[test]
fn an_unsigned_update_of_a_pinned_plugin_is_refused() {
    assert_eq!(
        trust(None, &Pin::Key(public(1)), &[]),
        Err(TrustError::Unsigned { pinned: public(1) })
    );
}

#[test]
fn an_update_by_another_key_is_refused() {
    let changed = Err(TrustError::KeyChanged {
        pinned: public(1),
        signer: public(2),
    });
    assert_eq!(
        trust(Some(&signed_by(2, &[])), &Pin::Key(public(1)), &[]),
        changed
    );
    // A chain that doesn't go through the pinned key is another key too.
    assert_eq!(
        trust(Some(&signed_by(2, &[4])), &Pin::Key(public(1)), &[]),
        changed
    );
}

#[test]
fn a_revoked_developer_key_signs_nothing() {
    for pin in [Pin::NotInstalled, Pin::Unsigned, Pin::Key(public(1))] {
        assert_eq!(
            trust(Some(&signed_by(1, &[])), &pin, &[public(1)]),
            Err(TrustError::Revoked(public(1))),
            "{pin:?}"
        );
    }
}

#[test]
fn a_rotation_signed_by_a_revoked_key_is_no_longer_accepted() {
    assert_eq!(
        trust(
            Some(&signed_by(2, &[1])),
            &Pin::Key(public(1)),
            &[public(1)]
        ),
        Err(TrustError::Revoked(public(1)))
    );
    // A first install doesn't rely on the rotations, so an old revoked key in them doesn't matter.
    assert_eq!(
        trust(Some(&signed_by(2, &[1])), &Pin::NotInstalled, &[public(1)]),
        verified(2, false)
    );
}

#[test]
fn a_bad_signature_is_refused_before_any_trust_rule() {
    let mut file = signed_by(1, &[]);
    file.statement["files"]["index.js"] = "sha256:00".into();
    assert_eq!(
        trust(Some(&file), &Pin::NotInstalled, &[]),
        Err(TrustError::Signature(SignatureError::Tampered(
            "index.js".to_owned()
        )))
    );
}

#[test]
fn check_applies_the_rules_to_a_verification_already_made() {
    assert_eq!(check(None, &Pin::NotInstalled, &[]), Ok(None));
    let mut archive = MemoryArchive::new([
        ("notcho.json", MANIFEST.as_bytes()),
        ("index.js", b"export default {};".as_slice()),
    ]);
    let sig = signed_by(1, &[]).to_json();
    archive.push(Entry::file("notcho.sig", sig.len() as u64), sig.as_bytes());
    let (package, signature) = read_package_and_signature(&mut archive).unwrap();
    let verification = notcho_core::signature::verify(&package, &signature.unwrap(), &[]).unwrap();
    assert_eq!(
        check(Some(&verification), &Pin::Key(public(1)), &[]),
        verified(1, false)
    );
}

#[test]
fn a_pin_reads_from_the_registrys_key() {
    assert_eq!(Pin::of(None), Pin::Unsigned);
    assert_eq!(Pin::of(Some(&public(1).to_string())), Pin::Key(public(1)));
    // A stored key that no longer reads can't be matched: treat it as another key, never unsigned.
    assert_eq!(
        Pin::of(Some("ed25519:broken")),
        Pin::Unreadable("ed25519:broken".to_owned())
    );
    assert_eq!(
        trust(
            Some(&signed_by(1, &[])),
            &Pin::Unreadable("x".to_owned()),
            &[]
        ),
        Err(TrustError::UnreadablePin("x".to_owned()))
    );
    assert_eq!(
        trust(None, &Pin::Unreadable("x".to_owned()), &[]),
        Err(TrustError::UnreadablePin("x".to_owned()))
    );
}

#[test]
fn errors_say_what_to_do() {
    let fingerprint = public(1).fingerprint();
    let other = public(2).fingerprint();
    for (error, text) in [
        (
            TrustError::Unsigned { pinned: public(1) },
            format!("the update isn't signed, but the installed plugin is signed by {fingerprint}: only an update signed by the same developer can replace it; uninstall the plugin first to install this one"),
        ),
        (
            TrustError::KeyChanged { pinned: public(1), signer: public(2) },
            format!("the update is signed by {other}, but the installed plugin is signed by {fingerprint}: only an update signed by the same developer can replace it; uninstall the plugin first to install this one"),
        ),
        (
            TrustError::Revoked(public(1)),
            format!("the key {fingerprint} was revoked: nothing it signed can be installed"),
        ),
        (
            TrustError::UnreadablePin("x".to_owned()),
            "the installed plugin's developer key x can't be read: uninstall the plugin first to install this one".to_owned(),
        ),
        (
            TrustError::Signature(SignatureError::BadSignature),
            "not a validly signed package: the developer's signature doesn't match the package".to_owned(),
        ),
    ] {
        assert_eq!(error.to_string(), text);
    }
}
