//! The real adapters, against a local server that answers as GitHub and a DNS-over-HTTPS
//! resolver do (no real network).
#![cfg(not(loom))]

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use notcho_marketplace::adapters::{
    DohDns, GitHubOAuth, OsRandom, StderrMailer, SystemClock, USER_AGENT, clamscan_verdict,
    http_client,
};
use notcho_marketplace::ports::{
    Clock, Dns, GitHub, GitHubUser, Mailer, PortError, Random, Verdict,
};
use serde_json::{Value, json};

/// What the fake GitHub received, and how it answers.
#[derive(Default)]
struct Seen {
    exchange: Option<Value>,
    authorization: Vec<String>,
    user_agent: Option<String>,
    dns_query: Option<String>,
}

type Shared = Arc<Mutex<Seen>>;

async fn exchange(
    State(seen): State<Shared>,
    headers: HeaderMap,
    body: String,
) -> impl IntoResponse {
    let body: Value = serde_json::from_str(&body).unwrap();
    let mut seen = seen.lock().unwrap();
    seen.user_agent = headers
        .get("user-agent")
        .map(|v| v.to_str().unwrap().to_owned());
    seen.exchange = Some(body.clone());
    match body["code"].as_str().unwrap() {
        "good" | "no-email" | "bad-user" => {
            axum::Json(json!({ "access_token": format!("at-{}", body["code"].as_str().unwrap()) }))
                .into_response()
        }
        "teapot" => StatusCode::IM_A_TEAPOT.into_response(),
        _ => axum::Json(json!({ "error": "bad_verification_code" })).into_response(),
    }
}

fn bearer(headers: &HeaderMap) -> String {
    headers["authorization"]
        .to_str()
        .unwrap()
        .trim_start_matches("Bearer ")
        .to_owned()
}

async fn user(State(seen): State<Shared>, headers: HeaderMap) -> impl IntoResponse {
    let token = bearer(&headers);
    seen.lock().unwrap().authorization.push(token.clone());
    if token == "at-bad-user" {
        return "not json".into_response();
    }
    axum::Json(json!({ "id": 7, "login": "ada", "name": "Ada" })).into_response()
}

async fn emails(headers: HeaderMap) -> axum::Json<Value> {
    if bearer(&headers) == "at-no-email" {
        return axum::Json(
            json!([{ "email": "ada@old.example", "primary": true, "verified": false }]),
        );
    }
    axum::Json(json!([
        { "email": "ada@work.example", "primary": false, "verified": true },
        { "email": "ada@example.com", "primary": true, "verified": true },
    ]))
}

async fn dns(
    State(seen): State<Shared>,
    Query(query): Query<Vec<(String, String)>>,
) -> axum::Json<Value> {
    let name = query.iter().find(|(k, _)| k == "name").unwrap().1.clone();
    seen.lock().unwrap().dns_query = Some(format!(
        "{name} {}",
        query.iter().find(|(k, _)| k == "type").unwrap().1
    ));
    axum::Json(match name.as_str() {
        "_notcho-challenge.example.com" => json!({
            "Status": 0,
            "Answer": [
                { "name": name, "type": 5, "data": "alias.example.com." },
                { "name": name, "type": 16, "data": "\"notcho-verify=abc\"" },
                { "name": name, "type": 16, "data": "\"v=spf1 \" \"-all\"" },
            ],
        }),
        "missing.example.com" => json!({ "Status": 3 }),
        _ => json!({ "Status": 2 }),
    })
}

/// Serves the fakes on a free local port; returns its base URL.
async fn serve(seen: Shared) -> String {
    let app = Router::new()
        .route("/login/oauth/access_token", post(exchange))
        .route("/user", get(user))
        .route("/user/emails", get(emails))
        .route("/dns-query", get(dns))
        .with_state(seen);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

fn github(base: &str) -> GitHubOAuth {
    GitHubOAuth {
        client: http_client().unwrap(),
        client_id: "cid".to_owned(),
        client_secret: "shh".to_owned(),
        web: base.to_owned(),
        api: base.to_owned(),
    }
}

#[tokio::test]
async fn github_exchanges_the_code_and_reads_the_primary_verified_email() {
    let seen = Shared::default();
    let base = serve(seen.clone()).await;
    let user = github(&base).user("good").await.unwrap();
    assert_eq!(
        user,
        GitHubUser {
            id: 7,
            login: "ada".to_owned(),
            email: Some("ada@example.com".to_owned())
        }
    );
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.exchange,
        Some(json!({ "client_id": "cid", "client_secret": "shh", "code": "good" }))
    );
    assert_eq!(seen.authorization, ["at-good"]);
    assert_eq!(seen.user_agent.as_deref(), Some(USER_AGENT));
}

#[tokio::test]
async fn github_without_a_verified_primary_email_gives_none() {
    let base = serve(Shared::default()).await;
    assert_eq!(github(&base).user("no-email").await.unwrap().email, None);
}

#[tokio::test]
async fn github_failures_are_port_errors() {
    let base = serve(Shared::default()).await;
    let gh = github(&base);
    assert_eq!(
        gh.user("refused").await,
        Err(PortError(
            "GitHub refused the code: bad_verification_code".to_owned()
        ))
    );
    assert_eq!(
        gh.user("teapot").await,
        Err(PortError("HTTP 418 I'm a teapot".to_owned()))
    );
    assert!(
        gh.user("bad-user")
            .await
            .unwrap_err()
            .0
            .contains("expected")
    );
    // Nothing listening.
    let gone = github("http://127.0.0.1:1");
    assert!(gone.user("good").await.is_err());
}

#[test]
fn the_authorize_url_carries_the_client_scope_and_state() {
    let gh = github("https://github.example");
    assert_eq!(
        gh.authorize_url("s t&x"),
        "https://github.example/login/oauth/authorize?client_id=cid&scope=user%3Aemail&state=s+t%26x"
    );
}

#[tokio::test]
async fn dns_reads_txt_records_and_joins_their_strings() {
    let seen = Shared::default();
    let base = serve(seen.clone()).await;
    let resolver = DohDns {
        client: http_client().unwrap(),
        endpoint: format!("{base}/dns-query"),
    };
    let records = resolver.txt("_notcho-challenge.example.com").await.unwrap();
    assert_eq!(records, ["notcho-verify=abc", "v=spf1 -all"]);
    assert_eq!(
        seen.lock().unwrap().dns_query.as_deref(),
        Some("_notcho-challenge.example.com TXT")
    );
    // A name that doesn't exist has no records.
    assert_eq!(
        resolver.txt("missing.example.com").await.unwrap(),
        Vec::<String>::new()
    );
    // A server failure is an error, not "no record".
    assert_eq!(
        resolver.txt("servfail.example.com").await,
        Err(PortError("DNS status 2".to_owned()))
    );
    let bad = DohDns {
        client: http_client().unwrap(),
        endpoint: "not a url".to_owned(),
    };
    assert!(bad.txt("example.com").await.is_err());
}

#[test]
fn the_system_clock_and_randomness_are_live() {
    let now = SystemClock.now();
    assert!(now > 1_798_000_000, "{now}");
    let (a, b) = (OsRandom.bytes(32), OsRandom.bytes(32));
    assert_eq!(a.len(), 32);
    assert_ne!(a, b);
}

#[tokio::test]
async fn the_stderr_mailer_accepts_every_link_and_notice() {
    assert_eq!(
        StderrMailer
            .send_sign_in_link("ada@example.com", "https://x/sign-in?token=t")
            .await,
        Ok(())
    );
    assert_eq!(
        StderrMailer
            .send_notice("ada@example.com", "subject", "body")
            .await,
        Ok(())
    );
}

#[test]
fn clamscan_answers_read_as_verdicts() {
    // clamscan exits 0 when clean, 1 when it found something, 2 on an error.
    assert_eq!(clamscan_verdict(Some(0), ""), Ok(Verdict::Clean));
    assert_eq!(
        clamscan_verdict(Some(1), "stdin: Eicar-Test-Signature FOUND\n"),
        Ok(Verdict::Infected("Eicar-Test-Signature".to_owned()))
    );
    assert_eq!(
        clamscan_verdict(Some(1), "something else\n"),
        Ok(Verdict::Infected("something else".to_owned()))
    );
    assert_eq!(
        clamscan_verdict(Some(2), "boom"),
        Err(PortError("clamscan failed (exit 2)".to_owned()))
    );
    // Killed by a signal: no exit code.
    assert_eq!(
        clamscan_verdict(None, ""),
        Err(PortError("clamscan failed (exit none)".to_owned()))
    );
}

#[tokio::test]
async fn the_key_signer_reads_a_seed_file_and_signs_through_the_core() {
    use notcho_core::catalog::{CatalogFile, block};
    use notcho_core::signature::{DeveloperKey, sign};
    use notcho_marketplace::adapters::KeySigner;
    use notcho_marketplace::ports::Signer;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("market key");
    std::fs::write(&path, [9; 32]).unwrap();
    let license_path = dir.path().join("license key");
    std::fs::write(&license_path, [8; 32]).unwrap();
    let signer = KeySigner::load(&path, &license_path).unwrap();
    let key = DeveloperKey::from_seed([9; 32]);
    assert_eq!(signer.0.public(), key.public());
    let license_key = DeveloperKey::from_seed([8; 32]);
    assert_eq!(signer.1.public(), license_key.public());

    let package = notcho_core::package::Package {
        manifest: r#"{"id":"com.example.focus","version":"1.0.0"}"#.to_owned(),
        code: String::new(),
        source_map: None,
        assets: std::collections::BTreeMap::new(),
    };
    let file = sign(
        &package,
        "com.example.focus",
        "1.0.0",
        &DeveloperKey::from_seed([1; 32]),
    );
    let counter = signer.countersign(&file).await.unwrap();
    assert_eq!(counter, notcho_core::signature::countersign(&file, &key));
    let catalog = signer.catalog(&[], 99).await.unwrap();
    assert_eq!(catalog.key, key.public().to_string());
    let now = std::time::UNIX_EPOCH;
    let marketplaces = [("m".to_owned(), key.public())];
    assert!(CatalogFile::verify(&catalog, &marketplaces, now).is_ok());
    let made = signer
        .block("com.example.focus", "1.0.0", "malware", 7)
        .await
        .unwrap();
    assert_eq!(
        made,
        block(&key, "com.example.focus", "1.0.0", "malware", 7)
    );
    let lifted = signer.unblock(&made).await.unwrap();
    assert_eq!(lifted, notcho_core::catalog::unblock(&key, &made));
    // Licenses are signed by the license key, not the marketplace key.
    let license = notcho_core::license::License {
        id: "lic_1".to_owned(),
        plugin: "com.example.focus".to_owned(),
        kind: notcho_core::license::Kind::Purchase,
        versions: None,
        device: key.public().to_string(),
        issued: 1,
        expires: None,
        refresh: Some(2),
    };
    let token = signer.license(&license).await.unwrap();
    assert_eq!(token, notcho_core::license::issue(&license, &license_key));
    assert_eq!(token.verify(&[license_key.public()]), Ok(license));
    // So are license revocations (NOT-490).
    let revoked = signer.revoke_license("lic_1", "refunded").await.unwrap();
    assert_eq!(
        revoked,
        notcho_core::license::revoke_license(&license_key, "lic_1", "refunded")
    );

    std::fs::write(&path, [9; 31]).unwrap();
    let PortError(why) = KeySigner::load(&path, &license_path).err().unwrap();
    assert_eq!(why, "signing key: the file isn't a 32-byte seed");
    let none = dir.path().join("none");
    let PortError(why) = KeySigner::load(&none, &license_path).err().unwrap();
    assert!(why.starts_with("signing key: "), "{why}");
    std::fs::write(&path, [9; 32]).unwrap();
    let PortError(why) = KeySigner::load(&path, &none).err().unwrap();
    assert!(why.starts_with("license key: "), "{why}");
}

#[tokio::test]
async fn without_a_payment_vendor_checkout_the_webhook_and_payouts_refuse() {
    use notcho_marketplace::adapters::NoVendor;
    use notcho_marketplace::payments::{Order, PaymentVendor, Price};

    let order = Order {
        id: "ord_1".to_owned(),
        account_id: "a1".to_owned(),
        listing_id: "com.example.focus".to_owned(),
        price: Price::FREE,
        device: None,
        created_at: 1,
    };
    let why = PortError("no payment vendor configured".to_owned());
    assert_eq!(NoVendor.checkout(&order).await, Err(why.clone()));
    let headers = axum::http::HeaderMap::new();
    assert_eq!(NoVendor.event(&headers, b"{}"), Err(why.clone()));
    assert_eq!(NoVendor.cancel("ord_1").await, Err(why.clone()));
    assert_eq!(NoVendor.payouts().await, Err(why));
}
