//! Display changes (spec §8.3, §15.3): which displays get a notch, and the notches keeping their
//! state across display changes. Timing runs on the virtual clock.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::state::{Context, DisplayChoice, Event, Notches, notch_displays};
use notcho_protocol::event::{PointerKind, SystemEvent};
use notcho_protocol::frame::Animation;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect};
use notcho_protocol::state::{NotchState, OpenedBy};

fn id(name: &str) -> DisplayId {
    DisplayId::new(name).expect("not blank")
}

/// A display at `x` in the global space; the main display sits at the origin.
fn display(name: &str, x: f64, builtin: bool) -> DisplayInfo {
    let bounds = Rect::new(x, 0.0, 1512.0, 982.0).expect("finite");
    let notch = builtin.then(|| Rect::new(662.0, 0.0, 188.0, 32.0).expect("finite"));
    DisplayInfo::new(id(name), bounds, 2.0, notch, 37.0, builtin).expect("valid")
}

fn ids(names: &[&str]) -> Vec<DisplayId> {
    names.iter().map(|name| id(name)).collect()
}

// ---- Which displays get a notch ------------------------------------------------------------------

#[test]
fn the_built_in_display_is_the_default_choice() {
    assert_eq!(DisplayChoice::default(), DisplayChoice::BuiltIn);
    let displays = [
        display("external", 0.0, false),
        display("laptop", 1512.0, true),
    ];
    assert_eq!(
        notch_displays(&displays, &DisplayChoice::BuiltIn),
        ids(&["laptop"])
    );
}

#[test]
fn the_main_display_is_the_one_at_the_origin() {
    let displays = [display("left", -1512.0, false), display("main", 0.0, false)];
    assert_eq!(
        notch_displays(&displays, &DisplayChoice::Main),
        ids(&["main"])
    );
}

#[test]
fn a_chosen_display_gets_the_notch() {
    let displays = [display("main", 0.0, true), display("studio", 1512.0, false)];
    let choice = DisplayChoice::Id(id("studio"));
    assert_eq!(notch_displays(&displays, &choice), ids(&["studio"]));
}

#[test]
fn a_vanished_choice_falls_back_to_the_main_display_and_returns_with_it() {
    let choice = DisplayChoice::Id(id("studio"));
    let without = [display("main", 0.0, false)];
    assert_eq!(notch_displays(&without, &choice), ids(&["main"]));
    let with = [
        display("main", 0.0, false),
        display("studio", 1512.0, false),
    ];
    assert_eq!(notch_displays(&with, &choice), ids(&["studio"]));
}

#[test]
fn without_a_built_in_display_the_notch_goes_to_the_main_display() {
    let clamshell = [display("left", -1512.0, false), display("main", 0.0, false)];
    assert_eq!(
        notch_displays(&clamshell, &DisplayChoice::BuiltIn),
        ids(&["main"])
    );
}

#[test]
fn with_no_display_at_the_origin_the_first_one_is_main() {
    let displays = [display("a", 100.0, false), display("b", 1700.0, false)];
    assert_eq!(notch_displays(&displays, &DisplayChoice::Main), ids(&["a"]));
}

#[test]
fn all_displays_puts_the_main_display_first() {
    let displays = [
        display("left", -1512.0, false),
        display("main", 0.0, true),
        display("right", 1512.0, false),
    ];
    assert_eq!(
        notch_displays(&displays, &DisplayChoice::All),
        ids(&["main", "left", "right"])
    );
}

#[test]
fn mirrored_displays_show_one_notch() {
    let displays = [display("main", 0.0, true), display("mirror", 0.0, false)];
    assert_eq!(
        notch_displays(&displays, &DisplayChoice::All),
        ids(&["main"])
    );
    assert_eq!(
        notch_displays(&displays, &DisplayChoice::Id(id("mirror"))),
        ids(&["mirror"])
    );
}

#[test]
fn no_displays_means_no_notch() {
    for choice in [
        DisplayChoice::BuiltIn,
        DisplayChoice::Main,
        DisplayChoice::Id(id("x")),
        DisplayChoice::All,
    ] {
        assert_eq!(notch_displays(&[], &choice), [], "{choice:?}");
    }
}

// ---- Notches across display changes --------------------------------------------------------------

const HOVER: Duration = Duration::from_millis(150);
const SETTLED: Duration = Duration::from_secs(1);

struct Rig {
    clock: Arc<VirtualClock>,
    timers: ClockScheduler,
    notches: Notches,
    context: Context<'static>,
}

impl Rig {
    fn new(displays: &[&str]) -> Self {
        let clock = Arc::new(VirtualClock::new(UNIX_EPOCH));
        let timers = ClockScheduler::new(Arc::clone(&clock) as Arc<dyn Clock>);
        let mut rig = Self {
            clock,
            timers,
            notches: Notches::default(),
            context: Context {
                has_pages: true,
                ..Context::default()
            },
        };
        rig.layout(displays);
        rig
    }

    fn layout(&mut self, displays: &[&str]) -> Vec<(DisplayId, Animation)> {
        self.notches.layout(ids(displays), &self.timers)
    }

    fn pointer(&mut self, display: &str, kind: PointerKind) -> Vec<(DisplayId, Animation)> {
        self.notches
            .pointer(&id(display), kind, &self.context, &self.timers)
    }

    fn hotkey(&mut self, display: &str) -> Vec<(DisplayId, Animation)> {
        self.notches
            .hotkey(&id(display), &self.context, &self.timers)
    }

    fn send(&mut self, event: &Event) -> Vec<(DisplayId, Animation)> {
        self.notches.handle(event, &self.context, &self.timers)
    }

    fn advance(&mut self, by: Duration) {
        self.clock.advance(by);
        let mut due = Vec::new();
        self.timers.fire_due(&mut |id| due.push(id));
        for timer in due {
            self.notches.fire(timer, &self.context, &self.timers);
        }
    }

    fn state(&self, display: &str) -> Option<NotchState> {
        self.notches.notch(&id(display)).map(|notch| notch.state)
    }

    /// Hovers `display` until its panel has expanded and settled.
    fn expand(&mut self, display: &str) {
        self.pointer(display, PointerKind::Enter);
        self.advance(HOVER);
        self.advance(SETTLED);
    }
}

const OPEN: NotchState = NotchState::Expanded {
    opened_by: OpenedBy::User,
    focused: false,
};

#[test]
fn each_display_starts_with_an_idle_notch() {
    let rig = Rig::new(&["main", "side"]);
    assert_eq!(rig.state("main"), Some(NotchState::Idle));
    assert_eq!(rig.state("side"), Some(NotchState::Idle));
    assert_eq!(rig.state("elsewhere"), None);
}

#[test]
fn a_display_change_keeps_the_state_and_redraws_every_notch_without_animation() {
    let mut rig = Rig::new(&["main"]);
    rig.expand("main");
    // A scale or resolution change reports the same display again.
    let redrawn = rig.layout(&["main"]);
    assert_eq!(redrawn, [(id("main"), Animation::None)]);
    assert_eq!(rig.state("main"), Some(OPEN));
}

#[test]
fn an_expanded_notch_stays_expanded_on_the_fallback_display() {
    let mut rig = Rig::new(&["studio"]);
    rig.expand("studio");
    rig.layout(&["main"]);
    assert_eq!(rig.state("studio"), None);
    assert_eq!(rig.state("main"), Some(OPEN));
    rig.pointer("main", PointerKind::Exit);
    rig.advance(Duration::from_millis(400));
    assert_eq!(
        rig.state("main"),
        Some(NotchState::Collapsing),
        "its timers came along"
    );
}

#[test]
fn all_displays_removed_then_one_added_gives_an_idle_notch_and_no_stray_timers() {
    let mut rig = Rig::new(&["main"]);
    rig.pointer("main", PointerKind::Enter);
    assert_eq!(rig.layout(&[]), []);
    assert_eq!(rig.timers.next_deadline(), None, "the hover delay went too");
    rig.layout(&["main"]);
    assert_eq!(rig.state("main"), Some(NotchState::Idle));
}

#[test]
fn a_display_added_while_locked_stays_hidden() {
    let mut rig = Rig::new(&["main"]);
    rig.send(&Event::System(SystemEvent::ScreenLocked));
    rig.layout(&["main", "side"]);
    assert_eq!(rig.state("side"), Some(NotchState::Hidden));
    assert!(rig.notches.notch(&id("side")).is_some_and(|n| n.locked));
    rig.send(&Event::System(SystemEvent::ScreenUnlocked));
    assert_eq!(rig.state("main"), Some(NotchState::Idle));
    assert_eq!(rig.state("side"), Some(NotchState::Idle));
}

#[test]
fn pointer_input_reaches_only_its_display() {
    let mut rig = Rig::new(&["main", "side"]);
    let presented = rig.pointer("side", PointerKind::Enter);
    assert_eq!(presented.len(), 1);
    assert_eq!(presented[0].0, id("side"));
    assert_eq!(rig.state("side"), Some(NotchState::Peek));
    assert_eq!(rig.state("main"), Some(NotchState::Idle));
    assert_eq!(rig.pointer("gone", PointerKind::Enter), []);
}

#[test]
fn full_screen_hides_only_the_notch_on_that_display() {
    let mut rig = Rig::new(&["main", "side"]);
    let on = |on| {
        Event::System(SystemEvent::FullScreenChanged {
            display: id("side"),
            on,
        })
    };
    rig.send(&on(true));
    assert_eq!(rig.state("side"), Some(NotchState::Hidden));
    assert_eq!(rig.state("main"), Some(NotchState::Idle));
    rig.send(&on(false));
    assert_eq!(rig.state("side"), Some(NotchState::Idle));
}

#[test]
fn hovering_another_display_collapses_the_open_panel() {
    let mut rig = Rig::new(&["main", "side"]);
    rig.expand("side");
    rig.pointer("side", PointerKind::Exit);
    rig.pointer("main", PointerKind::Enter);
    rig.clock.advance(HOVER);
    let mut due = Vec::new();
    rig.timers.fire_due(&mut |timer| due.push(timer));
    assert_eq!(
        due.len(),
        1,
        "main's hover delay; side's collapse delay is still running"
    );
    let presented = rig.notches.fire(due[0], &rig.context, &rig.timers);
    assert_eq!(
        presented
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["main", "side"]
    );
    assert!(matches!(
        rig.state("main"),
        Some(NotchState::Expanding { .. })
    ));
    assert_eq!(rig.state("side"), Some(NotchState::Collapsing));
}

#[test]
fn the_hotkey_opens_the_first_notch_and_closes_whichever_panel_is_open() {
    let mut rig = Rig::new(&["main", "side"]);
    rig.send(&Event::Hotkey);
    assert!(matches!(
        rig.state("main"),
        Some(NotchState::Expanding { .. })
    ));
    assert_eq!(rig.state("side"), Some(NotchState::Idle));

    let mut rig = Rig::new(&["main", "side"]);
    rig.expand("side");
    rig.send(&Event::Hotkey);
    assert_eq!(rig.state("side"), Some(NotchState::Collapsing));
    assert_eq!(rig.state("main"), Some(NotchState::Idle));
}

#[test]
fn with_no_notch_input_and_timers_do_nothing() {
    let mut rig = Rig::new(&[]);
    assert_eq!(rig.send(&Event::Hotkey), []);
    assert_eq!(rig.send(&Event::System(SystemEvent::WillSleep)), []);
    let stranger = rig.timers.set_timeout(Duration::ZERO);
    assert_eq!(rig.notches.fire(stranger, &rig.context, &rig.timers), []);
}

#[test]
fn the_hotkey_redraws_only_the_notch_it_changes() {
    let mut rig = Rig::new(&["main", "side"]);
    rig.expand("side");
    let presented = rig.send(&Event::Hotkey);
    assert_eq!(
        presented
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["side"],
        "the hotkey toggles the open panel closed"
    );
    rig.advance(SETTLED);
    let presented = rig.send(&Event::Hotkey);
    assert_eq!(
        presented
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["main"]
    );
    rig.pointer("side", PointerKind::Enter);
    rig.advance(HOVER);
    assert_eq!(rig.state("main"), Some(NotchState::Collapsing));
}

#[test]
fn the_notches_know_their_own_timers_only() {
    let mut rig = Rig::new(&["main"]);
    let foreign = rig.timers.set_timeout(HOVER);
    assert!(!rig.notches.armed(foreign));
    rig.timers.cancel(foreign);
    rig.pointer("main", PointerKind::Enter);
    rig.clock.advance(HOVER);
    let mut fired = Vec::new();
    rig.timers
        .fire_due(&mut |id| fired.push(rig.notches.armed(id)));
    assert_eq!(fired, [true]);
}

#[test]
fn the_hotkey_opens_the_notch_on_the_display_it_names() {
    let mut rig = Rig::new(&["main", "side"]);
    let presented = rig.hotkey("side");
    assert_eq!(
        presented
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["side"]
    );
    assert!(matches!(
        rig.state("side"),
        Some(NotchState::Expanding { .. })
    ));
    assert_eq!(rig.state("main"), Some(NotchState::Idle));
}

#[test]
fn the_hotkey_closes_the_open_panel_whichever_display_it_names() {
    let mut rig = Rig::new(&["main", "side"]);
    rig.expand("main");
    rig.hotkey("side");
    assert_eq!(rig.state("main"), Some(NotchState::Collapsing));
    assert_eq!(rig.state("side"), Some(NotchState::Idle));
}

#[test]
fn a_hotkey_on_a_display_without_a_notch_opens_the_first_notch() {
    // An unknown or vanished display, or any display but the one notch in a single-display mode.
    let mut rig = Rig::new(&["main", "side"]);
    rig.hotkey("gone");
    assert!(matches!(
        rig.state("main"),
        Some(NotchState::Expanding { .. })
    ));
    assert_eq!(rig.state("side"), Some(NotchState::Idle));

    let mut rig = Rig::new(&["only"]);
    rig.hotkey("other");
    assert!(matches!(
        rig.state("only"),
        Some(NotchState::Expanding { .. })
    ));

    let mut rig = Rig::new(&[]);
    assert_eq!(rig.hotkey("main"), []);
}

// ---- What the driver shows (T-807e) ------------------------------------------------------------

fn primary(rig: &Rig) -> Option<(String, NotchState)> {
    rig.notches
        .primary()
        .map(|(display, notch)| (display.as_str().to_owned(), notch.state))
}

#[test]
fn the_primary_notch_is_the_one_whose_panel_shows_else_the_first() {
    assert_eq!(primary(&Rig::new(&[])), None);
    let mut rig = Rig::new(&["main", "side"]);
    assert_eq!(primary(&rig), Some(("main".to_owned(), NotchState::Idle)));
    rig.expand("side");
    assert_eq!(primary(&rig), Some(("side".to_owned(), OPEN)));
    rig.send(&Event::Hotkey);
    assert_eq!(
        primary(&rig),
        Some(("side".to_owned(), NotchState::Collapsing)),
        "its page stays visible while it collapses"
    );
}

#[test]
fn every_notch_is_listed_in_display_order() {
    let mut rig = Rig::new(&["main", "side"]);
    rig.expand("side");
    let all: Vec<_> = rig
        .notches
        .all()
        .map(|(display, notch)| (display.as_str(), notch.state))
        .collect();
    assert_eq!(all, [("main", NotchState::Idle), ("side", OPEN)]);
}
