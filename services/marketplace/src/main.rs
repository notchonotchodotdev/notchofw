//! The marketplace service's process (composition root): reads its settings from the environment,
//! wires the real adapters into the account rules and serves the API.
#![cfg_attr(loom, allow(unused))]

#[cfg(not(loom))]
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use std::sync::Arc;

    use notcho_marketplace::accounts::{Marketplace, Ports};
    use notcho_marketplace::adapters::{
        DohDns, GitHubOAuth, OsRandom, StderrMailer, SystemClock, http_client,
    };
    use notcho_marketplace::postgres::PgStore;

    let var = |name: &str| std::env::var(name).map_err(|_| format!("set {name}"));
    let client = http_client()?;
    let ports = Ports {
        store: Arc::new(PgStore::connect(&var("DATABASE_URL")?).await?),
        clock: Arc::new(SystemClock),
        random: Arc::new(OsRandom),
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
    };
    let site = std::env::var("MARKET_SITE")
        .unwrap_or_else(|_| "https://market.notchonotcho.dev".to_owned());
    let address = std::env::var("MARKET_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let app = notcho_marketplace::http::router(Arc::new(Marketplace::new(ports, site)));
    let listener = tokio::net::TcpListener::bind(&address).await?;
    eprintln!("notcho-marketplace listening on {address}");
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(loom)]
fn main() {}
