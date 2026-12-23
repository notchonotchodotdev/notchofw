//! The services plugins call through the bridge (spec §11.3, §11.5). [`serve`] runs the
//! permission check (spec §13.1) on every call before the service sees it.

use std::time::Duration;

use notcho_protocol::bridge::{
    HostApi, HostCall, HostError, HostErrorName, HostOutcome, HostReply,
};
use notcho_protocol::permission::Permission;
use serde_json::Value;

use crate::host::HostCall as PortCall;
use crate::permissions::Permissions;
use crate::scheduler::Scheduler;

pub mod clipboard;
pub mod open_url;
pub mod settings;
pub mod storage;

use clipboard::Clipboard;
use open_url::Url;
use storage::Storage;

/// The calling plugin, as the services see it.
pub struct Plugin<'a> {
    pub id: &'a str,
    /// The permissions its manifest declares.
    pub declared: &'a [Permission],
    /// Its store; `None` when the manifest doesn't declare `storage`.
    pub storage: Option<&'a mut Storage>,
}

/// What serving a call asks of the core: a host port call to make, and the reply to send the
/// plugin now (`None` while the answer waits on the host).
#[derive(Debug, Clone, PartialEq)]
pub struct Served {
    pub effect: Option<PortCall>,
    pub reply: Option<HostReply>,
}

/// Serves `call` if it is for one of these services; `None` for an API the rest of the core
/// serves (`notch.*`, `fetch`), which checks permissions itself.
pub fn serve(
    call: HostCall,
    plugin: Plugin<'_>,
    permissions: &Permissions,
    clipboard: &mut Clipboard,
    now: Duration,
    timers: &dyn Scheduler,
) -> Option<Served> {
    use HostApi::{ClipboardReadText, ClipboardWriteText, OpenUrl, StorageDelete, StorageSet};
    if !matches!(
        call.api,
        StorageSet | StorageDelete | ClipboardReadText | ClipboardWriteText | OpenUrl
    ) {
        return None;
    }
    let id = call.id;
    let served = permissions
        .check(plugin.id, plugin.declared, call.api, now)
        .and_then(|()| run(call, plugin, clipboard, timers));
    Some(served.unwrap_or_else(|error| Served {
        effect: None,
        reply: Some(HostReply {
            id,
            outcome: HostOutcome::Error(error),
        }),
    }))
}

/// Runs a permitted call.
fn run(
    call: HostCall,
    plugin: Plugin<'_>,
    clipboard: &mut Clipboard,
    timers: &dyn Scheduler,
) -> Result<Served, HostError> {
    let done = |effect| Served {
        effect,
        reply: Some(HostReply {
            id: call.id,
            outcome: HostOutcome::Ok(Value::Null),
        }),
    };
    let storage = || {
        plugin
            .storage
            .ok_or_else(|| type_error("storage isn't loaded for this plugin".to_owned()))
    };
    Ok(match call.api {
        HostApi::StorageSet => {
            let entry = serde_json::from_value(call.args).map_err(|e| type_error(e.to_string()))?;
            storage()?.set(entry, timers)?;
            done(None)
        }
        HostApi::StorageDelete => {
            storage()?.delete(&text(call.args)?, timers)?;
            done(None)
        }
        HostApi::ClipboardWriteText => done(Some(PortCall::WriteText(text(call.args)?))),
        HostApi::OpenUrl => {
            let url = Url::parse(&text(call.args)?).map_err(type_error)?;
            done(Some(PortCall::Open(url)))
        }
        // `serve` lets only these services' APIs through, so this is `clipboard.readText`.
        _ => Served {
            effect: Some(clipboard.read_text(plugin.id, call.id, timers)),
            reply: None,
        },
    })
}

/// A call's argument that must be a string.
fn text(args: Value) -> Result<String, HostError> {
    match args {
        Value::String(text) => Ok(text),
        other => Err(type_error(format!("expected a string, got {other}"))),
    }
}

fn type_error(message: String) -> HostError {
    HostError {
        name: HostErrorName::TypeError,
        message,
    }
}
