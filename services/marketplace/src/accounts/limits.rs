//! Rate limits (ADR 0032 §7) and the clean-up of what expired.

use super::*;

/// Sign-in links per address, and per connecting IP, an hour: mail can't be sent to anyone
/// without limit.
const LINKS_PER_ADDRESS: u32 = 5;
const LINKS_PER_IP: u32 = 20;
const LINK_WINDOW: i64 = 3600;
/// TOTP codes checked per account in 15 minutes. Every check counts, right or wrong, so guesses
/// sent at the same time can't slip past the count.
const TOTP_TRIES: u32 = 10;
const TOTP_WINDOW: i64 = 15 * 60;
/// Writes per token a minute.
const WRITES: u32 = 60;
const WRITE_WINDOW: i64 = 60;
/// Reports per account an hour (NOT-484).
const REPORTS: u32 = 10;
const REPORT_WINDOW: i64 = 3600;

impl Marketplace {
    /// Counts one `key` event; `RateLimited` past `limit` in the window.
    fn limit(&self, key: &str, limit: u32, window: i64) -> Result<()> {
        if self.ports.limiter.hit(key, limit, window) {
            Ok(())
        } else {
            Err(Error::RateLimited)
        }
    }

    /// Counts a sign-in link for `email` from `ip`: the IP first, so a refused IP doesn't use up
    /// the address's links.
    pub(super) fn limit_link(&self, email: &str, ip: &str) -> Result<()> {
        self.limit(&format!("link-ip:{ip}"), LINKS_PER_IP, LINK_WINDOW)?;
        self.limit(&format!("link:{email}"), LINKS_PER_ADDRESS, LINK_WINDOW)
    }

    pub(super) fn limit_totp(&self, account: &str) -> Result<()> {
        self.limit(&format!("totp:{account}"), TOTP_TRIES, TOTP_WINDOW)
    }

    /// Counts a write by the request's token.
    pub fn count_write(&self, principal: &Principal) -> Result<()> {
        self.limit(
            &format!("write:{}", principal.token.id),
            WRITES,
            WRITE_WINDOW,
        )
    }

    /// Counts a report by the request's account.
    pub fn count_report(&self, principal: &Principal) -> Result<()> {
        self.limit(
            &format!("report:{}", principal.account.id),
            REPORTS,
            REPORT_WINDOW,
        )
    }

    /// Deletes the sign-in links, states, challenges, device grants and sessions that expired, and
    /// forgets ended rate-limit windows; returns how many rows went. The service runs it hourly.
    pub async fn clean_up(&self) -> Result<u64> {
        self.ports.limiter.prune();
        Ok(self.ports.store.delete_expired(self.now()).await?)
    }
}
