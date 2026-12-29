//! The real `Store`: Postgres through sqlx, with the migrations in `migrations/`. Only SQL and
//! row mapping; the rules are in [`crate::accounts`].

use std::borrow::Cow;

use sqlx::migrate::{Migration, MigrationType, Migrator};
use sqlx::postgres::{PgArguments, PgPool, PgRow};
use sqlx::query::Query;
use sqlx::{Postgres, Row, SqlStr};

use notcho_core::catalog::Block;

use crate::listings::{
    AppBuild, BlockAction, BlockEvent, Kind, Listing, ListingQuery, ListingStore, ListingVersion,
    Move, Published, State, VersionBlock, newer,
};
use crate::ports::BoxFuture;
use crate::store::{
    Account, DeviceGrant, LinkedKey, Secret, SecretKind, Store, StoreError, StoreResult, Token,
};

mod community;
mod limits;
mod payments;

pub use limits::PgLimiter;

/// The files in `migrations/`, by version and description. They are embedded here rather than by
/// sqlx's `migrate!`, whose `macros` feature brings in the MySQL and SQLite drivers.
pub const MIGRATIONS: &[(i64, &str, &str)] = &[
    (
        1,
        "accounts",
        include_str!("../migrations/0001_accounts.sql"),
    ),
    (
        2,
        "listings",
        include_str!("../migrations/0002_listings.sql"),
    ),
    (
        3,
        "hardening",
        include_str!("../migrations/0003_hardening.sql"),
    ),
    (4, "review", include_str!("../migrations/0004_review.sql")),
    (5, "publish", include_str!("../migrations/0005_publish.sql")),
    (
        6,
        "community",
        include_str!("../migrations/0006_community.sql"),
    ),
    (
        8,
        "payments",
        include_str!("../migrations/0008_payments.sql"),
    ),
    (
        9,
        "activations",
        include_str!("../migrations/0009_activations.sql"),
    ),
    (
        10,
        "recovery codes",
        include_str!("../migrations/0010_recovery_codes.sql"),
    ),
    (
        11,
        "refunds",
        include_str!("../migrations/0011_refunds.sql"),
    ),
    (
        12,
        "rate limits",
        include_str!("../migrations/0012_rate_limits.sql"),
    ),
    (13, "ledger", include_str!("../migrations/0013_ledger.sql")),
    (
        14,
        "check claims",
        include_str!("../migrations/0014_check_claims.sql"),
    ),
    (
        15,
        "block process",
        include_str!("../migrations/0015_block_process.sql"),
    ),
    (
        16,
        "device licenses",
        include_str!("../migrations/0016_device_licenses.sql"),
    ),
    (
        17,
        "order devices",
        include_str!("../migrations/0017_order_devices.sql"),
    ),
    (
        18,
        "stored unblocks",
        include_str!("../migrations/0018_stored_unblocks.sql"),
    ),
    (
        19,
        "sliding limits",
        include_str!("../migrations/0019_sliding_limits.sql"),
    ),
    (
        20,
        "dispute outcomes",
        include_str!("../migrations/0020_dispute_outcomes.sql"),
    ),
];

fn migrator() -> Migrator {
    let migrations = MIGRATIONS
        .iter()
        .map(|&(version, description, sql)| {
            Migration::new(
                version,
                Cow::Borrowed(description),
                MigrationType::Simple,
                SqlStr::from_static(sql),
                false,
            )
        })
        .collect();
    Migrator {
        migrations: Cow::Owned(migrations),
        ..Migrator::DEFAULT
    }
}

pub struct PgStore(PgPool);

impl PgStore {
    /// Connects to `url` and brings the schema up to date.
    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        let pool = PgPool::connect(url).await?;
        migrator().run(&pool).await?;
        Ok(Self(pool))
    }

    /// Runs a change; whether it changed a row.
    async fn changed(&self, query: Query<'_, Postgres, PgArguments>) -> StoreResult<bool> {
        let done = query.execute(&self.0).await.map_err(store_error)?;
        Ok(done.rows_affected() > 0)
    }
}

fn store_error(error: sqlx::Error) -> StoreError {
    match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => StoreError::Conflict,
        _ => StoreError::Backend(error.to_string()),
    }
}

fn account(row: &PgRow) -> Result<Account, sqlx::Error> {
    Ok(Account {
        id: row.try_get("id")?,
        email: row.try_get("email")?,
        display_name: row.try_get("display_name")?,
        website: row.try_get("website")?,
        github_id: row.try_get("github_id")?,
        github_login: row.try_get("github_login")?,
        domain: row.try_get("domain")?,
        domain_token: row.try_get("domain_token")?,
        domain_verified: row.try_get("domain_verified")?,
        totp_secret: row.try_get("totp_secret")?,
        totp_enabled: row.try_get("totp_enabled")?,
        totp_last_step: row.try_get("totp_last_step")?,
        reviewer: row.try_get("reviewer")?,
        created_at: row.try_get("created_at")?,
    })
}

fn token(row: &PgRow) -> Result<Token, sqlx::Error> {
    Ok(Token {
        id: row.try_get("id")?,
        account_id: row.try_get("account_id")?,
        hash: row.try_get("hash")?,
        scopes: row.try_get("scopes")?,
        label: row.try_get("label")?,
        created_at: row.try_get("created_at")?,
        expires_at: row.try_get("expires_at")?,
    })
}

fn device(row: &PgRow) -> Result<DeviceGrant, sqlx::Error> {
    Ok(DeviceGrant {
        code_hash: row.try_get("code_hash")?,
        user_code: row.try_get("user_code")?,
        scopes: row.try_get("scopes")?,
        expires_at: row.try_get("expires_at")?,
        poll_every: row.try_get("poll_every")?,
        last_poll: row.try_get("last_poll")?,
        account_id: row.try_get("account_id")?,
        denied: row.try_get("denied")?,
    })
}

fn key(row: &PgRow) -> Result<LinkedKey, sqlx::Error> {
    Ok(LinkedKey {
        key: row.try_get("key")?,
        account_id: row.try_get("account_id")?,
        linked_at: row.try_get("linked_at")?,
    })
}

/// The account columns, in the order [`PgStore::write_account`] binds them.
macro_rules! account_columns {
    () => {
        "id, email, display_name, website, github_id, github_login, domain, domain_token, \
         domain_verified, totp_secret, totp_enabled, totp_last_step, created_at, reviewer"
    };
}

impl PgStore {
    async fn account_where<T>(&self, sql: &'static str, value: T) -> StoreResult<Option<Account>>
    where
        T: for<'q> sqlx::Encode<'q, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send,
    {
        let row = sqlx::query(sql)
            .bind(value)
            .fetch_optional(&self.0)
            .await
            .map_err(store_error)?;
        row.as_ref().map(account).transpose().map_err(store_error)
    }

    async fn write_account(&self, sql: &'static str, a: &Account) -> StoreResult<()> {
        sqlx::query(sql)
            .bind(&a.id)
            .bind(&a.email)
            .bind(&a.display_name)
            .bind(&a.website)
            .bind(a.github_id)
            .bind(&a.github_login)
            .bind(&a.domain)
            .bind(&a.domain_token)
            .bind(a.domain_verified)
            .bind(&a.totp_secret)
            .bind(a.totp_enabled)
            .bind(a.totp_last_step)
            .bind(a.created_at)
            .bind(a.reviewer)
            .execute(&self.0)
            .await
            .map_err(store_error)?;
        Ok(())
    }
}

impl Store for PgStore {
    fn insert_account<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.write_account(
            concat!(
                "INSERT INTO accounts (",
                account_columns!(),
                ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)"
            ),
            account,
        ))
    }

    fn account<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Account>>> {
        Box::pin(self.account_where(
            concat!(
                "SELECT ",
                account_columns!(),
                " FROM accounts WHERE id = $1"
            ),
            id,
        ))
    }

    fn account_by_email<'a>(
        &'a self,
        email: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<Account>>> {
        Box::pin(self.account_where(
            concat!(
                "SELECT ",
                account_columns!(),
                " FROM accounts WHERE email = $1"
            ),
            email,
        ))
    }

    fn account_by_github(&self, id: i64) -> BoxFuture<'_, StoreResult<Option<Account>>> {
        Box::pin(self.account_where(
            concat!(
                "SELECT ",
                account_columns!(),
                " FROM accounts WHERE github_id = $1"
            ),
            id,
        ))
    }

    fn set_profile<'a>(
        &'a self,
        id: &'a str,
        display_name: Option<Option<&'a str>>,
        website: Option<Option<&'a str>>,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            self.changed(
                sqlx::query(
                    "UPDATE accounts SET display_name = CASE WHEN $2 THEN $3 ELSE display_name END, \
                     website = CASE WHEN $4 THEN $5 ELSE website END WHERE id = $1",
                )
                .bind(id)
                .bind(display_name.is_some())
                .bind(display_name.flatten())
                .bind(website.is_some())
                .bind(website.flatten()),
            )
            .await?;
            Ok(())
        })
    }

    fn set_domain<'a>(
        &'a self,
        id: &'a str,
        domain: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            self.changed(
                sqlx::query(
                    "UPDATE accounts SET domain = $2, domain_token = $3, domain_verified = FALSE \
                     WHERE id = $1",
                )
                .bind(id)
                .bind(domain)
                .bind(token),
            )
            .await?;
            Ok(())
        })
    }

    fn verify_domain<'a>(
        &'a self,
        id: &'a str,
        domain: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "UPDATE accounts SET domain_verified = TRUE \
                 WHERE id = $1 AND domain = $2 AND domain_token = $3",
                )
                .bind(id)
                .bind(domain)
                .bind(token),
            ),
        )
    }

    fn set_github<'a>(
        &'a self,
        id: &'a str,
        github_id: i64,
        login: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "UPDATE accounts SET github_id = $2, github_login = $3 \
                 WHERE id = $1 AND (github_id IS NULL OR github_id = $2)",
                )
                .bind(id)
                .bind(github_id)
                .bind(login),
            ),
        )
    }

    fn set_totp_secret<'a>(
        &'a self,
        id: &'a str,
        secret: &'a [u8],
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "UPDATE accounts SET totp_secret = $2, totp_last_step = 0 \
                 WHERE id = $1 AND NOT totp_enabled",
                )
                .bind(id)
                .bind(secret),
            ),
        )
    }

    fn use_totp_step<'a>(
        &'a self,
        id: &'a str,
        secret: &'a [u8],
        step: i64,
        enable: bool,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        // A second request waits for the first's row lock, then finds the step used.
        Box::pin(
            self.changed(
                sqlx::query(
                    "UPDATE accounts SET totp_last_step = $3, totp_enabled = totp_enabled OR $4 \
                 WHERE id = $1 AND totp_secret = $2 AND totp_last_step < $3",
                )
                .bind(id)
                .bind(secret)
                .bind(step)
                .bind(enable),
            ),
        )
    }

    fn set_recovery_codes<'a>(
        &'a self,
        id: &'a str,
        hashes: &'a [String],
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            // The account's row lock makes two replacements at once leave one set, not both.
            let mut tx = self.0.begin().await.map_err(store_error)?;
            (sqlx::query("SELECT 1 FROM accounts WHERE id = $1 FOR UPDATE")
                .bind(id)
                .execute(&mut *tx)
                .await)
                .map_err(store_error)?;
            (sqlx::query("DELETE FROM recovery_codes WHERE account_id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await)
                .map_err(store_error)?;
            (sqlx::query(
                "INSERT INTO recovery_codes (account_id, hash) SELECT $1, unnest($2::text[])",
            )
            .bind(id)
            .bind(hashes)
            .execute(&mut *tx)
            .await)
                .map_err(store_error)?;
            tx.commit().await.map_err(store_error)
        })
    }

    fn reset_totp<'a>(
        &'a self,
        id: &'a str,
        hash: &'a str,
        keep: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        // A second request with the code waits for the first's delete, then finds it gone.
        Box::pin(
            self.changed(
                sqlx::query(
                    "WITH used AS (DELETE FROM recovery_codes WHERE account_id = $1 AND hash = $2 \
                     RETURNING account_id), \
                 rest AS (DELETE FROM recovery_codes WHERE account_id IN (SELECT account_id FROM used) \
                     AND hash <> $2), \
                 ended AS (DELETE FROM tokens WHERE account_id IN (SELECT account_id FROM used) \
                     AND id <> $3) \
                 UPDATE accounts SET totp_secret = NULL, totp_enabled = FALSE, totp_last_step = 0 \
                 WHERE id IN (SELECT account_id FROM used)",
                )
                .bind(id)
                .bind(hash)
                .bind(keep),
            ),
        )
    }

    fn put_secret<'a>(&'a self, secret: &'a Secret) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            sqlx::query(
                "INSERT INTO secrets (kind, hash, subject, expires_at) VALUES ($1, $2, $3, $4)",
            )
            .bind(secret.kind.as_str())
            .bind(&secret.hash)
            .bind(&secret.subject)
            .bind(secret.expires_at)
            .execute(&self.0)
            .await
            .map_err(store_error)?;
            Ok(())
        })
    }

    fn take_secret<'a>(
        &'a self,
        kind: SecretKind,
        hash: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<Secret>>> {
        Box::pin(async move {
            let row = sqlx::query(
                "DELETE FROM secrets WHERE kind = $1 AND hash = $2 RETURNING subject, expires_at",
            )
            .bind(kind.as_str())
            .bind(hash)
            .fetch_optional(&self.0)
            .await
            .map_err(store_error)?;
            row.map(|row| {
                Ok(Secret {
                    kind,
                    hash: hash.to_owned(),
                    subject: row.try_get("subject")?,
                    expires_at: row.try_get("expires_at")?,
                })
            })
            .transpose()
            .map_err(store_error)
        })
    }

    fn insert_token<'a>(&'a self, t: &'a Token) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            sqlx::query(
                "INSERT INTO tokens (id, account_id, hash, scopes, label, created_at, expires_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(&t.id)
            .bind(&t.account_id)
            .bind(&t.hash)
            .bind(&t.scopes)
            .bind(&t.label)
            .bind(t.created_at)
            .bind(t.expires_at)
            .execute(&self.0)
            .await
            .map_err(store_error)?;
            Ok(())
        })
    }

    fn token<'a>(&'a self, hash: &'a str) -> BoxFuture<'a, StoreResult<Option<Token>>> {
        Box::pin(async move {
            let row = sqlx::query("SELECT * FROM tokens WHERE hash = $1")
                .bind(hash)
                .fetch_optional(&self.0)
                .await
                .map_err(store_error)?;
            row.as_ref().map(token).transpose().map_err(store_error)
        })
    }

    fn tokens<'a>(&'a self, account_id: &'a str) -> BoxFuture<'a, StoreResult<Vec<Token>>> {
        Box::pin(async move {
            let rows =
                sqlx::query("SELECT * FROM tokens WHERE account_id = $1 ORDER BY created_at, id")
                    .bind(account_id)
                    .fetch_all(&self.0)
                    .await
                    .map_err(store_error)?;
            rows.iter()
                .map(token)
                .collect::<Result<_, _>>()
                .map_err(store_error)
        })
    }

    fn delete_token<'a>(
        &'a self,
        account_id: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let done = sqlx::query("DELETE FROM tokens WHERE account_id = $1 AND id = $2")
                .bind(account_id)
                .bind(id)
                .execute(&self.0)
                .await
                .map_err(store_error)?;
            Ok(done.rows_affected() > 0)
        })
    }

    fn insert_device<'a>(&'a self, g: &'a DeviceGrant) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            sqlx::query(
                "INSERT INTO device_grants (code_hash, user_code, scopes, expires_at, poll_every, last_poll, account_id, denied) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(&g.code_hash)
            .bind(&g.user_code)
            .bind(&g.scopes)
            .bind(g.expires_at)
            .bind(g.poll_every)
            .bind(g.last_poll)
            .bind(&g.account_id)
            .bind(g.denied)
            .execute(&self.0)
            .await
            .map_err(store_error)?;
            Ok(())
        })
    }

    fn device_by_user_code<'a>(
        &'a self,
        user_code: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<DeviceGrant>>> {
        Box::pin(async move {
            let row = sqlx::query("SELECT * FROM device_grants WHERE user_code = $1")
                .bind(user_code)
                .fetch_optional(&self.0)
                .await
                .map_err(store_error)?;
            row.as_ref().map(device).transpose().map_err(store_error)
        })
    }

    fn device<'a>(&'a self, code_hash: &'a str) -> BoxFuture<'a, StoreResult<Option<DeviceGrant>>> {
        Box::pin(async move {
            let row = sqlx::query("SELECT * FROM device_grants WHERE code_hash = $1")
                .bind(code_hash)
                .fetch_optional(&self.0)
                .await
                .map_err(store_error)?;
            row.as_ref().map(device).transpose().map_err(store_error)
        })
    }

    fn record_poll<'a>(
        &'a self,
        code_hash: &'a str,
        last_poll: i64,
        poll_every: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            self.changed(
                sqlx::query(
                    "UPDATE device_grants SET last_poll = $2, poll_every = $3 WHERE code_hash = $1",
                )
                .bind(code_hash)
                .bind(last_poll)
                .bind(poll_every),
            )
            .await?;
            Ok(())
        })
    }

    fn decide_device<'a>(
        &'a self,
        code_hash: &'a str,
        account_id: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "UPDATE device_grants SET account_id = $2, denied = ($2::text IS NULL) \
                 WHERE code_hash = $1 AND account_id IS NULL AND NOT denied",
                )
                .bind(code_hash)
                .bind(account_id),
            ),
        )
    }

    fn delete_device<'a>(&'a self, code_hash: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let done = sqlx::query("DELETE FROM device_grants WHERE code_hash = $1")
                .bind(code_hash)
                .execute(&self.0)
                .await
                .map_err(store_error)?;
            Ok(done.rows_affected() > 0)
        })
    }

    fn insert_key<'a>(&'a self, k: &'a LinkedKey) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            sqlx::query("INSERT INTO linked_keys (key, account_id, linked_at) VALUES ($1, $2, $3)")
                .bind(&k.key)
                .bind(&k.account_id)
                .bind(k.linked_at)
                .execute(&self.0)
                .await
                .map_err(store_error)?;
            Ok(())
        })
    }

    fn keys<'a>(&'a self, account_id: &'a str) -> BoxFuture<'a, StoreResult<Vec<LinkedKey>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT * FROM linked_keys WHERE account_id = $1 ORDER BY linked_at, key",
            )
            .bind(account_id)
            .fetch_all(&self.0)
            .await
            .map_err(store_error)?;
            rows.iter()
                .map(key)
                .collect::<Result<_, _>>()
                .map_err(store_error)
        })
    }

    fn delete_expired(&self, now: i64) -> BoxFuture<'_, StoreResult<u64>> {
        Box::pin(async move {
            let row = sqlx::query(
                "WITH s AS (DELETE FROM secrets WHERE expires_at <= $1 RETURNING 1), \
                 d AS (DELETE FROM device_grants WHERE expires_at <= $1 RETURNING 1), \
                 t AS (DELETE FROM tokens WHERE expires_at <= $1 RETURNING 1) \
                 SELECT (SELECT count(*) FROM s) + (SELECT count(*) FROM d) + (SELECT count(*) FROM t) AS n",
            )
            .bind(now)
            .fetch_one(&self.0)
            .await
            .map_err(store_error)?;
            let n: i64 = row.try_get("n").map_err(store_error)?;
            Ok(n.unsigned_abs())
        })
    }
}

// Listings (ADR 0032 §11): the `ListingStore` half of the store.

/// A text column read back as `T`, or a decode error naming what it held.
fn parsed<T>(row: &PgRow, column: &str, parse: fn(&str) -> Option<T>) -> Result<T, sqlx::Error> {
    let text: String = row.try_get(column)?;
    parse(&text).ok_or_else(|| sqlx::Error::Decode(format!("{column} is {text:?}").into()))
}

fn listing(row: &PgRow) -> Result<Listing, sqlx::Error> {
    Ok(Listing {
        id: row.try_get("id")?,
        account_id: row.try_get("account_id")?,
        kind: parsed(row, "kind", Kind::parse)?,
        name: row.try_get("name")?,
        summary: row.try_get("summary")?,
        description: row.try_get("description")?,
        categories: row.try_get("categories")?,
        homepage: row.try_get("homepage")?,
        source: row.try_get("source")?,
        support: row.try_get("support")?,
        icon: row.try_get("icon")?,
        screenshots: row.try_get("screenshots")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn listing_version(row: &PgRow) -> Result<ListingVersion, sqlx::Error> {
    Ok(ListingVersion {
        listing_id: row.try_get("listing_id")?,
        version: row.try_get("version")?,
        state: parsed(row, "state", State::parse)?,
        sha256: row.try_get("sha256")?,
        size: row.try_get("size")?,
        blob: row.try_get("blob")?,
        developer: row.try_get("developer")?,
        manifest: row.try_get("manifest")?,
        account_id: row.try_get("account_id")?,
        created_at: row.try_get("created_at")?,
        report: row.try_get("report")?,
        reason: row.try_get("reason")?,
    })
}

fn app_build(row: &PgRow) -> Result<AppBuild, sqlx::Error> {
    Ok(AppBuild {
        listing_id: row.try_get("listing_id")?,
        version: row.try_get("version")?,
        os: row.try_get("os")?,
        file: row.try_get("file")?,
        state: parsed(row, "state", State::parse)?,
        sha256: row.try_get("sha256")?,
        size: row.try_get("size")?,
        blob: row.try_get("blob")?,
        created_at: row.try_get("created_at")?,
        report: row.try_get("report")?,
        reason: row.try_get("reason")?,
    })
}

fn version_block(row: &PgRow) -> Result<VersionBlock, sqlx::Error> {
    Ok(VersionBlock {
        id: row.try_get("id")?,
        block: Block {
            plugin: row.try_get("listing_id")?,
            versions: row.try_get("versions")?,
            reason: row.try_get("reason")?,
            at: u64::try_from(row.try_get::<i64, _>("blocked_at")?).unwrap_or_default(),
            signature: row.try_get("signature")?,
        },
        actor: row.try_get("actor")?,
        at: row.try_get("blocked_at")?,
    })
}

fn block_event(row: &PgRow) -> Result<BlockEvent, sqlx::Error> {
    Ok(BlockEvent {
        block: row.try_get("block_id")?,
        action: parsed(row, "action", BlockAction::parse)?,
        actor: row.try_get("actor")?,
        reason: row.try_get("reason")?,
        at: row.try_get("at")?,
        unblock: row.try_get("unblock")?,
    })
}

fn generation(row: &PgRow) -> Result<i64, sqlx::Error> {
    row.try_get("generation")
}

fn id(row: &PgRow) -> Result<i64, sqlx::Error> {
    row.try_get("id")
}

fn feed_text(row: &PgRow) -> Result<String, sqlx::Error> {
    row.try_get("feed")
}

fn moved(row: &PgRow) -> Result<Move, sqlx::Error> {
    Ok(Move {
        listing_id: row.try_get("listing_id")?,
        version: row.try_get("version")?,
        os: row.try_get("os")?,
        from: parsed(row, "from_state", State::parse)?,
        to: parsed(row, "to_state", State::parse)?,
        actor: row.try_get("actor")?,
        reason: row.try_get("reason")?,
        at: row.try_get("moved_at")?,
    })
}

impl PgStore {
    async fn execute(
        &self,
        query: sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
    ) -> StoreResult<()> {
        query.execute(&self.0).await.map_err(store_error)?;
        Ok(())
    }

    async fn rows<T>(
        &self,
        query: sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
        map: fn(&PgRow) -> Result<T, sqlx::Error>,
    ) -> StoreResult<Vec<T>> {
        let rows = query.fetch_all(&self.0).await.map_err(store_error)?;
        rows.iter()
            .map(map)
            .collect::<Result<_, _>>()
            .map_err(store_error)
    }

    /// The first row, if any.
    async fn row<T>(
        &self,
        query: sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
        map: fn(&PgRow) -> Result<T, sqlx::Error>,
    ) -> StoreResult<Option<T>> {
        Ok(self.rows(query, map).await?.into_iter().next())
    }
}

impl ListingStore for PgStore {
    fn insert_listing<'a>(&'a self, l: &'a Listing) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.execute(
            sqlx::query(
                "INSERT INTO listings (id, account_id, kind, name, summary, description, categories, homepage, \
                 source, support, icon, screenshots, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
            )
            .bind(&l.id)
            .bind(&l.account_id)
            .bind(l.kind.as_str())
            .bind(&l.name)
            .bind(&l.summary)
            .bind(&l.description)
            .bind(&l.categories)
            .bind(&l.homepage)
            .bind(&l.source)
            .bind(&l.support)
            .bind(&l.icon)
            .bind(&l.screenshots)
            .bind(l.created_at)
            .bind(l.updated_at),
        ))
    }

    fn update_listing<'a>(&'a self, l: &'a Listing) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.execute(
            sqlx::query(
                "UPDATE listings SET account_id = $2, kind = $3, name = $4, summary = $5, description = $6, \
                 categories = $7, homepage = $8, source = $9, support = $10, icon = $11, screenshots = $12, \
                 created_at = $13, updated_at = $14 WHERE id = $1",
            )
            .bind(&l.id)
            .bind(&l.account_id)
            .bind(l.kind.as_str())
            .bind(&l.name)
            .bind(&l.summary)
            .bind(&l.description)
            .bind(&l.categories)
            .bind(&l.homepage)
            .bind(&l.source)
            .bind(&l.support)
            .bind(&l.icon)
            .bind(&l.screenshots)
            .bind(l.created_at)
            .bind(l.updated_at),
        ))
    }

    fn listing<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Listing>>> {
        Box::pin(self.row(
            sqlx::query("SELECT * FROM listings WHERE id = $1").bind(id),
            listing,
        ))
    }

    fn listings<'a>(&'a self, q: &'a ListingQuery) -> BoxFuture<'a, StoreResult<Vec<Listing>>> {
        let kinds: Vec<&str> = q.kinds.iter().map(|k| k.as_str()).collect();
        Box::pin(async move {
            self.rows(
                sqlx::query(
                    "SELECT * FROM listings l WHERE kind = ANY($1) AND ($2::TEXT IS NULL OR $2 = ANY(categories)) \
                     AND EXISTS (SELECT 1 FROM listing_versions v WHERE v.listing_id = l.id AND v.state = $3) \
                     AND NOT EXISTS (SELECT 1 FROM moderation_log m WHERE m.listing_id = l.id AND m.action = 'delist') \
                     ORDER BY name COLLATE \"C\", id OFFSET $4 LIMIT $5",
                )
                .bind(kinds)
                .bind(&q.category)
                .bind(State::Published.as_str())
                .bind(q.offset)
                .bind(q.limit),
                listing,
            )
            .await
        })
    }

    fn listings_of<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<Vec<Listing>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT * FROM listings WHERE account_id = $1 ORDER BY name COLLATE \"C\", id",
                )
                .bind(account),
                listing,
            ),
        )
    }

    fn verified_domain_owners<'a>(
        &'a self,
        domain: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT id FROM accounts WHERE domain = $1 AND domain_verified ORDER BY id",
                )
                .bind(domain),
                |row| row.try_get("id"),
            ),
        )
    }

    fn insert_version<'a>(&'a self, v: &'a ListingVersion) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            // The listing's row lock makes two uploads at once check against each other.
            let mut tx = self.0.begin().await.map_err(store_error)?;
            (sqlx::query("SELECT 1 FROM listings WHERE id = $1 FOR UPDATE")
                .bind(&v.listing_id)
                .execute(&mut *tx)
                .await)
                .map_err(store_error)?;
            let earlier: Vec<String> =
                sqlx::query_scalar("SELECT version FROM listing_versions WHERE listing_id = $1")
                    .bind(&v.listing_id)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(store_error)?;
            if !newer(earlier.iter().map(String::as_str), &v.version) {
                return Err(StoreError::Conflict);
            }
            (sqlx::query(
                "INSERT INTO listing_versions (listing_id, version, state, sha256, size, blob, developer, \
                 manifest, account_id, created_at, report, reason) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
            )
            .bind(&v.listing_id)
            .bind(&v.version)
            .bind(v.state.as_str())
            .bind(&v.sha256)
            .bind(v.size)
            .bind(&v.blob)
            .bind(&v.developer)
            .bind(&v.manifest)
            .bind(&v.account_id)
            .bind(v.created_at)
            .bind(&v.report)
            .bind(&v.reason)
            .execute(&mut *tx)
            .await)
                .map_err(store_error)?;
            tx.commit().await.map_err(store_error)
        })
    }

    fn version<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<ListingVersion>>> {
        Box::pin(
            self.row(
                sqlx::query(
                    "SELECT * FROM listing_versions WHERE listing_id = $1 AND version = $2",
                )
                .bind(listing)
                .bind(version),
                listing_version,
            ),
        )
    }

    fn versions<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<ListingVersion>>> {
        Box::pin(self.rows(
            sqlx::query(
                "SELECT * FROM listing_versions WHERE listing_id = $1 ORDER BY created_at, version COLLATE \"C\"",
            )
            .bind(listing),
            listing_version,
        ))
    }

    fn insert_build<'a>(&'a self, b: &'a AppBuild) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            // One statement: of two uploads at once, one inserts and the other finds it.
            let inserted = self
                .changed(
                    sqlx::query(
                        "INSERT INTO app_builds (listing_id, version, os, file, state, sha256, size, blob, \
                         created_at, report, reason) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
                         ON CONFLICT (listing_id, version, os) DO UPDATE SET file = EXCLUDED.file, \
                         state = EXCLUDED.state, sha256 = EXCLUDED.sha256, size = EXCLUDED.size, \
                         blob = EXCLUDED.blob, created_at = EXCLUDED.created_at, \
                         report = EXCLUDED.report, reason = EXCLUDED.reason, check_claim = 0 \
                         WHERE app_builds.state = 'rejected'",
                    )
                    .bind(&b.listing_id)
                    .bind(&b.version)
                    .bind(&b.os)
                    .bind(&b.file)
                    .bind(b.state.as_str())
                    .bind(&b.sha256)
                    .bind(b.size)
                    .bind(&b.blob)
                    .bind(b.created_at)
                    .bind(&b.report)
                    .bind(&b.reason),
                )
                .await?;
            inserted.then_some(()).ok_or(StoreError::Conflict)
        })
    }

    fn builds<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<AppBuild>>> {
        Box::pin(self.rows(
            sqlx::query(
                "SELECT * FROM app_builds WHERE listing_id = $1 ORDER BY version COLLATE \"C\", os COLLATE \"C\"",
            )
            .bind(listing),
            app_build,
        ))
    }

    fn versions_in(&self, state: State) -> BoxFuture<'_, StoreResult<Vec<ListingVersion>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT * FROM listing_versions WHERE state = $1 \
                 ORDER BY created_at, listing_id COLLATE \"C\", version COLLATE \"C\"",
                )
                .bind(state.as_str()),
                listing_version,
            ),
        )
    }

    fn builds_in(&self, state: State) -> BoxFuture<'_, StoreResult<Vec<AppBuild>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT * FROM app_builds WHERE state = $1 ORDER BY created_at, \
                 listing_id COLLATE \"C\", version COLLATE \"C\", os COLLATE \"C\"",
                )
                .bind(state.as_str()),
                app_build,
            ),
        )
    }

    fn transition<'a>(
        &'a self,
        m: &'a Move,
        report: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        // One statement: the row changes and the log row is appended together, or neither.
        let sql = if m.os.is_some() {
            "WITH moved AS (UPDATE app_builds SET state = $5, reason = $7, report = COALESCE($9, report) \
             WHERE listing_id = $1 AND version = $2 AND os = $3 AND state = $4 RETURNING 1) \
             INSERT INTO review_log (listing_id, version, os, from_state, to_state, actor, reason, moved_at) \
             SELECT $1, $2, $3, $4, $5, $6, $7, $8 FROM moved"
        } else {
            "WITH moved AS (UPDATE listing_versions SET state = $5, reason = $7, report = COALESCE($9, report) \
             WHERE listing_id = $1 AND version = $2 AND $3::TEXT IS NULL AND state = $4 RETURNING 1) \
             INSERT INTO review_log (listing_id, version, os, from_state, to_state, actor, reason, moved_at) \
             SELECT $1, $2, $3, $4, $5, $6, $7, $8 FROM moved"
        };
        Box::pin(
            self.changed(
                sqlx::query(sql)
                    .bind(&m.listing_id)
                    .bind(&m.version)
                    .bind(&m.os)
                    .bind(m.from.as_str())
                    .bind(m.to.as_str())
                    .bind(&m.actor)
                    .bind(&m.reason)
                    .bind(m.at)
                    .bind(report),
            ),
        )
    }

    fn log<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<Move>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT * FROM review_log WHERE listing_id = $1 AND version = $2 ORDER BY id",
                )
                .bind(listing)
                .bind(version),
                moved,
            ),
        )
    }

    fn publish<'a>(&'a self, m: &'a Move, file: &'a Published) -> BoxFuture<'a, StoreResult<bool>> {
        // One statement, as `transition`: the file and state change and the log row is appended.
        let sql = if m.os.is_some() {
            "WITH moved AS (UPDATE app_builds SET state = $5, sha256 = $9, size = $10, blob = $11 \
             WHERE listing_id = $1 AND version = $2 AND os = $3 AND state = $4 RETURNING 1) \
             INSERT INTO review_log (listing_id, version, os, from_state, to_state, actor, reason, moved_at) \
             SELECT $1, $2, $3, $4, $5, $6, $7, $8 FROM moved"
        } else {
            "WITH moved AS (UPDATE listing_versions SET state = $5, sha256 = $9, size = $10, blob = $11 \
             WHERE listing_id = $1 AND version = $2 AND $3::TEXT IS NULL AND state = $4 RETURNING 1) \
             INSERT INTO review_log (listing_id, version, os, from_state, to_state, actor, reason, moved_at) \
             SELECT $1, $2, $3, $4, $5, $6, $7, $8 FROM moved"
        };
        Box::pin(
            self.changed(
                sqlx::query(sql)
                    .bind(&m.listing_id)
                    .bind(&m.version)
                    .bind(&m.os)
                    .bind(m.from.as_str())
                    .bind(m.to.as_str())
                    .bind(&m.actor)
                    .bind(&m.reason)
                    .bind(m.at)
                    .bind(&file.sha256)
                    .bind(file.size)
                    .bind(&file.blob),
            ),
        )
    }

    fn insert_block<'a>(&'a self, b: &'a VersionBlock) -> BoxFuture<'a, StoreResult<i64>> {
        Box::pin(async move {
            let made = self
                .row(
                    sqlx::query(
                        "INSERT INTO version_blocks (listing_id, versions, reason, signature, \
                         actor, blocked_at) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                    )
                    .bind(&b.block.plugin)
                    .bind(&b.block.versions)
                    .bind(&b.block.reason)
                    .bind(&b.block.signature)
                    .bind(&b.actor)
                    .bind(b.at),
                    id,
                )
                .await?;
            Ok(made.unwrap_or_default())
        })
    }

    fn blocks(&self) -> BoxFuture<'_, StoreResult<Vec<VersionBlock>>> {
        Box::pin(self.rows(
            sqlx::query("SELECT * FROM version_blocks ORDER BY id"),
            version_block,
        ))
    }

    fn block_event<'a>(&'a self, e: &'a BlockEvent) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "INSERT INTO block_events (block_id, action, actor, reason, at, unblock) \
                     VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (block_id, action) DO NOTHING",
                )
                .bind(e.block)
                .bind(e.action.as_str())
                .bind(&e.actor)
                .bind(&e.reason)
                .bind(e.at)
                .bind(&e.unblock),
            ),
        )
    }

    fn block_events(&self) -> BoxFuture<'_, StoreResult<Vec<BlockEvent>>> {
        Box::pin(self.rows(
            sqlx::query("SELECT * FROM block_events ORDER BY id"),
            block_event,
        ))
    }

    fn remind(&self, block: i64) -> BoxFuture<'_, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "INSERT INTO block_reminders (block_id) VALUES ($1) ON CONFLICT DO NOTHING",
                )
                .bind(block),
            ),
        )
    }

    fn generation(&self) -> BoxFuture<'_, StoreResult<i64>> {
        Box::pin(async move {
            let found = self
                .row(
                    sqlx::query("SELECT generation FROM distribution"),
                    generation,
                )
                .await?;
            Ok(found.unwrap_or_default())
        })
    }

    fn set_feed<'a>(
        &'a self,
        listing: &'a str,
        text: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(
            self.execute(
                sqlx::query(
                    "INSERT INTO listing_feeds (listing_id, feed, updated_at) VALUES ($1, $2, $3) \
                     ON CONFLICT (listing_id) DO UPDATE SET feed = $2, updated_at = $3",
                )
                .bind(listing)
                .bind(text)
                .bind(at),
            ),
        )
    }

    fn feed<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Option<String>>> {
        Box::pin(self.row(
            sqlx::query("SELECT feed FROM listing_feeds WHERE listing_id = $1").bind(listing),
            feed_text,
        ))
    }

    fn claim_check<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
        os: Option<&'a str>,
        now: i64,
        until: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        // One conditional update: of two instances, the first to claim it wins.
        let sql = if os.is_some() {
            "UPDATE app_builds SET check_claim = $5 \
             WHERE listing_id = $1 AND version = $2 AND os = $3 AND state = 'pending' \
             AND check_claim <= $4"
        } else {
            "UPDATE listing_versions SET check_claim = $5 \
             WHERE listing_id = $1 AND version = $2 AND $3::TEXT IS NULL AND state = 'pending' \
             AND check_claim <= $4"
        };
        Box::pin(
            self.changed(
                sqlx::query(sql)
                    .bind(listing)
                    .bind(version)
                    .bind(os)
                    .bind(now)
                    .bind(until),
            ),
        )
    }
}
