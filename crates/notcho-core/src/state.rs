//! The notch state machine (spec §8): a pure function from a state and an event to the next
//! state and the effects to carry out. Timers are effects, so the machine needs no clock, thread
//! or display; whoever drives it arms the timers and feeds their expiry back as events.

mod machine;

use std::time::Duration;

use notcho_protocol::event::{Key, PointerKind};
use notcho_protocol::frame::{Animation, Spring};
use notcho_protocol::state::{NotchState, OpenedBy};

pub use machine::Machine;

/// The machine's state: the notch state hosts see, plus what the machine remembers about input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notch {
    pub state: NotchState,
    /// Whether the pointer is over the notch shape (last `Enter` without an `Exit`).
    pub pointer_inside: bool,
}

impl Default for Notch {
    fn default() -> Self {
        Self {
            state: NotchState::Idle,
            pointer_inside: false,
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
}

impl Default for Context<'_> {
    /// The §8.2 defaults, with no pages.
    fn default() -> Self {
        Self {
            hover_delay: Duration::from_millis(150),
            collapse_delay: Duration::from_millis(400),
            spring: Spring::default(),
            reduce_motion: false,
            has_pages: false,
            visible_plugin: None,
        }
    }
}

/// The §8.3 transition for `event` in `notch`. Any pair the table doesn't list leaves the state
/// as it is and has no effects.
#[must_use]
pub fn transition(notch: Notch, event: &Event, context: &Context) -> (Notch, Vec<Effect>) {
    use NotchState::{Idle, Peek};
    use PointerKind::{Click, Enter, Exit};

    let mut next = notch;
    match event {
        Event::Pointer(Enter) => next.pointer_inside = true,
        Event::Pointer(Exit) => next.pointer_inside = false,
        _ => {}
    }
    let present = Effect::Present(animation(context));
    let (state, effects) = match (notch.state, event) {
        (Idle, Event::Pointer(Enter)) => (
            Peek,
            vec![Effect::Start(Timer::Hover, context.hover_delay), present],
        ),
        (Peek, Event::Pointer(Exit)) => (Idle, vec![Effect::Cancel(Timer::Hover), present]),
        (Peek, Event::Elapsed(Timer::Hover)) if context.has_pages => {
            (expanding(false), vec![present])
        }
        (Peek, Event::Pointer(Click(_))) if context.has_pages => {
            (expanding(true), vec![Effect::Cancel(Timer::Hover), present])
        }
        _ => return (next, Vec::new()),
    };
    next.state = state;
    (next, effects)
}

/// Opening by hand; a click takes keyboard focus, a hover doesn't (§8.3 rules).
fn expanding(focused: bool) -> NotchState {
    NotchState::Expanding {
        opened_by: OpenedBy::User,
        focused,
    }
}

/// How hosts move between states (§8.2).
fn animation(context: &Context) -> Animation {
    if context.reduce_motion {
        Animation::CrossFade
    } else {
        Animation::Spring(context.spring)
    }
}
