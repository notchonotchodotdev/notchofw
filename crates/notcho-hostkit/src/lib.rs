//! notcho-hostkit — the decisions the Windows and Linux hosts share (ADR 0025, ADR 0026), pure
//! and platform free, as `NotchoHostKit` holds the macOS host's (spec §3.3, §5.2). Everything is
//! in the core's points, display-local with the origin top left (spec §6.1), except the physical
//! pixels the OS reports monitors and the pointer in, which `displays` converts.

pub mod accessibility;
pub mod alerts;
pub mod app_menu;
pub mod app_mode;
pub mod arrange;
pub mod click_through;
pub mod controls;
pub mod date_text;
pub mod developer_settings;
pub mod displays;
pub mod elements;
pub mod geometry;
pub mod host_text;
pub mod images;
pub mod interact;
pub mod keyboard;
pub mod layout;
pub mod login;
pub mod look;
pub mod mouse;
pub mod notices;
pub mod onboarding;
pub mod packages;
pub mod page_dots;
pub mod paint;
pub mod palette;
pub mod panels;
pub mod plugin_settings;
pub mod prompts;
pub mod render;
pub mod scroll;
pub mod settings;
pub mod shape;
pub mod sparkline;
pub mod spring;
pub mod store_settings;
pub mod text_edit;
pub mod trees;
pub mod urls;

/// Drops a frame older than the last one applied in its stream (spec §5.1 rule 4); the protocol
/// already defines it, so the hosts share that one.
pub use notcho_protocol::frame::FrameGate;
