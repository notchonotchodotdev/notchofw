//! The services plugins call through the bridge (spec §11.3, §11.5). [`serve`] runs the
//! permission check (spec §13.1) on every call before the service sees it.

use std::time::Duration;

use notcho_protocol::bridge::{
    HostApi, HostCall, HostError, HostErrorName, HostOutcome, HostReply,
};
use notcho_protocol::permission::Permission;
use serde_json::Value;

use crate::permissions::Permissions;
use crate::scheduler::Scheduler;

pub mod storage;

use storage::Storage;

/// The calling plugin, as the services see it.
pub struct Plugin<'a> {
    pub id: &'a str,
    /// The permissions its manifest declares.
    pub declared: &'a [Permission],
    /// Its store; `None` when the manifest doesn't declare `storage`.
    pub storage: Option<&'a mut Storage>,
}

/// Serves `call` if it is for one of these services, with a reply of the same id; `None` for an
/// API the rest of the core serves (`notch.*`, `fetch`), which checks permissions itself.
pub fn serve(
    call: HostCall,
    plugin: Plugin<'_>,
    permissions: &Permissions,
    now: Duration,
    timers: &dyn Scheduler,
) -> Option<HostReply> {
    if !matches!(call.api, HostApi::StorageSet | HostApi::StorageDelete) {
        return None;
    }
    let outcome = permissions
        .check(plugin.id, plugin.declared, call.api, now)
        .and_then(|()| {
            let storage = plugin
                .storage
                .ok_or_else(|| type_error("storage isn't loaded for this plugin".to_owned()))?;
            match call.api {
                HostApi::StorageSet => storage.set(
                    serde_json::from_value(call.args).map_err(|e| type_error(e.to_string()))?,
                    timers,
                ),
                _ => storage.delete(&text(call.args)?, timers),
            }
        })
        .map_or_else(HostOutcome::Error, |()| HostOutcome::Ok(Value::Null));
    Some(HostReply {
        id: call.id,
        outcome,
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
