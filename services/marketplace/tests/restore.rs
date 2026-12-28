//! The restore page (ADR 0033 §4; NOT-537) on the fakes: notcho's Restore Purchase… opens it with
//! its device key, and the signed-in buyer activates that device for a license they hold.
#![cfg(not(loom))]

mod support;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use notcho_core::license::refresh_request;
use notcho_core::signature::DeveloperKey;
use notcho_marketplace::payments::{MAX_DEVICES, Price};
use notcho_marketplace::ports::Clock;
use support::SITE;
use support::payments::subscription;
use support::payments::{ID, Shop, device, one_time};
use tower::ServiceExt;

const COOKIE: &str = "__Host-session";

struct Reply {
    status: StatusCode,
    location: Option<String>,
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
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        location,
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
    let body: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("/restore/{ID}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, origin)
        .header(header::COOKIE, format!("{COOKIE}={session}"));
    send(shop, request.body(Body::from(body)).unwrap()).await
}

fn restore_page(n: u8) -> String {
    format!("/restore/{ID}?device={}", device(n))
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
    // Not signed in: sign in first.
    let stranger = get(&shop, &restore_page(1), None).await;
    assert_eq!(stranger.status, StatusCode::SEE_OTHER);
    assert_eq!(stranger.location.as_deref(), Some("/sign-in"));
    // No license: buy it on its page.
    let page = get(&shop, &restore_page(1), Some(&session)).await;
    assert!(
        page.body.contains("holds no license for this plugin"),
        "{}",
        page.body
    );
    assert!(page.body.contains(&format!("<a href=\"/listings/{ID}\">")));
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
