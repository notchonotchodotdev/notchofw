//! Render frames (spec §10.1, §10.2): a plugin's frames go to the host coalesced to at most 60 a
//! second, with only the slots that are visible (§9.5).

use std::collections::BTreeMap;
use std::time::Duration;

use notcho_protocol::frame::{RenderFrame, Sequencer};

use super::Visible;

/// The shortest gap between two of a plugin's frames: 60 a second (§10.2).
pub const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);

/// The frames plugins rendered that wait for [`Frames::take`], and when each plugin's last went.
#[derive(Debug, Default)]
pub struct Frames {
    held: BTreeMap<String, RenderFrame>,
    sent: BTreeMap<String, Duration>,
}

impl Frames {
    /// Holds a plugin's frame, merged into the one it already holds: the later revision and
    /// slots win, and slots the later frame left out stay. Returns when to call [`Self::take`].
    pub fn push(&mut self, frame: RenderFrame, now: Duration) -> Duration {
        let due = self
            .sent
            .get(&frame.plugin)
            .map_or(now, |&sent| now.max(sent + FRAME_INTERVAL));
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

    /// Drops the frame `plugin` holds, as it stopped. When its last frame went is kept, so a
    /// restart can't send faster than 60 a second.
    pub fn discard(&mut self, plugin: &str) {
        self.held.remove(plugin);
    }

    /// The held frames due by `now`, stamped by `seq`. Visibility is checked as they go, so a
    /// slot that stopped being visible since its plugin rendered it is dropped, and so is a frame
    /// left with no slot.
    pub fn take(
        &mut self,
        visible: Visible,
        now: Duration,
        seq: &mut Sequencer,
    ) -> Vec<RenderFrame> {
        let (due, waiting) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(plugin, _)| {
                self.sent
                    .get(plugin)
                    .is_none_or(|&sent| sent + FRAME_INTERVAL <= now)
            });
        self.held = waiting;
        let mut frames = Vec::new();
        for (plugin, mut frame) in due {
            frame.slots.retain(|&slot, _| visible.shows(&plugin, slot));
            if !frame.slots.is_empty() {
                frame.seq = seq.stamp();
                self.sent.insert(plugin, now);
                frames.push(frame);
            }
        }
        frames
    }
}
