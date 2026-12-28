//! Core event to host frame (spec §20: p99 under 4 ms), in the app's own composition: the actor,
//! the driver and the real QuickJS sandbox on the real clock, behind the FFI surface the macOS app
//! calls. The plugin is `examples/hello-notch`, built here with the SDK (`bun install` first): each
//! press of its button toggles a store and `notch.setActive`, and the SDK re-renders after a 0 ms
//! timer. A sample is from `Core::send` of the `uiEvent` to the presenter's `render` of the new
//! tree. A second run sends each press as soon as the last frame arrives and times frame to frame,
//! which the 60 fps limit (§10.2) paces. Exits 1 when either is over its budget, except frame to
//! frame where `NOTCHO_LATENCY_PACING_REPORT_ONLY=1` (a CI VM: see `latency/gates.rs`); spec §20
//! says why the gates are here and how wide they are.

#[cfg(loom)]
fn main() {}

#[cfg(not(loom))]
fn main() -> std::process::ExitCode {
    bench::run()
}

#[cfg(not(loom))]
#[path = "latency/gates.rs"]
mod gates;

#[cfg(not(loom))]
mod bench {
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;
    use std::process::{Command, ExitCode};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::gates;
    use notcho_core::presentation::FRAME_INTERVAL;
    use notcho_ffi::{
        Clipboard, Core, CoreConfig, LogLevel, LogPort, Notice, Notifier, PermissionPrompt,
        PermissionPrompter, PluginsObserver, Presenter, SettingsObserver, UrlOpener,
    };
    use serde_json::{Value as Json, json};
    use tempfile::TempDir;

    const BUDGET: Duration = Duration::from_millis(4);
    const WARM_UP: usize = 100;
    const SAMPLES: usize = 1000;
    /// From one frame to the next press: past the 60 fps limit's interval, so no frame waits.
    const PACE: Duration = FRAME_INTERVAL.saturating_add(Duration::from_millis(1));
    /// Frame to frame, back to back: the 60 fps interval with a 2 % margin (spec §20); slots follow
    /// the last slot, so the median is the interval itself.
    const MEDIAN_INTERVAL: Duration = Duration::from_millis(17);
    /// Frame to frame, back to back: one in a hundred may be late by a shared runner's noise, but
    /// not by a whole frame (a missed slot is 33 ms).
    const INTERVAL_P99: Duration = Duration::from_millis(25);
    const DISPLAY: &str = "37D8832A-2D66-02CA-B9F7-8F30A301B230";

    /// Every port; the presenter hands each render frame on with the time it arrived.
    struct Host(Mutex<Sender<(Instant, Json)>>);

    impl Presenter for Host {
        fn apply_state(&self, _: String) {}
        fn render(&self, frame: String) {
            let at = Instant::now();
            let frame = serde_json::from_str(&frame).expect("a JSON frame");
            let to = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            _ = to.send((at, frame));
        }
        fn image(&self, _: String, _: String, _: u32, _: u32, _: Vec<u8>) {}
        fn forget_images(&self, _: String) {}
    }
    impl Clipboard for Host {
        fn read_text(&self, _: u64) {}
        fn write_text(&self, _: String) {}
    }
    impl UrlOpener for Host {
        fn open_url(&self, _: String) {}
    }
    impl PermissionPrompter for Host {
        fn prompt(&self, _: PermissionPrompt) {}
        fn dismiss(&self, _: u64) {}
    }
    impl Notifier for Host {
        fn notify(&self, notice: Notice) {
            eprintln!("the core reported {notice:?}");
        }
    }
    impl SettingsObserver for Host {
        fn settings_changed(&self, _: String) {}
    }
    impl PluginsObserver for Host {
        fn plugins_changed(&self, _: String) {}
        fn store_changed(&self, _: String) {}
    }
    impl LogPort for Host {
        fn log(&self, _: LogLevel, _: Option<String>, _: String) {}
    }

    /// The expanded tree's button: its revision, its `onPress` handler and its label.
    fn button(frame: &Json) -> Option<(u64, String, String)> {
        let button = frame["slots"]["expanded"]["children"]
            .as_array()?
            .iter()
            .find(|node| node["type"] == "Button")?;
        Some((
            frame["revision"].as_u64()?,
            button["handlers"]["onPress"].as_str()?.to_owned(),
            button["props"]["label"].as_str()?.to_owned(),
        ))
    }

    /// The next render frame whose button isn't labelled `not`, and when it came.
    fn next(frames: &Receiver<(Instant, Json)>, not: &str) -> (Instant, (u64, String, String)) {
        loop {
            let (at, frame) = frames
                .recv_timeout(Duration::from_secs(10))
                .expect("the plugin renders");
            if let Some(button) = button(&frame).filter(|(_, _, label)| label != not) {
                return (at, button);
            }
        }
    }

    fn built_example(repo: &Path) -> (String, String) {
        let example = repo.join("examples").join("hello-notch");
        let cli = repo.join("packages").join("cli").join("src").join("bin.ts");
        let built = Command::new("bun")
            .arg(&cli)
            .arg("build")
            .current_dir(&example)
            .output()
            .expect("bun runs");
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let read = |path: &Path| fs::read_to_string(example.join(path)).expect("built");
        (
            read(Path::new("notcho.json")),
            read(&Path::new("dist").join("index.js")),
        )
    }

    /// The nearest-rank percentile `p` of `sorted`.
    fn percentile(sorted: &[Duration], p: usize) -> Duration {
        sorted[(sorted.len() * p).div_ceil(100) - 1]
    }

    pub fn run() -> ExitCode {
        let (manifest, bundle) =
            built_example(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(".."));
        let data = TempDir::new().expect("a data directory");
        let (to, frames) = channel();
        let host = Arc::new(Host(Mutex::new(to)));
        let display = json!({ "id": DISPLAY,
            "bounds": { "x": 0, "y": 0, "width": 1512, "height": 982 }, "scale": 2,
            "notch": { "x": 653, "y": 0, "width": 206, "height": 32 },
            "menuBarHeight": 37, "isBuiltin": true });
        let config = CoreConfig {
            data_dir: data.path().to_string_lossy().into_owned(),
            host_version: "1.0.0".to_owned(),
            display: display.to_string(),
            languages: vec!["en".to_owned()],
            held: false,
        };
        let core = Core::new(
            config,
            host.clone(),
            host.clone(),
            host.clone(),
            host.clone(),
            host.clone(),
            host.clone(),
            host.clone(),
            host,
        )
        .expect("the core starts");
        let send = |event: Json| core.send(event.to_string()).expect("the core takes it");
        send(json!({ "type": "displaysChanged", "value": [display] }));
        core.load_dev(manifest, bundle, None, HashMap::new())
            .expect("the manifest is valid");
        // Expanded, as a click on the notch opens it: only visible slots are rendered.
        for kind in [
            json!({ "type": "enter" }),
            json!({ "type": "click", "value": { "x": 0, "y": 0 } }),
        ] {
            send(json!({ "type": "pointer", "value": { "display": DISPLAY, "kind": kind } }));
        }
        let mut shown = next(&frames, "");
        let paced = presses(&send, &frames, &mut shown, true);
        // Back to back, as an animation's frames come: each waits for its slot of the 60 fps limit.
        let unpaced = presses(&send, &frames, &mut shown, false);
        let paced_ok = report("core_event_to_frame", paced, &[(99, BUDGET)]);
        let unpaced_ok = report(
            "frame_to_frame",
            unpaced,
            &[(50, MEDIAN_INTERVAL), (99, INTERVAL_P99)],
        );
        let report_only =
            gates::pacing_report_only(std::env::var(gates::PACING_REPORT_ONLY).ok().as_deref());
        if report_only {
            println!("frame_to_frame is report-only here: a CI VM paces frames without a display");
        }
        if gates::passed(paced_ok, unpaced_ok, report_only) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    /// Times [`SAMPLES`] presses after [`WARM_UP`] ones. Paced, from `Core::send` to the new frame,
    /// each sent [`PACE`] after the last frame; unpaced, from frame to frame, each sent as soon as
    /// the last frame arrived.
    fn presses(
        send: &dyn Fn(Json),
        frames: &Receiver<(Instant, Json)>,
        shown: &mut (Instant, (u64, String, String)),
        paced: bool,
    ) -> Vec<Duration> {
        (0..WARM_UP + SAMPLES)
            .map(|_| {
                let (last, (revision, handler, label)) = shown.clone();
                let value = json!({ "revision": revision, "handler": handler, "value": null });
                if paced {
                    // Spaced as a person presses, so the 60 fps frame limit (§10.2) holds none back.
                    thread::sleep((last + PACE).saturating_duration_since(Instant::now()));
                }
                let sent = Instant::now();
                send(json!({ "type": "uiEvent", "value": value }));
                *shown = next(frames, &label);
                shown.0 - if paced { sent } else { last }
            })
            .skip(WARM_UP)
            .collect()
    }

    /// Prints the percentiles of `samples` and whether each gated percentile is under its budget.
    fn report(name: &str, mut samples: Vec<Duration>, gates: &[(usize, Duration)]) -> bool {
        samples.sort_unstable();
        let budgets: Vec<_> = gates
            .iter()
            .map(|(p, budget)| format!("p{p} < {budget:?}"))
            .collect();
        println!(
            "{name} ({SAMPLES} presses): p50 {:?}, p90 {:?}, p99 {:?}, max {:?} (budget: {})",
            percentile(&samples, 50),
            percentile(&samples, 90),
            percentile(&samples, 99),
            samples[SAMPLES - 1],
            budgets.join(", "),
        );
        gates.iter().fold(true, |ok, &(p, budget)| {
            let under = percentile(&samples, p) < budget;
            if !under {
                eprintln!("{name}: the p{p} is over its spec §20 budget");
            }
            ok && under
        })
    }
}
