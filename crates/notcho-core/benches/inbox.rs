//! The actor's inbox under contention (spec §5.1, §20): host events sent from several threads at
//! once into a core whose logic does nothing, so what is measured is the queue and the hand-off.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use criterion::{Criterion, criterion_group, criterion_main};
use notcho_core::actor::{Core, Input, Logic, Mailbox, Ports, Rejected};
use notcho_core::clock::VirtualClock;
use notcho_core::host::{HostCall, RecordingHost};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_protocol::event::{HostEvent, Key, KeyEvent, Modifiers};

const EVENTS: u64 = 10_000;
/// The host's inbox capacity in the app.
const CAPACITY: usize = 1024;

/// Counts inputs and says when `target` have arrived.
struct Count {
    seen: u64,
    target: u64,
    done: Sender<()>,
}

impl Logic for Count {
    fn handle(&mut self, _: Input, _: &dyn Scheduler) -> Vec<HostCall> {
        self.seen += 1;
        if self.seen == self.target {
            _ = self.done.send(());
        }
        Vec::new()
    }
}

/// How long `producers` threads take to get `EVENTS` each through the core, retrying when full.
fn run(producers: u64) -> Duration {
    let (done, finished) = channel();
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let target = producers * EVENTS;
    let mut done = Some(done);
    let core = Core::start(
        move |_: &Mailbox| Count {
            seen: 0,
            target,
            done: done.take().expect("built once"),
        },
        Ports::all(Arc::new(RecordingHost::new())),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock,
        Arc::new(CapturingLogger::new(Level::Error)),
        CAPACITY,
    );
    let start = Arc::new(Barrier::new(usize::try_from(producers).expect("few") + 1));
    let senders: Vec<_> = (0..producers)
        .map(|_| {
            let (core, start) = (core.clone(), start.clone());
            thread::spawn(move || {
                let key = HostEvent::Key(KeyEvent {
                    key: Key::Character('a'),
                    modifiers: Modifiers::default(),
                });
                start.wait();
                for _ in 0..EVENTS {
                    while core.send(key.clone()) == Err(Rejected::Full) {
                        thread::yield_now();
                    }
                }
            })
        })
        .collect();
    start.wait();
    let started = Instant::now();
    finished.recv().expect("every event arrives");
    let took = started.elapsed();
    for sender in senders {
        sender.join().expect("a producer");
    }
    core.shutdown();
    core.join();
    took
}

fn contention(c: &mut Criterion) {
    let mut group = c.benchmark_group("inbox");
    group.sample_size(20);
    // One producer measures mostly the consumer's wake-ups, too noisy to compare across runs.
    group.bench_function("4_producers_10k_events_each", |b| {
        b.iter_custom(|iterations| (0..iterations).map(|_| run(4)).sum());
    });
    group.finish();
}

criterion_group!(benches, contention);
criterion_main!(benches);
