//! The review routes of the HTTP API (ADR 0032 §4, §7; NOT-479) on the fakes.
#![cfg(not(loom))]

mod support;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use support::World;
use support::api::Api;
use support::packages::{key, signed};

const ID: &str = "com.example.focus";

/// An API where ada listed `ID` and uploaded 1.0.0, checked, and rex reviews; their tokens.
async fn checked() -> (Api, String, String) {
    let api = Api::of(World::new());
    let ada = api.world.publisher_token("ada@example.com", &key(1)).await;
    let body = json!({ "kind": "both", "name": "Focus", "summary": "Keeps you on task" });
    let (status, _) = api
        .json(Method::PUT, &format!("/v1/listings/{ID}"), &ada, &body)
        .await;
    assert_eq!(status, StatusCode::OK);
    let path = format!("/v1/listings/{ID}/versions");
    let package = Body::from(signed(ID, "1.0.0", &key(1)));
    let (status, _) = api.call(Method::POST, &path, Some(&ada), package).await;
    assert_eq!(status, StatusCode::CREATED);
    api.world.listings.run_checks().await.unwrap();
    api.world.reviewer("rex@example.com").await;
    let rex = api.world.session("rex@example.com").await;
    (api, ada, rex)
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap()
}

#[tokio::test]
async fn the_queue_needs_a_reviewer() {
    let (api, ada, rex) = checked().await;
    let (status, body) = api
        .call(Method::GET, "/v1/review/queue", Some(&rex), Body::empty())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["queue"][0]["listing"], ID);
    assert_eq!(body["queue"][0]["version"], "1.0.0");
    assert_eq!(body["queue"][0]["os"], Value::Null);
    let (status, body) = api.get("/v1/review/queue").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthorized")
    );
    let (status, body) = api
        .call(Method::GET, "/v1/review/queue", Some(&ada), Body::empty())
        .await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "forbidden"));
}

#[tokio::test]
async fn a_reviewer_reads_a_version_and_decides_it() {
    let (api, ada, rex) = checked().await;
    let path = format!("/v1/review/{ID}/1.0.0");
    let (status, body) = api
        .call(Method::GET, &path, Some(&rex), Body::empty())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["listing"], ID);
    assert_eq!(body["version"]["state"], "in_review");
    assert_eq!(body["version"]["review"]["reason"], Value::Null);
    assert_eq!(body["version"]["review"]["report"]["rules"], 3);
    assert_eq!(body["log"][0]["to"], "in_review");
    assert_eq!(body["log"][0]["actor"], "checks");
    let (status, body) = api
        .call(
            Method::GET,
            &format!("/v1/review/{ID}/9.0.0"),
            Some(&rex),
            Body::empty(),
        )
        .await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));

    // A decision takes a fresh TOTP code with it.
    let reject = json!({ "approve": false, "reason": "Crashes on launch" });
    let (status, body) = api.json(Method::POST, &path, &rex, &reject).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
    let reject = json!({
        "approve": false, "reason": "Crashes on launch", "code": api.fresh_code(&rex).await
    });
    let (status, body) = api.json(Method::POST, &path, &rex, &reject).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["state"], "rejected");
    // Decided once.
    let (status, body) = api.json(Method::POST, &path, &rex, &reject).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "not_in_review")
    );
    let (status, body) = api.json(Method::POST, &path, &rex, &json!({})).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );

    // The developer sees the reason.
    let uploads = format!("/v1/listings/{ID}/uploads");
    let (status, body) = api
        .call(Method::GET, &uploads, Some(&ada), Body::empty())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["versions"][0]["state"], "rejected");
    assert_eq!(body["versions"][0]["review"]["reason"], "Crashes on launch");
    let (status, body) = api.get(&uploads).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthorized")
    );
}

#[tokio::test]
async fn a_build_is_decided_on_its_own_path() {
    let (api, ada, rex) = checked().await;
    let build = format!("/v1/listings/{ID}/versions/1.0.0/builds/linux?file=Focus.zip");
    let (status, _) = api
        .call(Method::PUT, &build, Some(&ada), Body::from("not a zip"))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    api.world.listings.run_checks().await.unwrap();
    let path = format!("/v1/review/{ID}/1.0.0/linux");
    let approve = json!({ "approve": true });
    let (status, body) = api.json(Method::POST, &path, &rex, &approve).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "version_not_approved")
    );
    let approve = json!({ "approve": true, "code": api.fresh_code(&rex).await });
    let (status, _) = api
        .json(
            Method::POST,
            &format!("/v1/review/{ID}/1.0.0"),
            &rex,
            &approve,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let approve = json!({ "approve": true, "code": api.fresh_code(&rex).await });
    let (status, body) = api.json(Method::POST, &path, &rex, &approve).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["builds"][0]["state"], "approved");
    assert_eq!(body["builds"][0]["review"]["report"]["rules"], 3);
}
