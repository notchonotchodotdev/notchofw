//! The restore page (ADR 0033 §4; NOT-537) on the fakes: notcho's Restore Purchase… opens it with
//! its device key, and the signed-in buyer activates that device for a license they hold.
#![cfg(not(loom))]

mod support;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use notcho_core::license::refresh_request;
use notcho_core::signature::DeveloperKey;
use notcho_marketplace::payments::{MAX_DEVICES, Period, Price};
use notcho_marketplace::ports::Clock;
use support::SITE;
use support::payments::subscription;
use support::payments::{ID, SECRET, Shop, device, event, one_time, signed};
use tower::ServiceExt;

const COOKIE: &str = "__Host-session";

struct Reply {
    status: StatusCode,
    location: Option<String>,
    cookies: Vec<String>,
    body: String,
}

/// The website and the payment pages, as the service merges them.
fn site(shop: &Shop) -> axum::Router {
    notcho_marketplace::http::api(shop.world.community.clone()).merge(
        notcho_marketplace::web::payments_router(shop.payments.clone()),
    )
}

async fn send(shop: &Shop, request: Request<Body>) -> Reply {
    let response = site(shop).oneshot(request).await.unwrap();
    let status = response.status();
    let location =
        (response.headers().get(header::LOCATION)).map(|l| l.to_str().unwrap().to_owned());
    let cookies = (response.headers().get_all(header::SET_COOKIE).iter())
        .map(|c| c.to_str().unwrap().to_owned())
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        location,
        cookies,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn get(shop: &Shop, path: &str, session: Option<&str>) -> Reply {
    let mut request = Request::builder().uri(path);
    if let Some(session) = session {
        request = request.header(header::COOKIE, format!("{COOKIE}={session}"));
    }
    send(shop, request.body(Body::empty()).unwrap()).await
}

async fn post(shop: &Shop, origin: &str, session: &str, form: &[(&str, &str)]) -> Reply {
    post_to(shop, &format!("/restore/{ID}"), origin, session, form).await
}

async fn post_to(
    shop: &Shop,
    path: &str,
    origin: &str,
    session: &str,
    form: &[(&str, &str)],
) -> Reply {
    let body: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    let request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, origin)
        .header(header::COOKIE, format!("{COOKIE}={session}"));
    send(shop, request.body(Body::from(body)).unwrap()).await
}

fn restore_page(n: u8) -> String {
    format!("/restore/{ID}?device={}", device(n))
}

/// The line that shows which device a page acts for (NOT-543): a crafted link's device shows.
fn this_device(n: u8) -> String {
    let fingerprint = DeveloperKey::from_seed([n; 32]).public().fingerprint();
    format!(
        "<p>This device is <strong>{fingerprint}</strong> in notcho's Settings. \
         If it shows another, don't go on.</p>"
    )
}

#[tokio::test]
async fn the_restore_page_activates_this_device_and_the_app_then_claims_its_token() {
    let shop = Shop::new();
    shop.priced(&Price {
        trial_days: Some(7),
        ..one_time(199)
    })
    .await;
    let bob = shop.buyer("bob@example.com").await;
    let trial = shop.payments.trial(&bob, ID).await.unwrap().id;
    let bought = shop.bought(&bob, None).await;
    let session = shop.world.session("bob@example.com").await;

    let page = get(&shop, &restore_page(1), Some(&session)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body.contains("<h1>Restore your purchase</h1>"),
        "{}",
        page.body
    );
    assert!(page.body.contains(&this_device(1)), "{}", page.body);
    // Each live license of the listing, with a form that activates the device.
    for (license, kind) in [(&bought, "Purchase"), (&trial, "Trial")] {
        assert!(
            page.body.contains(&format!(
                "<input type=\"hidden\" name=\"license\" value=\"{license}\">"
            )),
            "{}",
            page.body
        );
        assert!(
            page.body.contains(&format!("<h2>{kind}</h2>")),
            "{}",
            page.body
        );
    }
    assert!(page.body.contains(&format!(
        "<input type=\"hidden\" name=\"device\" value=\"{}\">",
        device(1)
    )));
    assert!(page.body.contains(&format!("0 of {MAX_DEVICES} devices")));

    let done = post(
        &shop,
        SITE,
        &session,
        &[("license", &bought), ("device", &device(1))],
    )
    .await;
    assert_eq!(done.status, StatusCode::OK);
    assert!(
        done.body.contains("<h1>This device is activated</h1>"),
        "{}",
        done.body
    );
    let page = get(&shop, &restore_page(1), Some(&session)).await;
    assert!(page.body.contains(&format!("1 of {MAX_DEVICES} devices")));
    assert!(page.body.contains("<a href=\"/account/licenses\">"));

    // The app's next refresh claims the token, signed for its device.
    let key = DeveloperKey::from_seed([1; 32]);
    let now = shop.world.clock.now() as u64;
    let request = refresh_request(&key, &[], &[ID.to_owned()], "n1", now);
    let answer = shop.payments.refresh(&request).await.unwrap();
    assert_eq!(answer.tokens.len(), 1);
    assert_eq!(answer.tokens[0].license["id"], bought.as_str());
}

#[tokio::test]
async fn the_restore_page_says_what_to_do_without_a_license_and_refuses_what_it_cant_do() {
    let shop = Shop::new();
    shop.priced(&one_time(199)).await;
    let bob = shop.buyer("bob@example.com").await;
    let session = shop.world.session("bob@example.com").await;
    // Not signed in: sign in first, then come back here (NOT-540).
    let stranger = get(&shop, &restore_page(1), None).await;
    assert_eq!(stranger.status, StatusCode::SEE_OTHER);
    assert_eq!(stranger.location.as_deref(), Some("/sign-in"));
    assert!(
        stranger.cookies[0].starts_with(&format!("__Host-back={}; ", restore_page(1))),
        "{:?}",
        stranger.cookies
    );
    // No license: buy it on its page.
    let page = get(&shop, &restore_page(1), Some(&session)).await;
    assert!(
        page.body.contains("holds no license for this plugin"),
        "{}",
        page.body
    );
    assert!(
        page.body
            .contains(&format!("<a href=\"/buy/{ID}?device={}\">", device(1)))
    );
    // A device key that doesn't read, or none.
    for path in [
        format!("/restore/{ID}?device=nope"),
        format!("/restore/{ID}"),
    ] {
        let bad = get(&shop, &path, Some(&session)).await;
        assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{path}");
    }
    // A revoked license isn't offered; activating it is refused with the reason.
    let bought = shop.bought(&bob, None).await;
    shop.payments.revoke(&bought, "refund").await.unwrap();
    let page = get(&shop, &restore_page(1), Some(&session)).await;
    assert!(page.body.contains("holds no license for this plugin"));
    let refused = post(
        &shop,
        SITE,
        &session,
        &[("license", &bought), ("device", &device(1))],
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert!(refused.body.contains("the license expired or was revoked"));
    // A license at its limit says to deactivate a device; another account's isn't found.
    let bought = shop.bought(&bob, None).await;
    for n in 1..=5 {
        let form = [("license", bought.as_str()), ("device", &device(n))];
        assert_eq!(
            post(&shop, SITE, &session, &form).await.status,
            StatusCode::OK
        );
    }
    let full = post(
        &shop,
        SITE,
        &session,
        &[("license", &bought), ("device", &device(6))],
    )
    .await;
    assert_eq!(full.status, StatusCode::CONFLICT);
    assert!(full.body.contains("deactivate one first"), "{}", full.body);
    let cy = shop.world.session("cy@example.com").await;
    let theirs = post(
        &shop,
        SITE,
        &cy,
        &[("license", &bought), ("device", &device(1))],
    )
    .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
    // The form must come from the site, and be whole.
    let forged = post(
        &shop,
        "https://evil.example",
        &session,
        &[("license", &bought), ("device", &device(1))],
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let partial = post(&shop, SITE, &session, &[("license", &bought)]).await;
    assert_eq!(partial.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_subscription_is_offered_as_one() {
    let shop = Shop::new();
    shop.priced(&subscription(499)).await;
    let bob = shop.buyer("bob@example.com").await;
    let end = shop.world.clock.now() + 30 * 86_400;
    shop.bought(&bob, Some(end)).await;
    let session = shop.world.session("bob@example.com").await;
    let page = get(&shop, &restore_page(1), Some(&session)).await;
    assert!(page.body.contains("<h2>Subscription</h2>"), "{}", page.body);
}

fn buy_page(n: u8) -> String {
    format!("/buy/{ID}?device={}", device(n))
}

#[tokio::test]
async fn the_buy_page_checks_out_for_this_device_which_the_payment_activates() {
    // NOT-540: notcho's Buy… opens it with its device key; once paid, the app claims its token.
    let shop = Shop::new();
    shop.priced(&one_time(499)).await;
    let session = shop.world.session("bob@example.com").await;
    let page = get(&shop, &buy_page(1), Some(&session)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("<h1>Buy Focus</h1>"), "{}", page.body);
    assert!(page.body.contains(&this_device(1)), "{}", page.body);
    assert!(page.body.contains("$4.99"), "{}", page.body);
    assert!(
        page.body
            .contains(&format!("<form method=\"post\" action=\"/buy/{ID}\">"))
    );
    assert!(page.body.contains(&format!(
        "<input type=\"hidden\" name=\"device\" value=\"{}\">",
        device(1)
    )));
    let paying = post_to(
        &shop,
        &format!("/buy/{ID}"),
        SITE,
        &session,
        &[("device", &device(1))],
    )
    .await;
    assert_eq!(paying.status, StatusCode::SEE_OTHER);
    let order = shop.vendor.checkouts.lock().unwrap()[0].clone();
    assert_eq!(
        paying.location,
        Some(format!("https://pay.test/checkout/{}", order.id))
    );
    assert_eq!(order.device, Some(device(1)));
    let body = event("paid", "ev-1", &order.id, None);
    shop.payments.webhook(&signed(SECRET), &body).await.unwrap();
    let key = DeveloperKey::from_seed([1; 32]);
    let now = shop.world.clock.now() as u64;
    let request = refresh_request(&key, &[], &[ID.to_owned()], "n1", now);
    let answer = shop.payments.refresh(&request).await.unwrap();
    assert_eq!(answer.tokens.len(), 1);
}

#[tokio::test]
async fn the_buy_page_refuses_what_it_cant_sell() {
    let shop = Shop::new();
    let ada = shop.priced(&subscription(499)).await;
    let session = shop.world.session("bob@example.com").await;
    let page = get(&shop, &buy_page(1), Some(&session)).await;
    assert!(page.body.contains("$4.99 a month"), "{}", page.body);
    let yearly = Price {
        period: Some(Period::Yearly),
        ..subscription(4999)
    };
    shop.payments.set_price(&ada, ID, &yearly).await.unwrap();
    let page = get(&shop, &buy_page(1), Some(&session)).await;
    assert!(page.body.contains("$49.99 a year"), "{}", page.body);
    // Not signed in: sign in first, then come back here.
    let stranger = get(&shop, &buy_page(1), None).await;
    assert_eq!(stranger.location.as_deref(), Some("/sign-in"));
    assert!(stranger.cookies[0].starts_with(&format!("__Host-back={}; ", buy_page(1))));
    // A device key that doesn't read, or none; an unknown listing.
    for path in [
        format!("/buy/{ID}?device=nope"),
        format!("/buy/{ID}"),
        format!("/buy/com.example.none?device={}", device(1)),
    ] {
        let bad = get(&shop, &path, Some(&session)).await;
        assert!(bad.status.is_client_error(), "{path} {}", bad.status);
    }
    let form = [("device", device(1))];
    let form: Vec<(&str, &str)> = form.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let path = format!("/buy/{ID}");
    // From another site, a key that doesn't read, the vendor down, the developer's own.
    let forged = post_to(&shop, &path, "https://evil.example", &session, &form).await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let bad = post_to(&shop, &path, SITE, &session, &[("device", "nope")]).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    shop.vendor
        .down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let down = post_to(&shop, &path, SITE, &session, &form).await;
    assert_eq!(down.status, StatusCode::BAD_GATEWAY);
    shop.vendor
        .down
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let own = shop.world.session("ada@example.com").await;
    let refused = post_to(&shop, &path, SITE, &own, &form).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    // A free listing has nothing to buy.
    let free = Shop::new();
    free.listed().await;
    let session = free.world.session("bob@example.com").await;
    let page = get(&free, &buy_page(1), Some(&session)).await;
    assert_eq!(page.status, StatusCode::CONFLICT);
    assert!(page.body.contains("the listing is free"), "{}", page.body);
}

#[tokio::test]
async fn the_licenses_page_lists_each_license_s_devices_and_deactivates_one() {
    // NOT-540: the device limit's error says to deactivate one; this is where.
    let shop = Shop::new();
    shop.priced(&one_time(199)).await;
    let bob = shop.buyer("bob@example.com").await;
    let id = shop.bought(&bob, None).await;
    let session = shop.world.session("bob@example.com").await;
    let empty = get(&shop, "/account/licenses", Some(&session)).await;
    assert!(
        empty.body.contains("No device is activated"),
        "{}",
        empty.body
    );
    for n in 1..=2 {
        let form = [("license", id.as_str()), ("device", &device(n))];
        assert_eq!(
            post(&shop, SITE, &session, &form).await.status,
            StatusCode::OK
        );
    }
    // Device 2 refreshed its token since.
    let key = DeveloperKey::from_seed([2; 32]);
    let now = shop.world.clock.now();
    let request = refresh_request(&key, &[], &[ID.to_owned()], "n1", now as u64);
    shop.payments.refresh(&request).await.unwrap();
    let page = get(&shop, "/account/licenses", Some(&session)).await;
    assert_eq!(page.status, StatusCode::OK);
    let today = notcho_marketplace::payments::date(now);
    assert!(page.body.contains(&format!(
        "<code>{}</code>, activated {today}, last refreshed never.",
        device(1)
    )));
    assert!(page.body.contains(&format!(
        "<code>{}</code>, activated {today}, last refreshed {today}.",
        device(2)
    )));
    assert!(
        page.body.contains("<h1>Your licenses</h1>"),
        "{}",
        page.body
    );
    assert!(
        page.body.contains(&format!("<h2>{ID}</h2>")),
        "{}",
        page.body
    );
    for n in 1..=2 {
        assert!(page.body.contains(&format!("<code>{}</code>", device(n))));
    }
    let action = format!("/account/licenses/{id}/deactivate");
    assert!(
        page.body
            .contains(&format!("<form method=\"post\" action=\"{action}\">"))
    );
    // Deactivating comes back to the list, without that device.
    let done = post_to(&shop, &action, SITE, &session, &[("device", &device(1))]).await;
    assert_eq!(done.status, StatusCode::SEE_OTHER);
    assert_eq!(done.location.as_deref(), Some("/account/licenses"));
    let page = get(&shop, "/account/licenses", Some(&session)).await;
    assert!(!page.body.contains(&device(1)));
    assert!(page.body.contains(&device(2)));
    // Again, another account's, from another site, or not signed in: refused.
    let again = post_to(&shop, &action, SITE, &session, &[("device", &device(1))]).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    let cy = shop.world.session("cy@example.com").await;
    let none = get(&shop, "/account/licenses", Some(&cy)).await;
    assert!(none.body.contains("This account holds no license."));
    let theirs = post_to(&shop, &action, SITE, &cy, &[("device", &device(2))]).await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
    let forged = post_to(
        &shop,
        &action,
        "https://evil.example",
        &session,
        &[("device", &device(2))],
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let partial = post_to(&shop, &action, SITE, &session, &[]).await;
    assert_eq!(partial.status, StatusCode::BAD_REQUEST);
    let stranger = get(&shop, "/account/licenses", None).await;
    assert_eq!(stranger.location.as_deref(), Some("/sign-in"));
    // Five a month per license (ADR 0033, Hardening).
    for n in 3..=7 {
        let form = [("license", id.as_str()), ("device", &device(n))];
        post(&shop, SITE, &session, &form).await;
        post_to(&shop, &action, SITE, &session, &[("device", &device(n))]).await;
    }
    let limited = post_to(&shop, &action, SITE, &session, &[("device", &device(2))]).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
}
