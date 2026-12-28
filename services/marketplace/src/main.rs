//! The marketplace service's process (composition root): reads its settings from the environment,
//! wires the real adapters into the account rules and serves the API.
#![cfg_attr(loom, allow(unused))]

#[cfg(not(loom))]
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use std::sync::Arc;

    use notcho_marketplace::accounts::{Marketplace, Ports};
    use notcho_marketplace::adapters::{
        DohDns, FsBlobs, GitHubOAuth, KeySigner, NoVendor, OsRandom, StderrMailer, SystemClock,
        http_client,
    };
    use notcho_marketplace::clamav::ClamScan;
    use notcho_marketplace::community::{Community, CommunityPorts};
    use notcho_marketplace::listings::{ListingPorts, Listings};
    use notcho_marketplace::payments::{PaymentPorts, Payments};
    use notcho_marketplace::postgres::PgStore;

    let var = |name: &str| std::env::var(name).map_err(|_| format!("set {name}"));
    let client = http_client()?;
    let store = Arc::new(PgStore::connect(&var("DATABASE_URL")?).await?);
    let clock = Arc::new(SystemClock);
    let random = Arc::new(OsRandom);
    let ports = Ports {
        store: store.clone(),
        clock: clock.clone(),
        random: random.clone(),
        mailer: Arc::new(StderrMailer),
        github: Arc::new(GitHubOAuth {
            client: client.clone(),
            client_id: var("GITHUB_CLIENT_ID")?,
            client_secret: var("GITHUB_CLIENT_SECRET")?,
            web: "https://github.com".to_owned(),
            api: "https://api.github.com".to_owned(),
        }),
        dns: Arc::new(DohDns {
            client,
            endpoint: "https://cloudflare-dns.com/dns-query".to_owned(),
        }),
        // In the database, so every instance shares the counts and a restart keeps them.
        limiter: Arc::new(store.limiter(clock.clone())),
    };
    let site = std::env::var("MARKET_SITE")
        .unwrap_or_else(|_| "https://market.notchonotcho.dev".to_owned());
    let address = std::env::var("MARKET_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let market = Arc::new(Marketplace::new(ports, site));
    let scanner = ClamScan {
        program: std::env::var("MARKET_CLAMSCAN")
            .unwrap_or_else(|_| "clamscan".to_owned())
            .into(),
    };
    let signer = Arc::new(
        KeySigner::load(var("MARKET_SIGNING_KEY")?, var("MARKET_LICENSE_KEY")?).map_err(|e| e.0)?,
    );
    // The files the checks reject on sight: none unless MARKET_KNOWN_BAD names a list.
    let known_bad = match std::env::var("MARKET_KNOWN_BAD") {
        Ok(path) => notcho_marketplace::listings::known_bad(&std::fs::read_to_string(path)?)?,
        Err(_) => vec![],
    };
    let listings = ListingPorts {
        store: store.clone(),
        blobs: Arc::new(FsBlobs::new(var("MARKET_BLOBS")?)),
        scanner: Arc::new(scanner),
        signing: Arc::new(notcho_marketplace::signing::SignatureShape),
        known_bad,
        reviewers: std::env::var("MARKET_REVIEWERS").ok(),
        clock: clock.clone(),
        signer: signer.clone(),
    };
    let listings = Arc::new(Listings::new(listings, market.clone()));
    // No merchant of record is picked yet (ADR 0033, Decisions 1): checkout and the webhook refuse.
    let payments = Arc::new(Payments::new(
        PaymentPorts {
            store: store.clone(),
            vendor: Arc::new(NoVendor),
            signer,
            clock: clock.clone(),
            random: random.clone(),
        },
        listings.clone(),
    ));
    let community = Arc::new(Community::new(
        CommunityPorts {
            store,
            clock,
            random,
        },
        listings.clone(),
    ));
    let cleaner = market.clone();
    let closer = community.clone();
    let till = payments.clone();
    tokio::spawn(async move {
        let mut hourly = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            hourly.tick().await;
            if let Err(error) = cleaner.clean_up().await {
                eprintln!("clean-up failed: {error:?}");
            }
            if let Err(error) = closer.clean_up().await {
                eprintln!("community clean-up failed: {error:?}");
            }
            if let Err(error) = till.clean_up().await {
                eprintln!("payments clean-up failed: {error:?}");
            }
        }
    });
    // The automated checks, on what was uploaded since the last run (NOT-479), then
    // countersigning and publishing what reviewers approved (NOT-480).
    let checker = listings.clone();
    tokio::spawn(async move {
        let mut every_minute = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            every_minute.tick().await;
            if let Err(error) = checker.run_checks().await {
                eprintln!("checks failed: {error:?}");
            }
            if let Err(error) = checker.run_publish().await {
                eprintln!("publishing failed: {error:?}");
            }
        }
    });
    // Behind a proxy, the client IP that limits count is the one it forwards.
    let proxies = notcho_marketplace::http::TrustedProxies::parse(
        &std::env::var("MARKET_TRUSTED_PROXY").unwrap_or_default(),
    )?;
    let app = notcho_marketplace::http::api(community)
        .merge(notcho_marketplace::http::payments::router(payments.clone()))
        .merge(notcho_marketplace::web::payments_router(payments))
        .layer(axum::Extension(proxies));
    let listener = tokio::net::TcpListener::bind(&address).await?;
    eprintln!("notcho-marketplace listening on {address}");
    // The connection's address is what the per-IP limits count, unless it is a trusted proxy.
    let app = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(loom)]
fn main() {}
