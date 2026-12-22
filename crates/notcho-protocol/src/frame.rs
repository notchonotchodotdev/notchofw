//! Frames the core sends to hosts (spec §5.3 rule 4, §8, §10.1). Every frame carries a sequence
//! number; a host drops a frame that is not newer than the last one it applied.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
