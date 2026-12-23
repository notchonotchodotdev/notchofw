//! The state machine's driver (spec §8): it arms the machine's timers on the `Scheduler` port and
//! turns their expiry back into events. Timing is checked on the virtual clock.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::state::{Context, Event, Machine};
use notcho_protocol::event::{PointerKind, SystemEvent};
use notcho_protocol::frame::{Animation, Spring};
use notcho_protocol::state::{NotchState, OpenedBy};

const HOVER: Duration = Duration::from_millis(150);

struct Rig {
    clock: Arc<VirtualClock>,
    timers: ClockScheduler,
    machine: Machine,
    context: Context<'static>,
}

impl Rig {
    fn new() -> Self {
        let clock = Arc::new(VirtualClock::new(UNIX_EPOCH));
        let timers = ClockScheduler::new(Arc::clone(&clock) as Arc<dyn Clock>);
        Self {
            clock,
            timers,
            machine: Machine::default(),
            context: Context {
                has_pages: true,
                ..Context::default()
            },
        }
    }

    fn send(&mut self, kind: PointerKind) -> Option<Animation> {
        self.machine
            .handle(&Event::Pointer(kind), &self.context, &self.timers)
    }

    /// Lets `by` pass, then fires every due timer, as the actor does. Returns how many fired.
    fn advance(&mut self, by: Duration) -> usize {
        self.clock.advance(by);
        let mut due = Vec::new();
        self.timers.fire_due(&mut |id| due.push(id));
        for id in &due {
            self.machine.fire(*id, &self.context, &self.timers);
        }
        due.len()
    }

    fn state(&self) -> NotchState {
        self.machine.notch().state
    }
}

const EXPANDING: NotchState = NotchState::Expanding {
    opened_by: OpenedBy::User,
    focused: false,
};

#[test]
fn hovering_for_the_delay_expands() {
    let mut rig = Rig::new();
    assert_eq!(
        rig.send(PointerKind::Enter),
        Some(Animation::Spring(Spring::default()))
    );
    rig.advance(HOVER - Duration::from_millis(1));
    assert_eq!(rig.state(), NotchState::Peek);
    rig.advance(Duration::from_millis(1));
    assert_eq!(rig.state(), EXPANDING);
}

#[test]
fn an_exit_at_exactly_the_delay_loses_to_a_timer_that_fired_first() {
    let mut rig = Rig::new();
    rig.send(PointerKind::Enter);
    rig.advance(HOVER);
    rig.send(PointerKind::Exit);
    assert_eq!(rig.state(), EXPANDING);
}

#[test]
fn an_exit_at_exactly_the_delay_wins_when_handled_before_the_timer() {
    let mut rig = Rig::new();
    rig.send(PointerKind::Enter);
    rig.clock.advance(HOVER);
    rig.send(PointerKind::Exit);
    assert_eq!(
        rig.timers.next_deadline(),
        None,
        "the exit cancels the delay"
    );
    rig.advance(Duration::ZERO);
    assert_eq!(rig.state(), NotchState::Idle);
}

#[test]
fn rapid_enter_exit_enter_restarts_the_delay() {
    let mut rig = Rig::new();
    rig.send(PointerKind::Enter);
    rig.advance(Duration::from_millis(100));
    rig.send(PointerKind::Exit);
    rig.send(PointerKind::Enter);
    rig.advance(Duration::from_millis(100));
    assert_eq!(rig.state(), NotchState::Peek);
    rig.advance(Duration::from_millis(50));
    assert_eq!(rig.state(), EXPANDING);
}

#[test]
fn an_event_that_changes_nothing_presents_nothing() {
    let mut rig = Rig::new();
    assert_eq!(rig.send(PointerKind::Exit), None);
}

#[test]
fn a_timer_the_machine_did_not_arm_is_ignored() {
    let mut rig = Rig::new();
    let stranger = rig.timers.set_timeout(Duration::ZERO);
    assert_eq!(rig.machine.fire(stranger, &rig.context, &rig.timers), None);
    assert_eq!(rig.state(), NotchState::Idle);
}

#[test]
fn reversing_ten_times_leaks_no_timers() {
    let mut rig = Rig::new();
    rig.send(PointerKind::Enter);
    rig.advance(HOVER);
    for _ in 0..10 {
        rig.send(PointerKind::Exit);
        rig.send(PointerKind::ClickOutside);
        assert_eq!(rig.state(), NotchState::Collapsing);
        rig.send(PointerKind::Enter);
        assert_eq!(rig.state(), EXPANDING);
        rig.advance(Duration::from_millis(10));
    }
    assert_eq!(
        rig.advance(Duration::from_secs(1)),
        1,
        "only the last settle timer runs"
    );
    assert!(matches!(rig.state(), NotchState::Expanded { .. }));
    assert_eq!(rig.timers.next_deadline(), None);
}

#[test]
fn a_collapse_settles_back_to_idle() {
    let mut rig = Rig::new();
    rig.send(PointerKind::Enter);
    rig.advance(HOVER);
    rig.advance(Duration::from_secs(1));
    rig.send(PointerKind::Exit);
    rig.send(PointerKind::ClickOutside);
    rig.advance(Duration::from_secs(1));
    assert_eq!(rig.state(), NotchState::Idle);
    assert_eq!(rig.timers.next_deadline(), None);
}

/// Hovers until the panel has expanded and settled, with the pointer inside.
fn expanded() -> Rig {
    let mut rig = Rig::new();
    rig.send(PointerKind::Enter);
    rig.advance(HOVER);
    rig.advance(Duration::from_secs(1));
    rig
}

#[test]
fn the_pointer_returning_1_ms_before_the_collapse_delay_keeps_the_panel_open() {
    let mut rig = expanded();
    rig.send(PointerKind::Exit);
    rig.advance(Duration::from_millis(399));
    rig.send(PointerKind::Enter);
    rig.advance(Duration::from_secs(1));
    assert!(matches!(rig.state(), NotchState::Expanded { .. }));
    assert_eq!(rig.timers.next_deadline(), None);
}

#[test]
fn the_pointer_staying_out_for_the_collapse_delay_collapses_to_idle() {
    let mut rig = expanded();
    rig.send(PointerKind::Exit);
    rig.advance(Duration::from_millis(400));
    assert_eq!(rig.state(), NotchState::Collapsing);
    rig.advance(Duration::from_secs(1));
    assert_eq!(rig.state(), NotchState::Idle);
}

#[test]
fn a_collapse_trigger_stops_a_running_collapse_delay() {
    let mut rig = expanded();
    rig.send(PointerKind::Exit);
    rig.send(PointerKind::ClickOutside);
    assert_eq!(
        rig.advance(Duration::from_secs(1)),
        1,
        "only the settle timer"
    );
    assert_eq!(rig.state(), NotchState::Idle);
}

#[test]
fn an_alert_collapses_after_its_duration_and_leaves_no_timers() {
    let mut rig = Rig::new();
    rig.machine.handle(
        &Event::Alert(Duration::from_secs(4)),
        &rig.context,
        &rig.timers,
    );
    rig.advance(Duration::from_secs(1));
    assert_eq!(
        rig.state(),
        NotchState::Expanded {
            opened_by: OpenedBy::Alert,
            focused: false
        }
    );
    rig.advance(Duration::from_secs(3));
    assert_eq!(rig.state(), NotchState::Collapsing);
    rig.advance(Duration::from_secs(1));
    assert_eq!(rig.state(), NotchState::Idle);
    assert_eq!(rig.timers.next_deadline(), None);
}

#[test]
fn a_collapse_during_an_alert_cancels_its_duration() {
    let mut rig = Rig::new();
    rig.machine.handle(
        &Event::Alert(Duration::from_secs(4)),
        &rig.context,
        &rig.timers,
    );
    rig.advance(Duration::from_secs(1));
    rig.send(PointerKind::ClickOutside);
    rig.advance(Duration::from_secs(1));
    assert_eq!(rig.state(), NotchState::Idle);
    assert_eq!(rig.timers.next_deadline(), None);
}

#[test]
fn an_alert_due_during_sleep_shows_on_wake() {
    let mut rig = expanded();
    // A Focus-style plugin timer that ends a session 25 minutes from now.
    let session_end = rig.timers.set_timeout(Duration::from_secs(25 * 60));
    rig.machine.handle(
        &Event::System(SystemEvent::WillSleep),
        &rig.context,
        &rig.timers,
    );
    assert_eq!(rig.state(), NotchState::Idle);

    // The monotonic clock counts the hour asleep, so on did-wake the overdue deadline fires once.
    rig.clock.advance(Duration::from_secs(60 * 60));
    rig.machine.handle(
        &Event::System(SystemEvent::DidWake),
        &rig.context,
        &rig.timers,
    );
    let mut due = Vec::new();
    rig.timers.fire_due(&mut |id| due.push(id));
    assert_eq!(due, [session_end], "sleep left no machine timer behind");

    rig.machine.handle(
        &Event::Alert(Duration::from_secs(4)),
        &rig.context,
        &rig.timers,
    );
    assert_eq!(
        rig.state(),
        NotchState::Expanding {
            opened_by: OpenedBy::Alert,
            focused: false
        }
    );
}
