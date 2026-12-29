//! The community routes of the HTTP API (ADR 0032 §7, §9; NOT-484) on the fakes.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use notcho_marketplace::community::MIN_ACCOUNT_AGE;
use notcho_marketplace::listings::State;
use serde_json::{Value, json};
use support::api::Api;
use support::listing_contract::version as record;
use support::packages::key;
use support::{BrokenStore, START, World};

const ID: &str = "com.example.focus";

/// An API where ada listed `ID` (1.0.0 published), bob is a week old and rex reviews; their
/// tokens: ada's `publish:*` token and her session, bob's and rex's sessions.
async fn town() -> (Api, String, String, String, String) {
    let api = Api::of(World::new());
    let ada = api.world.publisher_token("ada@example.com", &key(1)).await;
    let body = json!({ "kind": "plugin", "name": "Focus", "summary": "Keeps you on task" });
    let (status, _) = api
        .json(Method::PUT, &format!("/v1/listings/{ID}"), &ada, &body)
        .await;
    assert_eq!(status, StatusCode::OK);
    api.world
        .store
        .insert_version(&record(ID, "1.0.0", State::Published, START))
        .await
        .unwrap();
    let web = api.world.session("ada@example.com").await;
    let bob = api.world.session("bob@example.com").await;
    api.world.reviewer("rex@example.com").await;
    let rex = api.world.session("rex@example.com").await;
    api.world.clock.advance(MIN_ACCOUNT_AGE);
    (api, ada, web, bob, rex)
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap()
}

async fn delete(api: &Api, path: &str, token: &str) -> (StatusCode, Value) {
    api.call(Method::DELETE, path, Some(token), Body::empty())
        .await
}

#[tokio::test]
async fn a_listing_page_adds_its_rating_and_pages_its_reviews() {
    let (api, _, ada, bob, _) = town().await;
    let (status, body) = api.get(&format!("/v1/listings/{ID}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], ID);
    assert_eq!(body["name"], "Focus");
    assert_eq!(body["rating"], json!({ "count": 0, "average": null }));
    let reviews = format!("/v1/listings/{ID}/reviews");
    let (status, review) = api
        .json(
            Method::POST,
            &reviews,
            &bob,
            &json!({ "stars": 4, "text": "Nice" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(review["stars"], 4);
    assert_eq!(review["author"], Value::Null);
    assert_eq!(review["reply"], Value::Null);
    let (_, body) = api.get(&format!("/v1/listings/{ID}")).await;
    assert_eq!(body["rating"], json!({ "count": 1, "average": 4.0 }));
    let (status, body) = api.get(&format!("{reviews}?page=1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reviews"][0]["text"], "Nice");
    let (status, body) = api.get(&format!("{reviews}?page=x")).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
    let (status, body) = api.get(&format!("{reviews}?page=0")).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );

    // The developer replies once.
    let reply = format!("{reviews}/{}/reply", review["id"].as_str().unwrap());
    let (status, body) = api
        .json(Method::POST, &reply, &ada, &json!({ "text": "Thanks" }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reply"]["text"], "Thanks");
    let (status, body) = api
        .json(Method::POST, &reply, &ada, &json!({ "text": "Again" }))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "already_replied")
    );

    // Its author deletes it.
    let one = format!("{reviews}/{}", review["id"].as_str().unwrap());
    let (status, _) = delete(&api, &one, &bob).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = api.get(&reviews).await;
    assert_eq!(body["reviews"], json!([]));
    let (status, body) = delete(&api, &one, &bob).await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
}

#[tokio::test]
async fn rating_needs_a_signed_in_account_a_week_old() {
    let (api, _, _, _, _) = town().await;
    let reviews = format!("/v1/listings/{ID}/reviews");
    let (status, body) = api
        .call(Method::POST, &reviews, None, Body::from("{}"))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthorized")
    );
    let new = api.world.session("new@example.com").await;
    let (status, body) = api
        .json(Method::POST, &reviews, &new, &json!({ "stars": 5 }))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, "not_eligible")
    );
    let (status, body) = api
        .json(Method::POST, &reviews, &new, &json!({ "stars": "five" }))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
}

#[tokio::test]
async fn reports_go_to_the_moderation_queue_and_are_decided_once() {
    let (api, _, ada, bob, rex) = town().await;
    let body = json!({ "listing": ID, "category": "impersonation", "text": "Not theirs" });
    let (status, made) = api.json(Method::POST, "/v1/reports", &bob, &body).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = made["id"].as_str().unwrap();
    let bad = json!({ "listing": ID, "category": "rude", "text": "x" });
    let (status, body) = api.json(Method::POST, "/v1/reports", &bob, &bad).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );

    let queue = "/v1/moderation/reports";
    let (status, body) = api
        .call(Method::GET, queue, Some(&bob), Body::empty())
        .await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "forbidden"));
    let (status, body) = api
        .call(Method::GET, queue, Some(&rex), Body::empty())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reports"][0]["id"], id);
    assert_eq!(body["reports"][0]["category"], "impersonation");
    assert_eq!(body["reports"][0]["reporter"]["email"], "bob@example.com");

    let decide = format!("{queue}/{id}");
    // A decision takes a fresh TOTP code with it.
    let decision = json!({ "resolve": false, "reason": "It is theirs" });
    let (status, body) = api.json(Method::POST, &decide, &rex, &decision).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
    let stepped = async || json!({ "resolve": false, "reason": "It is theirs", "code": api.fresh_code(&rex).await });
    let (status, _) = api
        .json(Method::POST, &decide, &rex, &stepped().await)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = api
        .json(Method::POST, &decide, &rex, &stepped().await)
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "already_decided")
    );
    let (_, body) = api
        .call(Method::GET, queue, Some(&rex), Body::empty())
        .await;
    assert_eq!(body["reports"], json!([]));
    // Report decisions aren't takedowns.
    let (status, body) = api
        .call(
            Method::GET,
            &format!("/v1/listings/{ID}/takedowns"),
            Some(&ada),
            Body::empty(),
        )
        .await;
    assert_eq!(
        (status, body),
        (StatusCode::OK, json!({ "takedowns": [], "blocks": [] }))
    );
}

#[tokio::test]
async fn a_delisted_listing_reads_as_missing_and_its_developer_sees_why() {
    let (api, ada, web, bob, rex) = town().await;
    let takedown = json!({ "action": "delist", "listing": ID, "reason": "Malware" });
    let (status, body) = api
        .json(Method::POST, "/v1/moderation/takedowns", &bob, &takedown)
        .await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "forbidden"));
    // Versions are blocked with `POST listings/{id}/blocks`, not here.
    let block =
        json!({ "action": "block", "listing": ID, "version": "1.0.0", "reason": "Malware" });
    let (status, body) = api
        .json(Method::POST, "/v1/moderation/takedowns", &rex, &block)
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
    let (status, body) = api
        .json(Method::POST, "/v1/moderation/takedowns", &rex, &takedown)
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
    let mut takedown = takedown;
    takedown["code"] = json!(api.fresh_code(&rex).await);
    let (status, done) = api
        .json(Method::POST, "/v1/moderation/takedowns", &rex, &takedown)
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let expected = json!({
        "action": "delist",
        "listing": ID,
        "version": null,
        "review": null,
        "reason": "Malware",
        "at": done["at"],
    });
    assert_eq!(done, expected);
    for path in [
        format!("/v1/listings/{ID}"),
        format!("/v1/listings/{ID}/versions/1.0.0"),
        format!("/v1/listings/{ID}/reviews"),
    ] {
        let (status, body) = api.get(&path).await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::NOT_FOUND, "not_found"),
            "{path}"
        );
    }
    let (_, body) = api.get("/v1/listings").await;
    assert_eq!(body["listings"], json!([]));
    let takedowns = format!("/v1/listings/{ID}/takedowns");
    // On the website: an API token doesn't read them.
    let (status, body) = (api.call(Method::GET, &takedowns, Some(&ada), Body::empty())).await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "forbidden"));
    let (status, body) = (api.call(Method::GET, &takedowns, Some(&web), Body::empty())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["takedowns"], json!([expected]));
    // The developer still edits it.
    let edit = json!({ "kind": "plugin", "name": "Focus 2", "summary": "Keeps you on task" });
    let (status, _) = api
        .json(Method::PUT, &format!("/v1/listings/{ID}"), &ada, &edit)
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_version_reads_while_its_listing_is_listed() {
    let (api, _, _, _, _) = town().await;
    let (status, body) = api.get(&format!("/v1/listings/{ID}/versions/1.0.0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["version"], "1.0.0");
}

#[tokio::test]
async fn a_failing_database_answers_500() {
    let api = Api::of(World::with_store(Arc::new(BrokenStore)));
    let (status, body) = api.get(&format!("/v1/listings/{ID}")).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::INTERNAL_SERVER_ERROR, "internal")
    );
}
