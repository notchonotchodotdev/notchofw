//! notcho-network — the real network adapters (spec §3.2, §13.3, ADR 0010): [`ReqwestClient`]
//! implements the core's `HttpClient` port and [`SystemResolver`] its `Resolver` port. The
//! policy (allowlist, redirects, limits) stays in `notcho_core::network`; this crate only moves
//! bytes, and every name it connects to goes through the resolver it was given.
#![cfg(not(loom))]

use std::error::Error;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use notcho_core::network::{
    Done, FilteringResolver, HttpClient, HttpError, HttpRequest, HttpResponse, InFlight,
    LocalhostResolver, ResolveError, Resolver,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Method, redirect, retry};
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::runtime::Runtime;
use tokio::task::AbortHandle;

/// `notcho/<version> (<os>)`, ADR 0032 §7's form, which the marketplace reads.
macro_rules! user_agent {
    ($os:literal) => {
        concat!("notcho/", env!("CARGO_PKG_VERSION"), " (", $os, ")")
    };
}

/// Sent with every request, the marketplace's included; plugins can't change it (spec §13.3).
#[cfg(target_os = "macos")]
pub const USER_AGENT: &str = user_agent!("macos");
#[cfg(windows)]
pub const USER_AGENT: &str = user_agent!("windows");
#[cfg(not(any(target_os = "macos", windows)))]
pub const USER_AGENT: &str = user_agent!("linux");

/// How long a connection, TLS handshake included, may take (spec §13.3).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// HTTP/1.1 over rustls (ring, the OS trust store), on its own Tokio runtime. It follows no
/// redirect, keeps no cookie, ignores proxy settings (a proxy would resolve names itself) and
/// never retries; names resolve only through the resolver it was built with. It asks for gzip
/// and refuses a body over the request's `max_body` bytes once decompressed.
pub struct ReqwestClient {
    client: Client,
    runtime: Runtime,
}

impl ReqwestClient {
    /// A client whose every lookup goes through `resolver`; production passes a
    /// `FilteringResolver` over [`SystemResolver`].
    pub fn new(resolver: Arc<dyn Resolver>) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(BuilderVerifierExt::with_platform_verifier)?
            .with_no_client_auth();
        let client = Client::builder()
            .tls_backend_preconfigured(tls)
            .dns_resolver(Arc::new(Lookup(resolver)))
            .no_proxy()
            .redirect(redirect::Policy::none())
            .retry(retry::never())
            .referer(false)
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("notcho-network")
            .enable_all()
            .build()?;
        Ok(Self { client, runtime })
    }
}

/// The two clients the core's `Fetcher` sends plugins' requests through (spec §13.3).
pub struct PluginClients {
    /// Resolves through a `FilteringResolver` over [`SystemResolver`]: every plugin request.
    pub public: ReqwestClient,
    /// Resolves only `localhost`: side-loaded plugins' developer-mode requests to this machine.
    pub localhost: ReqwestClient,
}

impl PluginClients {
    pub fn new() -> Result<Self, Box<dyn Error + Send + Sync>> {
        Ok(Self {
            public: ReqwestClient::new(Arc::new(FilteringResolver::new(SystemResolver)))?,
            localhost: ReqwestClient::new(Arc::new(LocalhostResolver))?,
        })
    }
}

impl HttpClient for ReqwestClient {
    fn send(&self, request: HttpRequest, done: Done) -> Box<dyn InFlight> {
        let client = self.client.clone();
        let task = self
            .runtime
            .spawn(async move { done(exchange(&client, request).await) });
        Box::new(Task(task.abort_handle()))
    }
}

async fn exchange(client: &Client, request: HttpRequest) -> Result<HttpResponse, HttpError> {
    let max_body = request.max_body;
    let method = Method::from_bytes(request.method.as_bytes())
        .map_err(|e| HttpError::Failed(format!("invalid method: {e}")))?;
    let mut builder = client
        .request(method, request.url)
        .timeout(request.timeout)
        .body(request.body);
    for (name, value) in request.headers {
        // Header values are byte strings, as the web's `Headers` keeps them: one char per byte.
        let bytes: Vec<u8> = value
            .chars()
            .map(u8::try_from)
            .collect::<Result<_, _>>()
            .map_err(|_| {
                HttpError::Failed(format!("header `{name}` has a character above U+00FF"))
            })?;
        builder = builder.header(name, bytes);
    }
    let mut response = builder.send().await.map_err(classify)?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            let value = value.as_bytes().iter().map(|&b| char::from(b)).collect();
            (name.as_str().to_owned(), value)
        })
        .collect();
    // Chunks arrive decompressed, so the cap holds against a gzip bomb too.
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(classify)? {
        if body.len() + chunk.len() > max_body {
            return Err(HttpError::BodyTooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

/// Maps `reqwest`'s error to the port's: the resolver's refusal, found anywhere in the chain of
/// causes, is `Blocked`.
fn classify(error: reqwest::Error) -> HttpError {
    if error.is_timeout() {
        return HttpError::TimedOut;
    }
    let mut cause: Option<&(dyn Error + 'static)> = Some(&error);
    while let Some(e) = cause {
        if let Some(ResolveError::Blocked { host, address }) = e.downcast_ref() {
            return HttpError::Blocked {
                host: host.clone(),
                address: *address,
            };
        }
        cause = e.source();
    }
    HttpError::Failed(describe(&error))
}

/// The error and its causes, joined, since `reqwest`'s own text leaves the causes out.
fn describe(error: &(dyn Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(e) = cause {
        text.push_str(": ");
        text.push_str(&e.to_string());
        cause = e.source();
    }
    text
}

struct Task(AbortHandle);

impl InFlight for Task {
    fn abort(self: Box<Self>) {
        self.0.abort();
    }
}

/// The port's resolver as `reqwest` wants it. Lookups block, so they run on Tokio's blocking pool.
struct Lookup(Arc<dyn Resolver>);

impl Resolve for Lookup {
    fn resolve(&self, name: Name) -> Resolving {
        let resolver = Arc::clone(&self.0);
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addresses = tokio::task::spawn_blocking(move || resolver.resolve(&host)).await??;
            let addresses: Addrs = Box::new(addresses.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            Ok(addresses)
        })
    }
}

/// The operating system's resolver (`getaddrinfo` and its equivalents).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ResolveError> {
        (host, 0)
            .to_socket_addrs()
            .map(|addresses| addresses.map(|a| a.ip()).collect())
            .map_err(|e| ResolveError::Failed(format!("`{host}` did not resolve: {e}")))
    }
}
