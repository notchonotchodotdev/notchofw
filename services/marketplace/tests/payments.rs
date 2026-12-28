//! Prices, checkout, purchases and licenses (ADR 0033; NOT-487) on the fakes.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use notcho_core::catalog::REVOCATIONS_LIMIT;
use notcho_core::license::{GRACE, Kind, LicenseFile, refresh_request};
use notcho_core::signature::DeveloperKey;
use notcho_marketplace::accounts::{Error as AccountError, Principal};
use notcho_marketplace::community::{Action, Moderation};
use notcho_marketplace::listings::{self, REBUILD_SECONDS, State};
use notcho_marketplace::payments::{
    Activation, CHECKOUT_REUSE, Cutover, Entitlement, Entry, Error, MAX_LICENSE_REVOCATIONS, Model,
    Period, Price, Revoked, is_price,
};
use notcho_marketplace::ports::Clock;
use notcho_marketplace::store::{Account, Token};
use support::listing_contract::version as record;
use support::payments::{
    ID, SECRET, Shop, device, event, event_net, one_time, signed, subscription,
};
use support::{BrokenStore, MemoryStore, REVIEWERS, START};

const DAY: i64 = 86_400;
const IP: &str = "192.0.2.1";

fn account(error: AccountError) -> Error {
    Error::Listing(listings::Error::Account(error))
}

fn activation(license: &str, n: u8) -> Activation {
    Activation {
        license: license.to_owned(),
        device: device(n),
    }
}

#[test]
fn prices_are_the_listed_steps() {
    for cents in [199, 999, 1099, 4999, 5499, 5999, 99_999] {
        assert!(is_price(cents), "{cents}");
    }
    for cents in [0, 99, 200, 1000, 5099, 5199, 5799, 100_499, 104_999] {
        assert!(!is_price(cents), "{cents}");
    }
}

#[tokio::test]
async fn the_owner_prices_a_listing_and_anyone_reads_it() {
    let shop = Shop::new();
    let ada = shop.listed().await;
    let free = shop.payments.price(ID).await.unwrap();
    assert_eq!((free.price, free.cutover), (Price::FREE, None));
    let price = Price {
        versions: Some("1.x".to_owned()),
        trial_days: Some(7),
        ..one_time(499)
    };
    let set = shop.payments.set_price(&ada, ID, &price).await.unwrap();
    assert_eq!(set.price, price);
    assert_eq!(shop.payments.price(ID).await.unwrap(), set);
    assert_eq!(
        shop.payments.price("com.example.none").await,
        Err(account(AccountError::NotFound))
    );
}

#[tokio::test]
async fn only_the_owner_with_a_publish_token_prices_a_listing() {
    let shop = Shop::new();
    shop.listed().await;
    let bob = shop.buyer("bob@example.com").await;
    let price = one_time(499);
    assert_eq!(
        shop.payments.set_price(&bob, ID, &price).await,
        Err(account(AccountError::Forbidden))
    );
    let eve = shop
        .world
        .publisher("eve@example.com", &support::packages::key(2))
        .await;
    assert_eq!(
        shop.payments.set_price(&eve, ID, &price).await,
        Err(account(AccountError::Forbidden))
    );
    assert_eq!(
        shop.payments
            .set_price(&eve, "com.example.none", &price)
            .await,
        Err(account(AccountError::NotFound))
    );
}

#[tokio::test]
async fn a_price_is_checked() {
    let shop = Shop::new();
    let ada = shop.listed().await;
    let refused = [
        (one_time(500), "cents"),
        (
            Price {
                cents: 199,
                ..Price::FREE
            },
            "cents",
        ),
        (
            Price {
                versions: Some("nope!".to_owned()),
                ..one_time(199)
            },
            "versions",
        ),
        (
            Price {
                versions: Some("1.x".to_owned()),
                ..subscription(199)
            },
            "versions",
        ),
        (
            Price {
                period: None,
                ..subscription(199)
            },
            "period",
        ),
        (
            Price {
                period: Some(Period::Yearly),
                ..one_time(199)
            },
            "period",
        ),
        (
            Price {
                trial_days: Some(10),
                ..one_time(199)
            },
            "trial_days",
        ),
        (
            Price {
                trial_days: Some(7),
                ..Price::FREE
            },
            "trial_days",
        ),
    ];
    for (price, field) in refused {
        let Err(Error::Listing(listings::Error::Account(AccountError::InvalidInput(f, _)))) =
            shop.payments.set_price(&ada, ID, &price).await
        else {
            panic!("{price:?} passed");
        };
        assert_eq!(f, field, "{price:?}");
    }
}

#[tokio::test]
async fn going_paid_records_the_cutover_once() {
    let shop = Shop::new();
    let ada = shop.listed().await;
    for (version, state) in [("1.1.0", State::Published), ("2.0.0", State::InReview)] {
        let mut row = record(ID, version, state, START);
        row.account_id = ada.account.id.clone();
        shop.world.store.insert_version(&row).await.unwrap();
    }
    // Free to free records none.
    let free = shop
        .payments
        .set_price(&ada, ID, &Price::FREE)
        .await
        .unwrap();
    assert_eq!(free.cutover, None);
    shop.world.clock.advance(10);
    let paid = shop
        .payments
        .set_price(&ada, ID, &one_time(299))
        .await
        .unwrap();
    let cutover = Cutover {
        at: START + 10 + 60,
        version: Some("1.1.0".to_owned()),
    };
    assert_eq!(
        paid.cutover.as_ref().map(|c| &c.version),
        Some(&cutover.version)
    );
    let at = paid.cutover.as_ref().unwrap().at;
    shop.world.clock.advance(10);
    let again = shop
        .payments
        .set_price(&ada, ID, &subscription(299))
        .await
        .unwrap();
    assert_eq!(again.cutover.unwrap().at, at);

    // A listing priced before anything was published grandfathers nothing.
    let shop = Shop::new();
    let ada = shop
        .world
        .publisher("ada@example.com", &support::packages::key(1))
        .await;
    let input = notcho_marketplace::listings::ListingInput {
        kind: notcho_marketplace::listings::Kind::Plugin,
        name: "Focus".to_owned(),
        summary: "Keeps you on task".to_owned(),
        description: String::new(),
        categories: vec![],
        homepage: None,
        source: None,
        support: None,
        icon: None,
        screenshots: vec![],
    };
    shop.world
        .listings
        .put_listing(&ada, ID, &input)
        .await
        .unwrap();
    let paid = shop
        .payments
        .set_price(&ada, ID, &one_time(299))
        .await
        .unwrap();
    assert_eq!(paid.cutover.unwrap().version, None);
}

#[tokio::test]
async fn the_model_only_changes_forward() {
    let shop = Shop::new();
    let ada = shop.priced(&one_time(299)).await;
    // A new one-time price, then a subscription.
    shop.payments
        .set_price(&ada, ID, &one_time(999))
        .await
        .unwrap();
    shop.payments
        .set_price(&ada, ID, &subscription(299))
        .await
        .unwrap();
    for back in [one_time(299), Price::FREE] {
        assert_eq!(
            shop.payments.set_price(&ada, ID, &back).await,
            Err(Error::PriceChangeRefused)
        );
    }
    let shop = Shop::new();
    let ada = shop.priced(&one_time(299)).await;
    assert_eq!(
        shop.payments.set_price(&ada, ID, &Price::FREE).await,
        Err(Error::PriceChangeRefused)
    );
}

#[tokio::test]
async fn a_price_change_racing_another_is_a_conflict() {
    let store = Arc::new(MemoryStore::default());
    let shop = Shop::with_store(store.clone());
    let ada = shop.listed().await;
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(
        shop.payments.set_price(&ada, ID, &one_time(299)).await,
        Err(account(AccountError::Conflict))
    );
    // The database down.
    store.fail_changes.store(true, Ordering::SeqCst);
    let Err(Error::Listing(listings::Error::Account(AccountError::Internal(_)))) =
        shop.payments.set_price(&ada, ID, &one_time(299)).await
    else {
        panic!("priced without a database");
    };
}

#[tokio::test]
async fn a_buyer_checks_out_a_paid_listing() {
    let shop = Shop::new();
    shop.priced(&Price {
        versions: Some("1.x".to_owned()),
        ..one_time(499)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let made = shop.payments.checkout(&bob, ID, IP, None).await.unwrap();
    assert!(made.order.starts_with("ord_"), "{}", made.order);
    assert_eq!(
        made.url,
        format!("https://pay.test/checkout/{}", made.order)
    );
    let sent = shop.vendor.checkouts.lock().unwrap()[0].clone();
    assert_eq!(sent.id, made.order);
    assert_eq!(sent.account_id, bob.account.id);
    assert_eq!(sent.price.cents, 499);
    assert_eq!(sent.price.versions.as_deref(), Some("1.x"));
    assert_eq!(shop.store.order(&made.order).await.unwrap(), Some(sent));
}

#[tokio::test]
async fn checkout_refuses_free_and_unknown_listings_and_a_failing_vendor() {
    let shop = Shop::new();
    let ada = shop.listed().await;
    let bob = shop.buyer("bob@example.com").await;
    assert_eq!(
        shop.payments.checkout(&bob, ID, IP, None).await,
        Err(Error::NotForSale)
    );
    assert_eq!(
        shop.payments
            .checkout(&bob, "com.example.none", IP, None)
            .await,
        Err(account(AccountError::NotFound))
    );
    shop.payments
        .set_price(&ada, ID, &one_time(199))
        .await
        .unwrap();
    shop.vendor.down.store(true, Ordering::SeqCst);
    assert_eq!(
        shop.payments.checkout(&bob, ID, IP, None).await,
        Err(Error::Vendor("vendor down".to_owned()))
    );
}

#[tokio::test]
async fn checkout_refuses_an_account_holding_a_live_license() {
    let shop = Shop::new();
    let ada = shop
        .priced(&Price {
            trial_days: Some(7),
            ..one_time(199)
        })
        .await;
    let bob = shop.buyer("bob@example.com").await;
    // A trial doesn't count, nor a license of another listing.
    shop.payments.trial(&bob, ID).await.unwrap();
    let mut elsewhere =
        support::payment_contract::license("lic_x", &bob.account.id, None, Kind::Purchase);
    elsewhere.listing_id = "com.example.other".to_owned();
    assert!(shop.store.insert_license(&elsewhere).await.unwrap());
    let license = shop.bought(&bob, None).await;
    assert_eq!(
        shop.payments.checkout(&bob, ID, IP, None).await,
        Err(Error::AlreadyOwned)
    );
    // A paid upgrade: a new range sells again.
    let upgrade = Price {
        versions: Some("2.x".to_owned()),
        ..one_time(199)
    };
    shop.payments.set_price(&ada, ID, &upgrade).await.unwrap();
    assert!(shop.payments.checkout(&bob, ID, IP, None).await.is_ok());
    // A revoked license doesn't count.
    shop.payments
        .set_price(&ada, ID, &one_time(199))
        .await
        .unwrap();
    shop.payments.revoke(&license, "refund").await.unwrap();
    assert!(shop.payments.checkout(&bob, ID, IP, None).await.is_ok());

    // A subscription counts until its period ends: in its grace it sells again (NOT-544).
    let shop = Shop::new();
    shop.priced(&subscription(299)).await;
    let bob = shop.buyer("bob@example.com").await;
    let end = shop.world.clock.now() + 30 * DAY;
    shop.bought(&bob, Some(end)).await;
    shop.world.clock.advance(30 * DAY - 1);
    assert_eq!(
        shop.payments.checkout(&bob, ID, IP, None).await,
        Err(Error::AlreadyOwned)
    );
    shop.world.clock.advance(1);
    assert!(shop.payments.checkout(&bob, ID, IP, None).await.is_ok());
}

#[tokio::test]
async fn a_payment_makes_the_license_once() {
    let shop = Shop::new();
    shop.priced(&Price {
        versions: Some("1.x".to_owned()),
        ..one_time(199)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let order = shop
        .payments
        .checkout(&bob, ID, IP, None)
        .await
        .unwrap()
        .order;
    // A period end on a one-time payment is ignored.
    let paid = event("paid", "e1", &order, Some(5));
    shop.payments.webhook(&signed(SECRET), &paid).await.unwrap();
    let held = shop.store.licenses_of(&bob.account.id).await.unwrap();
    assert_eq!(held.len(), 1);
    let license = &held[0];
    assert!(license.id.starts_with("lic_"), "{}", license.id);
    assert_eq!(
        (
            license.kind,
            license.versions.as_deref(),
            license.period_end
        ),
        (Kind::Purchase, Some("1.x"), None)
    );
    assert_eq!(license.order_id.as_deref(), Some(order.as_str()));
    // The same event again, and another event paying the same order, make no second license.
    shop.payments.webhook(&signed(SECRET), &paid).await.unwrap();
    let other = event("paid", "e2", &order, None);
    shop.payments
        .webhook(&signed(SECRET), &other)
        .await
        .unwrap();
    assert_eq!(
        shop.store.licenses_of(&bob.account.id).await.unwrap().len(),
        1
    );
    // An event id handled before is a no-op, whatever it says now.
    let order2 = shop
        .payments
        .checkout(&shop.buyer("cy@example.com").await, ID, IP, None)
        .await
        .unwrap();
    let replay = event("paid", "e1", &order2.order, None);
    shop.payments
        .webhook(&signed(SECRET), &replay)
        .await
        .unwrap();
    assert!(shop.store.licenses_of("nobody").await.unwrap().is_empty());
    let cy = shop
        .store
        .order(&order2.order)
        .await
        .unwrap()
        .unwrap()
        .account_id;
    assert!(shop.store.licenses_of(&cy).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_subscription_payment_needs_its_period_end_and_renewals_move_it() {
    let shop = Shop::new();
    shop.priced(&subscription(299)).await;
    let bob = shop.buyer("bob@example.com").await;
    let order = shop
        .payments
        .checkout(&bob, ID, IP, None)
        .await
        .unwrap()
        .order;
    let Err(Error::Listing(listings::Error::Account(AccountError::InvalidInput(field, _)))) = shop
        .payments
        .webhook(&signed(SECRET), &event("paid", "e1", &order, None))
        .await
    else {
        panic!("a subscription paid without its end");
    };
    assert_eq!(field, "period_end");
    // Not recorded, so the vendor's retry with the end works.
    let paid = event("paid", "e1", &order, Some(START + 30 * DAY));
    shop.payments.webhook(&signed(SECRET), &paid).await.unwrap();
    let license = &shop.store.licenses_of(&bob.account.id).await.unwrap()[0];
    assert_eq!(
        (license.kind, license.period_end),
        (Kind::Subscription, Some(START + 30 * DAY))
    );
    let renewed = event("renewed", "e2", &order, Some(START + 60 * DAY));
    shop.payments
        .webhook(&signed(SECRET), &renewed)
        .await
        .unwrap();
    let older = event("renewed", "e3", &order, Some(START + 45 * DAY));
    shop.payments
        .webhook(&signed(SECRET), &older)
        .await
        .unwrap();
    let license = shop.store.license(&license.id).await.unwrap().unwrap();
    assert_eq!(license.period_end, Some(START + 60 * DAY));
}

#[tokio::test]
async fn the_webhook_refuses_bad_signatures_and_unknown_orders_and_records_the_rest() {
    let shop = Shop::new();
    shop.priced(&subscription(299)).await;
    let body = event("paid", "e1", "ord_none", None);
    assert_eq!(
        shop.payments.webhook(&signed("forged"), &body).await,
        Err(Error::BadWebhook("bad signature".to_owned()))
    );
    assert_eq!(
        shop.payments.webhook(&signed(SECRET), &body).await,
        Err(Error::UnknownOrder)
    );
    assert!(!shop.store.seen_event("e1").await.unwrap());
    // A renewal before its payment has nothing to renew.
    let bob = shop.buyer("bob@example.com").await;
    let order = shop
        .payments
        .checkout(&bob, ID, IP, None)
        .await
        .unwrap()
        .order;
    let renewed = event("renewed", "e2", &order, Some(START));
    assert_eq!(
        shop.payments.webhook(&signed(SECRET), &renewed).await,
        Err(Error::UnknownOrder)
    );
    // Anything else is recorded and ignored: a cancelled subscription lapses at its period end.
    let cancelled = event("cancelled", "e3", &order, None);
    shop.payments
        .webhook(&signed(SECRET), &cancelled)
        .await
        .unwrap();
    assert!(shop.store.seen_event("e3").await.unwrap());
    assert!(
        shop.store
            .licenses_of(&bob.account.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_trial_starts_once_per_account_and_listing() {
    let shop = Shop::new();
    let ada = shop.listed().await;
    let bob = shop.buyer("bob@example.com").await;
    assert_eq!(shop.payments.trial(&bob, ID).await, Err(Error::NotForSale));
    shop.payments
        .set_price(&ada, ID, &one_time(199))
        .await
        .unwrap();
    assert_eq!(shop.payments.trial(&bob, ID).await, Err(Error::NoTrial));
    let trial = Price {
        trial_days: Some(14),
        versions: Some("1.x".to_owned()),
        ..one_time(199)
    };
    shop.payments.set_price(&ada, ID, &trial).await.unwrap();
    let now = shop.world.clock.now();
    let view = shop.payments.trial(&bob, ID).await.unwrap();
    assert!(view.id.starts_with("lic_"));
    assert_eq!(
        (
            view.kind,
            view.expires,
            view.versions.as_deref(),
            view.devices.len()
        ),
        (Kind::Trial, Some(now + 14 * DAY), Some("1.x"), 0)
    );
    assert_eq!((view.listing.as_str(), view.plugin.as_str()), (ID, ID));
    assert_eq!(shop.payments.trial(&bob, ID).await, Err(Error::TrialUsed));
    // Even once it ended.
    shop.world.clock.advance(15 * DAY);
    assert_eq!(shop.payments.trial(&bob, ID).await, Err(Error::TrialUsed));
    let cy = shop.buyer("cy@example.com").await;
    assert!(shop.payments.trial(&cy, ID).await.is_ok());
}

/// `file` read with the license key, checked against `shop`'s signer.
fn read(shop: &Shop, file: &LicenseFile) -> notcho_core::license::License {
    file.verify(&[shop.world.signer.license_key()]).unwrap()
}

#[tokio::test]
async fn activating_signs_a_purchase_token_for_the_device() {
    let shop = Shop::new();
    shop.priced(&Price {
        versions: Some("1.x".to_owned()),
        ..one_time(199)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let id = shop.bought(&bob, None).await;
    let now = shop.world.clock.now();
    let token = shop
        .payments
        .activate(&bob, &activation(&id, 1))
        .await
        .unwrap();
    let license = read(&shop, &token);
    assert_eq!(license.id, id);
    assert_eq!(
        (license.plugin.as_str(), license.kind),
        (ID, Kind::Purchase)
    );
    assert_eq!(license.versions.as_deref(), Some("1.x"));
    assert_eq!(license.device, device(1));
    assert_eq!(license.issued, now as u64);
    assert_eq!(license.expires, None);
    assert_eq!(license.refresh, Some((now + 30 * DAY) as u64));
}

#[tokio::test]
async fn subscription_and_trial_tokens_expire() {
    let shop = Shop::new();
    shop.priced(&Price {
        trial_days: Some(7),
        ..subscription(299)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let now = shop.world.clock.now();
    let end = now + 30 * DAY;
    let id = shop.bought(&bob, Some(end)).await;
    let license = read(
        &shop,
        &shop
            .payments
            .activate(&bob, &activation(&id, 1))
            .await
            .unwrap(),
    );
    assert_eq!(license.kind, Kind::Subscription);
    assert_eq!(license.expires, Some((end as u64) + GRACE));
    assert_eq!(license.refresh, Some((end - 3 * DAY) as u64));
    // Within 3 days of the end, refresh now.
    shop.world.clock.advance(29 * DAY);
    let later = shop.world.clock.now();
    let license = read(
        &shop,
        &shop
            .payments
            .activate(&bob, &activation(&id, 1))
            .await
            .unwrap(),
    );
    assert_eq!(license.refresh, Some(later as u64));

    let cy = shop.buyer("cy@example.com").await;
    let trial = shop.payments.trial(&cy, ID).await.unwrap();
    let license = read(
        &shop,
        &shop
            .payments
            .activate(&cy, &activation(&trial.id, 2))
            .await
            .unwrap(),
    );
    assert_eq!(license.kind, Kind::Trial);
    assert_eq!(license.expires, Some(trial.expires.unwrap() as u64));
    assert_eq!(license.refresh, None);
}

#[tokio::test]
async fn a_license_takes_five_devices_and_the_same_one_again() {
    let shop = Shop::new();
    shop.priced(&one_time(199)).await;
    let bob = shop.buyer("bob@example.com").await;
    let id = shop.bought(&bob, None).await;
    for n in 1..=5 {
        shop.payments
            .activate(&bob, &activation(&id, n))
            .await
            .unwrap();
    }
    assert!(
        shop.payments
            .activate(&bob, &activation(&id, 3))
            .await
            .is_ok()
    );
    assert_eq!(
        shop.payments.activate(&bob, &activation(&id, 6)).await,
        Err(Error::DeviceLimit)
    );
    assert_eq!(Error::DeviceLimit.code(), "device_limit");
    let views = shop.payments.licenses(&bob).await.unwrap();
    assert_eq!(views[0].devices.len(), 5);
}

#[tokio::test]
async fn only_the_owner_activates_a_live_license_on_a_device_key() {
    let shop = Shop::new();
    shop.priced(&Price {
        trial_days: Some(7),
        ..subscription(299)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let end = shop.world.clock.now() + 30 * DAY;
    let id = shop.bought(&bob, Some(end)).await;
    let cy = shop.buyer("cy@example.com").await;
    let not_found = Err(account(AccountError::NotFound));
    assert_eq!(
        shop.payments.activate(&cy, &activation(&id, 1)).await,
        not_found
    );
    assert_eq!(
        shop.payments
            .activate(&bob, &activation("lic_none", 1))
            .await,
        not_found
    );
    let bad = Activation {
        license: id.clone(),
        device: "rsa:abc".to_owned(),
    };
    let Err(Error::Listing(listings::Error::Account(AccountError::InvalidInput(field, _)))) =
        shop.payments.activate(&bob, &bad).await
    else {
        panic!("a bad device key passed");
    };
    assert_eq!(field, "device");
    // The license key's signer down.
    shop.world.signer.down.store(true, Ordering::SeqCst);
    let Err(Error::Listing(listings::Error::Account(AccountError::Upstream(_)))) =
        shop.payments.activate(&bob, &activation(&id, 1)).await
    else {
        panic!("signed without the signer");
    };
    shop.world.signer.down.store(false, Ordering::SeqCst);
    // A trial past its end, a subscription past its grace, and a revoked license have ended.
    let trial = shop.payments.trial(&cy, ID).await.unwrap();
    shop.world.clock.advance(7 * DAY);
    let ended = Err(Error::Ended);
    assert_eq!(
        shop.payments.activate(&cy, &activation(&trial.id, 1)).await,
        ended
    );
    assert!(
        shop.payments
            .activate(&bob, &activation(&id, 1))
            .await
            .is_ok()
    );
    shop.world.clock.advance(23 * DAY + GRACE as i64);
    assert_eq!(
        shop.payments.activate(&bob, &activation(&id, 1)).await,
        ended
    );
    let dee = shop.buyer("dee@example.com").await;
    let end = shop.world.clock.now() + 30 * DAY;
    let id = shop.bought(&dee, Some(end)).await;
    shop.payments.revoke(&id, "refund").await.unwrap();
    assert_eq!(
        shop.payments.activate(&dee, &activation(&id, 1)).await,
        ended
    );
}

#[tokio::test]
async fn a_device_refreshes_its_tokens_without_an_account() {
    let shop = Shop::new();
    shop.priced(&Price {
        trial_days: Some(7),
        ..one_time(199)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let bought = shop.bought(&bob, None).await;
    let trial = shop.payments.trial(&bob, ID).await.unwrap().id;
    let revoked = {
        let cy = shop.buyer("cy@example.com").await;
        let id = shop.bought(&cy, None).await;
        shop.payments
            .activate(&cy, &activation(&id, 1))
            .await
            .unwrap();
        shop.payments.revoke(&id, "refund").await.unwrap();
        // Revoking again keeps the first reason.
        shop.payments.revoke(&id, "chargeback").await.unwrap();
        let kept = shop.store.license(&id).await.unwrap().unwrap();
        assert_eq!(kept.revoke_reason.as_deref(), Some("refund"));
        id
    };
    let key = DeveloperKey::from_seed([1; 32]);
    shop.payments
        .activate(&bob, &activation(&bought, 1))
        .await
        .unwrap();
    shop.payments
        .activate(&bob, &activation(&trial, 1))
        .await
        .unwrap();
    // Another device's license, and an unknown one, aren't activated on this device.
    let other = shop
        .bought(&shop.buyer("dee@example.com").await, None)
        .await;
    shop.world.clock.advance(8 * DAY);
    let now = shop.world.clock.now() as u64;
    let ids = [&bought, &trial, &revoked, &other, "lic_none"].map(|s| s.to_string());
    let request = refresh_request(&key, &ids, &[], "n1", now);
    let answer = shop.payments.refresh(&request).await.unwrap();
    assert_eq!(answer.tokens.len(), 1);
    let fresh = read(&shop, &answer.tokens[0]);
    assert_eq!((fresh.id.as_str(), fresh.issued), (bought.as_str(), now));
    let reasons: Vec<(&str, &str)> = answer
        .ended
        .iter()
        .map(|e| (e.license.as_str(), e.reason))
        .collect();
    assert_eq!(
        reasons,
        [
            (trial.as_str(), "expired"),
            (revoked.as_str(), "revoked"),
            (other.as_str(), "not_activated"),
            ("lic_none", "not_activated"),
        ]
    );
}

#[tokio::test]
async fn a_device_claims_the_tokens_activated_on_it_for_the_plugins_it_asks_about() {
    // NOT-537: Buy… and Restore Purchase… complete without a deep link.
    let shop = Shop::new();
    shop.priced(&Price {
        trial_days: Some(7),
        ..one_time(199)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let key = DeveloperKey::from_seed([1; 32]);
    let plugins = [ID.to_owned()];
    let claim = async |nonce: &str, licenses: &[String], plugins: &[String]| {
        let now = shop.world.clock.now() as u64;
        let request = refresh_request(&key, licenses, plugins, nonce, now);
        shop.payments.refresh(&request).await.unwrap()
    };
    let claimed = |answer: &notcho_marketplace::payments::Refreshed| {
        (answer.tokens.iter())
            .map(|t| read(&shop, t).id)
            .collect::<Vec<_>>()
    };
    // Nothing activated on this device: nothing to claim, and nothing about anyone's licenses.
    let trial = shop.payments.trial(&bob, ID).await.unwrap().id;
    let answer = claim("n0", &[], &plugins).await;
    assert!(answer.tokens.is_empty() && answer.ended.is_empty());

    // The restore page activated the trial on it: claimed, and its refresh recorded.
    (shop.payments.activate(&bob, &activation(&trial, 1)))
        .await
        .unwrap();
    assert_eq!(claimed(&claim("n1", &[], &plugins).await), [trial.as_str()]);
    let devices = shop.store.devices(&trial).await.unwrap();
    assert_eq!(devices[0].refreshed_at, Some(shop.world.clock.now()));

    // Bought too: the purchase is claimed rather than the trial, one token per plugin.
    let bought = shop.bought(&bob, None).await;
    (shop.payments.activate(&bob, &activation(&bought, 1)))
        .await
        .unwrap();
    let answer = claim("n2", &[], &plugins).await;
    assert_eq!(claimed(&answer), [bought.as_str()]);
    let token = read(&shop, &answer.tokens[0]);
    assert_eq!((token.plugin.as_str(), token.device), (ID, device(1)));
    // One it asks about by id isn't sent twice; a plugin it doesn't ask about isn't sent.
    let asked = claim("n3", std::slice::from_ref(&bought), &plugins).await;
    assert_eq!(claimed(&asked), [bought.as_str()]);
    assert!(claim("n4", &[], &[]).await.tokens.is_empty());
    let other = ["com.example.other".to_owned()];
    assert!(claim("n5", &[], &other).await.tokens.is_empty());
    // Another device claims nothing of it.
    let now = shop.world.clock.now() as u64;
    let stranger = DeveloperKey::from_seed([2; 32]);
    let request = refresh_request(&stranger, &[], &plugins, "n6", now);
    let answer = shop.payments.refresh(&request).await.unwrap();
    assert!(answer.tokens.is_empty() && answer.ended.is_empty());

    // An ended license isn't claimed: revoked, then the trial expired.
    shop.payments.revoke(&bought, "refund").await.unwrap();
    assert_eq!(claimed(&claim("n7", &[], &plugins).await), [trial]);
    shop.world.clock.advance(8 * DAY);
    let answer = claim("n8", &[], &plugins).await;
    assert!(answer.tokens.is_empty() && answer.ended.is_empty());

    // At most 100 plugins at once.
    let hundred: Vec<String> = (0..100).map(|n| format!("com.example.p{n}")).collect();
    assert!(claim("n9", &[], &hundred).await.tokens.is_empty());
    let many: Vec<String> = (0..101).map(|n| format!("com.example.p{n}")).collect();
    let now = shop.world.clock.now() as u64;
    let request = refresh_request(&key, &[], &many, "n10", now);
    let Err(Error::Listing(listings::Error::Account(AccountError::InvalidInput(field, _)))) =
        shop.payments.refresh(&request).await
    else {
        panic!("101 plugins claimed");
    };
    assert_eq!(field, "plugins");
}

#[tokio::test]
async fn restoring_offers_the_accounts_live_licenses_of_the_listing() {
    let shop = Shop::new();
    shop.priced(&Price {
        trial_days: Some(7),
        ..one_time(199)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let trial = shop.payments.trial(&bob, ID).await.unwrap().id;
    let bought = shop.bought(&bob, None).await;
    let ids = async |id: &str| {
        let views = shop.payments.restorable(&bob, id).await.unwrap();
        views.into_iter().map(|v| v.id).collect::<Vec<_>>()
    };
    assert_eq!(ids(ID).await, [trial.clone(), bought.clone()]);
    assert!(ids("com.example.other").await.is_empty());
    // A trial ends at its end; a revoked license isn't offered either.
    shop.world.clock.advance(7 * DAY - 1);
    assert_eq!(ids(ID).await, [trial, bought.clone()]);
    shop.world.clock.advance(1);
    assert_eq!(ids(ID).await, [bought.as_str()]);
    shop.payments.revoke(&bought, "refund").await.unwrap();
    assert!(ids(ID).await.is_empty());
    // Another account's aren't offered.
    let cy = shop.buyer("cy@example.com").await;
    assert!(shop.payments.restorable(&cy, ID).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refresh_is_signed_recent_and_used_once() {
    let shop = Shop::new();
    shop.listed().await;
    let key = DeveloperKey::from_seed([1; 32]);
    let now = shop.world.clock.now() as u64;
    let window = 300;
    for time in [now - window - 1, now + window + 1] {
        let request = refresh_request(&key, &[], &[], &format!("t{time}"), time);
        assert_eq!(shop.payments.refresh(&request).await, Err(Error::Replayed));
    }
    for (nonce, time) in [("a", now - window), ("b", now + window)] {
        let request = refresh_request(&key, &[], &[], nonce, time);
        assert!(shop.payments.refresh(&request).await.is_ok());
    }
    let request = refresh_request(&key, &[], &[], "a", now);
    assert_eq!(shop.payments.refresh(&request).await, Err(Error::Replayed));
    // Another device may use the same nonce.
    let other = DeveloperKey::from_seed([2; 32]);
    assert!(
        shop.payments
            .refresh(&refresh_request(&other, &[], &[], "a", now))
            .await
            .is_ok()
    );
    // Signed by another key.
    let mut forged = refresh_request(&key, &[], &[], "c", now);
    forged.signature = refresh_request(&other, &[], &[], "c", now).signature;
    assert_eq!(
        shop.payments.refresh(&forged).await,
        Err(account(AccountError::BadSignature))
    );
    let hundred: Vec<String> = (0..100).map(|n| format!("lic_{n}")).collect();
    let answer = shop
        .payments
        .refresh(&refresh_request(&key, &hundred, &[], "e", now))
        .await;
    assert_eq!(answer.unwrap().ended.len(), 100);
    let many: Vec<String> = (0..101).map(|n| format!("lic_{n}")).collect();
    let Err(Error::Listing(listings::Error::Account(AccountError::InvalidInput(field, _)))) = shop
        .payments
        .refresh(&refresh_request(&key, &many, &[], "d", now))
        .await
    else {
        panic!("101 licenses refreshed");
    };
    assert_eq!(field, "licenses");
    // The nonces are deleted once their time is refused anyway: 10 minutes on.
    assert_eq!(shop.payments.clean_up().await.unwrap(), 0);
    shop.world.clock.advance(600);
    assert_eq!(shop.payments.clean_up().await.unwrap(), 4);
}

#[tokio::test]
async fn restoring_lists_the_accounts_licenses_and_says_which_are_revoked() {
    let shop = Shop::new();
    shop.priced(&Price {
        trial_days: Some(7),
        ..subscription(299)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let now = shop.world.clock.now();
    let trial = shop.payments.trial(&bob, ID).await.unwrap();
    shop.world.clock.advance(1);
    let paid = shop.bought(&bob, Some(now + 30 * DAY)).await;
    shop.payments
        .activate(&bob, &activation(&paid, 1))
        .await
        .unwrap();
    shop.payments
        .activate(&bob, &activation(&paid, 2))
        .await
        .unwrap();
    let cy = shop.buyer("cy@example.com").await;
    let gone = shop.bought(&cy, Some(now + 30 * DAY)).await;
    shop.world.clock.advance(1);
    shop.payments.revoke(&gone, "refunded").await.unwrap();
    let views = shop.payments.licenses(&bob).await.unwrap();
    assert_eq!(views.len(), 2);
    assert_eq!(views[0], trial);
    assert_eq!(
        (views[1].id.as_str(), views[1].kind),
        (paid.as_str(), Kind::Subscription)
    );
    assert_eq!(views[1].expires, Some(now + 30 * DAY + GRACE as i64));
    assert_eq!(views[1].devices.len(), 2);
    assert_eq!(
        (views[0].revoked.as_ref(), views[1].revoked.as_ref()),
        (None, None)
    );
    let cys = shop.payments.licenses(&cy).await.unwrap();
    let revoked = Revoked {
        at: now + 2,
        reason: "refunded".to_owned(),
    };
    assert_eq!(
        (cys.len(), cys[0].id.as_str(), cys[0].revoked.as_ref()),
        (1, gone.as_str(), Some(&revoked))
    );
    assert_eq!(
        shop.payments.revoke("lic_none", "refund").await,
        Err(account(AccountError::NotFound))
    );
}

#[test]
fn each_error_has_a_stable_code_and_message() {
    let all = [
        (Error::NotForSale, "not_for_sale"),
        (Error::AlreadyOwned, "already_owned"),
        (Error::PriceChangeRefused, "price_change_refused"),
        (Error::NoTrial, "no_trial"),
        (Error::TrialUsed, "trial_used"),
        (Error::DeviceLimit, "device_limit"),
        (Error::Ended, "license_ended"),
        (Error::UnknownOrder, "unknown_order"),
        (Error::BadWebhook("x".to_owned()), "bad_webhook"),
        (Error::Vendor("x".to_owned()), "vendor_unavailable"),
        (Error::Replayed, "replayed"),
        (Error::Disputed, "disputed"),
        (account(AccountError::NotFound), "not_found"),
    ];
    for (error, code) in all {
        assert_eq!(error.code(), code);
        assert!(!error.message().is_empty(), "{code}");
    }
    assert_eq!(Model::OneTime.as_str(), "one-time");
    assert_eq!(Error::NoTrial.message(), "the listing offers no trial");
    assert_eq!(
        Error::DeviceLimit.message(),
        "the license is active on 5 devices; deactivate one first"
    );
}

// Hardening (NOT-535).

async fn delist(shop: &Shop) {
    let takedown = Moderation {
        action: Action::Delist,
        listing_id: ID.to_owned(),
        version: None,
        review_id: None,
        report_id: None,
        actor: "mod".to_owned(),
        reason: "breaks the rules".to_owned(),
        at: START,
    };
    assert!(shop.store.moderate(&takedown).await.unwrap());
}

#[tokio::test]
async fn checkout_and_trials_refuse_a_delisted_listing() {
    let shop = Shop::new();
    shop.priced(&Price {
        trial_days: Some(7),
        ..one_time(199)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    delist(&shop).await;
    let gone = Err(account(AccountError::NotFound));
    assert_eq!(
        shop.payments.checkout(&bob, ID, IP, None).await.map(|_| ()),
        gone
    );
    assert_eq!(shop.payments.trial(&bob, ID).await.map(|_| ()), gone);
    assert!(shop.vendor.checkouts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_owner_cant_buy_or_try_their_own_listing() {
    let shop = Shop::new();
    let ada = shop
        .priced(&Price {
            trial_days: Some(7),
            ..one_time(199)
        })
        .await;
    let ada = shop.buyer(ada.account.email.as_deref().unwrap()).await;
    assert_eq!(
        shop.payments.checkout(&ada, ID, IP, None).await,
        Err(Error::OwnListing)
    );
    assert_eq!(shop.payments.trial(&ada, ID).await, Err(Error::OwnListing));
    assert_eq!(Error::OwnListing.code(), "own_listing");
    assert_eq!(
        Error::OwnListing.message(),
        "you can't buy or try your own listing"
    );
}

#[tokio::test]
async fn checkout_is_rate_limited_per_account_and_per_ip() {
    let shop = Shop::new();
    shop.priced(&one_time(199)).await;
    let limited = Err(account(AccountError::RateLimited));
    // 10 an hour per account, from any address.
    let bob = shop.buyer("bob@example.com").await;
    for n in 0..10 {
        let ip = format!("198.51.100.{n}");
        assert!(shop.payments.checkout(&bob, ID, &ip, None).await.is_ok());
    }
    let refused = shop
        .payments
        .checkout(&bob, ID, "198.51.100.99", None)
        .await;
    assert_eq!(refused.map(|_| ()), limited);
    // 30 an hour per address, from any account; the address is counted first.
    for n in 0..3 {
        let buyer = shop.buyer(&format!("b{n}@example.com")).await;
        for _ in 0..10 {
            assert!(shop.payments.checkout(&buyer, ID, IP, None).await.is_ok());
        }
    }
    let cy = shop.buyer("cy@example.com").await;
    let refused = shop.payments.checkout(&cy, ID, IP, None).await;
    assert_eq!(refused.map(|_| ()), limited);
    assert!(
        shop.payments
            .checkout(&cy, ID, "203.0.113.1", None)
            .await
            .is_ok()
    );
    // A new hour.
    shop.world.clock.advance(3600);
    assert!(shop.payments.checkout(&bob, ID, IP, None).await.is_ok());
}

#[tokio::test]
async fn the_owner_deactivates_a_device_to_free_its_slot() {
    let shop = Shop::new();
    shop.priced(&one_time(199)).await;
    let bob = shop.buyer("bob@example.com").await;
    let id = shop.bought(&bob, None).await;
    for n in 1..=5 {
        shop.payments
            .activate(&bob, &activation(&id, n))
            .await
            .unwrap();
    }
    let gone = Err(account(AccountError::NotFound));
    // Only the license's account, and only an activated device.
    let cy = shop.buyer("cy@example.com").await;
    assert_eq!(shop.payments.deactivate(&cy, &id, &device(1)).await, gone);
    assert_eq!(
        shop.payments.deactivate(&bob, "lic_none", &device(1)).await,
        gone
    );
    assert_eq!(shop.payments.deactivate(&bob, &id, &device(6)).await, gone);
    shop.payments
        .deactivate(&bob, &id, &device(1))
        .await
        .unwrap();
    assert_eq!(shop.payments.deactivate(&bob, &id, &device(1)).await, gone);
    assert!(
        shop.payments
            .activate(&bob, &activation(&id, 6))
            .await
            .is_ok()
    );
    // The device deactivated refreshes no more.
    let now = shop.world.clock.now() as u64;
    let key = DeveloperKey::from_seed([1; 32]);
    let request = refresh_request(&key, std::slice::from_ref(&id), &[], "n1", now);
    let answer = shop.payments.refresh(&request).await.unwrap();
    assert!(answer.tokens.is_empty());
    assert_eq!(answer.ended[0].reason, "not_activated");
}

#[tokio::test]
async fn a_license_deactivates_five_devices_in_any_30_days() {
    let shop = Shop::new();
    shop.priced(&one_time(199)).await;
    let bob = shop.buyer("bob@example.com").await;
    let id = shop.bought(&bob, None).await;
    let cycle = |n| {
        let payments = shop.payments.clone();
        let (bob, id) = (bob.clone(), id.clone());
        async move {
            payments.activate(&bob, &activation(&id, n)).await.unwrap();
            payments.deactivate(&bob, &id, &device(n)).await
        }
    };
    // Only a deactivation that happened counts (NOT-543): a device not activated isn't one.
    for _ in 0..10 {
        assert_eq!(
            shop.payments.deactivate(&bob, &id, &device(9)).await,
            Err(account(AccountError::NotFound))
        );
    }
    for n in 1..=5 {
        assert_eq!(cycle(n).await, Ok(()));
    }
    assert_eq!(cycle(6).await, Err(account(AccountError::RateLimited)));
    // The 30 days slide (NOT-543): START is 24 days into a 30-day period from 1970, whose end
    // starts no fresh count.
    shop.world.clock.advance(6 * DAY);
    assert_eq!(cycle(7).await, Err(account(AccountError::RateLimited)));
    shop.world.clock.advance(24 * DAY - 1);
    assert_eq!(cycle(8).await, Err(account(AccountError::RateLimited)));
    shop.world.clock.advance(1);
    assert_eq!(cycle(9).await, Ok(()));
}

#[tokio::test]
async fn restoring_shows_each_devices_activation_and_last_refresh() {
    let shop = Shop::new();
    shop.priced(&one_time(199)).await;
    let bob = shop.buyer("bob@example.com").await;
    let id = shop.bought(&bob, None).await;
    let activated = shop.world.clock.now();
    shop.payments
        .activate(&bob, &activation(&id, 1))
        .await
        .unwrap();
    shop.payments
        .activate(&bob, &activation(&id, 2))
        .await
        .unwrap();
    shop.world.clock.advance(DAY);
    let now = shop.world.clock.now();
    let key = DeveloperKey::from_seed([2; 32]);
    let request = refresh_request(&key, std::slice::from_ref(&id), &[], "n1", now as u64);
    assert_eq!(
        shop.payments.refresh(&request).await.unwrap().tokens.len(),
        1
    );
    let views = shop.payments.licenses(&bob).await.unwrap();
    let seen: Vec<(String, i64, Option<i64>)> = views[0]
        .devices
        .iter()
        .map(|d| (d.key.clone(), d.activated_at, d.refreshed_at))
        .collect();
    let mut want = vec![
        (device(1), activated, None),
        (device(2), activated, Some(now)),
    ];
    want.sort();
    assert_eq!(seen, want);
}

#[tokio::test]
async fn a_failing_database_is_an_internal_error() {
    let shop = Shop::with_store(Arc::new(BrokenStore));
    let principal = Principal {
        account: Account {
            id: "a".to_owned(),
            totp_enabled: true,
            ..Account::default()
        },
        token: Token {
            id: "t".to_owned(),
            account_id: "a".to_owned(),
            hash: String::new(),
            scopes: vec!["publish:*".to_owned(), "session".to_owned()],
            label: String::new(),
            created_at: 0,
            expires_at: None,
        },
    };
    let internal = Err("internal");
    let code = |e: Error| e.code();
    let p = &shop.payments;
    assert_eq!(p.price(ID).await.map(|_| "").map_err(code), internal);
    let set = p.set_price(&principal, ID, &one_time(199)).await;
    assert_eq!(set.map(|_| "").map_err(code), internal);
    let checkout = p.checkout(&principal, ID, IP, None).await;
    assert_eq!(checkout.map(|_| "").map_err(code), internal);
    assert_eq!(
        p.trial(&principal, ID).await.map(|_| "").map_err(code),
        internal
    );
    assert_eq!(
        p.licenses(&principal).await.map(|_| "").map_err(code),
        internal
    );
    let activated = p.activate(&principal, &activation("lic_a", 1)).await;
    assert_eq!(activated.map(|_| "").map_err(code), internal);
    let deactivated = p.deactivate(&principal, "lic_a", &device(1)).await;
    assert_eq!(deactivated.map(|_| "").map_err(code), internal);
    let body = event("paid", "ev-1", "ord_a", None);
    let hook = p.webhook(&signed(SECRET), &body).await;
    assert_eq!(hook.map(|_| "").map_err(code), internal);
    let key = DeveloperKey::from_seed([1; 32]);
    let now = shop.world.clock.now() as u64;
    let refresh = p
        .refresh(&refresh_request(
            &key,
            &["lic_a".to_owned()],
            &[],
            "n1",
            now,
        ))
        .await;
    assert_eq!(refresh.map(|_| "").map_err(code), internal);
    assert_eq!(
        p.revoke("lic_a", "refund").await.map(|_| "").map_err(code),
        internal
    );
    assert_eq!(p.clean_up().await.map(|_| "").map_err(code), internal);
    assert_eq!(p.revocations().await.map(|_| "").map_err(code), internal);
}

// Refunds and revoked licenses (NOT-490; ADR 0033 §5, Decisions 8).

/// The vendor's `kind` event `id` for `order`.
async fn hook(shop: &Shop, kind: &str, id: &str, order: &str) -> Result<(), Error> {
    let body = event(kind, id, order, None);
    shop.payments.webhook(&signed(SECRET), &body).await
}

/// bob's order of `ID` and its license, bought and activated on device 1.
async fn bought(shop: &Shop, period_end: Option<i64>) -> (Principal, String, String) {
    let bob = shop.buyer("bob@example.com").await;
    let license = shop.bought(&bob, period_end).await;
    shop.payments
        .activate(&bob, &activation(&license, 1))
        .await
        .unwrap();
    let order = shop.store.license(&license).await.unwrap().unwrap();
    (bob, order.order_id.unwrap(), license)
}

#[tokio::test]
async fn a_refund_revokes_the_license_at_once_and_signs_its_revocation() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let (bob, order, license) = bought(&shop, None).await;
    assert!(
        shop.payments
            .revocations()
            .await
            .unwrap()
            .licenses
            .is_empty()
    );
    shop.world.clock.advance(5);
    // A partial refund is a refund (ADR 0033, Decisions 8): it revokes too.
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    let kept = shop.store.license(&license).await.unwrap().unwrap();
    let at = shop.world.clock.now();
    assert_eq!(
        (kept.revoked_at, kept.revoke_reason.as_deref()),
        (Some(at), Some("refunded"))
    );
    // On the revocation list, signed by the license key, beside the blocks.
    let list = shop.payments.revocations().await.unwrap();
    assert_eq!(list.v, 1);
    assert_eq!(list.licenses.len(), 1);
    let entry = &list.licenses[0];
    assert_eq!(
        (entry.license.as_str(), entry.reason.as_str()),
        (license.as_str(), "refunded")
    );
    assert!(entry.verify_by(&shop.world.signer.license_key()));
    assert!(!entry.verify_by(&shop.world.signer.public()));
    // Its activations are refused and its device's refresh says why.
    assert_eq!(
        shop.payments.activate(&bob, &activation(&license, 2)).await,
        Err(Error::Ended)
    );
    let key = DeveloperKey::from_seed([1; 32]);
    let now = shop.world.clock.now() as u64;
    let request = refresh_request(&key, std::slice::from_ref(&license), &[], "n1", now);
    let answer = shop.payments.refresh(&request).await.unwrap();
    assert!(answer.tokens.is_empty());
    assert_eq!(answer.ended[0].reason, "revoked");
    // The buyer sees it revoked, and may buy again.
    let views = shop.payments.licenses(&bob).await.unwrap();
    assert_eq!(views[0].revoked.as_ref().unwrap().reason, "refunded");
    shop.payments.checkout(&bob, ID, IP, None).await.unwrap();
}

#[tokio::test]
async fn the_list_carries_the_newest_license_revocations_up_to_their_limit() {
    // So refunds never crowd out blocks and key revocations past the hosts' 4 MB (NOT-545); an
    // older one still ends its tokens at their next refresh.
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    for n in 0..=MAX_LICENSE_REVOCATIONS as i64 {
        let license = Entitlement {
            id: format!("lic_{n:032}"), // as long as the real ones
            account_id: "acc".to_owned(),
            listing_id: ID.to_owned(),
            order_id: Some(format!("ord_{n}")),
            kind: Kind::Purchase,
            versions: None,
            period_end: None,
            revoked_at: Some(START + n),
            revoke_reason: Some("chargeback".to_owned()),
            revoke_signature: Some("x".repeat(86)),
            created_at: START,
        };
        assert!(shop.store.insert_license(&license).await.unwrap());
    }
    let list = shop.payments.revocations().await.unwrap();
    assert_eq!(list.licenses.len(), MAX_LICENSE_REVOCATIONS);
    assert_eq!(
        list.licenses[0].license,
        format!("lic_{:032}", 1),
        "the oldest left out"
    );
    let last = format!("lic_{MAX_LICENSE_REVOCATIONS:032}");
    assert_eq!(list.licenses.last().unwrap().license, last);
    let bytes = serde_json::to_vec(&list.licenses).unwrap().len();
    assert!(bytes < REVOCATIONS_LIMIT / 2, "{bytes}");
}

#[tokio::test]
async fn refund_webhooks_are_idempotent() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let (_, order, license) = bought(&shop, None).await;
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    let first = shop.payments.revocations().await.unwrap();
    shop.world.clock.advance(5);
    // The same event again, and a second refund of the order, change nothing.
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    hook(&shop, "refunded", "r2", &order).await.unwrap();
    hook(&shop, "chargeback", "c1", &order).await.unwrap();
    assert_eq!(shop.payments.revocations().await.unwrap(), first);
    let kept = shop.store.license(&license).await.unwrap().unwrap();
    assert_eq!(kept.revoke_reason.as_deref(), Some("refunded"));
    assert!(shop.store.seen_event("r2").await.unwrap());
    // Revoking by hand keeps the first reason and signature too.
    shop.payments.revoke(&license, "other").await.unwrap();
    assert_eq!(shop.payments.revocations().await.unwrap(), first);
}

#[tokio::test]
async fn a_refund_before_its_payment_waits_for_the_vendors_retry() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let bob = shop.buyer("bob@example.com").await;
    let order = shop
        .payments
        .checkout(&bob, ID, IP, None)
        .await
        .unwrap()
        .order;
    for kind in ["refunded", "chargeback"] {
        assert_eq!(
            hook(&shop, kind, "r1", &order).await,
            Err(Error::UnknownOrder)
        );
    }
    for kind in ["refunded", "chargeback", "dispute_closed"] {
        assert_eq!(
            hook(&shop, kind, "r9", "ord_none").await,
            Err(Error::UnknownOrder)
        );
    }
    assert!(!shop.store.seen_event("r1").await.unwrap());
    hook(&shop, "paid", "p1", &order).await.unwrap();
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    let held = shop.store.licenses_of(&bob.account.id).await.unwrap();
    assert_eq!(held[0].revoke_reason.as_deref(), Some("refunded"));
}

#[tokio::test]
async fn a_failing_signer_leaves_the_refund_for_the_retry() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let (_, order, license) = bought(&shop, None).await;
    shop.world.signer.down.store(true, Ordering::SeqCst);
    let Err(error) = hook(&shop, "refunded", "r1", &order).await else {
        panic!("signed without the signer");
    };
    assert_eq!(error.code(), "upstream");
    assert!(!shop.store.seen_event("r1").await.unwrap());
    let kept = shop.store.license(&license).await.unwrap().unwrap();
    assert_eq!(kept.revoked_at, None);
    shop.world.signer.down.store(false, Ordering::SeqCst);
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    assert_eq!(shop.payments.revocations().await.unwrap().licenses.len(), 1);
}

#[tokio::test]
async fn a_chargeback_revokes_and_holds_checkout_until_the_dispute_closes() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let (bob, order, license) = bought(&shop, None).await;
    hook(&shop, "chargeback", "c1", &order).await.unwrap();
    let list = shop.payments.revocations().await.unwrap();
    assert_eq!(
        (
            list.licenses[0].license.as_str(),
            list.licenses[0].reason.as_str()
        ),
        (license.as_str(), "chargeback")
    );
    assert_eq!(
        shop.payments.checkout(&bob, ID, IP, None).await,
        Err(Error::Disputed)
    );
    // Another account isn't held.
    let cy = shop.buyer("cy@example.com").await;
    shop.payments.checkout(&cy, ID, IP, None).await.unwrap();
    hook(&shop, "dispute_closed", "d1", &order).await.unwrap();
    shop.payments.checkout(&bob, ID, IP, None).await.unwrap();
    // The license stays revoked.
    assert_eq!(shop.payments.revocations().await.unwrap(), list);
}

#[tokio::test]
async fn the_list_drops_revocations_once_their_licenses_would_have_expired() {
    let shop = Shop::new();
    let ada = shop
        .priced(&Price {
            trial_days: Some(7),
            ..one_time(499)
        })
        .await;
    let cy = shop.buyer("cy@example.com").await;
    let purchase = shop.bought(&cy, None).await;
    let monthly = Price {
        trial_days: Some(7),
        ..subscription(299)
    };
    shop.payments.set_price(&ada, ID, &monthly).await.unwrap();
    let start = shop.world.clock.now();
    let (bob, order, subscribed) = bought(&shop, Some(start + 30 * DAY)).await;
    let trial = shop.payments.trial(&bob, ID).await.unwrap().id;
    shop.payments.revoke(&purchase, "refunded").await.unwrap();
    shop.world.clock.advance(1);
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    shop.world.clock.advance(1);
    shop.payments.revoke(&trial, "refunded").await.unwrap();
    let ids = || async {
        let list = shop.payments.revocations().await.unwrap();
        list.licenses
            .into_iter()
            .map(|l| l.license)
            .collect::<Vec<_>>()
    };
    let all = [purchase.clone(), subscribed.clone(), trial.clone()];
    assert_eq!(ids().await, all);
    let to = |at: i64| shop.world.clock.advance(at - shop.world.clock.now());
    // The trial ends 7 days after it began: its entry goes then. A list is kept for an hour, so
    // the one built an hour before is served until then.
    let end = start + 7 * DAY;
    to(end - REBUILD_SECONDS);
    assert_eq!(ids().await, all);
    to(end - 1);
    assert_eq!(ids().await, all);
    to(end);
    assert_eq!(ids().await, [purchase.clone(), subscribed.clone()]);
    // The subscription's tokens end with its grace; a purchase's never do.
    let end = start + 30 * DAY + GRACE as i64;
    to(end - REBUILD_SECONDS);
    assert_eq!(ids().await.len(), 2);
    to(end);
    assert_eq!(ids().await, [purchase]);
}

#[tokio::test]
async fn a_checkout_from_notcho_s_buy_activates_its_device_once_paid_within_the_limit() {
    // NOT-540: Buy… opens the buy page with the device key, which the order keeps.
    let shop = Shop::new();
    shop.priced(&one_time(199)).await;
    let bob = shop.buyer("bob@example.com").await;
    let order = (shop.payments.checkout(&bob, ID, IP, Some(&device(1))).await)
        .unwrap()
        .order;
    let sent = shop.vendor.checkouts.lock().unwrap()[0].clone();
    assert_eq!(sent.device, Some(device(1)));
    assert_eq!(shop.store.order(&order).await.unwrap(), Some(sent));
    hook(&shop, "paid", "ev-1", &order).await.unwrap();
    let id = shop.payments.licenses(&bob).await.unwrap()[0].id.clone();
    let keys = |shop: &Shop, id: String| {
        let store = shop.store.clone();
        async move {
            let devices = store.devices(&id).await.unwrap();
            devices.into_iter().map(|d| d.key).collect::<Vec<_>>()
        }
    };
    assert_eq!(keys(&shop, id.clone()).await, [device(1)]);
    // The device claims its token at once.
    let now = shop.world.clock.now() as u64;
    let key = DeveloperKey::from_seed([1; 32]);
    let request = refresh_request(&key, &[], &[ID.to_owned()], "n1", now);
    let answer = shop.payments.refresh(&request).await.unwrap();
    assert_eq!(answer.tokens[0].license["id"], id.as_str());
    // A second payment event of the order keeps its license and never passes the limit.
    for n in 2..=5 {
        shop.payments
            .activate(&bob, &activation(&id, n))
            .await
            .unwrap();
    }
    shop.payments
        .deactivate(&bob, &id, &device(1))
        .await
        .unwrap();
    shop.payments
        .activate(&bob, &activation(&id, 6))
        .await
        .unwrap();
    hook(&shop, "paid", "ev-2", &order).await.unwrap();
    let held = keys(&shop, id).await;
    assert_eq!(held.len(), 5);
    assert!(!held.contains(&device(1)), "{held:?}");
    // An order without a device activates none; a key that doesn't read is refused.
    let cy = shop.buyer("cy@example.com").await;
    let order = (shop.payments.checkout(&cy, ID, IP, None).await)
        .unwrap()
        .order;
    hook(&shop, "paid", "ev-3", &order).await.unwrap();
    let view = &shop.payments.licenses(&cy).await.unwrap()[0];
    assert!(view.devices.is_empty());
    let dan = shop.buyer("dan@example.com").await;
    let Err(Error::Listing(listings::Error::Account(AccountError::InvalidInput(field, _)))) =
        shop.payments.checkout(&dan, ID, IP, Some("nope")).await
    else {
        panic!("a device key that doesn't read");
    };
    assert_eq!(field, "device");
}

#[tokio::test]
async fn refreshes_are_limited_per_device_key() {
    // NOT-540: 60 an hour per key; only requests that verify count.
    let shop = Shop::new();
    shop.listed().await;
    let key = DeveloperKey::from_seed([1; 32]);
    let other = DeveloperKey::from_seed([2; 32]);
    let now = shop.world.clock.now() as u64;
    let mut forged = refresh_request(&key, &[], &[], "forged", now);
    forged.signature = refresh_request(&other, &[], &[], "forged", now).signature;
    for _ in 0..70 {
        assert_eq!(
            shop.payments.refresh(&forged).await,
            Err(account(AccountError::BadSignature))
        );
    }
    let refresh = |key: &DeveloperKey, nonce: String| {
        let request = refresh_request(key, &[], &[], &nonce, now);
        let payments = shop.payments.clone();
        async move { payments.refresh(&request).await.map(|_| ()) }
    };
    for n in 0..60 {
        assert_eq!(refresh(&key, format!("n{n}")).await, Ok(()), "{n}");
    }
    // A replay doesn't count either: it is refused first.
    assert_eq!(refresh(&key, "n0".to_owned()).await, Err(Error::Replayed));
    let limited = Err(account(AccountError::RateLimited));
    assert_eq!(refresh(&key, "n60".to_owned()).await, limited);
    assert_eq!(refresh(&other, "n60".to_owned()).await, Ok(()));
}

// Subscriptions after refunds and disputes, and double checkouts (NOT-544).

/// The vendor's `dispute_closed` event `id` for `order`, `won` or lost, giving back `net`.
async fn closed(shop: &Shop, id: &str, order: &str, won: bool, net: i64) -> Result<(), Error> {
    let body = serde_json::json!({
        "type": "dispute_closed", "id": id, "order": order, "won": won, "net": net
    });
    shop.payments
        .webhook(&signed(SECRET), body.to_string().as_bytes())
        .await
}

fn cancels(shop: &Shop) -> Vec<String> {
    shop.vendor.cancels.lock().unwrap().clone()
}

#[tokio::test]
async fn revoking_a_subscription_cancels_it_at_the_vendor() {
    let shop = Shop::new();
    shop.priced(&subscription(299)).await;
    let end = shop.world.clock.now() + 30 * DAY;
    let (_, order, license) = bought(&shop, Some(end)).await;
    // A cancel that fails keeps the revocation and the refund, and fails the event, so the
    // vendor's retry cancels.
    shop.vendor.down.store(true, Ordering::SeqCst);
    assert_eq!(
        hook(&shop, "refunded", "r1", &order).await,
        Err(Error::Vendor("vendor down".to_owned()))
    );
    let kept = shop.store.license(&license).await.unwrap().unwrap();
    assert_eq!(kept.revoke_reason.as_deref(), Some("refunded"));
    assert!(!shop.store.seen_event("r1").await.unwrap());
    shop.vendor.down.store(false, Ordering::SeqCst);
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    assert_eq!(cancels(&shop), std::slice::from_ref(&order));
    assert!(shop.store.seen_event("r1").await.unwrap());
    let ledger = shop.store.ledger(ID).await.unwrap();
    assert_eq!(ledger.iter().filter(|e| e.kind == Entry::Refund).count(), 1);
    // A chargeback cancels too.
    let cy = shop.buyer("cy@example.com").await;
    let other = shop.bought(&cy, Some(end)).await;
    let other = shop.store.license(&other).await.unwrap().unwrap();
    let other = other.order_id.unwrap();
    hook(&shop, "chargeback", "c1", &other).await.unwrap();
    assert_eq!(cancels(&shop), [order, other]);
    // A purchase has nothing to cancel.
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let (_, order, _) = bought(&shop, None).await;
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    hook(&shop, "chargeback", "c1", &order).await.unwrap();
    assert!(cancels(&shop).is_empty());
}

#[tokio::test]
async fn a_revoked_subscriptions_renewal_is_flagged_not_booked() {
    let memory = Arc::new(MemoryStore::default());
    let shop = Shop::with_store(memory.clone());
    shop.priced(&subscription(299)).await;
    let end = shop.world.clock.now() + 30 * DAY;
    let (_, order, license) = bought(&shop, Some(end)).await;
    hook(&shop, "refunded", "r1", &order).await.unwrap();
    let renewed = event_net("renewed", "e2", &order, Some(end + 30 * DAY), 254);
    shop.payments
        .webhook(&signed(SECRET), &renewed)
        .await
        .unwrap();
    // Not a sale; the cancel goes again, and the event is kept under its own kind for the operator.
    let ledger = shop.store.ledger(ID).await.unwrap();
    assert!(
        ledger
            .iter()
            .all(|e| e.kind != Entry::Sale || e.id.starts_with("paid:"))
    );
    assert_eq!(cancels(&shop), [order.clone(), order.clone()]);
    assert_eq!(memory.event_kind("e2").as_deref(), Some("renewed_revoked"));
    // The operator (the reviewers) is mailed of it, to refund it.
    let notices = shop.world.mailer.notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 1, "{notices:?}");
    let (to, subject, body) = &notices[0];
    assert_eq!(to, REVIEWERS);
    assert_eq!(subject, &format!("A revoked subscription renewed: {order}"));
    assert!(body.contains(&order) && body.contains("e2"), "{body}");
    let kept = shop.store.license(&license).await.unwrap().unwrap();
    assert!(kept.revoked_at.is_some());
    // A cancel that fails leaves the event for the vendor's retry.
    shop.vendor.down.store(true, Ordering::SeqCst);
    let again = event_net("renewed", "e3", &order, Some(end + 60 * DAY), 254);
    assert_eq!(
        shop.payments.webhook(&signed(SECRET), &again).await,
        Err(Error::Vendor("vendor down".to_owned()))
    );
    assert!(!shop.store.seen_event("e3").await.unwrap());
    assert_eq!(shop.world.mailer.notices.lock().unwrap().len(), 1);
}

/// The nets the ledger booked as `kind`.
async fn booked(shop: &Shop, kind: Entry) -> Vec<i64> {
    let ledger = shop.store.ledger(ID).await.unwrap();
    (ledger.into_iter())
        .filter(|e| e.kind == kind)
        .map(|e| e.net)
        .collect()
}

#[tokio::test]
async fn a_chargeback_is_booked_once_per_dispute() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let (_, order, _) = bought(&shop, None).await;
    let back = |id: &str, net: i64| {
        let body = event_net("chargeback", id, &order, None, net);
        let payments = shop.payments.clone();
        async move { payments.webhook(&signed(SECRET), &body).await.unwrap() }
    };
    back("c1", 424).await;
    // Another event of the open dispute books nothing more.
    back("c2", 424).await;
    assert_eq!(booked(&shop, Entry::Chargeback).await, [-424]);
    // Won, its money comes back once, however often it closes.
    closed(&shop, "d1", &order, true, 424).await.unwrap();
    closed(&shop, "d2", &order, true, 424).await.unwrap();
    assert_eq!(booked(&shop, Entry::Adjustment).await, [424]);
    // A new dispute after a won one books again, once.
    back("c3", 300).await;
    back("c4", 300).await;
    assert_eq!(booked(&shop, Entry::Chargeback).await, [-424, -300]);
    // Lost, it stays booked, and a later chargeback event books nothing more.
    closed(&shop, "d3", &order, false, 0).await.unwrap();
    back("c5", 300).await;
    assert_eq!(booked(&shop, Entry::Chargeback).await, [-424, -300]);
    assert_eq!(booked(&shop, Entry::Adjustment).await, [424]);
    // A won close without a booked chargeback gives nothing back and makes no license.
    let cy = shop.buyer("cy@example.com").await;
    let other = shop.bought(&cy, None).await;
    let other = shop.store.license(&other).await.unwrap().unwrap();
    closed(&shop, "d4", other.order_id.as_deref().unwrap(), true, 50)
        .await
        .unwrap();
    assert_eq!(booked(&shop, Entry::Adjustment).await, [424]);
    let held = shop.store.licenses_of(&cy.account.id).await.unwrap();
    assert_eq!(held.len(), 1);
    // Refunds still book per event: partial ones add up.
    hook(&shop, "refunded", "r1", other.order_id.as_deref().unwrap())
        .await
        .unwrap();
    hook(&shop, "refunded", "r2", other.order_id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(booked(&shop, Entry::Refund).await.len(), 2);
}

#[tokio::test]
async fn a_won_disputes_new_license_gets_its_devices_on_the_retry() {
    let memory = Arc::new(MemoryStore::default());
    let shop = Shop::with_store(memory.clone());
    shop.priced(&one_time(499)).await;
    let (bob, order, license) = bought(&shop, None).await;
    (shop.payments.activate(&bob, &activation(&license, 2)))
        .await
        .unwrap();
    hook(&shop, "chargeback", "c1", &order).await.unwrap();
    // The new license is made, but copying its devices fails: the event isn't recorded.
    memory.fail_activations.store(true, Ordering::SeqCst);
    assert!(closed(&shop, "d1", &order, true, 424).await.is_err());
    assert!(!shop.store.seen_event("d1").await.unwrap());
    memory.fail_activations.store(false, Ordering::SeqCst);
    // The vendor's retry copies them onto that license, and books once.
    closed(&shop, "d1", &order, true, 424).await.unwrap();
    let held = shop.store.licenses_of(&bob.account.id).await.unwrap();
    assert_eq!(held.len(), 2);
    let devices = shop.store.devices(&held[1].id).await.unwrap();
    let mut keys = devices.into_iter().map(|d| d.key).collect::<Vec<_>>();
    keys.sort();
    let mut both = vec![device(1), device(2)];
    both.sort();
    assert_eq!(keys, both);
    assert_eq!(booked(&shop, Entry::Adjustment).await, [424]);
}

#[tokio::test]
async fn a_won_dispute_books_the_money_back_and_gives_a_new_license() {
    let shop = Shop::new();
    let ada = shop.priced(&one_time(499)).await;
    let (bob, order, license) = bought(&shop, None).await;
    let back = event_net("chargeback", "c1", &order, None, 424);
    shop.payments.webhook(&signed(SECRET), &back).await.unwrap();
    shop.world.clock.advance(1);
    closed(&shop, "d1", &order, true, 424).await.unwrap();
    // The ledger stays append-only: the money back is an adjustment, not a sale or a refund.
    let ledger = shop.store.ledger(ID).await.unwrap();
    let won = format!("dispute_closed:{order}:0");
    let won = ledger.iter().find(|e| e.id == won).unwrap();
    assert_eq!((won.kind, won.net), (Entry::Adjustment, 424));
    let sales = &shop.payments.sales(&ada).await.unwrap().listings[0];
    assert_eq!((sales.sales, sales.refunds), (1, 1));
    // Hosts keep a revoked id for good, so the order gets a new license, on the same devices.
    let held = shop.store.licenses_of(&bob.account.id).await.unwrap();
    assert_eq!(held.len(), 2);
    assert_eq!(
        (held[0].id.as_str(), held[0].revoke_reason.as_deref()),
        (license.as_str(), Some("chargeback"))
    );
    let fresh = &held[1];
    assert_eq!(
        (fresh.order_id.as_deref(), fresh.kind, fresh.revoked_at),
        (Some(order.as_str()), Kind::Purchase, None)
    );
    assert_eq!(
        (
            fresh.revoke_reason.as_deref(),
            fresh.revoke_signature.as_deref(),
            fresh.created_at
        ),
        (None, None, shop.world.clock.now())
    );
    let devices = shop.store.devices(&fresh.id).await.unwrap();
    assert_eq!(
        devices.into_iter().map(|d| d.key).collect::<Vec<_>>(),
        [device(1)]
    );
    assert_eq!(
        shop.payments.checkout(&bob, ID, IP, None).await,
        Err(Error::AlreadyOwned)
    );
    // Closing again gives no third license; a second payment event doesn't either.
    closed(&shop, "d2", &order, true, 0).await.unwrap();
    hook(&shop, "paid", "p2", &order).await.unwrap();
    assert_eq!(
        shop.store.licenses_of(&bob.account.id).await.unwrap().len(),
        2
    );
    // The close is for good: a chargeback after it revokes the new license, but doesn't hold the
    // account again.
    hook(&shop, "chargeback", "c2", &order).await.unwrap();
    assert!(!shop.store.disputed(&bob.account.id).await.unwrap());
    let held = shop.store.licenses_of(&bob.account.id).await.unwrap();
    assert!(held.iter().all(|l| l.revoked_at.is_some()), "{held:?}");
    // A lost dispute books nothing and the license stays revoked.
    let cy = shop.buyer("cy@example.com").await;
    let lost = shop.bought(&cy, None).await;
    let lost = shop.store.license(&lost).await.unwrap().unwrap();
    let lost_order = lost.order_id.clone().unwrap();
    hook(&shop, "chargeback", "c3", &lost_order).await.unwrap();
    closed(&shop, "d3", &lost_order, false, 424).await.unwrap();
    let ledger = shop.store.ledger(ID).await.unwrap();
    assert!(ledger.iter().all(|e| e.id != "dispute_closed:d3"));
    // A second payment event of a revoked order makes no new license either.
    hook(&shop, "paid", "p4", &lost_order).await.unwrap();
    let held = shop.store.licenses_of(&cy.account.id).await.unwrap();
    assert_eq!(held.len(), 1);
    assert!(held[0].revoked_at.is_some());
    assert!(!shop.store.disputed(&cy.account.id).await.unwrap());
}

#[tokio::test]
async fn a_double_submit_reuses_the_recent_unpaid_order() {
    let shop = Shop::new();
    let ada = shop.priced(&subscription(299)).await;
    let bob = shop.buyer("bob@example.com").await;
    let checkout = |who: &Principal, device: Option<String>| {
        let payments = shop.payments.clone();
        let who = who.clone();
        async move {
            (payments.checkout(&who, ID, IP, device.as_deref()).await)
                .unwrap()
                .order
        }
    };
    let first = shop.payments.checkout(&bob, ID, IP, None).await.unwrap();
    let again = shop.payments.checkout(&bob, ID, IP, None).await.unwrap();
    assert_eq!(again, first);
    // Another account, another device or another price has its own order.
    let cy = shop.buyer("cy@example.com").await;
    assert_ne!(checkout(&cy, None).await, first.order);
    let for_device = checkout(&bob, Some(device(1))).await;
    assert_ne!(for_device, first.order);
    assert_eq!(checkout(&bob, Some(device(1))).await, for_device);
    assert_eq!(checkout(&bob, None).await, first.order);
    let yearly = Price {
        period: Some(Period::Yearly),
        ..subscription(2999)
    };
    shop.payments.set_price(&ada, ID, &yearly).await.unwrap();
    let dearer = checkout(&bob, None).await;
    assert_ne!(dearer, first.order);
    // Reused while the vendor's checkout lasts, then not.
    shop.world.clock.advance(CHECKOUT_REUSE);
    assert_eq!(checkout(&bob, None).await, dearer);
    shop.world.clock.advance(1);
    let late = checkout(&bob, None).await;
    assert_ne!(late, dearer);
    // A paid order isn't reused, even once its license is revoked.
    let end = shop.world.clock.now() + 30 * DAY;
    let paid = event("paid", "p1", &late, Some(end));
    shop.payments.webhook(&signed(SECRET), &paid).await.unwrap();
    hook(&shop, "refunded", "r1", &late).await.unwrap();
    assert_ne!(checkout(&bob, None).await, late);
}

#[tokio::test]
async fn a_renewal_of_a_one_time_purchase_is_an_unknown_order() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let (_, order, license) = bought(&shop, None).await;
    let renewed = event_net("renewed", "e2", &order, Some(START + DAY), 424);
    assert_eq!(
        shop.payments.webhook(&signed(SECRET), &renewed).await,
        Err(Error::UnknownOrder)
    );
    let kept = shop.store.license(&license).await.unwrap().unwrap();
    assert_eq!(kept.period_end, None);
    assert!(!shop.store.seen_event("e2").await.unwrap());
    assert_eq!(shop.store.ledger(ID).await.unwrap().len(), 1);
}
