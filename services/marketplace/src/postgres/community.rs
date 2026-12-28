//! The `CommunityStore` half of [`PgStore`]: ratings, reports and the moderation log (NOT-484).
//! Only SQL and row mapping; the rules are in [`crate::community`].

use sqlx::Row;
use sqlx::postgres::PgRow;

use super::{PgStore, parsed, store_error};
use crate::community::{Action, Category, CommunityStore, Moderation, Rating, Report, ReportState};
use crate::ports::BoxFuture;
use crate::store::StoreResult;

fn rating(row: &PgRow) -> Result<Rating, sqlx::Error> {
    Ok(Rating {
        id: row.try_get("id")?,
        listing_id: row.try_get("listing_id")?,
        account_id: row.try_get("account_id")?,
        stars: row.try_get("stars")?,
        text: row.try_get("text")?,
        reply: row.try_get("reply")?,
        replied_at: row.try_get("replied_at")?,
        hidden_at: row.try_get("hidden_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn report(row: &PgRow) -> Result<Report, sqlx::Error> {
    Ok(Report {
        id: row.try_get("id")?,
        account_id: row.try_get("account_id")?,
        listing_id: row.try_get("listing_id")?,
        version: row.try_get("version")?,
        review_id: row.try_get("review_id")?,
        category: parsed(row, "category", Category::parse)?,
        text: row.try_get("text")?,
        state: parsed(row, "state", ReportState::parse)?,
        created_at: row.try_get("created_at")?,
        decided_at: row.try_get("decided_at")?,
    })
}

fn moderation(row: &PgRow) -> Result<Moderation, sqlx::Error> {
    Ok(Moderation {
        action: parsed(row, "action", Action::parse)?,
        listing_id: row.try_get("listing_id")?,
        version: row.try_get("version")?,
        review_id: row.try_get("review_id")?,
        report_id: row.try_get("report_id")?,
        actor: row.try_get("actor")?,
        reason: row.try_get("reason")?,
        at: row.try_get("at")?,
    })
}

/// A delisting or a block, once per listing or version (a unique index).
const LOG_ONCE: &str = "INSERT INTO moderation_log (action, listing_id, version, review_id, report_id, actor, \
     reason, at) SELECT $1, $2, $3, $4, $5, $6, $7, $8 ON CONFLICT DO NOTHING";
/// Hiding a review that isn't hidden yet, and its log row, in one statement.
const LOG_HIDE: &str = "WITH done AS (UPDATE ratings SET hidden_at = $8 \
     WHERE id = $4 AND listing_id = $2 AND hidden_at IS NULL RETURNING 1) \
     INSERT INTO moderation_log (action, listing_id, version, review_id, report_id, actor, reason, at) \
     SELECT $1, $2, $3, $4, $5, $6, $7, $8 FROM done";
/// Deciding an open report, and its log row, in one statement.
const LOG_DECIDE: &str = "WITH done AS (UPDATE reports SET decided_at = $8, \
     state = CASE $1 WHEN 'resolve' THEN 'resolved' ELSE 'dismissed' END \
     WHERE id = $5 AND state = 'open' RETURNING 1) \
     INSERT INTO moderation_log (action, listing_id, version, review_id, report_id, actor, reason, at) \
     SELECT $1, $2, $3, $4, $5, $6, $7, $8 FROM done";

impl CommunityStore for PgStore {
    fn put_rating<'a>(&'a self, r: &'a Rating) -> BoxFuture<'a, StoreResult<Rating>> {
        Box::pin(async move {
            let stored = self
                .row(
                    sqlx::query(
                        "INSERT INTO ratings (id, listing_id, account_id, stars, text, created_at, updated_at) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (listing_id, account_id) DO UPDATE \
                         SET stars = EXCLUDED.stars, text = EXCLUDED.text, updated_at = EXCLUDED.updated_at \
                         RETURNING *",
                    )
                    .bind(&r.id)
                    .bind(&r.listing_id)
                    .bind(&r.account_id)
                    .bind(r.stars)
                    .bind(&r.text)
                    .bind(r.created_at)
                    .bind(r.updated_at),
                    rating,
                )
                .await?;
            // RETURNING always gives the row.
            Ok(stored.unwrap_or_else(|| r.clone()))
        })
    }

    fn rating<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Rating>>> {
        Box::pin(self.row(
            sqlx::query("SELECT * FROM ratings WHERE id = $1").bind(id),
            rating,
        ))
    }

    fn ratings<'a>(
        &'a self,
        listing: &'a str,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'a, StoreResult<Vec<Rating>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT * FROM ratings WHERE listing_id = $1 AND hidden_at IS NULL \
                 ORDER BY created_at DESC, id COLLATE \"C\" OFFSET $2 LIMIT $3",
                )
                .bind(listing)
                .bind(offset)
                .bind(limit),
                rating,
            ),
        )
    }

    fn rating_totals<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<(i64, i64)>> {
        Box::pin(async move {
            let totals = self
                .row(
                    sqlx::query(
                        "SELECT count(*) AS n, COALESCE(sum(stars), 0)::BIGINT AS s FROM ratings \
                         WHERE listing_id = $1 AND hidden_at IS NULL",
                    )
                    .bind(listing),
                    |row| Ok((row.try_get("n")?, row.try_get("s")?)),
                )
                .await?;
            // An aggregate always gives one row.
            Ok(totals.unwrap_or_default())
        })
    }

    fn delete_rating<'a>(
        &'a self,
        id: &'a str,
        account: &'a str,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(
            self.execute(
                sqlx::query("DELETE FROM ratings WHERE id = $1 AND account_id = $2")
                    .bind(id)
                    .bind(account),
            ),
        )
    }

    fn reply<'a>(
        &'a self,
        id: &'a str,
        text: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "UPDATE ratings SET reply = $2, replied_at = $3 WHERE id = $1 AND reply IS NULL",
                )
                .bind(id)
                .bind(text)
                .bind(at),
            ),
        )
    }

    fn insert_report<'a>(&'a self, r: &'a Report) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.execute(
            sqlx::query(
                "INSERT INTO reports (id, account_id, listing_id, version, review_id, category, text, state, \
                 created_at, decided_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            )
            .bind(&r.id)
            .bind(&r.account_id)
            .bind(&r.listing_id)
            .bind(&r.version)
            .bind(&r.review_id)
            .bind(r.category.as_str())
            .bind(&r.text)
            .bind(r.state.as_str())
            .bind(r.created_at)
            .bind(r.decided_at),
        ))
    }

    fn report<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Report>>> {
        Box::pin(self.row(
            sqlx::query("SELECT * FROM reports WHERE id = $1").bind(id),
            report,
        ))
    }

    fn open_reports(&self) -> BoxFuture<'_, StoreResult<Vec<Report>>> {
        Box::pin(self.rows(
            sqlx::query(
                "SELECT * FROM reports WHERE state = 'open' ORDER BY created_at, id COLLATE \"C\"",
            ),
            report,
        ))
    }

    fn moderate<'a>(&'a self, m: &'a Moderation) -> BoxFuture<'a, StoreResult<bool>> {
        let sql = match m.action {
            Action::Delist | Action::Block => LOG_ONCE,
            Action::Hide => LOG_HIDE,
            Action::Resolve | Action::Dismiss => LOG_DECIDE,
        };
        Box::pin(
            self.changed(
                sqlx::query(sql)
                    .bind(m.action.as_str())
                    .bind(&m.listing_id)
                    .bind(&m.version)
                    .bind(&m.review_id)
                    .bind(&m.report_id)
                    .bind(&m.actor)
                    .bind(&m.reason)
                    .bind(m.at),
            ),
        )
    }

    fn takedowns<'a>(
        &'a self,
        listing: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<Vec<Moderation>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT * FROM moderation_log WHERE action IN ('delist', 'hide', 'block') \
                 AND ($1::TEXT IS NULL OR listing_id = $1) ORDER BY id",
                )
                .bind(listing),
                moderation,
            ),
        )
    }

    fn delete_closed(&self, before: i64) -> BoxFuture<'_, StoreResult<u64>> {
        Box::pin(async move {
            let row = sqlx::query(
                "WITH r AS (DELETE FROM reports WHERE state <> 'open' AND decided_at <= $1 RETURNING 1), \
                 h AS (DELETE FROM ratings WHERE hidden_at <= $1 RETURNING 1) \
                 SELECT (SELECT count(*) FROM r) + (SELECT count(*) FROM h) AS n",
            )
            .bind(before)
            .fetch_one(&self.0)
            .await
            .map_err(store_error)?;
            let n: i64 = row.try_get("n").map_err(store_error)?;
            Ok(n.unsigned_abs())
        })
    }
}
