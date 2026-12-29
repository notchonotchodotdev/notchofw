//! Rate limits (ADR 0032 §7) and the clean-up of what expired.

use super::*;

/// Sign-in links per address, and per connecting IP, an hour: mail can't be sent to anyone
/// without limit.
const LINKS_PER_ADDRESS: u32 = 5;
const LINKS_PER_IP: u32 = 20;
const LINK_WINDOW: i64 = 3600;
/// Device grants, and GitHub sign-in states, per connecting IP an hour: anyone can start one, so
/// the tables can't be filled without limit.
const STARTS_PER_IP: u32 = 30;
const START_WINDOW: i64 = 3600;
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
/// Checkouts per account, and per connecting IP, an hour (ADR 0033 §7: card testing).
const CHECKOUTS_PER_ACCOUNT: u32 = 10;
const CHECKOUTS_PER_IP: u32 = 30;
const CHECKOUT_WINDOW: i64 = 3600;
/// Device deactivations per license in any 30 days: each frees a slot for a new token.
const DEACTIVATIONS: u32 = 5;
const DEACTIVATION_WINDOW: i64 = 30 * 86_400;
/// License refreshes per device key an hour (NOT-540): a day's check and the claims after two
/// Buy… or Restore Purchase… (20 each) fit.
const REFRESHES: u32 = 60;
const REFRESH_WINDOW: i64 = 3600;
/// Device page lookups of a user code per account, and per connecting IP, an hour (NOT-552): a
/// sign-in looks its code up three times (the link, the typed code, the decision; NOT-554), so a
/// developer has room, but nobody can probe codes for others' requests or deny them.
const LOOKUPS_PER_ACCOUNT: u32 = 20;
const LOOKUPS_PER_IP: u32 = 60;
const LOOKUP_WINDOW: i64 = 3600;

/// What a per-IP limit counts `ip` as: an IPv6 client by its /64, which one host or home is
/// given whole (NOT-543); anything else as it is.
fn network(ip: &str) -> String {
    match ip.parse::<std::net::Ipv6Addr>() {
        Ok(v6) => format!(
            "{}/64",
            std::net::Ipv6Addr::from(v6.to_bits() & !u128::from(u64::MAX))
        ),
        Err(_) => ip.to_owned(),
    }
}

impl Marketplace {
    /// Counts one `key` event; `RateLimited` past `limit` in the window.
    async fn limit(&self, key: &str, limit: u32, window: i64) -> Result<()> {
        if self.ports.limiter.hit(key, limit, window).await? {
            Ok(())
        } else {
            Err(Error::RateLimited)
        }
    }

    /// Counts a sign-in link for `email` from `ip`: the IP first, so a refused IP doesn't use up
    /// the address's links.
    pub(super) async fn limit_link(&self, email: &str, ip: &str) -> Result<()> {
        self.limit(
            &format!("link-ip:{}", network(ip)),
            LINKS_PER_IP,
            LINK_WINDOW,
        )
        .await?;
        self.limit(&format!("link:{email}"), LINKS_PER_ADDRESS, LINK_WINDOW)
            .await
    }

    /// Counts a sign-in started from `ip`: `what` is `device` or `github`.
    pub(super) async fn limit_start(&self, what: &str, ip: &str) -> Result<()> {
        self.limit(
            &format!("{what}-ip:{}", network(ip)),
            STARTS_PER_IP,
            START_WINDOW,
        )
        .await
    }

    pub(super) async fn limit_totp(&self, account: &str) -> Result<()> {
        self.limit(&format!("totp:{account}"), TOTP_TRIES, TOTP_WINDOW)
            .await
    }

    /// Counts a write by the request's token.
    pub async fn count_write(&self, principal: &Principal) -> Result<()> {
        self.limit(
            &format!("write:{}", principal.token.id),
            WRITES,
            WRITE_WINDOW,
        )
        .await
    }

    /// Counts a report by the request's account.
    pub async fn count_report(&self, principal: &Principal) -> Result<()> {
        self.limit(
            &format!("report:{}", principal.account.id),
            REPORTS,
            REPORT_WINDOW,
        )
        .await
    }

    /// Counts a checkout by the request's account from `ip`: the IP first, as for links.
    pub async fn count_checkout(&self, principal: &Principal, ip: &str) -> Result<()> {
        self.limit(
            &format!("checkout-ip:{}", network(ip)),
            CHECKOUTS_PER_IP,
            CHECKOUT_WINDOW,
        )
        .await?;
        self.limit(
            &format!("checkout:{}", principal.account.id),
            CHECKOUTS_PER_ACCOUNT,
            CHECKOUT_WINDOW,
        )
        .await
    }

    /// Counts a device deactivation of license `id`.
    pub async fn count_deactivation(&self, id: &str) -> Result<()> {
        self.limit(
            &format!("deactivate:{id}"),
            DEACTIVATIONS,
            DEACTIVATION_WINDOW,
        )
        .await
    }

    /// Counts a license refresh signed by `device`'s key.
    pub async fn count_refresh(&self, device: &str) -> Result<()> {
        self.limit(&format!("refresh:{device}"), REFRESHES, REFRESH_WINDOW)
            .await
    }

    /// Counts a device page lookup of a user code by `principal`'s account from `ip`: the IP
    /// first, as for links.
    pub(super) async fn limit_lookup(&self, principal: &Principal, ip: &str) -> Result<()> {
        self.limit(
            &format!("lookup-ip:{}", network(ip)),
            LOOKUPS_PER_IP,
            LOOKUP_WINDOW,
        )
        .await?;
        self.limit(
            &format!("lookup:{}", principal.account.id),
            LOOKUPS_PER_ACCOUNT,
            LOOKUP_WINDOW,
        )
        .await
    }

    /// Deletes the sign-in links, states, challenges, device grants and sessions that expired, and
    /// forgets ended rate-limit windows; returns how many rows went. The service runs it hourly.
    pub async fn clean_up(&self) -> Result<u64> {
        self.ports.limiter.prune().await?;
        Ok(self.ports.store.delete_expired(self.now()).await?)
    }
}
