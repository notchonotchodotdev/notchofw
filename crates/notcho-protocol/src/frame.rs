//! Frames the core sends to hosts (spec §5.3 rule 4, §8, §10.1). Every frame carries a sequence
//! number; a host drops a frame that is not newer than the last one it applied.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bridge::NotchAppearance;
use crate::geometry::{DisplayId, Rect};
use crate::state::NotchState;
use crate::tree::{self, Mode, Node, Slot, TreeError, error};

/// Longest render-frame text, in bytes (spec §10.2).
pub const MAX_FRAME_BYTES: usize = 262_144;

/// A frame's sequence number.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    ts_rs::TS,
)]
#[serde(transparent)]
pub struct Seq(u64);

impl Seq {
    pub fn new(n: u64) -> Self {
        Self(n)
    }

    pub fn get(self) -> u64 {
        self.0
    }

    /// The following number. It never wraps: at a billion frames a second a u64 lasts 584 years;
    /// should it ever run out it stays at the top, so no frame looks older than it is.
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }

    pub fn is_newer_than(self, other: Self) -> bool {
        self > other
    }
}

/// Numbers the frames the core sends (§5.1 rule 4): one counter for state and render frames
/// alike, starting at 1.
#[derive(Debug, Default)]
pub struct Sequencer(Seq);

impl Sequencer {
    /// The next frame's number.
    pub fn stamp(&mut self) -> Seq {
        self.0 = self.0.next();
        self.0
    }
}

/// For hosts: drops a frame unless it is newer than the last one applied in its stream. State
/// frames are a stream per display and render frames a stream per plugin, so a newer frame in one
/// stream never hides another's. The first frame of a stream is always applied.
#[derive(Debug, Default)]
pub struct FrameGate {
    states: HashMap<DisplayId, Seq>,
    renders: HashMap<String, Seq>,
}

impl FrameGate {
    /// Whether to apply `frame`; if so, it becomes its display's last applied frame.
    pub fn accept_state(&mut self, frame: &StateFrame) -> bool {
        newer(&mut self.states, &frame.display, frame.seq)
    }

    /// Whether to apply `frame`; if so, it becomes its plugin's last applied frame.
    pub fn accept_render(&mut self, frame: &RenderFrame) -> bool {
        newer(&mut self.renders, &frame.plugin, frame.seq)
    }
}

fn newer<K>(last: &mut HashMap<K, Seq>, key: &K, seq: Seq) -> bool
where
    K: Eq + std::hash::Hash + Clone,
{
    match last.get_mut(key) {
        Some(applied) if !seq.is_newer_than(*applied) => false,
        Some(applied) => {
            *applied = seq;
            true
        }
        None => {
            last.insert(key.clone(), seq);
            true
        }
    }
}

/// An animation spring (§8.2, §9.1). JSON input is clamped like `Spring::new`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase", from = "SpringJson")]
pub struct Spring {
    response: f64,
    damping_fraction: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpringJson {
    response: f64,
    damping_fraction: f64,
}

impl From<SpringJson> for Spring {
    fn from(s: SpringJson) -> Self {
        Self::new(s.response, s.damping_fraction)
    }
}

const DEFAULT_RESPONSE: f64 = 0.38;
const DEFAULT_DAMPING: f64 = 0.82;

impl Default for Spring {
    fn default() -> Self {
        Self {
            response: DEFAULT_RESPONSE,
            damping_fraction: DEFAULT_DAMPING,
        }
    }
}

impl Spring {
    /// Clamps `response` to 0.1–1.0 s and `damping_fraction` to 0.5–1.0; a value that is not
    /// finite takes the default.
    pub fn new(response: f64, damping_fraction: f64) -> Self {
        let clamp = |v: f64, min, max, default| {
            if v.is_finite() {
                v.clamp(min, max)
            } else {
                default
            }
        };
        Self {
            response: clamp(response, 0.1, 1.0, DEFAULT_RESPONSE),
            damping_fraction: clamp(damping_fraction, 0.5, 1.0, DEFAULT_DAMPING),
        }
    }

    pub fn response(self) -> f64 {
        self.response
    }

    pub fn damping_fraction(self) -> f64 {
        self.damping_fraction
    }
}

/// How a host moves to a new state.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Animation {
    /// Jump straight there (sleep, screen lock).
    None,
    Spring(Spring),
    /// Reduce Motion: a 150 ms cross-fade instead of a spring.
    CrossFade,
}

/// The notch's state and shape on one display (`HostPort::apply_state`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct StateFrame {
    pub seq: Seq,
    pub state: NotchState,
    pub display: DisplayId,
    /// The shape's frame in global coordinates.
    pub frame: Rect,
    pub animation: Animation,
    /// The look to draw and hit-test the shape with (§9.1), resolved and clamped by the core:
    /// every field is set, except `border` and `shadow` when there is none.
    pub appearance: NotchAppearance,
    /// Whose trees the notch shows (§9.5), as the core decided, so hosts never infer it. A
    /// frame from a core that predates it shows none.
    #[serde(default)]
    pub visible: VisiblePlugins,
}

/// The plugins whose trees a notch shows: the compact owner's compact slots at rest or at peek,
/// or the page's `expanded` slot while the panel opens, is open or collapses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct VisiblePlugins {
    pub compact: Option<String>,
    pub page: Option<String>,
    /// Every page in order (§9.2) while `page` shows, for the page dots; empty otherwise, and
    /// from a core that predates it.
    #[serde(default)]
    pub pages: Vec<String>,
}

/// A plugin's trees by slot (`HostPort::render`). A slot left out is unchanged; `None` empties it.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct RenderFrame {
    pub seq: Seq,
    pub plugin: String,
    /// The plugin's tree revision, which its UI events refer back to (§10.3).
    pub revision: u64,
    pub slots: BTreeMap<Slot, Option<Node>>,
}

impl RenderFrame {
    /// Parse and validate the `{ revision, slots }` a plugin rendered. The core sets `seq` and
    /// `plugin`; the warnings list everything dropped for forward compatibility.
    pub fn parse(
        seq: Seq,
        plugin: &str,
        json: &str,
        mode: Mode,
    ) -> Result<(Self, Vec<String>), TreeError> {
        if json.len() > MAX_FRAME_BYTES {
            return Err(error(
                "frame",
                format!(
                    "the frame is {} bytes, over the {MAX_FRAME_BYTES} bytes allowed",
                    json.len()
                ),
            ));
        }
        let value: Value = serde_json::from_str(json)
            .map_err(|e| error("frame", format!("not valid JSON: {e}")))?;
        let Value::Object(mut fields) = value else {
            return Err(error("frame", "a frame must be an object"));
        };
        let revision = fields
            .remove("revision")
            .and_then(|r| r.as_u64())
            .ok_or_else(|| error("frame", "`revision` must be a whole number of 0 or more"))?;
        let Some(Value::Object(mut trees)) = fields.remove("slots") else {
            return Err(error("frame", "`slots` must be an object"));
        };
        let mut warnings: Vec<String> = fields
            .keys()
            .map(|f| format!("frame: unknown field `{f}` dropped"))
            .collect();
        let mut slots = BTreeMap::new();
        for slot in Slot::ALL {
            if let Some(tree) = trees.remove(slot.name()) {
                let valid = tree::validate_value(slot, tree, mode)?;
                warnings.extend(valid.warnings);
                slots.insert(slot, valid.root);
            }
        }
        warnings.extend(
            trees
                .keys()
                .map(|s| format!("frame: unknown slot `{s}` dropped")),
        );
        Ok((
            Self {
                seq,
                plugin: plugin.into(),
                revision,
                slots,
            },
            warnings,
        ))
    }
}
