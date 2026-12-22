//! `IdGenerator` port (spec §3.2): unique ids for requests, handlers and timers.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};

/// Hands out ids that are unique for the generator's lifetime, from any thread.
pub trait IdGenerator: Send + Sync {
    /// The next id; never repeats within 2⁶⁴ calls.
    fn next_id(&self) -> u64;
}

/// Real adapter: a counter from a random start, so ids differ between runs.
#[derive(Debug)]
pub struct CounterIds(AtomicU64);

impl Default for CounterIds {
    fn default() -> Self {
        Self(AtomicU64::new(RandomState::new().hash_one(0_u8)))
    }
}

impl IdGenerator for CounterIds {
    fn next_id(&self) -> u64 {
        self.0.fetch_add(1, Ordering::Relaxed)
    }
}

/// Fake for tests: a deterministic sequence counting up from a chosen start.
#[derive(Debug)]
pub struct SequenceIds(AtomicU64);

impl SequenceIds {
    /// A sequence whose first id is `start`.
    #[must_use]
    pub const fn starting_at(start: u64) -> Self {
        Self(AtomicU64::new(start))
    }
}

impl IdGenerator for SequenceIds {
    fn next_id(&self) -> u64 {
        self.0.fetch_add(1, Ordering::Relaxed)
    }
}
