//! The bridge (spec §5, §11.3, §13.1): the plugin reaches the core only by messages. Host calls
//! leave as [`Outbound::Call`] with an id and come back through [`Bridge::reply`]; frames leave as
//! [`Outbound::Render`]. Everything leaves as a JSON snapshot, taken once.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use notcho_protocol::bridge::{HostApi, HostError};
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::MAX_FRAME_BYTES;
use notcho_protocol::permission::Permission;
use notcho_protocol::wire::MAX_MESSAGE_BYTES;
use rquickjs::function::Opt;
use rquickjs::{Array, Ctx, Exception, Function, Object, Persistent, Promise, Value};
use serde_json::Value as Json;

use notcho_core::sandbox::{Outbound, Outbox};

/// A host call's promise, waiting for its reply.
struct Waiting {
    resolve: Persistent<Function<'static>>,
    reject: Persistent<Function<'static>>,
    /// The length of the call's arguments as JSON.
    bytes: usize,
}

/// At most this many host calls can wait for their replies per plugin, which bounds what a plugin
/// can queue in the core's inbox (spec §13.2).
const MAX_WAITING: usize = 256;

/// The waiting host calls' arguments together take at most this many bytes of JSON, so a plugin
/// can't hold 256 calls of 4 MB each in the core at once (spec §13.2).
const MAX_WAITING_BYTES: usize = 4 * MAX_MESSAGE_BYTES;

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
            let (frame, bytes) = snapshot(&ctx, frame, "render", MAX_FRAME_BYTES)?;
            bridge.send(Outbound::Render { frame, bytes });
            Ok(())
        };
        host.set("render", Function::new(ctx.clone(), render)?)?;
        let bridge = Rc::clone(self);
        let call = move |ctx: Ctx<'js>, api: String, args: Value<'js>| {
            bridge.call(&ctx, api, args).map(|(_, promise)| promise)
        };
        host.set("call", Function::new(ctx.clone(), call)?)?;
        // The sandbox has no `Intl`: the SDK's `t()` asks for a number's plural category here.
        let plural = |locale: Opt<Value<'js>>, n: Opt<Value<'js>>| {
            let locale = locale.0.and_then(|l| l.as_string()?.to_string().ok());
            match (locale, n.0.and_then(|n| n.as_number())) {
                (Some(locale), Some(n)) => notcho_core::l10n::plural_category(&locale, n),
                _ => "other",
            }
        };
        host.set("plural", Function::new(ctx.clone(), plural)?)?;
        Ok(host.into_value())
    }

    /// Gives `natives` (the web globals' Rust functions, which plugins never see) `call(api,
    /// args)`, returning `[id, promise]`, and `forget(id)`, so `fetch` can abort a call.
    pub fn add_natives<'js>(
        self: &Rc<Self>,
        ctx: &Ctx<'js>,
        natives: &Object<'js>,
    ) -> rquickjs::Result<()> {
        let bridge = Rc::clone(self);
        let call = move |ctx: Ctx<'js>, api: String, args: Value<'js>| {
            let (id, promise) = bridge.call(&ctx, api, args)?;
            let pair = Array::new(ctx)?;
            pair.set(0, id.0)?;
            pair.set(1, promise)?;
            Ok::<_, rquickjs::Error>(pair)
        };
        natives.set("call", Function::new(ctx.clone(), call)?)?;
        let bridge = Rc::clone(self);
        let forget = move |id: u64| bridge.forget(RequestId(id));
        natives.set("forget", Function::new(ctx.clone(), forget)?)
    }

    /// A host call: throws at once for an API that doesn't exist or whose permission the manifest
    /// doesn't declare, else sends it and returns its id and a promise for the reply.
    fn call<'js>(
        &self,
        ctx: &Ctx<'js>,
        name: String,
        args: Value<'js>,
    ) -> rquickjs::Result<(RequestId, Promise<'js>)> {
        let Some(api) = HostApi::from_name(&name) else {
            return Err(Exception::throw_type(
                ctx,
                &format!("{name} is not a host API"),
            ));
        };
        if let Some(permission) = api.permission().filter(|p| !self.declared.contains(p)) {
            let permission = permission.as_str();
            return Err(named_error(
                ctx,
                "PermissionNotDeclaredError",
                &format!("{name} needs the `{permission}` permission: add `{permission}` to permissions in notcho.json"),
            )?
            .throw());
        }
        if self.waiting.borrow().len() >= MAX_WAITING {
            return Err(Exception::throw_range(
                ctx,
                "at most 256 host calls can wait at once",
            ));
        }
        let (args, bytes) = snapshot(ctx, args, &name, MAX_MESSAGE_BYTES)?;
        let waiting_bytes: usize = self.waiting.borrow().values().map(|w| w.bytes).sum();
        if waiting_bytes + bytes > MAX_WAITING_BYTES {
            return Err(Exception::throw_range(
                ctx,
                &format!(
                    "host calls waiting at once take at most {MAX_WAITING_BYTES} bytes of JSON"
                ),
            ));
        }
        let (promise, resolve, reject) = ctx.promise()?;
        let id = RequestId(self.last_id.get() + 1);
        self.last_id.set(id.0);
        self.waiting.borrow_mut().insert(
            id,
            Waiting {
                resolve: Persistent::save(ctx, resolve),
                reject: Persistent::save(ctx, reject),
                bytes,
            },
        );
        self.send(Outbound::Call { id, api, args });
        Ok((id, promise))
    }

    /// Stops waiting for host call `id`: its promise never settles, and its reply is ignored.
    pub fn forget(&self, id: RequestId) {
        self.waiting.borrow_mut().remove(&id);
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
                let error = named_error(ctx, error.name.as_str(), &error.message)?;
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

/// `value` as JSON, read once, and the JSON's length. Throws a `TypeError` for what JSON can't
/// hold (`undefined`, a function, a symbol, more than 128 levels of nesting) and for JSON over
/// `limit` bytes, which the core would refuse anyway, before it leaves the plugin's heap;
/// `JSON.stringify` itself throws for a cycle or a BigInt.
pub fn snapshot<'js>(
    ctx: &Ctx<'js>,
    value: Value<'js>,
    what: &str,
    limit: usize,
) -> rquickjs::Result<(Json, usize)> {
    let not_json = || {
        Exception::throw_type(
            ctx,
            &format!("{what} takes only JSON-serialisable values, at most 128 levels deep"),
        )
    };
    let text = ctx.json_stringify(value)?.ok_or_else(not_json)?;
    let text = bounded(ctx, text, what, limit)?;
    let json = serde_json::from_slice(text.as_bytes()).map_err(|_| not_json())?;
    Ok((json, text.as_bytes().len()))
}

/// The JSON of what a call returned. `undefined` and other values JSON can't hold read as `null`;
/// JSON over the core's 4 MB message limit throws a `TypeError`.
pub fn returned<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<Json> {
    let Some(text) = ctx.json_stringify(value)? else {
        return Ok(Json::Null);
    };
    let text = bounded(ctx, text, "a call's answer", MAX_MESSAGE_BYTES)?;
    Ok(serde_json::from_slice(text.as_bytes()).unwrap_or_default())
}

/// `text`'s bytes, still in the heap, or a `TypeError` when there are more than `limit`.
fn bounded<'js>(
    ctx: &Ctx<'js>,
    text: rquickjs::String<'js>,
    what: &str,
    limit: usize,
) -> rquickjs::Result<rquickjs::CString<'js>> {
    let text = text.to_cstring()?;
    let bytes = text.as_bytes().len();
    if bytes > limit {
        return Err(Exception::throw_type(
            ctx,
            &format!("{what} takes at most {limit} bytes of JSON, not {bytes}"),
        ));
    }
    Ok(text)
}

/// An `Error` with `name`, as the web platform's named errors read.
fn named_error<'js>(ctx: &Ctx<'js>, name: &str, message: &str) -> rquickjs::Result<Exception<'js>> {
    let error = Exception::from_message(ctx.clone(), message)?;
    error.as_object().set("name", name)?;
    Ok(error)
}
