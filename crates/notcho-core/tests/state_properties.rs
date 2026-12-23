//! Property tests for the notches (spec §8): random event sequences, sleep, displays and plugin
//! crashes included, never leave a notch in an invalid state, never leave a timer that no notch
//! owns or that never ends, and never open two panels at once. Each case is a seed, so a failure
//! names the seed that replays it.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::state::{Context, Event, Notch, Notches};
use notcho_protocol::event::{Key, PointerKind, SystemEvent};
use notcho_protocol::geometry::{DisplayId, Point};
use notcho_protocol::state::{NotchState, OpenedBy};

const CASES: u64 = 10_000;
const STEPS: usize = 40;
const DISPLAYS: [&str; 3] = ["main", "side", "studio"];
const VISIBLE: &str = "visible.plugin";

/// splitmix64: small, fast and the same on every platform, so a seed always replays the same case.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }

    fn display(&mut self) -> DisplayId {
        let index = usize::try_from(self.below(DISPLAYS.len() as u64)).expect("small");
        id(DISPLAYS[index])
    }
}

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

fn step(random: &mut Random) -> Step {
    let point = Point::new(1.0, 1.0).expect("finite");
    let plugin = if random.coin() {
        VISIBLE
    } else {
        "other.plugin"
    };
    match random.below(20) {
        0 => Step::Pointer(random.display(), PointerKind::Enter),
        1 => Step::Pointer(random.display(), PointerKind::Exit),
        2 => Step::Pointer(random.display(), PointerKind::Move(point)),
        3 => Step::Pointer(random.display(), PointerKind::Click(point)),
        4 => Step::Pointer(random.display(), PointerKind::ClickOutside),
        5 => Step::Event(Event::Key(if random.coin() {
            Key::Escape
        } else {
            Key::Return
        })),
        6 => Step::Event(Event::Focus(random.coin())),
        7 => Step::Event(Event::Collapse(plugin.into())),
        8 => Step::Event(Event::Hotkey),
        9 => Step::Event(Event::Alert(Duration::from_millis(random.below(8_000)))),
        10 => Step::Event(Event::PluginGone(plugin.into())),
        11 => Step::Event(Event::System(match random.below(5) {
            0 => SystemEvent::WillSleep,
            1 => SystemEvent::DidWake,
            2 => SystemEvent::ScreenLocked,
            3 => SystemEvent::ScreenUnlocked,
            _ => SystemEvent::ClockChanged,
        })),
        12 => Step::Event(Event::System(SystemEvent::FullScreenChanged {
            display: random.display(),
            on: random.coin(),
        })),
        13 => {
            let mut displays: Vec<_> = DISPLAYS.iter().map(|name| id(name)).collect();
            displays.retain(|_| random.coin());
            if random.coin() {
                displays.reverse();
            }
            Step::Layout(displays)
        }
        14 => Step::Pages(random.coin()),
        // Often a little time, sometimes past every delay.
        15..=17 => Step::Advance(Duration::from_millis(random.below(200))),
        _ => Step::Advance(Duration::from_millis(random.below(2_000))),
    }
}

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
    fn new(random: &mut Random) -> Self {
        let clock = Arc::new(VirtualClock::new(UNIX_EPOCH));
        let timers = ClockScheduler::new(Arc::clone(&clock) as Arc<dyn Clock>);
        let mut rig = Self {
            clock,
            timers,
            notches: Notches::default(),
            displays: Vec::new(),
            has_pages: random.coin(),
            reduce_motion: random.coin(),
            hide_in_full_screen: random.coin(),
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

/// Runs the case for `seed`, then lets it settle.
fn replay(seed: u64) {
    let mut random = Random(seed);
    let mut rig = Rig::new(&mut random);
    for _ in 0..STEPS {
        let step = step(&mut random);
        rig.run(step);
        rig.check();
    }
    rig.settle();
}

#[test]
fn random_event_sequences_keep_every_invariant() {
    for seed in 0..CASES {
        let outcome = std::panic::catch_unwind(|| replay(seed));
        assert!(outcome.is_ok(), "seed {seed} fails: replay({seed})");
    }
}
