//! The one-screen onboarding (spec §15.6), `NotchoHostKit`'s `Onboarding`: shown once at launch
//! while the `onboarded` setting is off, which Got it turns on. The setting is in the settings
//! file, so deleting that file shows it again. The app offers its bundled plugins once the user is
//! onboarded, so their permission prompt follows the onboarding instead of covering it.

use crate::app_menu::CoreCommand;

/// What the host does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Puts the onboarding on screen, whose Got it calls `got_it`.
    Show,
    /// Offers the bundled plugins (`Core::install_bundled`).
    Offer,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Waiting,
    Shown,
    /// The user is onboarded and the plugins offered, for this launch.
    Done,
}

/// For notcho only (`AppMode::onboards`): a standalone app offers its plugin at once.
#[derive(Debug, Default)]
pub struct Onboarding {
    state: State,
}

impl Onboarding {
    /// The core reported the `onboarded` setting: the onboarding shows the first time it is off,
    /// and the plugins are offered the first time it is on.
    pub fn reported(&mut self, onboarded: bool) -> Option<Step> {
        match (onboarded, self.state) {
            (_, State::Done) | (false, State::Shown) => None,
            (true, _) => self.finish(),
            (false, State::Waiting) => {
                self.state = State::Shown;
                Some(Step::Show)
            }
        }
    }

    /// The user pressed Got it: the setting to send, and the offer unless it was made already.
    pub fn got_it(&mut self) -> (CoreCommand, Option<Step>) {
        let command = CoreCommand::SetSetting {
            key: "onboarded".to_owned(),
            value: "true".to_owned(),
        };
        (command, self.finish())
    }

    fn finish(&mut self) -> Option<Step> {
        (std::mem::replace(&mut self.state, State::Done) != State::Done).then_some(Step::Offer)
    }
}
