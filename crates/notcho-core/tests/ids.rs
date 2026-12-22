//! IdGenerator port (spec §3.2): the real counter and the deterministic fake pass one contract.

use std::collections::HashSet;
use std::thread;

use notcho_core::ids::{CounterIds, IdGenerator, SequenceIds};

fn is_port<T: Send + Sync + ?Sized>() {}

/// Contract every `IdGenerator` meets: 10⁶ ids, drawn from four threads at once, are all unique.
fn ids_are_unique(ids: &dyn IdGenerator) {
    let all: Vec<u64> = thread::scope(|s| {
        let workers: Vec<_> = (0..4)
            .map(|_| s.spawn(|| (0..250_000).map(|_| ids.next_id()).collect::<Vec<_>>()))
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    assert_eq!(all.len(), 1_000_000);
    assert_eq!(all.iter().collect::<HashSet<_>>().len(), 1_000_000);
}

#[test]
fn the_port_is_send_and_sync() {
    is_port::<dyn IdGenerator>();
}

#[test]
fn counter_ids_are_unique_across_a_million_calls() {
    ids_are_unique(&CounterIds::default());
}

#[test]
fn sequence_ids_are_unique_across_a_million_calls() {
    ids_are_unique(&SequenceIds::starting_at(0));
}

#[test]
fn sequence_ids_count_up_from_their_start() {
    let ids = SequenceIds::starting_at(7);
    assert_eq!([ids.next_id(), ids.next_id(), ids.next_id()], [7, 8, 9]);
}

#[test]
fn counter_ids_count_up_from_a_random_start() {
    let (a, b) = (CounterIds::default(), CounterIds::default());
    let first = a.next_id();
    assert_eq!(a.next_id(), first.wrapping_add(1));
    // Two generators sharing a start has odds of 2⁻⁶⁴.
    assert_ne!(first, b.next_id());
}
