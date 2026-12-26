//! Monitors as the OS reports them, in physical pixels, and the core's points (spec §6.1,
//! ADR 0025): `NotchoHostKit`'s `Coordinates`, `Displays`, the monitor lookup of `Mouse`, and
//! `FullScreen` (ADR 0003).

use std::collections::HashSet;

use notcho_protocol::event::SystemEvent;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect as WireRect};

use crate::geometry::{PixelPoint, PixelRect, Point, Rect};

/// The largest expanded panel (360 pt, spec §9.1) and the largest shadow under it (64 pt), as
/// `NotchPanels` places each panel on macOS.
pub const STRIP_HEIGHT: f64 = 424.0;

/// One monitor: its bounds and work area in the OS's physical desktop space (Windows'
/// `rcMonitor` and `rcWork`, X11's RandR outputs), and its scale in pixels a point.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    id: DisplayId,
    rect: PixelRect,
    work: PixelRect,
    scale: f64,
    is_builtin: bool,
}

impl Monitor {
    /// `None` for what the core would refuse (spec §6.1): an empty monitor, or a scale that
    /// isn't a positive number.
    pub fn new(
        id: DisplayId,
        rect: PixelRect,
        work: PixelRect,
        scale: f64,
        is_builtin: bool,
    ) -> Option<Self> {
        let valid =
            rect.right > rect.left && rect.bottom > rect.top && scale.is_finite() && scale > 0.0;
        valid.then_some(Self {
            id,
            rect,
            work,
            scale,
            is_builtin,
        })
    }

    pub fn id(&self) -> &DisplayId {
        &self.id
    }

    /// Half-open (spec §6.1): the top edge is in, where a pointer pushed against the top of the
    /// screen sits; the bottom and right edges belong to the next monitor.
    pub fn contains(&self, p: PixelPoint) -> bool {
        self.rect.contains(p)
    }

    /// A physical point, such as the pointer's, in display-local points.
    pub fn local(&self, p: PixelPoint) -> Point {
        Point::new(
            f64::from(p.x - self.rect.left) / self.scale,
            f64::from(p.y - self.rect.top) / self.scale,
        )
    }

    /// A display-local rect, such as a window's, in physical pixels, rounded outward so it holds
    /// the whole rect.
    pub fn pixels(&self, r: Rect) -> PixelRect {
        let at = |v: f64, origin: i32, round: fn(f64) -> f64| origin + round(v * self.scale) as i32;
        PixelRect {
            left: at(r.x, self.rect.left, f64::floor),
            top: at(r.y, self.rect.top, f64::floor),
            right: at(r.max_x(), self.rect.left, f64::ceil),
            bottom: at(r.max_y(), self.rect.top, f64::ceil),
        }
    }

    /// The strip across the top of the monitor its window covers (spec §15.2): `STRIP_HEIGHT`
    /// tall, or the whole monitor when that is shorter. The shape moves inside it, so the window
    /// itself never moves.
    pub fn strip(&self) -> PixelRect {
        let r = self.rect;
        let height = (STRIP_HEIGHT * self.scale).ceil() as i32;
        PixelRect {
            bottom: r.bottom.min(r.top + height),
            ..r
        }
    }

    /// The monitor as the core takes it. Its bounds are its physical rect divided by its scale:
    /// monitors at different scales don't form one space of points, but the core only needs the
    /// primary at the origin and each display's own size (§6.1). Windows has no notch; a taskbar
    /// docked at the top is the menu bar.
    pub fn display_info(&self) -> DisplayInfo {
        let (r, s) = (self.rect, self.scale);
        let height = f64::from(r.bottom - r.top) / s;
        let bounds = WireRect::new(
            f64::from(r.left) / s,
            f64::from(r.top) / s,
            f64::from(r.right - r.left) / s,
            height,
        )
        .expect("integer pixels over a positive scale are finite");
        let menu_bar = (f64::from(self.work.top - r.top) / s).clamp(0.0, height);
        DisplayInfo::new(self.id.clone(), bounds, s, None, menu_bar, self.is_builtin)
            .expect("a non-empty monitor, a positive scale and a clamped menu bar are valid")
    }
}

/// The monitor under a physical point, if any.
pub fn monitor_at(monitors: &[Monitor], p: PixelPoint) -> Option<&Monitor> {
    monitors.iter().find(|m| m.contains(p))
}

/// A top-level window, in the same physical space as the monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub owner_pid: u32,
    pub bounds: PixelRect,
    /// The shell's desktop (Windows' `Progman` or `WorkerW`, X11's
    /// `_NET_WM_WINDOW_TYPE_DESKTOP`): it covers every monitor but isn't an app.
    pub is_desktop: bool,
}

/// The monitors, in their order, that show a full-screen app (spec §15.4, ADR 0003): one a
/// window covers whole, owned by neither notcho nor the shell. A maximised window leaves the
/// taskbar, so it doesn't count.
pub fn full_screen(windows: &[Window], monitors: &[Monitor], own_pid: u32) -> Vec<DisplayId> {
    let apps: Vec<&Window> = windows
        .iter()
        .filter(|w| w.owner_pid != own_pid && !w.is_desktop)
        .collect();
    monitors
        .iter()
        .filter(|m| apps.iter().any(|w| w.bounds.covers(m.rect)))
        .map(|m| m.id.clone())
        .collect()
}

/// The monitors last seen full screen, so the host sends `fullScreenChanged` per display only
/// when its state changes (spec §15.4, `NotchoHostKit`'s `SystemMonitor`).
#[derive(Debug, Default)]
pub struct FullScreenWatch {
    on: HashSet<DisplayId>,
}

impl FullScreenWatch {
    /// The changes since the last check, in monitor order. A display no longer connected is
    /// forgotten, with nothing sent for it.
    pub fn changed(
        &mut self,
        windows: &[Window],
        monitors: &[Monitor],
        own_pid: u32,
    ) -> Vec<SystemEvent> {
        let now: HashSet<DisplayId> = full_screen(windows, monitors, own_pid)
            .into_iter()
            .collect();
        let changes = monitors
            .iter()
            .map(Monitor::id)
            .filter(|id| now.contains(*id) != self.on.contains(*id))
            .map(|id| SystemEvent::FullScreenChanged {
                display: id.clone(),
                on: now.contains(id),
            })
            .collect();
        self.on = now;
        changes
    }
}

/// The displays last reported, so the host sends `displaysChanged` at launch and then only when
/// what the core is told changes (spec §15.4, `NotchoHostKit`'s `SystemMonitor`).
#[derive(Debug, Default)]
pub struct DisplaysWatch {
    reported: Option<Vec<DisplayInfo>>,
}

impl DisplaysWatch {
    /// The displays to report, if they changed. None are never reported, as while the monitors
    /// are off: the last ones stand.
    pub fn changed(&mut self, monitors: &[Monitor]) -> Option<Vec<DisplayInfo>> {
        let now: Vec<DisplayInfo> = monitors.iter().map(Monitor::display_info).collect();
        if now.is_empty() || self.reported.as_ref() == Some(&now) {
            return None;
        }
        self.reported = Some(now.clone());
        Some(now)
    }
}
