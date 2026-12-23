//! When a crashed plugin restarts, and when it is disabled instead (spec §13.2).

use std::collections::VecDeque;
use std::time::Duration;

/// How long a plugin waits to restart after its first, second, and every later crash.
pub const BACKOFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];

/// Crashes older than this no longer count towards disabling the plugin.
pub const CRASH_WINDOW: Duration = Duration::from_secs(5 * 60);

/// Crashes within [`CRASH_WINDOW`] that disable the plugin.
const CRASHES_TO_DISABLE: usize = 3;

/// One plugin's crashes since it was last started by the user.
#[derive(Debug, Default)]
pub struct Crashes {
    recent: VecDeque<Duration>,
    total: usize,
}

impl Crashes {
    /// Records a crash at `now` on the monotonic clock. Returns how long to wait before the
    /// restart, or `None` when the plugin must be disabled.
    pub fn record(&mut self, now: Duration) -> Option<Duration> {
        self.recent
            .retain(|&crash| now.saturating_sub(crash) < CRASH_WINDOW);
        self.recent.push_back(now);
        self.total += 1;
        (self.recent.len() < CRASHES_TO_DISABLE).then(|| BACKOFF[(self.total - 1).min(2)])
    }
}
