//! TOTP (RFC 6238): six digits, HMAC-SHA-1, 30-second steps, one step of drift either way, and
//! each step used at most once.
#![cfg(not(loom))]

use notcho_marketplace::totp::{check, code};

const SECRET: &[u8] = b"12345678901234567890";

#[test]
fn codes_match_the_rfc_6238_sha1_vectors() {
    // RFC 6238 Appendix B gives 8 digits; the last 6 are the 6-digit code.
    assert_eq!(code(SECRET, 59 / 30), "287082");
    assert_eq!(code(SECRET, 1_111_111_109 / 30), "081804");
    assert_eq!(code(SECRET, 1_234_567_890 / 30), "005924");
    assert_eq!(code(SECRET, 20_000_000_000 / 30), "353130");
}

#[test]
fn a_code_from_this_step_or_one_either_side_checks_and_returns_its_step() {
    let now = 1_234_567_890;
    let step = now / 30;
    assert_eq!(check(SECRET, &code(SECRET, step), now, 0), Some(step));
    assert_eq!(
        check(SECRET, &code(SECRET, step - 1), now, 0),
        Some(step - 1)
    );
    assert_eq!(
        check(SECRET, &code(SECRET, step + 1), now, 0),
        Some(step + 1)
    );
    assert_eq!(check(SECRET, &code(SECRET, step - 2), now, 0), None);
    assert_eq!(check(SECRET, &code(SECRET, step + 2), now, 0), None);
}

#[test]
fn a_step_already_used_or_older_is_refused() {
    let now = 1_234_567_890;
    let step = now / 30;
    assert_eq!(check(SECRET, &code(SECRET, step), now, step), None);
    assert_eq!(check(SECRET, &code(SECRET, step - 1), now, step - 1), None);
    // A later step than the last one used still checks.
    assert_eq!(
        check(SECRET, &code(SECRET, step), now, step - 1),
        Some(step)
    );
}

#[test]
fn a_code_that_isnt_six_digits_is_refused() {
    let now = 1_234_567_890;
    let good = code(SECRET, now / 30);
    assert_eq!(check(SECRET, &format!("{good}0"), now, 0), None);
    assert_eq!(check(SECRET, &good[..5], now, 0), None);
    assert_eq!(check(SECRET, "", now, 0), None);
    assert_eq!(check(SECRET, "12345a", now, 0), None);
    assert_eq!(check(SECRET, "+00592", now, 0), None);
    // Spaces around it are a typing habit, not a different code.
    assert_eq!(check(SECRET, &format!(" {good} "), now, 0), Some(now / 30));
}
