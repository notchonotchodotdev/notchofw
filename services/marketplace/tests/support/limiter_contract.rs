//! The `Limiter` contract (spec §3.2, Liskov): the in-memory limiter and the Postgres one both
//! pass it. `clock` is the limiter's clock, at `START` (a whole hour) and fresh keys.

use notcho_marketplace::ports::Limiter;

use super::FakeClock;

async fn hit(limiter: &dyn Limiter, key: &str, limit: u32, window: i64) -> bool {
    limiter.hit(key, limit, window).await.unwrap()
}

/// Runs every rule against `limiter`, whose clock is `clock`.
pub async fn contract(limiter: &dyn Limiter, clock: &FakeClock) {
    // Per key: at most `limit` hits in the `window` seconds that end now.
    assert!(hit(limiter, "a", 2, 60).await);
    assert!(hit(limiter, "a", 2, 60).await);
    assert!(!hit(limiter, "a", 2, 60).await);
    assert!(hit(limiter, "b", 2, 60).await);

    // The window slides: a hit counts for 60 seconds after it, and a refused hit doesn't count.
    clock.advance(50);
    assert!(hit(limiter, "s", 2, 60).await);
    clock.advance(5);
    assert!(!hit(limiter, "a", 2, 60).await);
    clock.advance(5);
    assert!(hit(limiter, "a", 2, 60).await);
    assert!(hit(limiter, "a", 2, 60).await);
    assert!(hit(limiter, "s", 2, 60).await);
    assert!(!hit(limiter, "a", 2, 60).await);
    assert!(!hit(limiter, "s", 2, 60).await);
    clock.advance(49);
    assert!(!hit(limiter, "s", 2, 60).await);
    clock.advance(1);
    assert!(hit(limiter, "s", 2, 60).await);

    // No whole multiple of the window starts a fresh count: hits just before a minute's end still
    // count just after it.
    clock.advance(3600 - 110 - 1);
    assert!(hit(limiter, "edge", 2, 60).await);
    assert!(hit(limiter, "edge", 2, 60).await);
    clock.advance(1);
    assert!(!hit(limiter, "edge", 2, 60).await);

    // Pruning forgets only keys whose hits all ended: a pruned key starts over, a live one keeps
    // its hits.
    hit(limiter, "short", 1, 60).await;
    hit(limiter, "long", 1, 3600).await;
    clock.advance(59);
    limiter.prune().await.unwrap();
    assert!(!hit(limiter, "short", 1, 60).await);
    clock.advance(1);
    limiter.prune().await.unwrap();
    assert!(hit(limiter, "short", 1, 60).await);
    assert!(!hit(limiter, "long", 1, 3600).await);
}
