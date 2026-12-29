//! Countersigning, publishing and what hosts check (ADR 0032 §3, §4, §5, §9; NOT-480) on the
//! fakes: the publish worker, download URLs, the signed catalog, version blocks and the
//! revocation list, update feeds and the published files.
#![cfg(not(loom))]

mod support;

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::catalog::{CatalogFile, RevocationList};
use notcho_core::feed::{Release, sign_feed};
use notcho_core::package::read_package_file_and_signature;
use notcho_core::signature::{self, SignatureFile, hash, rotate};
use notcho_core::store::Shelf;
use notcho_marketplace::accounts::{self, Principal};
use notcho_marketplace::community::{Action, Rating, TakedownInput};
use notcho_marketplace::listings::{
    BlockAction, BlockInput, CATALOG_DAYS, Decision, Error, Kind, ListingInput, Move, SIGNER_ACTOR,
    State, VersionView,
};
use notcho_marketplace::ports::{Blobs, Clock};
use support::listing_contract::version as record;
use support::packages::{key, manifest, signed, signed_with, unsigned, zip, zip_bytes};
use support::{BrokenStore, MemoryStore, SITE, World};

const ID: &str = "com.example.focus";
const BUNDLED: &str = "Focus.app/Contents/Resources/Plugins/com.example.focus-1.0.0.notchoplugin";

/// A macOS build of 1.0.0 bundling `package`, with the config and Info.plist that name it.
fn app_zip(package: &[u8]) -> Vec<u8> {
    let config = serde_json::json!({
        "plugin": "Plugins/com.example.focus-1.0.0.notchoplugin",
        "app": { "bundleId": ID, "version": "1.0.0" },
    })
    .to_string();
    let plist = format!(
        "<plist><dict><key>CFBundleIdentifier</key><string>{ID}</string>\
         <key>CFBundleShortVersionString</key><string>1.0.0</string></dict></plist>"
    );
    zip_bytes(&[
        (BUNDLED, package),
        (
            "Focus.app/Contents/Resources/notcho-app.json",
            config.as_bytes(),
        ),
        ("Focus.app/Contents/Info.plist", plist.as_bytes()),
    ])
}

fn input(kind: Kind) -> ListingInput {
    ListingInput {
        kind,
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
        .put_listing(&ada, ID, &input(Kind::Both))
        .await
        .unwrap();
    let rex = world.reviewer("rex@example.com").await;
    (world, ada, rex)
}

/// `rex`'s approval, with a fresh TOTP code.
async fn yes(world: &World, rex: &Principal) -> Decision {
    Decision {
        approve: true,
        reason: Some("Looks good".to_owned()),
        code: world.fresh_code(rex).await,
    }
}

/// Uploads `bytes` as ada, checks it and has rex approve it.
async fn approved(world: &World, ada: &Principal, rex: &Principal, bytes: &[u8]) -> String {
    let made = world.listings.upload(ada, ID, bytes).await.unwrap();
    world.clock.advance(1);
    world.listings.run_checks().await.unwrap();
    world
        .listings
        .decide(rex, ID, &made.version, None, &yes(world, rex).await)
        .await
        .unwrap();
    made.version
}

/// Uploads, checks and approves `ID`'s macOS build `file` of 1.0.0 with `bytes`.
async fn approved_build(world: &World, ada: &Principal, rex: &Principal, file: &str, bytes: &[u8]) {
    world
        .listings
        .upload_build(ada, ID, "1.0.0", "macos", file, bytes)
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    world
        .listings
        .decide(rex, ID, "1.0.0", Some("macos"), &yes(world, rex).await)
        .await
        .unwrap();
}

/// What ada sees of `version`.
async fn mine(world: &World, ada: &Principal, version: &str) -> VersionView {
    let all = world.listings.uploads(ada, ID).await.unwrap();
    all.into_iter().find(|v| v.version == version).unwrap()
}

fn marketplaces(world: &World) -> Vec<(String, signature::PublicKey)> {
    vec![("notcho".to_owned(), world.signer.public())]
}

fn invalid(field: &'static str) -> impl Fn(&Error) -> bool {
    move |error| matches!(error, Error::Account(accounts::Error::InvalidInput(f, _)) if *f == field)
}

fn internal(error: &Error) -> String {
    match error {
        Error::Account(accounts::Error::Internal(why)) => why.clone(),
        other => panic!("not internal: {other:?}"),
    }
}

// The publish worker: countersigning.

#[tokio::test]
async fn nothing_approved_publishes_nothing() {
    let (world, _, _) = listed().await;
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
}

#[tokio::test]
async fn an_approved_version_is_countersigned_and_published() {
    let (world, ada, rex) = listed().await;
    let uploaded = signed(ID, "1.0.0", &key(1));
    approved(&world, &ada, &rex, &uploaded).await;
    let at = world.clock.now();
    assert_eq!(world.listings.run_publish().await.unwrap(), 1);

    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::Published);
    // The reviewer's note stays.
    assert_eq!(
        view.review.as_ref().unwrap().reason.as_deref(),
        Some("Looks good")
    );
    let found = world.store.version(ID, "1.0.0").await.unwrap().unwrap();
    let hex = &found.sha256["sha256:".len()..];
    assert_eq!(found.blob, format!("p/{ID}/1.0.0/{hex}.notchoplugin"));
    assert_eq!(view.url, Some(format!("{SITE}/{}", found.blob)));
    let bytes = world.blobs.get(&found.blob).await.unwrap().unwrap();
    assert_eq!(view.sha256, hash(&bytes));
    assert_ne!(view.sha256, hash(&uploaded));
    assert_eq!(view.size, bytes.len() as i64);

    // The package verifies with the developer's signature and the marketplace's countersignature.
    let (package, sig) = read_package_file_and_signature(&mut Cursor::new(&bytes)).unwrap();
    let sig = sig.unwrap();
    let verified = signature::verify(&package, &sig, &marketplaces(&world)).unwrap();
    assert_eq!(verified.marketplace.as_deref(), Some("notcho"));
    assert_eq!(verified.developer, key(1).public());
    // Only notcho.sig changed: the other files are as uploaded.
    let (before, before_sig) =
        read_package_file_and_signature(&mut Cursor::new(&uploaded)).unwrap();
    assert_eq!(package.manifest, before.manifest);
    assert_eq!(package.code, before.code);
    let mut original = SignatureFile::parse(&before_sig.unwrap()).unwrap();
    let file = SignatureFile::parse(&sig).unwrap();
    assert_eq!(
        file.countersignature.as_ref().unwrap().key,
        world.signer.public().to_string()
    );
    original.countersignature = file.countersignature.clone();
    assert_eq!(file, original);

    // The log names the signer and the uploaded hash.
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    let last = log.last().unwrap();
    assert_eq!((last.from, last.to), (State::Approved, State::Published));
    assert_eq!(last.actor, SIGNER_ACTOR);
    assert_eq!(last.os, None);
    assert_eq!(last.at, at);
    assert_eq!(
        last.reason,
        Some(format!("countersigned; uploaded as {}", hash(&uploaded)))
    );

    // The public page shows it with its URL; publishing again moves nothing.
    let page = world.listings.listing(ID).await.unwrap();
    assert_eq!(page.versions[0].url, view.url);
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
}

#[tokio::test]
async fn versions_not_yet_approved_have_no_url_and_wait() {
    let (world, ada, _) = listed().await;
    let made = world
        .listings
        .upload(&ada, ID, &signed(ID, "1.0.0", &key(1)))
        .await
        .unwrap();
    assert_eq!(made.url, None);
    world.listings.run_checks().await.unwrap();
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
    let view = world.listings.version(ID, "1.0.0").await.unwrap();
    assert_eq!((view.state, &view.url), (State::InReview, &None));
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json.get("url"), None);
}

#[tokio::test]
async fn a_signer_that_is_down_leaves_the_version_approved_for_the_next_run() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    world.signer.down.store(true, Ordering::SeqCst);
    let error = world.listings.run_publish().await.unwrap_err();
    assert_eq!(
        error,
        Error::Account(accounts::Error::Upstream("kms down".to_owned()))
    );
    assert_eq!(mine(&world, &ada, "1.0.0").await.state, State::Approved);
    world.signer.down.store(false, Ordering::SeqCst);
    assert_eq!(world.listings.run_publish().await.unwrap(), 1);
}

#[tokio::test]
async fn one_failure_doesnt_hold_back_the_rest() {
    let (world, ada, rex) = listed().await;
    // 1.0.0's file can't be countersigned.
    approved_file(&world, "1.0.0", b"not a zip").await;
    approved(&world, &ada, &rex, &signed(ID, "1.1.0", &key(1))).await;
    let error = world.listings.run_publish().await.unwrap_err();
    assert!(internal(&error).starts_with(&format!("{ID} 1.0.0 can't be countersigned: ")));
    assert_eq!(mine(&world, &ada, "1.0.0").await.state, State::Approved);
    assert_eq!(mine(&world, &ada, "1.1.0").await.state, State::Published);
}

/// Records `version` of `ID` as approved with `bytes` as its quarantined file.
async fn approved_file(world: &World, version: &str, bytes: &[u8]) {
    let digest = hash(bytes);
    let blob = format!("quarantine/{}", &digest["sha256:".len()..]);
    world.blobs.put(&blob, bytes).await.unwrap();
    let mut row = record(ID, version, State::Approved, 1);
    row.account_id = world.store.listing(ID).await.unwrap().unwrap().account_id;
    row.sha256 = digest;
    row.blob = blob;
    row.manifest = manifest(ID, version).to_string();
    world.store.insert_version(&row).await.unwrap();
}

#[tokio::test]
async fn a_package_that_cant_be_countersigned_stays_approved() {
    let signed_file = signed(ID, "1.0.0", &key(1));
    let tampered = {
        let (_, sig) = read_package_file_and_signature(&mut Cursor::new(&signed_file)).unwrap();
        zip(&[
            ("notcho.json", &manifest(ID, "1.0.0").to_string()),
            ("index.js", "export default { evil: 1 }"),
            ("notcho.sig", std::str::from_utf8(&sig.unwrap()).unwrap()),
        ])
    };
    let malformed_sig = zip(&[
        ("notcho.json", &manifest(ID, "1.0.0").to_string()),
        ("index.js", "export default {}"),
        ("notcho.sig", "not json"),
    ]);
    for (bytes, why) in [
        (b"not a zip".to_vec(), "not a valid package"),
        (unsigned(&manifest(ID, "1.0.0")), "it isn't signed"),
        (malformed_sig, "notcho.sig"),
        (tampered, "index.js"),
    ] {
        let (world, _, _) = listed().await;
        approved_file(&world, "1.0.0", &bytes).await;
        let error = world.listings.run_publish().await.unwrap_err();
        let message = internal(&error);
        assert!(
            message.starts_with(&format!("{ID} 1.0.0 can't be countersigned: ")),
            "{message}"
        );
        assert!(message.contains(why), "{message}");
        let found = world.store.version(ID, "1.0.0").await.unwrap().unwrap();
        assert_eq!(found.state, State::Approved);
    }
}

#[tokio::test]
async fn a_version_another_worker_published_first_isnt_counted() {
    let store = Arc::new(MemoryStore::default());
    let (world, ada, rex) = listed_in(World::with_store(store.clone())).await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
}

#[tokio::test]
async fn a_database_that_is_down_fails_the_run() {
    let world = World::with_store(Arc::new(BrokenStore));
    assert!(world.listings.run_publish().await.is_err());
    assert!(world.listings.catalog().await.is_err());
    assert!(world.listings.revocations().await.is_err());
    assert!(world.listings.feed(ID).await.is_err());
    assert!(world.listings.download("p/x").await.is_err());
}

#[tokio::test]
async fn a_failing_publish_write_fails_the_run_and_keeps_the_version_approved() {
    let store = Arc::new(MemoryStore::default());
    let (world, ada, rex) = listed_in(World::with_store(store.clone())).await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    store.fail_changes.store(true, Ordering::SeqCst);
    assert!(world.listings.run_publish().await.is_err());
    store.fail_changes.store(false, Ordering::SeqCst);
    assert_eq!(mine(&world, &ada, "1.0.0").await.state, State::Approved);
}

// The publish worker: app builds.

/// The countersigned package of 1.0.0, once published.
async fn published_package(world: &World) -> Vec<u8> {
    let found = world.store.version(ID, "1.0.0").await.unwrap().unwrap();
    world.blobs.get(&found.blob).await.unwrap().unwrap()
}

#[tokio::test]
async fn a_build_bundling_the_countersigned_package_is_published() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_publish().await.unwrap();
    let package = published_package(&world).await;
    let build = app_zip(&package);
    approved_build(&world, &ada, &rex, "Focus.zip", &build).await;
    let at = world.clock.now();
    assert_eq!(world.listings.run_publish().await.unwrap(), 1);

    let view = mine(&world, &ada, "1.0.0").await;
    let built = &view.builds[0];
    assert_eq!(built.state, State::Published);
    let path = format!("a/{ID}/1.0.0/macos/Focus.zip");
    assert_eq!(built.url, Some(format!("{SITE}/{path}")));
    assert_eq!(built.sha256, hash(&build));
    assert_eq!(built.size, build.len() as i64);
    assert_eq!(world.blobs.get(&path).await.unwrap(), Some(build));
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    let last = log.last().unwrap();
    assert_eq!(last.os.as_deref(), Some("macos"));
    assert_eq!(
        (last.to, last.actor.as_str()),
        (State::Published, SIGNER_ACTOR)
    );
    assert_eq!((last.reason.as_deref(), last.at), (None, at));
    // The public page lists it.
    let page = world.listings.listing(ID).await.unwrap();
    assert_eq!(page.versions[0].builds[0].url, built.url);
}

#[tokio::test]
async fn a_build_bundling_the_uploaded_package_is_rejected_once_countersigned() {
    let (world, ada, rex) = listed().await;
    let uploaded = signed(ID, "1.0.0", &key(1));
    approved(&world, &ada, &rex, &uploaded).await;
    // Built before the version was published, so with the package as uploaded.
    approved_build(&world, &ada, &rex, "Focus.zip", &app_zip(&uploaded)).await;
    world.mailer.notices.lock().unwrap().clear();
    // The version is published first, then its build is checked against the countersigned package.
    assert_eq!(world.listings.run_publish().await.unwrap(), 2);
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::Published);
    let built = &view.builds[0];
    assert_eq!((built.state, built.url.as_deref()), (State::Rejected, None));
    let why = format!(
        "bundle: com.example.focus-1.0.0.notchoplugin isn't {}, the package of 1.0.0; build the \
         app again with the published package",
        view.sha256
    );
    assert_eq!(built.review.as_ref().unwrap().reason, Some(why.clone()));
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    assert_eq!(log.last().unwrap().actor, SIGNER_ACTOR);
    // Its developer hears why (NOT-553).
    let notices = world.mailer.notices.lock().unwrap().clone();
    let rejected = notices.last().unwrap();
    assert_eq!(
        (
            rejected.0.as_str(),
            rejected.1.as_str(),
            rejected.2.as_str()
        ),
        (
            "ada@example.com",
            "the macos build of com.example.focus 1.0.0 was rejected",
            format!(
                "The publishing step rejected the macos build of com.example.focus 1.0.0 on the \
                 notcho marketplace.\n\nWhy: {why}"
            )
            .as_str()
        )
    );
}

#[tokio::test]
async fn a_disk_image_is_published_without_looking_inside() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    approved_build(&world, &ada, &rex, "Focus.dmg", b"a disk image").await;
    assert_eq!(world.listings.run_publish().await.unwrap(), 2);
    let built = &mine(&world, &ada, "1.0.0").await.builds[0];
    assert_eq!(built.state, State::Published);
    let path = format!("a/{ID}/1.0.0/macos/Focus.dmg");
    assert_eq!(
        world.blobs.get(&path).await.unwrap().unwrap(),
        b"a disk image"
    );
}

#[tokio::test]
async fn a_build_waits_until_its_version_is_published() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    approved_build(&world, &ada, &rex, "Focus.dmg", b"a disk image").await;
    world.signer.down.store(true, Ordering::SeqCst);
    assert!(world.listings.run_publish().await.is_err());
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::Approved);
    assert_eq!(view.builds[0].state, State::Approved);
}

#[tokio::test]
async fn an_approved_build_of_a_pulled_version_is_rejected() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_publish().await.unwrap();
    approved_build(&world, &ada, &rex, "Focus.dmg", b"a disk image").await;
    let pulled = Move {
        listing_id: ID.to_owned(),
        version: "1.0.0".to_owned(),
        os: None,
        from: State::Published,
        to: State::Pulled,
        actor: "ada".to_owned(),
        reason: Some("a bug".to_owned()),
        at: 1,
    };
    assert!(world.store.transition(&pulled, None).await.unwrap());
    world.mailer.notices.lock().unwrap().clear();
    assert_eq!(world.listings.run_publish().await.unwrap(), 1);
    let built = &mine(&world, &ada, "1.0.0").await.builds[0];
    assert_eq!((built.state, built.url.as_deref()), (State::Rejected, None));
    assert_eq!(
        built.review.as_ref().unwrap().reason.as_deref(),
        Some("its version is pulled")
    );
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    assert_eq!(log.last().unwrap().actor, SIGNER_ACTOR);
    // Its developer hears why (NOT-553).
    let notices = world.mailer.notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 1);
    assert_eq!(
        notices[0].1,
        "the macos build of com.example.focus 1.0.0 was rejected"
    );
    assert!(notices[0].2.ends_with("Why: its version is pulled"));
    // Rejected, it isn't read again, nor mailed again.
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
    assert_eq!(world.mailer.notices.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_approved_upload_whose_file_is_gone_is_rejected_and_mailed() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    approved_build(&world, &ada, &rex, "Focus.dmg", b"a disk image").await;
    let package = world
        .store
        .version(ID, "1.0.0")
        .await
        .unwrap()
        .unwrap()
        .blob;
    world.blobs.files.lock().unwrap().remove(&package);
    world.mailer.notices.lock().unwrap().clear();
    // The version is rejected, then its build with it.
    assert_eq!(world.listings.run_publish().await.unwrap(), 2);
    let rejected = mine(&world, &ada, "1.0.0").await;
    assert_eq!((rejected.state, rejected.url), (State::Rejected, None));
    assert_eq!(
        rejected.review.unwrap().reason.as_deref(),
        Some("the uploaded file is missing; upload it again")
    );
    let built = &rejected.builds[0];
    assert_eq!(built.state, State::Rejected);
    assert_eq!(
        built.review.as_ref().unwrap().reason.as_deref(),
        Some("its version is rejected")
    );
    // Rejected, neither is read again.
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
    let log = world.store.log(ID, "1.0.0").await.unwrap();
    assert_eq!(log.last().unwrap().actor, SIGNER_ACTOR);
    // The developer hears of each (NOT-553).
    let notices = world.mailer.notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 2);
    assert_eq!(
        notices[1].1,
        "the macos build of com.example.focus 1.0.0 was rejected"
    );
    assert!(notices[1].2.ends_with("Why: its version is rejected"));
    assert_eq!(
        (
            notices[0].0.as_str(),
            notices[0].1.as_str(),
            notices[0].2.as_str()
        ),
        (
            "ada@example.com",
            "com.example.focus 1.0.0 was rejected",
            "The publishing step rejected com.example.focus 1.0.0 on the notcho marketplace.\n\n\
             Why: the uploaded file is missing; upload it again"
        )
    );
}

#[tokio::test]
async fn a_lost_rejection_of_a_missing_file_mails_nothing() {
    let store = Arc::new(MemoryStore::default());
    let (world, ada, rex) = listed_in(World::with_store(store.clone())).await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    let package = world
        .store
        .version(ID, "1.0.0")
        .await
        .unwrap()
        .unwrap()
        .blob;
    world.blobs.files.lock().unwrap().remove(&package);
    world.mailer.notices.lock().unwrap().clear();
    // Another instance rejected it first.
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
    assert!(world.mailer.notices.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_approved_build_whose_file_is_gone_is_rejected_and_mailed() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_publish().await.unwrap();
    approved_build(&world, &ada, &rex, "Focus.dmg", b"a disk image").await;
    let blob = world.store.builds(ID).await.unwrap()[0].blob.clone();
    world.blobs.files.lock().unwrap().remove(&blob);
    world.mailer.notices.lock().unwrap().clear();
    assert_eq!(world.listings.run_publish().await.unwrap(), 1);
    let view = mine(&world, &ada, "1.0.0").await;
    assert_eq!(view.state, State::Published);
    let built = &view.builds[0];
    assert_eq!((built.state, built.url.as_deref()), (State::Rejected, None));
    assert_eq!(
        built.review.as_ref().unwrap().reason.as_deref(),
        Some("the uploaded file is missing; upload it again")
    );
    let notices = world.mailer.notices.lock().unwrap().clone();
    assert_eq!(
        notices[0].1,
        "the macos build of com.example.focus 1.0.0 was rejected"
    );
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
}

#[tokio::test]
async fn an_approved_upload_stays_approved_while_the_blob_store_is_down() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    world.blobs.down.store(true, Ordering::SeqCst);
    assert!(world.listings.run_publish().await.is_err());
    assert_eq!(mine(&world, &ada, "1.0.0").await.state, State::Approved);
    world.blobs.down.store(false, Ordering::SeqCst);
    world.listings.run_publish().await.unwrap();
    approved_build(&world, &ada, &rex, "Focus.dmg", b"a disk image").await;
    world.blobs.down.store(true, Ordering::SeqCst);
    assert!(world.listings.run_publish().await.is_err());
    world.blobs.down.store(false, Ordering::SeqCst);
    assert_eq!(
        mine(&world, &ada, "1.0.0").await.builds[0].state,
        State::Approved
    );
    assert_eq!(world.listings.run_publish().await.unwrap(), 1);
}

// The signed catalog.

/// Publishes each of `versions` of listing `id` (signed by key 1), owned by ada.
async fn published(world: &World, ada: &Principal, rex: &Principal, id: &str, versions: &[&str]) {
    for version in versions {
        let made = world
            .listings
            .upload(ada, id, &signed(id, version, &key(1)))
            .await
            .unwrap();
        world.clock.advance(1);
        world.listings.run_checks().await.unwrap();
        world
            .listings
            .decide(rex, id, &made.version, None, &yes(world, rex).await)
            .await
            .unwrap();
    }
    world.listings.run_publish().await.unwrap();
}

fn now(world: &World) -> std::time::SystemTime {
    UNIX_EPOCH + Duration::from_secs(world.clock.now() as u64)
}

#[tokio::test]
async fn the_catalog_lists_each_plugins_newest_published_version_signed() {
    let (world, ada, rex) = listed().await;
    published(&world, &ada, &rex, ID, &["1.0.0", "1.2.0"]).await;
    // 1.3.0 waits for review.
    world
        .listings
        .upload(&ada, ID, &signed(ID, "1.3.0", &key(1)))
        .await
        .unwrap();
    let app = "com.example.app";
    world
        .listings
        .put_listing(&ada, app, &input(Kind::App))
        .await
        .unwrap();
    published(&world, &ada, &rex, app, &["1.0.0"]).await;
    let alarm = "com.example.alarm";
    let mut plugin = input(Kind::Plugin);
    plugin.name = "Alarm".to_owned();
    world
        .listings
        .put_listing(&ada, alarm, &plugin)
        .await
        .unwrap();
    published(&world, &ada, &rex, alarm, &["2.0.0"]).await;

    let file = world.catalog_file().await;
    let parsed = CatalogFile::parse(file.to_json().as_bytes()).unwrap();
    let catalog = parsed.verify(&marketplaces(&world), now(&world)).unwrap();
    assert_eq!(catalog.marketplace, "notcho");
    let expires = world.clock.now() as u64 + CATALOG_DAYS * 86_400;
    assert_eq!(catalog.expires, expires);
    // Standalone-app-only listings aren't in it; listings by name.
    let ids: Vec<(&str, &str)> = catalog
        .listings
        .iter()
        .map(|l| (l.id.as_str(), l.release.version.as_str()))
        .collect();
    assert_eq!(ids, [(alarm, "2.0.0"), (ID, "1.2.0")]);
    let focus = &catalog.listings[1];
    let row = world.store.version(ID, "1.2.0").await.unwrap().unwrap();
    assert_eq!(focus.developer, key(1).public().fingerprint());
    assert_eq!(
        focus.release,
        Release {
            version: "1.2.0".to_owned(),
            notcho: "^1.0.0".to_owned(),
            url: format!("{SITE}/{}", row.blob),
            sha256: row.sha256,
            size: row.size as u64,
        }
    );
    // It stops being trusted a week on.
    world.clock.advance((CATALOG_DAYS * 86_400) as i64);
    assert!(parsed.verify(&marketplaces(&world), now(&world)).is_err());
}

#[tokio::test]
async fn a_delisted_listing_leaves_the_catalog() {
    let (world, ada, rex) = listed().await;
    published(&world, &ada, &rex, ID, &["1.0.0"]).await;
    let delist = TakedownInput {
        action: Action::Delist,
        listing: ID.to_owned(),
        review: None,
        reason: "malware".to_owned(),
        code: world.fresh_code(&rex).await,
    };
    world.community.take_down(&rex, &delist).await.unwrap();
    let file = world.catalog_file().await;
    let catalog = file.verify(&marketplaces(&world), now(&world)).unwrap();
    assert!(catalog.listings.is_empty());
}

/// `account`'s rating of `ID`, hidden when `hidden`.
fn rating(account: &str, stars: i32, hidden: bool) -> Rating {
    Rating {
        id: format!("r-{account}"),
        listing_id: ID.to_owned(),
        account_id: account.to_owned(),
        stars,
        text: String::new(),
        reply: None,
        replied_at: None,
        hidden_at: hidden.then_some(1),
        created_at: 1,
        updated_at: 1,
    }
}

#[tokio::test]
async fn the_catalog_carries_what_the_in_app_store_shows() {
    let (world, ada, rex) = listed().await;
    let mut details = input(Kind::Both);
    details.categories = vec!["productivity".to_owned(), "focus".to_owned()];
    world
        .listings
        .put_listing(&ada, ID, &details)
        .await
        .unwrap();
    world.verify_domain(&ada.account.id, "example.com").await;
    let mut asks = manifest(ID, "1.0.0");
    asks["permissions"] = serde_json::json!(["storage", "openUrl"]);
    approved(&world, &ada, &rex, &signed_with(&asks, &key(1), vec![])).await;
    world.listings.run_publish().await.unwrap();
    // A hidden rating doesn't count.
    for (account, stars, hidden) in [("a", 4, false), ("b", 5, false), ("c", 1, true)] {
        world
            .store
            .put_rating(&rating(account, stars, hidden))
            .await
            .unwrap();
    }

    let file = world.catalog_file().await;
    // As the in-app store reads it.
    let shelf = Shelf::read(
        file.to_json().as_bytes(),
        &marketplaces(&world),
        now(&world),
    )
    .unwrap();
    let [listing] = shelf.listings.as_slice() else {
        panic!("{:?}", shelf.listings);
    };
    assert_eq!(listing.listing.id, ID);
    assert_eq!(listing.listing.release.version, "1.0.0");
    assert_eq!(
        (
            listing.name.as_deref(),
            listing.summary.as_deref(),
            listing.category.as_deref(),
            listing.domain.as_deref(),
            listing.rating,
        ),
        (
            Some("Focus"),
            Some("Keeps you on task"),
            Some("productivity"),
            Some("example.com"),
            Some(4.5)
        )
    );
    assert_eq!(listing.permissions, ["storage", "openUrl"]);
}

#[tokio::test]
async fn the_catalog_leaves_out_store_fields_a_listing_lacks() {
    let (world, ada, rex) = listed().await;
    // A domain the account hasn't verified isn't shown.
    world
        .store
        .set_domain(&ada.account.id, "example.com", "t")
        .await
        .unwrap();
    published(&world, &ada, &rex, ID, &["1.0.0"]).await;
    let file = world.catalog_file().await;
    let entry = &file.catalog["listings"][0];
    for absent in ["category", "domain", "rating"] {
        assert!(entry.get(absent).is_none(), "{absent}: {entry}");
    }
    assert_eq!(entry["permissions"], serde_json::json!([]));
    let shelf = Shelf::read(
        file.to_json().as_bytes(),
        &marketplaces(&world),
        now(&world),
    )
    .unwrap();
    let listing = &shelf.listings[0];
    assert_eq!(
        (&listing.category, &listing.domain, listing.rating),
        (&None, &None, None)
    );
    assert_eq!(listing.name.as_deref(), Some("Focus"));
}

#[tokio::test]
async fn the_catalog_skips_versions_it_cant_list() {
    let (world, _, _) = listed().await;
    // A published version whose manifest doesn't read.
    let mut odd = record(ID, "1.0.0", State::Published, 1);
    odd.account_id = world.store.listing(ID).await.unwrap().unwrap().account_id;
    world.store.insert_version(&odd).await.unwrap();
    let file = world.catalog_file().await;
    let catalog = file.verify(&marketplaces(&world), now(&world)).unwrap();
    assert!(catalog.listings.is_empty());
}

#[tokio::test]
async fn a_signer_that_is_down_fails_the_catalog() {
    let (world, _, _) = listed().await;
    world.signer.down.store(true, Ordering::SeqCst);
    assert_eq!(
        world.listings.catalog().await,
        Err(Error::Account(accounts::Error::Upstream(
            "kms down".to_owned()
        )))
    );
}

// Version blocks and the revocation list.

fn blocking(versions: &str, reason: &str) -> BlockInput {
    BlockInput {
        versions: versions.to_owned(),
        reason: reason.to_owned(),
        code: None,
    }
}

/// `input` with a fresh TOTP code of `who`'s.
async fn coded(world: &World, who: &Principal, mut input: BlockInput) -> BlockInput {
    input.code = world.fresh_code(who).await;
    input
}

#[tokio::test]
async fn a_reviewer_blocks_versions_and_the_list_and_catalog_follow() {
    let (world, ada, rex) = listed().await;
    published(&world, &ada, &rex, ID, &["1.0.0", "1.1.0"]).await;
    assert_eq!(
        world.listings.revocations().await.unwrap(),
        RevocationList {
            v: 1,
            ..RevocationList::default()
        }
    );

    let input = coded(&world, &rex, blocking(" 1.1.0 ", " malware ")).await;
    let at = world.clock.now();
    let made = world.listings.block(&rex, ID, &input).await.unwrap();
    assert_eq!((made.id, made.at, made.events.len()), (1, at, 0));
    let block = made.block;
    assert_eq!(
        (
            block.plugin.as_str(),
            block.versions.as_str(),
            block.reason.as_str()
        ),
        (ID, "1.1.0", "malware")
    );
    assert!(block.verify_by(&world.signer.public()));
    let kept = world.store.blocks().await.unwrap();
    assert_eq!(kept[0].block, block);
    assert_eq!(
        (kept[0].actor.as_str(), kept[0].at),
        (rex.account.id.as_str(), at)
    );

    // The list carries it, as hosts read it.
    let list = world.listings.revocations().await.unwrap();
    let json = serde_json::to_string(&list).unwrap();
    let read = RevocationList::parse(json.as_bytes()).unwrap();
    assert_eq!(read.blocks, [block]);
    // The catalog falls back to the newest version not blocked; with every version blocked the
    // plugin leaves it.
    let catalog = world.catalog_file().await;
    let catalog = catalog.verify(&marketplaces(&world), now(&world)).unwrap();
    assert_eq!(catalog.listings[0].release.version, "1.0.0");
    world
        .listings
        .block(
            &rex,
            ID,
            &coded(&world, &rex, blocking("*", "stolen key")).await,
        )
        .await
        .unwrap();
    let catalog = world.catalog_file().await;
    let catalog = catalog.verify(&marketplaces(&world), now(&world)).unwrap();
    assert!(catalog.listings.is_empty());
    assert_eq!(world.listings.revocations().await.unwrap().blocks.len(), 2);
}

#[tokio::test]
async fn only_another_accounts_reviewer_blocks() {
    let (world, ada, rex) = listed().await;
    let error = world
        .listings
        .block(
            &ada,
            ID,
            &coded(&world, &ada, blocking("1.0.0", "malware")).await,
        )
        .await
        .unwrap_err();
    assert_eq!(error, Error::Account(accounts::Error::Forbidden));
    let error = world
        .listings
        .block(
            &rex,
            "com.example.none",
            &coded(&world, &rex, blocking("1.0.0", "malware")).await,
        )
        .await
        .unwrap_err();
    assert_eq!(error, Error::Account(accounts::Error::NotFound));
    assert!(world.store.blocks().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_block_needs_a_range_and_a_reason() {
    let (world, _, rex) = listed().await;
    for (input, field) in [
        (blocking("", "malware"), "versions"),
        (blocking("not a range", "malware"), "versions"),
        (blocking("1.0.0", "  "), "reason"),
        (blocking("1.0.0", &"x".repeat(1001)), "reason"),
    ] {
        let input = coded(&world, &rex, input).await;
        let error = world.listings.block(&rex, ID, &input).await.unwrap_err();
        assert!(invalid(field)(&error), "{error:?}");
    }
    assert!(world.store.blocks().await.unwrap().is_empty());
    let longest = "é".repeat(1000);
    let block = world
        .listings
        .block(
            &rex,
            ID,
            &coded(&world, &rex, blocking("^1.0.0", &longest)).await,
        )
        .await
        .unwrap();
    assert_eq!(block.block.reason, longest);
}

#[tokio::test]
async fn a_signer_that_is_down_blocks_nothing() {
    let (world, _, rex) = listed().await;
    world.signer.down.store(true, Ordering::SeqCst);
    let error = world
        .listings
        .block(
            &rex,
            ID,
            &coded(&world, &rex, blocking("1.0.0", "malware")).await,
        )
        .await
        .unwrap_err();
    assert_eq!(
        error,
        Error::Account(accounts::Error::Upstream("kms down".to_owned()))
    );
    assert!(world.store.blocks().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_build_of_a_blocked_version_waits_until_the_block_is_lifted() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_publish().await.unwrap();
    let blocked = world
        .listings
        .block(
            &rex,
            ID,
            &coded(&world, &rex, blocking("1.0.0", "malware")).await,
        )
        .await
        .unwrap();
    approved_build(&world, &ada, &rex, "Focus.dmg", b"a disk image").await;
    assert_eq!(world.listings.run_publish().await.unwrap(), 0);
    let built = &mine(&world, &ada, "1.0.0").await.builds[0];
    assert_eq!((built.state, built.url.as_deref()), (State::Approved, None));
    let path = format!("a/{ID}/1.0.0/macos/Focus.dmg");
    assert_eq!(world.blobs.get(&path).await.unwrap(), None);
    // Lifted, the block stops applying.
    let sam = world.reviewer("sam@example.com").await;
    let code = world.fresh_code(&sam).await;
    world
        .listings
        .act_on_block(
            &sam,
            ID,
            blocked.id,
            BlockAction::Lift,
            "a false alarm",
            code.as_deref(),
        )
        .await
        .unwrap();
    assert_eq!(world.listings.run_publish().await.unwrap(), 1);
    let built = &mine(&world, &ada, "1.0.0").await.builds[0];
    assert_eq!(built.state, State::Published);
}

// Update feeds.

fn release(version: &str) -> Release {
    Release {
        version: version.to_owned(),
        notcho: "^1.0.0".to_owned(),
        url: format!("{SITE}/p/{ID}/{version}/x.notchoplugin"),
        sha256: format!("sha256:{}", "a".repeat(64)),
        size: 100,
    }
}

/// A feed of `ID` at 1.0.0 signed by `signer`, expiring a day from now.
fn feed_by(world: &World, plugin: &str, signer: u8) -> notcho_core::feed::FeedFile {
    let expires = world.clock.now() as u64 + 86_400;
    sign_feed(plugin, &[release("1.0.0")], expires, &key(signer))
}

#[tokio::test]
async fn a_feed_listing_a_pulled_version_isn_t_served_nor_taken() {
    // Its developer signed it, so the marketplace can't leave the version out: hosts get no feed
    // until the developer signs one without it, rather than a version whose files are gone.
    let (world, ada, rex) = listed().await;
    published(&world, &ada, &rex, ID, &["1.0.0", "1.1.0"]).await;
    let expires = world.clock.now() as u64 + 86_400;
    let both = sign_feed(ID, &[release("1.0.0"), release("1.1.0")], expires, &key(1)).to_json();
    world
        .listings
        .put_feed(&ada, ID, both.as_bytes())
        .await
        .unwrap();
    let why = notcho_marketplace::listings::PullInput {
        reason: "broke settings".to_owned(),
        code: None,
    };
    world.listings.pull(&ada, ID, "1.1.0", &why).await.unwrap();
    let gone = Err(Error::Account(accounts::Error::NotFound));
    assert_eq!(world.listings.feed(ID).await, gone);
    assert_eq!(
        world.listings.put_feed(&ada, ID, both.as_bytes()).await,
        Err(Error::InvalidFeed(
            "it lists 1.1.0, which was pulled: sign one for a published version, e.g. with \
             notcho publish --feed <version>"
                .to_owned()
        ))
    );
    let older = feed_by(&world, ID, 1).to_json();
    world
        .listings
        .put_feed(&ada, ID, older.as_bytes())
        .await
        .unwrap();
    assert_eq!(world.listings.feed(ID).await.unwrap(), older);
}

#[tokio::test]
async fn a_feed_signed_by_a_linked_key_is_served_as_sent() {
    let (world, ada, _) = listed().await;
    assert_eq!(
        world.listings.feed(ID).await,
        Err(Error::Account(accounts::Error::NotFound))
    );
    let text = feed_by(&world, ID, 1).to_json();
    world
        .listings
        .put_feed(&ada, ID, text.as_bytes())
        .await
        .unwrap();
    assert_eq!(world.listings.feed(ID).await.unwrap(), text);
    // A later one replaces it.
    let expires = world.clock.now() as u64 + 2 * 86_400;
    let later = sign_feed(ID, &[release("1.0.0"), release("1.1.0")], expires, &key(1)).to_json();
    world
        .listings
        .put_feed(&ada, ID, later.as_bytes())
        .await
        .unwrap();
    assert_eq!(world.listings.feed(ID).await.unwrap(), later);
}

#[tokio::test]
async fn a_feed_signed_by_a_key_rotated_from_a_linked_one_is_taken() {
    let (world, ada, _) = listed().await;
    let mut feed = feed_by(&world, ID, 2);
    feed.rotations = vec![rotate(&key(1), &key(2).public())];
    let text = feed.to_json();
    world
        .listings
        .put_feed(&ada, ID, text.as_bytes())
        .await
        .unwrap();
    assert_eq!(world.listings.feed(ID).await.unwrap(), text);
}

#[tokio::test]
async fn a_feed_signed_by_an_unlinked_key_is_refused() {
    let (world, ada, _) = listed().await;
    let text = feed_by(&world, ID, 2).to_json();
    let error = world
        .listings
        .put_feed(&ada, ID, text.as_bytes())
        .await
        .unwrap_err();
    assert_eq!(error, Error::KeyNotLinked);
    assert!(world.listings.feed(ID).await.is_err());
}

#[tokio::test]
async fn a_feed_that_doesnt_check_is_refused_with_why() {
    let (world, ada, _) = listed().await;
    let mut forged = feed_by(&world, ID, 1);
    forged.feed["expires"] = serde_json::json!(world.clock.now() as u64 + 99_999);
    let past = world.clock.now() as u64;
    let expired = sign_feed(ID, &[release("1.0.0")], past, &key(1));
    let mut bad_release = release("1.0.0");
    bad_release.url = "http://example.com/x".to_owned();
    let expires = world.clock.now() as u64 + 86_400;
    let unreadable = sign_feed(ID, &[bad_release], expires, &key(1));
    for (bytes, why) in [
        (b"not json".to_vec(), "not valid"),
        (
            feed_by(&world, "com.example.other", 1)
                .to_json()
                .into_bytes(),
            "com.example.other",
        ),
        (forged.to_json().into_bytes(), "signature"),
        (expired.to_json().into_bytes(), "expired"),
        (unreadable.to_json().into_bytes(), "https"),
        (vec![b' '; 256 * 1024 + 1], "over 256 KB"),
    ] {
        let error = world.listings.put_feed(&ada, ID, &bytes).await.unwrap_err();
        let Error::InvalidFeed(message) = &error else {
            panic!("{error:?}");
        };
        assert!(message.contains(why), "{why}: {message}");
        assert_eq!(error.code(), "invalid_feed");
        assert_eq!(error.message(), format!("the feed was refused: {message}"));
    }
    assert!(world.listings.feed(ID).await.is_err());
}

#[tokio::test]
async fn only_the_owner_puts_a_feed() {
    let (world, _, _) = listed().await;
    let bob = world.publisher("bob@example.com", &key(3)).await;
    let text = feed_by(&world, ID, 3).to_json();
    let error = world
        .listings
        .put_feed(&bob, ID, text.as_bytes())
        .await
        .unwrap_err();
    assert_eq!(error, Error::Account(accounts::Error::Forbidden));
}

// The published files.

#[tokio::test]
async fn published_files_download_and_nothing_else_does() {
    let (world, ada, rex) = listed().await;
    approved(&world, &ada, &rex, &signed(ID, "1.0.0", &key(1))).await;
    world.listings.run_publish().await.unwrap();
    let found = world.store.version(ID, "1.0.0").await.unwrap().unwrap();
    let bytes = world.listings.download(&found.blob).await.unwrap();
    assert_eq!(hash(&bytes), found.sha256);
    // A published version's paths: its listing, its version, then anything.
    let build = format!("a/{ID}/1.0.0/macos/F_o-o+b.1.zip");
    world.blobs.put(&build, b"app").await.unwrap();
    assert_eq!(world.listings.download(&build).await.unwrap(), b"app");
    let other = format!("p/{ID}/1.0.0/x");
    for path in [
        "quarantine/abc",
        "p",
        "p/",
        "p//x",
        "p/./x",
        "p/../quarantine/abc",
        "a/x/..",
        "p/x%2e",
        "p/x\\y",
        "x/p/x",
        // A published version's path that steps out of it, or has an empty segment.
        &format!("p/{ID}/1.0.0/../../../quarantine/abc"),
        &format!("p/{ID}/1.0.0/./x"),
        &format!("p/{ID}/1.0.0//x"),
        &format!("a/{ID}/1.0.0/macos/%2e%2e"),
        // No version, or one that isn't published.
        "p/x",
        &format!("p/{ID}"),
        &format!("p/{ID}/2.0.0/x"),
        "p/com.example.none/1.0.0/x",
    ] {
        // Even a file the blob store holds there.
        world.blobs.put(path, b"x").await.unwrap();
        assert_eq!(
            world.listings.download(path).await,
            Err(Error::Account(accounts::Error::NotFound)),
            "{path}"
        );
    }
    assert_eq!(
        world.listings.download(&other).await,
        Err(Error::Account(accounts::Error::NotFound)),
        "not stored"
    );
    world.blobs.put(&other, b"x").await.unwrap();
    assert_eq!(world.listings.download(&other).await.unwrap(), b"x");
    world.blobs.down.store(true, Ordering::SeqCst);
    assert!(matches!(
        world.listings.download(&other).await,
        Err(Error::Account(accounts::Error::Upstream(_)))
    ));
}

#[tokio::test]
async fn a_delisted_listings_feed_and_files_are_gone() {
    let (world, ada, rex) = listed().await;
    published(&world, &ada, &rex, ID, &["1.0.0"]).await;
    let text = feed_by(&world, ID, 1).to_json();
    world
        .listings
        .put_feed(&ada, ID, text.as_bytes())
        .await
        .unwrap();
    let package = world
        .store
        .version(ID, "1.0.0")
        .await
        .unwrap()
        .unwrap()
        .blob;
    let build = format!("a/{ID}/1.0.0/macos/Focus.zip");
    world.blobs.put(&build, b"app").await.unwrap();
    let other = "com.example.other";
    world
        .listings
        .put_listing(&ada, other, &input(Kind::Plugin))
        .await
        .unwrap();
    published(&world, &ada, &rex, other, &["1.0.0"]).await;
    let other_package = world
        .store
        .version(other, "1.0.0")
        .await
        .unwrap()
        .unwrap()
        .blob;
    assert!(world.listings.download(&package).await.is_ok());
    let delist = TakedownInput {
        action: Action::Delist,
        listing: ID.to_owned(),
        review: None,
        reason: "malware".to_owned(),
        code: world.fresh_code(&rex).await,
    };
    world.community.take_down(&rex, &delist).await.unwrap();
    let gone = Error::Account(accounts::Error::NotFound);
    assert_eq!(world.listings.feed(ID).await, Err(gone.clone()));
    assert_eq!(world.listings.download(&package).await, Err(gone.clone()));
    assert_eq!(world.listings.download(&build).await, Err(gone));
    // Its developer can't put a feed back.
    assert_eq!(
        world.listings.put_feed(&ada, ID, text.as_bytes()).await,
        Err(Error::Delisted)
    );
    // Nor upload a new version or build.
    let newer = signed(ID, "1.1.0", &key(1));
    assert_eq!(
        world.listings.upload(&ada, ID, &newer).await,
        Err(Error::Delisted)
    );
    let build = world
        .listings
        .upload_build(&ada, ID, "1.0.0", "windows", "Focus.zip", b"app")
        .await;
    assert_eq!(build, Err(Error::Delisted));
    // Other listings' files still download, and the catalog leaves it out.
    assert!(world.listings.download(&other_package).await.is_ok());
    let catalog = world.catalog_file().await;
    let catalog = catalog.verify(&marketplaces(&world), now(&world)).unwrap();
    let ids: Vec<_> = catalog.listings.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, [other]);
}

#[tokio::test]
async fn a_rotated_key_upload_still_publishes() {
    // A package signed by key 2 with a rotation from linked key 1 publishes like any other.
    let (world, ada, rex) = listed().await;
    let package = signed_with(
        &manifest(ID, "1.0.0"),
        &key(2),
        vec![rotate(&key(1), &key(2).public())],
    );
    approved(&world, &ada, &rex, &package).await;
    assert_eq!(world.listings.run_publish().await.unwrap(), 1);
    let bytes = published_package(&world).await;
    let (package, sig) = read_package_file_and_signature(&mut Cursor::new(&bytes)).unwrap();
    let verified = signature::verify(&package, &sig.unwrap(), &marketplaces(&world)).unwrap();
    assert_eq!(verified.chain, [key(1).public(), key(2).public()]);
}
