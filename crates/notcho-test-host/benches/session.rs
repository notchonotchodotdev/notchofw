//! The core and the real QuickJS sandbox end to end (spec §20), through the test host's session:
//! how long a plugin takes to load, a UI event takes to come back as a frame, and the virtual clock
//! takes to run an hour of a ticking plugin's timers.

use std::io::{self, BufRead, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, UNIX_EPOCH};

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
        };
        session.request(
            &json!({ "v": 1, "id": "hello", "type": "hello", "payload": { "versions": [1] } }),
        );
        session
    }

    /// Sends `message` and waits for the answer to its `id`.
    fn request(&self, message: &Json) -> Duration {
        let id = &message["id"];
        let started = Instant::now();
        self.to
            .as_ref()
            .expect("open")
            .send(format!("{message}\n"))
            .expect("the session reads");
        loop {
            let answer = self.from.recv().expect("the session answers");
            assert_ne!(answer["type"], "error", "{answer}");
            if answer["id"] == *id && answer["type"] == message["type"] {
                return started.elapsed();
            }
        }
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
    c.bench_function("session_plugin_load", |b| {
        b.iter_custom(|iterations| {
            (0..iterations)
                .map(|_| Session::start().load("dev.bench.counter", COUNTER))
                .sum()
        });
    });
}

fn press(c: &mut Criterion) {
    let session = Session::start();
    session.load("dev.bench.counter", COUNTER);
    let mut revision = 0;
    c.bench_function("session_press_to_frame", |b| {
        b.iter_custom(|iterations| {
            (0..iterations)
                .map(|_| {
                    revision += 1;
                    let value = json!({ "revision": revision, "handler": format!("1.{revision}") });
                    let event = json!({ "type": "uiEvent", "value": value });
                    session.request(
                        &json!({ "v": 1, "id": "p", "type": "host.event", "payload": event }),
                    )
                })
                .sum()
        });
    });
}

/// The hottest host input: the pointer moving over the notch, up to once per display frame.
fn pointer_move(c: &mut Criterion) {
    let session = Session::start();
    session.load("dev.bench.counter", COUNTER);
    let point = json!({ "type": "move", "value": { "x": 10.0, "y": 5.0 } });
    let event = json!({ "type": "pointer", "value": { "display": "built-in", "kind": point } });
    let message = json!({ "v": 1, "id": "m", "type": "host.event", "payload": event });
    c.bench_function("session_pointer_move", |b| {
        b.iter_custom(|iterations| (0..iterations).map(|_| session.request(&message)).sum());
    });
}

fn advance(c: &mut Criterion) {
    let session = Session::start();
    session.load("dev.bench.ticker", TICKER);
    let mut group = c.benchmark_group("session");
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
