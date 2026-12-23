//! Spring settle time (spec §8.2): the core schedules `AnimationSettled` itself, so its estimate
//! must never be earlier than the spring really settles, nor much later.

use std::time::Duration;

use notcho_core::state::{SETTLE_THRESHOLD, settle_time};

/// When a spring released from 1 at rest last moves more than the threshold away from 0, found
/// by integrating `x'' = -ω²x - 2ζωx'` in small steps.
fn simulated(response: f64, damping_fraction: f64) -> f64 {
    let omega = std::f64::consts::TAU / response;
    let dt = 1e-5;
    let (mut x, mut v, mut t, mut last) = (1.0_f64, 0.0_f64, 0.0, 0.0);
    while t < 10.0 {
        v += (-omega * omega * x - 2.0 * damping_fraction * omega * v) * dt;
        x += v * dt;
        t += dt;
        if x.abs() > SETTLE_THRESHOLD {
            last = t;
        }
    }
    last
}

/// The estimate is never early, and at most `slack` times late.
fn assert_settles(response: f64, damping_fraction: f64, slack: f64) {
    let estimate = settle_time(response, damping_fraction).as_secs_f64();
    let real = simulated(response, damping_fraction);
    assert!(
        estimate >= real - 1e-3 && estimate <= real * slack,
        "{response} s, ζ {damping_fraction}: estimate {estimate} s, real {real} s"
    );
}

#[test]
fn an_under_damped_spring_settles_when_its_envelope_does() {
    // The envelope bounds the oscillation's peaks, which reach it only now and then.
    assert_settles(0.38, 0.82, 1.3);
    assert_settles(0.5, 0.5, 1.3);
    assert_settles(1.0, 0.95, 1.3);
}

#[test]
fn a_critically_damped_spring_settles() {
    assert_settles(0.38, 1.0, 1.01);
    assert_settles(0.1, 1.0, 1.01);
}

#[test]
fn an_over_damped_spring_settles_on_its_slow_pole() {
    assert_settles(0.38, 1.5, 1.01);
    assert_settles(0.2, 3.0, 1.01);
}

#[test]
fn an_undamped_spring_never_settles() {
    assert_eq!(settle_time(0.38, 0.0), Duration::MAX);
}

#[test]
fn the_default_spring_settles_in_about_half_a_second() {
    let settle = settle_time(0.38, 0.82);
    assert!(
        settle > Duration::from_millis(400) && settle < Duration::from_millis(700),
        "{settle:?}"
    );
}
