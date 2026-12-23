//! How long a spring animation takes to settle (spec §8.2), so the core can schedule
//! `AnimationSettled` without a callback from the host.

use std::f64::consts::TAU;
use std::time::Duration;

/// A spring has settled once it stays within this fraction of the distance it travels.
pub const SETTLE_THRESHOLD: f64 = 0.001;

/// When a spring of `response` seconds (its undamped period) and `damping_fraction` ζ, released
/// at rest, last strays more than [`SETTLE_THRESHOLD`] from its target. An upper bound: the
/// decay envelope for ζ < 1, the exact motion for ζ = 1, and the slow mode for ζ > 1. An
/// undamped spring never settles ([`Duration::MAX`]).
#[must_use]
pub fn settle_time(response: f64, damping_fraction: f64) -> Duration {
    let omega = TAU / response;
    let zeta = damping_fraction;
    let seconds = if zeta < 1.0 {
        // x(t) ≤ e^(−ζωt) / √(1 − ζ²)
        (1.0 / (SETTLE_THRESHOLD * (1.0 - zeta * zeta).sqrt())).ln() / (zeta * omega)
    } else if zeta > 1.0 {
        // x(t) ≤ r₂ / (r₂ − r₁) · e^(−r₁t), with r₁ < r₂ the two decay rates
        let root = (zeta * zeta - 1.0).sqrt();
        let (slow, fast) = (omega * (zeta - root), omega * (zeta + root));
        (fast / ((fast - slow) * SETTLE_THRESHOLD)).ln() / slow
    } else {
        // x(t) = (1 + u)·e^(−u) with u = ωt: solve (1 + u)·e^(−u) = threshold by fixed-point
        // iteration, which contracts by 1 / (1 + u) < 0.15 per step from here.
        let mut u = (1.0 / SETTLE_THRESHOLD).ln();
        for _ in 0..12 {
            u = ((1.0 + u) / SETTLE_THRESHOLD).ln();
        }
        u / omega
    };
    Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
}
