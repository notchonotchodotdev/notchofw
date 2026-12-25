//! SDK runtime parity (T-714): the real SDK, bundled into a plugin with Bun, runs in this sandbox
//! as it does under Node. Both run `packages/sdk/test/parity/steps.json` against the same bundle,
//! and must send the same frames and host calls and answer the same.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use notcho_protocol::bridge::HostError;
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use notcho_sandbox::{JobError, Load, Outbound, QuickJsEngine, ScriptEngine};
use serde_json::{Value as Json, json};

const WITHIN: Duration = Duration::from_secs(60);

/// What the sandbox sends the test: a message, or a call's answer.
enum Event {
    Sent(Outbound),
    Answer(Result<Json, JobError>),
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn parity_dir() -> PathBuf {
    repo().join("packages/sdk/test/parity")
}

/// Runs `command` and returns its stdout, failing the test with its output when it fails.
fn run(command: &mut Command) -> String {
    let output = command.output().expect("the tool is on PATH");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    assert!(
        output.status.success(),
        "{command:?} failed:\n{}{}",
        text(&output.stdout),
        text(&output.stderr)
    );
    text(&output.stdout)
}

/// Bundles the parity plugin with the SDK into one ES module, as `notcho build` does, in a folder
/// whose path has spaces.
fn bundle() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("notcho sdk parity {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let out = dir.join("plugin bundle.js");
    run(Command::new("bun")
        .current_dir(repo())
        .args([
            "build",
            "--format",
            "esm",
            "--target",
            "browser",
            "--outfile",
        ])
        .arg(&out)
        .arg(parity_dir().join("plugin.tsx")));
    out
}

/// The `dispatch` event that presses the button labelled `label` in `frame`.
fn press(frame: &Json, label: &str) -> Json {
    fn find<'a>(node: &'a Json, label: &str) -> Option<&'a Json> {
        if node["type"] == "Button" && node["props"]["label"] == label {
            return Some(&node["handlers"]["onPress"]);
        }
        node["children"]
            .as_array()?
            .iter()
            .find_map(|child| find(child, label))
    }
    let handler = find(&frame["slots"]["expanded"], label)
        .cloned()
        .unwrap_or_default();
    json!({ "revision": frame["revision"], "handler": handler, "value": null })
}

/// What the test has seen of the sandbox: its events, the host calls waiting for a reply, and the
/// last frame (whose buttons the steps press).
struct Seen {
    events: mpsc::Receiver<Event>,
    waiting: VecDeque<RequestId>,
    last_frame: Json,
}

impl Seen {
    /// The next event; a message is recorded and comes back as `node-host.ts` writes it.
    fn next(&mut self) -> Result<Json, Result<Json, JobError>> {
        match self
            .events
            .recv_timeout(WITHIN)
            .expect("the sandbox answers or sends")
        {
            Event::Sent(Outbound::Render { frame, .. }) => {
                self.last_frame = frame.clone();
                Ok(json!({ "render": frame }))
            }
            Event::Sent(Outbound::Call { id, api, args }) => {
                self.waiting.push_back(id);
                Ok(json!({ "call": api, "args": args }))
            }
            Event::Sent(Outbound::Failed(error)) => panic!("the plugin failed: {error:?}"),
            Event::Answer(outcome) => Err(outcome),
        }
    }
}

/// Runs the steps in QuickJS and returns what each got, in `node-host.ts`'s format.
fn in_quickjs(bundle: &str, steps: &[Json]) -> Json {
    let (tx, events) = mpsc::channel();
    let (done, loaded) = mpsc::channel();
    let load = Load {
        plugin: "dev.notcho.parity".to_owned(),
        bundle: bundle.to_owned(),
        declared: vec![Permission::ClipboardWrite],
        source_map: None,
    };
    let outbox = tx.clone();
    let sandbox = QuickJsEngine::new().start(
        load,
        Box::new(move |outcome| _ = done.send(outcome)),
        Box::new(move |message| _ = outbox.send(Event::Sent(message))),
    );
    assert_eq!(loaded.recv_timeout(WITHIN).expect("loads"), Ok(()));

    let mut seen = Seen {
        events,
        waiting: VecDeque::new(),
        last_frame: Json::Null,
    };
    let mut transcript = Vec::new();
    for step in steps {
        let call = match (&step["call"], &step["press"]) {
            (Json::String(method), _) => Some((
                method.clone(),
                step["args"].as_array().cloned().unwrap_or_default(),
            )),
            (_, Json::String(label)) => {
                Some(("dispatch".to_owned(), vec![press(&seen.last_frame, label)]))
            }
            _ => None,
        };
        if let Some((method, args)) = call {
            let answers = tx.clone();
            sandbox.call(
                method,
                args,
                Box::new(move |outcome| _ = answers.send(Event::Answer(outcome))),
            );
            let mut sent = Vec::new();
            let answer = loop {
                match seen.next() {
                    Ok(message) => sent.push(message),
                    Err(outcome) => break outcome.expect("the call succeeds"),
                }
            };
            transcript.push(json!({ "answer": answer, "sent": sent }));
        } else if let Some(count) = step["wait"].as_u64() {
            let sent: Vec<Json> = (0..count)
                .map(|_| seen.next().expect("a message, not an answer"))
                .collect();
            transcript.push(json!({ "sent": sent }));
        } else {
            let reply = &step["reply"];
            let outcome = match reply.get("ok") {
                Some(value) => Ok(value.clone()),
                None => Err(serde_json::from_value::<HostError>(reply["error"].clone())
                    .expect("a host error")),
            };
            sandbox.reply(
                seen.waiting.pop_front().expect("a host call is waiting"),
                outcome,
            );
            transcript.push(json!({ "sent": [] }));
        }
    }
    Json::Array(transcript)
}

/// Every frame `transcript` holds, in order.
fn frames(transcript: &Json) -> Vec<&Json> {
    transcript
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|step| step["sent"].as_array().into_iter().flatten())
        .filter_map(|sent| sent.get("render"))
        .collect()
}

/// How deep `node`'s tree is; a root alone is depth 1, as the core counts (spec §10.2).
fn depth(node: &Json) -> usize {
    1 + node["children"]
        .as_array()
        .into_iter()
        .flatten()
        .map(depth)
        .max()
        .unwrap_or(0)
}

#[test]
fn the_sdk_runs_in_quickjs_as_it_does_under_node() {
    let bundle_path = bundle();
    let steps_path = parity_dir().join("steps.json");
    let steps: Vec<Json> =
        serde_json::from_str(&std::fs::read_to_string(&steps_path).expect("steps")).expect("JSON");
    let bundle = std::fs::read_to_string(&bundle_path).expect("bundle");

    let quickjs = in_quickjs(&bundle, &steps);
    let node: Json = serde_json::from_str(&run(Command::new("node")
        .arg(parity_dir().join("node-host.ts"))
        .arg(&bundle_path)
        .arg(&steps_path)))
    .expect("node-host prints JSON");
    _ = std::fs::remove_dir_all(bundle_path.parent().expect("temp dir"));

    assert_eq!(quickjs, node);
    let frames = frames(&quickjs);
    let expanded = |frame: &Json| frame["slots"]["expanded"].clone();
    let status = |frame: &Json| expanded(frame)["children"][0]["props"]["value"].clone();
    // The first frame, the timer's, one per event (both states set together make one), one per
    // reply, the notch state's and the deeper tree's; then, remounted, a fresh one and its timer's.
    // A newer core's load info fields, state and call (future-host.json) add none.
    assert_eq!(frames.len(), 11);
    // useReducer (with init) gives its state through a context provider; outside it, the default.
    let tally = |frame: &Json| {
        let labels = &expanded(frame)["children"][6]["children"];
        (
            labels[1]["props"]["value"].clone(),
            labels[2]["props"]["value"].clone(),
        )
    };
    assert_eq!(tally(frames[3]), (json!("tally 10"), json!("no provider")));
    assert_eq!(tally(frames[4]), (json!("tally 15"), json!("no provider")));
    // memo: a consumer renders again when its provider's value changes, a component with no props
    // once per mount however often its parent renders.
    let memoized = |frame: &Json| {
        let labels = &expanded(frame)["children"][6]["children"];
        (
            labels[3]["props"]["value"].clone(),
            labels[4]["props"]["value"].clone(),
        )
    };
    assert_eq!(
        memoized(frames[3]),
        (json!("tally 10"), json!("memo renders 1"))
    );
    assert_eq!(
        memoized(frames[8]),
        (json!("tally 15"), json!("memo renders 1"))
    );
    assert_eq!(memoized(frames[9]).1, json!("memo renders 2"));
    assert_eq!(
        status(frames[7]),
        "dev.notcho.parity macos app macOS true 1.0.0 haptics true; clicks 1; a 1 b 1; ticked true; copied PermissionDeniedError true; compact"
    );
    // The deepest tree the core accepts, then about twice as deep; each level is a component and a node.
    assert_eq!(depth(&expanded(frames[0])), 32);
    assert_eq!(depth(&expanded(frames[8])), 60);
    // A remount starts the slot's state afresh; stores and the notch state outlive it.
    assert_eq!(
        status(frames[9]),
        "dev.notcho.parity macos app macOS true 1.0.0 haptics true; clicks 1; a 0 b 0; ticked false; copied not yet; compact"
    );
}
