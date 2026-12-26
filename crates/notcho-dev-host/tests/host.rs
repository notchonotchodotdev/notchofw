//! The dev host (T-1204): `notcho dev` sends `dev.load` lines; each is side-loaded into the real
//! core with every permission its manifest declares granted, or hot-reloaded when its id is loaded
//! already, and answered. Runs on the fake engine; the binary's tests run the real sandbox.

use std::io::{self, BufReader, Cursor, Write};
use std::net::TcpStream;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use notcho_core::clock::SystemClock;
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::sandbox::{
    Done, FakeEngine, FakeJob, JobError, Load, Outbound, Outbox, Sandbox, ScriptEngine,
};
use notcho_dev_host::{Answers, DevHost, Options, TabLogger};
use notcho_protocol::bridge::{HostApi, HostErrorName};
use notcho_protocol::event::RequestId;
use serde_json::{Value as Json, json};
use tempfile::TempDir;
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

const PLUGIN: &str = "com.example.focus";

fn manifest(permissions: Json) -> Json {
    json!({
        "schemaVersion": 1, "id": PLUGIN, "name": "Focus", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" }, "permissions": permissions,
    })
}

fn load(id: &str, manifest: &Json) -> String {
    let payload = json!({ "manifest": manifest, "bundle": "export default {}", "sourceMap": "{}" });
    format!(
        "{}\n",
        json!({ "v": 1, "id": id, "type": "dev.load", "payload": payload })
    )
}

struct Started<E = FakeEngine> {
    host: DevHost,
    answers: Arc<Mutex<Vec<Json>>>,
    engine: E,
    _ui: TempDir,
}

fn start() -> Started {
    start_on(FakeEngine::default())
}

fn start_on<E: ScriptEngine + Clone + 'static>(engine: E) -> Started<E> {
    let ui = TempDir::new().unwrap();
    let answers = Arc::new(Mutex::new(Vec::new()));
    let sink = answers.clone();
    let answer: Answers = Arc::new(move |line: String| {
        sink.lock()
            .unwrap()
            .push(serde_json::from_str(&line).unwrap());
    });
    let options = Options {
        ui: ui.path().to_owned(),
        port: 0,
        token: "0123456789abcdef0123456789abcdef".to_owned(),
    };
    let logger = Arc::new(TabLogger::new(
        Arc::new(CapturingLogger::new(Level::Debug)),
        Arc::new(SystemClock),
    ));
    let host = DevHost::start(options, Arc::new(engine.clone()), None, answer, logger).unwrap();
    Started {
        host,
        answers,
        engine,
        _ui: ui,
    }
}

fn wait_until<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(found) = found() {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn loads(engine: &FakeEngine) -> Vec<notcho_core::sandbox::Load> {
    engine
        .jobs()
        .into_iter()
        .filter_map(|job| match job {
            FakeJob::Load(load) => Some(load),
            _ => None,
        })
        .collect()
}

/// Serves `input` on a thread of its own; returns once it has ended.
fn serve(host: DevHost, input: String) {
    let code = thread::spawn(move || host.serve(Cursor::new(input)))
        .join()
        .unwrap();
    assert_eq!(code, ExitCode::SUCCESS);
}

#[test]
fn ready_names_the_url_port_and_token() {
    let Started { host, .. } = start();
    let ready: Json = serde_json::from_str(&host.ready()).unwrap();
    assert_eq!(ready["type"], "dev.ready");
    let port = ready["payload"]["port"].as_u64().unwrap();
    assert_ne!(port, 0);
    assert_eq!(
        ready["payload"]["token"],
        "0123456789abcdef0123456789abcdef"
    );
    assert_eq!(
        ready["payload"]["url"],
        format!("http://127.0.0.1:{port}/?token=0123456789abcdef0123456789abcdef")
    );
}

#[test]
fn a_load_side_loads_the_plugin_and_answers_it() {
    let Started {
        host,
        answers,
        engine,
        ..
    } = start();
    serve(host, load("1", &manifest(json!([]))));
    // Input ended, so the core shut down after handling what was queued.
    assert_eq!(
        *answers.lock().unwrap(),
        [json!({ "v": 1, "type": "dev.load", "id": "1", "payload": null })]
    );
    let loaded = loads(&engine);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].plugin, PLUGIN);
    assert_eq!(loaded[0].source_map.as_deref(), Some("{}"));
}

#[test]
fn a_second_load_of_the_same_id_hot_reloads_it() {
    let Started {
        host,
        answers,
        engine,
        ..
    } = start();
    let manifest = manifest(json!([]));
    // The input stays open until the reload is seen: it starts once the first copy has unloaded.
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    writer
        .write_all((load("1", &manifest) + &load("2", &manifest)).as_bytes())
        .unwrap();
    wait_until("the reload", || (loads(&engine).len() == 2).then_some(()));
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
    let ids: Vec<_> = answers
        .lock()
        .unwrap()
        .iter()
        .map(|a| a["id"].clone())
        .collect();
    assert_eq!(ids, [json!("1"), json!("2")]);
    assert!(
        answers
            .lock()
            .unwrap()
            .iter()
            .all(|a| a["type"] == "dev.load")
    );
}

#[test]
fn every_declared_permission_is_granted() {
    let Started { host, engine, .. } = start();
    let input = load("1", &manifest(json!(["clipboard.write"])));
    // The input stays open while the plugin runs, as the CLI's pipe does.
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    writer.write_all(input.as_bytes()).unwrap();
    wait_until("the load", || (!loads(&engine).is_empty()).then_some(()));
    wait_until("onLoad", || {
        engine
            .jobs()
            .iter()
            .any(|j| matches!(j, FakeJob::Call(m, _) if m == "onLoad"))
            .then_some(())
    });
    engine.send(Outbound::Call {
        id: RequestId(7),
        api: HostApi::ClipboardWriteText,
        args: json!("copied"),
    });
    let reply = wait_until("the reply", || {
        engine.jobs().into_iter().find_map(|job| match job {
            FakeJob::Reply(RequestId(7), result) => Some(result),
            _ => None,
        })
    });
    // Granted, so the call passes the permission check and stops only at the gesture check.
    let refused = reply.unwrap_err();
    assert_eq!(
        refused.name,
        HostErrorName::GestureRequiredError,
        "{refused:?}"
    );
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

#[test]
fn a_refused_load_is_answered_with_why() {
    let Started { host, answers, .. } = start();
    let mut bad = manifest(json!([]));
    bad["version"] = json!("one");
    serve(host, load("9", &bad));
    let answers = answers.lock().unwrap();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["type"], "error");
    assert_eq!(answers[0]["payload"]["code"], "load-refused");
    assert_eq!(answers[0]["payload"]["requestId"], "9");
    assert!(
        answers[0]["payload"]["message"]
            .as_str()
            .unwrap()
            .contains("version"),
        "{answers:?}"
    );
}

#[test]
fn requests_that_are_not_loads_are_answered_with_an_error_and_reading_goes_on() {
    let Started {
        host,
        answers,
        engine,
        ..
    } = start();
    let input = [
        "nope".to_owned(),
        r#"{"v":1,"type":"hello","payload":{"versions":[1]}}"#.to_owned(),
        r#"{"v":1,"type":"dev.unknown"}"#.to_owned(),
        r#"{"v":1,"id":"2","type":"dev.unknown"}"#.to_owned(),
        r#"{"v":1,"id":"0","type":"cancel","payload":null}"#.to_owned(),
        r#"{"v":1,"id":"1","type":"hello","payload":{"versions":[1]}}"#.to_owned(),
        r#"{"v":1,"id":"3","type":"dev.load","payload":{"bundle":1}}"#.to_owned(),
        String::new(),
        "\r".to_owned(),
        load("4", &manifest(json!([]))),
    ]
    .join("\n");
    serve(host, input);
    let answers = answers.lock().unwrap();
    let codes: Vec<_> = answers
        .iter()
        .map(|a| a["payload"]["code"].clone())
        .collect();
    assert_eq!(
        codes,
        [
            json!("malformed"),
            json!("unknown-type"),
            json!("unserved-type"),
            json!("invalid-payload"),
            Json::Null
        ]
    );
    // Messages without an id, and `cancel`, wait for no answer, so they get none.
    assert_eq!(answers[1]["payload"]["requestId"], "2");
    assert_eq!(answers[2]["payload"]["requestId"], "1");
    assert_eq!(
        answers[2]["payload"]["message"],
        "this side doesn't serve `hello` requests"
    );
    assert_eq!(answers[3]["payload"]["requestId"], "3");
    assert_eq!(answers[4]["id"], "4");
    assert_eq!(loads(&engine).len(), 1);
}

#[test]
fn logs_from_info_up_go_to_the_terminal_one_line_each() {
    use notcho_core::log::{Logger, Record};
    use notcho_dev_host::LineLogger;
    let logger = LineLogger::new(Vec::new());
    for (level, plugin) in [
        (Level::Debug, None),
        (Level::Info, None),
        (Level::Warn, Some(PLUGIN)),
        (Level::Error, Some(PLUGIN)),
    ] {
        logger.log(&Record {
            level,
            plugin,
            message: "said",
            fields: &[],
        });
    }
    let written = String::from_utf8(logger.into_inner()).unwrap();
    assert_eq!(
        written,
        format!("info: said\nwarn [{PLUGIN}]: said\nerror [{PLUGIN}]: said\n")
    );
}

fn parse(args: &[&str]) -> Result<Options, String> {
    Options::parse(args.iter().map(|&a| a.to_owned()), None)
}

#[test]
fn the_command_line_names_the_ui_and_may_name_the_port_and_the_environment_the_token() {
    let token = "0123456789abcdefABCDEF0123456789";
    let args = ["--port", "4321", "--ui", "the ui"].map(str::to_owned);
    let options = Options::parse(args, Some(token.to_owned())).unwrap();
    assert_eq!(
        options,
        Options {
            ui: "the ui".into(),
            port: 4321,
            token: token.to_owned()
        }
    );
    let fresh = parse(&["--ui", "ui"]).unwrap();
    assert_eq!((fresh.port, fresh.token.len()), (0, 32));
}

#[test]
fn a_wrong_command_line_says_what_is_wrong() {
    for token in [
        "0123456789abcdef0123456789abcde",
        "0123456789abcdef0123456789abcdeg",
        "",
    ] {
        assert_eq!(
            Options::parse(["--ui", "ui"].map(str::to_owned), Some(token.to_owned())),
            Err("NOTCHO_DEV_TOKEN takes 32 hex digits".to_owned()),
            "{token:?}"
        );
    }
    for (args, why) in [
        (
            &["--ui", "ui", "--token", "0123456789abcdef0123456789abcdef"][..],
            "unknown argument \"--token\"",
        ),
        (
            &["--ui", "ui", "--port", "70000"],
            "--port takes a port number, not \"70000\"",
        ),
        (&["--ui"], "--ui needs a value"),
        (&["--ui", "ui", "--port"], "--port needs a value"),
        (
            &["--ui", "ui", "--verbose"],
            "unknown argument \"--verbose\"",
        ),
        (&[], "--ui <folder> is needed: the built simulator UI"),
    ] {
        assert_eq!(parse(args), Err(why.to_owned()), "{args:?}");
    }
}

/// Crashes the core's logic on every load.
#[derive(Clone)]
struct Crashing;

impl ScriptEngine for Crashing {
    fn start(&self, _: Load, _: Done, _: Outbox) -> Box<dyn Sandbox> {
        panic!("boom in the engine");
    }
}

#[test]
fn once_the_core_stops_for_good_serving_ends_with_a_failure() {
    let Started { host, .. } = start_on(Crashing);
    let manifest = manifest(json!([]));
    // The input stays open, as the CLI's pipe does: only the stopped core can end serving.
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    // Each load crashes the core; the fourth within a minute stops it, and the next is refused.
    let mut id = 0;
    wait_until("serving to end", || {
        id += 1;
        // Fails once serving has ended and dropped the reader.
        _ = writer.write_all(load(&id.to_string(), &manifest).as_bytes());
        thread::sleep(Duration::from_millis(20));
        serving.is_finished().then_some(())
    });
    assert_eq!(serving.join().unwrap(), ExitCode::FAILURE);
}

// ---- the tab hears of loads and unloads (T-1821c) ----------------------------------------------

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// Opens a tab on the host's devserver, once it is drawn into: its first frame has come.
fn tab(host: &DevHost) -> Socket {
    let ready: Json = serde_json::from_str(&host.ready()).unwrap();
    let url = ready["payload"]["url"].as_str().unwrap();
    let port = ready["payload"]["port"].as_u64().unwrap();
    let mut request = url
        .replace("http://", "ws://")
        .replace("/?", "/ws?")
        .into_client_request()
        .unwrap();
    let origin = format!("http://127.0.0.1:{port}").parse().unwrap();
    request.headers_mut().insert("Origin", origin);
    let (mut socket, _) = tungstenite::connect(request).unwrap();
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        // Only so a missing message fails the test rather than hanging it.
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
    }
    while next(&mut socket)["type"] != "state.frame" {}
    socket
}

fn next(socket: &mut Socket) -> Json {
    loop {
        if let Message::Text(text) = socket.read().unwrap() {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

/// The next `plugin.loaded` or `plugin.unloaded`, as its type and payload.
fn next_plugin_message(socket: &mut Socket) -> (String, Json) {
    // The picture is sent again every second, so a missing message would never time a read out.
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        let message = next(socket);
        let kind = message["type"].as_str().unwrap();
        if kind == "plugin.loaded" || kind == "plugin.unloaded" {
            return (kind.to_owned(), message["payload"].clone());
        }
    }
    panic!("no plugin.loaded or plugin.unloaded came");
}

fn loaded(plugin: &str) -> (String, Json) {
    let payload = json!({ "plugin": plugin, "version": "1.0.0" });
    ("plugin.loaded".to_owned(), payload)
}

fn unloaded(plugin: &str) -> (String, Json) {
    ("plugin.unloaded".to_owned(), json!({ "plugin": plugin }))
}

fn manifest_of(id: &str) -> Json {
    let mut manifest = manifest(json!([]));
    manifest["id"] = json!(id);
    manifest
}

#[test]
fn the_tab_hears_when_a_plugin_loads_and_when_a_reload_starts_it_afresh() {
    let Started { host, .. } = start();
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    let manifest = manifest(json!([]));
    writer.write_all(load("1", &manifest).as_bytes()).unwrap();
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    writer.write_all(load("2", &manifest).as_bytes()).unwrap();
    let (unloaded_now, reloaded) = (next_plugin_message(&mut tab), next_plugin_message(&mut tab));
    assert_eq!((unloaded_now, reloaded), (unloaded(PLUGIN), loaded(PLUGIN)));
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

#[test]
fn a_plugin_whose_load_fails_is_never_announced() {
    let failing = FakeEngine::new([Err(JobError::Threw("boom".into()))]);
    let Started { host, .. } = start_on(failing);
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    let input = load("1", &manifest_of("com.example.broken")) + &load("2", &manifest_of(PLUGIN));
    writer.write_all(input.as_bytes()).unwrap();
    // The broken plugin's failure is handled before the next load, which comes first.
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

// ---- side-loaded plugins come back after a core crash (T-821a) ---------------------------------

const CRASHER: &str = "com.example.crash";

/// Crashes the core's logic on loading [`CRASHER`], and on every start after the first `ok`;
/// other starts go to the fake.
#[derive(Clone)]
struct CrashOn {
    fake: FakeEngine,
    started: Arc<AtomicUsize>,
    ok: usize,
}

impl CrashOn {
    fn crasher() -> Self {
        Self::after(usize::MAX)
    }

    fn after(ok: usize) -> Self {
        let (fake, started) = (FakeEngine::default(), Arc::default());
        Self { fake, started, ok }
    }
}

impl ScriptEngine for CrashOn {
    fn start(&self, load: Load, loaded: Done, outbox: Outbox) -> Box<dyn Sandbox> {
        let started = self.started.fetch_add(1, Ordering::Relaxed);
        if load.plugin == CRASHER || started >= self.ok {
            panic!("boom in the engine");
        }
        self.fake.start(load, loaded, outbox)
    }
}

fn load_bundle(id: &str, manifest: &Json, bundle: &str) -> String {
    let payload = json!({ "manifest": manifest, "bundle": bundle });
    format!(
        "{}\n",
        json!({ "v": 1, "id": id, "type": "dev.load", "payload": payload })
    )
}

fn bundles(engine: &FakeEngine) -> Vec<(String, String)> {
    loads(engine)
        .into_iter()
        .map(|load| (load.plugin, load.bundle))
        .collect()
}

#[test]
fn after_a_core_crash_the_side_loaded_plugins_load_again_and_the_tab_hears_it() {
    let Started { host, engine, .. } = start_on(CrashOn::crasher());
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    writer
        .write_all(load("1", &manifest(json!([]))).as_bytes())
        .unwrap();
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    writer
        .write_all(load("2", &manifest_of(CRASHER)).as_bytes())
        .unwrap();
    // The rebuilt core starts empty, then loads the plugin again; the one that crashed it, never.
    assert_eq!(next_plugin_message(&mut tab), unloaded(PLUGIN));
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    let fake = &engine.fake;
    assert_eq!(loads(fake).iter().filter(|l| l.plugin == PLUGIN).count(), 2);
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
    assert!(loads(fake).iter().all(|l| l.plugin == PLUGIN));
}

#[test]
fn a_load_racing_the_rebuild_replaces_the_replayed_copy_and_is_what_comes_back_next_time() {
    let Started { host, engine, .. } = start_on(CrashOn::crasher());
    let manifest = manifest(json!([]));
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    // Queued together: the second copy's load waits behind the crash and the rebuild.
    let input = load_bundle("1", &manifest, "v1")
        + &load("2", &manifest_of(CRASHER))
        + &load_bundle("3", &manifest, "v2");
    writer.write_all(input.as_bytes()).unwrap();
    let fake = &engine.fake;
    let copy = |bundle: &str| (PLUGIN.to_owned(), bundle.to_owned());
    wait_until("the reload", || (loads(fake).len() == 3).then_some(()));
    assert_eq!(bundles(fake), [copy("v1"), copy("v1"), copy("v2")]);
    writer
        .write_all(load("4", &manifest_of(CRASHER)).as_bytes())
        .unwrap();
    wait_until("the replay", || (loads(fake).len() == 4).then_some(()));
    assert_eq!(bundles(fake)[3], copy("v2"));
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

#[test]
fn a_replayed_plugin_that_crashes_the_core_each_time_stops_it_and_serving_fails() {
    // The first start runs; the reload's crashes the core, and so does every replay after it.
    let Started { host, engine, .. } = start_on(CrashOn::after(1));
    let manifest = manifest(json!([]));
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    writer.write_all(load("1", &manifest).as_bytes()).unwrap();
    wait_until("the load", || {
        (!loads(&engine.fake).is_empty()).then_some(())
    });
    writer.write_all(load("2", &manifest).as_bytes()).unwrap();
    // The fourth crash within a minute stops the core, and the next load ends serving.
    wait_until("the core to stop", || {
        (engine.started.load(Ordering::Relaxed) >= 5).then_some(())
    });
    let mut id = 2;
    wait_until("serving to end", || {
        id += 1;
        // Fails once serving has ended and dropped the reader.
        _ = writer.write_all(load(&id.to_string(), &manifest_of("com.example.other")).as_bytes());
        thread::sleep(Duration::from_millis(20));
        serving.is_finished().then_some(())
    });
    assert_eq!(serving.join().unwrap(), ExitCode::FAILURE);
}

// ---- package images on the dev connection (T-807m) ----------------------------------------------

/// A 1 × 1 PNG, in base64.
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn load_with_assets(id: &str, assets: &Json) -> String {
    let payload = json!({
        "manifest": manifest(json!([])), "bundle": "export default {}", "assets": assets,
    });
    format!(
        "{}\n",
        json!({ "v": 1, "id": id, "type": "dev.load", "payload": payload })
    )
}

#[test]
fn a_loads_package_images_reach_the_tab() {
    let Started { host, engine, .. } = start();
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    let assets = json!({ "assets/cover.png": PIXEL });
    writer
        .write_all(load_with_assets("1", &assets).as_bytes())
        .unwrap();
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    let image = json!({ "type": "Image", "props": { "src": "assets/cover.png" } });
    engine.send(Outbound::render(
        json!({ "revision": 1, "slots": { "expanded": image } }),
    ));
    let ready = loop {
        let message = next(&mut tab);
        if message["type"] == "image.ready" {
            break message["payload"].clone();
        }
    };
    assert_eq!(ready["src"], "assets/cover.png");
    assert_eq!(
        (ready["width"].clone(), ready["height"].clone()),
        (json!(1), json!(1))
    );
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

#[test]
fn a_load_over_4_mb_of_images_is_taken() {
    let Started {
        host,
        answers,
        engine,
        ..
    } = start();
    // 6 MiB of base64: 4.5 MiB of image bytes, over §14.2's 4 MB for other messages.
    let big = "AAAA".repeat(6 * 1024 * 1024 / 4);
    serve(
        host,
        load_with_assets("1", &json!({ "assets/big.png": big })),
    );
    let answers = answers.lock().unwrap();
    assert_eq!(
        answers[0]["type"], "dev.load",
        "{:?}",
        answers[0]["payload"]
    );
    assert_eq!(loads(&engine).len(), 1);
}

#[test]
fn assets_that_are_not_base64_or_a_package_cant_hold_are_refused() {
    let Started {
        host,
        answers,
        engine,
        ..
    } = start();
    let input = [
        load_with_assets("1", &json!({ "assets/a.png": "not base64!" })),
        load_with_assets("2", &json!({ "assets/notes.txt": PIXEL })),
    ]
    .concat();
    serve(host, input);
    let answers = answers.lock().unwrap();
    assert_eq!(answers[0]["payload"]["code"], "invalid-payload");
    assert_eq!(answers[0]["payload"]["requestId"], "1");
    assert_eq!(answers[1]["payload"]["code"], "load-refused");
    let why = answers[1]["payload"]["message"].as_str().unwrap();
    assert!(why.contains("assets/notes.txt"), "{why}");
    assert!(loads(&engine).is_empty());
}

#[test]
fn a_notice_line_reaches_the_tab_unanswered_and_a_malformed_one_is_refused() {
    let Started { host, answers, .. } = start();
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    let payload = json!({ "severity": "error", "plugin": PLUGIN, "message": "didn't build\nsrc/index.tsx:1:1: error" });
    let notice = json!({ "v": 1, "type": "host.notice", "payload": payload });
    let bad = json!({ "v": 1, "type": "host.notice", "payload": { "severity": "loud" } });
    writer
        .write_all(format!("{bad}\n{notice}\n").as_bytes())
        .unwrap();
    let heard = loop {
        let message = next(&mut tab);
        if message["type"] == "host.notice" {
            break message["payload"].clone();
        }
    };
    assert_eq!(heard, payload);
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
    let answers = answers.lock().unwrap();
    let [refused] = answers.as_slice() else {
        panic!("only the malformed notice is answered: {answers:?}");
    };
    assert_eq!(refused["payload"]["code"], "invalid-payload");
}

#[test]
fn a_reload_whose_manifest_declares_more_grants_it_to_the_new_copy() {
    let Started { host, engine, .. } = start();
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    let granted = |count: usize| {
        wait_until("onLoad", || {
            let infos: Vec<_> = engine
                .jobs()
                .into_iter()
                .filter_map(|job| match job {
                    FakeJob::Call(method, args) if method == "onLoad" => {
                        Some(args[0]["granted"].clone())
                    }
                    _ => None,
                })
                .collect();
            (infos.len() == count).then_some(infos)
        })
    };
    writer
        .write_all(load("1", &manifest(json!([]))).as_bytes())
        .unwrap();
    granted(1);
    writer
        .write_all(load("2", &manifest(json!(["clipboard.write"]))).as_bytes())
        .unwrap();
    assert_eq!(granted(2), [json!([]), json!(["clipboard.write"])]);
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

/// What a tab sends, as an envelope.
fn send(tab: &mut Socket, kind: &str, payload: Json) {
    let text = json!({ "v": 1, "type": kind, "payload": payload }).to_string();
    tab.send(Message::text(text)).unwrap();
}

/// Whether a state frame for `display` comes within 20 s.
fn a_state_frame_for(tab: &mut Socket, display: &str) -> bool {
    // The picture is sent again every second, so a missing frame would never time a read out.
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        let message = next(tab);
        if message["type"] == "state.frame" && message["payload"]["display"] == display {
            return true;
        }
    }
    false
}

#[test]
fn the_tab_s_display_choice_reaches_the_core_all_displays_including_one_without_a_notch() {
    let Started { host, .. } = start();
    let mut tab = tab(&host);
    let laptop = json!({
        "id": "display-1", "bounds": { "x": 0, "y": 0, "width": 1512, "height": 982 },
        "scale": 2, "notch": { "x": 662, "y": 0, "width": 188, "height": 32 },
        "menuBarHeight": 37, "isBuiltin": true,
    });
    let plain = json!({
        "id": "display-2", "bounds": { "x": 1512, "y": 0, "width": 2560, "height": 1440 },
        "scale": 2, "notch": null, "menuBarHeight": 24, "isBuiltin": false,
    });
    send(
        &mut tab,
        "host.event",
        json!({ "type": "displaysChanged", "value": [laptop, plain] }),
    );
    send(
        &mut tab,
        "settings.set",
        json!({ "key": "display", "value": "all" }),
    );
    assert!(
        a_state_frame_for(&mut tab, "display-2"),
        "the display without a notch gets one too"
    );
}

// ---- permission toggles (T-1106a) ----------------------------------------------------------------

/// The next `plugin.permissions`' payload.
fn next_permissions(tab: &mut Socket) -> Json {
    loop {
        let message = next(tab);
        if message["type"] == "plugin.permissions" {
            return message["payload"].clone();
        }
    }
}

#[test]
fn the_tab_sees_a_plugin_s_grants_and_a_toggle_changes_them_within_what_it_declares() {
    let Started { host, engine, .. } = start();
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    let declared = json!(["clipboard.write", "storage"]);
    writer
        .write_all(load("1", &manifest(declared.clone())).as_bytes())
        .unwrap();
    let all = json!({ "plugin": PLUGIN, "declared": declared, "granted": declared });
    assert_eq!(next_permissions(&mut tab), all);

    // One that isn't running changes nothing; `network` isn't declared, so it isn't granted, and
    // `clipboard.write` is toggled off.
    let gone = json!({ "plugin": "com.example.gone", "granted": [] });
    send(&mut tab, "permission.set", gone);
    let toggle = json!({ "plugin": PLUGIN, "granted": ["network", "storage"] });
    send(&mut tab, "permission.set", toggle);
    let granted = json!({ "plugin": PLUGIN, "declared": declared, "granted": ["storage"] });
    assert_eq!(next_permissions(&mut tab), granted);
    wait_until("the plugin hears it", || {
        let told = FakeJob::Call("onPermissionsChange".into(), vec![json!(["storage"])]);
        engine.jobs().contains(&told).then_some(())
    });
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

// ---- arbitration (T-1106a) ---------------------------------------------------------------------

#[test]
fn the_tab_hears_who_owns_the_compact_slots() {
    let Started { host, .. } = start();
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    writer
        .write_all(load("1", &manifest(json!([]))).as_bytes())
        .unwrap();
    let arbitration = loop {
        let message = next(&mut tab);
        if message["type"] == "arbitration" && message["payload"]["plugins"][0].is_object() {
            break message["payload"].clone();
        }
    };
    let inactive = json!({ "plugin": PLUGIN, "compact": { "type": "inactive" } });
    assert_eq!(arbitration, json!({ "plugins": [inactive] }));
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

// ---- storage editor (T-1106a) --------------------------------------------------------------------

/// The next `plugin.storage`'s payload.
fn next_storage(tab: &mut Socket) -> Json {
    loop {
        let message = next(tab);
        if message["type"] == "plugin.storage" {
            return message["payload"].clone();
        }
    }
}

/// Waits for a `plugin.storage` with `values`.
fn storage_of(tab: &mut Socket, values: &Json) {
    // The picture is sent again every second, so a missing message would never time a read out.
    let deadline = Instant::now() + Duration::from_secs(20);
    while next_storage(tab)["values"] != *values {
        assert!(Instant::now() < deadline, "no plugin.storage with {values}");
    }
}

/// The load info each copy of the plugin was handed, in order.
fn on_loads(engine: &FakeEngine) -> Vec<Json> {
    let infos = engine.jobs().into_iter().filter_map(|job| match job {
        FakeJob::Call(method, args) if method == "onLoad" => Some(args[0].clone()),
        _ => None,
    });
    infos.collect()
}

/// Waits for the `count`th copy of the plugin to load, and gives the storage it loaded with.
fn loaded_storage(engine: &FakeEngine, count: usize) -> Json {
    let info = wait_until("the reload", || on_loads(engine).get(count - 1).cloned());
    info["storage"]["values"].clone()
}

#[test]
fn a_storage_edit_reloads_the_plugin_which_loads_with_the_new_values() {
    let Started { host, engine, .. } = start();
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    writer
        .write_all(load("1", &manifest(json!(["storage"]))).as_bytes())
        .unwrap();
    let empty = json!({ "plugin": PLUGIN, "values": {} });
    assert_eq!(next_storage(&mut tab), empty);

    // The plugin's own write reaches the tab.
    engine.send(Outbound::Call {
        id: RequestId(7),
        api: HostApi::StorageSet,
        args: json!({ "key": "count", "value": 1 }),
    });
    storage_of(&mut tab, &json!({ "count": 1 }));

    // One for a plugin that isn't running changes nothing; an edit, an added key and a deleted one
    // each reload the plugin, which loads with what is stored.
    let gone = json!({ "plugin": "com.example.gone", "key": "count", "value": "5" });
    send(&mut tab, "storage.set", gone);
    let edit = json!({ "plugin": PLUGIN, "key": "count", "value": "2" });
    send(&mut tab, "storage.set", edit);
    let edited = json!({ "count": 2 });
    assert_eq!(loaded_storage(&engine, 2), edited);
    storage_of(&mut tab, &edited);

    let add = json!({ "plugin": PLUGIN, "key": "name", "value": "{\"first\":\"Ada\"}" });
    send(&mut tab, "storage.set", add);
    let added = json!({ "count": 2, "name": { "first": "Ada" } });
    assert_eq!(loaded_storage(&engine, 3), added);
    storage_of(&mut tab, &added);

    send(
        &mut tab,
        "storage.set",
        json!({ "plugin": PLUGIN, "key": "count" }),
    );
    let deleted = json!({ "name": { "first": "Ada" } });
    assert_eq!(loaded_storage(&engine, 4), deleted);
    storage_of(&mut tab, &deleted);
    assert_eq!(on_loads(&engine).len(), 4, "each edit reloaded it once");
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

#[test]
fn a_storage_edit_that_isn_t_json_or_breaks_the_quota_is_refused_with_its_reason() {
    let Started { host, engine, .. } = start();
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    writer
        .write_all(load("1", &manifest(json!(["storage"]))).as_bytes())
        .unwrap();
    next_storage(&mut tab);

    send(
        &mut tab,
        "storage.set",
        json!({ "plugin": PLUGIN, "key": "count", "value": "{" }),
    );
    let refused = next_storage(&mut tab);
    assert_eq!(refused["values"], json!({}), "the old values stay");
    let why = refused["refused"].as_str().unwrap();
    assert!(why.starts_with("not JSON: "), "{why}");

    // A message holds at most 4 MB, so the plugin fills most of its store first.
    let half = "x".repeat(3 * 1024 * 1024);
    engine.send(Outbound::Call {
        id: RequestId(7),
        api: HostApi::StorageSet,
        args: json!({ "key": "half", "value": half }),
    });
    storage_of(&mut tab, &json!({ "half": half }));
    let big = Json::from(half.clone()).to_string();
    send(
        &mut tab,
        "storage.set",
        json!({ "plugin": PLUGIN, "key": "big", "value": big }),
    );
    let refused = next_storage(&mut tab);
    assert_eq!(refused["values"], json!({ "half": half }));
    let why = refused["refused"].as_str().unwrap();
    assert!(why.contains("over the plugin's quota"), "{why}");
    assert_eq!(on_loads(&engine).len(), 1, "nothing reloaded");
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

// ---- emulated OS (T-1221) ------------------------------------------------------------------------

/// What each copy of the plugin was told it runs as: `platform environment`.
fn platforms(engine: &FakeEngine) -> Vec<String> {
    let infos = on_loads(engine).into_iter();
    infos
        .map(|info| format!("{} {}", info["platform"], info["environment"]).replace('"', ""))
        .collect()
}

#[test]
fn plugins_run_as_this_machines_os_until_the_tab_picks_another_which_reloads_them() {
    let Started { host, engine, .. } = start_on(CrashOn::crasher());
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    writer
        .write_all(load("1", &manifest(json!([]))).as_bytes())
        .unwrap();
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    let fake = &engine.fake;
    let own = format!("{} simulator", std::env::consts::OS);
    assert_eq!(platforms(fake), std::slice::from_ref(&own));

    // The same OS again reloads nothing; another reloads the running plugin as it.
    let other = if std::env::consts::OS == "linux" {
        "windows"
    } else {
        "linux"
    };
    send(
        &mut tab,
        "platform.set",
        json!({ "platform": std::env::consts::OS }),
    );
    send(&mut tab, "platform.set", json!({ "platform": other }));
    assert_eq!(next_plugin_message(&mut tab), unloaded(PLUGIN));
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    let chosen = format!("{other} simulator");
    assert_eq!(platforms(fake), [own, chosen.clone()]);

    // A core rebuilt after a crash keeps the choice.
    writer
        .write_all(load("2", &manifest_of(CRASHER)).as_bytes())
        .unwrap();
    assert_eq!(next_plugin_message(&mut tab), unloaded(PLUGIN));
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    assert_eq!(platforms(fake)[2], chosen);
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

// ---- hot reload and hot restart (T-1225) ---------------------------------------------------------

/// The fake, except that every copy's `onUnload` answers it kept `{"count": 3}`.
#[derive(Clone, Default)]
struct Keeps {
    fake: FakeEngine,
}

struct KeepsSandbox(Box<dyn Sandbox>);

impl ScriptEngine for Keeps {
    fn start(&self, load: Load, loaded: Done, outbox: Outbox) -> Box<dyn Sandbox> {
        Box::new(KeepsSandbox(self.fake.start(load, loaded, outbox)))
    }
}

impl Sandbox for KeepsSandbox {
    fn call(&self, method: String, args: Vec<Json>, answered: notcho_core::sandbox::Answered) {
        if method == "onUnload" {
            return answered(Ok(json!({ "count": 3 })));
        }
        self.0.call(method, args, answered);
    }

    fn reply(&self, id: RequestId, outcome: Result<Json, notcho_protocol::bridge::HostError>) {
        self.0.reply(id, outcome);
    }

    fn wake(&self) {
        self.0.wake();
    }

    fn next_deadline(&self, answered: notcho_core::sandbox::NextDeadline) {
        self.0.next_deadline(answered);
    }
}

/// Waits for the `count`th copy of the plugin to load, and gives what it was handed as `stores`.
fn loaded_stores(engine: &FakeEngine, count: usize) -> Json {
    let info = wait_until("the reload", || on_loads(engine).get(count - 1).cloned());
    info.get("stores").cloned().unwrap_or(Json::Null)
}

fn load_restarting(id: &str) -> String {
    let payload =
        json!({ "manifest": manifest(json!([])), "bundle": "export default {}", "restart": true });
    format!(
        "{}\n",
        json!({ "v": 1, "id": id, "type": "dev.load", "payload": payload })
    )
}

#[test]
fn a_reload_keeps_what_the_last_copy_kept_and_a_restart_from_the_cli_or_the_tab_starts_afresh() {
    let Started {
        host,
        engine,
        answers,
        ..
    } = start_on(Keeps::default());
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    let kept = json!({ "count": 3 });
    let fake = &engine.fake;

    writer
        .write_all(load("1", &manifest(json!([]))).as_bytes())
        .unwrap();
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    assert_eq!(loaded_stores(fake, 1), Json::Null, "a first load has none");

    // The tab's Hot reload: the running plugin loads again with its latest code, keeping its state.
    send(&mut tab, "dev.reload", json!({}));
    assert_eq!(next_plugin_message(&mut tab), unloaded(PLUGIN));
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    assert_eq!(loaded_stores(fake, 2), kept);

    // Its Hot restart: the same, without the state.
    send(&mut tab, "dev.reload", json!({ "restart": true }));
    assert_eq!(next_plugin_message(&mut tab), unloaded(PLUGIN));
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    assert_eq!(loaded_stores(fake, 3), Json::Null);

    // The CLI's R: a dev.load asking for a restart, answered as any load is.
    writer.write_all(load_restarting("2").as_bytes()).unwrap();
    assert_eq!(next_plugin_message(&mut tab), unloaded(PLUGIN));
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    assert_eq!(loaded_stores(fake, 4), Json::Null);
    let answered = |id: &str| answers.lock().unwrap().iter().any(|a| a["id"] == id);
    wait_until("the restart's answer", || answered("2").then_some(()));

    // A reload after it keeps state again: the restart lasted one load.
    send(&mut tab, "dev.reload", json!({}));
    assert_eq!(next_plugin_message(&mut tab), unloaded(PLUGIN));
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    assert_eq!(loaded_stores(fake, 5), kept);
    assert_eq!(bundles(fake).len(), 5, "each loaded the latest code once");
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}

#[test]
fn a_reload_with_nothing_running_loads_nothing() {
    let Started { host, engine, .. } = start();
    let mut tab = tab(&host);
    send(&mut tab, "dev.reload", json!({ "restart": true }));
    // The picture is sent again every second; nothing about a plugin comes meanwhile.
    thread::sleep(Duration::from_millis(200));
    assert!(loads(&engine).is_empty());
    drop(host);
}

// ---- a reloaded plugin hears onExpand for its open page (T-1225b) -------------------------------

/// The hooks the fake was called with after the `count`th copy's `onLoad`, by name.
fn hooks_after_on_load(engine: &FakeEngine, count: usize) -> Vec<String> {
    let jobs = engine.jobs();
    let on_loads = jobs.iter().enumerate();
    let mut on_loads = on_loads.filter(|(_, j)| matches!(j, FakeJob::Call(m, _) if m == "onLoad"));
    let Some((at, _)) = on_loads.nth(count - 1) else {
        return Vec::new();
    };
    let hooks = jobs[at + 1..].iter().filter_map(|job| match job {
        FakeJob::Call(method, args) if method == "mount" => Some(format!("mount {}", args[0])),
        FakeJob::Call(method, _) if method == "onExpand" => Some(method.clone()),
        _ => None,
    });
    hooks.collect()
}

#[test]
fn a_reload_with_its_page_open_tells_the_new_copy_on_expand_once_its_on_load_finishes() {
    let Started { host, engine, .. } = start();
    let mut tab = tab(&host);
    let (reader, mut writer) = io::pipe().unwrap();
    let serving = thread::spawn(move || host.serve(BufReader::new(reader)));
    let laptop = json!({
        "id": "display-1", "bounds": { "x": 0, "y": 0, "width": 1512, "height": 982 },
        "scale": 2, "notch": { "x": 662, "y": 0, "width": 188, "height": 32 },
        "menuBarHeight": 37, "isBuiltin": true,
    });
    send(
        &mut tab,
        "host.event",
        json!({ "type": "displaysChanged", "value": [laptop] }),
    );
    writer
        .write_all(load("1", &manifest(json!([]))).as_bytes())
        .unwrap();
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    let page = json!({ "type": "Text", "props": { "value": "page" } });
    engine.send(Outbound::render(
        json!({ "revision": 1, "slots": { "expanded": page } }),
    ));
    send(
        &mut tab,
        "host.event",
        json!({ "type": "hotkey", "value": { "display": "display-1" } }),
    );
    let expanded = ["mount \"expanded\"", "onExpand"];
    let first = || {
        let hooks = hooks_after_on_load(&engine, 1);
        hooks.ends_with(&expanded.map(str::to_owned)).then_some(())
    };
    wait_until("the page to open", first);

    send(&mut tab, "dev.reload", json!({}));
    assert_eq!(next_plugin_message(&mut tab), unloaded(PLUGIN));
    assert_eq!(next_plugin_message(&mut tab), loaded(PLUGIN));
    let second = wait_until("the new copy to hear it", || {
        let hooks = hooks_after_on_load(&engine, 2);
        (!hooks.is_empty()).then_some(hooks)
    });
    assert_eq!(second, expanded);
    drop(writer);
    assert_eq!(serving.join().unwrap(), ExitCode::SUCCESS);
}
