//! The stage (spec §9, §10.2): what plugins put on the notch. It sends their frames on timers, at
//! most 60 a second with only the slots visible then; serves their `notch.*` calls; and weighs
//! their alerts once a tick. What the notch shows comes from whoever drives the state machine,
//! through [`Stage::show`].

use std::collections::BTreeMap;
use std::time::Duration;

use notcho_protocol::bridge::{CompactSize, ExpandedSize, HostApi, HostOutcome, HostReply};
use notcho_protocol::bridge::{HostCall as PluginCall, HostError, HostErrorName, NotchAppearance};
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{RenderFrame, Seq, Spring};
use notcho_protocol::geometry::{DisplayInfo, Rect};
use notcho_protocol::state::NotchState;
use notcho_protocol::tree::Slot;
use notcho_protocol::wire::{AlertDecision, Arbitration, CompactOwnership, PluginArbitration};
use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use super::{
    Alerts, Frames, Granted, Ownership, Plugin, Registry, Request, Sequence, SetActive, Visible,
};
use crate::geometry::{self, panel_size, slot_width};
use crate::host::HostCall;
use crate::scheduler::{Scheduler, TimerId};
use crate::services::settings::UserSettings;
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

/// What a plugin set with `notch.setCompactSize`, `setExpandedSize` and `setAppearance`.
#[derive(Debug, Default)]
struct Look {
    compact: Option<CompactSize>,
    expanded: Option<ExpandedSize>,
    appearance: NotchAppearance,
}

#[derive(Debug, Default)]
pub struct Stage {
    registry: Registry,
    frames: Frames,
    alerts: Alerts,
    seq: Sequence,
    timers: BTreeMap<TimerId, Due>,
    /// The `notch.expand` call each queued alert answers.
    expanding: BTreeMap<String, RequestId>,
    notch: Notch,
    page: Option<String>,
    looks: BTreeMap<String, Look>,
    /// Each plugin's latest alert decision, for [`Self::arbitration`].
    decisions: BTreeMap<String, AlertDecision>,
}

impl Stage {
    /// An empty stage that numbers frames on `seq`.
    #[must_use]
    pub fn new(seq: Sequence) -> Self {
        Self {
            seq,
            ..Self::default()
        }
    }

    /// Loads a plugin into the presentation registry, replacing one with the same id.
    pub fn add(&mut self, plugin: Plugin) {
        self.registry.add(plugin);
    }

    /// The user's priority order from Settings, highest first (§9.3).
    pub fn set_user_order(&mut self, order: Vec<String>) {
        self.registry.set_user_order(order);
    }

    /// See [`Registry::set_may_alert`]. A queued alert of a plugin that may no longer alert is
    /// refused at the next [`Self::tick`].
    pub fn set_may_alert(&mut self, id: &str, may_alert: bool) {
        self.registry.set_may_alert(id, may_alert);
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

    /// The frame hosts draw `state` in on `display`, and its resolved look: the compact owner's
    /// slot width and appearance over the `user`'s, the visible page's panel size (§9.1).
    #[must_use]
    pub fn shape(
        &self,
        display: &DisplayInfo,
        state: NotchState,
        user: &UserSettings,
    ) -> (Rect, NotchAppearance) {
        let look = |plugin: Option<&str>| plugin.and_then(|p| self.looks.get(p));
        let owner = self.registry.compact_owner();
        let owners = look(owner);
        let width = owner.map(|_| slot_width(owners.and_then(|l| l.compact), user.compact_width));
        let panel = panel_size(look(self.page.as_deref()).and_then(|l| l.expanded));
        let unset = NotchAppearance::default();
        let plugins = owners.map_or(&unset, |l| &l.appearance);
        let appearance = geometry::appearance(plugins, &user.appearance, panel.height());
        let frames = geometry::Frames::new(display, width, panel, &appearance);
        (frames.of(state), appearance)
    }

    /// The spring the notch moves with: the compact owner's, else the `user`'s, else the default.
    #[must_use]
    pub fn spring(&self, user: &NotchAppearance) -> Spring {
        let owner = self.registry.compact_owner();
        let owners = owner.and_then(|p| self.looks.get(p)?.appearance.spring);
        owners.or(user.spring).unwrap_or_default()
    }

    /// The next frame number: state frames share the render frames' sequence (§5.1).
    pub fn stamp(&self) -> Seq {
        self.seq.stamp()
    }

    /// Holds a frame a plugin rendered until its slot of the 60 a second comes. The SDK's first
    /// frame has every slot the definition has, so one with `expanded` gives the plugin a page.
    pub fn rendered(&mut self, frame: RenderFrame, now: Duration, timers: &dyn Scheduler) {
        let plugin = frame.plugin.clone();
        let page = frame.slots.contains_key(&Slot::Expanded);
        self.registry.rendered(&plugin, page);
        let due = self.frames.push(frame, now);
        let armed = self.armed(|d| matches!(d, Due::Send(p) if *p == plugin));
        if !armed {
            let timer = timers.set_timeout(due.saturating_sub(now));
            self.timers.insert(timer, Due::Send(plugin));
        }
    }

    /// Serves a `notch.*` call that passed the permission check, so `notch.expand` was granted.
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
                    let deferred = self.registry.set_active(plugin, on, now);
                    // The armed flush applies the latest request, so one timer is enough.
                    let armed = self.armed(|d| matches!(d, Due::Flush(p) if p == plugin));
                    if let (SetActive::Deferred { until }, false) = (deferred, armed) {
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
                    Request::Refused(refusal) => {
                        let refused = AlertDecision::Refused(refusal.into());
                        self.decisions.insert(plugin.to_owned(), refused);
                        HostOutcome::Ok(Json::Bool(false))
                    }
                }
            }
            HostApi::NotchCollapse => {
                staged.events.push(Event::Collapse(plugin.to_owned()));
                HostOutcome::Ok(Json::Null)
            }
            HostApi::NotchSetCompactSize => {
                self.keep(plugin, call.args, |look, size| look.compact = Some(size))
            }
            HostApi::NotchSetExpandedSize => {
                self.keep(plugin, call.args, |look, size| look.expanded = Some(size))
            }
            HostApi::NotchSetAppearance => self.keep(plugin, call.args, |look, partial| {
                look.appearance = merge(partial, std::mem::take(&mut look.appearance));
            }),
            api => error(
                HostErrorName::TypeError,
                format!("`{}` isn't a notch API", api.name()),
            ),
        };
        staged.replies.push(reply(plugin, call.id, outcome));
        staged
    }

    /// Weighs the queued alerts, after a tick's other events (§9.4).
    pub fn tick(&mut self, now: Duration) -> Staged {
        let grant = self.alerts.grant(&self.registry, self.notch, now);
        let decided = grant
            .shown
            .iter()
            .map(|g| (&g.plugin, AlertDecision::Shown));
        let refused = grant
            .refused
            .iter()
            .map(|(plugin, refusal)| (plugin, AlertDecision::Refused(refusal.clone().into())));
        let waiting = grant
            .waiting
            .iter()
            .map(|(plugin, wait)| (plugin, AlertDecision::Waiting(wait.clone().into())));
        for (plugin, decision) in decided.chain(refused).chain(waiting) {
            self.decisions.insert(plugin.clone(), decision);
        }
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
        self.replaced(plugin);
        Staged {
            events: vec![Event::PluginGone(plugin.to_owned())],
            ..Staged::default()
        }
    }

    /// The plugin stopped and a new copy of it is already starting in its place (a hot reload or
    /// restart, an update): what its sandbox held goes, as for [`Self::gone`], but it keeps its
    /// place on the stage, so the notch goes on showing its page and compact slots.
    pub fn replaced(&mut self, plugin: &str) {
        self.frames.discard(plugin);
        self.alerts.remove(plugin);
        self.expanding.remove(plugin);
        self.looks.remove(plugin);
        self.decisions.remove(plugin);
    }

    /// For each plugin on the stage, by priority: whether it owns the compact slots, and its
    /// latest alert's decision (§9.4 rule 8), for the simulator's arbitration panel (§16).
    #[must_use]
    pub fn arbitration(&self) -> Arbitration {
        let plugins = self.registry.by_priority().into_iter().map(|plugin| {
            let compact = match self.registry.ownership(plugin) {
                Some(Ownership::Owner) => CompactOwnership::Owner,
                Some(Ownership::OutRanked { by }) => CompactOwnership::OutRanked(by),
                _ => CompactOwnership::Inactive,
            };
            PluginArbitration {
                plugin: plugin.to_owned(),
                compact,
                alert: self.decisions.get(plugin).cloned(),
            }
        });
        Arbitration {
            plugins: plugins.collect(),
        }
    }

    /// Drops what the stage keeps of an uninstalled plugin across restarts: when its last frame
    /// went and when it last alerted. Call [`Self::gone`] for it first.
    pub fn forget(&mut self, plugin: &str) {
        self.frames.forget(plugin);
        self.alerts.forget(plugin);
    }

    /// Handles `timer` if it is the stage's; `None` if it isn't.
    pub fn on_timer(&mut self, timer: TimerId, now: Duration) -> Option<Staged> {
        Some(match self.timers.remove(&timer)? {
            Due::Send(_) => {
                let owner = self.registry.compact_owner();
                let visible = Visible::of(self.notch.state, owner, self.page.as_deref());
                let frames = self.frames.take(visible, now, &self.seq);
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

impl Stage {
    /// Whether a timer `is` the one wanted is armed.
    fn armed(&self, is: impl Fn(&Due) -> bool) -> bool {
        self.timers.values().any(is)
    }

    /// Parses `args` and keeps them in `plugin`'s look; ones that don't parse are a `TypeError`.
    fn keep<T: DeserializeOwned>(
        &mut self,
        plugin: &str,
        args: Json,
        set: impl FnOnce(&mut Look, T),
    ) -> HostOutcome {
        match serde_json::from_value(args) {
            Ok(value) => {
                set(self.looks.entry(plugin.to_owned()).or_default(), value);
                HostOutcome::Ok(Json::Null)
            }
            Err(e) => error(HostErrorName::TypeError, e.to_string()),
        }
    }
}

/// `later` over `earlier`, field by field (§9.1).
fn merge(later: NotchAppearance, earlier: NotchAppearance) -> NotchAppearance {
    NotchAppearance {
        corner_radius: later.corner_radius.or(earlier.corner_radius),
        position: later.position.or(earlier.position),
        offset: later.offset.or(earlier.offset),
        background: later.background.or(earlier.background),
        border: later.border.or(earlier.border),
        shadow: later.shadow.or(earlier.shadow),
        spring: later.spring.or(earlier.spring),
    }
}

fn reply(plugin: &str, id: RequestId, outcome: HostOutcome) -> (String, HostReply) {
    (plugin.to_owned(), HostReply { id, outcome })
}

fn error(name: HostErrorName, message: String) -> HostOutcome {
    HostOutcome::Error(HostError { name, message })
}
