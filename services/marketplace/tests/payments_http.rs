//! The payment routes of the HTTP API (ADR 0033; NOT-487) on the fakes.
#![cfg(not(loom))]

mod support;

use std::sync::atomic::Ordering;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use notcho_core::license::refresh_request;
use notcho_core::signature::DeveloperKey;
use serde_json::{Value, json};
use support::api::Api;
use support::packages::key;
use support::payments::{ID, SECRET, Shop, device, event};

/// The API with the payment routes, as the service merges them; ada's publish token for `ID`
/// and bob's session.
async fn till() -> (Api, Shop, String, String) {
    let shop = Shop::new();
    let ada = shop.world.publisher_token("ada@example.com", &key(1)).await;
    let bob = shop.world.session("bob@example.com").await;
    let mut api = Api::of(support::World::new());
    api.app = notcho_marketplace::http::api(shop.world.community.clone()).merge(
        notcho_marketplace::http::payments::router(shop.payments.clone()),
    );
    let body = json!({ "kind": "plugin", "name": "Focus", "summary": "Keeps you on task" });
    let (status, _) = api
        .json(Method::PUT, &format!("/v1/listings/{ID}"), &ada, &body)
        .await;
    assert_eq!(status, StatusCode::OK);
    (api, shop, ada, bob)
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap()
}

async fn webhook(app: &Router, secret: &str, body: Vec<u8>) -> (StatusCode, Value) {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let request = Request::builder()
        .method(Method::POST)
        .uri("/v1/vendor/webhook")
        .header("x-fake-signature", secret)
        .body(Body::from(body))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn a_purchase_from_price_to_refreshed_token() {
    let (api, shop, ada, bob) = till().await;
    let price = format!("/v1/listings/{ID}/price");
    let (status, body) = api.get(&price).await;
    assert_eq!(
        (status, body),
        (StatusCode::OK, json!({ "model": "free", "cents": 0 }))
    );
    let paid =
        json!({ "model": "subscription", "cents": 299, "period": "monthly", "trial_days": 7 });
    let (status, body) = api.json(Method::PUT, &price, &ada, &paid).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["cutover"]["version"], Value::Null);
    let (_, read) = api.get(&price).await;
    assert_eq!(read, body);
    assert_eq!(read["period"], "monthly");
    let (status, body) = api
        .json(Method::PUT, &price, &ada, &json!({ "model": "free" }))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "price_change_refused")
    );
    let (status, body) = api
        .json(Method::PUT, &price, &bob, &json!({ "model": "x" }))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );

    let listing = json!({ "listing": ID });
    let (status, made) = api
        .json(Method::POST, "/v1/purchases", &bob, &listing)
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let order = made["order"].as_str().unwrap().to_owned();
    assert_eq!(made["url"], format!("https://pay.test/checkout/{order}"));

    let end = support::START + 40 * 86_400;
    let (status, _) = webhook(&api.app, SECRET, event("paid", "e1", &order, Some(end))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = webhook(&api.app, SECRET, event("paid", "e1", &order, Some(end))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = webhook(&api.app, "forged", event("paid", "e2", &order, None)).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "bad_webhook")
    );
    let (status, body) = webhook(&api.app, SECRET, event("paid", "e3", "ord_none", None)).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::NOT_FOUND, "unknown_order")
    );
    let (status, body) = webhook(&api.app, SECRET, vec![b' '; 3 * 1024 * 1024]).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
    let (status, body) = api
        .json(Method::POST, "/v1/purchases", &bob, &listing)
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "already_owned")
    );

    let (status, body) = api
        .call(Method::GET, "/v1/licenses", Some(&bob), Body::empty())
        .await;
    assert_eq!(status, StatusCode::OK);
    let id = body["licenses"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(body["licenses"][0]["kind"], "subscription");
    assert_eq!(body["licenses"][0]["plugin"], ID);

    let activate = json!({ "license": id, "device": device(1) });
    let (status, token) = api
        .json(Method::POST, "/v1/licenses/activate", &bob, &activate)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(token["license"]["id"], id.as_str());
    assert_eq!(token["key"], shop.world.signer.license_key().to_string());

    let key = DeveloperKey::from_seed([1; 32]);
    let now = notcho_marketplace::ports::Clock::now(shop.world.clock.as_ref()) as u64;
    let request = refresh_request(&key, std::slice::from_ref(&id), &[], "n1", now);
    let refresh = |request: &notcho_core::license::RefreshRequest| {
        Request::builder()
            .method(Method::POST)
            .uri("/v1/licenses/refresh")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_string(request).unwrap()))
            .unwrap()
    };
    let (status, body) = api.send(refresh(&request)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["tokens"][0]["license"]["id"], id.as_str());
    assert_eq!(body["ended"], json!([]));
    let (status, body) = api.send(refresh(&request)).await;
    assert_eq!((status, code(&body)), (StatusCode::BAD_REQUEST, "replayed"));
}

#[tokio::test]
async fn trials_devices_and_a_failing_vendor_answer_their_codes() {
    let (api, shop, ada, bob) = till().await;
    let listing = json!({ "listing": ID });
    let (status, body) = api.json(Method::POST, "/v1/trials", &bob, &listing).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "not_for_sale")
    );
    let price = format!("/v1/listings/{ID}/price");
    let paid = json!({ "model": "one-time", "cents": 199, "trial_days": 14 });
    api.json(Method::PUT, &price, &ada, &paid).await;
    let (status, trial) = api.json(Method::POST, "/v1/trials", &bob, &listing).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(trial["kind"], "trial");
    let id = trial["id"].as_str().unwrap();
    for n in 1..=5 {
        let body = json!({ "license": id, "device": device(n) });
        let (status, _) = api
            .json(Method::POST, "/v1/licenses/activate", &bob, &body)
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let body = json!({ "license": id, "device": device(6) });
    let (status, body) = api
        .json(Method::POST, "/v1/licenses/activate", &bob, &body)
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "device_limit")
    );
    shop.vendor.down.store(true, Ordering::SeqCst);
    let (status, body) = api
        .json(Method::POST, "/v1/purchases", &bob, &listing)
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_GATEWAY, "vendor_unavailable")
    );
    let (status, body) = api
        .call(Method::GET, "/v1/licenses", None, Body::empty())
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthorized")
    );
    let (status, body) = api.get("/v1/listings/com.example.none/price").await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
}

#[tokio::test]
async fn the_owner_deactivates_a_device_and_cant_buy_their_own_listing() {
    let (api, shop, ada, bob) = till().await;
    let price = format!("/v1/listings/{ID}/price");
    let paid = json!({ "model": "one-time", "cents": 199, "trial_days": 7 });
    api.json(Method::PUT, &price, &ada, &paid).await;
    let listing = json!({ "listing": ID });
    let owner = shop.world.session("ada@example.com").await;
    for route in ["/v1/purchases", "/v1/trials"] {
        let (status, body) = api.json(Method::POST, route, &owner, &listing).await;
        assert_eq!((status, code(&body)), (StatusCode::CONFLICT, "own_listing"));
    }
    let (_, trial) = api.json(Method::POST, "/v1/trials", &bob, &listing).await;
    let id = trial["id"].as_str().unwrap();
    let activate = json!({ "license": id, "device": device(1) });
    api.json(Method::POST, "/v1/licenses/activate", &bob, &activate)
        .await;
    let (_, body) = api
        .call(Method::GET, "/v1/licenses", Some(&bob), Body::empty())
        .await;
    let devices = &body["licenses"][0]["devices"];
    assert_eq!(devices[0]["key"], device(1));
    assert_eq!(devices[0]["refreshed_at"], Value::Null);
    let path = format!("/v1/licenses/{id}/devices/{}", device(1));
    let (status, _) = api
        .call(Method::DELETE, &path, Some(&bob), Body::empty())
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = api
        .call(Method::DELETE, &path, Some(&bob), Body::empty())
        .await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
    let (status, body) = api.call(Method::DELETE, &path, None, Body::empty()).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthorized")
    );
    let _ = shop;
}

#[tokio::test]
async fn a_refund_and_a_chargeback_reach_the_revocation_list_and_the_buyer() {
    let (api, shop, ada, bob) = till().await;
    let price = format!("/v1/listings/{ID}/price");
    let paid = json!({ "model": "one-time", "cents": 199 });
    api.json(Method::PUT, &price, &ada, &paid).await;
    let listing = json!({ "listing": ID });
    let buy = || async {
        let (_, made) = api
            .json(Method::POST, "/v1/purchases", &bob, &listing)
            .await;
        made["order"].as_str().unwrap().to_owned()
    };
    let order = buy().await;
    webhook(&api.app, SECRET, event("paid", "p1", &order, None)).await;
    let (status, _) = webhook(&api.app, SECRET, event("refunded", "r1", &order, None)).await;
    assert_eq!(status, StatusCode::OK);

    let (status, list) = api.get("/v1/revocations").await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = api
        .call(Method::GET, "/v1/licenses", Some(&bob), Body::empty())
        .await;
    let held = &body["licenses"][0];
    assert_eq!(list["licenses"][0]["license"], held["id"]);
    assert_eq!(list["licenses"][0]["reason"], "refunded");
    let at = notcho_marketplace::ports::Clock::now(shop.world.clock.as_ref());
    assert_eq!(held["revoked"], json!({ "at": at, "reason": "refunded" }));

    // A chargeback holds the account's checkouts until its dispute closes.
    let order = buy().await;
    webhook(&api.app, SECRET, event("paid", "p2", &order, None)).await;
    webhook(&api.app, SECRET, event("chargeback", "c1", &order, None)).await;
    let (status, body) = api
        .json(Method::POST, "/v1/purchases", &bob, &listing)
        .await;
    assert_eq!((status, code(&body)), (StatusCode::CONFLICT, "disputed"));
    let (_, list) = api.get("/v1/revocations").await;
    assert_eq!(list["licenses"][1]["reason"], "chargeback");
    webhook(
        &api.app,
        SECRET,
        event("dispute_closed", "d1", &order, None),
    )
    .await;
    let (status, _) = api
        .json(Method::POST, "/v1/purchases", &bob, &listing)
        .await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn only_a_session_buys_tries_lists_activates_and_deactivates() {
    // NOT-543: an API token, a CI publish token say, doesn't manage the account's licenses.
    let (api, shop, ada, bob) = till().await;
    let price = format!("/v1/listings/{ID}/price");
    let paid = json!({ "model": "one-time", "cents": 199, "trial_days": 7 });
    api.json(Method::PUT, &price, &ada, &paid).await;
    let (_, trial) = (api.json(Method::POST, "/v1/trials", &bob, &json!({ "listing": ID }))).await;
    let id = trial["id"].as_str().unwrap();
    let ci = shop.world.publisher_token("cy@example.com", &key(2)).await;
    let listing = json!({ "listing": ID });
    let activate = json!({ "license": id, "device": device(1) });
    let forbidden = (StatusCode::FORBIDDEN, "forbidden");
    for (route, body) in [
        ("/v1/purchases", &listing),
        ("/v1/trials", &listing),
        ("/v1/licenses/activate", &activate),
    ] {
        let (status, answer) = api.json(Method::POST, route, &ci, body).await;
        assert_eq!((status, code(&answer)), forbidden, "{route}");
    }
    let (status, answer) = (api.call(Method::GET, "/v1/licenses", Some(&ci), Body::empty())).await;
    assert_eq!((status, code(&answer)), forbidden);
    let path = format!("/v1/licenses/{id}/devices/{}", device(1));
    let (status, answer) = (api.call(Method::DELETE, &path, Some(&ci), Body::empty())).await;
    assert_eq!((status, code(&answer)), forbidden);
}
