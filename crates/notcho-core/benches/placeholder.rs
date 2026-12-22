//! Placeholder benchmark: keeps the criterion harness and the CI comparison against `main` working
//! until notcho-core has real code to measure (spec §20 performance budgets).

use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn sum(c: &mut Criterion) {
    c.bench_function("placeholder_sum", |b| {
        b.iter(|| (0..black_box(1_000u64)).sum::<u64>())
    });
}

criterion_group!(benches, sum);
criterion_main!(benches);
