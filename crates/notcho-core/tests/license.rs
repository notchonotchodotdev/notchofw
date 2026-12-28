//! License tokens (ADR 0033 §3 to §5, ADR 0031's 2026-12-27 amendment): the signed format, the
//! offline check and the states it gives, license revocations and device-signed refresh requests.

use std::time::{Duration, SystemTime};

use notcho_core::catalog::{RevocationList, Unread};
use notcho_core::kv::{Entries, KvError, KvStore, MemoryKvStore};
use notcho_core::l10n;
use notcho_core::license::{
    Check, DeviceKey, GRACE, Kind, LICENSE_KEYS, LICENSE_LIMIT, License, LicenseError, LicenseFile,
    LicenseState, REFRESH_LIMIT, RefreshAnswer, device_key, due, ended, issue, latest,
    license_keys, prove_device, proven_device, refresh_request, revoke_license,
};
use notcho_core::signature::{DeveloperKey, PublicKey, canonical};
use notcho_protocol::handoff::DeviceProof;
use serde_json::{Value, json};

const FOCUS: &str = "com.example.focus";
const ISSUED: u64 = 1_800_000_000;
const DAY: u64 = 24 * 60 * 60;

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

fn public(n: u8) -> PublicKey {
    key(n).public()
}

/// The device is key 5; the marketplace's license keys are 7 and 6.
fn license(kind: Kind, expires: Option<u64>) -> License {
    License {
        id: "lic_1".to_owned(),
        plugin: FOCUS.to_owned(),
        kind,
        versions: None,
        device: public(5).to_string(),
        issued: ISSUED,
        expires,
        refresh: Some(ISSUED + 30 * DAY),
    }
}

fn token(license: &License) -> String {
    issue(license, &key(7)).to_json()
}

fn state_at(token: Option<&str>, version: &str, now: u64, revoked: &[String]) -> LicenseState {
    let device = public(5);
    let keys = [public(7), public(6)];
    LicenseState::of(
        token,
        &Check {
            plugin: FOCUS,
            version,
            device: Some(&device),
            now,
            keys: &keys,
            revoked,
        },
    )
}

fn state(license: &License, now: u64) -> LicenseState {
    state_at(Some(&token(license)), "1.0.0", now, &[])
}

/// `license` re-signed by key 7 after `change` edits its signed object.
fn resigned(change: impl FnOnce(&mut Value)) -> String {
    let mut file = issue(&license(Kind::Purchase, None), &key(7));
    change(&mut file.license);
    let message = format!("notcho-license-v1\n{}", canonical(&file.license));
    file.signature = key(7).sign_raw(message.as_bytes());
    file.to_json()
}

#[test]
fn a_token_issued_by_a_license_key_reads_back() {
    let issued = license(Kind::Subscription, Some(ISSUED + 30 * DAY));
    let file = issue(&issued, &key(7));
    let json: Value = serde_json::from_str(&file.to_json()).unwrap();
    assert_eq!(json["v"], 1);
    assert_eq!(json["key"], public(7).to_string());
    assert_eq!(json["license"]["kind"], "subscription");
    assert!(
        json["license"].get("versions").is_none(),
        "left out when unset"
    );
    let read = LicenseFile::parse(file.to_json().as_bytes()).unwrap();
    assert_eq!(read.verify(&[public(6), public(7)]), Ok(issued));
}

#[test]
fn a_token_over_the_limit_or_of_another_version_is_refused_unread() {
    assert_eq!(LICENSE_LIMIT, 4096, "4 KB");
    assert_eq!(
        LicenseFile::parse(&vec![b' '; LICENSE_LIMIT + 1]),
        Err(LicenseError::Unread(Unread::TooLarge))
    );
    assert_eq!(
        LicenseFile::parse(br#"{"v":2}"#),
        Err(LicenseError::Unread(Unread::Newer(2)))
    );
    assert!(matches!(
        state_at(Some("nope"), "1.0.0", ISSUED, &[]),
        LicenseState::Invalid(LicenseError::Unread(Unread::Malformed(_)))
    ));
}

#[test]
fn a_token_signed_by_another_key_or_changed_is_invalid() {
    let mut other = issue(&license(Kind::Purchase, None), &key(3));
    assert_eq!(
        state_at(Some(&other.to_json()), "1.0.0", ISSUED, &[]),
        LicenseState::Invalid(LicenseError::UnknownKey(public(3).to_string()))
    );
    other.key = public(7).to_string();
    assert_eq!(
        state_at(Some(&other.to_json()), "1.0.0", ISSUED, &[]),
        LicenseState::Invalid(LicenseError::BadSignature),
        "forged with a license key's name"
    );
    let mut changed = issue(&license(Kind::Trial, Some(ISSUED + DAY)), &key(7));
    changed.license["expires"] = json!(ISSUED + 365 * DAY);
    assert_eq!(
        state_at(Some(&changed.to_json()), "1.0.0", ISSUED, &[]),
        LicenseState::Invalid(LicenseError::BadSignature),
        "a trial extended by hand"
    );
    // A countersignature over the same object can't be replayed as a license.
    let mut replayed = issue(&license(Kind::Purchase, None), &key(7));
    replayed.signature = key(7).sign_raw(canonical(&replayed.license).as_bytes());
    assert_eq!(
        state_at(Some(&replayed.to_json()), "1.0.0", ISSUED, &[]),
        LicenseState::Invalid(LicenseError::BadSignature)
    );
}

#[test]
fn a_token_whose_fields_do_not_fit_its_kind_is_invalid() {
    let invalid =
        |change: &dyn Fn(&mut Value)| match state_at(Some(&resigned(change)), "1.0.0", ISSUED, &[])
        {
            LicenseState::Invalid(LicenseError::Unread(Unread::Malformed(e))) => e,
            other => panic!("{other:?}"),
        };
    assert!(invalid(&|l| l["expires"] = json!(ISSUED + DAY)).contains("a purchase never expires"));
    assert!(invalid(&|l| l["kind"] = json!("trial")).contains("a trial needs `expires`"));
    assert!(
        invalid(&|l| l["kind"] = json!("subscription")).contains("a subscription needs `expires`")
    );
    assert!(invalid(&|l| l["kind"] = json!("gift")).starts_with("license: "));
    assert!(invalid(&|l| l["versions"] = json!("soon")).contains("not a semver range"));
}

#[test]
fn a_token_for_another_plugin_is_invalid() {
    let mut other = license(Kind::Purchase, None);
    other.plugin = "com.example.other".to_owned();
    assert_eq!(
        state(&other, ISSUED),
        LicenseState::Invalid(LicenseError::OtherPlugin("com.example.other".to_owned()))
    );
}

#[test]
fn no_token_is_missing() {
    assert_eq!(state_at(None, "1.0.0", ISSUED, &[]), LicenseState::Missing);
}

#[test]
fn a_revoked_token_is_revoked_whatever_else_it_says() {
    let revoked = ["lic_0".to_owned(), "lic_1".to_owned()];
    let purchase = token(&license(Kind::Purchase, None));
    assert_eq!(
        state_at(Some(&purchase), "1.0.0", ISSUED, &revoked),
        LicenseState::Revoked
    );
    assert_eq!(
        state_at(Some(&purchase), "1.0.0", ISSUED, &revoked[..1]),
        LicenseState::Licensed { until: None }
    );
}

#[test]
fn a_token_for_another_device_does_not_count() {
    let mut copied = license(Kind::Purchase, None);
    copied.device = public(4).to_string();
    assert_eq!(state(&copied, ISSUED), LicenseState::WrongDevice);
    copied.device = "ed25519:nope".to_owned();
    assert_eq!(state(&copied, ISSUED), LicenseState::WrongDevice);
}

#[test]
fn a_guest_app_s_token_is_checked_against_the_device_key_it_proved() {
    // The host checks a guest's token (ADR 0033 §4) against the guest's key, not the host's, and
    // without a key the guest proved, no token runs (NOT-543).
    let mut guest = license(Kind::Purchase, None);
    guest.device = public(4).to_string();
    let keys = [public(7)];
    let check = |token: &str, device: Option<&PublicKey>, revoked: &[String]| {
        LicenseState::of(
            Some(token),
            &Check {
                plugin: FOCUS,
                version: "1.0.0",
                device,
                now: ISSUED,
                keys: &keys,
                revoked,
            },
        )
    };
    let proved = public(4);
    assert_eq!(
        check(&token(&guest), Some(&proved), &[]),
        LicenseState::Licensed { until: None }
    );
    assert_eq!(check(&token(&guest), None, &[]), LicenseState::WrongDevice);
    // Its signature, plugin and revocation still count first.
    assert_eq!(
        check(&token(&guest), None, &["lic_1".to_owned()]),
        LicenseState::Revoked
    );
    guest.plugin = "com.example.other".to_owned();
    assert!(matches!(
        check(&token(&guest), None, &[]),
        LicenseState::Invalid(LicenseError::OtherPlugin(_))
    ));
}

#[test]
fn a_version_outside_the_token_s_range_is_out_of_range() {
    let mut ranged = license(Kind::Purchase, None);
    ranged.versions = Some("1.x".to_owned());
    let token = token(&ranged);
    assert_eq!(
        state_at(Some(&token), "1.9.0", ISSUED, &[]),
        LicenseState::Licensed { until: None }
    );
    assert_eq!(
        state_at(Some(&token), "2.0.0", ISSUED, &[]),
        LicenseState::OutOfRange
    );
}

#[test]
fn a_purchase_never_expires_even_long_offline() {
    let purchase = license(Kind::Purchase, None);
    assert_eq!(
        state(&purchase, ISSUED + 10 * 365 * DAY),
        LicenseState::Licensed { until: None }
    );
}

#[test]
fn a_subscription_is_licensed_then_in_grace_for_14_days_then_expired() {
    let expires = ISSUED + 30 * DAY + GRACE;
    let subscription = license(Kind::Subscription, Some(expires));
    let paid_to = expires - GRACE;
    assert_eq!(GRACE, 14 * DAY);
    assert_eq!(
        state(&subscription, paid_to - 1),
        LicenseState::Licensed {
            until: Some(paid_to)
        }
    );
    assert_eq!(
        state(&subscription, paid_to),
        LicenseState::Grace { until: expires }
    );
    assert_eq!(
        state(&subscription, expires - 1),
        LicenseState::Grace { until: expires }
    );
    assert_eq!(state(&subscription, expires), LicenseState::Expired);
    // One whose whole period is shorter than the grace is in grace from the start.
    let short = license(Kind::Subscription, Some(ISSUED + DAY));
    assert_eq!(
        state(&short, ISSUED),
        LicenseState::Grace {
            until: ISSUED + DAY
        }
    );
}

#[test]
fn a_trial_runs_until_it_expires() {
    let expires = ISSUED + 14 * DAY;
    let trial = license(Kind::Trial, Some(expires));
    assert_eq!(
        state(&trial, expires - 1),
        LicenseState::Trial { until: expires }
    );
    assert_eq!(state(&trial, expires), LicenseState::Expired);
}

#[test]
fn only_trial_licensed_and_grace_run() {
    assert!(LicenseState::Trial { until: 1 }.runs());
    assert!(LicenseState::Licensed { until: None }.runs());
    assert!(LicenseState::Grace { until: 1 }.runs());
    for stopped in [
        LicenseState::Missing,
        LicenseState::Expired,
        LicenseState::Revoked,
        LicenseState::WrongDevice,
        LicenseState::OutOfRange,
        LicenseState::Invalid(LicenseError::BadSignature),
    ] {
        assert!(!stopped.runs(), "{stopped:?}");
    }
}

#[test]
fn each_stopped_state_says_why() {
    let why = |state: LicenseState| {
        state
            .refusal()
            .map(|m| notcho_core::l10n::english(&m).replace(['\u{2068}', '\u{2069}'], ""))
    };
    assert_eq!(why(LicenseState::Trial { until: 1 }), None);
    assert_eq!(why(LicenseState::Licensed { until: None }), None);
    assert_eq!(why(LicenseState::Grace { until: 1 }), None);
    assert_eq!(
        why(LicenseState::Missing).unwrap(),
        "there is no license for it on this device"
    );
    assert_eq!(why(LicenseState::Expired).unwrap(), "its license expired");
    assert_eq!(
        why(LicenseState::Revoked).unwrap(),
        "its license was revoked"
    );
    assert_eq!(
        why(LicenseState::WrongDevice).unwrap(),
        "its license is for another device"
    );
    assert_eq!(
        why(LicenseState::OutOfRange).unwrap(),
        "its license doesn't cover this version"
    );
    assert_eq!(
        why(LicenseState::Invalid(LicenseError::BadSignature)).unwrap(),
        "its license isn't valid: the marketplace's signature doesn't match the license"
    );
    let text = |e: LicenseError| e.to_string().replace(['\u{2068}', '\u{2069}'], "");
    assert_eq!(
        text(LicenseError::UnknownKey("ed25519:x".into())),
        "the license is signed by ed25519:x, which isn't a license key this notcho knows"
    );
    assert_eq!(
        text(LicenseError::OtherPlugin("com.example.x".into())),
        "the license is for com.example.x"
    );
    assert_eq!(
        text(LicenseError::Unread(Unread::TooLarge)),
        "the document is too large"
    );
}

#[test]
fn the_time_checked_never_goes_back() {
    let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
    assert_eq!(latest(100, at(200)), 200);
    assert_eq!(latest(300, at(200)), 300, "a clock wound back");
    assert_eq!(
        latest(5, SystemTime::UNIX_EPOCH - Duration::from_secs(1)),
        5
    );
    // A trial checked against the latest time seen stays expired with the clock wound back.
    let expires = ISSUED + DAY;
    let trial = license(Kind::Trial, Some(expires));
    let now = latest(expires, at(ISSUED));
    assert_eq!(state(&trial, now), LicenseState::Expired);
}

#[test]
fn a_license_revocation_verifies_only_with_the_license_key_that_signed_it() {
    let revocation = revoke_license(&key(7), "lic_1", "refunded");
    assert!(revocation.verify_by(&public(7)));
    assert!(!revocation.verify_by(&public(6)));
    let mut changed = revocation.clone();
    changed.license = "lic_2".to_owned();
    assert!(!changed.verify_by(&public(7)));
    let mut reason = revocation.clone();
    reason.reason = "other".to_owned();
    assert!(!reason.verify_by(&public(7)), "the reason is signed");
    // It travels in the revocation list.
    let list = RevocationList {
        v: 1,
        licenses: vec![revocation],
        ..RevocationList::default()
    };
    let json = serde_json::to_string(&list).unwrap();
    assert_eq!(RevocationList::parse(json.as_bytes()), Ok(list));
}

#[test]
fn a_refresh_request_is_signed_by_the_device_key() {
    let device: &dyn DeviceKey = &key(5);
    assert_eq!(device.public(), public(5));
    let licenses = vec!["lic_1".to_owned(), "lic_2".to_owned()];
    let plugins = vec![FOCUS.to_owned()];
    let request = refresh_request(device, &licenses, &plugins, "n0nce", ISSUED);
    let json: Value = serde_json::to_value(&request).unwrap();
    assert_eq!(json["v"], 1);
    assert_eq!(json["request"]["device"], public(5).to_string());
    assert_eq!(json["request"]["licenses"], json!(licenses));
    assert_eq!(json["request"]["plugins"], json!(plugins));
    let refresh = request.verify().unwrap();
    assert_eq!(refresh.device, public(5));
    assert_eq!(refresh.licenses, licenses);
    assert_eq!(refresh.plugins, plugins);
    assert_eq!(refresh.nonce, "n0nce");
    assert_eq!(refresh.time, ISSUED);

    let mut replayed = request.clone();
    replayed.request["time"] = json!(ISSUED + DAY);
    assert_eq!(replayed.verify(), Err(LicenseError::BadSignature));
    let mut other = request.clone();
    other.request["device"] = json!(public(4).to_string());
    assert_eq!(other.verify(), Err(LicenseError::BadSignature));
    let mut asked = request.clone();
    asked.request["plugins"] = json!(["com.example.other"]);
    assert_eq!(asked.verify(), Err(LicenseError::BadSignature));
    // A request from before `plugins` (NOT-537) asks about none.
    let mut older = request.clone();
    older.request.as_object_mut().unwrap().remove("plugins");
    older.signature =
        key(5).sign_raw(format!("notcho-device-v1\n{}", canonical(&older.request)).as_bytes());
    assert!(older.verify().unwrap().plugins.is_empty());
    let mut unreadable = request;
    unreadable.request["device"] = json!("nope");
    assert!(matches!(
        unreadable.verify(),
        Err(LicenseError::Unread(Unread::Malformed(_)))
    ));
}

#[test]
fn each_state_has_the_name_hosts_show_it_by() {
    let names = [
        (LicenseState::Trial { until: 1 }, "trial"),
        (LicenseState::Licensed { until: None }, "licensed"),
        (LicenseState::Grace { until: 1 }, "grace"),
        (LicenseState::Missing, "missing"),
        (LicenseState::Expired, "expired"),
        (LicenseState::Revoked, "revoked"),
        (LicenseState::WrongDevice, "wrong-device"),
        (LicenseState::OutOfRange, "out-of-range"),
        (LicenseState::Invalid(LicenseError::BadSignature), "invalid"),
    ];
    for (state, name) in names {
        assert_eq!(state.name(), name, "{state:?}");
    }
}

// ---- Refreshing tokens (ADR 0033 §4, NOT-488): which are due, the answer and the device key ----

#[test]
fn a_token_is_due_for_refresh_once_its_refresh_time_has_come() {
    let purchase = token(&license(Kind::Purchase, None));
    let at = ISSUED + 30 * DAY;
    assert_eq!(due(&purchase, at - 1), None, "not yet");
    assert_eq!(due(&purchase, at), Some("lic_1".to_owned()));
    assert_eq!(due(&purchase, at + DAY), Some("lic_1".to_owned()));
    let mut trial = license(Kind::Trial, Some(ISSUED + 7 * DAY));
    trial.refresh = None;
    assert_eq!(
        due(&token(&trial), u64::MAX),
        None,
        "a trial never refreshes"
    );
    assert_eq!(due("{", u64::MAX), None, "a token that doesn't read");
    let no_license = r#"{"v":1,"license":{"id":"lic_1"},"key":"k","signature":"s"}"#;
    assert_eq!(
        due(no_license, u64::MAX),
        None,
        "nor one whose license doesn't"
    );
}

#[test]
fn a_refresh_answer_reads_its_tokens_and_the_licenses_that_ended() {
    let fresh = issue(&license(Kind::Purchase, None), &key(7));
    let body = json!({
        "tokens": [fresh],
        "ended": [{ "license": "lic_2", "reason": "revoked" }],
    });
    let answer = RefreshAnswer::parse(body.to_string().as_bytes()).unwrap();
    assert_eq!(answer.tokens, [fresh]);
    assert_eq!(answer.ended.len(), 1);
    assert_eq!(answer.ended[0].license, "lic_2");
    assert_eq!(answer.ended[0].reason, "revoked");

    assert_eq!(
        RefreshAnswer::parse(&vec![b' '; REFRESH_LIMIT + 1]),
        Err(Unread::TooLarge)
    );
    assert!(
        matches!(
            RefreshAnswer::parse(&vec![b' '; REFRESH_LIMIT]),
            Err(Unread::Malformed(_))
        ),
        "the limit itself is read"
    );
    assert!(matches!(
        RefreshAnswer::parse(b"{\"tokens\":[]}"),
        Err(Unread::Malformed(_))
    ));
}

#[test]
fn each_reason_a_license_ended_says_so() {
    let said = |reason: &str| l10n::english(&ended(reason));
    assert_eq!(said("revoked"), "its license was revoked");
    assert_eq!(said("expired"), "its license expired");
    assert_eq!(
        said("not_activated"),
        "this device is no longer activated for its license"
    );
    assert_eq!(said("something new"), said("not_activated"));
}

#[test]
fn the_license_keys_this_notcho_ships_parse() {
    let keys = license_keys(LICENSE_KEYS);
    assert_eq!(keys.values().flatten().count(), LICENSE_KEYS.len());
    let named = public(7).to_string();
    let two = license_keys(&[
        ("market", &named),
        (
            "market",
            "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ),
    ]);
    assert_eq!(two["market"].len(), 2, "a marketplace may have several");
    assert_eq!(two["market"][0], public(7));
}

/// A store that fails to load or to save.
struct Broken(bool);

impl KvStore for Broken {
    fn load(&self) -> Result<Entries, KvError> {
        if self.0 {
            return Err(KvError::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        Ok(Entries::new())
    }

    fn flush(&self, _: &Entries) -> Result<(), KvError> {
        Err(KvError::Io(std::io::ErrorKind::PermissionDenied.into()))
    }
}

#[test]
fn the_device_key_is_made_once_and_kept() {
    let store = MemoryKvStore::default();
    let made = device_key(&store, || [3; 32]).unwrap();
    assert_eq!(made.public(), public(3));
    let kept = device_key(&store, || unreachable!("kept, not made again")).unwrap();
    assert_eq!(kept.public(), public(3));

    // One that doesn't read is made again: tokens bound to it are restored on the new one.
    let mut entries = Entries::new();
    entries.insert("seed".to_owned(), json!("not base64!"));
    store.flush(&entries).unwrap();
    assert_eq!(device_key(&store, || [4; 32]).unwrap().public(), public(4));
    entries.insert("seed".to_owned(), json!("AAAA"));
    store.flush(&entries).unwrap();
    assert_eq!(
        device_key(&store, || [4; 32]).unwrap().public(),
        public(4),
        "too short"
    );

    assert!(device_key(&Broken(true), || [3; 32]).is_err(), "unreadable");
    assert!(
        device_key(&Broken(false), || [3; 32]).is_err(),
        "unsaved: never used"
    );
}

#[test]
fn a_trial_says_how_many_days_are_left() {
    let trial = LicenseState::Trial {
        until: ISSUED + 7 * DAY,
    };
    assert_eq!(trial.days_left(ISSUED), Some(7));
    assert_eq!(trial.days_left(ISSUED + 1), Some(7), "a part day counts");
    assert_eq!(trial.days_left(ISSUED + 7 * DAY - 1), Some(1));
    assert_eq!(trial.days_left(ISSUED + 7 * DAY), Some(0));
    assert_eq!(
        LicenseState::Licensed { until: None }.days_left(ISSUED),
        None
    );
    assert_eq!(
        LicenseState::Grace {
            until: ISSUED + DAY
        }
        .days_left(ISSUED),
        None
    );
}

#[test]
fn a_guest_proves_its_device_key_for_the_host_s_nonce_and_nothing_else_passes() {
    // NOT-543: a guest app's token runs on the host only for the device key it proves.
    let proof = prove_device(&key(5), "n1");
    assert_eq!(proof.key, public(5).to_string());
    assert_eq!(proven_device(&proof, "n1"), Some(public(5)));
    // Another nonce: a proof made for an earlier hello doesn't pass again.
    assert_eq!(proven_device(&proof, "n2"), None);
    // Another key's signature, for the key it claims.
    let claimed = DeviceProof {
        key: public(6).to_string(),
        ..proof.clone()
    };
    assert_eq!(proven_device(&claimed, "n1"), None);
    // A key that doesn't read.
    let unread = DeviceProof {
        key: "ed25519:nope".to_owned(),
        ..proof.clone()
    };
    assert_eq!(proven_device(&unread, "n1"), None);
    // The device's signature for anything else (a refresh's label) isn't a proof.
    let refresh = DeviceProof {
        signature: key(5).sign_raw(b"notcho-device-v1\nn1"),
        ..proof
    };
    assert_eq!(proven_device(&refresh, "n1"), None);
}
