//! Alerts (spec §9.4): `notch.expand` asks to open a plugin's page without user action.

use std::collections::BTreeMap;
use std::time::Duration;

use notcho_protocol::state::NotchState;

use crate::state::Notch;

use super::Registry;

/// What a `notch.expand` request got at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// The plugin may not alert: reject the call with a permission error.
    NotPermitted,
    /// Resolve the promise `false` now.
    Refused,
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

/// What [`Alerts::grant`] decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grant {
    pub shown: Option<Granted>,
    /// Plugins whose queued alert resolves `false`.
    pub refused: Vec<String>,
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
    /// `notch.expand({ duration })` from plugin `id` at `now`. Every accepted alert waits for
    /// [`Self::grant`], so alerts made in the same tick are weighed against each other.
    pub fn request(
        &mut self,
        registry: &Registry,
        id: &str,
        millis: Option<f64>,
        now: Duration,
    ) -> Request {
        let Some(plugin) = registry.plugin(id) else {
            return Request::Refused;
        };
        if !plugin.may_alert {
            return Request::NotPermitted;
        }
        let too_soon = self
            .last
            .get(id)
            .is_some_and(|&last| now.saturating_sub(last) < ALERT_INTERVAL);
        if !plugin.has_page || too_soon || self.queue.iter().any(|q| q.plugin == id) {
            return Request::Refused;
        }
        self.last.insert(id.to_owned(), now);
        let expires = now + QUEUE_TTL;
        self.queue.push(Queued {
            plugin: id.to_owned(),
            duration: alert_duration(millis),
            expires,
        });
        Request::Queued { expires }
    }

    /// Shows the queued alert with the highest priority if the panel is closed and
    /// the pointer is away, and refuses those
    /// that are gone, expired, or (with the panel closed) below the compact owner's priority.
    /// Call it after each tick's other events.
    pub fn grant(&mut self, registry: &Registry, notch: Notch, now: Duration) -> Grant {
        let mut refused = self.expire(now);
        // A user pointing at the notch beats an alert (§9.4 rule 5), so it waits in the queue.
        if notch.state != NotchState::Idle || notch.pointer_inside {
            return Grant {
                shown: None,
                refused,
            };
        }
        // User order overrides category, so compare the registry's priority, not the number.
        let owner = registry
            .compact_owner()
            .and_then(|id| registry.priority(id));
        let (showable, rest): (Vec<Queued>, Vec<Queued>) =
            std::mem::take(&mut self.queue).into_iter().partition(|q| {
                registry
                    .priority(&q.plugin)
                    .is_some_and(|priority| owner.is_none_or(|owner| priority <= owner))
            });
        let ranked = registry.by_priority();
        let rank = |id: &str| ranked.iter().position(|&ranked| ranked == id);
        refused.extend(rest.into_iter().map(|q| q.plugin));
        self.queue = showable;
        self.queue.sort_by_key(|q| rank(&q.plugin));
        let shown = (!self.queue.is_empty()).then(|| {
            let q = self.queue.remove(0);
            Granted {
                plugin: q.plugin,
                duration: q.duration,
            }
        });
        Grant { shown, refused }
    }

    /// Drops the alerts queued for 60 s by `now`, returning their plugins.
    pub fn expire(&mut self, now: Duration) -> Vec<String> {
        let (expired, waiting) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(|q| q.expires <= now);
        self.queue = waiting;
        expired.into_iter().map(|q: Queued| q.plugin).collect()
    }

    /// Drops plugin `id`'s queued alert, which resolves `false`; `false` if it had none.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.queue.len();
        self.queue.retain(|q| q.plugin != id);
        self.queue.len() < before
    }
}
