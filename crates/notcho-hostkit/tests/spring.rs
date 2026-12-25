//! The spring the Windows and Linux hosts step (ADR 0025, ADR 0026): SwiftUI's
//! `spring(response:dampingFraction:)`, so the shape moves as on macOS (spec §15.5).
//!
//! `NotchoHostKit` has no spring of its own: macOS runs SwiftUI's. The expected values were
//! sampled from SwiftUI itself on macOS 27.2 (Xcode 27), with a script that prints, for each
//! spring and time,
//!
//! ```swift
//! let s = Spring(response: r, dampingRatio: z)
//! s.value(target: 1.0, initialVelocity: 0.0, time: t)
//! s.velocity(target: 1.0, initialVelocity: 0.0, time: t)
//! ```
//!
//! and, for a retarget at 0.1 s from 0 → 1 to 3 (`x1`, `v1` the value and velocity then),
//! `x1 + s2.value(target: 3.0 - x1, initialVelocity: v1, time: t2)`. `Spring(response:dampingRatio:)`
//! is the curve `Animation.spring(response:dampingFraction:)` runs.

use notcho_hostkit::spring::SpringMotion;
use notcho_protocol::frame::Spring;

type Samples = [(f64, f64, f64); 8];

/// (response, damping fraction, [(time, value, velocity)]) from 0 to 1, at rest at the start.
const SWIFTUI: [(f64, f64, Samples); 3] = [
    (
        0.38,
        0.82,
        [
            (
                0.008333333333333333,
                0.008802783241463774,
                2.032784434705878,
            ),
            (
                0.016666666666666666,
                0.032642449584589506,
                3.619925555530875,
            ),
            (0.05, 0.21665272835230875, 6.683662637519065),
            (0.1, 0.5497611997478256, 6.040514199829051),
            (0.2, 0.9307462996528221, 1.8202909641280618),
            (0.3, 1.009037455360817, 0.14730160134889797),
            (0.5, 1.0016066214017967, -0.03284436404032472),
            (1.0, 1.0000013645140877, -1.4595143748520186e-06),
        ],
    ),
    // Critically damped.
    (
        0.5,
        1.0,
        [
            (
                0.008333333333333333,
                0.0051149415001952026,
                1.185111657678183,
            ),
            (
                0.016666666666666666,
                0.019097754927353106,
                2.1345682928431877,
            ),
            (0.05, 0.13131145535900623, 4.212253129409211),
            (0.1, 0.35773955646956457, 4.494373762402091),
            (0.2, 0.7154156890859573, 2.5582833281973825),
            (0.3, 0.8900339392267871, 1.0921677746436511),
            (0.5, 0.986399068534425, 0.14744736802918004),
            (1.0, 0.9999526894211365, 0.0005506990314711304),
        ],
    ),
    // The stiffest and bounciest the core allows (`Spring::new` clamps to 0.1 s and 0.5).
    (
        0.1,
        0.5,
        [
            (0.008333333333333333, 0.1134527085572915, 24.46211844085342),
            (0.016666666666666666, 0.36560918469145753, 33.849893678566),
            (0.05, 1.1406996741435176, 6.162176873732198),
            (0.1, 0.9898221290147357, -2.338382451561315),
            (0.2, 1.0012814797523528, -0.1346259497857909),
            (0.3, 1.0000927842697258, -0.0033839241398167957),
            (0.5, 0.9999999964945466, 9.577074435118671e-06),
            (1.0, 1.0000000000000233, -1.3926308076961823e-12),
        ],
    ),
];

fn close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{what}: {actual} ≠ SwiftUI's {expected}"
    );
}

/// Stepped at `hz` from 0 to 1, checked at every sampled time that falls on a frame.
fn follows_swiftui(hz: u32) {
    for (response, damping, samples) in SWIFTUI {
        let mut motion = SpringMotion::at([0.0]);
        motion.animate([1.0], Spring::new(response, damping));
        let mut frame = 0;
        for (time, value, velocity) in samples {
            let due = (time * f64::from(hz)).round() as u32;
            if (f64::from(due) / f64::from(hz) - time).abs() > 1e-12 {
                continue; // not on a frame at this rate
            }
            while frame < due {
                motion.step(1.0 / f64::from(hz));
                frame += 1;
            }
            let what = format!("{response}/{damping} at {time} s, {hz} Hz");
            if motion.is_settled() {
                // At rest on the target: SwiftUI's is within the rest threshold of it.
                assert!(
                    (value - 1.0).abs() < 1e-3 && velocity.abs() < 1e-3,
                    "{what}"
                );
                assert_eq!(motion.value(), [1.0], "{what}");
            } else {
                close(motion.value()[0], value, &what);
                close(motion.velocity()[0], velocity, &what);
            }
        }
    }
}

#[test]
fn stepped_at_120_hz_it_follows_swiftuis_curve() {
    follows_swiftui(120);
}

#[test]
fn stepped_at_60_hz_it_follows_swiftuis_curve() {
    follows_swiftui(60);
}

/// Frames come unevenly; each step is exact, so the curve doesn't depend on the frame times.
#[test]
fn uneven_frames_land_on_the_same_curve() {
    let mut motion = SpringMotion::at([0.0]);
    motion.animate([1.0], Spring::new(0.38, 0.82));
    for dt in [0.001, 0.016, 0.0001, 0.0329, 0.0001, 0.0499] {
        motion.step(dt);
    }
    close(motion.value()[0], 0.5497611997478256, "0.38/0.82 at 0.1 s");
}

/// A frame mid-flight retargets from where the shape is, keeping its velocity (spec §15.5).
#[test]
fn a_retarget_keeps_the_value_and_velocity() {
    for (response, damping, at_005, at_02) in [
        (0.38, 0.82, 1.2282833489980043, 2.870530054666461),
        (0.1, 0.5, 3.3541764251079482, 3.002933942921369),
    ] {
        let mut motion = SpringMotion::at([0.0]);
        motion.animate([1.0], Spring::new(0.38, 0.82));
        motion.step(0.1);
        let (value, velocity) = (motion.value(), motion.velocity());
        motion.animate([3.0], Spring::new(response, damping));
        assert_eq!((motion.value(), motion.velocity()), (value, velocity));
        assert_eq!(motion.target(), [3.0]);
        motion.step(0.05);
        close(motion.value()[0], at_005, "0.05 s after the retarget");
        motion.step(0.15);
        close(motion.value()[0], at_02, "0.2 s after the retarget");
    }
}

/// Retargeting to where it is already going changes nothing.
#[test]
fn a_retarget_to_the_same_target_keeps_the_curve() {
    let mut motion = SpringMotion::at([0.0]);
    motion.animate([1.0], Spring::new(0.38, 0.82));
    motion.step(0.05);
    motion.animate([1.0], Spring::new(0.38, 0.82));
    motion.step(0.05);
    close(motion.value()[0], 0.5497611997478256, "0.1 s");
}

/// The frame's rect and radii move together, each on its own curve.
#[test]
fn every_component_moves_on_its_own() {
    let mut motion = SpringMotion::at([0.0, 10.0, 5.0]);
    motion.animate([1.0, 12.0, 5.0], Spring::new(0.38, 0.82));
    motion.step(0.1);
    let [a, b, c] = motion.value();
    close(a, 0.5497611997478256, "0 → 1");
    close(b, 10.0 + 2.0 * 0.5497611997478256, "10 → 12");
    assert_eq!(c, 5.0, "at its target already");
}

#[test]
fn at_rest_it_is_settled_and_a_step_changes_nothing() {
    let mut motion = SpringMotion::at([4.0, 2.0]);
    assert!(motion.is_settled());
    assert!(!motion.step(1.0 / 120.0));
    assert_eq!(motion.value(), [4.0, 2.0]);
    assert_eq!(motion.velocity(), [0.0, 0.0]);
}

/// Once it is within a thousandth of a point of its target and slower than a thousandth of a
/// point a second, it stops there, so the host stops its frame clock.
#[test]
fn it_settles_on_the_target_exactly() {
    let mut motion = SpringMotion::at([0.0]);
    motion.animate([100.0], Spring::new(0.38, 0.82));
    let mut frames = 0;
    while motion.step(1.0 / 120.0) {
        frames += 1;
        assert!(frames < 1000, "never settled");
    }
    assert_eq!(motion.value(), [100.0]);
    assert_eq!(motion.velocity(), [0.0]);
    assert!(motion.is_settled());
    assert!(
        (100..=200).contains(&frames),
        "settled after {frames} frames"
    );
}

/// Near the target but still fast, it isn't settled: an overshoot passes through the target.
#[test]
fn passing_through_the_target_is_not_settling() {
    let mut motion = SpringMotion::at([0.0]);
    motion.animate([1.0], Spring::new(0.1, 0.5));
    // SwiftUI's curve crosses 1 between 0.0167 s and 0.05 s at over 6 pt/s.
    let mut crossed = false;
    for _ in 0..6 {
        let before = motion.value()[0];
        assert!(motion.step(1.0 / 120.0), "still moving");
        crossed |= before < 1.0 && motion.value()[0] >= 1.0;
    }
    assert!(crossed);
    assert!(!motion.is_settled());
}

/// A host that slept, or a frame clock that stalled: the spring is where SwiftUI's would be.
#[test]
fn a_long_frame_lands_at_the_target() {
    let mut motion = SpringMotion::at([0.0]);
    motion.animate([1.0], Spring::new(0.38, 0.82));
    assert!(!motion.step(3600.0));
    assert_eq!(motion.value(), [1.0]);
}

/// A clock that went backwards or gave nothing doesn't move the shape.
#[test]
fn a_frame_without_time_changes_nothing() {
    let mut motion = SpringMotion::at([0.0]);
    motion.animate([1.0], Spring::new(0.38, 0.82));
    for dt in [0.0, -0.016, f64::NAN] {
        assert!(motion.step(dt), "still moving");
        assert_eq!(motion.value(), [0.0]);
    }
    // Not even when it is near enough to rest: only time settles it.
    motion.animate([0.0005], Spring::new(0.38, 0.82));
    assert!(motion.step(0.0));
    assert_eq!(motion.value(), [0.0]);
}

/// `none` and `crossFade` (spec §8.2): straight there, at rest.
#[test]
fn a_jump_stops_at_the_target() {
    let mut motion = SpringMotion::at([0.0]);
    motion.animate([1.0], Spring::new(0.38, 0.82));
    motion.step(0.05);
    motion.jump([7.0]);
    assert_eq!(motion.value(), [7.0]);
    assert_eq!(motion.velocity(), [0.0]);
    assert!(motion.is_settled());
}
