//! The trees the core renders (spec §10.1), kept per plugin and slot, and the ones a notch shows
//! (§9.5): `NotchoHostKit`'s `PanelContent`. The core's `Presenter::render` hands each frame over
//! as protocol JSON; frames come in order per plugin, and an older one is dropped (§5.1 rule 4).

use std::collections::{BTreeMap, HashMap};

use notcho_protocol::frame::{FrameGate, RenderFrame, Seq, VisiblePlugins};
use notcho_protocol::tree::{Mode, Slot};
use serde_json::Value;

use crate::render::RenderNode;

#[derive(Default)]
pub struct Trees {
    gate: FrameGate,
    plugins: HashMap<String, Rendered>,
}

#[derive(Default)]
struct Rendered {
    revision: u64,
    /// How many runs (loads) of the plugin came after its first.
    run: u32,
    slots: BTreeMap<Slot, RenderNode>,
}

/// A slot's tree as a notch shows it, with the plugin and revision its events go back to (§10.3).
#[derive(Debug, Clone, Copy)]
pub struct Shown<'a> {
    pub plugin: &'a str,
    pub revision: u64,
    /// The plugin's run that drew it: a new run draws the slot afresh, its controls' state
    /// dropped (`NotchoHostKit`'s `SlotOwner`).
    pub run: u32,
    pub tree: &'a RenderNode,
}

/// What a notch shows in each slot; `None` for an empty one.
#[derive(Debug, Clone, Copy, Default)]
pub struct Content<'a> {
    pub compact_leading: Option<Shown<'a>>,
    pub compact_trailing: Option<Shown<'a>>,
    pub expanded: Option<Shown<'a>>,
}

impl Trees {
    /// A `RenderFrame`'s JSON: its slots replace the plugin's (a slot left out is unchanged,
    /// `null` empties it). The plugin whose trees changed, `None` for a frame older than its last;
    /// an error, changing nothing, for one that doesn't parse.
    pub fn apply(&mut self, json: &str) -> Result<Option<String>, String> {
        let mut value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let fields = value.as_object_mut().ok_or("a frame must be an object")?;
        let seq = fields
            .remove("seq")
            .and_then(|s| s.as_u64())
            .ok_or("no `seq`")?;
        let plugin = fields
            .remove("plugin")
            .and_then(|p| p.as_str().map(str::to_owned))
            .ok_or("no `plugin`")?;
        // The core validated it already; this reads it into typed nodes.
        let (frame, _) =
            RenderFrame::parse(Seq::new(seq), &plugin, &value.to_string(), Mode::Production)
                .map_err(|e| e.to_string())?;
        if !self.gate.accept_render(&frame) {
            return Ok(None);
        }
        let known = self.plugins.contains_key(&plugin);
        let rendered = self.plugins.entry(plugin.clone()).or_default();
        // A revision not above the last starts a new run (spec §10.1): the old run's trees go.
        if known && frame.revision <= rendered.revision {
            rendered.slots.clear();
            rendered.run += 1;
        }
        rendered.revision = frame.revision;
        for (slot, root) in frame.slots {
            match root {
                Some(root) => rendered.slots.insert(slot, RenderNode::new(&root)),
                None => rendered.slots.remove(&slot),
            };
        }
        Ok(Some(plugin))
    }

    pub fn tree(&self, plugin: &str, slot: Slot) -> Option<&RenderNode> {
        self.plugins.get(plugin)?.slots.get(&slot)
    }

    /// The revision of `plugin`'s last frame.
    pub fn revision(&self, plugin: &str) -> Option<u64> {
        self.plugins.get(plugin).map(|r| r.revision)
    }

    /// What a notch showing `visible` draws: the compact owner's compact slots and the page's
    /// expanded slot, as the core decided.
    pub fn content(&self, visible: &VisiblePlugins) -> Content<'_> {
        let shown = |plugin: &Option<String>, slot| {
            let (plugin, rendered) = self.plugins.get_key_value(plugin.as_deref()?)?;
            Some(Shown {
                plugin,
                revision: rendered.revision,
                run: rendered.run,
                tree: rendered.slots.get(&slot)?,
            })
        };
        Content {
            compact_leading: shown(&visible.compact, Slot::CompactLeading),
            compact_trailing: shown(&visible.compact, Slot::CompactTrailing),
            expanded: shown(&visible.page, Slot::Expanded),
        }
    }
}
