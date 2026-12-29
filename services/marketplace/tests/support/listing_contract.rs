//! The `ListingStore` contract (spec §3.2, Liskov): the in-memory fake and the Postgres store both
//! pass it.

use notcho_core::catalog::Block;
use notcho_marketplace::listings::{
    AppBuild, BlockAction, BlockEvent, Kind, Listing, ListingQuery, ListingStore, ListingVersion,
    Move, Published, State, VersionBlock,
};
use notcho_marketplace::store::{Account, StoreError};

pub fn listing(id: &str, account: &str, kind: Kind, name: &str) -> Listing {
    Listing {
        id: id.to_owned(),
        account_id: account.to_owned(),
        kind,
        name: name.to_owned(),
        summary: "A summary".to_owned(),
        description: String::new(),
        categories: vec!["focus".to_owned()],
        homepage: None,
        source: None,
        support: None,
        icon: None,
        screenshots: vec![],
        created_at: 1,
        updated_at: 1,
    }
}

pub fn version(listing: &str, version: &str, state: State, at: i64) -> ListingVersion {
    ListingVersion {
        listing_id: listing.to_owned(),
        version: version.to_owned(),
        state,
        sha256: format!("sha256:{version}"),
        size: 10,
        blob: format!("quarantine/{version}"),
        developer: "ed25519:key".to_owned(),
        manifest: "{}".to_owned(),
        account_id: "l1".to_owned(),
        created_at: at,
        report: None,
        reason: None,
    }
}

pub fn build(listing: &str, version: &str, os: &str) -> AppBuild {
    AppBuild {
        listing_id: listing.to_owned(),
        version: version.to_owned(),
        os: os.to_owned(),
        file: "Focus.dmg".to_owned(),
        state: State::Pending,
        sha256: "sha256:b".to_owned(),
        size: 20,
        blob: "quarantine/b".to_owned(),
        created_at: 3,
        report: None,
        reason: None,
    }
}

fn query(kinds: &[Kind], category: Option<&str>, offset: i64, limit: i64) -> ListingQuery {
    ListingQuery {
        kinds: kinds.to_vec(),
        category: category.map(str::to_owned),
        offset,
        limit,
    }
}

fn ids(listings: &[Listing]) -> Vec<&str> {
    listings.iter().map(|l| l.id.as_str()).collect()
}

/// Runs every rule against a fresh `store`.
pub async fn contract(store: &dyn ListingStore) {
    for (id, domain, verified) in [
        ("l1", Some("example.com"), true),
        ("l2", Some("example.com"), false),
        // A domain is verified by one account at most (0003_hardening.sql).
        ("l3", Some("example.org"), true),
        ("l4", None, false),
    ] {
        let account = Account {
            id: id.to_owned(),
            domain: domain.map(str::to_owned),
            domain_verified: verified,
            created_at: 1,
            ..Account::default()
        };
        store.insert_account(&account).await.unwrap();
    }
    assert_eq!(
        store.verified_domain_owners("example.com").await.unwrap(),
        ["l1"]
    );
    assert_eq!(
        store.verified_domain_owners("example.org").await.unwrap(),
        ["l3"]
    );
    assert!(
        store
            .verified_domain_owners("other.com")
            .await
            .unwrap()
            .is_empty()
    );

    listings(store).await;
    versions(store).await;
    builds(store).await;
    search(store).await;
    review(store).await;
    publishing(store).await;
    claims(store).await;
    generations(store).await;
}

/// Only one worker checks a pending file at a time: a claim lasts until it ends.
async fn claims(store: &dyn ListingStore) {
    let id = "com.example.claims";
    store
        .insert_listing(&listing(id, "l1", Kind::Both, "Claims"))
        .await
        .unwrap();
    store
        .insert_version(&version(id, "0.9.0", State::Approved, 1))
        .await
        .unwrap();
    store
        .insert_version(&version(id, "1.0.0", State::Pending, 1))
        .await
        .unwrap();
    for os in ["macos", "windows"] {
        store.insert_build(&build(id, "1.0.0", os)).await.unwrap();
    }
    let claim = async |v: &str, os: Option<&str>, now: i64| {
        store.claim_check(id, v, os, now, now + 100).await.unwrap()
    };
    assert!(claim("1.0.0", None, 100).await);
    // Another worker's claim lasts to 200.
    assert!(!claim("1.0.0", None, 150).await);
    assert!(!claim("1.0.0", None, 199).await);
    assert!(claim("1.0.0", None, 200).await);
    // Only what is pending, and is there, is claimed.
    assert!(!claim("0.9.0", None, 100).await);
    assert!(!claim("2.0.0", None, 100).await);
    assert!(!claim("1.0.0", Some("linux"), 100).await);
    // Each build has its own claim, apart from its version's.
    assert!(claim("1.0.0", Some("macos"), 100).await);
    assert!(!claim("1.0.0", Some("macos"), 150).await);
    assert!(claim("1.0.0", Some("windows"), 150).await);
    // A build that isn't pending any more isn't claimed.
    let reviewed = Move {
        listing_id: id.to_owned(),
        version: "1.0.0".to_owned(),
        os: Some("windows".to_owned()),
        from: State::Pending,
        to: State::InReview,
        actor: "checks".to_owned(),
        reason: None,
        at: 1,
    };
    assert!(store.transition(&reviewed, None).await.unwrap());
    assert!(!claim("1.0.0", Some("windows"), 1000).await);
    // A build that replaces a rejected one starts unclaimed.
    let rejected = Move {
        os: Some("macos".to_owned()),
        to: State::Rejected,
        ..reviewed
    };
    assert!(store.transition(&rejected, None).await.unwrap());
    store
        .insert_build(&build(id, "1.0.0", "macos"))
        .await
        .unwrap();
    assert!(claim("1.0.0", Some("macos"), 150).await);
}

/// The generation moves with each change the catalog and the revocation list are built from, and
/// not with a check's claim or a feed.
async fn generations(store: &dyn ListingStore) {
    let id = "com.example.generation";
    let mut last = store.generation().await.unwrap();
    assert_eq!(store.generation().await.unwrap(), last, "reading keeps it");
    let mut moved = async |moves: bool, what: &str| {
        let now = store.generation().await.unwrap();
        assert_eq!(now != last, moves, "{what}");
        last = now;
    };
    let mut row = listing(id, "l1", Kind::Plugin, "Generation");
    store.insert_listing(&row).await.unwrap();
    moved(true, "a listing").await;
    row.name = "Generation 2".to_owned();
    store.update_listing(&row).await.unwrap();
    moved(true, "a listing's change").await;
    store
        .insert_version(&version(id, "1.0.0", State::Pending, 1))
        .await
        .unwrap();
    moved(true, "a version").await;
    assert!(store.claim_check(id, "1.0.0", None, 1, 2).await.unwrap());
    store.set_feed(id, "{}", 1).await.unwrap();
    moved(false, "a claim or a feed").await;
    let step = |from, to| self::moved(id, "1.0.0", None, (from, to), "r1", None);
    assert!(
        store
            .transition(&step(State::Pending, State::Approved), None)
            .await
            .unwrap()
    );
    moved(true, "a review").await;
    let published = step(State::Approved, State::Published);
    assert!(store.publish(&published, &file("g")).await.unwrap());
    moved(true, "publishing").await;
    let block = VersionBlock {
        id: 0,
        block: Block {
            plugin: id.to_owned(),
            versions: "1.0.0".to_owned(),
            reason: "malware".to_owned(),
            at: 1,
            signature: "sig".to_owned(),
        },
        actor: "r1".to_owned(),
        at: 1,
    };
    let block = store.insert_block(&block).await.unwrap();
    moved(true, "a block").await;
    let lift = BlockEvent {
        block,
        action: BlockAction::Lift,
        actor: "r2".to_owned(),
        reason: "a mistake".to_owned(),
        at: 2,
        unblock: Some("unsig".to_owned()),
    };
    assert!(store.block_event(&lift).await.unwrap());
    moved(true, "a lift").await;
    assert!(store.remind(block).await.unwrap());
    moved(false, "a reminder").await;
}

async fn listings(store: &dyn ListingStore) {
    let mut full = listing("com.example.focus", "l1", Kind::Both, "Focus");
    full.description = "Long\ntext".to_owned();
    full.categories = vec!["focus".to_owned(), "timers".to_owned()];
    full.homepage = Some("https://example.com".to_owned());
    full.source = Some("https://example.com/src".to_owned());
    full.support = Some("https://example.com/help".to_owned());
    full.icon = Some("https://example.com/icon.png".to_owned());
    full.screenshots = vec!["https://example.com/1.png".to_owned()];
    store.insert_listing(&full).await.unwrap();
    assert_eq!(
        store.listing("com.example.focus").await.unwrap(),
        Some(full.clone())
    );
    assert_eq!(store.listing("com.example.none").await.unwrap(), None);
    // An id is claimed once.
    assert_eq!(
        store
            .insert_listing(&listing("com.example.focus", "l2", Kind::App, "Other"))
            .await,
        Err(StoreError::Conflict)
    );

    let mut edited = full.clone();
    edited.kind = Kind::App;
    edited.name = "Focus 2".to_owned();
    edited.homepage = None;
    edited.screenshots = vec![];
    edited.updated_at = 9;
    store.update_listing(&edited).await.unwrap();
    assert_eq!(
        store.listing("com.example.focus").await.unwrap(),
        Some(edited)
    );
    // Restored for the searches below.
    store.update_listing(&full).await.unwrap();
}

async fn versions(store: &dyn ListingStore) {
    let id = "com.example.focus";
    assert!(store.versions(id).await.unwrap().is_empty());
    let later = version(id, "1.10.0", State::Pending, 5);
    let first = version(id, "1.2.0", State::Published, 2);
    let same_time = version(id, "1.9.0", State::Pending, 5);
    for v in [&first, &same_time, &later] {
        store.insert_version(v).await.unwrap();
    }
    // Each version is above every one before it, by semver: checked as it is inserted, so two
    // uploads at once can't both pass.
    for older in ["1.2.0", "1.9.5", "1.10.0", "1.10.0-rc.1"] {
        assert_eq!(
            store
                .insert_version(&version(id, older, State::Pending, 7))
                .await,
            Err(StoreError::Conflict),
            "{older}"
        );
    }
    assert_eq!(
        store.version(id, "1.2.0").await.unwrap(),
        Some(first.clone())
    );
    assert_eq!(store.version(id, "3.0.0").await.unwrap(), None);
    assert_eq!(
        store.version("com.example.none", "1.2.0").await.unwrap(),
        None
    );
    // Oldest first; the same time by version text.
    assert_eq!(
        store.versions(id).await.unwrap(),
        vec![first, later, same_time]
    );
}

async fn builds(store: &dyn ListingStore) {
    let id = "com.example.focus";
    assert!(store.builds(id).await.unwrap().is_empty());
    let mut published = build(id, "1.2.0", "windows");
    published.state = State::Published;
    for b in [
        &build(id, "1.9.0", "linux"),
        &published,
        &build(id, "1.2.0", "macos"),
    ] {
        store.insert_build(b).await.unwrap();
    }
    // A build that is pending, in review, approved or published stays; a rejected one is replaced.
    for os in ["macos", "windows"] {
        assert_eq!(
            store.insert_build(&build(id, "1.2.0", os)).await,
            Err(StoreError::Conflict)
        );
    }
    let mut rejected = build(id, "1.9.0", "macos");
    rejected.state = State::Rejected;
    rejected.reason = Some("bundle".to_owned());
    rejected.report = Some("{}".to_owned());
    store.insert_build(&rejected).await.unwrap();
    let mut again = build(id, "1.9.0", "macos");
    again.file = "Focus 2.dmg".to_owned();
    again.sha256 = "sha256:c".to_owned();
    again.size = 30;
    again.blob = "quarantine/c".to_owned();
    again.created_at = 9;
    store.insert_build(&again).await.unwrap();
    let found = store.builds(id).await.unwrap();
    assert_eq!(found[3], again);
    assert_eq!(
        store.insert_build(&build(id, "1.9.0", "macos")).await,
        Err(StoreError::Conflict)
    );
    let found: Vec<AppBuild> = found
        .into_iter()
        .filter(|b| b.version != "1.9.0" || b.os != "macos")
        .collect();
    let keys: Vec<(&str, &str)> = found
        .iter()
        .map(|b| (b.version.as_str(), b.os.as_str()))
        .collect();
    assert_eq!(
        keys,
        [("1.2.0", "macos"), ("1.2.0", "windows"), ("1.9.0", "linux")]
    );
    assert_eq!(found[1], published);
    assert!(store.builds("com.example.none").await.unwrap().is_empty());
}

async fn search(store: &dyn ListingStore) {
    // com.example.focus (both, "Focus", focus and timers) has a published version.
    let mut alarm = listing("com.example.alarm", "l1", Kind::Plugin, "Alarm");
    alarm.categories = vec!["timers".to_owned()];
    let zen = listing("com.example.zen", "l1", Kind::App, "Zen");
    let draft = listing("com.example.draft", "l1", Kind::Plugin, "Draft");
    let twin = listing("com.example.aaa", "l1", Kind::Plugin, "Zen");
    for l in [&alarm, &zen, &draft, &twin] {
        store.insert_listing(l).await.unwrap();
    }
    for id in ["com.example.alarm", "com.example.zen", "com.example.aaa"] {
        store
            .insert_version(&version(id, "1.0.0", State::Published, 1))
            .await
            .unwrap();
    }
    // A listing with only a pending version isn't found.
    store
        .insert_version(&version("com.example.draft", "1.0.0", State::Pending, 1))
        .await
        .unwrap();

    let all = [Kind::Plugin, Kind::App, Kind::Both];
    let found = store.listings(&query(&all, None, 0, 10)).await.unwrap();
    // By name, then id.
    assert_eq!(
        ids(&found),
        [
            "com.example.alarm",
            "com.example.focus",
            "com.example.aaa",
            "com.example.zen"
        ]
    );
    assert_eq!(found[0], alarm);
    let plugins = store
        .listings(&query(&[Kind::Plugin], None, 0, 10))
        .await
        .unwrap();
    assert_eq!(ids(&plugins), ["com.example.alarm", "com.example.aaa"]);
    let timers = store
        .listings(&query(&all, Some("timers"), 0, 10))
        .await
        .unwrap();
    assert_eq!(ids(&timers), ["com.example.alarm", "com.example.focus"]);
    let page = store.listings(&query(&all, None, 1, 2)).await.unwrap();
    assert_eq!(ids(&page), ["com.example.focus", "com.example.aaa"]);
    let past = store.listings(&query(&all, None, 10, 2)).await.unwrap();
    assert!(past.is_empty());

    // An account's own listings: drafts too, by name, then id; nobody else's.
    store
        .insert_listing(&listing("com.example.other", "l2", Kind::Plugin, "Other"))
        .await
        .unwrap();
    assert_eq!(
        ids(&store.listings_of("l1").await.unwrap()),
        [
            "com.example.alarm",
            "com.example.draft",
            "com.example.focus",
            "com.example.aaa",
            "com.example.zen"
        ]
    );
    assert_eq!(store.listings_of("l1").await.unwrap()[0], alarm);
    assert!(store.listings_of("l4").await.unwrap().is_empty());
}

/// A review move of `version` of `listing` (its build for `os`, if given).
pub fn moved(
    listing: &str,
    version: &str,
    os: Option<&str>,
    (from, to): (State, State),
    actor: &str,
    reason: Option<&str>,
) -> Move {
    Move {
        listing_id: listing.to_owned(),
        version: version.to_owned(),
        os: os.map(str::to_owned),
        from,
        to,
        actor: actor.to_owned(),
        reason: reason.map(str::to_owned),
        at: 10,
    }
}

async fn review(store: &dyn ListingStore) {
    // A reviewer is an account flag an admin sets in the database.
    let rex = Account {
        id: "r1".to_owned(),
        reviewer: true,
        created_at: 1,
        ..Account::default()
    };
    store.insert_account(&rex).await.unwrap();
    assert!(store.account("r1").await.unwrap().unwrap().reviewer);
    assert!(!store.account("l1").await.unwrap().unwrap().reviewer);

    let id = "com.example.review";
    store
        .insert_listing(&listing(id, "l1", Kind::Both, "Review"))
        .await
        .unwrap();
    for v in [
        version(id, "0.9.0", State::Approved, 7),
        version(id, "1.0.0", State::Pending, 8),
        version(id, "2.0.0", State::Pending, 9),
    ] {
        store.insert_version(&v).await.unwrap();
    }
    let mut late = build(id, "1.0.0", "macos");
    late.created_at = 8;
    store.insert_build(&late).await.unwrap();

    // Oldest first, then by listing, version (byte order) and OS; other states aren't listed.
    let keys = |v: &[ListingVersion]| -> Vec<(i64, String, String)> {
        v.iter()
            .map(|v| (v.created_at, v.listing_id.clone(), v.version.clone()))
            .collect()
    };
    let pending = store.versions_in(State::Pending).await.unwrap();
    let key = |at: i64, l: &str, v: &str| (at, l.to_owned(), v.to_owned());
    assert_eq!(
        keys(&pending),
        [
            key(1, "com.example.draft", "1.0.0"),
            key(5, "com.example.focus", "1.10.0"),
            key(5, "com.example.focus", "1.9.0"),
            key(8, id, "1.0.0"),
            key(9, id, "2.0.0"),
        ]
    );
    let approved = store.versions_in(State::Approved).await.unwrap();
    assert_eq!(keys(&approved), [key(7, id, "0.9.0")]);
    assert!(store.versions_in(State::Rejected).await.unwrap().is_empty());
    let builds: Vec<(String, String)> = store
        .builds_in(State::Pending)
        .await
        .unwrap()
        .into_iter()
        .map(|b| (b.version, b.os))
        .collect();
    let pair = |v: &str, os: &str| (v.to_owned(), os.to_owned());
    assert_eq!(
        builds,
        [
            pair("1.2.0", "macos"),
            pair("1.9.0", "linux"),
            pair("1.0.0", "macos"),
            pair("1.9.0", "macos")
        ]
    );

    // A move happens only from the state it names, and is logged with it.
    let checked = moved(
        id,
        "1.0.0",
        None,
        (State::Pending, State::InReview),
        "checks",
        None,
    );
    assert!(
        store
            .transition(&checked, Some(r#"{"rules":1}"#))
            .await
            .unwrap()
    );
    assert!(!store.transition(&checked, Some("{}")).await.unwrap());
    let found = store.version(id, "1.0.0").await.unwrap().unwrap();
    assert_eq!(found.state, State::InReview);
    assert_eq!(found.report.as_deref(), Some(r#"{"rules":1}"#));
    assert_eq!(found.reason, None);
    // Without a report the report stays; the reason is the move's.
    let rejected = moved(
        id,
        "1.0.0",
        None,
        (State::InReview, State::Rejected),
        "r1",
        Some("Leaks data"),
    );
    assert!(store.transition(&rejected, None).await.unwrap());
    let found = store.version(id, "1.0.0").await.unwrap().unwrap();
    assert_eq!(found.state, State::Rejected);
    assert_eq!(found.report.as_deref(), Some(r#"{"rules":1}"#));
    assert_eq!(found.reason.as_deref(), Some("Leaks data"));
    // A build moves on its own, by its OS.
    let build_checked = moved(
        id,
        "1.0.0",
        Some("macos"),
        (State::Pending, State::InReview),
        "checks",
        None,
    );
    assert!(store.transition(&build_checked, Some("{}")).await.unwrap());
    let other_os = moved(
        id,
        "1.0.0",
        Some("linux"),
        (State::Pending, State::InReview),
        "checks",
        None,
    );
    assert!(!store.transition(&other_os, None).await.unwrap());
    let unknown = moved(
        id,
        "3.0.0",
        None,
        (State::Pending, State::InReview),
        "checks",
        None,
    );
    assert!(!store.transition(&unknown, None).await.unwrap());
    let build = &store.builds(id).await.unwrap()[0];
    assert_eq!(build.state, State::InReview);
    assert_eq!(build.report.as_deref(), Some("{}"));
    assert_eq!(
        store.version(id, "1.0.0").await.unwrap().unwrap().state,
        State::Rejected
    );
    assert_eq!(
        store.log(id, "1.0.0").await.unwrap(),
        [checked, rejected, build_checked]
    );
    assert!(store.log(id, "2.0.0").await.unwrap().is_empty());
}

fn file(name: &str) -> Published {
    Published {
        sha256: format!("sha256:{name}"),
        size: 42,
        blob: format!("p/{name}"),
    }
}

async fn publishing(store: &dyn ListingStore) {
    let id = "com.example.publish";
    store
        .insert_listing(&listing(id, "l1", Kind::Both, "Publish"))
        .await
        .unwrap();
    let mut approved = version(id, "1.0.0", State::Approved, 1);
    approved.reason = Some("Fine".to_owned());
    approved.report = Some("{}".to_owned());
    store.insert_version(&approved).await.unwrap();
    let mut build_row = build(id, "1.0.0", "macos");
    build_row.state = State::Approved;
    store.insert_build(&build_row).await.unwrap();

    // A version is published with its new file, once, from the state the move names; the reason
    // and report stay, and the move is logged.
    let signer = moved(
        id,
        "1.0.0",
        None,
        (State::Approved, State::Published),
        "signer",
        Some("countersigned"),
    );
    assert!(store.publish(&signer, &file("v")).await.unwrap());
    assert!(!store.publish(&signer, &file("w")).await.unwrap());
    let found = store.version(id, "1.0.0").await.unwrap().unwrap();
    assert_eq!(found.state, State::Published);
    assert_eq!(
        (found.sha256.as_str(), found.size, found.blob.as_str()),
        ("sha256:v", 42, "p/v")
    );
    assert_eq!(found.reason.as_deref(), Some("Fine"));
    assert_eq!(found.report.as_deref(), Some("{}"));
    // A build by its OS; another OS or version moves nothing.
    let other_os = moved(
        id,
        "1.0.0",
        Some("linux"),
        (State::Approved, State::Published),
        "signer",
        None,
    );
    assert!(!store.publish(&other_os, &file("b")).await.unwrap());
    let unknown = moved(
        id,
        "9.0.0",
        None,
        (State::Approved, State::Published),
        "signer",
        None,
    );
    assert!(!store.publish(&unknown, &file("b")).await.unwrap());
    let build_moved = moved(
        id,
        "1.0.0",
        Some("macos"),
        (State::Approved, State::Published),
        "signer",
        None,
    );
    assert!(store.publish(&build_moved, &file("b")).await.unwrap());
    let built = &store.builds(id).await.unwrap()[0];
    assert_eq!(built.state, State::Published);
    assert_eq!(
        (built.sha256.as_str(), built.size, built.blob.as_str()),
        ("sha256:b", 42, "p/b")
    );
    assert_eq!(store.log(id, "1.0.0").await.unwrap(), [signer, build_moved]);

    // Blocks, oldest first.
    assert!(store.blocks().await.unwrap().is_empty());
    let block = |versions: &str, at: i64| VersionBlock {
        id: 0,
        block: Block {
            plugin: id.to_owned(),
            versions: versions.to_owned(),
            reason: "malware".to_owned(),
            at: at as u64,
            signature: "sig".to_owned(),
        },
        actor: "r1".to_owned(),
        at,
    };
    let (mut first, mut second) = (block("1.0.0", 5), block("*", 3));
    first.id = store.insert_block(&first).await.unwrap();
    second.id = store.insert_block(&second).await.unwrap();
    assert!(first.id > 0 && second.id > first.id, "ids, in order");
    assert_eq!(
        store.blocks().await.unwrap(),
        [first.clone(), second.clone()]
    );

    // A block's history, oldest first: each action once per block.
    assert!(store.block_events().await.unwrap().is_empty());
    let event = |block: i64, action: BlockAction, at: i64| BlockEvent {
        block,
        action,
        actor: "r2".to_owned(),
        reason: "checked".to_owned(),
        at,
        unblock: None,
    };
    let confirmed = event(first.id, BlockAction::Confirm, 6);
    assert!(store.block_event(&confirmed).await.unwrap());
    assert!(
        !store
            .block_event(&event(first.id, BlockAction::Confirm, 7))
            .await
            .unwrap()
    );
    let appealed = event(first.id, BlockAction::Appeal, 8);
    let other = event(second.id, BlockAction::Confirm, 4);
    assert!(store.block_event(&appealed).await.unwrap());
    assert!(store.block_event(&other).await.unwrap());
    // A lift keeps its signed unblock.
    let mut lifted = event(second.id, BlockAction::Lift, 9);
    lifted.unblock = Some("unsig".to_owned());
    assert!(store.block_event(&lifted).await.unwrap());
    assert_eq!(
        store.block_events().await.unwrap(),
        [confirmed, appealed, other, lifted]
    );
    // The reviewers are reminded of each block once.
    assert!(store.remind(first.id).await.unwrap());
    assert!(!store.remind(first.id).await.unwrap());
    assert!(store.remind(second.id).await.unwrap());

    // One feed per listing, replaced.
    assert_eq!(store.feed(id).await.unwrap(), None);
    store.set_feed(id, "{\"v\":1}", 1).await.unwrap();
    store.set_feed(id, "{\"v\":2}", 2).await.unwrap();
    assert_eq!(store.feed(id).await.unwrap().as_deref(), Some("{\"v\":2}"));
    assert_eq!(store.feed("com.example.focus").await.unwrap(), None);
}
