//! Alerts (spec §9.4): `notch.expand` asks to open a plugin's page without user action.

use std::collections::BTreeMap;
use std::time::Duration;

use notcho_protocol::state::NotchState;
use notcho_protocol::wire::AlertReason;

use crate::state::Notch;

use super::Registry;

/// What a `notch.expand` request got at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Resolve the promise `false` now.
    Refused(Refusal),
    /// Waiting for [`Alerts::grant`]. Call [`Alerts::expire`] at `expires`.
    Queued { expires: Duration },
}

/// An alert to show now: send the state machine `Event::Alert(duration)` with `plugin`'s page
/// visible, and resolve its promise `true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Granted {
    pub plugin: String,
    pub duration: Duration,
}

/// What [`Alerts::grant`] decided, with a reason for each alert it didn't show (§16).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grant {
    pub shown: Option<Granted>,
    /// Plugins whose queued alert resolves `false`.
    pub refused: Vec<(String, Refusal)>,
    /// Plugins whose alert stays queued, in the order they will show.
    pub waiting: Vec<(String, Wait)>,
}

/// Why an alert resolves `false`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The plugin isn't loaded, or unloaded while its alert waited.
    NotLoaded,
    /// The plugin's first frame had no page to show.
    NoPage,
    /// The plugin's last accepted alert came less than 30 s ago.
    TooSoon,
    /// The plugin's earlier alert is still queued.
    AlreadyQueued,
    /// The alert waited 60 s.
    Expired,
    /// The user revoked `notch.alert` while it waited.
    Revoked,
    /// The panel was closed and `owner`, the compact owner, has a higher priority.
    BelowOwner { owner: String },
}

/// Why a queued alert still waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wait {
    /// The panel is open, opening, collapsing or hidden.
    NotchBusy,
    /// The user's pointer is over the notch (§9.4 rule 5).
    UserPointing,
    /// `by` has a higher priority, or showed in this tick.
    OutRanked { by: String },
    /// The plugin hasn't sent its first frame, which says whether it has a page: it asked in
    /// `onLoad`, which runs before the SDK sends it.
    FirstFrame,
}

impl From<Refusal> for AlertReason {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::NotLoaded => Self::NotLoaded,
            Refusal::NoPage => Self::NoPage,
            Refusal::TooSoon => Self::TooSoon,
            Refusal::AlreadyQueued => Self::AlreadyQueued,
            Refusal::Expired => Self::Expired,
            Refusal::Revoked => Self::Revoked,
            Refusal::BelowOwner { owner } => Self::BelowOwner(owner),
        }
    }
}

impl From<Wait> for AlertReason {
    fn from(wait: Wait) -> Self {
        match wait {
            Wait::NotchBusy => Self::NotchBusy,
            Wait::UserPointing => Self::UserPointing,
            Wait::OutRanked { by } => Self::OutRanked(by),
            Wait::FirstFrame => Self::FirstFrame,
        }
    }
}

/// An alert's default and longest duration (§9.4).
const DEFAULT_DURATION: Duration = Duration::from_secs(4);
const MAX_DURATION: Duration = Duration::from_secs(8);
/// At most one alert per plugin in this window (§9.4).
const ALERT_INTERVAL: Duration = Duration::from_secs(30);
/// How long a queued alert waits for the panel to close (§9.4).
const QUEUE_TTL: Duration = Duration::from_secs(60);

/// How long an alert stays open, from `notch.expand`'s milliseconds: 4 s when left out, not
/// positive or not a number, and at most 8 s.
#[must_use]
pub fn alert_duration(millis: Option<f64>) -> Duration {
    match millis {
        Some(millis) if millis > 0.0 => Duration::try_from_secs_f64(millis / 1_000.0)
            .map_or(MAX_DURATION, |d| d.min(MAX_DURATION)),
        _ => DEFAULT_DURATION,
    }
}

/// The queued alerts and when each plugin last alerted.
#[derive(Debug, Default)]
pub struct Alerts {
    /// One per plugin, in request order.
    queue: Vec<Queued>,
    /// When each plugin's last accepted request came; kept across reloads so they don't reset it.
    last: BTreeMap<String, Duration>,
}

#[derive(Debug)]
struct Queued {
    plugin: String,
    duration: Duration,
    expires: Duration,
}

impl Alerts {
    /// `notch.expand({ duration })` from plugin `id` at `now`, which passed the permission check.
    /// Every accepted alert waits for [`Self::grant`], so alerts made in the same tick are weighed
    /// against each other.
    pub fn request(
        &mut self,
        registry: &Registry,
        id: &str,
        millis: Option<f64>,
        now: Duration,
    ) -> Request {
        let Some(plugin) = registry.plugin(id) else {
            return Request::Refused(Refusal::NotLoaded);
        };
        let too_soon = self
            .last
            .get(id)
            .is_some_and(|&last| now.saturating_sub(last) < ALERT_INTERVAL);
        let refusal = if registry.has_rendered(id) && !plugin.has_page {
            Refusal::NoPage
        } else if too_soon {
            Refusal::TooSoon
        } else if self.queue.iter().any(|q| q.plugin == id) {
            Refusal::AlreadyQueued
        } else {
            self.last.insert(id.to_owned(), now);
            let expires = now + QUEUE_TTL;
            self.queue.push(Queued {
                plugin: id.to_owned(),
                duration: alert_duration(millis),
                expires,
            });
            return Request::Queued { expires };
        };
        Request::Refused(refusal)
    }

    /// Shows the queued alert with the highest priority if the panel is closed and the pointer is
    /// away, and refuses those that are gone, expired, or (with the panel closed) below the
    /// compact owner's priority. Call it after each tick's other events.
    pub fn grant(&mut self, registry: &Registry, notch: Notch, now: Duration) -> Grant {
        let mut refused: Vec<(String, Refusal)> = self
            .expire(now)
            .into_iter()
            .map(|plugin| (plugin, Refusal::Expired))
            .collect();
        let ranked = registry.by_priority();
        let rank = |id: &str| ranked.iter().position(|&ranked| ranked == id);
        let (queue, gone): (Vec<Queued>, Vec<Queued>) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(|q| rank(&q.plugin).is_some());
        refused.extend(gone.into_iter().map(|q| (q.plugin, Refusal::NotLoaded)));
        let may_alert = |q: &Queued| registry.plugin(&q.plugin).is_some_and(|p| p.may_alert);
        let (queue, revoked): (Vec<Queued>, Vec<Queued>) = queue.into_iter().partition(may_alert);
        refused.extend(revoked.into_iter().map(|q| (q.plugin, Refusal::Revoked)));
        let (queue, unframed): (Vec<Queued>, Vec<Queued>) = queue
            .into_iter()
            .partition(|q| registry.has_rendered(&q.plugin));
        let has_page = |q: &Queued| registry.plugin(&q.plugin).is_some_and(|p| p.has_page);
        let (mut queue, pageless): (Vec<Queued>, Vec<Queued>) =
            queue.into_iter().partition(has_page);
        refused.extend(pageless.into_iter().map(|q| (q.plugin, Refusal::NoPage)));
        queue.sort_by_key(|q| rank(&q.plugin));
        let mut grant = self.weigh(registry, notch, queue, refused);
        let first_frame = unframed
            .iter()
            .map(|q| (q.plugin.clone(), Wait::FirstFrame));
        grant.waiting.extend(first_frame);
        self.queue.extend(unframed);
        grant
    }

    /// Picks the alert to show from `queue`, the alerts with a page in priority order, adding
    /// those below the compact owner to `refused`, and keeps the rest queued.
    fn weigh(
        &mut self,
        registry: &Registry,
        notch: Notch,
        mut queue: Vec<Queued>,
        mut refused: Vec<(String, Refusal)>,
    ) -> Grant {
        // A user pointing at the notch beats an alert (§9.4 rule 5), so it waits in the queue.
        let blocked = match notch.state {
            NotchState::Idle | NotchState::Peek if notch.pointer_inside => Some(Wait::UserPointing),
            NotchState::Idle => None,
            _ => Some(Wait::NotchBusy),
        };
        if let Some(wait) = blocked {
            let waiting = queue
                .iter()
                .map(|q| (q.plugin.clone(), wait.clone()))
                .collect();
            self.queue = queue;
            return Grant {
                shown: None,
                refused,
                waiting,
            };
        }
        if let Some(owner) = registry.compact_owner() {
            // User order overrides category, so compare the registry's priority, not the number.
            let owner_priority = registry.priority(owner);
            let (showable, below): (Vec<Queued>, Vec<Queued>) = queue
                .into_iter()
                .partition(|q| registry.priority(&q.plugin) <= owner_priority);
            refused.extend(below.into_iter().map(|q| {
                let owner = owner.to_owned();
                (q.plugin, Refusal::BelowOwner { owner })
            }));
            queue = showable;
        }
        let shown = (!queue.is_empty()).then(|| queue.remove(0));
        let waiting = shown.as_ref().map_or_else(Vec::new, |shown| {
            let by = &shown.plugin;
            let out_ranked = |q: &Queued| (q.plugin.clone(), Wait::OutRanked { by: by.clone() });
            queue.iter().map(out_ranked).collect()
        });
        self.queue = queue;
        Grant {
            shown: shown.map(|q| Granted {
                plugin: q.plugin,
                duration: q.duration,
            }),
            refused,
            waiting,
        }
    }

    /// Drops the alerts queued for 60 s by `now`, returning their plugins.
    pub fn expire(&mut self, now: Duration) -> Vec<String> {
        let (expired, waiting) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(|q| q.expires <= now);
        self.queue = waiting;
        expired.into_iter().map(|q: Queued| q.plugin).collect()
    }

    /// Forgets when uninstalled plugin `id` last alerted.
    pub fn forget(&mut self, id: &str) {
        self.last.remove(id);
    }

    /// Drops plugin `id`'s queued alert, which resolves `false`; `false` if it had none.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.queue.len();
        self.queue.retain(|q| q.plugin != id);
        self.queue.len() < before
    }
}
