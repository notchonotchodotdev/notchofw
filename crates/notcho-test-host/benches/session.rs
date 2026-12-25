//! The core and the real QuickJS sandbox end to end (spec §20), through the test host's session:
//! how long a plugin takes to load, a UI event takes to come back as a frame, and the virtual clock
//! takes to run an hour of a ticking plugin's timers.
//!
//! Each is the CPU time the whole process used (every thread's), not wall time: a request hops
//! between four threads (this one, the session's reader, the session and the sandbox) and back,
//! and on a shared runner how soon each wakes swings the wall time by tens of percent from run to
//! run, which no change to the code explains. CPU time still counts every instruction run.
//! They're named `session_cpu/…`, so no wall-time result from before is compared with them.

use std::cell::RefCell;
use std::io::{self, BufRead, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, UNIX_EPOCH};

use criterion::{Criterion, criterion_group, criterion_main};
use notcho_core::clock::VirtualClock;
use notcho_sandbox::{QuickJsEngine, ThreadCpuClock};
use serde_json::{Value as Json, json};

/// Each press re-renders its count after a 0 ms timer, as the SDK batches renders.
const COUNTER: &str = r#"
let host;
let presses = 0;
const frame = (revision) => ({
  revision,
  slots: { expanded: { type: "Button", props: { label: `pressed ${presses}` }, handlers: { onPress: `${host.generation}.${revision}` } } },
});
export default {
  onLoad(h) { host = h; host.render(frame(1)); },
  dispatch(event) {
    presses += 1;
    setTimeout(() => host.render(frame(event.revision + 1)), 0);
    return true;
  },
};
"#;

/// Renders a new compact text every second.
const TICKER: &str = r#"
let n = 0;
export default {
  onLoad(host) {
    setInterval(() => host.render({ revision: ++n, slots: { compactLeading: { type: "Text", props: { value: `${n}` } } } }), 1000);
  },
};
"#;

/// CPU time every thread of this process has used so far.
#[cfg(unix)]
fn process_time() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec, and every Unix we build for has this clock.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &raw mut ts) };
    #[expect(clippy::cast_sign_loss, reason = "CPU time is never negative")]
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

// shortcut: Windows' process times tick every 15.6 ms, too coarse for one request, so there the
// benches time the wall clock; CI benches on Linux. Use QueryProcessCycleTime if Windows needs it.
#[cfg(not(unix))]
fn process_time() -> Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}

/// Lines in from a channel, as a test's stdin.
struct Lines {
    from: Receiver<String>,
    buffer: Vec<u8>,
    at: usize,
}

impl Read for Lines {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.fill_buf()?.read(out)?;
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for Lines {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.at == self.buffer.len() {
            // A closed channel is the end of input.
            self.buffer = self.from.recv().map(String::into_bytes).unwrap_or_default();
            self.at = 0;
        }
        Ok(&self.buffer[self.at..])
    }

    fn consume(&mut self, n: usize) {
        self.at += n;
    }
}

/// What the session writes, a line at a time, to a channel.
struct Answers {
    to: Sender<Json>,
    line: Vec<u8>,
}

impl Write for Answers {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for &b in bytes {
            if b == b'\n' {
                let message = serde_json::from_slice(&self.line).expect("a JSON line");
                _ = self.to.send(message);
                self.line.clear();
            } else {
                self.line.push(b);
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A running session with the real sandbox on a virtual clock.
struct Session {
    to: Option<Sender<String>>,
    from: Receiver<Json>,
    serving: Option<JoinHandle<()>>,
    /// The last `render.frame`'s payload, taken by whoever presses its button.
    frame: RefCell<Option<Json>>,
}

impl Session {
    fn start() -> Self {
        let (to, input) = channel();
        let (output, from) = channel();
        let serving = thread::spawn(move || {
            let lines = Lines {
                from: input,
                buffer: Vec::new(),
                at: 0,
            };
            let answers = Answers {
                to: output,
                line: Vec::new(),
            };
            notcho_test_host::serve(
                lines,
                answers,
                io::sink(),
                Arc::new(VirtualClock::new(UNIX_EPOCH)),
                |logger, clock| {
                    Box::new(
                        QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock)
                            .with_logger(logger),
                    )
                },
            )
            .expect("the session ends cleanly");
        });
        let session = Self {
            to: Some(to),
            from,
            serving: Some(serving),
            frame: RefCell::new(None),
        };
        session.request(
            &json!({ "v": 1, "id": "hello", "type": "hello", "payload": { "versions": [1] } }),
        );
        session
    }

    /// Sends `message` and waits for the answer to its `id`: the CPU time that took. Keeps the
    /// last frame rendered meanwhile, and fails on an error or a `plugin.error`: a bench whose
    /// plugin stopped running would time something else.
    fn request(&self, message: &Json) -> Duration {
        let id = &message["id"];
        let started = process_time();
        self.to
            .as_ref()
            .expect("open")
            .send(format!("{message}\n"))
            .expect("the session reads");
        loop {
            let answer = self.from.recv().expect("the session answers");
            assert!(
                answer["type"] != "error" && answer["type"] != "plugin.error",
                "{answer}"
            );
            if answer["type"] == "render.frame" {
                *self.frame.borrow_mut() = Some(answer["payload"].clone());
            }
            if answer["id"] == *id && answer["type"] == message["type"] {
                return process_time() - started;
            }
        }
    }

    /// Presses the button of the last frame rendered, as a person would, and checks the press
    /// rendered the next one: the CPU time that took.
    fn press(&self) -> Duration {
        let frame = self.frame.take().expect("the last press rendered a frame");
        let handler = &frame["slots"]["expanded"]["handlers"]["onPress"];
        let value = json!({ "revision": frame["revision"], "handler": handler });
        let event = json!({ "type": "uiEvent", "value": value });
        self.request(&json!({ "v": 1, "id": "p", "type": "host.event", "payload": event }))
    }

    /// Lets a second of virtual time pass: the plugin's CPU bank (spec §13.2) earns back on the
    /// virtual clock only, so a long batch of presses would otherwise run it dry.
    fn rest(&self) {
        self.request(
            &json!({ "v": 1, "id": "r", "type": "test.advanceTime", "payload": { "ms": 2000 } }),
        );
    }

    fn load(&self, id: &str, bundle: &str) -> Duration {
        let manifest = json!({
            "schemaVersion": 1, "id": id, "name": "Bench", "version": "1.0.0", "category": "widget",
            "presentation": "on-demand", "engines": { "notcho": "^1.0.0" }, "permissions": [],
        });
        self.request(&json!({ "v": 1, "id": id, "type": "dev.load", "payload": { "manifest": manifest, "bundle": bundle } }))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.to = None;
        if let Some(serving) = self.serving.take() {
            serving.join().expect("the session thread");
        }
    }
}

fn load(c: &mut Criterion) {
    c.bench_function("session_cpu/plugin_load", |b| {
        b.iter_custom(|iterations| {
            (0..iterations)
                .map(|_| Session::start().load("dev.bench.counter", COUNTER))
                .sum()
        });
    });
}

/// Presses between two rests: about 0.3 s of the plugin's CPU time, well inside its 1 s bank.
const REST_EVERY: u64 = 10_000;

/// A fresh session per batch: one kept for the whole bench stops running the plugin partway
/// through (after about 180,000 presses), and the batches after that time only dropping the
/// events, at a third of the cost, so where that falls moved the mean by up to 90 % (NOT-375).
fn press(c: &mut Criterion) {
    c.bench_function("session_cpu/press_to_frame", |b| {
        b.iter_custom(|iterations| {
            let session = Session::start();
            session.load("dev.bench.counter", COUNTER);
            (1..=iterations)
                .map(|n| {
                    if n % REST_EVERY == 0 {
                        session.rest();
                    }
                    session.press()
                })
                .sum()
        });
    });
}

/// Untimed moves on each fresh session before its batch is timed, so a small batch doesn't time
/// the first moves' setup or the last session's threads winding down (NOT-418).
const WARM_UP: u64 = 1_000;

/// The hottest host input: the pointer moving over the notch, up to once per display frame.
/// Measured for 15 s, not 5: at about 10 µs a move, the default swung ±25 % from run to run on
/// one machine and failed the 10 % gate with no change on its path (NOT-418).
fn pointer_move(c: &mut Criterion) {
    let point = json!({ "type": "move", "value": { "x": 10.0, "y": 5.0 } });
    let event = json!({ "type": "pointer", "value": { "display": "built-in", "kind": point } });
    let message = json!({ "v": 1, "id": "m", "type": "host.event", "payload": event });
    let mut group = c.benchmark_group("session_cpu");
    group.measurement_time(Duration::from_secs(15));
    group.bench_function("pointer_move", |b| {
        b.iter_custom(|iterations| {
            let session = Session::start();
            session.load("dev.bench.counter", COUNTER);
            for _ in 0..WARM_UP {
                session.request(&message);
            }
            (0..iterations).map(|_| session.request(&message)).sum()
        });
    });
    group.finish();
}

fn advance(c: &mut Criterion) {
    let session = Session::start();
    session.load("dev.bench.ticker", TICKER);
    let mut group = c.benchmark_group("session_cpu");
    group.sample_size(10);
    group.bench_function("advance_time_hour_ticking", |b| {
        b.iter_custom(|iterations| {
            let hour = json!({ "v": 1, "id": "t", "type": "test.advanceTime", "payload": { "ms": 3_600_000 } });
            (0..iterations).map(|_| session.request(&hour)).sum()
        });
    });
    group.finish();
}

criterion_group!(benches, load, press, pointer_move, advance);
criterion_main!(benches);
