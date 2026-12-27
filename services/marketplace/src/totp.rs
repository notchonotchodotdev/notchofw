//! Time-based one-time passwords (RFC 6238): six digits, HMAC-SHA-1, 30-second steps.

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;

/// Seconds per step.
pub const STEP: i64 = 30;

/// The code for `secret` at time step `step`.
#[must_use]
pub fn code(secret: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC takes a key of any length");
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    // RFC 4226 §5.3: dynamic truncation.
    let offset = usize::from(digest[19] & 0x0f);
    let value = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    format!("{:06}", value % 1_000_000)
}

/// The step `typed` is the code of, at `now` or one step either side, if it is later than
/// `last_step` (each step works once).
#[must_use]
pub fn check(secret: &[u8], typed: &str, now: i64, last_step: i64) -> Option<i64> {
    // Codes are six digits, so anything else matches no step.
    let typed = typed.trim();
    let step = now / STEP;
    [step - 1, step, step + 1]
        .into_iter()
        .find(|&candidate| candidate > last_step && code(secret, candidate) == typed)
}
