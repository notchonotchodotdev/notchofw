//! The `notcho-dev-host` binary (T-1204): the real core and sandbox behind the devserver, driven
//! by `notcho dev` over stdio.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};
use tempfile::TempDir;
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

const TOKEN: &str = "00112233445566778899aabbccddeeff";
use notcho_dev_host::TOKEN_VAR;

/// Becomes active, so its compact slot shows while the notch is idle; its page opens on the hotkey.
const PLUGIN: &str = r#"export default { onLoad(host) {
  host.call("notch.setActive", true);
  host.render({ revision: 1, slots: {
    compactLeading: { type: "Text", props: { value: "GREETING" } },
    expanded: { type: "Text", props: { value: "page" } },
  } });
} };"#;

struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    _ui: TempDir,
}

impl Running {
    fn line(&mut self) -> Json {
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("a JSON line: {line:?}"))
    }

    fn send(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }

    /// Closes stdin and returns the exit code.
    fn finish(mut self) -> Option<i32> {
        drop(self.stdin.take());
        self.child.wait().unwrap().code()
    }
}

/// Starts the binary with the test token in `NOTCHO_DEV_TOKEN`.
fn run(args: &[&str]) -> Running {
    start(args, Some(TOKEN))
}

fn start(args: &[&str], token: Option<&str>) -> Running {
    let ui = tempfile::Builder::new()
        .prefix("simulator ui")
        .tempdir()
        .unwrap();
    std::fs::write(ui.path().join("index.html"), "<!doctype html>").unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_notcho-dev-host"));
    match token {
        Some(token) => command.env(TOKEN_VAR, token),
        None => command.env_remove(TOKEN_VAR),
    };
    let mut child = command
        .arg("--ui")
        .arg(ui.path())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    Running {
        stdin: child.stdin.take(),
        stdout: BufReader::new(child.stdout.take().unwrap()),
        child,
        _ui: ui,
    }
}

fn load(id: &str, greeting: &str) -> String {
    let manifest = json!({
        "schemaVersion": 1, "id": "com.example.hi", "name": "Hi", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand", "engines": { "notcho": "^1.0.0" },
    });
    let payload = json!({ "manifest": manifest, "bundle": PLUGIN.replace("GREETING", greeting) });
    json!({ "v": 1, "id": id, "type": "dev.load", "payload": payload }).to_string()
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

fn open(port: u64) -> Socket {
    let mut request = format!("ws://127.0.0.1:{port}/ws?token={TOKEN}")
        .into_client_request()
        .unwrap();
    let origin = format!("http://127.0.0.1:{port}").parse().unwrap();
    request.headers_mut().insert("Origin", origin);
    let (socket, _) = tungstenite::connect(request).unwrap();
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
    }
    socket
}

/// Reads the tab's messages until one of `kind` passes `wanted`.
fn until(socket: &mut Socket, kind: &str, wanted: impl Fn(&Json) -> bool) -> Json {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Message::Text(text) = socket.read().unwrap() {
            let message: Json = serde_json::from_str(&text).unwrap();
            if message["type"] == kind && wanted(&message["payload"]) {
                return message;
            }
        }
    }
    panic!("no {kind} came");
}

#[test]
fn it_says_where_the_simulator_is_and_exits_when_stdin_closes() {
    let mut running = run(&[]);
    let ready = running.line();
    assert_eq!(ready["type"], "dev.ready");
    let port = ready["payload"]["port"].as_u64().unwrap();
    assert_eq!(
        ready["payload"]["url"],
        format!("http://127.0.0.1:{port}/?token={TOKEN}")
    );
    assert_eq!(running.finish(), Some(0));
}

#[test]
fn a_fresh_token_is_made_when_none_is_given() {
    let mut running = start(&[], None);
    let token = running.line()["payload"]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    running.finish();
}

#[test]
fn the_port_asked_for_is_used() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut running = run(&["--port", &port.to_string()]);
    assert_eq!(running.line()["payload"]["port"], port);
    running.finish();
}

#[test]
fn a_tab_that_connects_later_gets_the_notch_and_the_plugins_trees_and_reloads_reach_it() {
    let mut running = run(&[]);
    let port = running.line()["payload"]["port"].as_u64().unwrap();
    running.send(&load("1", "hi"));
    assert_eq!(
        running.line(),
        json!({ "v": 1, "type": "dev.load", "id": "1", "payload": null })
    );

    // Nothing was connected when the frames went out; the tab still gets the current picture.
    let mut tab = open(port);
    until(&mut tab, "state.frame", |frame| {
        frame["state"]["type"] == "idle"
    });
    let tree = until(&mut tab, "render.frame", |frame| {
        frame["plugin"] == "com.example.hi"
    });
    assert_eq!(
        tree["payload"]["slots"]["compactLeading"]["props"]["value"],
        "hi"
    );

    running.send(&load("2", "hello"));
    assert_eq!(running.line()["id"], "2");
    until(&mut tab, "render.frame", |frame| {
        frame["slots"]["compactLeading"]["props"]["value"] == "hello"
    });
    // What the tab sends reaches the core: a hotkey opens the notch.
    let hotkey = json!({ "v": 1, "type": "host.event",
        "payload": { "type": "hotkey", "value": { "display": "built-in" } } });
    tab.send(Message::text(hotkey.to_string())).unwrap();
    until(&mut tab, "state.frame", |frame| {
        frame["state"]["type"] != "idle"
    });

    assert_eq!(running.finish(), Some(0));
}

#[test]
fn plugins_may_fetch_from_this_machine() {
    let mut running = run(&[]);
    let port = running.line()["payload"]["port"].as_u64().unwrap();
    let bundle = format!(
        r#"export default {{ onLoad(host) {{
  host.call("notch.setActive", true);
  const show = (value) => host.render({{ revision: 1, slots: {{ compactLeading: {{ type: "Text", props: {{ value }} }} }} }});
  fetch("http://localhost:{port}/index.html").then((r) => r.text()).then(show, (e) => show(String(e)));
}} }};"#
    );
    let manifest = json!({
        "schemaVersion": 1, "id": "com.example.fetch", "name": "Fetch", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand", "engines": { "notcho": "^1.0.0" },
        "permissions": ["network"], "network": { "hosts": ["example.com"] },
    });
    let payload = json!({ "manifest": manifest, "bundle": bundle });
    running.send(&json!({ "v": 1, "id": "1", "type": "dev.load", "payload": payload }).to_string());
    assert_eq!(running.line()["id"], "1");
    let mut tab = open(port);
    until(&mut tab, "render.frame", |frame| {
        frame["slots"]["compactLeading"]["props"]["value"] == "<!doctype html>"
    });
    assert_eq!(running.finish(), Some(0));
}

#[test]
fn a_wrong_command_line_exits_2_and_says_why() {
    let running = start(&[], Some("short"));
    let output = running.child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains(TOKEN_VAR)
    );
    for (args, why) in [
        (vec!["--token", TOKEN], "--token"),
        (vec!["--port", "70000"], "--port"),
        (vec!["--port"], "--port"),
        (vec!["--verbose"], "--verbose"),
    ] {
        let running = run(&args);
        let output = running.child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(why), "{args:?}: {stderr}");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_notcho-dev-host"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8(output.stderr).unwrap().contains("--ui"));
}

/// Asks for an alert in `onLoad`, before its first frame, as the SDK does, and shows what it got.
const ALERTS_ON_LOAD: &str = r#"export default { onLoad(host) {
  const show = (value) => host.render({ revision: 2, slots: {
    expanded: { type: "Text", props: { value: BUILD + String(value) } } } });
  host.call("notch.expand", { duration: 1000 }).then(show);
  host.render({ revision: 1, slots: { expanded: { type: "Text", props: { value: "page" } } } });
} };"#;

#[test]
fn an_alert_from_on_load_shows_on_the_first_load_and_after_a_hot_reload() {
    let mut running = run(&[]);
    let port = running.line()["payload"]["port"].as_u64().unwrap();
    let mut tab = open(port);
    let manifest = json!({
        "schemaVersion": 1, "id": "com.example.alert", "name": "Alert", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand", "engines": { "notcho": "^1.0.0" },
        "permissions": ["notch.alert"],
    });
    for build in ["first", "reloaded"] {
        let bundle = ALERTS_ON_LOAD.replace("BUILD", &format!("{build:?}"));
        let payload = json!({ "manifest": manifest, "bundle": bundle });
        let load = json!({ "v": 1, "id": build, "type": "dev.load", "payload": payload });
        running.send(&load.to_string());
        assert_eq!(running.line()["id"], build);
        until(&mut tab, "render.frame", |frame| {
            frame["slots"]["expanded"]["props"]["value"] == format!("{build}true")
        });
        // The alert's 1 s ends and the panel collapses, so the next one finds it closed.
        until(&mut tab, "state.frame", |frame| {
            frame["state"]["type"] == "idle"
        });
    }
    assert_eq!(running.finish(), Some(0));
}
