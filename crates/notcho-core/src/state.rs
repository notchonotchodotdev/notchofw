//! The notch state machine (spec §8): a pure function from a state and an event to the next
//! state and the effects to carry out. Timers are effects, so the machine needs no clock, thread
//! or display; whoever drives it arms the timers and feeds their expiry back as events.

mod displays;
mod machine;
mod spring;

use std::time::Duration;

use notcho_protocol::event::{Key, PointerKind, SystemEvent};
use notcho_protocol::frame::{Animation, Spring};
use notcho_protocol::geometry::DisplayId;
use notcho_protocol::state::{NotchState, OpenedBy};

pub use displays::{DisplayChoice, Notches, notch_displays};
pub use machine::Machine;
pub use spring::{SETTLE_THRESHOLD, settle_time};

/// The machine's state: the notch state hosts see, plus what the machine remembers about input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notch {
    pub state: NotchState,
    /// Whether the pointer is over the notch shape (last `Enter` without an `Exit`).
    pub pointer_inside: bool,
    /// The screen is locked: the notch stays `Hidden` until it is unlocked.
    pub locked: bool,
    /// A full-screen app shows on the notch's display (ADR 0003).
    pub full_screen: bool,
}

impl Default for Notch {
    fn default() -> Self {
        Self {
            state: NotchState::Idle,
            pointer_inside: false,
            locked: false,
            full_screen: false,
        }
    }
}

/// The machine's timers. At most one of each runs; starting one that runs restarts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Timer {
    /// `hoverDelay` in `Peek`.
    Hover,
    /// `collapseDelay` with the pointer outside an expanded panel.
    Collapse,
    /// The expand or collapse animation's settle time (`AnimationSettled`).
    Settle,
    /// An alert panel's duration (§9.4).
    Alert,
}

/// What the machine reacts to.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Pointer(PointerKind),
    /// A key pressed while the panel is key.
    Key(Key),
    /// The panel gained (`true`) or lost keyboard focus.
    Focus(bool),
    /// `notch.collapse()` from the named plugin.
    Collapse(String),
    Elapsed(Timer),
    /// The global hotkey.
    Hotkey,
    /// The presentation manager granted the visible plugin an alert for this long (§9.4).
    Alert(Duration),
    /// The named plugin crashed, unloaded or was disabled. The context describes the world after:
    /// `has_pages` counts only the pages left.
    PluginGone(String),
    System(SystemEvent),
}

/// What the driver must do after a transition, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Arm the timer to fire once after the delay, replacing a running one.
    Start(Timer, Duration),
    /// Disarm the timer if it runs.
    Cancel(Timer),
    /// Send hosts a state frame for the new state, moving there with this animation.
    Present(Animation),
}

/// What a transition may consult besides the state and the event.
#[derive(Debug, Clone, PartialEq)]
pub struct Context<'a> {
    pub hover_delay: Duration,
    pub collapse_delay: Duration,
    pub spring: Spring,
    pub reduce_motion: bool,
    /// Whether any plugin has a page to expand to (§9.2).
    pub has_pages: bool,
    /// The plugin whose page the expanded panel shows.
    pub visible_plugin: Option<&'a str>,
    /// The display the notch is on; full screen elsewhere doesn't touch it.
    pub display: Option<&'a DisplayId>,
    /// The "hide in full screen" setting.
    pub hide_in_full_screen: bool,
}

impl Default for Context<'_> {
    /// The §8.2 defaults, with no pages and no display.
    fn default() -> Self {
        Self {
            hover_delay: Duration::from_millis(150),
            collapse_delay: Duration::from_millis(400),
            spring: Spring::default(),
            reduce_motion: false,
            has_pages: false,
            visible_plugin: None,
            display: None,
            hide_in_full_screen: true,
        }
    }
}

/// The §8.3 transition for `event` in `notch`. Any pair the table doesn't list leaves the state
/// as it is and has no effects.
#[must_use]
pub fn transition(notch: Notch, event: &Event, context: &Context) -> (Notch, Vec<Effect>) {
    use NotchState::{Collapsing, Expanded, Expanding, Hidden, Idle, Peek};
    use PointerKind::{Click, ClickOutside, Enter, Exit};

    let mut next = notch;
    let on_this_display = |display: &DisplayId| context.display.is_some_and(|this| this == display);
    match event {
        Event::Pointer(Enter) => next.pointer_inside = true,
        Event::Pointer(Exit) => next.pointer_inside = false,
        Event::System(SystemEvent::ScreenLocked) => next.locked = true,
        Event::System(SystemEvent::ScreenUnlocked) => next.locked = false,
        Event::System(SystemEvent::FullScreenChanged { display, on })
            if on_this_display(display) =>
        {
            next.full_screen = *on;
        }
        _ => {}
    }
    let must_hide = next.locked || (next.full_screen && context.hide_in_full_screen);
    let at_rest = if must_hide { Hidden } else { Idle };
    let (animation, settles_in) = motion(context);
    let present = Effect::Present(animation);
    let settle = Effect::Start(Timer::Settle, settles_in);
    let collapse = || {
        let effects = vec![
            Effect::Cancel(Timer::Collapse),
            Effect::Cancel(Timer::Alert),
            settle.clone(),
            present.clone(),
        ];
        (Collapsing, effects)
    };
    let (state, effects) = match (notch.state, event) {
        (Hidden, Event::System(SystemEvent::DidWake | SystemEvent::ScreenUnlocked))
            if !must_hide =>
        {
            (Idle, vec![present])
        }
        (Hidden, Event::System(SystemEvent::FullScreenChanged { display, .. }))
            if on_this_display(display) && !must_hide =>
        {
            (Idle, vec![present])
        }
        (state, Event::System(SystemEvent::ScreenLocked)) if state != Hidden => {
            return stop(next, Hidden);
        }
        (state, Event::System(SystemEvent::FullScreenChanged { display, on: true }))
            if state != Hidden && on_this_display(display) && must_hide =>
        {
            return stop(next, Hidden);
        }
        (
            Peek | Expanding { .. } | Expanded { .. } | Collapsing,
            Event::System(SystemEvent::WillSleep),
        ) => {
            return stop(next, at_rest);
        }
        (Idle, Event::Pointer(Enter)) => (
            Peek,
            vec![Effect::Start(Timer::Hover, context.hover_delay), present],
        ),
        (Peek, Event::Pointer(Exit)) => (Idle, vec![Effect::Cancel(Timer::Hover), present]),
        (Peek, Event::Elapsed(Timer::Hover)) if context.has_pages => {
            (expanding(false), vec![settle, present])
        }
        (Peek, Event::Pointer(Click(_)) | Event::Hotkey) if context.has_pages => (
            expanding(true),
            vec![Effect::Cancel(Timer::Hover), settle, present],
        ),
        (Collapsing, Event::Pointer(Enter)) => (expanding(false), vec![settle, present]),
        (Hidden | Idle | Collapsing, Event::Hotkey) if context.has_pages && !notch.locked => {
            (expanding(true), vec![settle, present])
        }
        (Expanding { .. } | Expanded { .. }, Event::Pointer(ClickOutside) | Event::Hotkey)
        | (
            Expanding { focused: true, .. } | Expanded { focused: true, .. },
            Event::Key(Key::Escape) | Event::Focus(false),
        )
        | (Expanded { .. }, Event::Elapsed(Timer::Collapse)) => collapse(),
        (Expanding { .. } | Expanded { .. }, Event::Collapse(plugin))
            if context.visible_plugin == Some(plugin.as_str()) =>
        {
            collapse()
        }
        (Idle | Peek, Event::Alert(duration)) => (
            NotchState::Expanding {
                opened_by: OpenedBy::Alert,
                focused: false,
            },
            vec![
                Effect::Cancel(Timer::Hover),
                Effect::Start(Timer::Alert, *duration),
                settle,
                present,
            ],
        ),
        // The pointer inside, or keyboard focus, keeps the panel as a user-opened one (§9.4).
        (
            Expanding {
                opened_by: OpenedBy::Alert,
                focused,
            },
            Event::Elapsed(Timer::Alert),
        ) if notch.pointer_inside || focused => (
            Expanding {
                opened_by: OpenedBy::User,
                focused,
            },
            vec![present],
        ),
        (
            Expanded {
                opened_by: OpenedBy::Alert,
                focused,
            },
            Event::Elapsed(Timer::Alert),
        ) if notch.pointer_inside || focused => (
            Expanded {
                opened_by: OpenedBy::User,
                focused,
            },
            vec![Effect::Present(Animation::None)],
        ),
        (
            Expanding {
                opened_by: OpenedBy::Alert,
                ..
            }
            | Expanded {
                opened_by: OpenedBy::Alert,
                ..
            },
            Event::Elapsed(Timer::Alert),
        ) => collapse(),
        // A user panel moves on to the next page, which the presentation manager shows; an alert
        // panel belongs to its plugin, so it collapses even with pages left (§8.3 rules).
        (Expanding { opened_by, .. } | Expanded { opened_by, .. }, Event::PluginGone(plugin))
            if context.visible_plugin == Some(plugin.as_str())
                && (opened_by == OpenedBy::Alert || !context.has_pages) =>
        {
            collapse()
        }
        // An alert panel waits for its duration instead (§8.3 rules).
        (
            Expanded {
                opened_by: OpenedBy::User,
                focused: false,
            },
            Event::Pointer(Exit),
        ) => (
            notch.state,
            vec![Effect::Start(Timer::Collapse, context.collapse_delay)],
        ),
        (Expanded { .. }, Event::Pointer(Enter)) => {
            (notch.state, vec![Effect::Cancel(Timer::Collapse)])
        }
        (
            Expanding {
                opened_by,
                focused: false,
            },
            Event::Focus(true),
        ) => (
            Expanding {
                opened_by,
                focused: true,
            },
            // Same target, so the host carries on with the running animation.
            vec![Effect::Cancel(Timer::Collapse), present],
        ),
        (
            Expanded {
                opened_by,
                focused: false,
            },
            Event::Focus(true),
        ) => (
            Expanded {
                opened_by,
                focused: true,
            },
            vec![
                Effect::Cancel(Timer::Collapse),
                Effect::Present(Animation::None),
            ],
        ),
        (Expanding { opened_by, focused }, Event::Elapsed(Timer::Settle)) => {
            let mut effects = vec![Effect::Present(Animation::None)];
            // A hover-opened panel the pointer already left (§8.3: Expanding, pointer exits).
            if opened_by == OpenedBy::User && !focused && !notch.pointer_inside {
                effects.push(Effect::Start(Timer::Collapse, context.collapse_delay));
            }
            (Expanded { opened_by, focused }, effects)
        }
        (Collapsing, Event::Elapsed(Timer::Settle)) => {
            (at_rest, vec![Effect::Present(Animation::None)])
        }
        _ => return (next, Vec::new()),
    };
    next.state = state;
    (next, effects)
}

/// Moves straight to `state` with every timer stopped, as sleep, lock and full screen do (§8.3: no
/// animation). The pointer is forgotten: hosts send no exit for a notch that disappears.
fn stop(mut notch: Notch, state: NotchState) -> (Notch, Vec<Effect>) {
    notch.state = state;
    notch.pointer_inside = false;
    let mut effects: Vec<Effect> = [Timer::Hover, Timer::Collapse, Timer::Settle, Timer::Alert]
        .map(Effect::Cancel)
        .into();
    effects.push(Effect::Present(Animation::None));
    (notch, effects)
}

/// Opening by hand; a click or the hotkey takes keyboard focus, a hover doesn't (§8.3 rules).
fn expanding(focused: bool) -> NotchState {
    NotchState::Expanding {
        opened_by: OpenedBy::User,
        focused,
    }
}

/// How hosts move to a new state and when that animation ends (§8.2): a spring and its settle
/// time, or under Reduce Motion a cross-fade.
fn motion(context: &Context) -> (Animation, Duration) {
    if context.reduce_motion {
        (Animation::CrossFade, CROSS_FADE)
    } else {
        let spring = context.spring;
        (
            Animation::Spring(spring),
            settle_time(spring.response(), spring.damping_fraction()),
        )
    }
}

/// The Reduce Motion cross-fade's length (§8.2).
const CROSS_FADE: Duration = Duration::from_millis(150);
