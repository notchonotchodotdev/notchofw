//! The real `Store`: Postgres through sqlx, with the migrations in `migrations/`. Only SQL and
//! row mapping; the rules are in [`crate::accounts`].

use sqlx::postgres::{PgPool, PgRow};
use sqlx::{Row, migrate::Migrator};

use crate::listings::{AppBuild, Kind, Listing, ListingQuery, ListingStore, ListingVersion, State};
use crate::ports::BoxFuture;
use crate::store::{
    Account, DeviceGrant, LinkedKey, Secret, SecretKind, Store, StoreError, StoreResult, Token,
};

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

pub struct PgStore(PgPool);

impl PgStore {
    /// Connects to `url` and brings the schema up to date.
    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        let pool = PgPool::connect(url).await?;
        MIGRATOR.run(&pool).await?;
        Ok(Self(pool))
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
         domain_verified, totp_secret, totp_enabled, totp_last_step, created_at"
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
                ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)"
            ),
            account,
        ))
    }

    fn update_account<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.write_account(
            "UPDATE accounts SET email = $2, display_name = $3, website = $4, github_id = $5, github_login = $6, \
             domain = $7, domain_token = $8, domain_verified = $9, totp_secret = $10, totp_enabled = $11, \
             totp_last_step = $12, created_at = $13 WHERE id = $1",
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

    fn update_device<'a>(&'a self, g: &'a DeviceGrant) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE device_grants SET user_code = $2, scopes = $3, expires_at = $4, poll_every = $5, last_poll = $6, \
                 account_id = $7, denied = $8 WHERE code_hash = $1",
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
        Box::pin(self.execute(
            sqlx::query(
                "INSERT INTO listing_versions (listing_id, version, state, sha256, size, blob, developer, \
                 manifest, account_id, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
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
            .bind(v.created_at),
        ))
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
        Box::pin(self.execute(
            sqlx::query(
                "INSERT INTO app_builds (listing_id, version, os, file, state, sha256, size, blob, created_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(&b.listing_id)
            .bind(&b.version)
            .bind(&b.os)
            .bind(&b.file)
            .bind(b.state.as_str())
            .bind(&b.sha256)
            .bind(b.size)
            .bind(&b.blob)
            .bind(b.created_at),
        ))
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
}
