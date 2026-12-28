//! The `PaymentStore` half of [`PgStore`]: prices, orders, licenses, activations, the vendor's
//! events and refresh nonces (NOT-487). Only SQL and row mapping; the rules are in
//! [`crate::payments`].

use notcho_core::license::LicenseRevocation;
use sqlx::Row;
use sqlx::postgres::PgRow;

use super::{PgStore, parsed, store_error};
use crate::payments::{
    Cutover, Device, Entitlement, Entry, LedgerEntry, Model, Order, PaymentStore, Period, Price,
    Pricing, kind_str, parse_kind,
};
use crate::ports::BoxFuture;
use crate::store::StoreResult;

/// A price's columns: `model`, `cents`, `versions`, `period` and, when `trial`, `trial_days`.
fn price(row: &PgRow, trial: bool) -> Result<Price, sqlx::Error> {
    let period: Option<String> = row.try_get("period")?;
    Ok(Price {
        model: parsed(row, "model", Model::parse)?,
        cents: row.try_get("cents")?,
        versions: row.try_get("versions")?,
        period: period.as_deref().and_then(Period::parse),
        trial_days: if trial {
            row.try_get("trial_days")?
        } else {
            None
        },
    })
}

fn pricing(row: &PgRow) -> Result<Pricing, sqlx::Error> {
    let at: Option<i64> = row.try_get("cutover_at")?;
    let version: Option<String> = row.try_get("cutover_version")?;
    Ok(Pricing {
        listing_id: row.try_get("listing_id")?,
        price: price(row, true)?,
        cutover: at.map(|at| Cutover { at, version }),
        updated_at: row.try_get("updated_at")?,
    })
}

fn order(row: &PgRow) -> Result<Order, sqlx::Error> {
    Ok(Order {
        id: row.try_get("id")?,
        account_id: row.try_get("account_id")?,
        listing_id: row.try_get("listing_id")?,
        price: price(row, false)?,
        device: row.try_get("device")?,
        created_at: row.try_get("created_at")?,
    })
}

fn license(row: &PgRow) -> Result<Entitlement, sqlx::Error> {
    Ok(Entitlement {
        id: row.try_get("id")?,
        account_id: row.try_get("account_id")?,
        listing_id: row.try_get("listing_id")?,
        order_id: row.try_get("order_id")?,
        kind: parsed(row, "kind", parse_kind)?,
        versions: row.try_get("versions")?,
        period_end: row.try_get("period_end")?,
        revoked_at: row.try_get("revoked_at")?,
        revoke_reason: row.try_get("revoke_reason")?,
        revoke_signature: row.try_get("revoke_signature")?,
        created_at: row.try_get("created_at")?,
    })
}

fn entry(row: &PgRow) -> Result<LedgerEntry, sqlx::Error> {
    Ok(LedgerEntry {
        id: row.try_get("id")?,
        listing_id: row.try_get("listing_id")?,
        order_id: row.try_get("order_id")?,
        kind: parsed(row, "kind", Entry::parse)?,
        net: row.try_get("net")?,
        fee: row.try_get("fee")?,
        at: row.try_get("at")?,
    })
}

fn device(row: &PgRow) -> Result<Device, sqlx::Error> {
    Ok(Device {
        key: row.try_get("device")?,
        activated_at: row.try_get("activated_at")?,
        refreshed_at: row.try_get("refreshed_at")?,
    })
}

/// Activates a device unless the license has the limit of others; a row changes when the device is
/// (or already was) activated. Run after locking the license's row (`LOCK_LICENSE`), so the count
/// sees every activation committed before it (READ COMMITTED snapshots each statement).
const ACTIVATE: &str = "INSERT INTO activations (license_id, device, activated_at) SELECT $1, $2, $3 \
     WHERE EXISTS (SELECT 1 FROM activations WHERE license_id = $1 AND device = $2) \
     OR (SELECT count(*) FROM activations WHERE license_id = $1) < $4 \
     ON CONFLICT (license_id, device) DO UPDATE SET activated_at = activations.activated_at";

/// Holds the license's row until the transaction ends: activations of a license take turns.
const LOCK_LICENSE: &str = "SELECT 1 FROM licenses WHERE id = $1 FOR UPDATE";

impl PaymentStore for PgStore {
    fn price<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Option<Pricing>>> {
        Box::pin(self.row(
            sqlx::query("SELECT * FROM listing_prices WHERE listing_id = $1").bind(listing),
            pricing,
        ))
    }

    fn set_price<'a>(
        &'a self,
        p: &'a Pricing,
        from: Option<Model>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let cutover = p.cutover.as_ref();
        Box::pin(
            self.changed(
                sqlx::query(
                    "INSERT INTO listing_prices (listing_id, model, cents, versions, period, trial_days, \
                 cutover_at, cutover_version, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) ON CONFLICT (listing_id) DO UPDATE SET model = EXCLUDED.model, cents = EXCLUDED.cents, \
                 versions = EXCLUDED.versions, period = EXCLUDED.period, trial_days = EXCLUDED.trial_days, \
                 cutover_at = EXCLUDED.cutover_at, cutover_version = EXCLUDED.cutover_version, \
                 updated_at = EXCLUDED.updated_at WHERE listing_prices.model = $10",
                )
                .bind(&p.listing_id)
                .bind(p.price.model.as_str())
                .bind(p.price.cents)
                .bind(&p.price.versions)
                .bind(p.price.period.map(Period::as_str))
                .bind(p.price.trial_days)
                .bind(cutover.map(|c| c.at))
                .bind(cutover.and_then(|c| c.version.as_deref()))
                .bind(p.updated_at)
                .bind(from.map(Model::as_str)),
            ),
        )
    }

    fn insert_order<'a>(&'a self, o: &'a Order) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.execute(
            sqlx::query(
                "INSERT INTO orders (id, account_id, listing_id, model, cents, versions, period, created_at, device) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(&o.id)
            .bind(&o.account_id)
            .bind(&o.listing_id)
            .bind(o.price.model.as_str())
            .bind(o.price.cents)
            .bind(&o.price.versions)
            .bind(o.price.period.map(Period::as_str))
            .bind(o.created_at)
            .bind(&o.device),
        ))
    }

    fn order<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Order>>> {
        Box::pin(self.row(
            sqlx::query("SELECT * FROM orders WHERE id = $1").bind(id),
            order,
        ))
    }

    fn unpaid_orders<'a>(
        &'a self,
        account: &'a str,
        listing: &'a str,
        since: i64,
    ) -> BoxFuture<'a, StoreResult<Vec<Order>>> {
        Box::pin(self.rows(
            sqlx::query(
                "SELECT * FROM orders o WHERE account_id = $1 AND listing_id = $2 AND created_at >= $3 \
                 AND NOT EXISTS (SELECT 1 FROM licenses l WHERE l.order_id = o.id) \
                 ORDER BY created_at DESC, id COLLATE \"C\" DESC",
            )
            .bind(account)
            .bind(listing)
            .bind(since),
            order,
        ))
    }

    fn insert_license<'a>(&'a self, l: &'a Entitlement) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(self.changed(
            sqlx::query(
                "INSERT INTO licenses (id, account_id, listing_id, order_id, kind, versions, period_end, \
                 revoked_at, revoke_reason, revoke_signature, created_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(&l.id)
            .bind(&l.account_id)
            .bind(&l.listing_id)
            .bind(&l.order_id)
            .bind(kind_str(l.kind))
            .bind(&l.versions)
            .bind(l.period_end)
            .bind(l.revoked_at)
            .bind(&l.revoke_reason)
            .bind(&l.revoke_signature)
            .bind(l.created_at),
        ))
    }

    fn license<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Entitlement>>> {
        Box::pin(self.row(
            sqlx::query("SELECT * FROM licenses WHERE id = $1").bind(id),
            license,
        ))
    }

    fn licenses_of<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        Box::pin(self.rows(
            sqlx::query(
                "SELECT * FROM licenses WHERE account_id = $1 ORDER BY created_at, id COLLATE \"C\"",
            )
            .bind(account),
            license,
        ))
    }

    fn renew<'a>(&'a self, order: &'a str, period_end: i64) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "UPDATE licenses SET period_end = GREATEST(period_end, $2) \
                     WHERE order_id = $1 AND kind = 'subscription'",
                )
                .bind(order)
                .bind(period_end),
            ),
        )
    }

    fn revoke<'a>(&'a self, r: &'a LicenseRevocation, at: i64) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(self.changed(
            sqlx::query(
                "UPDATE licenses SET revoked_at = $3, revoke_reason = $2, revoke_signature = $4 \
                 WHERE id = $1 AND revoked_at IS NULL",
            )
            .bind(&r.license)
            .bind(&r.reason)
            .bind(at)
            .bind(&r.signature),
        ))
    }

    fn revoked(&self) -> BoxFuture<'_, StoreResult<Vec<Entitlement>>> {
        Box::pin(self.rows(
            sqlx::query(
                "SELECT * FROM licenses WHERE revoked_at IS NOT NULL \
                 ORDER BY revoked_at, id COLLATE \"C\"",
            ),
            license,
        ))
    }

    fn dispute<'a>(&'a self, order: &'a str, open: bool) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                // A closed dispute stays closed.
                sqlx::query(
                    "UPDATE orders SET disputed = $2 AND NOT dispute_closed, \
                     dispute_closed = dispute_closed OR NOT $2 WHERE id = $1",
                )
                .bind(order)
                .bind(open),
            ),
        )
    }

    fn disputed<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let found = self
                .row(
                    sqlx::query(
                        "SELECT 1 AS one FROM orders WHERE account_id = $1 AND disputed LIMIT 1",
                    )
                    .bind(account),
                    |row| row.try_get::<i32, _>("one"),
                )
                .await?;
            Ok(found.is_some())
        })
    }

    fn activate<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
        at: i64,
        limit: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let mut tx = self.0.begin().await.map_err(store_error)?;
            (sqlx::query(LOCK_LICENSE)
                .bind(license)
                .execute(&mut *tx)
                .await)
                .map_err(store_error)?;
            let done = sqlx::query(ACTIVATE)
                .bind(license)
                .bind(device)
                .bind(at)
                .bind(limit)
                .execute(&mut *tx)
                .await
                .map_err(store_error)?;
            tx.commit().await.map_err(store_error)?;
            Ok(done.rows_affected() > 0)
        })
    }

    fn deactivate<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query("DELETE FROM activations WHERE license_id = $1 AND device = $2")
                    .bind(license)
                    .bind(device),
            ),
        )
    }

    fn refreshed<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.execute(
            sqlx::query(
                "UPDATE activations SET refreshed_at = $3 WHERE license_id = $1 AND device = $2",
            )
            .bind(license)
            .bind(device)
            .bind(at),
        ))
    }

    fn devices<'a>(&'a self, license: &'a str) -> BoxFuture<'a, StoreResult<Vec<Device>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT * FROM activations WHERE license_id = $1 ORDER BY device COLLATE \"C\"",
                )
                .bind(license),
                device,
            ),
        )
    }

    fn activated<'a>(&'a self, device: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT l.* FROM licenses l JOIN activations a ON a.license_id = l.id \
                 WHERE a.device = $1 ORDER BY l.created_at, l.id COLLATE \"C\"",
                )
                .bind(device),
                license,
            ),
        )
    }

    fn seen_event<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let found = self
                .row(
                    sqlx::query("SELECT 1 AS one FROM vendor_events WHERE id = $1").bind(id),
                    |row| row.try_get::<i32, _>("one"),
                )
                .await?;
            Ok(found.is_some())
        })
    }

    fn record_event<'a>(
        &'a self,
        id: &'a str,
        kind: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(
            self.execute(
                sqlx::query(
                    "INSERT INTO vendor_events (id, kind, at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                )
                .bind(id)
                .bind(kind)
                .bind(at),
            ),
        )
    }

    fn use_nonce<'a>(
        &'a self,
        device: &'a str,
        nonce: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(self.changed(
            sqlx::query(
                "INSERT INTO refresh_nonces (device, nonce, at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(device)
            .bind(nonce)
            .bind(at),
        ))
    }

    fn record<'a>(&'a self, e: &'a LedgerEntry) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(
            self.changed(
                sqlx::query(
                    "INSERT INTO ledger (id, listing_id, order_id, kind, net, fee, at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING",
                )
                .bind(&e.id)
                .bind(&e.listing_id)
                .bind(&e.order_id)
                .bind(e.kind.as_str())
                .bind(e.net)
                .bind(e.fee)
                .bind(e.at),
            ),
        )
    }

    fn ledger<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<LedgerEntry>>> {
        Box::pin(
            self.rows(
                sqlx::query(
                    "SELECT * FROM ledger WHERE listing_id = $1 ORDER BY at, id COLLATE \"C\"",
                )
                .bind(listing),
                entry,
            ),
        )
    }

    fn licenses_for<'a>(
        &'a self,
        listing: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        Box::pin(self.rows(
            sqlx::query(
                "SELECT * FROM licenses WHERE listing_id = $1 ORDER BY created_at, id COLLATE \"C\"",
            )
            .bind(listing),
            license,
        ))
    }

    fn delete_nonces(&self, before: i64) -> BoxFuture<'_, StoreResult<u64>> {
        Box::pin(async move {
            let done = sqlx::query("DELETE FROM refresh_nonces WHERE at <= $1")
                .bind(before)
                .execute(&self.0)
                .await
                .map_err(store_error)?;
            Ok(done.rows_affected())
        })
    }
}
