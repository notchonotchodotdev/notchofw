//! The permission prompt before an install (spec §12.3): `NotchoHostKit`'s `PermissionSheet` and
//! `PermissionPrompts`. Each permission is a checkbox ticked only when preselected, so the user
//! grants each one themselves; a downgrade must be acknowledged; prompts show one at a time in the
//! order asked, and an answer grants what was ticked of what was asked, in the asked order.

use notcho_hostkit::host_text::HostText;
use notcho_hostkit::prompts::{
    Choice, PermissionPrompts, PermissionSheet, PromptAction, PromptRequest, label,
};
use notcho_protocol::event::{HostEvent, RequestId};
use notcho_protocol::permission::{Permission, PermissionDecision, Replaces, Signer};

const UNSIGNED: &str = "notcho can't tell who made this plugin or whether it was changed. ";
const KEY: &str = "3475 0f98 bd59 fcfc";
const ISOLATED: fn(&str) -> String = |text| format!("\u{2068}{text}\u{2069}");

/// The sheet in English, its arguments isolated.
fn sheet(request: PromptRequest) -> PermissionSheet {
    PermissionSheet::new(&request, &HostText::new(&[]))
}

/// `By Ada. `, Ada isolated.
fn by_ada() -> String {
    format!("By {}. ", ISOLATED("Ada"))
}

fn key() -> String {
    ISOLATED(KEY)
}

fn request(id: u64) -> PromptRequest {
    PromptRequest {
        id,
        name: "Weather".to_owned(),
        author: Some("Ada".to_owned()),
        version: "2.0.0".to_owned(),
        permissions: vec!["storage".to_owned(), "network".to_owned()],
        replaces: None,
        preselected: Vec::new(),
        signer: None,
    }
}

fn replacing(version: &str, downgrade: bool) -> Option<Replaces> {
    Some(Replaces {
        version: version.to_owned(),
        downgrade,
        paid: false,
    })
}

const PAID: &str = "This version needs a license to run. Cancel to keep the free version. ";

fn signer(marketplace: Option<&str>, newly_signed: bool) -> Option<Signer> {
    Some(Signer {
        fingerprint: KEY.to_owned(),
        marketplace: marketplace.map(str::to_owned),
        newly_signed,
    })
}

#[test]
fn an_install_asks_for_each_permission_unticked() {
    let sheet = sheet(request(1));
    assert_eq!(
        sheet.title,
        format!("Install “{}” {}?", ISOLATED("Weather"), ISOLATED("2.0.0"))
    );
    assert_eq!(sheet.message, format!("{}{UNSIGNED}It asks to:", by_ada()));
    assert_eq!(sheet.confirm, "Install");
    assert_eq!(
        sheet.choices,
        [
            Choice {
                permission: "storage".to_owned(),
                label: "Keep its own data".to_owned(),
                checked: false
            },
            Choice {
                permission: "network".to_owned(),
                label: "Use the network".to_owned(),
                checked: false
            },
        ]
    );
}

#[test]
fn an_update_warns_and_preselects_the_previous_grants() {
    let sheet = sheet(PromptRequest {
        replaces: replacing("1.0.0", false),
        preselected: vec!["network".to_owned()],
        ..request(1)
    });
    assert_eq!(
        sheet.title,
        format!(
            "Update “{}” {} to {}?",
            ISOLATED("Weather"),
            ISOLATED("1.0.0"),
            ISOLATED("2.0.0")
        )
    );
    assert_eq!(
        sheet.message,
        format!(
            "{}{UNSIGNED}This replaces the installed plugin and keeps its data. It asks to:",
            by_ada()
        )
    );
    assert_eq!(sheet.confirm, "Update");
    let checked: Vec<_> = sheet.choices.iter().map(|c| c.checked).collect();
    assert_eq!(checked, [false, true]);
}

#[test]
fn an_update_that_makes_the_plugin_paid_says_so_and_that_cancelling_keeps_it_free() {
    for (downgrade, detail) in [
        (
            false,
            "This replaces the installed plugin and keeps its data. ",
        ),
        (
            true,
            "This version is older than the installed one, which it replaces. ",
        ),
    ] {
        let sheet = sheet(PromptRequest {
            replaces: Some(Replaces {
                paid: true,
                ..replacing("1.0.0", downgrade).unwrap()
            }),
            ..request(1)
        });
        assert_eq!(
            sheet.message,
            format!("{}{UNSIGNED}{detail}{PAID}It asks to:", by_ada())
        );
    }
}

#[test]
fn a_preselected_permission_not_asked_for_shows_no_checkbox() {
    let sheet = sheet(PromptRequest {
        preselected: vec!["openUrl".to_owned()],
        ..request(1)
    });
    assert!(
        sheet
            .choices
            .iter()
            .all(|c| !c.checked && c.permission != "openUrl")
    );
}

#[test]
fn a_downgrade_must_be_confirmed_explicitly() {
    let sheet = sheet(PromptRequest {
        replaces: replacing("3.0.0", true),
        ..request(1)
    });
    assert_eq!(
        sheet.title,
        format!(
            "Downgrade “{}” {} to {}?",
            ISOLATED("Weather"),
            ISOLATED("3.0.0"),
            ISOLATED("2.0.0")
        )
    );
    assert_eq!(
        sheet.message,
        format!(
            "{}{UNSIGNED}This version is older than the installed one, which it replaces. It asks to:",
            by_ada()
        )
    );
    assert_eq!(sheet.confirm, "Downgrade");
    assert_eq!(
        sheet.acknowledgement,
        Some("Install the older version anyway".to_owned())
    );
    assert!(!sheet.may_confirm(false), "the user must tick it first");
    assert!(sheet.may_confirm(true));
}

#[test]
fn only_a_downgrade_asks_for_the_acknowledgement() {
    for replaces in [None, replacing("1.0.0", false)] {
        let sheet = sheet(PromptRequest {
            replaces,
            ..request(1)
        });
        assert_eq!(sheet.acknowledgement, None);
        assert!(sheet.may_confirm(false));
    }
}

#[test]
fn no_author_and_no_permissions() {
    let sheet = sheet(PromptRequest {
        author: None,
        permissions: Vec::new(),
        ..request(1)
    });
    assert_eq!(
        sheet.message,
        format!("{UNSIGNED}It asks for no permissions.")
    );
    assert!(sheet.choices.is_empty());
}

#[test]
fn a_signed_package_names_its_developers_key() {
    let sheet = sheet(PromptRequest {
        signer: signer(None, false),
        ..request(1)
    });
    assert_eq!(
        sheet.message,
        format!(
            "{}Verified: signed by its developer (key {}). It asks to:",
            by_ada(),
            key()
        )
    );
}

#[test]
fn a_countersigned_package_names_the_marketplace() {
    let sheet = sheet(PromptRequest {
        signer: signer(Some("notcho marketplace"), false),
        ..request(1)
    });
    assert_eq!(
        sheet.message,
        format!(
            "{}Checked by {} and signed by its developer (key {}). It asks to:",
            by_ada(),
            ISOLATED("notcho marketplace"),
            key()
        )
    );
}

#[test]
fn an_update_that_signs_an_unsigned_plugin_says_so() {
    let sheet = sheet(PromptRequest {
        replaces: replacing("1.0.0", false),
        signer: signer(None, true),
        ..request(1)
    });
    assert_eq!(
        sheet.message,
        format!(
            "{}Verified: signed by its developer (key {}). The installed version isn't signed; from now on, only updates signed with this key can replace it. This replaces the installed plugin and keeps its data. It asks to:",
            by_ada(),
            key()
        )
    );
}

#[test]
fn every_permission_has_a_label_and_a_newer_one_shows_its_name() {
    for (permission, text) in [
        ("notch.alert", "Show alerts in the notch"),
        ("storage", "Keep its own data"),
        ("network", "Use the network"),
        ("clipboard.read", "Read the clipboard"),
        ("clipboard.write", "Write to the clipboard"),
        ("openUrl", "Open links"),
        ("fromTheFuture", "fromTheFuture"),
    ] {
        assert_eq!(label(permission, &HostText::new(&[])), text);
    }
}

fn shown(id: u64) -> PromptAction {
    PromptAction::Show(request(id))
}

fn decision(id: u64, granted: Vec<Permission>) -> PromptAction {
    PromptAction::Send(HostEvent::PermissionDecision(PermissionDecision {
        request_id: RequestId(id),
        granted,
    }))
}

fn cancelled(id: u64) -> PromptAction {
    PromptAction::Send(HostEvent::PermissionCancelled {
        request_id: RequestId(id),
    })
}

fn ticked(names: &[&str]) -> Option<Vec<String>> {
    Some(names.iter().map(|&n| n.to_owned()).collect())
}

#[test]
fn the_answer_grants_what_was_ticked_in_the_asked_order() {
    let mut prompts = PermissionPrompts::default();
    assert_eq!(prompts.ask(request(1)), [shown(1)]);
    assert_eq!(
        prompts.answer(1, ticked(&["network", "storage"])),
        [decision(1, vec![Permission::Storage, Permission::Network])]
    );
}

#[test]
fn nothing_ticked_grants_nothing() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    assert_eq!(prompts.answer(1, ticked(&[])), [decision(1, Vec::new())]);
}

#[test]
fn a_ticked_permission_not_asked_for_is_never_granted() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    assert_eq!(
        prompts.answer(1, ticked(&["network", "openUrl"])),
        [decision(1, vec![Permission::Network])]
    );
}

#[test]
fn a_permission_this_core_doesnt_know_is_not_granted() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(PromptRequest {
        permissions: vec!["fromTheFuture".to_owned(), "storage".to_owned()],
        ..request(1)
    });
    assert_eq!(
        prompts.answer(1, ticked(&["fromTheFuture", "storage"])),
        [decision(1, vec![Permission::Storage])]
    );
}

#[test]
fn prompts_are_shown_one_at_a_time_in_order() {
    let mut prompts = PermissionPrompts::default();
    assert_eq!(prompts.ask(request(1)), [shown(1)]);
    assert_eq!(prompts.ask(request(2)), []);
    assert_eq!(prompts.ask(request(3)), []);
    assert_eq!(
        prompts.answer(1, ticked(&[])),
        [decision(1, Vec::new()), shown(2)]
    );
    assert_eq!(prompts.answer(2, None), [cancelled(2), shown(3)]);
    assert_eq!(prompts.answer(3, None), [cancelled(3)]);
}

#[test]
fn cancelling_declines_the_install() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    assert_eq!(prompts.answer(1, None), [cancelled(1)]);
}

#[test]
fn dismissing_the_shown_prompt_closes_it_and_shows_the_next() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    prompts.ask(request(2));
    assert_eq!(prompts.dismiss(1), [PromptAction::Close, shown(2)]);
}

#[test]
fn dismissing_a_queued_prompt_drops_it() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    prompts.ask(request(2));
    prompts.ask(request(3));
    assert_eq!(prompts.dismiss(2), []);
    assert_eq!(
        prompts.answer(1, None),
        [cancelled(1), shown(3)],
        "2 never shows"
    );
}

#[test]
fn dismissing_an_answered_or_unknown_prompt_does_nothing() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    prompts.answer(1, None);
    assert_eq!(prompts.dismiss(1), []);
    assert_eq!(prompts.dismiss(9), []);
}

#[test]
fn an_answer_after_the_core_dismissed_the_prompt_sends_nothing() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    prompts.dismiss(1);
    assert_eq!(prompts.answer(1, None), []);
    assert_eq!(prompts.answer(1, ticked(&["storage"])), []);
}

#[test]
fn a_second_answer_to_the_same_prompt_is_ignored() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    prompts.answer(1, None);
    assert_eq!(prompts.answer(1, ticked(&["storage"])), []);
}

#[test]
fn an_answer_to_a_queued_prompt_is_ignored() {
    let mut prompts = PermissionPrompts::default();
    prompts.ask(request(1));
    prompts.ask(request(2));
    assert_eq!(prompts.answer(2, None), [], "2 isn't shown yet");
    assert_eq!(
        prompts.answer(1, None),
        [cancelled(1), shown(2)],
        "and still shows"
    );
}

#[test]
fn a_command_answers_only_the_prompt_shown() {
    let mut prompts = PermissionPrompts::default();
    assert!(!prompts.shows(1), "nothing shown");
    prompts.ask(request(1));
    prompts.ask(request(2));
    assert!(prompts.shows(1));
    assert!(!prompts.shows(2), "2 is queued");
    prompts.answer(1, None);
    assert!(!prompts.shows(1), "a stale click on 1 never answers 2");
    assert!(prompts.shows(2));
}
