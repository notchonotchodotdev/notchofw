//! What a plugin may fetch (spec §13.3): which URLs, methods and headers, and how a redirect
//! changes the request.

use std::net::Ipv4Addr;

use notcho_protocol::bridge::{HostError, HostErrorName};
use url::{Host, Url};

use super::{HttpRequest, HttpResponse};

/// Headers the service or the HTTP stack sets, which a plugin can't send.
const OWNED_HEADERS: &[&str] = &[
    "host",
    "user-agent",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "expect",
    // The body cap counts decompressed bytes, so only the adapter picks encodings.
    "accept-encoding",
];

/// Methods that tunnel or echo the request rather than fetch.
const FORBIDDEN_METHODS: &[&str] = &["CONNECT", "TRACE", "TRACK"];

/// Headers describing a body, dropped with it when a redirect turns the request into a `GET`.
const BODY_HEADERS: &[&str] = &[
    "content-type",
    "content-encoding",
    "content-language",
    "content-location",
];

/// Headers carrying credentials, dropped on a redirect to another origin.
const CREDENTIAL_HEADERS: &[&str] = &["authorization", "cookie"];

/// Which client carries a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Route {
    /// Through the filtering resolver.
    Public,
    /// To this machine, for a side-loaded plugin in developer mode.
    Localhost,
}

/// Where a plugin may fetch from: its manifest's `network.hosts`, and whether the developer-mode
/// exception for `http://localhost` and `http://127.0.0.1` applies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    pub hosts: Vec<String>,
    pub developer: bool,
}

pub(super) fn parse(url: &str) -> Result<Url, HostError> {
    Url::parse(url).map_err(|e| invalid_url(url, &e))
}

pub(super) fn invalid_url(url: &str, error: &url::ParseError) -> HostError {
    type_error(format!("`{url}` is not a valid URL: {error}"))
}

/// Which client `url` goes through, or why it may not be fetched.
pub(super) fn route(scope: &Scope, url: &Url) -> Result<Route, HostError> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(type_error(
            "a URL with credentials can't be fetched; send an Authorization header".into(),
        ));
    }
    let host = url.host();
    let localhost = matches!(
        host,
        Some(Host::Domain("localhost") | Host::Ipv4(Ipv4Addr::LOCALHOST))
    );
    if scope.developer && url.scheme() == "http" && localhost {
        return Ok(Route::Localhost);
    }
    if url.scheme() != "https" {
        return Err(blocked(format!(
            "`{url}` is not https:; plugins may only fetch https: URLs"
        )));
    }
    match host {
        Some(Host::Domain(name)) if allows(&scope.hosts, name) => Ok(Route::Public),
        _ => Err(blocked(format!(
            "`{}` is not allowed: add it to network.hosts in notcho.json",
            url.host_str().unwrap_or_default()
        ))),
    }
}

/// Whether `host` (lowercase and in punycode, as [`Url`] gives it) is one of `hosts`, where
/// `*.name` matches any subdomain of `name` but not `name` itself. One trailing dot is ignored.
/// The marketplace's static scan reads hosts the same way (NOT-532).
#[must_use]
pub fn allows(hosts: &[String], host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    hosts.iter().any(|entry| match entry.strip_prefix("*.") {
        Some(parent) => host
            .strip_suffix(parent)
            .and_then(|sub| sub.strip_suffix('.'))
            .is_some_and(|label| !label.is_empty()),
        None => host == entry,
    })
}

/// Refuses a method or header a plugin may not choose.
pub(super) fn check_request(method: &str, headers: &[(String, String)]) -> Result<(), HostError> {
    if FORBIDDEN_METHODS
        .iter()
        .any(|m| m.eq_ignore_ascii_case(method))
    {
        return Err(type_error(format!("the `{method}` method is not allowed")));
    }
    for (name, _) in headers {
        let name = name.to_ascii_lowercase();
        if OWNED_HEADERS.contains(&name.as_str()) || name.starts_with("proxy-") {
            return Err(type_error(format!(
                "the `{name}` header is set by notcho and can't be changed"
            )));
        }
    }
    Ok(())
}

/// Where `response` redirects to, if it is a redirect with a `Location`.
pub(super) fn location(response: &HttpResponse) -> Option<&str> {
    if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("location"))
        .map(|(_, value)| value.as_str())
}

/// The request a `status` redirect from `request` to `url` makes, as the Fetch standard has it:
/// 301 and 302 turn a `POST` into a `GET`, 303 turns anything but `HEAD` into one, dropping the
/// body; another origin (scheme, host or port) gets no credentials.
pub(super) fn redirected(request: &HttpRequest, status: u16, url: Url) -> HttpRequest {
    let method = &request.method;
    let is = |name: &str| method.eq_ignore_ascii_case(name);
    let to_get = (matches!(status, 301 | 302) && is("POST")) || (status == 303 && !is("HEAD"));
    let cross_origin = url.origin() != request.url.origin();
    let mut next = request.clone();
    next.url = url;
    if to_get {
        next.method = "GET".into();
        next.body.clear();
    }
    next.headers.retain(|(name, _)| {
        let name = name.to_ascii_lowercase();
        let body = to_get && BODY_HEADERS.contains(&name.as_str());
        let credentials = cross_origin && CREDENTIAL_HEADERS.contains(&name.as_str());
        !(body || credentials)
    });
    next
}

pub(super) fn type_error(message: String) -> HostError {
    HostError {
        name: HostErrorName::TypeError,
        message,
    }
}

pub(super) fn blocked(message: String) -> HostError {
    HostError {
        name: HostErrorName::NetworkBlockedError,
        message,
    }
}
