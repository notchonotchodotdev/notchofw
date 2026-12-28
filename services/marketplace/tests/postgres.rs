//! The Postgres store against a real, throwaway Postgres: `initdb` into a temporary folder, started
//! with `pg_ctl` on a free port and stopped when the test ends. It needs the PostgreSQL server
//! binaries, from `NOTCHO_POSTGRES_BIN` or `PATH`; without them it is skipped, unless
//! `NOTCHO_REQUIRE_POSTGRES=1` (CI on Linux and Windows) makes that a failure.
#![cfg(not(loom))]

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use notcho_marketplace::ports::Limiter;
use notcho_marketplace::postgres::PgStore;
use notcho_marketplace::store::{Store, StoreError, Token};

/// The folder holding `initdb` and `pg_ctl`.
fn postgres_bin() -> Option<PathBuf> {
    let exe = |dir: &Path| dir.join(format!("initdb{}", std::env::consts::EXE_SUFFIX));
    if let Some(dir) = std::env::var_os("NOTCHO_POSTGRES_BIN") {
        return Some(PathBuf::from(dir));
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find(|dir| exe(dir).is_file())
}

/// A running server; stopped on drop.
struct Server {
    bin: PathBuf,
    data: PathBuf,
    port: u16,
    _dir: tempfile::TempDir,
}

impl Server {
    fn start(bin: PathBuf) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let run = |program: &str, args: &[&std::ffi::OsStr]| {
            let output = Command::new(bin.join(program)).args(args).output().unwrap();
            assert!(
                output.status.success(),
                "{program}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(
            "initdb",
            &[
                "-D".as_ref(),
                data.as_os_str(),
                "-U".as_ref(),
                "postgres".as_ref(),
                "-A".as_ref(),
                "trust".as_ref(),
                "-E".as_ref(),
                "UTF8".as_ref(),
                "--no-locale".as_ref(),
            ],
        );
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        // TCP on loopback only, no Unix socket (Windows has none), and no durability for a test.
        let settings = format!(
            "\nport = {port}\nlisten_addresses = '127.0.0.1'\nunix_socket_directories = ''\nfsync = off\n"
        );
        let conf = data.join("postgresql.conf");
        let mut text = std::fs::read_to_string(&conf).unwrap();
        text.push_str(&settings);
        std::fs::write(&conf, text).unwrap();
        let log = dir.path().join("log");
        // The server pg_ctl starts inherits its standard handles: on Windows a pipe it holds open
        // never ends, so waiting for pg_ctl's output would wait for the server. Its log has it all.
        let started = Command::new(bin.join("pg_ctl"))
            .arg("-D")
            .arg(&data)
            .arg("-l")
            .arg(&log)
            .args(["-w", "start"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(
            started.success(),
            "pg_ctl start: {}",
            std::fs::read_to_string(&log).unwrap_or_default()
        );
        Self {
            bin,
            data,
            port,
            _dir: dir,
        }
    }

    fn url(&self) -> String {
        format!("postgres://postgres@127.0.0.1:{}/postgres", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new(self.bin.join("pg_ctl"))
            .arg("-D")
            .arg(&self.data)
            .args(["-m", "immediate", "stop"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[tokio::test]
async fn the_postgres_store_passes_the_contract() {
    let Some(bin) = postgres_bin() else {
        assert!(
            std::env::var("NOTCHO_REQUIRE_POSTGRES").as_deref() != Ok("1"),
            "PostgreSQL's binaries aren't on PATH"
        );
        eprintln!("skipped: no PostgreSQL (set NOTCHO_POSTGRES_BIN or put initdb on PATH)");
        return;
    };
    let server = Server::start(bin);
    let store = PgStore::connect(&server.url()).await.unwrap();
    support::contract::contract(&store).await;
    // The listing contract, on a database of its own.
    let admin = sqlx::PgPool::connect(&server.url()).await.unwrap();
    sqlx::query("CREATE DATABASE listings")
        .execute(&admin)
        .await
        .unwrap();
    let listings_url = format!("postgres://postgres@127.0.0.1:{}/listings", server.port);
    support::listing_contract::contract(&PgStore::connect(&listings_url).await.unwrap()).await;
    // The review log, the blocks and their histories are append-only, even to the database's
    // owner.
    let listings_db = sqlx::PgPool::connect(&listings_url).await.unwrap();
    for change in [
        "UPDATE review_log SET actor = 'someone'",
        "DELETE FROM review_log",
        "TRUNCATE review_log",
        "UPDATE version_blocks SET actor = 'someone'",
        "DELETE FROM version_blocks",
        // A block's history and reminder refer to it, so they are truncated together.
        "TRUNCATE version_blocks, block_events, block_reminders",
        "UPDATE block_events SET actor = 'someone'",
        "DELETE FROM block_events",
        "TRUNCATE block_events",
    ] {
        let error = sqlx::query(change).execute(&listings_db).await.unwrap_err();
        assert!(
            error.to_string().contains("append-only"),
            "{change}: {error}"
        );
    }

    // The community contract, on a database of its own; its moderation log is append-only too.
    sqlx::query("CREATE DATABASE community")
        .execute(&admin)
        .await
        .unwrap();
    let community_url = format!("postgres://postgres@127.0.0.1:{}/community", server.port);
    support::community_contract::contract(&PgStore::connect(&community_url).await.unwrap()).await;
    let community_db = sqlx::PgPool::connect(&community_url).await.unwrap();
    for change in [
        "UPDATE moderation_log SET actor = 'someone'",
        "DELETE FROM moderation_log",
        "TRUNCATE moderation_log",
    ] {
        let error = sqlx::query(change)
            .execute(&community_db)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("append-only"),
            "{change}: {error}"
        );
    }

    // The payment contract, on a database of its own.
    sqlx::query("CREATE DATABASE payments")
        .execute(&admin)
        .await
        .unwrap();
    let payments_url = format!("postgres://postgres@127.0.0.1:{}/payments", server.port);
    support::payment_contract::contract(&PgStore::connect(&payments_url).await.unwrap()).await;
    // The ledger is append-only too.
    let payments_db = sqlx::PgPool::connect(&payments_url).await.unwrap();
    for change in [
        "UPDATE ledger SET net = 0",
        "DELETE FROM ledger",
        "TRUNCATE ledger",
    ] {
        let error = sqlx::query(change).execute(&payments_db).await.unwrap_err();
        assert!(
            error.to_string().contains("append-only"),
            "{change}: {error}"
        );
    }

    // The limiter contract, on a database of its own. Its counts are the database's: another
    // instance, or this one restarted, sees them.
    sqlx::query("CREATE DATABASE limits")
        .execute(&admin)
        .await
        .unwrap();
    let limits_url = format!("postgres://postgres@127.0.0.1:{}/limits", server.port);
    let clock = Arc::new(support::FakeClock::default());
    let limiter = PgStore::connect(&limits_url)
        .await
        .unwrap()
        .limiter(clock.clone());
    support::limiter_contract::contract(&limiter, &clock).await;
    assert!(limiter.hit("shared", 1, 3600).await.unwrap());
    let other = Arc::new(
        PgStore::connect(&limits_url)
            .await
            .unwrap()
            .limiter(clock.clone()),
    );
    assert!(!other.hit("shared", 1, 3600).await.unwrap());
    // Hits sent at the same time are each counted.
    let hits = futures_join_all((0..10).map(|_| {
        let other = other.clone();
        async move { other.hit("burst", 5, 3600).await }
    }))
    .await;
    assert_eq!(hits.iter().filter(|hit| *hit.as_ref().unwrap()).count(), 5);
    // A database failure is the port's error.
    let limits_db = sqlx::PgPool::connect(&limits_url).await.unwrap();
    sqlx::query("DROP TABLE rate_limits")
        .execute(&limits_db)
        .await
        .unwrap();
    assert!(limiter.hit("a", 1, 60).await.is_err());
    assert!(limiter.prune().await.is_err());

    // A second connect finds the schema up to date.
    let store = PgStore::connect(&server.url()).await.unwrap();
    // A database failure that isn't a unique value taken: a token for no account.
    let orphan = Token {
        id: "t9".to_owned(),
        account_id: "nobody".to_owned(),
        hash: "h9".to_owned(),
        scopes: vec![],
        label: String::new(),
        created_at: 0,
        expires_at: None,
    };
    assert!(matches!(
        store.insert_token(&orphan).await,
        Err(StoreError::Backend(_))
    ));

    // The account rules run on it end to end.
    let world = support::World::with_store(Arc::new(store));
    let (session, secret) = world.developer("eve@example.com").await;
    let principal = world.principal(&session).await;
    let made = world
        .market
        .create_token(
            &principal,
            "ci",
            &["publish:*".to_owned()],
            &world.code(&secret),
        )
        .await
        .unwrap();
    assert!(
        world
            .market
            .may_publish(&world.principal(&made.token).await, "com.example.focus")
            .is_ok()
    );
}

/// Every file in `migrations/` is embedded, by its version and description, as sqlx's `migrate!`
/// would read it.
#[test]
fn every_migration_file_is_embedded() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut files: Vec<(i64, String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            let (version, description) = name.split_once('_').unwrap();
            (
                version.parse().unwrap(),
                description.replace('_', " "),
                std::fs::read_to_string(&path).unwrap(),
            )
        })
        .collect();
    files.sort();
    let embedded: Vec<(i64, String, String)> = notcho_marketplace::postgres::MIGRATIONS
        .iter()
        .map(|&(version, description, sql)| (version, description.to_owned(), sql.to_owned()))
        .collect();
    assert_eq!(embedded, files);
}

/// Runs them all at once, on the test's runtime.
async fn futures_join_all<F: std::future::Future + Send + 'static>(
    futures: impl Iterator<Item = F>,
) -> Vec<F::Output>
where
    F::Output: Send,
{
    let mut tasks = tokio::task::JoinSet::new();
    for future in futures {
        tasks.spawn(future);
    }
    tasks.join_all().await
}
