//! The stage (spec §9, §10.2): what plugins put on the notch. It sends their frames on timers, at
//! most 60 a second with only the slots visible then; serves their `notch.*` calls; and weighs
//! their alerts once a tick. What the notch shows comes from whoever drives the state machine,
//! through [`Stage::show`].

use std::collections::BTreeMap;
use std::time::Duration;

use notcho_protocol::bridge::{HostApi, HostOutcome, HostReply};
use notcho_protocol::bridge::{HostCall as PluginCall, HostError, HostErrorName};
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{RenderFrame, Sequencer};
use serde_json::Value as Json;

use super::{Alerts, Frames, Granted, Plugin, Registry, Request, SetActive, Visible};
use crate::host::HostCall;
use crate::scheduler::{Scheduler, TimerId};
use crate::state::{Event, Notch};

/// What the stage asks of the rest of the core.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Staged {
    /// Render frames for the host.
    pub calls: Vec<HostCall>,
    /// Answers to plugins' `notch.*` calls, for `Lifecycle::reply`.
    pub replies: Vec<(String, HostReply)>,
    /// Events for the state machine: `Collapse` and `PluginGone`.
    pub events: Vec<Event>,
    /// The alert to show now: send the machine `Event::Alert(duration)` with its page visible.
    pub alert: Option<Granted>,
}

/// What one of the stage's timers is for.
#[derive(Debug)]
enum Due {
    /// Send the plugin's held frame.
    Send(String),
    /// Apply the plugin's `setActive` the rate limit held back.
    Flush(String),
    /// A queued alert's 60 s are up.
    Expire,
}

#[derive(Debug, Default)]
pub struct Stage {
    registry: Registry,
    frames: Frames,
    alerts: Alerts,
    seq: Sequencer,
    timers: BTreeMap<TimerId, Due>,
    /// The `notch.expand` call each queued alert answers.
    expanding: BTreeMap<String, RequestId>,
    notch: Notch,
    page: Option<String>,
}

impl Stage {
    /// Loads a plugin into the presentation registry, replacing one with the same id.
    pub fn add(&mut self, plugin: Plugin) {
        self.registry.add(plugin);
    }

    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// What the notch is doing and the page the panel shows, after each state machine step.
    pub fn show(&mut self, notch: Notch, page: Option<String>) {
        self.notch = notch;
        self.page = page;
    }

    /// Holds a frame a plugin rendered until its slot of the 60 a second comes.
    pub fn rendered(&mut self, frame: RenderFrame, now: Duration, timers: &dyn Scheduler) {
        let plugin = frame.plugin.clone();
        let due = self.frames.push(frame, now);
        let armed = self
            .timers
            .values()
            .any(|d| matches!(d, Due::Send(p) if *p == plugin));
        if !armed {
            let timer = timers.set_timeout(due.saturating_sub(now));
            self.timers.insert(timer, Due::Send(plugin));
        }
    }

    /// Serves a `notch.*` call that passed the permission check.
    pub fn serve(
        &mut self,
        plugin: &str,
        call: PluginCall,
        now: Duration,
        timers: &dyn Scheduler,
    ) -> Staged {
        let mut staged = Staged::default();
        let outcome = match call.api {
            HostApi::NotchSetActive => match call.args {
                Json::Bool(on) => {
                    if let SetActive::Deferred { until } = self.registry.set_active(plugin, on, now)
                    {
                        let timer = timers.set_timeout(until.saturating_sub(now));
                        self.timers.insert(timer, Due::Flush(plugin.to_owned()));
                    }
                    HostOutcome::Ok(Json::Null)
                }
                other => error(
                    HostErrorName::TypeError,
                    format!("expected true or false, got {other}"),
                ),
            },
            HostApi::NotchExpand => {
                let millis = call.args.get("duration").and_then(Json::as_f64);
                match self.alerts.request(&self.registry, plugin, millis, now) {
                    Request::Queued { expires } => {
                        let timer = timers.set_timeout(expires.saturating_sub(now));
                        self.timers.insert(timer, Due::Expire);
                        self.expanding.insert(plugin.to_owned(), call.id);
                        return staged;
                    }
                    Request::Refused(_) => HostOutcome::Ok(Json::Bool(false)),
                    Request::NotPermitted => error(
                        HostErrorName::PermissionDeniedError,
                        "the user hasn't granted `notch.alert`".to_owned(),
                    ),
                }
            }
            HostApi::NotchCollapse => {
                staged.events.push(Event::Collapse(plugin.to_owned()));
                HostOutcome::Ok(Json::Null)
            }
            // shortcut: sizes and appearance wait on the state frame driver (NOT-224, NOT-235).
            api => error(
                HostErrorName::TypeError,
                format!("`{}` isn't available yet", api.name()),
            ),
        };
        staged.replies.push(reply(plugin, call.id, outcome));
        staged
    }

    /// Weighs the queued alerts, after a tick's other events (§9.4).
    pub fn tick(&mut self, now: Duration) -> Staged {
        let grant = self.alerts.grant(&self.registry, self.notch, now);
        let shown = grant.shown.iter().map(|g| (&g.plugin, true));
        let refused = grant.refused.iter().map(|(plugin, _)| (plugin, false));
        let replies = shown.chain(refused).filter_map(|(plugin, outcome)| {
            let id = self.expanding.remove(plugin)?;
            Some(reply(plugin, id, HostOutcome::Ok(Json::Bool(outcome))))
        });
        Staged {
            replies: replies.collect(),
            alert: grant.shown,
            ..Staged::default()
        }
    }

    /// The plugin crashed, stopped or was suspended: its held frame and queued alert go unanswered,
    /// as its sandbox is gone. How often it may render carries over to a restart.
    pub fn gone(&mut self, plugin: &str) -> Staged {
        self.registry.remove(plugin);
        self.frames.discard(plugin);
        self.alerts.remove(plugin);
        self.expanding.remove(plugin);
        Staged {
            events: vec![Event::PluginGone(plugin.to_owned())],
            ..Staged::default()
        }
    }

    /// Handles `timer` if it is the stage's; `None` if it isn't.
    pub fn on_timer(&mut self, timer: TimerId, now: Duration) -> Option<Staged> {
        Some(match self.timers.remove(&timer)? {
            Due::Send(_) => {
                let owner = self.registry.compact_owner();
                let visible = Visible::of(self.notch.state, owner, self.page.as_deref());
                let frames = self.frames.take(visible, now, &mut self.seq);
                Staged {
                    calls: frames.into_iter().map(HostCall::Render).collect(),
                    ..Staged::default()
                }
            }
            Due::Flush(plugin) => {
                // It falls due when the rate window allows, so the held-back change applies now.
                self.registry.flush(&plugin, now);
                Staged::default()
            }
            Due::Expire => self.tick(now),
        })
    }
}

fn reply(plugin: &str, id: RequestId, outcome: HostOutcome) -> (String, HostReply) {
    (plugin.to_owned(), HostReply { id, outcome })
}

fn error(name: HostErrorName, message: String) -> HostOutcome {
    HostOutcome::Error(HostError { name, message })
}
