//! Developer payouts and the sales dashboard (ADR 0033 §6, Decisions 3 and 9; NOT-489) on the
//! fakes: the ledger the vendor's webhooks write, each listing's sales, the monthly statements and
//! the website's page.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use notcho_marketplace::accounts::Principal;
use notcho_marketplace::payments::{
    Entry, LedgerEntry, Payout, Price, VendorPayout, fee, month_start, next_month, statements,
};
use notcho_marketplace::ports::Clock;
use notcho_marketplace::store::{Account, Token};
use support::payments::{ID, SECRET, Shop, event_net, one_time, signed, subscription};
use support::{BrokenStore, MemoryStore, START};
use tower::ServiceExt;

const DAY: i64 = 86_400;
/// 2027-01-01T00:00:00Z: the fake clock's month ends then.
const JAN: i64 = START + 5 * DAY;
/// 2027-02-01T00:00:00Z.
const FEB: i64 = JAN + 31 * DAY;
/// 2027-03-01T00:00:00Z.
const MAR: i64 = FEB + 28 * DAY;
const IP: &str = "192.0.2.1";

async fn hook(shop: &Shop, kind: &str, id: &str, order: &str, end: Option<i64>, net: i64) {
    let body = event_net(kind, id, order, end, net);
    shop.payments.webhook(&signed(SECRET), &body).await.unwrap();
}

/// `email` buys `ID` for `net` cents (after tax and the vendor's fee); the order.
async fn sale(shop: &Shop, email: &str, end: Option<i64>, net: i64) -> String {
    let buyer = shop.buyer(email).await;
    let order = shop
        .payments
        .checkout(&buyer, ID, IP, None)
        .await
        .unwrap()
        .order;
    hook(shop, "paid", &format!("p-{order}"), &order, end, net).await;
    order
}

fn entry(kind: Entry, net: i64, at: i64) -> LedgerEntry {
    LedgerEntry {
        id: format!("{}:{at}:{net}", kind.as_str()),
        listing_id: ID.to_owned(),
        order_id: "o".to_owned(),
        kind,
        net,
        fee: fee(net),
        at,
    }
}

#[test]
fn the_fee_is_15_percent_of_net_rounded_half_up_both_ways() {
    assert_eq!(fee(0), 0);
    assert_eq!(fee(100), 15);
    assert_eq!(fee(199), 30);
    assert_eq!(fee(110), 17);
    assert_eq!(fee(103), 15);
    assert_eq!(fee(-199), -30);
    assert_eq!(fee(-103), -15);
}

#[test]
fn months_are_utc_calendar_months() {
    assert_eq!(month_start(START), START - 26 * DAY);
    assert_eq!(month_start(JAN - 1), START - 26 * DAY);
    assert_eq!(month_start(JAN), JAN);
    assert_eq!(next_month(START - 26 * DAY), JAN);
    assert_eq!(next_month(JAN), FEB);
    assert_eq!(next_month(FEB), MAR);
    // 2028 is a leap year.
    let feb_2028 = MAR + 365 * DAY - 28 * DAY;
    assert_eq!(next_month(feb_2028), feb_2028 + 29 * DAY);
    assert_eq!(month_start(0), 0);
    // Across the calendar's 100- and 400-year rules: 2000 and 2400 are leap years, 2100 isn't.
    for (february, march) in [
        (949_363_200, 951_868_800),
        (4_105_123_200, 4_107_542_400),
        (13_572_144_000, 13_574_649_600),
    ] {
        assert_eq!(next_month(february), march);
        assert_eq!(month_start(march - 1), february);
        assert_eq!(month_start(march), march);
    }
    assert_eq!(next_month(944_006_400), 946_684_800);
}

#[tokio::test]
async fn payments_refunds_and_chargebacks_are_booked_once_with_the_fee() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let order = sale(&shop, "bob@example.com", None, 400).await;
    // The same event again, and a second payment of the order, book nothing more.
    hook(&shop, "paid", &format!("p-{order}"), &order, None, 400).await;
    hook(&shop, "paid", "p-again", &order, None, 400).await;
    shop.world.clock.advance(10);
    // Partial refunds add up.
    hook(&shop, "refunded", "r1", &order, None, 100).await;
    shop.world.clock.advance(1);
    hook(&shop, "refunded", "r2", &order, None, 50).await;
    hook(&shop, "refunded", "r2", &order, None, 50).await;
    shop.world.clock.advance(1);
    let other = sale(&shop, "cy@example.com", None, 400).await;
    shop.world.clock.advance(1);
    hook(&shop, "chargeback", "c1", &other, None, 400).await;
    let ledger = shop.store.ledger(ID).await.unwrap();
    let rows: Vec<(&str, Entry, i64, i64)> = ledger
        .iter()
        .map(|e| (e.order_id.as_str(), e.kind, e.net, e.fee))
        .collect();
    assert_eq!(
        rows,
        [
            (order.as_str(), Entry::Sale, 400, 60),
            (order.as_str(), Entry::Refund, -100, -15),
            (order.as_str(), Entry::Refund, -50, -8),
            (other.as_str(), Entry::Sale, 400, 60),
            (other.as_str(), Entry::Chargeback, -400, -60),
        ]
    );
    assert_eq!(ledger[0].id, format!("paid:{order}"));
    assert_eq!(ledger[1].id, "refunded:r1");
    // Booked when the vendor told.
    assert_eq!(ledger[1].at, ledger[0].at + 10);
}

#[tokio::test]
async fn renewals_are_sales_of_the_order() {
    let shop = Shop::new();
    shop.priced(&subscription(299)).await;
    let order = sale(&shop, "bob@example.com", Some(START + 30 * DAY), 250).await;
    hook(&shop, "renewed", "n1", &order, Some(START + 60 * DAY), 250).await;
    let ledger = shop.store.ledger(ID).await.unwrap();
    assert_eq!(ledger.len(), 2);
    assert_eq!(
        (ledger[1].id.as_str(), ledger[1].kind, ledger[1].net),
        ("renewed:n1", Entry::Sale, 250)
    );
    // A renewal of an unknown order books nothing and isn't recorded.
    let body = event_net("renewed", "n2", "ord_none", Some(START), 250);
    assert!(shop.payments.webhook(&signed(SECRET), &body).await.is_err());
    assert_eq!(shop.store.ledger(ID).await.unwrap().len(), 2);
}

#[tokio::test]
async fn the_developer_sees_each_listings_sales_and_nothing_of_the_buyers() {
    let shop = Shop::new();
    let ada = shop
        .priced(&Price {
            trial_days: Some(7),
            ..one_time(499)
        })
        .await;
    let bob = sale(&shop, "bob@example.com", None, 400).await;
    sale(&shop, "cy@example.com", None, 400).await;
    hook(&shop, "refunded", "r1", &bob, None, 400).await;
    let dee = shop.buyer("dee@example.com").await;
    shop.payments.trial(&dee, ID).await.unwrap();
    let monthly = Price {
        trial_days: Some(7),
        ..subscription(299)
    };
    shop.payments.set_price(&ada, ID, &monthly).await.unwrap();
    sale(&shop, "eve@example.com", Some(START + 30 * DAY), 250).await;
    sale(&shop, "hal@example.com", Some(START + 30 * DAY), 250).await;
    sale(&shop, "fay@example.com", Some(START + DAY), 250).await;
    let gone = sale(&shop, "gus@example.com", Some(START + 30 * DAY), 250).await;
    hook(&shop, "chargeback", "c1", &gone, None, 250).await;
    // fay's period ends now.
    shop.world
        .clock
        .advance(START + DAY - shop.world.clock.now());

    let sales = shop.payments.sales(&ada).await.unwrap();
    assert_eq!(sales.listings.len(), 1);
    let focus = &sales.listings[0];
    assert_eq!((focus.id.as_str(), focus.name.as_str()), (ID, "Focus"));
    // Sales and renewals; refunds and chargebacks; the money net of both.
    assert_eq!((focus.sales, focus.refunds), (6, 2));
    let net = 400 + 400 - 400 + 250 + 250 + 250 + 250 - 250;
    assert_eq!(focus.net, net);
    assert_eq!(focus.fees, 60 + 60 - 60 + 38 + 38 + 38 + 38 - 38);
    assert_eq!(focus.earned, focus.net - focus.fees);
    assert_eq!(focus.trials, 1);
    // A subscription whose period ended, and one charged back, aren't active.
    assert_eq!(focus.subscriptions, 2);

    // Another account's listings and sales aren't shown, and a buyer has none.
    let bob = shop.buyer("bob@example.com").await;
    let none = shop.payments.sales(&bob).await.unwrap();
    assert!(none.listings.is_empty());
    assert!(none.statements.is_empty());
}

#[tokio::test]
async fn statements_pay_monthly_after_30_days_above_50_dollars() {
    let schedule = [
        VendorPayout {
            through: FEB,
            on: FEB + 5 * DAY,
        },
        VendorPayout {
            through: JAN,
            on: JAN + 10 * DAY,
        },
    ];
    // December: $60 earned; January: nothing; February: a refund.
    let entries = [
        entry(Entry::Sale, 7059, START),
        entry(Entry::Refund, -1000, FEB + DAY),
    ];
    let now = MAR + 2 * DAY;
    let made = statements(&entries, &schedule, now);
    let months: Vec<&str> = made.iter().map(|s| s.month.as_str()).collect();
    assert_eq!(months, ["2026-12", "2027-01", "2027-02", "2027-03"]);
    let earned = 7059 - fee(7059);
    assert_eq!(earned, 6000);
    // December is due 30 days after it ends, as the vendor paid for it by then.
    assert_eq!(
        (made[0].earned, made[0].balance, made[0].payout),
        (6000, 6000, Payout::Due(Some(JAN + 30 * DAY)))
    );
    assert_eq!(
        (made[1].earned, made[1].balance, made[1].payout),
        (0, 0, Payout::Carried)
    );
    // A refund after a payout is netted against the next one.
    let refund = -1000 - fee(-1000);
    assert_eq!(
        (made[2].earned, made[2].balance, made[2].payout),
        (refund, refund, Payout::Carried)
    );
    assert_eq!(
        (made[3].earned, made[3].balance, made[3].payout),
        (0, refund, Payout::Open)
    );
    assert_eq!(made[0].start, START - 26 * DAY);
}

#[test]
fn a_balance_below_50_dollars_carries_over_and_50_is_paid() {
    let schedule = [VendorPayout {
        through: MAR,
        on: MAR + 5 * DAY,
    }];
    // $49.99 earned in December, 1 cent in January: $50.00 by then.
    let dec = 5881;
    assert_eq!(dec - fee(dec), 4999);
    let entries = [entry(Entry::Sale, dec, START), entry(Entry::Sale, 1, JAN)];
    let made = statements(&entries, &schedule, FEB);
    assert_eq!(made[0].payout, Payout::Carried);
    assert_eq!((made[1].earned, made[1].balance), (1, 5000));
    // Due when both the hold and the vendor's payout have passed: the vendor's, here.
    assert_eq!(made[1].payout, Payout::Due(Some(MAR + 5 * DAY)));
    // February has begun, with nothing carried.
    assert_eq!(
        (made.len(), made[2].balance, made[2].payout),
        (3, 0, Payout::Open)
    );
}

#[test]
fn a_month_ends_at_its_last_second_and_waits_for_the_vendor() {
    let entries = [entry(Entry::Sale, 10_000, JAN - 1)];
    // Not yet over at its last second.
    let made = statements(&entries, &[], JAN - 1);
    assert_eq!((made.len(), made[0].payout), (1, Payout::Open));
    // Over at midnight; without a vendor payout covering it, the date isn't known.
    let made = statements(&entries, &[], JAN);
    assert_eq!(made[0].payout, Payout::Due(None));
    assert_eq!(made[1].payout, Payout::Open);
    // A vendor payout through an earlier time doesn't cover it; of two that do, the first.
    let schedule = [
        VendorPayout {
            through: JAN - 1,
            on: JAN,
        },
        VendorPayout {
            through: FEB,
            on: FEB + 40 * DAY,
        },
        VendorPayout {
            through: JAN,
            on: JAN + 31 * DAY,
        },
    ];
    let made = statements(&entries, &schedule, JAN);
    assert_eq!(made[0].payout, Payout::Due(Some(JAN + 31 * DAY)));
    // An entry from the month starting at midnight belongs to it.
    let later = [entry(Entry::Sale, 10_000, JAN)];
    let made = statements(&later, &[], JAN);
    assert_eq!(
        (made.len(), made[0].month.as_str(), made[0].earned),
        (1, "2027-01", 8500)
    );
    // Nothing booked, nothing to state; nor before the first entry.
    assert!(statements(&[], &[], JAN).is_empty());
    assert!(statements(&later, &[], JAN - 1).is_empty());
}

#[tokio::test]
async fn the_vendors_schedule_is_read_through_the_port() {
    let shop = Shop::new();
    let ada = shop.priced(&one_time(499)).await;
    sale(&shop, "bob@example.com", None, 10_000).await;
    shop.vendor.payouts.lock().unwrap().push(VendorPayout {
        through: JAN,
        on: JAN + 40 * DAY,
    });
    shop.world.clock.advance(JAN - START);
    let sales = shop.payments.sales(&ada).await.unwrap();
    assert!(sales.schedule);
    assert_eq!(
        sales.statements[0].payout,
        Payout::Due(Some(JAN + 40 * DAY))
    );
    // Without the vendor the dates aren't known, and the rest still shows.
    shop.vendor.down.store(true, Ordering::SeqCst);
    let sales = shop.payments.sales(&ada).await.unwrap();
    assert!(!sales.schedule);
    assert_eq!(sales.statements[0].payout, Payout::Due(None));
    assert_eq!(sales.listings[0].sales, 1);
}

#[tokio::test]
async fn a_failing_database_is_an_internal_error() {
    let shop = Shop::with_store(Arc::new(BrokenStore));
    let principal = Principal {
        account: Account {
            id: "a".to_owned(),
            ..Account::default()
        },
        token: Token {
            id: "t".to_owned(),
            account_id: "a".to_owned(),
            hash: String::new(),
            scopes: vec![],
            label: String::new(),
            created_at: 0,
            expires_at: None,
        },
    };
    let sales = shop.payments.sales(&principal).await;
    assert_eq!(sales.map(|_| "").map_err(|e| e.code()), Err("internal"));
}

// The website's page.

const COOKIE: &str = "__Host-session";

/// The website and the payment pages, as the service merges them.
fn site(shop: &Shop) -> axum::Router {
    notcho_marketplace::http::api(shop.world.community.clone()).merge(
        notcho_marketplace::web::payments_router(shop.payments.clone()),
    )
}

async fn get(
    app: &axum::Router,
    path: &str,
    cookie: Option<&str>,
) -> (StatusCode, header::HeaderMap, String) {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, format!("{COOKIE}={cookie}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    (
        parts.status,
        parts.headers,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn the_sales_page_shows_listings_statements_and_the_payout_rules() {
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let order = sale(&shop, "bob@example.com", None, 10_000).await;
    hook(&shop, "refunded", "r1", &order, None, 1000).await;
    shop.vendor.down.store(true, Ordering::SeqCst);
    shop.world.clock.advance(JAN - START);
    let app = site(&shop);
    let ada = shop.world.session("ada@example.com").await;

    let (status, headers, page) = get(&app, "/account/sales", Some(&ada)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .starts_with("default-src 'none'")
    );
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(page.contains("<h1>Sales and payouts</h1>"), "{page}");
    assert!(page.contains(r#"<a href="/listings/com.example.focus">Focus</a>"#));
    // Sales, refunds, trials, subscriptions, net, fee and earnings.
    assert!(
        page.contains(
            "<td>1</td><td>1</td><td>0</td><td>0</td><td>$90.00</td><td>$13.50</td><td>$76.50</td>"
        ),
        "{page}"
    );
    assert!(page.contains("<td>2026-12</td><td>$76.50</td><td>$76.50</td><td>Due once the payment vendor pays out</td>"), "{page}");
    assert!(page.contains("payout schedule isn't available"));
    assert!(page.contains("30 days after the month ends"));
    assert!(!page.contains("bob@example.com"));

    shop.vendor.down.store(false, Ordering::SeqCst);
    shop.vendor.payouts.lock().unwrap().push(VendorPayout {
        through: JAN,
        on: JAN + 3 * DAY,
    });
    let (_, _, page) = get(&app, "/account/sales", Some(&ada)).await;
    assert!(page.contains("<td>Due 2027-01-31</td>"), "{page}");
    assert!(
        page.contains("<td>2027-01</td><td>$0.00</td><td>$0.00</td><td>Open</td>"),
        "{page}"
    );
    assert!(!page.contains("payout schedule isn't available"));

    // A refund larger than the month's earnings carries a negative balance.
    shop.world.clock.advance(FEB - JAN);
    hook(&shop, "refunded", "r2", &order, None, 9000).await;
    shop.world.clock.advance(MAR - FEB);
    // A session lasts 30 days.
    let ada = shop.world.session("ada@example.com").await;
    let (_, _, page) = get(&app, "/account/sales", Some(&ada)).await;
    assert!(
        page.contains("<td>2027-02</td><td>−$76.50</td><td>−$76.50</td><td>Carried over</td>"),
        "{page}"
    );

    // A buyer has no listings; the account page links here.
    let bob = shop.world.session("bob@example.com").await;
    let (_, _, page) = get(&app, "/account/sales", Some(&bob)).await;
    assert!(page.contains("You have no listings yet."));
    assert!(!page.contains("<table>"));
    let (_, _, page) = get(&app, "/account", Some(&bob)).await;
    assert!(page.contains(r#"<a href="/account/sales">Sales and payouts</a>"#));
}

#[tokio::test]
async fn the_sales_page_needs_a_session() {
    let shop = Shop::new();
    let app = site(&shop);
    let (status, headers, _) = get(&app, "/account/sales", None).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/sign-in");
    let (status, _, _) = get(&app, "/account/sales", Some("expired")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    // A database that fails is a page with the API's status.
    let store = Arc::new(MemoryStore::default());
    let shop = Shop::with_store(store.clone());
    shop.priced(&one_time(499)).await;
    let ada = shop.world.session("ada@example.com").await;
    // A listing without sales has no statements yet.
    let (status, _, page) = get(&site(&shop), "/account/sales", Some(&ada)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Sales by listing"));
    assert!(!page.contains("Monthly statements"));
    store.fail_ledger.store(true, Ordering::SeqCst);
    let (status, _, page) = get(&site(&shop), "/account/sales", Some(&ada)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(page.contains("Something went wrong"));
}
