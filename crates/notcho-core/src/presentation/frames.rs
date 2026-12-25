//! Render frames (spec §10.1, §10.2): a plugin's frames go to the host coalesced to at most 60 a
//! second, with only the slots that are visible (§9.5).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use notcho_protocol::frame::{RenderFrame, Seq, Sequencer};

use super::Visible;

/// The shortest gap between two of a plugin's frames: 60 a second (§10.2).
pub const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);

/// Numbers the frames the core sends (§5.1 rule 4), state and render alike, from 1. Clones share
/// the count: the composition root keeps one, so a core rebuilt after a crash carries on and
/// hosts' frame gates don't drop its frames as old (§3.1 rule 5).
#[derive(Debug, Clone, Default)]
pub struct Sequence(Arc<Mutex<Sequencer>>);

impl Sequence {
    /// The next frame's number.
    pub fn stamp(&self) -> Seq {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stamp()
    }
}

/// The frames plugins rendered that wait for [`Frames::take`], and each plugin's last slot: when
/// its last frame was due to go, so lateness waking up to send it doesn't slow the next.
#[derive(Debug, Default)]
pub struct Frames {
    held: BTreeMap<String, RenderFrame>,
    slots: BTreeMap<String, Duration>,
}

impl Frames {
    /// Holds a plugin's frame, merged into the one it already holds: the later revision and
    /// slots win, and slots the later frame left out stay. Returns when to call [`Self::take`].
    pub fn push(&mut self, frame: RenderFrame, now: Duration) -> Duration {
        let due = self
            .slots
            .get(&frame.plugin)
            .map_or(now, |&slot| now.max(slot + FRAME_INTERVAL));
        match self.held.get_mut(&frame.plugin) {
            Some(held) => {
                held.revision = frame.revision;
                held.slots.extend(frame.slots);
            }
            None => {
                self.held.insert(frame.plugin.clone(), frame);
            }
        }
        due
    }

    /// Drops the frame `plugin` holds, as it stopped. Its last slot is kept, so a restart can't
    /// send faster than 60 a second.
    pub fn discard(&mut self, plugin: &str) {
        self.held.remove(plugin);
    }

    /// Drops all kept for uninstalled `plugin`, so one installed again renders at once.
    pub fn forget(&mut self, plugin: &str) {
        self.held.remove(plugin);
        self.slots.remove(plugin);
    }

    /// The held frames due by `now`, stamped by `seq`. Visibility is checked as they go, so a
    /// slot that stopped being visible since its plugin rendered it is dropped, and so is a frame
    /// left with no slot.
    pub fn take(&mut self, visible: Visible, now: Duration, seq: &Sequence) -> Vec<RenderFrame> {
        let (due, waiting) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(plugin, _)| {
                self.slots
                    .get(plugin)
                    .is_none_or(|&slot| slot + FRAME_INTERVAL <= now)
            });
        self.held = waiting;
        let mut frames = Vec::new();
        for (plugin, mut frame) in due {
            frame.slots.retain(|&slot, _| visible.shows(&plugin, slot));
            if !frame.slots.is_empty() {
                frame.seq = seq.stamp();
                // The slot after the last, unless this frame went an interval or more after it
                // (an idle gap, or a late wake-up): then from now, so it never bursts to catch up.
                let slot = self
                    .slots
                    .get(&plugin)
                    .map(|&last| last + FRAME_INTERVAL)
                    .filter(|&next| now < next + FRAME_INTERVAL)
                    .unwrap_or(now);
                self.slots.insert(plugin, slot);
                frames.push(frame);
            }
        }
        frames
    }
}
