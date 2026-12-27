//! The one-screen onboarding (spec §15.6), as `NotchoHostKit.Onboarding`: shown once at launch
//! while the `onboarded` setting is off; Got it turns it on, and then the app offers Focus.

use notcho_hostkit::app_menu::CoreCommand;
use notcho_hostkit::onboarding::{Onboarding, Step};

fn got_it_command() -> CoreCommand {
    CoreCommand::SetSetting {
        key: "onboarded".to_owned(),
        value: "true".to_owned(),
    }
}

#[test]
fn it_shows_once_per_launch_while_the_user_isn_t_onboarded() {
    let mut onboarding = Onboarding::default();
    assert_eq!(onboarding.reported(false), Some(Step::Show));
    assert_eq!(onboarding.reported(false), None, "the settings again");
}

#[test]
fn got_it_turns_the_setting_on_and_offers_focus_once() {
    let mut onboarding = Onboarding::default();
    onboarding.reported(false);
    assert_eq!(onboarding.got_it(), (got_it_command(), Some(Step::Offer)));
    assert_eq!(onboarding.reported(true), None, "offered already");
    assert_eq!(onboarding.got_it(), (got_it_command(), None));
}

#[test]
fn an_onboarded_user_gets_focus_offered_once_without_the_onboarding() {
    let mut onboarding = Onboarding::default();
    assert_eq!(onboarding.reported(true), Some(Step::Offer));
    assert_eq!(onboarding.reported(true), None);
    assert_eq!(
        onboarding.reported(false),
        None,
        "reset while running: next launch"
    );
}

#[test]
fn the_setting_turned_on_elsewhere_offers_focus_after_the_onboarding_showed() {
    let mut onboarding = Onboarding::default();
    onboarding.reported(false);
    assert_eq!(onboarding.reported(true), Some(Step::Offer));
}
