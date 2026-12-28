//! The `Limiter` contract (spec §3.2, Liskov): the in-memory limiter and the Postgres one both
//! pass it. `clock` is the limiter's clock, at `START` (a whole hour) and fresh keys.

use notcho_marketplace::ports::Limiter;

use super::FakeClock;

async fn hit(limiter: &dyn Limiter, key: &str, limit: u32, window: i64) -> bool {
    limiter.hit(key, limit, window).await.unwrap()
}

/// Runs every rule against `limiter`, whose clock is `clock`.
pub async fn contract(limiter: &dyn Limiter, clock: &FakeClock) {
    // Per key, in fixed windows: a window starts on a whole multiple of its length.
    assert!(hit(limiter, "a", 2, 60).await);
    assert!(hit(limiter, "a", 2, 60).await);
    assert!(!hit(limiter, "a", 2, 60).await);
    assert!(hit(limiter, "b", 2, 60).await);
    // A key's window ends 60 seconds after it started, not 60 after the last hit; refused hits
    // count too.
    clock.advance(59);
    assert!(!hit(limiter, "a", 2, 60).await);
    clock.advance(1);
    assert!(hit(limiter, "a", 2, 60).await);
    assert!(hit(limiter, "a", 2, 60).await);
    assert!(!hit(limiter, "a", 2, 60).await);

    // First hit half-way through a minute: that minute ends 30 seconds later.
    clock.advance(30);
    assert!(hit(limiter, "c", 1, 60).await);
    assert!(!hit(limiter, "c", 1, 60).await);
    clock.advance(30);
    assert!(hit(limiter, "c", 1, 60).await);

    // Pruning forgets only ended windows: a pruned key starts over, a live one keeps its count.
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
