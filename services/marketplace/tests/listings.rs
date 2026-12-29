//! Listings, uploads and versions (ADR 0032 §2, §4, §7, §11) on the fakes.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use notcho_core::package::read_package_file_and_signature;
use notcho_core::signature::{hash, rotate};
use notcho_marketplace::accounts::{self, Principal};
use notcho_marketplace::listings::{
    AppBuild, Error, Kind, ListingInput, MAX_BUILD, MAX_PACKAGE, Move, Search, State, newer,
};
use notcho_marketplace::ports::Clock;
use serde_json::json;
use support::listing_contract::version as record;
use support::packages::{key, manifest, signed, signed_with, unsigned, zip};
use support::{BrokenStore, MemoryStore, World};

const ID: &str = "com.example.focus";

fn input(kind: Kind) -> ListingInput {
    ListingInput {
        kind,
        name: "Focus".to_owned(),
        summary: "Keeps you on task".to_owned(),
        description: "Long text.\nTwo lines.".to_owned(),
        categories: vec!["focus".to_owned(), "timers".to_owned()],
        homepage: Some("https://example.com".to_owned()),
        source: Some("https://example.com/src".to_owned()),
        support: Some("https://example.com/help".to_owned()),
        icon: Some("https://example.com/icon.png".to_owned()),
        screenshots: vec!["https://example.com/1.png".to_owned()],
    }
}

fn account_error(error: accounts::Error) -> Error {
    Error::Account(error)
}

fn invalid(field: &'static str) -> impl Fn(Error) -> bool {
    move |error| matches!(error, Error::Account(accounts::Error::InvalidInput(f, _)) if f == field)
}

/// A world with a publisher (key 1 linked) who listed `ID` as `kind`.
async fn listed(kind: Kind) -> (World, Principal) {
    let world = World::new();
    let ada = world.publisher("ada@example.com", &key(1)).await;
    world
        .listings
        .put_listing(&ada, ID, &input(kind))
        .await
        .unwrap();
    (world, ada)
}

// Creating and editing a listing.

#[tokio::test]
async fn a_listing_claims_its_id() {
    let world = World::new();
    let ada = world.publisher("ada@example.com", &key(1)).await;
    let view = world
        .listings
        .put_listing(&ada, ID, &input(Kind::Both))
        .await
        .unwrap();
    assert_eq!(view.id, ID);
    assert_eq!(view.kind, Kind::Both);
    assert_eq!(view.name, "Focus");
    assert_eq!(view.summary, "Keeps you on task");
    assert_eq!(view.description, "Long text.\nTwo lines.");
    assert_eq!(view.categories, ["focus", "timers"]);
    assert_eq!(view.homepage.as_deref(), Some("https://example.com"));
    assert_eq!(view.source.as_deref(), Some("https://example.com/src"));
    assert_eq!(view.support.as_deref(), Some("https://example.com/help"));
    assert_eq!(view.icon.as_deref(), Some("https://example.com/icon.png"));
    assert_eq!(view.screenshots, ["https://example.com/1.png"]);
    assert!(view.versions.is_empty());
    let stored = world.store.listing(ID).await.unwrap().unwrap();
    assert_eq!(stored.account_id, ada.account.id);
    assert_eq!(stored.created_at, world.clock.now());
    assert_eq!(stored.updated_at, stored.created_at);
}

#[tokio::test]
async fn the_owner_edits_a_listing() {
    let (world, ada) = listed(Kind::Plugin).await;
    let created = world.store.listing(ID).await.unwrap().unwrap().created_at;
    world.clock.advance(100);
    let mut change = input(Kind::App);
    change.name = "Focus Pro".to_owned();
    change.homepage = None;
    change.screenshots = vec![];
    let view = world.listings.put_listing(&ada, ID, &change).await.unwrap();
    assert_eq!(view.kind, Kind::App);
    assert_eq!(view.name, "Focus Pro");
    assert_eq!(view.homepage, None);
    let stored = world.store.listing(ID).await.unwrap().unwrap();
    assert_eq!(stored.created_at, created);
    assert_eq!(stored.updated_at, created + 100);
}

#[tokio::test]
async fn an_id_another_account_listed_is_taken() {
    let (world, _) = listed(Kind::Plugin).await;
    let bob = world.publisher("bob@example.com", &key(2)).await;
    assert_eq!(
        world
            .listings
            .put_listing(&bob, ID, &input(Kind::Plugin))
            .await,
        Err(Error::IdTaken)
    );
    assert_eq!(
        world.listings.listing(ID).await.unwrap().name,
        "Focus",
        "unchanged"
    );
}

#[tokio::test]
async fn a_claim_lost_to_another_request_is_taken() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    let ada = world.publisher("ada@example.com", &key(1)).await;
    let bob = world.publisher("bob@example.com", &key(2)).await;
    world
        .listings
        .put_listing(&ada, ID, &input(Kind::Plugin))
        .await
        .unwrap();
    store.hide_listings.store(true, Ordering::SeqCst);
    assert_eq!(
        world
            .listings
            .put_listing(&bob, ID, &input(Kind::Plugin))
            .await,
        Err(Error::IdTaken)
    );
}

#[tokio::test]
async fn an_id_must_read() {
    let world = World::new();
    let ada = world.publisher("ada@example.com", &key(1)).await;
    for id in ["Focus", "com.example", "dev.notchonotcho.focus"] {
        let result = world
            .listings
            .put_listing(&ada, id, &input(Kind::Plugin))
            .await;
        assert!(invalid("id")(result.unwrap_err()), "{id}");
    }
}

#[tokio::test]
async fn listing_needs_a_publish_token_for_the_id() {
    let world = World::new();
    let (session, secret) = world.developer("ada@example.com").await;
    let principal = world.principal(&session).await;
    assert_eq!(
        world
            .listings
            .put_listing(&principal, ID, &input(Kind::Plugin))
            .await,
        Err(account_error(accounts::Error::Forbidden))
    );
    let other = world
        .market
        .create_token(
            &principal,
            "ci",
            &["publish:com.example.other".to_owned()],
            &world.code(&secret),
        )
        .await
        .unwrap();
    let other = world.principal(&other.token).await;
    assert_eq!(
        world
            .listings
            .put_listing(&other, ID, &input(Kind::Plugin))
            .await,
        Err(account_error(accounts::Error::Forbidden))
    );
    // Without a second factor any more.
    let mut no_totp = world.publisher("bob@example.com", &key(2)).await;
    no_totp.account.totp_enabled = false;
    assert_eq!(
        world
            .listings
            .put_listing(&no_totp, ID, &input(Kind::Plugin))
            .await,
        Err(account_error(accounts::Error::SecondFactorRequired))
    );
}

#[tokio::test]
async fn an_id_under_a_domain_another_account_verified_is_reserved() {
    let world = World::new();
    let ada = world.publisher("ada@example.com", &key(1)).await;
    let bob = world.publisher("bob@example.com", &key(2)).await;
    world.verify_domain(&bob.account.id, "example.com").await;
    assert_eq!(
        world
            .listings
            .put_listing(&ada, ID, &input(Kind::Plugin))
            .await,
        Err(Error::IdReserved("example.com".to_owned()))
    );
    assert_eq!(
        world
            .listings
            .put_listing(&ada, "com.example.tools.focus", &input(Kind::Plugin))
            .await,
        Err(Error::IdReserved("example.com".to_owned()))
    );
    // The account that verified it claims them.
    let bob = world.principal_again(&bob).await;
    assert!(
        world
            .listings
            .put_listing(&bob, ID, &input(Kind::Plugin))
            .await
            .is_ok()
    );
    // Other domains are first come, first served.
    assert!(
        world
            .listings
            .put_listing(&ada, "org.example.focus", &input(Kind::Plugin))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn the_most_specific_verified_domain_decides() {
    let world = World::new();
    let ada = world.publisher("ada@example.com", &key(1)).await;
    let bob = world.publisher("bob@example.com", &key(2)).await;
    world.verify_domain(&ada.account.id, "example.com").await;
    world
        .verify_domain(&bob.account.id, "tools.example.com")
        .await;
    let (ada, bob) = (
        world.principal_again(&ada).await,
        world.principal_again(&bob).await,
    );
    let tools = "com.example.tools.focus";
    assert_eq!(
        world
            .listings
            .put_listing(&ada, tools, &input(Kind::Plugin))
            .await,
        Err(Error::IdReserved("tools.example.com".to_owned()))
    );
    assert!(
        world
            .listings
            .put_listing(&bob, tools, &input(Kind::Plugin))
            .await
            .is_ok()
    );
    assert_eq!(
        world
            .listings
            .put_listing(&bob, ID, &input(Kind::Plugin))
            .await,
        Err(Error::IdReserved("example.com".to_owned()))
    );
}

#[tokio::test]
async fn only_verified_parent_domains_reserve_an_id() {
    let world = World::new();
    let ada = world.publisher("ada@example.com", &key(1)).await;
    let bob = world.publisher("bob@example.com", &key(2)).await;
    // The id read as a domain (focus.example.com) is not a domain it falls under.
    world
        .verify_domain(&bob.account.id, "focus.example.com")
        .await;
    // A domain set but not verified reserves nothing.
    let carol = world.publisher("carol@example.com", &key(3)).await;
    world
        .store
        .set_domain(&carol.account.id, "example.com", "t")
        .await
        .unwrap();
    assert!(
        world
            .listings
            .put_listing(&ada, ID, &input(Kind::Plugin))
            .await
            .is_ok()
    );
}

type Change = dyn Fn(&mut ListingInput);

#[tokio::test]
async fn listing_metadata_must_read() {
    let world = World::new();
    let ada = world.publisher("ada@example.com", &key(1)).await;
    let long = |n| "x".repeat(n);
    let cases: Vec<(&'static str, Box<Change>)> = vec![
        ("name", Box::new(|i| i.name = "  ".to_owned())),
        ("name", Box::new(move |i| i.name = long(41))),
        ("name", Box::new(|i| i.name = "Fo\ncus".to_owned())),
        ("summary", Box::new(|i| i.summary = String::new())),
        ("summary", Box::new(move |i| i.summary = long(121))),
        ("summary", Box::new(|i| i.summary = "a\nb".to_owned())),
        ("description", Box::new(move |i| i.description = long(4001))),
        (
            "description",
            Box::new(|i| i.description = "a\u{7}b".to_owned()),
        ),
        (
            "categories",
            Box::new(|i| i.categories = vec!["a".into(), "b".into(), "c".into(), "d".into()]),
        ),
        (
            "categories",
            Box::new(|i| i.categories = vec!["Focus".into()]),
        ),
        (
            "categories",
            Box::new(|i| i.categories = vec![String::new()]),
        ),
        (
            "categories",
            Box::new(move |i| i.categories = vec![long(33)]),
        ),
        (
            "categories",
            Box::new(|i| i.categories = vec!["a".into(), "a".into()]),
        ),
        (
            "homepage",
            Box::new(|i| i.homepage = Some("http://example.com".into())),
        ),
        ("source", Box::new(|i| i.source = Some("not a url".into()))),
        ("support", Box::new(|i| i.support = Some("https://".into()))),
        (
            "icon",
            Box::new(|i| i.icon = Some("ftp://example.com/i.png".into())),
        ),
        (
            "icon",
            Box::new(move |i| i.icon = Some(format!("https://example.com/{}", long(2048)))),
        ),
        (
            "screenshots",
            Box::new(|i| i.screenshots = vec!["http://example.com/1.png".into()]),
        ),
        (
            "screenshots",
            Box::new(|i| i.screenshots = vec!["https://example.com/1.png".into(); 9]),
        ),
    ];
    for (field, change) in cases {
        let mut bad = input(Kind::Plugin);
        change(&mut bad);
        let result = world.listings.put_listing(&ada, ID, &bad).await;
        assert!(
            invalid(field)(result.clone().unwrap_err()),
            "{field}: {result:?}"
        );
    }
    // The limits themselves read, trimmed.
    let mut edge = input(Kind::Plugin);
    edge.name = format!("  {}  ", "é".repeat(40));
    edge.summary = "s".repeat(120);
    edge.description = format!("{}\n\t{}", "d".repeat(1000), "e".repeat(2998));
    edge.categories = vec!["a-1".into(), "b".into(), long(32)];
    edge.screenshots = vec!["https://example.com/1.png".into(); 8];
    edge.homepage = Some(" ".to_owned());
    let view = world.listings.put_listing(&ada, ID, &edge).await.unwrap();
    assert_eq!(view.name, "é".repeat(40));
    assert_eq!(view.homepage, None, "a blank link is none");
}

#[tokio::test]
async fn listing_fails_when_the_database_does() {
    let world = World::with_store(Arc::new(BrokenStore));
    let ada = fake_principal();
    let result = world
        .listings
        .put_listing(&ada, ID, &input(Kind::Plugin))
        .await;
    assert!(matches!(
        result,
        Err(Error::Account(accounts::Error::Internal(_)))
    ));
}

/// A principal with a `publish:*` token and TOTP on, for stores that can't sign anyone in.
fn fake_principal() -> Principal {
    Principal {
        account: notcho_marketplace::store::Account {
            id: "a1".to_owned(),
            totp_enabled: true,
            ..Default::default()
        },
        token: notcho_marketplace::store::Token {
            id: "t1".to_owned(),
            account_id: "a1".to_owned(),
            hash: "h".to_owned(),
            scopes: vec!["publish:*".to_owned()],
            label: "cli".to_owned(),
            created_at: 0,
            expires_at: None,
        },
    }
}

// Uploading a package.

#[tokio::test]
async fn an_upload_is_kept_in_quarantine_and_pending() {
    let (world, ada) = listed(Kind::Plugin).await;
    let bytes = signed(ID, "1.0.0", &key(1));
    let view = world.listings.upload(&ada, ID, &bytes).await.unwrap();
    let digest = hash(&bytes);
    assert_eq!(view.version, "1.0.0");
    assert_eq!(view.state, State::Pending);
    assert_eq!(view.sha256, digest);
    assert_eq!(view.size, bytes.len() as i64);
    assert_eq!(view.developer, key(1).public().to_string());
    assert_eq!(view.manifest, manifest(ID, "1.0.0"));
    assert_eq!(view.created_at, world.clock.now());
    assert!(view.builds.is_empty());
    let path = format!("quarantine/{}.notchoplugin", &digest["sha256:".len()..]);
    assert_eq!(world.blobs.files.lock().unwrap().get(&path), Some(&bytes));
    let stored = world.store.version(ID, "1.0.0").await.unwrap().unwrap();
    assert_eq!(stored.blob, path);
    assert_eq!(stored.account_id, ada.account.id);
    assert_eq!(stored.state, State::Pending);
}

#[tokio::test]
async fn uploading_needs_a_publish_token_and_the_listing() {
    let (world, ada) = listed(Kind::Plugin).await;
    let bytes = signed(ID, "1.0.0", &key(1));
    let (session, _) = world.developer("carol@example.com").await;
    let session = world.principal(&session).await;
    assert_eq!(
        world.listings.upload(&session, ID, &bytes).await,
        Err(account_error(accounts::Error::Forbidden))
    );
    let bob = world.publisher("bob@example.com", &key(2)).await;
    assert_eq!(
        world
            .listings
            .upload(&bob, ID, &signed(ID, "1.0.0", &key(2)))
            .await,
        Err(account_error(accounts::Error::Forbidden)),
        "another account's listing"
    );
    let other = "com.example.other";
    assert_eq!(
        world
            .listings
            .upload(&ada, other, &signed(other, "1.0.0", &key(1)))
            .await,
        Err(account_error(accounts::Error::NotFound))
    );
}

#[tokio::test]
async fn a_package_over_the_limit_is_too_large() {
    let (world, ada) = listed(Kind::Plugin).await;
    assert_eq!(
        world
            .listings
            .upload(&ada, ID, &vec![0; MAX_PACKAGE + 1])
            .await,
        Err(Error::TooLarge(MAX_PACKAGE))
    );
}

#[tokio::test]
async fn a_package_must_follow_the_package_rules() {
    let (world, ada) = listed(Kind::Plugin).await;
    let not_zip = world.listings.upload(&ada, ID, b"not a zip").await;
    assert!(matches!(not_zip, Err(Error::InvalidPackage(_))));
    let no_code = zip(&[("notcho.json", &manifest(ID, "1.0.0").to_string())]);
    let result = world.listings.upload(&ada, ID, &no_code).await;
    assert!(
        matches!(&result, Err(Error::InvalidPackage(why)) if why.contains("index.js")),
        "{result:?}"
    );
    let mut bad = manifest(ID, "1.0.0");
    bad["engines"] = json!({});
    let result = world.listings.upload(&ada, ID, &unsigned(&bad)).await;
    assert!(
        matches!(&result, Err(Error::InvalidPackage(why)) if why.contains("engines")),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_package_for_another_id_is_refused() {
    let (world, ada) = listed(Kind::Plugin).await;
    let other = signed("com.example.other", "1.0.0", &key(1));
    assert_eq!(
        world.listings.upload(&ada, ID, &other).await,
        Err(Error::WrongPlugin("com.example.other".to_owned()))
    );
}

#[tokio::test]
async fn a_package_must_be_signed() {
    let (world, ada) = listed(Kind::Plugin).await;
    let bare = unsigned(&manifest(ID, "1.0.0"));
    assert_eq!(
        world.listings.upload(&ada, ID, &bare).await,
        Err(Error::Unsigned)
    );
}

#[tokio::test]
async fn a_signature_that_does_not_verify_is_refused() {
    let (world, ada) = listed(Kind::Plugin).await;
    // Signed as 1.0.0, the manifest says 2.0.0.
    let one = signed(ID, "1.0.0", &key(1));
    let (_, sig) = read_package_file_and_signature(&mut std::io::Cursor::new(one)).unwrap();
    let sig = String::from_utf8(sig.unwrap()).unwrap();
    let files = [
        ("notcho.json", manifest(ID, "2.0.0").to_string()),
        ("index.js", "export default {}".to_owned()),
        ("notcho.sig", sig),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
    let result = world.listings.upload(&ada, ID, &zip(&files)).await;
    assert!(
        matches!(&result, Err(Error::InvalidPackage(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_package_signed_by_a_key_not_linked_is_refused() {
    let (world, ada) = listed(Kind::Plugin).await;
    assert_eq!(
        world
            .listings
            .upload(&ada, ID, &signed(ID, "1.0.0", &key(9)))
            .await,
        Err(Error::KeyNotLinked)
    );
    // Another account's linked key is not this account's.
    world.publisher("bob@example.com", &key(2)).await;
    assert_eq!(
        world
            .listings
            .upload(&ada, ID, &signed(ID, "1.0.0", &key(2)))
            .await,
        Err(Error::KeyNotLinked)
    );
}

#[tokio::test]
async fn a_key_the_linked_keys_rotation_reaches_may_sign() {
    let (world, ada) = listed(Kind::Plugin).await;
    let (old, new) = (key(1), key(5));
    let rotated = signed_with(
        &manifest(ID, "1.0.0"),
        &new,
        vec![rotate(&old, &new.public())],
    );
    let view = world.listings.upload(&ada, ID, &rotated).await.unwrap();
    assert_eq!(view.developer, new.public().to_string());
    // A rotation chain through no linked key doesn't count.
    let back = signed_with(
        &manifest(ID, "2.0.0"),
        &key(6),
        vec![rotate(&key(7), &key(6).public())],
    );
    assert_eq!(
        world.listings.upload(&ada, ID, &back).await,
        Err(Error::KeyNotLinked)
    );
}

#[tokio::test]
async fn each_version_must_be_newer_than_every_earlier_one() {
    let (world, ada) = listed(Kind::Plugin).await;
    let (w, a) = (&world, &ada);
    let upload = |version: &str| {
        let bytes = signed(ID, version, &key(1));
        async move { w.listings.upload(a, ID, &bytes).await }
    };
    upload("1.9.0").await.unwrap();
    assert_eq!(upload("1.9.0").await, Err(Error::VersionNotNewer));
    // Other bytes for the same version are refused before they are kept.
    let mut renamed = manifest(ID, "1.9.0");
    renamed["name"] = json!("Renamed");
    let other = signed_with(&renamed, &key(1), Vec::new());
    assert_eq!(
        world.listings.upload(&ada, ID, &other).await,
        Err(Error::VersionNotNewer)
    );
    assert_eq!(world.blobs.files.lock().unwrap().len(), 1);
    assert_eq!(upload("1.2.0").await, Err(Error::VersionNotNewer));
    assert_eq!(upload("1.9.0-beta.1").await, Err(Error::VersionNotNewer));
    // By semver, not by text.
    assert_eq!(upload("1.10.0").await.unwrap().version, "1.10.0");
    assert_eq!(upload("1.9.5").await, Err(Error::VersionNotNewer));
    assert_eq!(upload("2.0.0-rc.1").await.unwrap().version, "2.0.0-rc.1");
}

#[tokio::test]
async fn a_version_another_request_recorded_first_is_not_newer() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    let ada = world.publisher("ada@example.com", &key(1)).await;
    world
        .listings
        .put_listing(&ada, ID, &input(Kind::Plugin))
        .await
        .unwrap();
    let bytes = signed(ID, "1.0.0", &key(1));
    world.listings.upload(&ada, ID, &bytes).await.unwrap();
    store.hide_versions.store(true, Ordering::SeqCst);
    assert_eq!(
        world.listings.upload(&ada, ID, &bytes).await,
        Err(Error::VersionNotNewer)
    );
}

#[tokio::test]
async fn an_older_version_another_request_recorded_first_is_not_newer() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    let ada = world.publisher("ada@example.com", &key(1)).await;
    world
        .listings
        .put_listing(&ada, ID, &input(Kind::Plugin))
        .await
        .unwrap();
    let upload = |version: &str| signed(ID, version, &key(1));
    world
        .listings
        .upload(&ada, ID, &upload("1.1.0"))
        .await
        .unwrap();
    // Two uploads at once: both read before either wrote, so the store decides.
    store.hide_versions.store(true, Ordering::SeqCst);
    assert_eq!(
        world.listings.upload(&ada, ID, &upload("1.0.0")).await,
        Err(Error::VersionNotNewer)
    );
    assert!(
        world
            .listings
            .upload(&ada, ID, &upload("1.2.0"))
            .await
            .is_ok()
    );
}

#[test]
fn a_version_is_newer_when_it_is_above_every_one_that_reads() {
    assert!(newer([], "1.0.0"));
    assert!(newer(["0.9.0", "not semver"], "1.0.0"));
    assert!(!newer(["0.9.0", "1.0.0"], "1.0.0"));
    assert!(!newer([], "not semver"));
}

#[tokio::test]
async fn an_upload_the_blob_store_refuses_records_nothing() {
    let (world, ada) = listed(Kind::Plugin).await;
    world.blobs.down.store(true, Ordering::SeqCst);
    let result = world
        .listings
        .upload(&ada, ID, &signed(ID, "1.0.0", &key(1)))
        .await;
    assert!(matches!(
        result,
        Err(Error::Account(accounts::Error::Upstream(_)))
    ));
    assert_eq!(world.store.version(ID, "1.0.0").await.unwrap(), None);
}

// Uploading an app build.

async fn with_version(kind: Kind) -> (World, Principal) {
    let (world, ada) = listed(kind).await;
    world
        .listings
        .upload(&ada, ID, &signed(ID, "1.0.0", &key(1)))
        .await
        .unwrap();
    (world, ada)
}

#[tokio::test]
async fn an_app_build_is_kept_in_quarantine_and_pending() {
    let (world, ada) = with_version(Kind::App).await;
    let bytes = b"a disk image".to_vec();
    let view = world
        .listings
        .upload_build(&ada, ID, "1.0.0", "macos", "Focus-1.0.0.dmg", &bytes)
        .await
        .unwrap();
    let digest = hash(&bytes);
    assert_eq!(view.os, "macos");
    assert_eq!(view.file, "Focus-1.0.0.dmg");
    assert_eq!(view.state, State::Pending);
    assert_eq!(view.sha256, digest);
    assert_eq!(view.size, bytes.len() as i64);
    let path = format!("quarantine/{}", &digest["sha256:".len()..]);
    assert_eq!(world.blobs.files.lock().unwrap().get(&path), Some(&bytes));
    let stored = world.store.builds(ID).await.unwrap();
    assert_eq!(
        stored,
        [AppBuild {
            listing_id: ID.to_owned(),
            version: "1.0.0".to_owned(),
            os: "macos".to_owned(),
            file: "Focus-1.0.0.dmg".to_owned(),
            state: State::Pending,
            sha256: digest,
            size: bytes.len() as i64,
            blob: path,
            created_at: world.clock.now(),
            report: None,
            reason: None,
        }]
    );
    // Each system once; a listing of both kinds takes builds too.
    assert_eq!(
        world
            .listings
            .upload_build(&ada, ID, "1.0.0", "macos", "F.dmg", &bytes)
            .await,
        Err(Error::BuildExists)
    );
    for os in ["windows", "linux"] {
        assert!(
            world
                .listings
                .upload_build(&ada, ID, "1.0.0", os, "F.zip", &bytes)
                .await
                .is_ok()
        );
    }
    let (world, ada) = with_version(Kind::Both).await;
    assert!(
        world
            .listings
            .upload_build(&ada, ID, "1.0.0", "linux", "F.deb", b"x")
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_build_for_a_taken_system_is_refused_before_it_is_kept() {
    let (world, ada) = with_version(Kind::App).await;
    let build = |bytes: &'static [u8]| {
        let (world, ada) = (&world, &ada);
        async move {
            world
                .listings
                .upload_build(ada, ID, "1.0.0", "macos", "F.dmg", bytes)
                .await
        }
    };
    build(b"first").await.unwrap();
    let kept = world.blobs.files.lock().unwrap().len();
    assert_eq!(build(b"second").await, Err(Error::BuildExists));
    assert_eq!(world.blobs.files.lock().unwrap().len(), kept);
}

#[tokio::test]
async fn a_build_another_request_recorded_first_exists() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    let ada = world.publisher("ada@example.com", &key(1)).await;
    world
        .listings
        .put_listing(&ada, ID, &input(Kind::App))
        .await
        .unwrap();
    let package = signed(ID, "1.0.0", &key(1));
    world.listings.upload(&ada, ID, &package).await.unwrap();
    let build = |bytes: &'static [u8]| {
        let (world, ada) = (&world, &ada);
        async move {
            world
                .listings
                .upload_build(ada, ID, "1.0.0", "macos", "F.dmg", bytes)
                .await
        }
    };
    build(b"first").await.unwrap();
    // Read before the other request wrote: the store refuses it.
    store.hide_builds.store(true, Ordering::SeqCst);
    assert_eq!(build(b"second").await, Err(Error::BuildExists));
}

#[tokio::test]
async fn a_new_build_replaces_a_rejected_one() {
    let (world, ada) = with_version(Kind::App).await;
    let build = |bytes: &'static [u8]| {
        let (world, ada) = (&world, &ada);
        async move {
            world
                .listings
                .upload_build(ada, ID, "1.0.0", "macos", "F.dmg", bytes)
                .await
        }
    };
    build(b"first").await.unwrap();
    let rejected = Move {
        listing_id: ID.to_owned(),
        version: "1.0.0".to_owned(),
        os: Some("macos".to_owned()),
        from: State::Pending,
        to: State::Rejected,
        actor: "rex".to_owned(),
        reason: Some("bundle: wrong package".to_owned()),
        at: 1,
    };
    assert!(world.store.transition(&rejected, None).await.unwrap());
    world.clock.advance(5);
    let view = build(b"second").await.unwrap();
    assert_eq!(
        (view.state, view.sha256.clone()),
        (State::Pending, hash(b"second"))
    );
    let stored = world.store.builds(ID).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].sha256, hash(b"second"));
    assert_eq!(
        (stored[0].reason.clone(), stored[0].created_at),
        (None, world.clock.now())
    );
    // Only a rejected one: the new one is pending.
    assert_eq!(build(b"third").await, Err(Error::BuildExists));
}

#[tokio::test]
async fn an_app_build_must_read() {
    let (world, ada) = with_version(Kind::App).await;
    let build = |version: &'static str, os: &'static str, file: String, bytes: Vec<u8>| {
        let (world, ada) = (&world, &ada);
        async move {
            world
                .listings
                .upload_build(ada, ID, version, os, &file, &bytes)
                .await
        }
    };
    let ok = || b"x".to_vec();
    assert!(invalid("os")(
        build("1.0.0", "beos", "F.zip".into(), ok())
            .await
            .unwrap_err()
    ));
    for file in [
        "",
        ".hidden",
        "../F.dmg",
        "a/F.dmg",
        "a\\F.dmg",
        "F dmg",
        &"f".repeat(129),
    ] {
        let result = build("1.0.0", "macos", file.to_owned(), ok()).await;
        assert!(invalid("file")(result.unwrap_err()), "{file:?}");
    }
    assert!(build("1.0.0", "macos", "f".repeat(128), ok()).await.is_ok());
    assert!(invalid("body")(
        build("1.0.0", "linux", "F.zip".into(), vec![])
            .await
            .unwrap_err()
    ));
    assert_eq!(
        build("1.0.0", "linux", "F.zip".into(), vec![0; MAX_BUILD + 1]).await,
        Err(Error::TooLarge(MAX_BUILD))
    );
    assert!(
        build("1.0.0", "linux", "F.zip".into(), vec![0; MAX_BUILD])
            .await
            .is_ok()
    );
    assert_eq!(
        build("2.0.0", "linux", "F.zip".into(), ok()).await,
        Err(account_error(accounts::Error::NotFound))
    );
}

#[tokio::test]
async fn a_plugin_listing_takes_no_app_builds() {
    let (world, ada) = with_version(Kind::Plugin).await;
    let result = world
        .listings
        .upload_build(&ada, ID, "1.0.0", "macos", "F.dmg", b"x")
        .await;
    assert!(invalid("kind")(result.unwrap_err()));
}

#[tokio::test]
async fn uploading_a_build_needs_the_listing() {
    let (world, _) = with_version(Kind::App).await;
    let bob = world.publisher("bob@example.com", &key(2)).await;
    assert_eq!(
        world
            .listings
            .upload_build(&bob, ID, "1.0.0", "macos", "F.dmg", b"x")
            .await,
        Err(account_error(accounts::Error::Forbidden))
    );
}

#[tokio::test]
async fn a_build_the_blob_store_refuses_records_nothing() {
    let (world, ada) = with_version(Kind::App).await;
    world.blobs.down.store(true, Ordering::SeqCst);
    let result = world
        .listings
        .upload_build(&ada, ID, "1.0.0", "macos", "F.dmg", b"x")
        .await;
    assert!(matches!(
        result,
        Err(Error::Account(accounts::Error::Upstream(_)))
    ));
    assert!(world.store.builds(ID).await.unwrap().is_empty());
}

// Reading.

/// `ID` with versions 1.2.0 and 1.10.0 published and 2.0.0 pending, builds of each.
async fn catalog() -> World {
    let (world, ada) = listed(Kind::Both).await;
    world
        .store
        .set_profile(&ada.account.id, Some(Some("Ada")), None)
        .await
        .unwrap();
    for (version, state, at) in [
        ("1.2.0", State::Published, 1),
        ("1.10.0", State::Published, 2),
        ("2.0.0", State::Pending, 3),
    ] {
        let mut v = record(ID, version, state, at);
        v.manifest = manifest(ID, version).to_string();
        world.store.insert_version(&v).await.unwrap();
    }
    for (version, os, state) in [
        ("1.10.0", "macos", State::Published),
        ("1.10.0", "linux", State::Pending),
        ("2.0.0", "macos", State::Pending),
    ] {
        let build = AppBuild {
            listing_id: ID.to_owned(),
            version: version.to_owned(),
            os: os.to_owned(),
            file: "F".to_owned(),
            state,
            sha256: "sha256:b".to_owned(),
            size: 2,
            blob: "quarantine/b".to_owned(),
            created_at: 4,
            report: None,
            reason: None,
        };
        world.store.insert_build(&build).await.unwrap();
    }
    world
}

#[tokio::test]
async fn a_listing_shows_its_published_versions_newest_first() {
    let world = catalog().await;
    let view = world.listings.listing(ID).await.unwrap();
    assert_eq!(view.developer.name.as_deref(), Some("Ada"));
    assert_eq!(view.developer.verified_domain, None);
    let versions: Vec<&str> = view.versions.iter().map(|v| v.version.as_str()).collect();
    assert_eq!(versions, ["1.10.0", "1.2.0"]);
    let newest = &view.versions[0];
    assert_eq!(newest.state, State::Published);
    assert_eq!(newest.manifest, manifest(ID, "1.10.0"));
    let builds: Vec<&str> = newest.builds.iter().map(|b| b.os.as_str()).collect();
    assert_eq!(builds, ["macos"], "only published builds");
    assert!(view.versions[1].builds.is_empty());
}

#[tokio::test]
async fn a_listing_shows_its_verified_domain() {
    let world = catalog().await;
    let owner = world.store.listing(ID).await.unwrap().unwrap().account_id;
    world
        .store
        .set_domain(&owner, "example.com", "t")
        .await
        .unwrap();
    let view = world.listings.listing(ID).await.unwrap();
    assert_eq!(view.developer.verified_domain, None, "set but not verified");
    world.verify_domain(&owner, "example.com").await;
    let view = world.listings.listing(ID).await.unwrap();
    assert_eq!(
        view.developer.verified_domain.as_deref(),
        Some("example.com")
    );
}

#[tokio::test]
async fn a_listing_not_there_is_not_found() {
    let world = catalog().await;
    for result in [
        world.listings.listing("com.example.none").await.map(|_| ()),
        world
            .listings
            .version("com.example.none", "1.2.0")
            .await
            .map(|_| ()),
        world.listings.version(ID, "9.0.0").await.map(|_| ()),
    ] {
        assert_eq!(result, Err(account_error(accounts::Error::NotFound)));
    }
}

#[tokio::test]
async fn a_version_shows_its_review_state_and_every_build() {
    let world = catalog().await;
    let pending = world.listings.version(ID, "2.0.0").await.unwrap();
    assert_eq!(pending.state, State::Pending);
    assert_eq!(pending.builds.len(), 1);
    let published = world.listings.version(ID, "1.10.0").await.unwrap();
    let builds: Vec<(&str, State)> = published
        .builds
        .iter()
        .map(|b| (b.os.as_str(), b.state))
        .collect();
    assert_eq!(
        builds,
        [("linux", State::Pending), ("macos", State::Published)]
    );
}

#[tokio::test]
async fn search_finds_published_listings_by_kind_and_category() {
    let world = catalog().await;
    let ada = world
        .principal_again(&world.publisher("zed@example.com", &key(4)).await)
        .await;
    let alarm = "com.zed.alarm";
    let mut plugin = input(Kind::Plugin);
    plugin.name = "Alarm".to_owned();
    plugin.categories = vec!["alarms".to_owned()];
    world
        .listings
        .put_listing(&ada, alarm, &plugin)
        .await
        .unwrap();
    world
        .store
        .insert_version(&record(alarm, "1.0.0", State::Published, 1))
        .await
        .unwrap();

    let search = |kind, category: Option<&str>, page| Search {
        kind,
        category: category.map(str::to_owned),
        page,
    };
    let ids = |found: Vec<notcho_marketplace::listings::ListingSummary>| {
        found.into_iter().map(|s| s.id).collect::<Vec<_>>()
    };
    let all = world
        .listings
        .search(&search(None, None, None))
        .await
        .unwrap();
    assert_eq!(all[0].name, "Alarm");
    assert_eq!(all[0].summary, "Keeps you on task");
    assert_eq!(all[0].kind, Kind::Plugin);
    assert_eq!(all[0].categories, ["alarms"]);
    assert_eq!(all[0].icon.as_deref(), Some("https://example.com/icon.png"));
    assert_eq!(ids(all), [alarm, ID]);
    // A listing of both kinds matches either kind.
    let plugins = world
        .listings
        .search(&search(Some(Kind::Plugin), None, Some(1)))
        .await
        .unwrap();
    assert_eq!(ids(plugins), [alarm, ID]);
    let apps = world
        .listings
        .search(&search(Some(Kind::App), None, None))
        .await
        .unwrap();
    assert_eq!(ids(apps), [ID]);
    let both = world
        .listings
        .search(&search(Some(Kind::Both), None, None))
        .await
        .unwrap();
    assert_eq!(ids(both), [ID]);
    let timers = world
        .listings
        .search(&search(None, Some("timers"), None))
        .await
        .unwrap();
    assert_eq!(ids(timers), [ID]);
    let past = world
        .listings
        .search(&search(None, None, Some(2)))
        .await
        .unwrap();
    assert!(past.is_empty());
    let far = world
        .listings
        .search(&search(None, None, Some(i64::MAX)))
        .await
        .unwrap();
    assert!(far.is_empty());
    for page in [0, -1] {
        let result = world.listings.search(&search(None, None, Some(page))).await;
        assert!(invalid("page")(result.unwrap_err()));
    }
}

#[tokio::test]
async fn search_pages_by_fifty() {
    let world = World::new();
    let ada = world.publisher("ada@example.com", &key(1)).await;
    for n in 0..51 {
        let id = format!("com.example.p{n:02}");
        world
            .listings
            .put_listing(&ada, &id, &input(Kind::Plugin))
            .await
            .unwrap();
        world
            .store
            .insert_version(&record(&id, "1.0.0", State::Published, 1))
            .await
            .unwrap();
    }
    let page = |n| Search {
        page: Some(n),
        ..Search::default()
    };
    let first = world.listings.search(&page(1)).await.unwrap();
    assert_eq!(first.len(), 50);
    assert_eq!(first[0].id, "com.example.p00");
    let second = world.listings.search(&page(2)).await.unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].id, "com.example.p50");
}

#[test]
fn uploads_are_capped_at_20_and_200_mb() {
    assert_eq!(MAX_PACKAGE, 20 * 1024 * 1024);
    assert_eq!(MAX_BUILD, 200 * 1024 * 1024);
}

#[test]
fn kinds_and_states_read_back() {
    for kind in [Kind::Plugin, Kind::App, Kind::Both] {
        assert_eq!(Kind::parse(kind.as_str()), Some(kind));
    }
    assert_eq!(Kind::parse("theme"), None);
    for state in [
        State::Pending,
        State::InReview,
        State::Rejected,
        State::Approved,
        State::Published,
    ] {
        assert_eq!(State::parse(state.as_str()), Some(state));
        assert_eq!(serde_json::to_value(state).unwrap(), state.as_str());
    }
    assert_eq!(State::parse("gone"), None);
}

#[test]
fn errors_have_stable_codes_and_messages() {
    let cases = [
        (
            Error::IdTaken,
            "id_taken",
            "another account's listing has that plugin id",
        ),
        (
            Error::IdReserved("example.com".into()),
            "id_reserved",
            "ids under example.com belong to the account that verified it",
        ),
        (
            Error::InvalidPackage("why".into()),
            "invalid_package",
            "the package was refused: why",
        ),
        (
            Error::WrongPlugin("com.a.b".into()),
            "wrong_plugin",
            "the package is plugin com.a.b, not this listing's",
        ),
        (
            Error::Unsigned,
            "unsigned",
            "sign the package first (notcho keys, then notcho pack)",
        ),
        (
            Error::KeyNotLinked,
            "key_not_linked",
            "the package's signing key isn't linked to this account (notcho keys link)",
        ),
        (
            Error::VersionNotNewer,
            "version_not_newer",
            "the listing has this version or a later one; raise the version",
        ),
        (
            Error::BuildExists,
            "build_exists",
            "this version has a build for that system",
        ),
        (
            Error::TooLarge(5),
            "too_large",
            "the upload is over 5 bytes",
        ),
        (
            Error::NotInReview,
            "not_in_review",
            "only a version or build in review can be approved or rejected",
        ),
        (
            Error::VersionNotApproved,
            "version_not_approved",
            "approve the version's package before its builds",
        ),
        (
            Error::Delisted,
            "delisted",
            "the listing was taken down; its takedowns say why",
        ),
        (
            Error::AlreadyDecided,
            "already_decided",
            "that was done to this block already, or it was lifted",
        ),
        (
            Error::NotPublished,
            "not_published",
            "only a published version can be pulled",
        ),
        (
            Error::Account(accounts::Error::NotFound),
            "not_found",
            "not found",
        ),
    ];
    for (error, code, message) in cases {
        assert_eq!(error.code(), code);
        assert_eq!(error.message(), message);
    }
}
