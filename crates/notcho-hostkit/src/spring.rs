//! The spring the Windows and Linux hosts step each frame (ADR 0025, ADR 0026). macOS runs
//! SwiftUI's; this is SwiftUI's `spring(response:dampingFraction:)` curve, so the shape moves
//! the same: a unit mass on a spring of natural frequency ω₀ = 2π / response with damping ratio
//! ζ = the damping fraction. The core clamps ζ to 0.5–1 (`Spring::new`), so it is under- or
//! critically damped. Each step solves the motion exactly from where it is, so the curve doesn't
//! depend on the frame rate or on uneven frames.

use std::f64::consts::TAU;

use notcho_protocol::frame::Spring;

/// Closer than this to the target, in points, and slower than this, in points a second, every
/// value is at rest: the host stops its frame clock.
const REST: f64 = 1e-3;

/// `N` values moving together under one spring, such as the shape's frame and radii (spec §15.5).
#[derive(Debug, Clone, PartialEq)]
pub struct SpringMotion<const N: usize> {
    value: [f64; N],
    velocity: [f64; N],
    target: [f64; N],
    spring: Spring,
}

impl<const N: usize> SpringMotion<N> {
    /// At rest at `value`.
    pub fn at(value: [f64; N]) -> Self {
        Self {
            value,
            velocity: [0.0; N],
            target: value,
            spring: Spring::default(),
        }
    }

    pub fn value(&self) -> [f64; N] {
        self.value
    }

    /// In units a second.
    pub fn velocity(&self) -> [f64; N] {
        self.velocity
    }

    pub fn target(&self) -> [f64; N] {
        self.target
    }

    /// Moves to `target` with `spring` from where it is, keeping its velocity, so a frame that
    /// arrives mid-flight retargets smoothly (spec §15.5).
    pub fn animate(&mut self, target: [f64; N], spring: Spring) {
        self.target = target;
        self.spring = spring;
    }

    /// Straight to `target`, at rest: the frame's `none` and `crossFade` (spec §8.2).
    pub fn jump(&mut self, target: [f64; N]) {
        *self = Self::at(target);
    }

    pub fn is_settled(&self) -> bool {
        self.value == self.target && self.velocity == [0.0; N]
    }

    /// Advances `dt` seconds; a step without time (0, negative or not a number) does nothing.
    /// Whether it is still moving: false once it came to rest on the target.
    pub fn step(&mut self, dt: f64) -> bool {
        if dt > 0.0 {
            for i in 0..N {
                let (x, v) = self.solve(self.value[i] - self.target[i], self.velocity[i], dt);
                self.value[i] = self.target[i] + x;
                self.velocity[i] = v;
            }
            let near = |i: usize| {
                (self.value[i] - self.target[i]).abs() < REST && self.velocity[i].abs() < REST
            };
            if (0..N).all(near) {
                self.jump(self.target);
            }
        }
        !self.is_settled()
    }

    /// The displacement from the target and the velocity `t` seconds after `x0` and `v0`.
    fn solve(&self, x0: f64, v0: f64, t: f64) -> (f64, f64) {
        let omega = TAU / self.spring.response();
        let zeta = self.spring.damping_fraction();
        let decay = (-zeta * omega * t).exp();
        if zeta < 1.0 {
            let damped = omega * (1.0 - zeta * zeta).sqrt();
            let (a, b) = (x0, (v0 + zeta * omega * x0) / damped);
            let (sin, cos) = (damped * t).sin_cos();
            let x = decay * (a * cos + b * sin);
            let v = decay
                * ((b * damped - zeta * omega * a) * cos - (a * damped + zeta * omega * b) * sin);
            (x, v)
        } else {
            let (a, b) = (x0, v0 + omega * x0);
            (decay * (a + b * t), decay * (b - omega * (a + b * t)))
        }
    }
}
