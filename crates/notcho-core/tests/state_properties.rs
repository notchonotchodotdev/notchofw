//! Property tests for the notches (spec §8): random event sequences, sleep, displays and plugin
//! crashes included, never leave a notch in an invalid state, never leave a timer that no notch
//! owns or that never ends, and never open two panels at once. proptest shrinks a failing case to
//! a minimal sequence of steps and prints it.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::state::{Context, Event, Notch, Notches};
use notcho_protocol::event::{Key, PointerKind, SystemEvent};
use notcho_protocol::geometry::{DisplayId, Point};
use notcho_protocol::state::{NotchState, OpenedBy};
use proptest::collection::vec;
use proptest::prelude::*;

const CASES: u32 = 10_000;
const STEPS: usize = 40;
const DISPLAYS: [&str; 3] = ["main", "side", "studio"];
const VISIBLE: &str = "visible.plugin";

fn id(name: &str) -> DisplayId {
    DisplayId::new(name).expect("not blank")
}

/// One thing that can happen to the notches.
#[derive(Debug)]
enum Step {
    Pointer(DisplayId, PointerKind),
    Event(Event),
    Layout(Vec<DisplayId>),
    Advance(Duration),
    Pages(bool),
}

fn display() -> impl Strategy<Value = DisplayId> {
    proptest::sample::select(&DISPLAYS[..]).prop_map(id)
}

fn plugin() -> impl Strategy<Value = String> {
    prop_oneof![Just(VISIBLE.to_owned()), Just("other.plugin".to_owned())]
}

fn millis(below: u64) -> impl Strategy<Value = Duration> {
    (0..below).prop_map(Duration::from_millis)
}

/// Any step, weighted as the old seeded generator was: each kind of input as likely as the others,
/// and time moving on in a quarter of the steps.
fn step() -> impl Strategy<Value = Step> {
    let point = Point::new(1.0, 1.0).expect("finite");
    let pointer = prop_oneof![
        Just(PointerKind::Enter),
        Just(PointerKind::Exit),
        Just(PointerKind::Move(point)),
        Just(PointerKind::Click(point)),
        Just(PointerKind::ClickOutside),
    ];
    let system = prop_oneof![
        Just(SystemEvent::WillSleep),
        Just(SystemEvent::DidWake),
        Just(SystemEvent::ScreenLocked),
        Just(SystemEvent::ScreenUnlocked),
        Just(SystemEvent::ClockChanged),
    ];
    let event = prop_oneof![
        prop_oneof![Just(Key::Escape), Just(Key::Return)].prop_map(Event::Key),
        any::<bool>().prop_map(Event::Focus),
        plugin().prop_map(Event::Collapse),
        Just(Event::Hotkey),
        millis(8_000).prop_map(Event::Alert),
        plugin().prop_map(Event::PluginGone),
        system.prop_map(Event::System),
        (display(), any::<bool>()).prop_map(|(display, on)| {
            Event::System(SystemEvent::FullScreenChanged { display, on })
        }),
    ];
    let layout = (
        proptest::sample::subsequence(&DISPLAYS[..], 0..=DISPLAYS.len()),
        any::<bool>(),
    )
        .prop_map(|(names, reversed)| {
            let mut displays: Vec<_> = names.into_iter().map(id).collect();
            if reversed {
                displays.reverse();
            }
            Step::Layout(displays)
        });
    prop_oneof![
        5 => (display(), pointer).prop_map(|(display, kind)| Step::Pointer(display, kind)),
        8 => event.prop_map(Step::Event),
        1 => layout,
        1 => any::<bool>().prop_map(Step::Pages),
        // Often a little time, sometimes past every delay.
        3 => millis(200).prop_map(Step::Advance),
        2 => millis(2_000).prop_map(Step::Advance),
    ]
}

/// The settings a case runs with: whether there are pages, reduced motion, hiding in full screen.
type Settings = (bool, bool, bool);

struct Rig {
    clock: Arc<VirtualClock>,
    timers: ClockScheduler,
    notches: Notches,
    displays: Vec<DisplayId>,
    has_pages: bool,
    reduce_motion: bool,
    hide_in_full_screen: bool,
}

impl Rig {
    fn new((has_pages, reduce_motion, hide_in_full_screen): Settings) -> Self {
        let clock = Arc::new(VirtualClock::new(UNIX_EPOCH));
        let timers = ClockScheduler::new(Arc::clone(&clock) as Arc<dyn Clock>);
        let mut rig = Self {
            clock,
            timers,
            notches: Notches::default(),
            displays: Vec::new(),
            has_pages,
            reduce_motion,
            hide_in_full_screen,
        };
        rig.run(Step::Layout(vec![id("main")]));
        rig
    }

    fn context(&self) -> Context<'static> {
        Context {
            has_pages: self.has_pages,
            visible_plugin: Some(VISIBLE),
            reduce_motion: self.reduce_motion,
            hide_in_full_screen: self.hide_in_full_screen,
            ..Context::default()
        }
    }

    fn run(&mut self, step: Step) {
        let context = self.context();
        match step {
            Step::Pointer(display, kind) => {
                self.notches.pointer(&display, kind, &context, &self.timers);
            }
            Step::Event(event) => {
                self.notches.handle(&event, &context, &self.timers);
            }
            Step::Layout(displays) => {
                self.notches.layout(displays.clone(), &self.timers);
                self.displays = displays;
            }
            Step::Advance(by) => self.advance(by),
            Step::Pages(has_pages) => self.has_pages = has_pages,
        }
    }

    /// Moves time on and fires what fell due; every timer that fires must belong to a notch.
    fn advance(&mut self, by: Duration) {
        self.clock.advance(by);
        let context = self.context();
        let Self {
            timers, notches, ..
        } = self;
        // Inside the pass, as the actor does, so a timer cancelled by an earlier one doesn't fire.
        timers.fire_due(&mut |id| {
            assert!(notches.armed(id), "a timer no notch owns fired");
            notches.fire(id, &context, timers);
        });
    }

    fn notches(&self) -> Vec<(DisplayId, Notch)> {
        self.displays
            .iter()
            .map(|display| {
                let notch = self
                    .notches
                    .notch(display)
                    .expect("every display has a notch");
                (display.clone(), notch)
            })
            .collect()
    }

    /// What holds after every step.
    fn check(&self) {
        let notches = self.notches();
        let open = notches.iter().filter(|(_, notch)| is_open(notch.state));
        assert!(open.count() <= 1, "two panels open: {notches:?}");
        for (display, notch) in notches {
            if notch.locked {
                assert_eq!(notch.state, NotchState::Hidden, "locked on {display:?}");
            }
            if notch.full_screen && self.hide_in_full_screen {
                // Only a panel the hotkey opened over full screen shows, and it goes back to Hidden.
                assert!(
                    !matches!(notch.state, NotchState::Idle | NotchState::Peek),
                    "{notch:?} in full screen on {display:?}"
                );
            }
        }
    }

    /// With no more input, every timer runs out and leaves each notch at rest: nothing still
    /// animating, no alert without its duration, no unfocused panel the pointer has left.
    fn settle(&mut self) {
        for _ in 0..10 {
            if self.timers.next_deadline().is_none() {
                break;
            }
            self.advance(Duration::from_secs(60));
            self.check();
        }
        assert_eq!(self.timers.next_deadline(), None, "timers never end");
        for (display, notch) in self.notches() {
            let at_rest = match notch.state {
                NotchState::Hidden | NotchState::Idle => true,
                NotchState::Peek => notch.pointer_inside,
                NotchState::Expanded {
                    opened_by: OpenedBy::User,
                    focused,
                } => focused || notch.pointer_inside,
                _ => false,
            };
            assert!(at_rest, "{notch:?} on {display:?} is stuck");
        }
    }
}

fn is_open(state: NotchState) -> bool {
    matches!(
        state,
        NotchState::Expanding { .. } | NotchState::Expanded { .. }
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// A failing case shrinks to the fewest, simplest steps that still break an invariant.
    #[test]
    fn random_event_sequences_keep_every_invariant(
        settings in any::<Settings>(),
        steps in vec(step(), 0..=STEPS),
    ) {
        let mut rig = Rig::new(settings);
        for step in steps {
            rig.run(step);
            rig.check();
        }
        rig.settle();
    }
}
