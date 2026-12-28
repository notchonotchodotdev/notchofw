//! The adapters that serve the core's ports (spec §6) and logger with the host's.

use std::sync::Arc;

use notcho_core::host::{self, HostNotice, Url};
use notcho_core::log::{self, Logger, Record};
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{RenderFrame, StateFrame};
use notcho_protocol::permission::{self, Permission, PermissionRequest};

use crate::foreign::{
    Clipboard, LogLevel, LogPort, Notice, Notifier, PermissionPrompt, PermissionPrompter,
    Presenter, Replaces, Severity, Signer, UrlOpener,
};

/// The core's five ports, served by the host's.
pub(crate) struct Host {
    pub presenter: Arc<dyn Presenter>,
    pub clipboard: Arc<dyn Clipboard>,
    pub urls: Arc<dyn UrlOpener>,
    pub prompter: Arc<dyn PermissionPrompter>,
    pub notifier: Arc<dyn Notifier>,
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).expect("protocol frames serialise: their map keys are strings")
}

fn names(permissions: &[Permission]) -> Vec<String> {
    permissions.iter().map(|p| p.as_str().to_owned()).collect()
}

impl host::Presenter for Host {
    fn apply_state(&self, frame: StateFrame) {
        self.presenter.apply_state(json(&frame));
    }

    fn render(&self, frame: RenderFrame) {
        self.presenter.render(json(&frame));
    }

    fn image(&self, plugin: String, src: String, image: host::Image) {
        let host::Image {
            width,
            height,
            rgba,
        } = image;
        self.presenter
            .image(plugin, src, width, height, rgba.to_vec());
    }

    fn forget_images(&self, plugin: String) {
        self.presenter.forget_images(plugin);
    }
}

impl host::ClipboardPort for Host {
    fn read_text(&self, request_id: RequestId) {
        self.clipboard.read_text(request_id.0);
    }

    fn write_text(&self, text: String) {
        self.clipboard.write_text(text);
    }
}

impl host::UrlOpener for Host {
    fn open(&self, url: Url) {
        self.urls.open_url(url.as_str().to_owned());
    }
}

impl host::PermissionPrompter for Host {
    fn prompt(&self, request: PermissionRequest) {
        self.prompter.prompt(PermissionPrompt {
            id: request.id.0,
            permissions: names(&request.permissions),
            preselected: names(&request.preselected),
            replaces: request.replaces.map(
                |permission::Replaces {
                     version,
                     downgrade,
                     paid,
                 }| Replaces {
                    version,
                    downgrade,
                    paid,
                },
            ),
            signer: request.signer.map(
                |permission::Signer {
                     fingerprint,
                     marketplace,
                     newly_signed,
                 }| Signer {
                    fingerprint,
                    marketplace,
                    newly_signed,
                },
            ),
            plugin: request.plugin,
            name: request.name,
            author: request.author,
            version: request.version,
        });
    }

    fn dismiss(&self, request_id: RequestId) {
        self.prompter.dismiss(request_id.0);
    }
}

impl host::Notifier for Host {
    fn notify(&self, notice: HostNotice) {
        let severity = match notice.severity {
            host::Severity::Info => Severity::Info,
            host::Severity::Warning => Severity::Warning,
            host::Severity::Error => Severity::Error,
        };
        self.notifier.notify(Notice {
            severity,
            plugin: notice.plugin,
            message: notice.message,
        });
    }
}

/// The core's `Logger`, served by the host's log port.
pub(crate) struct Log(pub Arc<dyn LogPort>);

impl Logger for Log {
    fn log(&self, record: &Record<'_>) {
        let level = match record.level {
            log::Level::Debug => LogLevel::Debug,
            log::Level::Info => LogLevel::Info,
            log::Level::Warn => LogLevel::Warn,
            log::Level::Error => LogLevel::Error,
        };
        let mut message = record.message.to_owned();
        for (key, value) in record.fields {
            message.push_str(&format!(" {key}={value}"));
        }
        self.0.log(level, record.plugin.map(str::to_owned), message);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use notcho_core::host::{ClipboardPort as _, Notifier as _, PermissionPrompter as _};
    use notcho_core::host::{Presenter as _, UrlOpener as _};
    use notcho_protocol::bridge::NotchAppearance;
    use notcho_protocol::frame::{Animation, Seq, VisiblePlugins};
    use notcho_protocol::geometry::{DisplayId, Rect};
    use notcho_protocol::state::NotchState;

    use super::*;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);

    impl Recorder {
        fn push(&self, call: String) {
            self.0.lock().unwrap().push(call);
        }

        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    impl Presenter for Recorder {
        fn apply_state(&self, frame: String) {
            self.push(format!("state {frame}"));
        }
        fn render(&self, frame: String) {
            self.push(format!("render {frame}"));
        }
        fn image(&self, plugin: String, src: String, width: u32, height: u32, rgba: Vec<u8>) {
            self.push(format!("image {plugin} {src} {width}x{height} {rgba:?}"));
        }
        fn forget_images(&self, plugin: String) {
            self.push(format!("forget {plugin}"));
        }
    }
    impl Clipboard for Recorder {
        fn read_text(&self, request_id: u64) {
            self.push(format!("read {request_id}"));
        }
        fn write_text(&self, text: String) {
            self.push(format!("write {text}"));
        }
    }
    impl UrlOpener for Recorder {
        fn open_url(&self, url: String) {
            self.push(format!("open {url}"));
        }
    }
    impl PermissionPrompter for Recorder {
        fn prompt(&self, request: PermissionPrompt) {
            self.push(format!("prompt {request:?}"));
        }
        fn dismiss(&self, request_id: u64) {
            self.push(format!("dismiss {request_id}"));
        }
    }
    impl Notifier for Recorder {
        fn notify(&self, notice: Notice) {
            self.push(format!("notice {notice:?}"));
        }
    }
    impl LogPort for Recorder {
        fn log(&self, level: LogLevel, plugin: Option<String>, message: String) {
            self.push(format!("log {level:?} {plugin:?} {message}"));
        }
    }

    fn host() -> (Host, Arc<Recorder>) {
        let r = Arc::new(Recorder::default());
        let host = Host {
            presenter: r.clone(),
            clipboard: r.clone(),
            urls: r.clone(),
            prompter: r.clone(),
            notifier: r.clone(),
        };
        (host, r)
    }

    #[test]
    fn frames_cross_as_protocol_json() {
        let (host, r) = host();
        host.apply_state(StateFrame {
            seq: Seq::new(1),
            state: NotchState::Idle,
            display: DisplayId::new("D").unwrap(),
            frame: Rect::new(1.0, 0.0, 2.0, 3.0).unwrap(),
            animation: Animation::None,
            appearance: NotchAppearance::default(),
            visible: VisiblePlugins::default(),
        });
        host.render(RenderFrame {
            seq: Seq::new(3),
            plugin: "p".to_owned(),
            revision: 2,
            slots: Default::default(),
        });
        let state = concat!(
            r#"state {"seq":1,"state":{"type":"idle"},"display":"D","#,
            r#""frame":{"x":1.0,"y":0.0,"width":2.0,"height":3.0},"#,
            r#""animation":{"type":"none"},"appearance":{},"#,
            r#""visible":{"compact":null,"page":null,"pages":[]}}"#
        );
        let render = r#"render {"seq":3,"plugin":"p","revision":2,"slots":{}}"#;
        assert_eq!(r.take(), [state, render]);
    }

    #[test]
    fn an_image_crosses_as_its_size_and_rgba_bytes() {
        let (host, r) = host();
        let rgba: Vec<u8> = (1..=8).collect();
        host.image(
            "p".to_owned(),
            "assets/a.png".to_owned(),
            host::Image {
                width: 2,
                height: 1,
                rgba: rgba.into(),
            },
        );
        assert_eq!(
            r.take(),
            ["image p assets/a.png 2x1 [1, 2, 3, 4, 5, 6, 7, 8]"]
        );
    }

    #[test]
    fn forgetting_a_plugins_images_passes_through() {
        let (host, r) = host();
        host.forget_images("p".to_owned());
        assert_eq!(r.take(), ["forget p"]);
    }

    #[test]
    fn clipboard_and_url_calls_pass_through() {
        let (host, r) = host();
        host.read_text(RequestId(7));
        host.write_text("hi".to_owned());
        host.open(Url::parse("https://example.com/a").unwrap());
        host.dismiss(RequestId(9));
        assert_eq!(
            r.take(),
            [
                "read 7",
                "write hi",
                "open https://example.com/a",
                "dismiss 9"
            ]
        );
    }

    #[test]
    fn a_prompt_names_permissions_as_the_manifest_does() {
        let (host, r) = host();
        let request = |replaces: Option<permission::Replaces>| PermissionRequest {
            id: RequestId(4),
            plugin: "com.example.p".to_owned(),
            name: "P".to_owned(),
            author: Some("A".to_owned()),
            version: "2.0.0".to_owned(),
            permissions: vec![Permission::Network, Permission::NotchAlert],
            signer: replaces.as_ref().map(|_| permission::Signer {
                fingerprint: "3475 0f98 bd59 fcfc".to_owned(),
                marketplace: Some("M".to_owned()),
                newly_signed: true,
            }),
            replaces,
            preselected: vec![Permission::Network],
        };
        host.prompt(request(Some(permission::Replaces {
            version: "1.0.0".to_owned(),
            downgrade: false,
            paid: true,
        })));
        host.prompt(request(None));
        let expected = |replaces: Option<Replaces>| {
            format!(
                "prompt {:?}",
                PermissionPrompt {
                    id: 4,
                    plugin: "com.example.p".to_owned(),
                    name: "P".to_owned(),
                    author: Some("A".to_owned()),
                    version: "2.0.0".to_owned(),
                    permissions: vec!["network".to_owned(), "notch.alert".to_owned()],
                    signer: replaces.as_ref().map(|_| Signer {
                        fingerprint: "3475 0f98 bd59 fcfc".to_owned(),
                        marketplace: Some("M".to_owned()),
                        newly_signed: true,
                    }),
                    replaces,
                    preselected: vec!["network".to_owned()],
                }
            )
        };
        let replaces = Replaces {
            version: "1.0.0".to_owned(),
            downgrade: false,
            paid: true,
        };
        assert_eq!(r.take(), [expected(Some(replaces)), expected(None)]);
    }

    #[test]
    fn every_severity_maps_to_its_own() {
        let (host, r) = host();
        for severity in [
            host::Severity::Info,
            host::Severity::Warning,
            host::Severity::Error,
        ] {
            host.notify(HostNotice {
                severity,
                plugin: Some("p".to_owned()),
                message: "m".to_owned(),
            });
        }
        let notice = |s: &str| {
            format!("notice Notice {{ severity: {s}, plugin: Some(\"p\"), message: \"m\" }}")
        };
        assert_eq!(
            r.take(),
            [notice("Info"), notice("Warning"), notice("Error")]
        );
    }

    #[test]
    fn every_level_maps_to_its_own_and_fields_follow_the_message() {
        let r = Arc::new(Recorder::default());
        let log = Log(r.clone());
        for level in [
            log::Level::Debug,
            log::Level::Info,
            log::Level::Warn,
            log::Level::Error,
        ] {
            log.log(&Record {
                level,
                plugin: None,
                message: "m",
                fields: &[],
            });
        }
        log.log(&Record {
            level: log::Level::Info,
            plugin: Some("p"),
            message: "m",
            fields: &[("a", "1"), ("b", "2")],
        });
        assert_eq!(
            r.take(),
            [
                "log Debug None m",
                "log Info None m",
                "log Warn None m",
                "log Error None m",
                "log Info Some(\"p\") m a=1 b=2",
            ]
        );
    }
}
