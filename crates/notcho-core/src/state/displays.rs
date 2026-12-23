//! Which displays get a notch (§15.3), and one [`Machine`] per notch that keeps its state when the
//! displays change (§8.3: displays changed → same state).

use notcho_protocol::event::PointerKind;
use notcho_protocol::frame::Animation;
use notcho_protocol::geometry::{DisplayId, DisplayInfo};
use notcho_protocol::state::NotchState;

use super::{Context, Event, Machine, Notch};
use crate::scheduler::{Scheduler, TimerId};

/// The "display" setting (§15.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DisplayChoice {
    #[default]
    BuiltIn,
    Main,
    /// A display stored by UUID.
    Id(DisplayId),
    /// One notch per display; only the one the user interacts with expands.
    All,
}

/// The displays that get a notch, the main display first. A chosen display that isn't connected
/// falls back to the main display: the one at the global origin, or else the first. Mirrored
/// displays (same bounds) show one notch.
#[must_use]
pub fn notch_displays(displays: &[DisplayInfo], choice: &DisplayChoice) -> Vec<DisplayId> {
    let Some(main) = displays
        .iter()
        .find(|d| d.bounds().x() == 0.0 && d.bounds().y() == 0.0)
        .or(displays.first())
    else {
        return Vec::new();
    };
    let chosen = match choice {
        DisplayChoice::BuiltIn => displays.iter().find(|d| d.is_builtin()),
        DisplayChoice::Main => None,
        DisplayChoice::Id(id) => displays.iter().find(|d| d.id() == id),
        DisplayChoice::All => {
            let mut shown = vec![main];
            for display in displays {
                if shown.iter().all(|s| s.bounds() != display.bounds()) {
                    shown.push(display);
                }
            }
            return shown.into_iter().map(|d| d.id().clone()).collect();
        }
    };
    vec![chosen.unwrap_or(main).id().clone()]
}

/// The notches, one per display in [`notch_displays`] order. Input that names no display (keys,
/// focus, plugin requests) goes to the open panel, or else to the first notch.
#[derive(Debug, Default)]
pub struct Notches {
    notches: Vec<(DisplayId, Machine)>,
}

impl Notches {
    #[must_use]
    pub fn notch(&self, display: &DisplayId) -> Option<Notch> {
        self.notches
            .iter()
            .find(|(id, _)| id == display)
            .map(|(_, machine)| machine.notch())
    }

    /// Every notch with its display, in [`notch_displays`] order.
    pub fn all(&self) -> impl Iterator<Item = (&DisplayId, Notch)> {
        self.notches
            .iter()
            .map(|(id, machine)| (id, machine.notch()))
    }

    /// The notch whose panel shows (opening, open or collapsing), else the first: the one whose
    /// page or compact slots plugins are on.
    #[must_use]
    pub fn primary(&self) -> Option<(&DisplayId, Notch)> {
        let shows_panel = |notch: &Notch| {
            !matches!(
                notch.state,
                NotchState::Hidden | NotchState::Idle | NotchState::Peek
            )
        };
        self.all()
            .find(|(_, notch)| shows_panel(notch))
            .or_else(|| self.all().next())
    }

    /// Whether `id` is a running timer of one of the notches.
    #[must_use]
    pub fn armed(&self, id: TimerId) -> bool {
        self.notches.iter().any(|(_, machine)| machine.armed(id))
    }

    /// Moves the notches onto `displays`. A notch whose display remains keeps its state; one whose
    /// display vanished moves, state and timers included, to a display that has no notch yet (the
    /// fallback); any left over are dropped. New displays get an idle notch, hidden while locked.
    /// Every notch is redrawn without animation, since its geometry may have changed.
    pub fn layout(
        &mut self,
        displays: Vec<DisplayId>,
        timers: &dyn Scheduler,
    ) -> Vec<(DisplayId, Animation)> {
        let locked = self.notches.iter().any(|(_, m)| m.notch().locked);
        let mut old = std::mem::take(&mut self.notches);
        let mut vanished = old
            .extract_if(.., |(id, _)| !displays.contains(id))
            .map(|(_, machine)| machine)
            .collect::<Vec<_>>()
            .into_iter();
        for display in displays {
            let machine = match old.iter().position(|(id, _)| *id == display) {
                Some(kept) => old.swap_remove(kept).1,
                None => vanished.next().unwrap_or_else(|| {
                    Machine::new(Notch {
                        state: if locked {
                            NotchState::Hidden
                        } else {
                            NotchState::Idle
                        },
                        locked,
                        ..Notch::default()
                    })
                }),
            };
            self.notches.push((display, machine));
        }
        for mut machine in vanished {
            machine.stop(timers);
        }
        self.notches
            .iter()
            .map(|(id, _)| (id.clone(), Animation::None))
            .collect()
    }

    /// Pointer input on `display`'s notch; a display without one ignores it.
    pub fn pointer(
        &mut self,
        display: &DisplayId,
        kind: PointerKind,
        context: &Context,
        timers: &dyn Scheduler,
    ) -> Vec<(DisplayId, Animation)> {
        let Some(index) = self.notches.iter().position(|(id, _)| id == display) else {
            return Vec::new();
        };
        self.run(index, context, timers, |machine, context| {
            machine.handle(&Event::Pointer(kind), context, timers)
        })
    }

    /// System events reach every notch (each filters full screen by its own display); anything
    /// else goes to the open panel, or else to the first notch.
    pub fn handle(
        &mut self,
        event: &Event,
        context: &Context,
        timers: &dyn Scheduler,
    ) -> Vec<(DisplayId, Animation)> {
        let targets: Vec<usize> = if matches!(event, Event::System(_)) {
            (0..self.notches.len()).collect()
        } else {
            self.open_or(None).into_iter().collect()
        };
        targets
            .into_iter()
            .flat_map(|index| {
                self.run(index, context, timers, |machine, context| {
                    machine.handle(event, context, timers)
                })
            })
            .collect()
    }

    /// The hotkey from `display`: it closes the open panel, or else opens `display`'s notch, or the
    /// first notch when `display` has none (§15.3).
    pub fn hotkey(
        &mut self,
        display: &DisplayId,
        context: &Context,
        timers: &dyn Scheduler,
    ) -> Vec<(DisplayId, Animation)> {
        let Some(index) = self.open_or(Some(display)) else {
            return Vec::new();
        };
        self.run(index, context, timers, |machine, context| {
            machine.handle(&Event::Hotkey, context, timers)
        })
    }

    /// The notch with the open panel, or else `display`'s notch, or else the first notch.
    fn open_or(&self, display: Option<&DisplayId>) -> Option<usize> {
        let on = |display: &DisplayId| self.notches.iter().position(|(id, _)| id == display);
        self.notches
            .iter()
            .position(|(_, m)| is_open(m))
            .or_else(|| display.and_then(on))
            .or((!self.notches.is_empty()).then_some(0))
    }

    /// Hands a fired timer to the notch that armed it.
    pub fn fire(
        &mut self,
        id: TimerId,
        context: &Context,
        timers: &dyn Scheduler,
    ) -> Vec<(DisplayId, Animation)> {
        let Some(index) = self.notches.iter().position(|(_, m)| m.armed(id)) else {
            return Vec::new();
        };
        self.run(index, context, timers, |machine, context| {
            machine.fire(id, context, timers)
        })
    }

    /// Runs `step` on one notch with its own display in the context. If that leaves its panel
    /// open, every other open panel collapses: only one notch is expanded at a time (§15.3).
    fn run(
        &mut self,
        index: usize,
        context: &Context,
        timers: &dyn Scheduler,
        step: impl FnOnce(&mut Machine, &Context) -> Option<Animation>,
    ) -> Vec<(DisplayId, Animation)> {
        let display = self.notches[index].0.clone();
        let own = Context {
            display: Some(&display),
            ..context.clone()
        };
        let mut presented: Vec<_> = step(&mut self.notches[index].1, &own)
            .map(|animation| (display.clone(), animation))
            .into_iter()
            .collect();
        if !is_open(&self.notches[index].1) {
            return presented;
        }
        for (other, machine) in &mut self.notches {
            if *other != display && is_open(machine) {
                // A click outside never consults the display, so the shared context will do.
                let click = Event::Pointer(PointerKind::ClickOutside);
                presented.extend(
                    machine
                        .handle(&click, context, timers)
                        .map(|animation| (other.clone(), animation)),
                );
            }
        }
        presented
    }
}

fn is_open(machine: &Machine) -> bool {
    matches!(
        machine.notch().state,
        NotchState::Expanding { .. } | NotchState::Expanded { .. }
    )
}
