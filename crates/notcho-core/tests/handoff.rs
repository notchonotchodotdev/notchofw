//! The hosting handoff's decisions (ADR 0030, spec §15.8): who hosts, whether a guest's plugin is
//! hosted, its storage written back to its app and its grants.

use std::io::{Cursor, Write};
use std::sync::{Arc, Mutex};

use notcho_core::handoff::{
    Admission, App, GuestStore, Guests, PackageTrust, Signature, Step, UnsignedPackages, admit,
    can_share, elect, granted, join, outranks, token,
};
use notcho_core::kv::{Entries, KvStore};
use notcho_core::l10n;
use notcho_protocol::handoff::{HostRecord, NOTCHO_APP, Runtime};
use notcho_protocol::manifest::Manifest;
use notcho_protocol::permission::Permission;
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn app(version: &str) -> App {
    App::new(Runtime::new(version, 1).unwrap(), "com.example.app")
}

fn notcho_app(version: &str) -> App {
    App::notcho(Runtime::new(version, 1).unwrap(), NOTCHO_APP)
}

fn manifest(engines: &str, abi: u32) -> Value {
    json!({
        "schemaVersion": 1,
        "id": "com.example.weather",
        "name": "Weather",
        "version": "1.0.0",
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": engines },
        "permissions": ["storage", "notch.alert"],
        "build": { "sdk": "1.0.0", "abi": abi }
    })
}

fn package(manifest: &Value) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("notcho.json", manifest.to_string()),
        ("index.js", "export default {};".into()),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn parsed(manifest: &Value) -> Manifest {
    Manifest::parse(&manifest.to_string()).unwrap().0
}

fn record(runtime: &str, bundle_id: &str) -> String {
    json!({ "port": 50123, "token": TOKEN, "runtime": runtime, "abi": 1, "bundleId": bundle_id, "pid": 7 }).to_string()
}

fn english(message: &l10n::Message) -> String {
    l10n::english(message)
}

// ---- who hosts ----------------------------------------------------------------------------------

#[test]
fn a_newer_runtime_outranks_a_standalone_host() {
    assert!(outranks(&app("1.2.0"), &app("1.1.0")));
    assert!(!outranks(&app("1.1.0"), &app("1.2.0")));
}

#[test]
fn on_a_tie_the_app_that_started_first_keeps_hosting() {
    assert!(!outranks(&app("1.1.0"), &app("1.1.0")));
    assert!(!outranks(&notcho_app("1.1.0"), &notcho_app("1.0.0")));
}

#[test]
fn notcho_app_hosts_before_any_standalone_app_of_its_major_version_older_or_newer() {
    assert!(outranks(&notcho_app("1.1.0"), &app("1.1.0")));
    assert!(outranks(&notcho_app("1.2.0"), &app("1.1.0")));
    assert!(
        outranks(&notcho_app("1.0.0"), &app("1.1.0")),
        "a newer app's plugin it can't run makes it update, not step aside (2026-12-26)"
    );
}

#[test]
fn notcho_app_never_yields_to_a_standalone_app() {
    assert!(!outranks(&app("1.3.0"), &notcho_app("1.1.0")));
    assert!(!outranks(&app("1.0.0"), &notcho_app("1.1.0")));
}

#[test]
fn notcho_app_is_known_by_how_it_was_made_not_by_its_bundle_id() {
    let claims = App::new(Runtime::new("1.0.0", 1).unwrap(), NOTCHO_APP);
    assert!(!outranks(&claims, &app("1.0.0")));
}

#[test]
fn different_major_versions_cant_share_and_never_yield() {
    assert!(!can_share(&app("2.0.0"), &app("1.9.0")));
    assert!(can_share(&app("1.0.0"), &notcho_app("1.9.0")));
    assert!(!outranks(&app("2.0.0"), &app("1.9.0")));
    assert!(!outranks(&notcho_app("2.0.0"), &app("1.9.0")));
}

// ---- election -----------------------------------------------------------------------------------

#[test]
fn the_app_that_holds_the_lock_hosts() {
    assert_eq!(elect(&app("1.0.0"), true, None), Step::Host);
    assert_eq!(
        elect(
            &app("1.0.0"),
            true,
            Some(&record("1.0.0", "com.example.other"))
        ),
        Step::Host
    );
}

#[test]
fn an_app_without_the_lock_registers_with_the_host_it_names() {
    let json = record("1.1.0", "com.example.other");
    assert_eq!(
        elect(&app("1.0.0"), false, Some(&json)),
        Step::Register(HostRecord::parse(&json).unwrap())
    );
}

#[test]
fn a_host_still_starting_or_a_bad_record_means_trying_again() {
    assert_eq!(elect(&app("1.0.0"), false, None), Step::Wait);
    assert_eq!(elect(&app("1.0.0"), false, Some("{")), Step::Wait);
}

#[test]
fn a_host_of_a_newer_major_version_tells_the_guest_to_update_without_connecting() {
    let Step::Outdated(reason) = elect(
        &app("1.4.0"),
        false,
        Some(&record("2.0.0", "com.example.other")),
    ) else {
        panic!("expected the guest told to update")
    };
    assert_eq!(
        english(&reason),
        "notcho 1.4.0 can't share the notch with notcho 2.0.0"
    );
}

#[test]
fn a_host_of_an_older_major_version_is_joined_so_it_learns_to_update() {
    let json = record("1.4.0", "com.example.other");
    assert_eq!(
        elect(&app("2.0.0"), false, Some(&json)),
        Step::Register(HostRecord::parse(&json).unwrap())
    );
}

#[test]
fn a_token_is_32_bytes_in_lowercase_hex() {
    let bytes: [u8; 32] = std::array::from_fn(|i| (i * 8) as u8);
    let made = token(bytes);
    assert_eq!(made.len(), 64);
    assert!(made.starts_with("0008101820"));
    assert!(notcho_protocol::handoff::is_token(&made));
}

// ---- admission ----------------------------------------------------------------------------------

struct Signed;

impl PackageTrust for Signed {
    fn verify(&self, _: &[u8]) -> Result<Signature, String> {
        Ok(Signature::Signed {
            developer: "ab12".into(),
        })
    }
}

struct Tampered;

impl PackageTrust for Tampered {
    fn verify(&self, _: &[u8]) -> Result<Signature, String> {
        Err("index.js doesn't match its hash".into())
    }
}

fn free(_: &str) -> Option<String> {
    None
}

fn admitted(admission: Admission) -> Manifest {
    match admission {
        Admission::Host(manifest) => *manifest,
        other => panic!("expected the plugin hosted, got {other:?}"),
    }
}

fn refused(admission: Admission) -> String {
    match admission {
        Admission::Refuse(message) => english(&message),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_signed_guest_plugin_the_host_can_run_is_hosted() {
    let package = package(&manifest("^1.0.0", 1));
    let manifest = admitted(admit(
        &app("1.1.0"),
        &app("1.0.0"),
        &package,
        &Signed,
        false,
        &free,
    ));
    assert_eq!(manifest.id(), "com.example.weather");
}

#[test]
fn an_unsigned_guest_plugin_is_hosted_only_in_developer_mode() {
    let package = package(&manifest("^1.0.0", 1));
    let (host, guest) = (app("1.1.0"), app("1.0.0"));
    assert_eq!(
        refused(admit(
            &host,
            &guest,
            &package,
            &UnsignedPackages,
            false,
            &free
        )),
        "com.example.app's plugin isn't signed; notcho hosts unsigned plugins only in Developer Mode"
    );
    admitted(admit(
        &host,
        &guest,
        &package,
        &UnsignedPackages,
        true,
        &free,
    ));
}

#[test]
fn a_package_whose_signature_fails_is_refused_even_in_developer_mode() {
    let package = package(&manifest("^1.0.0", 1));
    assert_eq!(
        refused(admit(
            &app("1.1.0"),
            &app("1.0.0"),
            &package,
            &Tampered,
            true,
            &free
        )),
        "com.example.app's plugin wasn't hosted: its signature doesn't verify: index.js doesn't match its hash"
    );
}

#[test]
fn a_package_that_isnt_valid_is_refused_as_an_install() {
    let refusal = refused(admit(
        &app("1.1.0"),
        &app("1.0.0"),
        b"not a zip",
        &Signed,
        false,
        &free,
    ));
    assert!(
        refusal.starts_with("com.example.app's plugin wasn't hosted: "),
        "{refusal}"
    );
    let mut bad = manifest("^1.0.0", 1);
    bad["category"] = json!("nonsense");
    let refusal = refused(admit(
        &app("1.1.0"),
        &app("1.0.0"),
        &package(&bad),
        &Signed,
        false,
        &free,
    ));
    assert!(refusal.contains("nonsense"), "{refusal}");
}

#[test]
fn a_plugin_id_the_host_already_runs_from_elsewhere_is_refused_naming_it() {
    let package = package(&manifest("^1.0.0", 1));
    let installed = |id: &str| (id == "com.example.weather").then(|| "notcho".to_owned());
    assert_eq!(
        refused(admit(
            &app("1.1.0"),
            &app("1.0.0"),
            &package,
            &Signed,
            false,
            &installed
        )),
        "com.example.weather already runs here from notcho, so com.example.app's copy isn't shown"
    );
}

#[test]
fn a_guest_that_outranks_a_standalone_host_makes_it_yield() {
    let package = package(&manifest("^1.0.0", 1));
    assert!(matches!(
        admit(
            &app("1.0.0"),
            &app("1.2.0"),
            &package,
            &Signed,
            false,
            &free
        ),
        Admission::Yield
    ));
}

fn outdated(admission: Admission) -> (bool, String) {
    match admission {
        Admission::Outdated { host, reason } => (host, english(&reason)),
        other => panic!("expected an update asked for, got {other:?}"),
    }
}

#[test]
fn an_older_host_that_cant_run_a_newer_guests_plugin_never_yields_it_is_the_one_to_update() {
    let needs_newer = package(&manifest("^1.2.0", 1));
    assert_eq!(
        outdated(admit(
            &notcho_app("1.0.0"),
            &app("1.2.0"),
            &needs_newer,
            &Signed,
            false,
            &free
        )),
        (
            true,
            "com.example.weather needs notcho ^1.2.0; this is notcho 1.0.0".to_owned()
        )
    );
    let runs = package(&manifest("^1.0.0", 1));
    admitted(admit(
        &notcho_app("1.0.0"),
        &app("1.2.0"),
        &runs,
        &Signed,
        false,
        &free,
    ));
}

#[test]
fn a_guest_older_than_the_host_whose_plugin_cant_run_there_is_the_one_to_update() {
    let other_abi = package(&manifest("^1.0.0", 2));
    let (host, reason) = outdated(admit(
        &notcho_app("1.1.0"),
        &app("1.0.0"),
        &other_abi,
        &Signed,
        false,
        &free,
    ));
    assert!(!host);
    assert!(reason.contains("bridge ABI 2"), "{reason}");
    let old_engines = package(&manifest("~1.0.0", 1));
    assert!(
        !outdated(admit(
            &app("1.1.0"),
            &app("1.1.0"),
            &old_engines,
            &Signed,
            false,
            &free
        ))
        .0
    );
}

#[test]
fn a_host_never_yields_to_a_package_it_doesnt_trust() {
    let package = package(&manifest("^1.0.0", 1));
    assert!(matches!(
        admit(
            &app("1.0.0"),
            &app("1.2.0"),
            &package,
            &UnsignedPackages,
            false,
            &free
        ),
        Admission::Refuse(_)
    ));
}

#[test]
fn across_major_versions_the_older_app_is_the_one_to_update() {
    let package = package(&manifest(">=1.0.0", 1));
    assert_eq!(
        outdated(admit(
            &app("1.1.0"),
            &app("2.0.0"),
            &package,
            &Signed,
            false,
            &free
        )),
        (
            true,
            "notcho 2.0.0 can't share the notch with notcho 1.1.0".to_owned()
        )
    );
    assert!(
        !outdated(admit(
            &notcho_app("2.0.0"),
            &app("1.3.0"),
            &package,
            &Signed,
            false,
            &free
        ))
        .0
    );
}

// ---- notcho.app joining -------------------------------------------------------------------------

#[test]
fn notcho_app_joining_a_standalone_host_of_its_major_version_makes_it_yield() {
    assert!(matches!(
        join(&app("1.4.0"), &notcho_app("1.0.0")),
        Admission::Yield
    ));
}

#[test]
fn notcho_app_joining_across_major_versions_is_told_which_app_to_update() {
    assert_eq!(
        outdated(join(&app("1.4.0"), &notcho_app("2.0.0"))),
        (
            true,
            "notcho 2.0.0 can't share the notch with notcho 1.4.0".to_owned()
        )
    );
    assert!(!outdated(join(&app("2.0.0"), &notcho_app("1.4.0"))).0);
}

#[test]
fn a_second_notcho_app_joining_is_refused_with_why() {
    assert_eq!(
        refused(join(&notcho_app("1.0.0"), &notcho_app("1.1.0"))),
        "another notcho draws the notch, so this one's plugins aren't shown"
    );
}

// ---- the host's guests --------------------------------------------------------------------------

#[test]
fn guests_are_known_by_their_connection_and_app() {
    let mut guests = Guests::default();
    guests.add(1, "com.example.weather", "Weather");
    guests.add(2, "com.example.timer", "Timer");
    assert_eq!(guests.source(1, "com.example.timer"), Some("Timer".into()));
    assert_eq!(
        guests.source(2, "com.example.timer"),
        None,
        "its own connection may register it again"
    );
    assert_eq!(guests.source(1, "com.example.other"), None);
    assert_eq!(guests.connection("com.example.weather"), Some(1));
    assert_eq!(guests.connection("com.example.other"), None);
}

#[test]
fn only_the_guest_that_registered_a_plugin_can_unregister_it() {
    let mut guests = Guests::default();
    guests.add(1, "com.example.weather", "Weather");
    assert!(!guests.remove(2, "com.example.weather"));
    assert!(guests.remove(1, "com.example.weather"));
    assert!(!guests.remove(1, "com.example.weather"));
}

#[test]
fn a_guest_that_disconnects_takes_its_plugins_with_it() {
    let mut guests = Guests::default();
    guests.add(1, "com.example.weather", "Weather");
    guests.add(1, "com.example.radar", "Weather");
    guests.add(2, "com.example.timer", "Timer");
    assert_eq!(
        guests.disconnected(1),
        ["com.example.radar", "com.example.weather"]
    );
    assert_eq!(guests.disconnected(1), Vec::<String>::new());
    assert_eq!(guests.plugins(), ["com.example.timer"]);
}

// ---- storage and grants -------------------------------------------------------------------------

#[test]
fn a_guest_plugins_storage_starts_from_what_the_guest_sent() {
    let sent = Entries::from([("count".to_owned(), json!(3))]);
    let store = GuestStore::new(sent.clone(), Box::new(|_| {}));
    assert_eq!(store.load().unwrap(), sent);
}

#[test]
fn every_committed_write_goes_back_to_the_guest() {
    let written = Arc::new(Mutex::new(Vec::new()));
    let sink = written.clone();
    let store = GuestStore::new(
        Entries::new(),
        Box::new(move |entries| sink.lock().unwrap().push(entries.clone())),
    );
    let first = Entries::from([("a".to_owned(), json!(1))]);
    store.flush(&first).unwrap();
    let second = Entries::from([("a".to_owned(), json!(2)), ("b".to_owned(), json!(true))]);
    store.flush(&second).unwrap();
    assert_eq!(*written.lock().unwrap(), [first, second.clone()]);
    assert_eq!(store.load().unwrap(), second);
}

#[test]
fn grants_from_a_guest_are_held_to_what_its_plugin_declares() {
    let declared = parsed(&manifest("^1.0.0", 1));
    let sent = [
        Permission::Network,
        Permission::NotchAlert,
        Permission::Storage,
        Permission::Storage,
    ];
    assert_eq!(
        granted(&declared, &sent),
        [Permission::Storage, Permission::NotchAlert]
    );
    assert_eq!(granted(&declared, &[]), []);
}

mod signed_packages {
    //! The real `PackageTrust` (ADR 0031) under `admit`.

    use super::*;
    use notcho_core::handoff::SignedPackages;
    use notcho_core::package::read_package_file_and_signature;
    use notcho_core::signature::{DeveloperKey, sign};

    fn key() -> DeveloperKey {
        DeveloperKey::from_seed([1; 32])
    }

    /// `package(manifest)` with `notcho.sig`, its `index.js` then replaced by `code` if given.
    fn signed(manifest: &Value, code: Option<&str>) -> Vec<u8> {
        let (read, _) =
            read_package_file_and_signature(&mut Cursor::new(package(manifest))).unwrap();
        let file = sign(&read, "com.example.weather", "1.0.0", &key());
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [
            ("notcho.json", read.manifest),
            ("index.js", code.map_or(read.code, str::to_owned)),
            ("notcho.sig", file.to_json()),
        ] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn a_signed_package_is_hosted_and_names_its_key() {
        let package = signed(&manifest("^1.0.0", 1), None);
        assert_eq!(
            SignedPackages::default().verify(&package),
            Ok(Signature::Signed {
                developer: key().public().fingerprint()
            })
        );
        let (host, guest) = (app("1.1.0"), app("1.0.0"));
        admitted(admit(
            &host,
            &guest,
            &package,
            &SignedPackages::default(),
            false,
            &free,
        ));
    }

    #[test]
    fn an_unsigned_package_is_hosted_only_in_developer_mode() {
        let package = package(&manifest("^1.0.0", 1));
        assert_eq!(
            SignedPackages::default().verify(&package),
            Ok(Signature::Unsigned)
        );
        let (host, guest) = (app("1.1.0"), app("1.0.0"));
        let trust = SignedPackages::default();
        assert!(
            refused(admit(&host, &guest, &package, &trust, false, &free)).contains("isn't signed")
        );
        admitted(admit(&host, &guest, &package, &trust, true, &free));
    }

    #[test]
    fn a_bad_or_revoked_signature_is_refused_even_in_developer_mode() {
        let (host, guest) = (app("1.1.0"), app("1.0.0"));
        let tampered = signed(&manifest("^1.0.0", 1), Some("export default {evil: 1};"));
        assert_eq!(
            refused(admit(
                &host,
                &guest,
                &tampered,
                &SignedPackages::default(),
                true,
                &free
            )),
            "com.example.app's plugin wasn't hosted: its signature doesn't verify: not a validly signed package: index.js changed after the package was signed"
        );
        let revoked = SignedPackages {
            revoked: vec![key().public()],
            ..SignedPackages::default()
        };
        let package = signed(&manifest("^1.0.0", 1), None);
        assert!(
            refused(admit(&host, &guest, &package, &revoked, true, &free)).contains("was revoked")
        );
        assert!(SignedPackages::default().verify(b"not a zip").is_err());
    }

    #[test]
    fn a_version_a_marketplace_blocked_is_refused_even_in_developer_mode() {
        let blocked = notcho_core::catalog::block(
            &DeveloperKey::from_seed([9; 32]),
            "com.example.weather",
            "1.0.0",
            "malware",
            0,
        );
        let trust = SignedPackages {
            blocks: vec![blocked],
            ..SignedPackages::default()
        };
        assert_eq!(
            trust.blocked("com.example.weather", "1.0.0").as_deref(),
            Some("malware")
        );
        assert_eq!(trust.blocked("com.example.weather", "1.0.1"), None);
        assert_eq!(trust.blocked("com.example.other", "1.0.0"), None);
        let why = "com.example.app's plugin wasn't hosted: the marketplace blocked version 1.0.0 (malware)";
        let signed = signed(&manifest("^1.0.0", 1), None);
        let (host, guest) = (app("1.1.0"), app("1.0.0"));
        assert_eq!(
            refused(admit(&host, &guest, &signed, &trust, true, &free)),
            why
        );
        // Nor does a newer guest make the host step down for it.
        assert_eq!(
            refused(admit(&guest, &host, &signed, &trust, false, &free)),
            why
        );
        let unsigned = package(&manifest("^1.0.0", 1));
        assert_eq!(
            refused(admit(&host, &guest, &unsigned, &trust, true, &free)),
            why
        );
        assert_eq!(
            UnsignedPackages.blocked("com.example.weather", "1.0.0"),
            None
        );
    }
}
