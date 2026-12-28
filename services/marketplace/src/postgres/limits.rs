//! The real `Limiter`: rate-limit windows in Postgres (NOT-536), so every instance counts the same
//! hits and a restart forgets none. Each hit is one upsert, so hits at the same time all count.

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
        let ends = now - now.rem_euclid(window) + window;
        Box::pin(async move {
            // A window that ended starts over, as in `MemoryLimiter`.
            let count: i64 = sqlx::query_scalar(
                "INSERT INTO rate_limits (key, count, ends) VALUES ($1, 1, $3) \
                 ON CONFLICT (key) DO UPDATE SET \
                     count = CASE WHEN rate_limits.ends <= $2 THEN 1 \
                         ELSE rate_limits.count + 1 END, \
                     ends = CASE WHEN rate_limits.ends <= $2 THEN EXCLUDED.ends \
                         ELSE rate_limits.ends END \
                 RETURNING count",
            )
            .bind(key)
            .bind(now)
            .bind(ends)
            .fetch_one(&self.pool)
            .await
            .map_err(port_error)?;
            Ok(count <= i64::from(limit))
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
