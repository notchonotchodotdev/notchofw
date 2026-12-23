//! Promises rejected with no handler (spec §13.2, T-609). QuickJS tells the runtime's tracker when
//! a promise is rejected unhandled, and again if a handler is added later; the sandbox reports the
//! ones still unhandled once it has caught up, like failed jobs.

use std::cell::RefCell;
use std::rc::Rc;

use rquickjs::{Ctx, Persistent, Runtime, Value};

/// A rejected promise and its reason.
type Rejected = (Persistent<Value<'static>>, Persistent<Value<'static>>);

/// One runtime's unhandled rejections, oldest first. Must drop before the runtime: it holds JS
/// values.
#[derive(Default)]
pub struct Rejections(RefCell<Vec<Rejected>>);

impl Rejections {
    /// Starts tracking `runtime`'s rejections. The runtime holds only a weak reference, so these
    /// values are released when the returned one drops.
    pub fn track(runtime: &Runtime) -> Rc<Self> {
        let rejections = Rc::new(Self::default());
        let tracker = Rc::downgrade(&rejections);
        runtime.set_host_promise_rejection_tracker(Some(Box::new(
            move |ctx, promise, reason, handled| {
                let rejections = tracker
                    .upgrade()
                    .expect("JS runs only while the sandbox lives");
                rejections.note(&ctx, promise, reason, handled);
            },
        )));
        rejections
    }

    /// Forgets `promise`: something now handles it, such as the core awaiting a call's answer.
    pub fn forget<'js>(&self, ctx: &Ctx<'js>, promise: &Value<'js>) {
        self.0
            .borrow_mut()
            .retain(|(rejected, _)| rejected.clone().restore(ctx).ok().as_ref() != Some(promise));
    }

    /// The reasons of the promises still unhandled, oldest first, forgetting them.
    pub fn take(&self) -> Vec<Persistent<Value<'static>>> {
        self.0
            .take()
            .into_iter()
            .map(|(_, reason)| reason)
            .collect()
    }

    fn note<'js>(&self, ctx: &Ctx<'js>, promise: Value<'js>, reason: Value<'js>, handled: bool) {
        if handled {
            self.forget(ctx, &promise);
        } else {
            let rejected = (
                Persistent::save(ctx, promise),
                Persistent::save(ctx, reason),
            );
            self.0.borrow_mut().push(rejected);
        }
    }
}
