//! TOTP as the second factor (RFC 6238).

use super::*;

impl Marketplace {
    /// Starts TOTP setup: a new secret, on once [`Self::confirm_totp`] checks a code from it.
    pub async fn begin_totp(&self, principal: &Principal) -> Result<TotpSetup> {
        let account = self.current(principal).await?;
        let secret = self.ports.random.bytes(20);
        let encoded = BASE32_NOPAD.encode(&secret);
        let label = account.email.clone().unwrap_or_else(|| account.id.clone());
        let label: String = url::form_urlencoded::byte_serialize(label.as_bytes()).collect();
        let uri = format!("otpauth://totp/notcho:{label}?secret={encoded}&issuer=notcho");
        if !self
            .ports
            .store
            .set_totp_secret(&account.id, &secret)
            .await?
        {
            return Err(Error::SecondFactorEnabled);
        }
        Ok(TotpSetup {
            secret: encoded,
            uri,
        })
    }

    pub async fn confirm_totp(&self, principal: &Principal, code: &str) -> Result<()> {
        let account = self.current(principal).await?;
        if account.totp_enabled {
            return Err(Error::SecondFactorEnabled);
        }
        if account.totp_secret.is_none() {
            return Err(Error::InvalidInput("totp", "start setting up TOTP first"));
        }
        self.use_code(&account, code, true).await
    }

    /// Checks a TOTP code (counted against the account's tries) and records its step, so it works
    /// once even for two requests at the same time; `enable` turns TOTP on with it.
    async fn use_code(&self, account: &Account, code: &str, enable: bool) -> Result<()> {
        self.limit_totp(&account.id)?;
        let secret = account.totp_secret.as_deref().unwrap_or_default();
        let step = totp::check(secret, code, self.now(), account.totp_last_step)
            .ok_or(Error::InvalidCode)?;
        if self
            .ports
            .store
            .use_totp_step(&account.id, secret, step, enable)
            .await?
        {
            Ok(())
        } else {
            Err(Error::InvalidCode)
        }
    }

    /// A step-up check for minting publish rights: TOTP on and a fresh code.
    pub(super) async fn second_factor(
        &self,
        principal: &Principal,
        code: Option<&str>,
    ) -> Result<()> {
        let account = self.current(principal).await?;
        self.step_up(&account, code).await
    }

    /// TOTP on for `account` and a fresh code.
    pub(super) async fn step_up(&self, account: &Account, code: Option<&str>) -> Result<()> {
        if !account.totp_enabled {
            return Err(Error::SecondFactorRequired);
        }
        self.use_code(account, code.ok_or(Error::InvalidCode)?, false)
            .await
    }
}
