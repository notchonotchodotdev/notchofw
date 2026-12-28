//! The marketplace's signed catalog, its revocation list and version blocks (ADR 0031's
//! 2026-12-27 amendment, ADR 0032 §5 and §9).

use std::time::{Duration, SystemTime};

use notcho_core::catalog::{
    Block, CATALOG_LIMIT, Catalog, CatalogError, CatalogFile, Listing, REVOCATIONS_LIMIT,
    RevocationList, Unblock, Unread, block, sign_catalog, unblock,
};
use notcho_core::feed::Release;
use notcho_core::signature::{DeveloperKey, PublicKey, canonical, revoke};
use serde_json::{Value, json};

const FOCUS: &str = "com.example.focus";
const MARKET: &str = "notcho marketplace";
const EXPIRES: u64 = 2_000_000_000;

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

fn public(n: u8) -> PublicKey {
    key(n).public()
}

/// The host ships two marketplace keys, 9 and 8.
fn markets() -> Vec<(String, PublicKey)> {
    vec![
        (MARKET.to_owned(), public(9)),
        (MARKET.to_owned(), public(8)),
    ]
}

fn listing(id: &str, version: &str) -> Listing {
    Listing {
        id: id.to_owned(),
        developer: public(1).fingerprint(),
        release: Release {
            version: version.to_owned(),
            notcho: "^1.0.0".to_owned(),
            url: format!("https://market.example.com/p/{id}-{version}.notchoplugin"),
            sha256: format!("sha256:{}", "a".repeat(64)),
            size: 1000,
        },
    }
}

fn verify(file: &CatalogFile, now: u64) -> Result<Catalog, CatalogError> {
    CatalogFile::parse(file.to_json().as_bytes())?.verify(&markets(), at(now))
}

/// `file` with its `catalog` changed by `change`, re-signed by key `n`.
fn resigned(change: impl FnOnce(&mut Value), n: u8) -> CatalogFile {
    let mut file = sign_catalog(&[listing(FOCUS, "1.0.0")], EXPIRES, &key(n));
    change(&mut file.catalog);
    let message = format!("notcho-catalog-v1\n{}", canonical(&file.catalog));
    file.signature = key(n).sign_raw(message.as_bytes());
    file
}

#[test]
fn a_catalog_signed_by_a_shipped_marketplace_key_verifies() {
    let listings = vec![
        listing(FOCUS, "1.2.0"),
        listing("com.example.timer", "2.0.0"),
    ];
    for n in [9, 8] {
        let file = sign_catalog(&listings, EXPIRES, &key(n));
        let catalog = verify(&file, EXPIRES - 1).unwrap();
        assert_eq!(catalog.marketplace, MARKET);
        assert_eq!(catalog.expires, EXPIRES);
        assert_eq!(catalog.listings, listings);
    }
    let json: Value =
        serde_json::from_str(&sign_catalog(&listings, EXPIRES, &key(9)).to_json()).unwrap();
    assert_eq!(json["v"], 1);
    assert_eq!(json["key"], public(9).to_string());
    assert_eq!(
        json["catalog"]["expires"], EXPIRES,
        "inside the signed object"
    );
    assert_eq!(json["catalog"]["listings"][0]["version"], "1.2.0", "flat");
}

#[test]
fn any_listing_type_is_signed_with_its_extra_fields_and_still_verifies() {
    // What a marketplace lists beside the release (the in-app store's fields), signed with it.
    #[derive(serde::Serialize)]
    struct Shown {
        #[serde(flatten)]
        listing: Listing,
        name: &'static str,
    }
    let shown = [Shown {
        listing: listing(FOCUS, "1.0.0"),
        name: "Focus",
    }];
    let file = sign_catalog(&shown, EXPIRES, &key(9));
    assert_eq!(file.catalog["listings"][0]["name"], "Focus");
    let catalog = verify(&file, EXPIRES - 1).unwrap();
    assert_eq!(catalog.listings, [listing(FOCUS, "1.0.0")]);
}

#[test]
fn a_catalog_over_the_limit_or_of_another_version_is_refused_unread() {
    assert_eq!(CATALOG_LIMIT, 16_777_216, "16 MB");
    assert_eq!(REVOCATIONS_LIMIT, 4_194_304, "4 MB");
    let big = vec![b' '; CATALOG_LIMIT + 1];
    assert_eq!(
        CatalogFile::parse(&big),
        Err(CatalogError::Unread(Unread::TooLarge))
    );
    let mut at_limit = sign_catalog::<Listing>(&[], EXPIRES, &key(9)).to_json();
    at_limit.push_str(&" ".repeat(CATALOG_LIMIT - at_limit.len()));
    assert!(CatalogFile::parse(at_limit.as_bytes()).is_ok(), "exactly");
    assert_eq!(
        CatalogFile::parse(br#"{"v":2}"#),
        Err(CatalogError::Unread(Unread::Newer(2)))
    );
    assert!(matches!(
        CatalogFile::parse(br#"{"v":"1"}"#),
        Err(CatalogError::Unread(Unread::Malformed(e))) if e.contains("not a version number")
    ));
    assert!(matches!(
        CatalogFile::parse(b"nope"),
        Err(CatalogError::Unread(Unread::Malformed(_)))
    ));
    assert!(matches!(
        CatalogFile::parse(br#"{"v":1,"catalog":{}}"#),
        Err(CatalogError::Unread(Unread::Malformed(_)))
    ));
}

#[test]
fn a_catalog_signed_by_a_key_the_host_does_not_ship_is_refused() {
    let file = sign_catalog::<Listing>(&[], EXPIRES, &key(3));
    assert_eq!(
        verify(&file, 0),
        Err(CatalogError::UnknownKey(public(3).to_string()))
    );
}

#[test]
fn a_changed_or_forged_catalog_is_refused() {
    let mut file = sign_catalog(&[listing(FOCUS, "1.0.0")], EXPIRES, &key(9));
    file.catalog["listings"][0]["version"] = "1.0.1".into();
    assert_eq!(verify(&file, 0), Err(CatalogError::BadSignature));

    // Signed by another key but naming a shipped one.
    let mut forged = sign_catalog::<Listing>(&[], EXPIRES, &key(3));
    forged.key = public(9).to_string();
    assert_eq!(verify(&forged, 0), Err(CatalogError::BadSignature));

    // A signature over the same object for another purpose doesn't count.
    let mut replayed = sign_catalog::<Listing>(&[], EXPIRES, &key(9));
    replayed.signature = key(9).sign_raw(canonical(&replayed.catalog).as_bytes());
    assert_eq!(verify(&replayed, 0), Err(CatalogError::BadSignature));
}

#[test]
fn a_catalog_is_refused_once_its_expiry_is_reached() {
    let file = sign_catalog::<Listing>(&[], EXPIRES, &key(9));
    assert!(verify(&file, EXPIRES - 1).is_ok());
    assert_eq!(verify(&file, EXPIRES), Err(CatalogError::Expired(EXPIRES)));
    assert_eq!(
        CatalogFile::parse(file.to_json().as_bytes())
            .unwrap()
            .verify(&markets(), SystemTime::UNIX_EPOCH - Duration::from_secs(1)),
        Ok(Catalog {
            marketplace: MARKET.to_owned(),
            expires: EXPIRES,
            listings: Vec::new()
        }),
        "a clock before 1970 reads as 1970"
    );
}

#[test]
fn a_catalog_with_a_listing_that_does_not_read_is_refused_whole() {
    let refused = |field: &str, value: Value| {
        let file = resigned(|c| c["listings"][0][field] = value, 9);
        match verify(&file, 0) {
            Err(CatalogError::Unread(Unread::Malformed(e))) => e,
            other => panic!("{field}: {other:?}"),
        }
    };
    assert!(refused("id", json!("not an id")).starts_with("listings[0]: "));
    assert!(refused("version", json!("1.0")).contains("not a semver version"));
    assert!(refused("notcho", json!("soon")).contains("not a semver range"));
    assert!(refused("url", json!("http://example.com/p")).contains("not an https URL"));
    assert!(refused("url", json!("https://10.0.0.1/p")).contains("not an https URL"));
    assert!(refused("sha256", json!("sha256:00")).contains("not a sha256: hash"));
    assert!(refused("size", json!(0)).contains("not a package's size"));
    assert!(refused("developer", json!(1)).starts_with("catalog: "));
}

#[test]
fn a_listing_s_other_fields_are_signed_but_not_read() {
    let file = resigned(|c| c["listings"][0]["price"] = json!({ "usd": 199 }), 9);
    let catalog = verify(&file, 0).unwrap();
    assert_eq!(catalog.listings, [listing(FOCUS, "1.0.0")]);
    let mut changed = file;
    changed.catalog["listings"][0]["price"] = json!({ "usd": 1 });
    assert_eq!(verify(&changed, 0), Err(CatalogError::BadSignature));
}

#[test]
fn a_catalog_error_says_which_check_failed() {
    let text = |e: CatalogError| e.to_string().replace(['\u{2068}', '\u{2069}'], "");
    assert_eq!(
        text(CatalogError::Unread(Unread::TooLarge)),
        "the document is too large"
    );
    assert_eq!(
        text(CatalogError::Unread(Unread::Malformed("x".into()))),
        "the document is not valid: x"
    );
    assert_eq!(
        text(CatalogError::Unread(Unread::Newer(2))),
        "the document is version 2: a newer notcho is needed to read it"
    );
    assert_eq!(
        text(CatalogError::UnknownKey("ed25519:x".into())),
        "the catalog is signed by ed25519:x, which isn't a marketplace key this notcho knows"
    );
    assert_eq!(
        text(CatalogError::BadSignature),
        "the marketplace's signature doesn't match the catalog"
    );
    assert_eq!(
        text(CatalogError::Expired(5)),
        "the catalog expired at 5 (seconds since 1970, UTC): it may be an old copy"
    );
}

#[test]
fn the_revocation_list_reads_each_kind_of_entry() {
    let list = RevocationList {
        v: 1,
        revocations: vec![revoke(&key(9), &public(2))],
        blocks: vec![block(&key(9), FOCUS, "1.3.0", "malware", 0)],
        unblocks: vec![unblock(&key(9), &block(&key(9), FOCUS, "1.2.0", "spam", 0))],
        ..RevocationList::default()
    };
    let json = serde_json::to_string(&list).unwrap();
    assert_eq!(RevocationList::parse(json.as_bytes()), Ok(list));
    assert_eq!(
        RevocationList::parse(br#"{"v":1}"#),
        Ok(RevocationList {
            v: 1,
            ..RevocationList::default()
        }),
        "every section is optional"
    );
    assert_eq!(
        RevocationList::parse(&vec![b' '; REVOCATIONS_LIMIT + 1]),
        Err(Unread::TooLarge)
    );
    assert_eq!(RevocationList::parse(br#"{"v":3}"#), Err(Unread::Newer(3)));
}

#[test]
fn a_block_verifies_only_with_the_marketplace_key_that_signed_it() {
    let blocked = block(&key(9), FOCUS, ">=1.3.0 <1.3.2", "malware", 0);
    assert!(blocked.verify_by(&public(9)));
    assert!(!blocked.verify_by(&public(8)));
    let mut changed = blocked.clone();
    changed.versions = "*".to_owned();
    assert!(!changed.verify_by(&public(9)), "the range is signed");
    let mut reason = blocked;
    reason.reason = "spam".to_owned();
    assert!(!reason.verify_by(&public(9)), "the reason is signed");
    let mut later = block(&key(9), FOCUS, ">=1.3.0 <1.3.2", "malware", 0);
    later.at = 5;
    assert!(!later.verify_by(&public(9)), "the time is signed");
    let again = block(&key(9), FOCUS, ">=1.3.0 <1.3.2", "malware", 5);
    assert_ne!(
        again.signature,
        block(&key(9), FOCUS, ">=1.3.0 <1.3.2", "malware", 0).signature,
        "the same block made again later is another block"
    );

    // A key revocation's signature can't be replayed as a block.
    let revocation = revoke(&key(9), &public(2));
    let replayed = Block {
        signature: revocation.signature,
        ..block(&key(9), FOCUS, "*", "", 0)
    };
    assert!(!replayed.verify_by(&public(9)));
}

#[test]
fn an_unblock_names_its_block_and_verifies_only_with_the_marketplace_key_that_signed_it() {
    let blocked = block(&key(9), FOCUS, "1.3.0", "malware", 7);
    let lifted = unblock(&key(9), &blocked);
    assert_eq!(lifted.plugin, FOCUS);
    assert_eq!(lifted.block, blocked.signature);
    assert!(lifted.names(&blocked));
    assert!(!lifted.names(&block(&key(9), FOCUS, "1.3.0", "malware", 8)));
    assert!(lifted.verify_by(&public(9)));
    assert!(!lifted.verify_by(&public(8)));
    let other = Unblock {
        block: block(&key(9), FOCUS, "*", "malware", 7).signature,
        ..lifted.clone()
    };
    assert!(!other.verify_by(&public(9)), "the block it names is signed");
    let plugin = Unblock {
        plugin: "com.example.other".to_owned(),
        ..lifted.clone()
    };
    assert!(!plugin.verify_by(&public(9)), "the plugin is signed");

    // A block's signature can't be replayed as an unblock.
    let replayed = Unblock {
        signature: blocked.signature.clone(),
        ..lifted
    };
    assert!(!replayed.verify_by(&public(9)));
}

#[test]
fn a_block_covers_its_plugin_s_versions_in_its_range_only() {
    let blocked = block(&key(9), FOCUS, ">=1.3.0 <1.3.2", "malware", 0);
    assert!(blocked.covers(FOCUS, "1.3.0"));
    assert!(blocked.covers(FOCUS, "1.3.1"));
    assert!(!blocked.covers(FOCUS, "1.3.2"));
    assert!(!blocked.covers(FOCUS, "1.2.9"));
    assert!(!blocked.covers("com.example.other", "1.3.0"));
    assert!(!block(&key(9), FOCUS, "not a range", "", 0).covers(FOCUS, "1.3.0"));
}
