//! Notch states (spec §8.1): what the state machine tracks, and the coarser state plugins see.

use serde::{Deserialize, Serialize};

/// Who opened the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub enum OpenedBy {
    User,
    Alert,
}

/// A state of the notch state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NotchState {
    Hidden,
    Idle,
    Peek,
    /// `focused` when the panel takes keyboard focus (opened by the hotkey or a click).
    Expanding {
        opened_by: OpenedBy,
        focused: bool,
    },
    Expanded {
        opened_by: OpenedBy,
        focused: bool,
    },
    Collapsing,
}

/// The state plugins see through `useNotchState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub enum PublicState {
    Hidden,
    Compact,
    Peek,
    Expanded,
}

impl NotchState {
    pub fn public(self) -> PublicState {
        match self {
            Self::Hidden => PublicState::Hidden,
            Self::Idle | Self::Collapsing => PublicState::Compact,
            Self::Peek => PublicState::Peek,
            Self::Expanding { .. } | Self::Expanded { .. } => PublicState::Expanded,
        }
    }
}
