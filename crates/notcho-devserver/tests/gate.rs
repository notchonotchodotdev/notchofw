//! The devserver's door (T-1101, spec §13.4): loopback `Host`, same-origin `Origin`, the token,
//! and which file of the UI a request names.

use notcho_devserver::gate::{Gate, Head, Refusal, Route, random_token};

const PORT: u16 = 5173;

fn gate() -> Gate {
    Gate::new(PORT, "s3cret")
}

fn request(target: &str, headers: &[(&str, &str)]) -> Vec<u8> {
    let mut text = format!("GET {target} HTTP/1.1\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str("\r\n");
    text.into_bytes()
}

fn head(target: &str, headers: &[(&str, &str)]) -> Head {
    Head::parse(&request(target, headers))
        .expect("a valid head")
        .expect("a complete head")
}

const HOST: (&str, &str) = ("Host", "127.0.0.1:5173");
const ORIGIN: (&str, &str) = ("Origin", "http://127.0.0.1:5173");
const UPGRADE: (&str, &str) = ("Upgrade", "websocket");
const KEY: (&str, &str) = ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==");

fn socket(target: &str, headers: &[(&str, &str)]) -> Result<Route, Refusal> {
    gate().route(&head(target, headers))
}

#[test]
fn the_socket_opens_with_the_token_a_loopback_host_and_our_origin() {
    assert_eq!(
        socket("/ws?token=s3cret", &[HOST, ORIGIN, UPGRADE, KEY]),
        Ok(Route::Socket {
            accept: "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=".into()
        })
    );
}

#[test]
fn localhost_names_the_same_server() {
    let route = socket(
        "/ws?token=s3cret",
        &[
            ("Host", "LOCALHOST:5173"),
            ("Origin", "http://localhost:5173"),
            ("upgrade", "WebSocket"),
            KEY,
        ],
    );
    assert!(matches!(route, Ok(Route::Socket { .. })));
}

#[test]
fn a_wrong_token_is_refused() {
    let route = socket("/ws?token=s3crex", &[HOST, ORIGIN, UPGRADE, KEY]);
    assert_eq!(route, Err(Refusal::BadToken));
    let longer = socket("/ws?token=s3cret0", &[HOST, ORIGIN, UPGRADE, KEY]);
    assert_eq!(longer, Err(Refusal::BadToken));
}

#[test]
fn a_token_with_bytes_swapped_is_wrong() {
    let route = Gate::new(PORT, "ab").route(&head("/ws?token=ba", &[HOST, ORIGIN, UPGRADE, KEY]));
    assert_eq!(route, Err(Refusal::BadToken));
}

#[test]
fn a_missing_token_is_refused() {
    assert_eq!(
        socket("/ws", &[HOST, ORIGIN, UPGRADE, KEY]),
        Err(Refusal::BadToken)
    );
    assert_eq!(
        socket("/ws?other=1&tokens=s3cret", &[HOST, ORIGIN, UPGRADE, KEY]),
        Err(Refusal::BadToken)
    );
}

#[test]
fn the_token_is_found_among_other_query_fields() {
    let route = socket("/ws?a=1&token=s3cret", &[HOST, ORIGIN, UPGRADE, KEY]);
    assert!(matches!(route, Ok(Route::Socket { .. })));
}

#[test]
fn a_foreign_origin_is_refused() {
    for origin in [
        "http://evil.example",
        "http://127.0.0.1:5174",
        "https://127.0.0.1:5173",
        "null",
    ] {
        let route = socket(
            "/ws?token=s3cret",
            &[HOST, ("Origin", origin), UPGRADE, KEY],
        );
        assert_eq!(route, Err(Refusal::ForeignOrigin), "{origin}");
    }
}

#[test]
fn a_socket_without_an_origin_is_refused() {
    assert_eq!(
        socket("/ws?token=s3cret", &[HOST, UPGRADE, KEY]),
        Err(Refusal::ForeignOrigin)
    );
}

#[test]
fn a_dns_rebinding_host_is_refused() {
    for host in [
        "evil.example:5173",
        "127.0.0.1:80",
        "127.0.0.1",
        "[::1]:5173",
    ] {
        let route = socket("/ws?token=s3cret", &[("Host", host), ORIGIN, UPGRADE, KEY]);
        assert_eq!(route, Err(Refusal::ForeignHost), "{host}");
        let page = gate().route(&head("/", &[("Host", host)]));
        assert_eq!(page, Err(Refusal::ForeignHost), "{host}");
    }
}

#[test]
fn a_request_without_a_host_is_refused() {
    assert_eq!(gate().route(&head("/", &[])), Err(Refusal::ForeignHost));
}

#[test]
fn the_socket_needs_an_upgrade_and_a_key() {
    assert_eq!(
        socket("/ws?token=s3cret", &[HOST, ORIGIN, KEY]),
        Err(Refusal::BadRequest)
    );
    assert_eq!(
        socket("/ws?token=s3cret", &[HOST, ORIGIN, ("Upgrade", "h2c"), KEY]),
        Err(Refusal::BadRequest)
    );
    assert_eq!(
        socket("/ws?token=s3cret", &[HOST, ORIGIN, UPGRADE]),
        Err(Refusal::BadRequest)
    );
}

#[test]
fn pages_need_no_token_and_name_a_file_of_the_ui() {
    assert_eq!(
        gate().route(&head("/", &[HOST])),
        Ok(Route::Page("index.html".into()))
    );
    assert_eq!(
        gate().route(&head("/?token=s3cret", &[HOST])),
        Ok(Route::Page("index.html".into()))
    );
    assert_eq!(
        gate().route(&head("/assets/app.js", &[HOST])),
        Ok(Route::Page("assets/app.js".into()))
    );
}

#[test]
fn a_page_outside_the_ui_is_not_found() {
    for target in [
        "/../secret",
        "/assets/../../secret",
        "/./index.html",
        "//etc/passwd",
        "/assets/",
        "/a\\b",
        "/c:/windows",
        "/a%2e%2e/b",
        "*",
    ] {
        assert_eq!(
            gate().route(&head(target, &[HOST])),
            Err(Refusal::NotFound),
            "{target}"
        );
    }
}

#[test]
fn only_get_is_served() {
    let bytes = b"POST / HTTP/1.1\r\nHost: 127.0.0.1:5173\r\n\r\n";
    let head = Head::parse(bytes).unwrap().unwrap();
    assert_eq!(gate().route(&head), Err(Refusal::MethodNotAllowed));
}

#[test]
fn a_head_is_read_once_complete() {
    let bytes = request("/", &[HOST]);
    assert_eq!(Head::parse(&bytes[..bytes.len() - 1]), Ok(None));
    let parsed = Head::parse(&bytes).unwrap().unwrap();
    assert_eq!(parsed.length, bytes.len());
}

#[test]
fn a_garbled_head_is_a_bad_request() {
    assert_eq!(
        Head::parse(b"\x00\x01 nonsense\r\n\r\n"),
        Err(Refusal::BadRequest)
    );
    let binary_header = b"GET / HTTP/1.1\r\nHost: \xff\r\n\r\n";
    assert_eq!(
        gate().route(&Head::parse(binary_header).unwrap().unwrap()),
        Err(Refusal::ForeignHost)
    );
}

#[test]
fn refusals_map_to_http_statuses() {
    assert_eq!(Refusal::BadRequest.status(), "400 Bad Request");
    assert_eq!(Refusal::BadToken.status(), "401 Unauthorized");
    assert_eq!(Refusal::ForeignHost.status(), "403 Forbidden");
    assert_eq!(Refusal::ForeignOrigin.status(), "403 Forbidden");
    assert_eq!(Refusal::NotFound.status(), "404 Not Found");
    assert_eq!(Refusal::MethodNotAllowed.status(), "405 Method Not Allowed");
    assert_eq!(
        Refusal::TooLarge.status(),
        "431 Request Header Fields Too Large"
    );
}

#[test]
fn tokens_are_random_hex() {
    let (a, b) = (random_token().unwrap(), random_token().unwrap());
    assert_eq!(a.len(), 32);
    assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);
}

#[test]
fn image_pixels_need_the_token_and_a_number() {
    assert_eq!(
        gate().route(&head("/images/3.png?token=s3cret", &[HOST])),
        Ok(Route::Image(3))
    );
    for target in ["/images/3.png", "/images/3.png?token=nope"] {
        assert_eq!(
            gate().route(&head(target, &[HOST])),
            Err(Refusal::BadToken),
            "{target}"
        );
    }
    for target in [
        "/images/x.png?token=s3cret",
        "/images/3?token=s3cret",
        "/images/-1.png?token=s3cret",
        "/images/3.png/more?token=s3cret",
    ] {
        assert_eq!(
            gate().route(&head(target, &[HOST])),
            Err(Refusal::NotFound),
            "{target}"
        );
    }
}

/// The app's developer connection (spec §13.4): `notcho dev --app` isn't a browser, so it sends
/// no `Origin`.
fn developer(target: &str, headers: &[(&str, &str)]) -> Result<String, Refusal> {
    gate().developer(&head(target, headers))
}

#[test]
fn the_developer_socket_opens_with_the_token_a_loopback_host_and_no_origin() {
    assert_eq!(
        developer("/developer?token=s3cret", &[HOST, UPGRADE, KEY]),
        Ok("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=".into())
    );
    let localhost = [("Host", "localhost:5173"), UPGRADE, KEY];
    assert!(developer("/developer?token=s3cret", &localhost).is_ok());
}

#[test]
fn a_developer_socket_from_a_browser_is_refused_whatever_its_origin() {
    for origin in ["http://127.0.0.1:5173", "https://evil.example", "null", ""] {
        let headers = [HOST, ("Origin", origin), UPGRADE, KEY];
        assert_eq!(
            developer("/developer?token=s3cret", &headers),
            Err(Refusal::ForeignOrigin),
            "{origin}"
        );
    }
}

#[test]
fn a_developer_socket_with_a_dns_rebinding_host_is_refused() {
    for host in ["evil.example:5173", "127.0.0.1:80", "127.0.0.1"] {
        let headers = [("Host", host), UPGRADE, KEY];
        assert_eq!(
            developer("/developer?token=s3cret", &headers),
            Err(Refusal::ForeignHost),
            "{host}"
        );
    }
    assert_eq!(
        developer("/developer?token=s3cret", &[UPGRADE, KEY]),
        Err(Refusal::ForeignHost)
    );
}

#[test]
fn a_developer_socket_with_a_wrong_or_missing_token_is_refused() {
    for target in ["/developer?token=s3creT", "/developer?token=", "/developer"] {
        assert_eq!(
            developer(target, &[HOST, UPGRADE, KEY]),
            Err(Refusal::BadToken),
            "{target}"
        );
    }
}

#[test]
fn the_developer_socket_is_only_at_its_path_and_needs_get_an_upgrade_and_a_key() {
    let all = [HOST, UPGRADE, KEY];
    assert_eq!(developer("/ws?token=s3cret", &all), Err(Refusal::NotFound));
    assert_eq!(
        developer("/developer?token=s3cret", &[HOST, KEY]),
        Err(Refusal::BadRequest)
    );
    assert_eq!(
        developer("/developer?token=s3cret", &[HOST, UPGRADE]),
        Err(Refusal::BadRequest)
    );
    let post =
        Head::parse(b"POST /developer?token=s3cret HTTP/1.1\r\nHost: 127.0.0.1:5173\r\n\r\n")
            .unwrap()
            .unwrap();
    assert_eq!(gate().developer(&post), Err(Refusal::MethodNotAllowed));
}

/// The handoff channel (spec §15.8): a guest app sends its token in `hello`, not in the URL.
fn handoff(target: &str, headers: &[(&str, &str)]) -> Result<String, Refusal> {
    gate().handoff(&head(target, headers))
}

#[test]
fn the_handoff_socket_opens_at_its_path_with_a_loopback_host_and_no_origin_or_token() {
    assert_eq!(
        handoff("/handoff", &[HOST, UPGRADE, KEY]),
        Ok("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=".into())
    );
    assert_eq!(
        handoff("/developer", &[HOST, UPGRADE, KEY]),
        Err(Refusal::NotFound)
    );
    assert_eq!(handoff("/handoff", &[HOST, KEY]), Err(Refusal::BadRequest));
}

#[test]
fn a_handoff_socket_from_a_browser_or_a_rebinding_host_is_refused() {
    let browser = [HOST, ("Origin", "https://evil.example"), UPGRADE, KEY];
    assert_eq!(handoff("/handoff", &browser), Err(Refusal::ForeignOrigin));
    let rebound = [("Host", "evil.example:5173"), UPGRADE, KEY];
    assert_eq!(handoff("/handoff", &rebound), Err(Refusal::ForeignHost));
}
