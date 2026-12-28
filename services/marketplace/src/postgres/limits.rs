//! The real `Limiter`: rate-limit windows in Postgres (NOT-536), so every instance counts the same
//! hits and a restart forgets none. Each hit updates its key's row, so hits at the same time all
//! count.

use std::sync::Arc;

use sqlx::PgPool;

use super::PgStore;
use crate::ports::{BoxFuture, Clock, Limiter, PortError};

pub struct PgLimiter {
    pool: PgPool,
    clock: Arc<dyn Clock>,
}

impl PgStore {
    /// A limiter on this store's database, its windows by `clock`.
    #[must_use]
    pub fn limiter(&self, clock: Arc<dyn Clock>) -> PgLimiter {
        PgLimiter {
            pool: self.0.clone(),
            clock,
        }
    }
}

fn port_error(error: sqlx::Error) -> PortError {
    PortError(error.to_string())
}

impl Limiter for PgLimiter {
    fn hit<'a>(
        &'a self,
        key: &'a str,
        limit: u32,
        window: i64,
    ) -> BoxFuture<'a, Result<bool, PortError>> {
        let now = self.clock.now();
        Box::pin(async move {
            sqlx::query(
                "INSERT INTO rate_limits (key, ends) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            )
            .bind(key)
            .bind(now + window)
            .execute(&self.pool)
            .await
            .map_err(port_error)?;
            // The row's lock queues hits at the same time, and each re-reads the hits before it.
            let counted = sqlx::query(
                "UPDATE rate_limits SET \
                     hits = ARRAY(SELECT h FROM unnest(hits) h WHERE h > $2 - $4) || $2, \
                     ends = $2 + $4 \
                 WHERE key = $1 \
                     AND cardinality(ARRAY(SELECT h FROM unnest(hits) h WHERE h > $2 - $4)) < $3",
            )
            .bind(key)
            .bind(now)
            .bind(i64::from(limit))
            .bind(window)
            .execute(&self.pool)
            .await
            .map_err(port_error)?;
            Ok(counted.rows_affected() == 1)
        })
    }

    fn prune(&self) -> BoxFuture<'_, Result<(), PortError>> {
        let now = self.clock.now();
        Box::pin(async move {
            sqlx::query("DELETE FROM rate_limits WHERE ends <= $1")
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(port_error)?;
            Ok(())
        })
    }
}
