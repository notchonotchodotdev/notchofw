//! What `notcho login`, `logout` and `keys link` (ADR 0032 §2) need from the native notcho: the
//! marketplace token in the keychain beside the signing key, and the key's signature linking it
//! to an account. On fake keychains and environment.

use std::collections::HashMap;
use std::str::FromStr;
use std::time::SystemTime;

use notcho_cli::{
    KEY_VAR, Keychain, KeychainError, MemoryKeychain, NO_KEY, Outcome, PASSPHRASE_VAR, Ports,
    TOKEN_VAR, export, run,
};
use notcho_core::signature::{DeveloperKey, PublicKey};
use serde_json::Value;

/// Seed [1; 32] as the keychain stores it, and its public key.
const STORED_1: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";
const PUBLIC_1: &str = "ed25519:iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w";

#[derive(Default)]
struct World {
    keychain: MemoryKeychain,
    token: MemoryKeychain,
    env: HashMap<&'static str, String>,
}

impl World {
    fn run(&self, args: &[&str]) -> Outcome {
        run(
            args,
            &Ports {
                keychain: &self.keychain,
                token: &self.token,
                env: &|name| self.env.get(name).cloned(),
                random: &|buffer| buffer.fill(1),
                now: &SystemTime::now,
            },
        )
    }
}

fn ok(stdout: &str) -> Outcome {
    Outcome {
        code: 0,
        stdout: stdout.to_owned(),
        stderr: String::new(),
    }
}

fn failed(code: u8, reason: &str) -> Outcome {
    Outcome {
        code,
        stdout: String::new(),
        stderr: format!("notcho: {reason}\n"),
    }
}

fn failing(reason: &str) -> MemoryKeychain {
    MemoryKeychain {
        failing: Some(KeychainError::Failed(reason.to_owned())),
        ..MemoryKeychain::default()
    }
}

// ---- market-token --------------------------------------------------------------------------------

#[test]
fn the_token_is_saved_from_the_environment_shown_and_deleted() {
    let mut world = World::default();
    world.env.insert(TOKEN_VAR, "nmk_abc".to_owned());
    assert_eq!(
        world.run(&["market-token", "save"]),
        ok("signed in: the marketplace token is in the OS keychain\n")
    );
    assert_eq!(world.run(&["market-token", "show"]), ok("nmk_abc\n"));
    // A new sign-in replaces it.
    world.env.insert(TOKEN_VAR, "nmk_def".to_owned());
    world.run(&["market-token", "save"]);
    assert_eq!(world.run(&["market-token", "show"]), ok("nmk_def\n"));
    assert_eq!(world.run(&["market-token", "delete"]), ok("signed out\n"));
    assert_eq!(
        world.run(&["market-token", "delete"]),
        ok("not signed in\n")
    );
    // The signing key's entry is another one.
    assert_eq!(*world.keychain.secret.borrow(), None);
}

#[test]
fn saving_needs_a_token_in_the_environment() {
    let mut world = World::default();
    let wanted = failed(1, "set NOTCHO_MARKET_TOKEN to the token to store");
    assert_eq!(world.run(&["market-token", "save"]), wanted);
    world.env.insert(TOKEN_VAR, String::new());
    assert_eq!(world.run(&["market-token", "save"]), wanted);
    assert_eq!(*world.token.secret.borrow(), None);
}

#[test]
fn without_a_token_show_exits_3() {
    assert_eq!(
        World::default().run(&["market-token", "show"]),
        failed(NO_KEY, "not signed in to the marketplace: run notcho login")
    );
}

#[test]
fn a_failing_keychain_is_reported() {
    let mut world = World {
        token: failing("locked"),
        ..World::default()
    };
    world.env.insert(TOKEN_VAR, "nmk_abc".to_owned());
    assert_eq!(
        world.run(&["market-token", "save"]),
        failed(
            1,
            "the marketplace token couldn't be stored in the keychain: locked"
        )
    );
    assert_eq!(
        world.run(&["market-token", "show"]),
        failed(1, "the marketplace token couldn't be read: locked")
    );
    assert_eq!(
        world.run(&["market-token", "delete"]),
        failed(1, "the marketplace token couldn't be removed: locked")
    );
}

// ---- keys sign-link ------------------------------------------------------------------------------

fn signed(outcome: &Outcome) -> (String, String) {
    assert_eq!((outcome.code, outcome.stderr.as_str()), (0, ""));
    assert!(outcome.stdout.ends_with('\n'));
    let body: Value = serde_json::from_str(&outcome.stdout).unwrap();
    (
        body["key"].as_str().unwrap().to_owned(),
        body["signature"].as_str().unwrap().to_owned(),
    )
}

#[test]
fn sign_link_signs_the_account_and_nonce_with_the_keychains_key() {
    let world = World::default();
    *world.keychain.secret.borrow_mut() = Some(STORED_1.to_owned());
    let (key, signature) = signed(&world.run(&["keys", "sign-link", "acc 1", "nonce-1"]));
    assert_eq!(key, PUBLIC_1);
    let public = PublicKey::from_str(&key).unwrap();
    assert!(public.verifies_account_link("acc 1", "nonce-1", &signature));
    assert!(!public.verifies_account_link("acc 1", "nonce-2", &signature));
}

#[test]
fn sign_link_prefers_an_exported_key_in_the_environment() {
    let mut world = World::default();
    *world.keychain.secret.borrow_mut() = Some(STORED_1.to_owned());
    let backup = export(
        &DeveloperKey::from_seed([2; 32]).into(),
        "pass",
        &[0; 16],
        &[0; 24],
    );
    world.env.insert(KEY_VAR, backup);
    world.env.insert(PASSPHRASE_VAR, "pass".to_owned());
    let (key, _) = signed(&world.run(&["keys", "sign-link", "a", "n"]));
    assert_eq!(key, DeveloperKey::from_seed([2; 32]).public().to_string());
}

#[test]
fn sign_link_needs_a_readable_key() {
    assert_eq!(
        World::default().run(&["keys", "sign-link", "a", "n"]),
        failed(
            NO_KEY,
            "no signing key: create one with notcho keys new, or set NOTCHO_SIGNING_KEY"
        )
    );
    let world = World {
        keychain: failing("locked"),
        ..World::default()
    };
    assert_eq!(
        world.run(&["keys", "sign-link", "a", "n"]),
        failed(1, "the keychain's notcho key couldn't be read: locked")
    );
}

#[test]
fn the_memory_keychain_deletes_or_fails_as_told() {
    let keychain = MemoryKeychain::default();
    assert_eq!(keychain.delete(), Ok(false));
    *keychain.secret.borrow_mut() = Some("s".to_owned());
    assert_eq!(keychain.delete(), Ok(true));
    assert_eq!(*keychain.secret.borrow(), None);
    assert_eq!(failing("locked").delete(), Err("locked".to_owned()));
}

#[test]
fn a_wrong_command_line_shows_the_usage() {
    for args in [
        &["market-token"][..],
        &["market-token", "list"],
        &["keys", "sign-link", "a"],
    ] {
        let outcome = World::default().run(args);
        assert_eq!(outcome.code, 2);
        assert!(
            outcome
                .stderr
                .contains("sign-link <account> <nonce>, market-token save|show|delete"),
            "{}",
            outcome.stderr
        );
    }
}
