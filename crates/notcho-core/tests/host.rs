//! The host ports (spec §6): calls are fire-and-forget, replies come back as `HostEvent`s. The
//! recording fake logs every call across all ports in order, and replies only when told to.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use notcho_core::host::{
    ClipboardPort, HostCall, HostNotice, Image, Notifier, PermissionPrompter, Presenter,
    RecordingHost, Severity, Url, UrlOpener,
};
use notcho_protocol::event::{HostEvent, RequestId};
use notcho_protocol::frame::{Animation, RenderFrame, Seq, StateFrame};
use notcho_protocol::geometry::{DisplayId, Rect};
use notcho_protocol::permission::{Permission, PermissionDecision, PermissionRequest};
use notcho_protocol::state::NotchState;
use notcho_protocol::wire::{Arbitration, NetworkExchange};

fn state_frame() -> StateFrame {
    StateFrame {
        seq: Seq::new(1),
        state: NotchState::Idle,
        display: DisplayId::new("built-in").unwrap(),
        frame: Rect::new(10.0, 0.0, 200.0, 32.0).unwrap(),
        animation: Animation::None,
        appearance: notcho_protocol::bridge::NotchAppearance::default(),
        visible: Default::default(),
    }
}

fn render_frame() -> RenderFrame {
    RenderFrame {
        seq: Seq::new(2),
        plugin: "com.example.focus".to_owned(),
        revision: 7,
        slots: BTreeMap::new(),
    }
}

fn prompt() -> PermissionRequest {
    PermissionRequest {
        id: RequestId(9),
        plugin: "com.example.focus".to_owned(),
        name: "Focus".to_owned(),
        author: None,
        version: "1.0.0".to_owned(),
        permissions: vec![Permission::ClipboardRead],
        replaces: None,
        preselected: vec![],
        signer: None,
    }
}

fn notice() -> HostNotice {
    HostNotice {
        severity: Severity::Warning,
        plugin: None,
        message: "settings are read-only".to_owned(),
    }
}

#[test]
fn the_fake_records_calls_across_ports_in_order() {
    let host = Arc::new(RecordingHost::new());
    let presenter: Arc<dyn Presenter> = host.clone();
    let clipboard: Arc<dyn ClipboardPort> = host.clone();
    let opener: Arc<dyn UrlOpener> = host.clone();
    let prompter: Arc<dyn PermissionPrompter> = host.clone();
    let notifier: Arc<dyn Notifier> = host.clone();

    clipboard.write_text("copied".to_owned());
    presenter.apply_state(state_frame());
    notifier.notify(notice());
    clipboard.read_text(RequestId(3));
    presenter.render(render_frame());
    opener.open(Url::parse("https://notchonotcho.dev").unwrap());
    prompter.prompt(prompt());
    prompter.dismiss(RequestId(9));

    assert_eq!(
        host.calls(),
        vec![
            HostCall::WriteText("copied".to_owned()),
            HostCall::ApplyState(state_frame()),
            HostCall::Notify(notice()),
            HostCall::ReadText(RequestId(3)),
            HostCall::Render(render_frame()),
            HostCall::Open(Url::parse("https://notchonotcho.dev").unwrap()),
            HostCall::Prompt(prompt()),
            HostCall::Dismiss(RequestId(9)),
        ]
    );
}

#[test]
fn the_default_fake_records_requests_and_never_answers_them() {
    // There is no hook to answer with: requests stay pending, to drive timeout handling.
    let host = RecordingHost::default();
    host.read_text(RequestId(1));
    host.prompt(prompt());
    assert_eq!(
        host.calls(),
        vec![HostCall::ReadText(RequestId(1)), HostCall::Prompt(prompt())]
    );
}

#[test]
fn a_replying_fake_hands_each_call_to_its_hook_after_recording_it() {
    let replies: Arc<Mutex<Vec<HostEvent>>> = Arc::default();
    let sink = Arc::clone(&replies);
    let host = Arc::new(RecordingHost::replying(move |call| match call {
        HostCall::ReadText(id) => sink.lock().unwrap().push(HostEvent::ClipboardText {
            request_id: *id,
            text: Some("pasted".to_owned()),
        }),
        HostCall::Prompt(request) => {
            sink.lock()
                .unwrap()
                .push(HostEvent::PermissionDecision(PermissionDecision {
                    request_id: request.id,
                    granted: request.permissions.clone(),
                }))
        }
        _ => {}
    }));

    host.write_text("ignored".to_owned());
    host.read_text(RequestId(4));
    host.prompt(prompt());

    assert_eq!(
        *replies.lock().unwrap(),
        vec![
            HostEvent::ClipboardText {
                request_id: RequestId(4),
                text: Some("pasted".to_owned()),
            },
            HostEvent::PermissionDecision(PermissionDecision {
                request_id: RequestId(9),
                granted: vec![Permission::ClipboardRead],
            }),
        ]
    );
    assert_eq!(host.calls().len(), 3);
}

#[test]
fn a_hook_may_call_back_into_the_fake() {
    let host: Arc<RecordingHost> = Arc::new_cyclic(|weak: &std::sync::Weak<RecordingHost>| {
        let weak = weak.clone();
        RecordingHost::replying(move |call| {
            if let (HostCall::ReadText(_), Some(host)) = (call, weak.upgrade()) {
                assert_eq!(
                    host.calls().len(),
                    1,
                    "the call is recorded before the hook"
                );
                host.write_text("from the hook".to_owned());
            }
        })
    });
    host.read_text(RequestId(1));
    assert_eq!(
        host.calls(),
        vec![
            HostCall::ReadText(RequestId(1)),
            HostCall::WriteText("from the hook".to_owned()),
        ]
    );
}

#[test]
fn ports_are_usable_from_other_threads() {
    let host = Arc::new(RecordingHost::new());
    let threads: Vec<_> = (0..4)
        .map(|i| {
            let notifier: Arc<dyn Notifier> = host.clone();
            std::thread::spawn(move || {
                for j in 0..25 {
                    notifier.notify(HostNotice {
                        severity: Severity::Info,
                        plugin: Some(format!("p{i}")),
                        message: j.to_string(),
                    });
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(host.calls().len(), 100);
}

fn pixels() -> Image {
    Image {
        width: 1,
        height: 1,
        rgba: vec![255; 4].into(),
    }
}

#[test]
fn the_fake_records_an_images_pixels() {
    let host = RecordingHost::new();
    host.image(
        "com.example.focus".to_owned(),
        "https://a.example/x.png".to_owned(),
        pixels(),
    );
    assert_eq!(
        host.calls(),
        [HostCall::Image {
            plugin: "com.example.focus".to_owned(),
            src: "https://a.example/x.png".to_owned(),
            image: pixels(),
        }]
    );
}

#[test]
fn a_presenter_that_draws_no_images_ignores_them() {
    struct Frames(Mutex<usize>);
    impl Presenter for Frames {
        fn apply_state(&self, _: StateFrame) {
            *self.0.lock().unwrap() += 1;
        }
        fn render(&self, _: RenderFrame) {
            *self.0.lock().unwrap() += 1;
        }
    }
    let frames = Frames(Mutex::new(0));
    frames.image(
        "p".to_owned(),
        "https://a.example/x.png".to_owned(),
        pixels(),
    );
    frames.forget_images("p".to_owned());
    frames.exchange(exchange());
    frames.arbitration(Arbitration { plugins: vec![] });
    frames.apply_state(state_frame());
    frames.render(render_frame());
    assert_eq!(*frames.0.lock().unwrap(), 2);
}

fn exchange() -> NetworkExchange {
    NetworkExchange {
        plugin: "p".to_owned(),
        method: "GET".to_owned(),
        url: "https://a.example/".to_owned(),
        status: Some(200),
        error: None,
        ms: 3,
    }
}

#[test]
fn the_fake_records_the_arbitration() {
    let host = RecordingHost::new();
    host.arbitration(Arbitration { plugins: vec![] });
    let arbitration = HostCall::Arbitration(Arbitration { plugins: vec![] });
    assert_eq!(host.calls(), [arbitration]);
}

#[test]
fn the_fake_records_a_fetch_for_the_network_log() {
    let host = RecordingHost::new();
    host.exchange(exchange());
    assert_eq!(host.calls(), [HostCall::Exchange(exchange())]);
}

#[test]
fn the_fake_records_a_plugins_images_forgotten() {
    let host = RecordingHost::new();
    host.forget_images("com.example.focus".to_owned());
    assert_eq!(
        host.calls(),
        [HostCall::ForgetImages("com.example.focus".to_owned())]
    );
}
