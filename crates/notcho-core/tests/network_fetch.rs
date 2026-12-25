//! The `fetch` policy (spec §13.3): the permission check, `https:` and the manifest's hosts on the
//! first request and every redirect, at most 5 redirects, credentials dropped across origins, 30 s
//! in total, the forbidden headers, 4 requests per plugin at once, and aborts.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use notcho_core::clock::VirtualClock;
use notcho_core::network::{
    Caller, Exchange, FetchRequest, FetchResponse, Fetcher, Finished, HttpError, HttpRequest,
    HttpResponse, MAX_CONCURRENT, MAX_REDIRECTS, MAX_WAITING, MemoryHttpClient, Scope, Stopped,
    TOTAL_TIMEOUT,
};
use notcho_core::permissions::Permissions;
use notcho_protocol::bridge::{HostError, HostErrorName};
use notcho_protocol::manifest::Manifest;
use notcho_protocol::permission::Permission;
use serde_json::json;

const PLUGIN: &str = "com.example.focus";
const OTHER: &str = "com.example.other";

type Delivered = Arc<Mutex<Vec<(Exchange, Result<HttpResponse, HttpError>)>>>;

fn manifest(id: &str, permissions: &[&str], hosts: &[&str]) -> Manifest {
    let json = json!({
        "schemaVersion": 1,
        "id": id,
        "name": "Focus",
        "version": "1.0.0",
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
        "permissions": permissions,
        "network": { "hosts": hosts },
    });
    Manifest::parse(&json.to_string()).unwrap().0
}

fn get(url: &str) -> FetchRequest {
    FetchRequest {
        method: "GET".into(),
        url: url.into(),
        headers: Vec::new(),
        body: Vec::new(),
    }
}

fn response(status: u16, headers: &[(&str, &str)], body: &[u8]) -> HttpResponse {
    HttpResponse {
        status,
        headers: headers
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect(),
        body: body.to_vec(),
    }
}

fn redirect(status: u16, location: &str) -> HttpResponse {
    response(status, &[("location", location)], b"")
}

struct Setup {
    public: Arc<MemoryHttpClient>,
    localhost: Arc<MemoryHttpClient>,
    clock: Arc<VirtualClock>,
    delivered: Delivered,
    fetcher: Fetcher<u64>,
    grants: Permissions,
    manifest: Manifest,
    developer: bool,
}

fn setup() -> Setup {
    let public = Arc::new(MemoryHttpClient::default());
    let localhost = Arc::new(MemoryHttpClient::default());
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let delivered = Delivered::default();
    let sink = Arc::clone(&delivered);
    let fetcher = Fetcher::new(
        public.clone(),
        localhost.clone(),
        clock.clone(),
        Arc::new(move |exchange, result| sink.lock().unwrap().push((exchange, result))),
    );
    let mut grants = Permissions::default();
    grants.set_grants(PLUGIN, vec![Permission::Network]);
    grants.set_grants(OTHER, vec![Permission::Network]);
    Setup {
        public,
        localhost,
        clock,
        delivered,
        fetcher,
        grants,
        manifest: manifest(
            PLUGIN,
            &["network"],
            &["api.example.com", "*.x.com", "xn--bcher-kva.example"],
        ),
        developer: false,
    }
}

impl Setup {
    fn fetch_as(
        &mut self,
        manifest: &Manifest,
        tag: u64,
        request: FetchRequest,
    ) -> Result<(), HostError> {
        let scope = Scope {
            hosts: manifest.network_hosts().to_vec(),
            developer: self.developer,
        };
        let caller = Caller {
            plugin: manifest.id(),
            declared: manifest.permissions(),
            scope: &scope,
        };
        self.fetcher.fetch(&caller, &self.grants, tag, request)
    }

    fn fetch(&mut self, tag: u64, request: FetchRequest) -> Result<(), HostError> {
        let manifest = self.manifest.clone();
        self.fetch_as(&manifest, tag, request)
    }

    fn refusal(&mut self, url: &str) -> HostErrorName {
        self.fetch(1, get(url)).unwrap_err().name
    }

    fn sent(&self) -> Vec<HttpRequest> {
        self.public.requests()
    }

    /// Has the public client answer request `index`, and hands the answer to the fetcher.
    fn answer(
        &mut self,
        index: usize,
        result: Result<HttpResponse, HttpError>,
    ) -> Option<Finished<u64>> {
        assert!(
            self.public.respond(index, result),
            "request {index} is not waiting"
        );
        self.deliver()
    }

    fn deliver(&mut self) -> Option<Finished<u64>> {
        let (exchange, result) = self.delivered.lock().unwrap().pop().unwrap();
        self.fetcher.on_response(exchange, result)
    }
}

fn finished_ok(finished: Option<Finished<u64>>) -> FetchResponse {
    let finished = finished.expect("the fetch finished");
    assert_eq!(finished.plugin, PLUGIN);
    finished.result.unwrap()
}

fn finished_err(finished: Option<Finished<u64>>) -> HostError {
    finished.expect("the fetch finished").result.unwrap_err()
}

// ---- permission ---------------------------------------------------------------------------------

#[test]
fn an_undeclared_network_permission_is_refused() {
    let mut s = setup();
    let manifest = manifest(PLUGIN, &["storage"], &[]);
    let error = s
        .fetch_as(&manifest, 1, get("https://api.example.com/"))
        .unwrap_err();
    assert_eq!(error.name, HostErrorName::PermissionNotDeclaredError);
    assert!(s.sent().is_empty());
}

#[test]
fn an_ungranted_network_permission_is_refused() {
    let mut s = setup();
    s.grants.set_grants(PLUGIN, vec![]);
    assert_eq!(
        s.refusal("https://api.example.com/"),
        HostErrorName::PermissionDeniedError
    );
    assert!(s.sent().is_empty());
}

// ---- the first request ----------------------------------------------------------------------------

#[test]
fn an_allowed_request_is_sent_as_asked_with_the_whole_time_budget() {
    let mut s = setup();
    let request = FetchRequest {
        method: "POST".into(),
        url: "https://api.example.com/v1/items?q=1".into(),
        headers: vec![("content-type".into(), "application/json".into())],
        body: b"{}".to_vec(),
    };
    s.fetch(1, request).unwrap();
    let sent = s.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "POST");
    assert_eq!(sent[0].url.as_str(), "https://api.example.com/v1/items?q=1");
    assert_eq!(
        sent[0].headers,
        [("content-type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(sent[0].body, b"{}");
    assert_eq!(sent[0].timeout, TOTAL_TIMEOUT);
    assert_eq!(TOTAL_TIMEOUT, Duration::from_secs(30));
}

#[test]
fn http_is_blocked() {
    let mut s = setup();
    let error = s.fetch(1, get("http://api.example.com/")).unwrap_err();
    assert_eq!(error.name, HostErrorName::NetworkBlockedError);
    assert_eq!(
        error.message,
        "`http://api.example.com/` is not https:; plugins may only fetch https: URLs"
    );
    assert_eq!(
        s.refusal("ftp://api.example.com/"),
        HostErrorName::NetworkBlockedError
    );
    assert!(s.sent().is_empty());
}

#[test]
fn a_host_not_in_the_manifest_is_blocked_with_how_to_allow_it() {
    let mut s = setup();
    let error = s.fetch(1, get("https://evil.example/")).unwrap_err();
    assert_eq!(error.name, HostErrorName::NetworkBlockedError);
    assert_eq!(
        error.message,
        "`evil.example` is not allowed: add it to network.hosts in notcho.json"
    );
}

#[test]
fn a_wildcard_matches_subdomains_only() {
    let mut s = setup();
    for allowed in ["https://a.x.com/", "https://b.a.x.com/"] {
        s.fetch(1, get(allowed)).unwrap();
    }
    for blocked in [
        "https://x.com/",
        "https://ax.com/",
        "https://a.x.com.evil.com/",
        "https://x.com.evil.com/",
    ] {
        assert_eq!(
            s.refusal(blocked),
            HostErrorName::NetworkBlockedError,
            "{blocked}"
        );
    }
}

#[test]
fn host_case_a_trailing_dot_and_unicode_names_are_normalised() {
    let mut s = setup();
    for url in [
        "https://API.Example.COM/",
        "https://api.example.com./",
        "https://A.X.COM./",
        "https://bücher.example/",
        "https://BÜCHER.example/",
    ] {
        s.fetch(1, get(url)).unwrap();
    }
    assert_eq!(s.sent()[3].url.host_str(), Some("xn--bcher-kva.example"));
    assert_eq!(
        s.refusal("https://api.example.com../"),
        HostErrorName::NetworkBlockedError
    );
    assert_eq!(
        s.refusal("https://bucher.example/"),
        HostErrorName::NetworkBlockedError
    );
}

#[test]
fn ip_literals_are_blocked() {
    let mut s = setup();
    for url in [
        "https://1.1.1.1/",
        "https://[2606:4700::1111]/",
        "https://127.0.0.1/",
    ] {
        assert_eq!(s.refusal(url), HostErrorName::NetworkBlockedError, "{url}");
    }
}

#[test]
fn invalid_urls_and_urls_with_credentials_are_type_errors() {
    let mut s = setup();
    let error = s.fetch(1, get("not a url")).unwrap_err();
    assert_eq!(error.name, HostErrorName::TypeError);
    assert_eq!(
        error.message,
        "`not a url` is not a valid URL: relative URL without a base"
    );
    let error = s
        .fetch(1, get("https://me:secret@api.example.com/"))
        .unwrap_err();
    assert_eq!(error.name, HostErrorName::TypeError);
    assert_eq!(
        error.message,
        "a URL with credentials can't be fetched; send an Authorization header"
    );
    assert_eq!(
        s.refusal("https://me@api.example.com/"),
        HostErrorName::TypeError
    );
    assert_eq!(
        s.refusal("https://:secret@api.example.com/"),
        HostErrorName::TypeError
    );
    assert_eq!(
        s.refusal("data:text/plain,hi"),
        HostErrorName::NetworkBlockedError
    );
}

#[test]
fn headers_the_service_owns_are_type_errors() {
    let mut s = setup();
    for name in [
        "host",
        "Host",
        "user-agent",
        "content-length",
        "transfer-encoding",
        "connection",
        "keep-alive",
        "upgrade",
        "te",
        "trailer",
        "expect",
        "accept-encoding",
        "proxy-authorization",
        "Proxy-Connection",
    ] {
        let mut request = get("https://api.example.com/");
        request.headers.push((name.into(), "x".into()));
        let error = s.fetch(1, request).unwrap_err();
        assert_eq!(error.name, HostErrorName::TypeError, "{name}");
        assert_eq!(
            error.message,
            format!(
                "the `{}` header is set by notcho and can't be changed",
                name.to_ascii_lowercase()
            )
        );
    }
    let mut ok = get("https://api.example.com/");
    ok.headers = vec![
        ("authorization".into(), "Bearer t".into()),
        ("cookie".into(), "a=1".into()),
        ("x-hostname".into(), "fine".into()),
    ];
    s.fetch(1, ok).unwrap();
    assert!(s.sent().len() == 1);
}

#[test]
fn tunnel_and_trace_methods_are_type_errors() {
    let mut s = setup();
    for method in ["CONNECT", "trace", "Track"] {
        let mut request = get("https://api.example.com/");
        request.method = method.into();
        let error = s.fetch(1, request).unwrap_err();
        assert_eq!(error.name, HostErrorName::TypeError);
        assert_eq!(
            error.message,
            format!("the `{method}` method is not allowed")
        );
    }
}

// ---- developer mode -------------------------------------------------------------------------------

#[test]
fn developer_mode_allows_http_localhost_through_the_localhost_client() {
    let mut s = setup();
    s.developer = true;
    s.fetch(1, get("http://localhost:5173/data")).unwrap();
    s.fetch(2, get("http://127.0.0.1:8080/")).unwrap();
    s.fetch(3, get("https://api.example.com/")).unwrap();
    let local: Vec<String> = s
        .localhost
        .requests()
        .iter()
        .map(|r| r.url.to_string())
        .collect();
    assert_eq!(
        local,
        ["http://localhost:5173/data", "http://127.0.0.1:8080/"]
    );
    assert_eq!(s.sent().len(), 1);
    assert_eq!(
        s.refusal("http://other.example/"),
        HostErrorName::NetworkBlockedError
    );
    assert_eq!(
        s.refusal("http://[::1]/"),
        HostErrorName::NetworkBlockedError
    );
}

#[test]
fn without_developer_mode_localhost_is_blocked() {
    let mut s = setup();
    assert_eq!(
        s.refusal("http://localhost:5173/"),
        HostErrorName::NetworkBlockedError
    );
    assert_eq!(
        s.refusal("http://127.0.0.1/"),
        HostErrorName::NetworkBlockedError
    );
    assert!(s.localhost.requests().is_empty());
}

#[test]
fn a_localhost_fetch_finishes_like_any_other() {
    let mut s = setup();
    s.developer = true;
    s.fetch(1, get("http://localhost:5173/")).unwrap();
    assert!(s.localhost.respond(0, Ok(response(200, &[], b"dev"))));
    assert_eq!(finished_ok(s.deliver()).body, b"dev");
}

// ---- answers --------------------------------------------------------------------------------------

#[test]
fn a_response_finishes_the_fetch() {
    let mut s = setup();
    s.fetch(7, get("https://api.example.com/a")).unwrap();
    let finished = s.answer(
        0,
        Ok(response(200, &[("content-type", "text/plain")], b"hi")),
    );
    let finished = finished.unwrap();
    assert_eq!(finished.tag, 7);
    assert_eq!(
        finished.result.unwrap(),
        FetchResponse {
            url: "https://api.example.com/a".into(),
            redirected: false,
            status: 200,
            headers: vec![("content-type".into(), "text/plain".into())],
            body: b"hi".to_vec(),
        }
    );
}

#[test]
fn failures_become_named_errors() {
    let cases = [
        (
            HttpError::Blocked {
                host: "api.example.com".into(),
                address: "10.0.0.1".parse().unwrap(),
            },
            HostErrorName::NetworkBlockedError,
            "`api.example.com` resolves to 10.0.0.1, which plugins may not reach (loopback, \
             private, link-local, CGNAT, multicast or cloud-metadata)",
        ),
        (
            HttpError::TimedOut,
            HostErrorName::TypeError,
            "fetching `https://api.example.com/` took more than 30 s",
        ),
        (
            HttpError::BodyTooLarge,
            HostErrorName::TypeError,
            "the response body is over 10 MB",
        ),
        (
            HttpError::Failed("connection refused".into()),
            HostErrorName::TypeError,
            "fetching `https://api.example.com/` failed: connection refused",
        ),
    ];
    for (failure, name, message) in cases {
        let mut s = setup();
        s.fetch(1, get("https://api.example.com/")).unwrap();
        let error = finished_err(s.answer(0, Err(failure)));
        assert_eq!(
            error,
            HostError {
                name,
                message: message.into()
            }
        );
    }
}

#[test]
fn an_answer_to_an_unknown_exchange_is_ignored() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/")).unwrap();
    assert!(s.answer(0, Ok(response(200, &[], b""))).is_some());
    // The same exchange again, as a late duplicate.
    let (exchange, _) = {
        s.fetch(2, get("https://api.example.com/")).unwrap();
        assert!(s.public.respond(1, Ok(response(200, &[], b""))));
        s.delivered.lock().unwrap().pop().unwrap()
    };
    assert!(
        s.fetcher
            .on_response(exchange, Ok(response(200, &[], b"")))
            .is_some()
    );
    assert!(
        s.fetcher
            .on_response(exchange, Ok(response(200, &[], b"")))
            .is_none()
    );
}

// ---- redirects ------------------------------------------------------------------------------------

#[test]
fn a_redirect_to_an_allowed_host_is_followed() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/old")).unwrap();
    assert!(
        s.answer(0, Ok(redirect(302, "https://a.x.com/new")))
            .is_none()
    );
    assert_eq!(s.sent()[1].url.as_str(), "https://a.x.com/new");
    let done = finished_ok(s.answer(1, Ok(response(200, &[], b"moved"))));
    assert_eq!(done.url, "https://a.x.com/new");
    assert!(done.redirected);
    assert_eq!(done.body, b"moved");
}

#[test]
fn a_finished_fetch_says_what_was_asked_and_how_long_it_took_redirects_included() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/old")).unwrap();
    s.clock.advance(Duration::from_millis(300));
    s.answer(0, Ok(redirect(302, "https://a.x.com/new")));
    s.clock.advance(Duration::from_millis(200));
    let finished = s.answer(1, Ok(response(200, &[], b""))).unwrap();
    assert_eq!(
        (
            finished.method.as_str(),
            finished.url.as_str(),
            finished.elapsed
        ),
        (
            "GET",
            "https://api.example.com/old",
            Duration::from_millis(500)
        )
    );
    s.fetch(2, get("https://api.example.com/down")).unwrap();
    s.clock.advance(Duration::from_millis(50));
    let failed = s.answer(2, Err(HttpError::TimedOut)).unwrap();
    assert_eq!(failed.elapsed, Duration::from_millis(50));
}

#[test]
fn a_relative_location_resolves_against_the_current_url() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/a/b")).unwrap();
    s.answer(0, Ok(redirect(301, "../c?d=1")));
    assert_eq!(s.sent()[1].url.as_str(), "https://api.example.com/c?d=1");
}

#[test]
fn a_redirect_to_http_or_an_unlisted_host_is_blocked() {
    for (location, message) in [
        (
            "http://api.example.com/",
            "`http://api.example.com/` is not https:; plugins may only fetch https: URLs",
        ),
        (
            "https://evil.example/",
            "`evil.example` is not allowed: add it to network.hosts in notcho.json",
        ),
    ] {
        let mut s = setup();
        s.fetch(1, get("https://api.example.com/")).unwrap();
        let error = finished_err(s.answer(0, Ok(redirect(307, location))));
        assert_eq!(error.name, HostErrorName::NetworkBlockedError);
        assert_eq!(error.message, message);
        assert_eq!(s.sent().len(), 1);
    }
}

#[test]
fn a_redirect_to_localhost_is_blocked_even_in_developer_mode() {
    let mut s = setup();
    s.developer = true;
    s.fetch(1, get("https://api.example.com/")).unwrap();
    let error = finished_err(s.answer(0, Ok(redirect(302, "http://localhost:1/"))));
    assert_eq!(error.name, HostErrorName::NetworkBlockedError);
    assert!(s.localhost.requests().is_empty());
}

#[test]
fn an_invalid_location_is_a_type_error() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/")).unwrap();
    let error = finished_err(s.answer(0, Ok(redirect(302, "https://[bad/"))));
    assert_eq!(error.name, HostErrorName::TypeError);
    assert_eq!(
        error.message,
        "`https://[bad/` is not a valid URL: invalid IPv6 address"
    );
}

#[test]
fn at_most_five_redirects_are_followed() {
    assert_eq!(MAX_REDIRECTS, 5);
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/0")).unwrap();
    for hop in 0..MAX_REDIRECTS {
        let next = format!("https://api.example.com/{}", hop + 1);
        assert!(s.answer(hop, Ok(redirect(302, &next))).is_none());
    }
    assert_eq!(s.sent().len(), MAX_REDIRECTS + 1);
    let error = finished_err(s.answer(
        MAX_REDIRECTS,
        Ok(redirect(302, "https://api.example.com/x")),
    ));
    assert_eq!(error.name, HostErrorName::TypeError);
    assert_eq!(error.message, "more than 5 redirects");
    assert_eq!(s.sent().len(), MAX_REDIRECTS + 1);
}

#[test]
fn a_redirect_status_without_a_location_is_the_response() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/")).unwrap();
    let done = finished_ok(s.answer(0, Ok(response(304, &[], b""))));
    assert_eq!(done.status, 304);
    assert!(!done.redirected);
}

fn post_with_body() -> FetchRequest {
    FetchRequest {
        method: "POST".into(),
        url: "https://api.example.com/form".into(),
        headers: vec![
            ("Content-Type".into(), "text/plain".into()),
            ("content-language".into(), "en".into()),
            ("x-keep".into(), "1".into()),
        ],
        body: b"data".to_vec(),
    }
}

#[test]
fn redirects_that_turn_into_get_drop_the_body_and_its_headers() {
    for status in [301, 302, 303] {
        let mut s = setup();
        s.fetch(1, post_with_body()).unwrap();
        s.answer(0, Ok(redirect(status, "/next")));
        let next = &s.sent()[1];
        assert_eq!(next.method, "GET", "{status}");
        assert!(next.body.is_empty());
        assert_eq!(next.headers, [("x-keep".to_owned(), "1".to_owned())]);
    }
}

#[test]
fn redirects_that_keep_the_method_keep_the_body() {
    for status in [307, 308] {
        let mut s = setup();
        s.fetch(1, post_with_body()).unwrap();
        s.answer(0, Ok(redirect(status, "/next")));
        let next = &s.sent()[1];
        assert_eq!(next.method, "POST", "{status}");
        assert_eq!(next.body, b"data");
        assert_eq!(next.headers.len(), 3);
    }
}

#[test]
fn only_post_turns_into_get_on_301_and_302_but_303_turns_everything_but_head() {
    let cases = [
        (302, "PUT", "PUT"),
        (301, "DELETE", "DELETE"),
        (303, "PUT", "GET"),
        (303, "GET", "GET"),
        (303, "HEAD", "HEAD"),
    ];
    for (status, before, after) in cases {
        let mut s = setup();
        let mut request = get("https://api.example.com/");
        request.method = before.into();
        s.fetch(1, request).unwrap();
        s.answer(0, Ok(redirect(status, "/next")));
        assert_eq!(s.sent()[1].method, after, "{status} {before}");
    }
}

#[test]
fn credentials_are_dropped_on_a_cross_host_redirect_only() {
    let credentials = || {
        let mut request = get("https://api.example.com/");
        request.headers = vec![
            ("Authorization".into(), "Bearer t".into()),
            ("cookie".into(), "a=1".into()),
            ("x-other".into(), "1".into()),
        ];
        request
    };
    let mut s = setup();
    s.fetch(1, credentials()).unwrap();
    s.answer(0, Ok(redirect(302, "https://api.example.com/same")));
    assert_eq!(s.sent()[1].headers.len(), 3);
    s.answer(1, Ok(redirect(302, "https://a.x.com/other")));
    assert_eq!(
        s.sent()[2].headers,
        [("x-other".to_owned(), "1".to_owned())]
    );
}

#[test]
fn credentials_are_dropped_on_any_cross_origin_redirect_even_to_the_same_host() {
    let mut request = get("https://api.example.com/");
    request.headers = vec![("Authorization".into(), "Bearer t".into())];
    let mut s = setup();
    s.fetch(1, request).unwrap();
    s.answer(
        0,
        Ok(redirect(302, "https://api.example.com:443/default-port")),
    );
    assert_eq!(
        s.sent()[1].headers.len(),
        1,
        "the default port is the same origin"
    );
    s.answer(
        1,
        Ok(redirect(302, "https://api.example.com:8443/other-port")),
    );
    assert_eq!(s.sent()[2].headers, []);
}

#[test]
fn the_thirty_seconds_cover_every_redirect() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/")).unwrap();
    s.clock.advance(Duration::from_secs(10));
    s.answer(0, Ok(redirect(302, "/1")));
    assert_eq!(s.sent()[1].timeout, Duration::from_secs(20));
    s.clock.advance(Duration::from_secs(20));
    let error = finished_err(s.answer(1, Ok(redirect(302, "/2"))));
    assert_eq!(error.name, HostErrorName::TypeError);
    assert_eq!(
        error.message,
        "fetching `https://api.example.com/1` took more than 30 s"
    );
    assert_eq!(s.sent().len(), 2);
}

// ---- concurrency, aborts, unload --------------------------------------------------------------------

#[test]
fn the_fifth_concurrent_request_waits_for_a_free_slot() {
    assert_eq!(MAX_CONCURRENT, 4);
    let mut s = setup();
    for tag in 0..5 {
        s.fetch(tag, get(&format!("https://api.example.com/{tag}")))
            .unwrap();
    }
    assert_eq!(s.sent().len(), 4);
    let finished = s.answer(2, Ok(response(200, &[], b""))).unwrap();
    assert_eq!(finished.tag, 2);
    let sent = s.sent();
    assert_eq!(sent.len(), 5);
    assert_eq!(sent[4].url.as_str(), "https://api.example.com/4");
}

#[test]
fn a_waiting_request_gets_its_own_thirty_seconds_from_when_it_starts() {
    let mut s = setup();
    for tag in 0..5 {
        s.fetch(tag, get("https://api.example.com/")).unwrap();
    }
    s.clock.advance(Duration::from_secs(25));
    s.answer(0, Ok(response(200, &[], b"")));
    assert_eq!(s.sent()[4].timeout, TOTAL_TIMEOUT);
}

#[test]
fn a_redirect_keeps_its_slot() {
    let mut s = setup();
    for tag in 0..5 {
        s.fetch(tag, get("https://api.example.com/")).unwrap();
    }
    s.answer(0, Ok(redirect(302, "/again")));
    let sent = s.sent();
    assert_eq!(sent.len(), 5);
    assert_eq!(sent[4].url.as_str(), "https://api.example.com/again");
}

#[test]
fn each_plugin_has_its_own_four_slots() {
    let mut s = setup();
    let other = manifest(OTHER, &["network"], &["api.example.com"]);
    for tag in 0..4 {
        s.fetch(tag, get("https://api.example.com/")).unwrap();
    }
    s.fetch_as(&other, 9, get("https://api.example.com/other"))
        .unwrap();
    assert_eq!(s.sent().len(), 5);
}

#[test]
fn at_most_64_fetches_wait_per_plugin() {
    assert_eq!(MAX_WAITING, 64);
    let mut s = setup();
    let other = manifest(OTHER, &["network"], &["api.example.com"]);
    let all = u64::try_from(MAX_CONCURRENT + MAX_WAITING).unwrap();
    for tag in 0..all {
        s.fetch(tag, get("https://api.example.com/")).unwrap();
    }
    let refused = s.fetch(all, get("https://api.example.com/")).unwrap_err();
    assert_eq!(refused.name, HostErrorName::TypeError);
    assert_eq!(
        refused.message,
        "too many fetches: at most 4 run and 64 wait at once"
    );
    // Another plugin's queue is its own.
    for tag in 0..all {
        s.fetch_as(&other, tag, get("https://api.example.com/other"))
            .unwrap();
    }
    // A waiting fetch that starts frees its place.
    s.answer(0, Ok(response(200, &[], b"")));
    s.fetch(all + 1, get("https://api.example.com/")).unwrap();
}

#[test]
fn aborting_a_running_fetch_stops_it_and_frees_its_slot() {
    let mut s = setup();
    for tag in 0..5 {
        s.fetch(tag, get(&format!("https://api.example.com/{tag}")))
            .unwrap();
    }
    s.fetcher.abort(PLUGIN, &1);
    assert!(s.public.is_aborted(1));
    assert_eq!(s.sent().len(), 5);
    assert!(!s.public.respond(1, Ok(response(200, &[], b""))));
}

#[test]
fn an_answer_already_on_its_way_when_aborted_is_ignored() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/")).unwrap();
    assert!(s.public.respond(0, Ok(response(200, &[], b""))));
    s.fetcher.abort(PLUGIN, &1);
    assert!(s.deliver().is_none());
}

#[test]
fn aborting_a_waiting_fetch_means_it_is_never_sent() {
    let mut s = setup();
    for tag in 0..6 {
        s.fetch(tag, get(&format!("https://api.example.com/{tag}")))
            .unwrap();
    }
    s.fetcher.abort(PLUGIN, &4);
    s.answer(0, Ok(response(200, &[], b"")));
    let sent = s.sent();
    assert_eq!(sent.len(), 5);
    assert_eq!(sent[4].url.as_str(), "https://api.example.com/5");
}

#[test]
fn aborting_an_unknown_fetch_does_nothing() {
    let mut s = setup();
    s.fetch(1, get("https://api.example.com/")).unwrap();
    s.fetcher.abort(PLUGIN, &2);
    s.fetcher.abort(OTHER, &1);
    assert!(!s.public.is_aborted(0));
}

#[test]
fn unloading_aborts_every_fetch_of_that_plugin_only() {
    let mut s = setup();
    let other = manifest(OTHER, &["network"], &["api.example.com"]);
    for tag in 0..6 {
        s.fetch(tag, get("https://api.example.com/mine")).unwrap();
    }
    for tag in 0..5 {
        s.fetch_as(&other, tag, get("https://api.example.com/other"))
            .unwrap();
    }
    assert_eq!(s.sent().len(), 8);
    s.fetcher.unload(PLUGIN);
    for index in 0..4 {
        assert!(s.public.is_aborted(index));
    }
    assert!(!s.public.is_aborted(4));
    // The other plugin's waiting fetch still starts; none of the unloaded plugin's do.
    let finished = s.answer(4, Ok(response(200, &[], b""))).unwrap();
    assert_eq!(finished.plugin, OTHER);
    let sent = s.sent();
    assert_eq!(sent.len(), 9);
    assert_eq!(sent[8].url.as_str(), "https://api.example.com/other");
    s.fetcher.unload("com.example.never");
}

#[test]
fn an_aborted_fetch_says_what_was_asked_and_how_long_it_ran_a_waiting_one_none() {
    let mut s = setup();
    for tag in 0..5 {
        s.fetch(tag, get(&format!("https://api.example.com/{tag}")))
            .unwrap();
    }
    s.clock.advance(Duration::from_millis(700));
    let running = s.fetcher.abort(PLUGIN, &1).unwrap();
    assert_eq!(
        running,
        Stopped {
            plugin: PLUGIN.into(),
            tag: 1,
            method: "GET".into(),
            url: "https://api.example.com/1".into(),
            elapsed: Duration::from_millis(700),
        }
    );
    s.fetch(5, get("https://api.example.com/5")).unwrap();
    let waiting = s.fetcher.abort(PLUGIN, &5).unwrap();
    assert_eq!((waiting.tag, waiting.elapsed), (5, Duration::ZERO));
    assert_eq!(s.fetcher.abort(PLUGIN, &5), None);
}

#[test]
fn unloading_says_which_fetches_it_stopped_running_ones_with_how_long_they_ran() {
    let mut s = setup();
    let other = manifest(OTHER, &["network"], &["api.example.com"]);
    s.fetch_as(&other, 9, get("https://api.example.com/other"))
        .unwrap();
    for tag in 0..5 {
        s.fetch(tag, get(&format!("https://api.example.com/{tag}")))
            .unwrap();
    }
    s.clock.advance(Duration::from_millis(40));
    let mut stopped = s.fetcher.unload(PLUGIN);
    stopped.sort_by_key(|stopped| stopped.tag);
    let seen: Vec<_> = stopped.iter().map(|s| (s.tag, s.elapsed)).collect();
    let ran = Duration::from_millis(40);
    assert_eq!(
        seen,
        [(0, ran), (1, ran), (2, ran), (3, ran), (4, Duration::ZERO)]
    );
    assert!(stopped.iter().all(|s| s.plugin == PLUGIN));
    assert!(s.fetcher.unload(PLUGIN).is_empty());
}

#[test]
fn a_localhost_fetch_may_redirect_on_localhost_or_to_an_allowed_host() {
    let mut s = setup();
    s.developer = true;
    s.fetch(1, get("http://localhost:5173/a")).unwrap();
    assert!(s.localhost.respond(0, Ok(redirect(302, "/b"))));
    assert!(s.deliver().is_none());
    assert_eq!(
        s.localhost.requests()[1].url.as_str(),
        "http://localhost:5173/b"
    );
    assert!(
        s.localhost
            .respond(1, Ok(redirect(302, "https://api.example.com/c")))
    );
    assert!(s.deliver().is_none());
    assert_eq!(s.sent()[0].url.as_str(), "https://api.example.com/c");
    let done = finished_ok(s.answer(0, Ok(response(200, &[], b""))));
    assert_eq!(done.url, "https://api.example.com/c");
}
