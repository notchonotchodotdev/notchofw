//! The bridge (spec §5, §11.3, §13.1): the plugin reaches the core only by messages. Host calls
//! leave as [`Outbound::Call`] with an id and come back through [`Bridge::reply`]; frames leave as
//! [`Outbound::Render`]. Everything leaves as a JSON snapshot, taken once.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use rquickjs::{Ctx, Exception, Function, Object, Persistent, Value};
use serde_json::Value as Json;

use crate::port::{HostError, Outbound, Outbox};

/// The permission each gated host API needs (spec §11.3). Other APIs need none.
// shortcut: the API names are the bridge ABI, agreed with the SDK in prose; move them into
// notcho-protocol with the host load-info shape so both sides are generated from one list.
fn permission_for(api: &str) -> Option<Permission> {
    match api {
        "notch.expand" => Some(Permission::NotchAlert),
        "fetch" => Some(Permission::Network),
        "clipboard.readText" => Some(Permission::ClipboardRead),
        "clipboard.writeText" => Some(Permission::ClipboardWrite),
        "openUrl" => Some(Permission::OpenUrl),
        _ if api.starts_with("storage.") => Some(Permission::Storage),
        _ => None,
    }
}

/// A host call's promise, waiting for its reply.
struct Waiting {
    resolve: Persistent<Function<'static>>,
    reject: Persistent<Function<'static>>,
}

/// One plugin's side of the bridge.
pub struct Bridge {
    outbox: RefCell<Outbox>,
    declared: Vec<Permission>,
    last_id: Cell<u64>,
    waiting: RefCell<HashMap<RequestId, Waiting>>,
}

impl Bridge {
    pub fn new(declared: Vec<Permission>, outbox: Outbox) -> Self {
        Self {
            outbox: RefCell::new(outbox),
            declared,
            last_id: Cell::new(0),
            waiting: RefCell::default(),
        }
    }

    /// Sends `message` to the core.
    pub fn send(&self, message: Outbound) {
        (self.outbox.borrow_mut())(message);
    }

    /// `info` (the core's load info, an object) with the bridge's `render` and `call` added: the
    /// `host` that `onLoad` gets.
    pub fn host<'js>(
        self: &Rc<Self>,
        ctx: &Ctx<'js>,
        info: Value<'js>,
    ) -> rquickjs::Result<Value<'js>> {
        let host = match info.into_object() {
            Some(object) => object,
            None => Object::new(ctx.clone())?,
        };
        let bridge = Rc::clone(self);
        let render = move |ctx: Ctx<'js>, frame: Value<'js>| -> rquickjs::Result<()> {
            let frame = snapshot(&ctx, frame, "render")?;
            bridge.send(Outbound::Render(frame));
            Ok(())
        };
        host.set("render", Function::new(ctx.clone(), render)?)?;
        let bridge = Rc::clone(self);
        let call = move |ctx: Ctx<'js>, api: String, args: Value<'js>| bridge.call(&ctx, api, args);
        host.set("call", Function::new(ctx.clone(), call)?)?;
        Ok(host.into_value())
    }

    /// A host call: throws at once if the manifest doesn't declare its permission, else sends it
    /// and returns a promise for the reply.
    fn call<'js>(
        &self,
        ctx: &Ctx<'js>,
        api: String,
        args: Value<'js>,
    ) -> rquickjs::Result<Value<'js>> {
        if let Some(permission) = permission_for(&api).filter(|p| !self.declared.contains(p)) {
            let name = permission.as_str();
            return Err(named_error(
                ctx,
                "PermissionNotDeclaredError",
                &format!("{api} needs the `{name}` permission: add `{name}` to permissions in notcho.json"),
            )?
            .throw());
        }
        let args = snapshot(ctx, args, &api)?;
        let (promise, resolve, reject) = ctx.promise()?;
        let id = RequestId(self.last_id.get() + 1);
        self.last_id.set(id.0);
        self.waiting.borrow_mut().insert(
            id,
            Waiting {
                resolve: Persistent::save(ctx, resolve),
                reject: Persistent::save(ctx, reject),
            },
        );
        self.send(Outbound::Call { id, api, args });
        Ok(promise.into_value())
    }

    /// Settles the promise of host call `id`. An id nobody waits on (never sent, or answered
    /// already) is ignored.
    pub fn reply(
        &self,
        ctx: &Ctx<'_>,
        id: RequestId,
        outcome: Result<Json, HostError>,
    ) -> rquickjs::Result<()> {
        let Some(waiting) = self.waiting.borrow_mut().remove(&id) else {
            return Ok(());
        };
        let saved_here = "saved in this runtime";
        match outcome {
            Ok(value) => {
                let value = ctx.json_parse(value.to_string())?;
                waiting
                    .resolve
                    .restore(ctx)
                    .expect(saved_here)
                    .call((value,))
            }
            Err(error) => {
                let error = named_error(ctx, &error.name, &error.message)?;
                waiting
                    .reject
                    .restore(ctx)
                    .expect(saved_here)
                    .call((error,))
            }
        }
    }

    /// Drops every waiting promise, and the JS values they hold. Must run before the runtime is freed.
    pub fn clear(&self) {
        self.waiting.borrow_mut().clear();
    }
}

/// `value` as JSON, read once. Throws a `TypeError` for what JSON can't hold (`undefined`, a
/// function, a symbol, more than 128 levels of nesting); `JSON.stringify` itself throws for a
/// cycle or a BigInt.
pub fn snapshot<'js>(ctx: &Ctx<'js>, value: Value<'js>, what: &str) -> rquickjs::Result<Json> {
    let not_json = || {
        Exception::throw_type(
            ctx,
            &format!("{what} takes only JSON-serialisable values, at most 128 levels deep"),
        )
    };
    let text = ctx.json_stringify(value)?.ok_or_else(not_json)?;
    serde_json::from_str(&text.to_string()?).map_err(|_| not_json())
}

/// The JSON of what a call returned. `undefined` and other values JSON can't hold read as `null`.
pub fn returned<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<Json> {
    let text = ctx.json_stringify(value)?;
    Ok(match text {
        Some(text) => serde_json::from_str(&text.to_string()?).unwrap_or_default(),
        None => Json::Null,
    })
}

/// An `Error` with `name`, as the web platform's named errors read.
fn named_error<'js>(ctx: &Ctx<'js>, name: &str, message: &str) -> rquickjs::Result<Exception<'js>> {
    let error = Exception::from_message(ctx.clone(), message)?;
    error.as_object().set("name", name)?;
    Ok(error)
}
