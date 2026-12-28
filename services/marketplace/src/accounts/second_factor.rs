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

    /// Turns TOTP on with a code from its secret; returns the recovery codes, shown this once.
    pub async fn confirm_totp(&self, principal: &Principal, code: &str) -> Result<Vec<String>> {
        let account = self.current(principal).await?;
        if account.totp_enabled {
            return Err(Error::SecondFactorEnabled);
        }
        if account.totp_secret.is_none() {
            return Err(Error::InvalidInput("totp", "start setting up TOTP first"));
        }
        self.use_code(&account, code, true).await?;
        self.recovery_codes(&account.id).await
    }

    /// New recovery codes for a fresh TOTP code, replacing the old ones; shown this once.
    pub async fn new_recovery_codes(
        &self,
        principal: &Principal,
        code: &str,
    ) -> Result<Vec<String>> {
        let account = self.current(principal).await?;
        self.step_up(&account, Some(code)).await?;
        self.recovery_codes(&account.id).await
    }

    /// [`RECOVERY_CODES`] codes of 80 random bits, as `XXXX-XXXX-XXXX-XXXX` in base32, stored by
    /// the SHA-256 of their 16 letters and digits.
    async fn recovery_codes(&self, account: &str) -> Result<Vec<String>> {
        let raw: Vec<String> = (0..RECOVERY_CODES)
            .map(|_| BASE32_NOPAD.encode(&self.ports.random.bytes(10)))
            .collect();
        let hashes: Vec<String> = raw.iter().map(|code| hash(code)).collect();
        self.ports
            .store
            .set_recovery_codes(account, &hashes)
            .await?;
        Ok(raw
            .iter()
            .map(|code| {
                let groups: Vec<&str> = [0, 4, 8, 12].iter().map(|&i| &code[i..i + 4]).collect();
                groups.join("-")
            })
            .collect())
    }

    /// Turns TOTP off with a recovery code, using it up, for when the authenticator is lost; TOTP
    /// can then be set up again. A wrong code counts against the account's TOTP tries. The
    /// account's other sessions and API tokens end, and its email gets a notice.
    pub async fn reset_totp(&self, principal: &Principal, recovery_code: &str) -> Result<()> {
        let account = self.current(principal).await?;
        if !account.totp_enabled {
            return Err(Error::SecondFactorRequired);
        }
        self.limit_totp(&account.id).await?;
        let typed: String = recovery_code
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if !self
            .ports
            .store
            .reset_totp(&account.id, &hash(&typed), &principal.token.id)
            .await?
        {
            return Err(Error::InvalidCode);
        }
        if let Some(email) = &account.email {
            // The reset holds either way: failing it now would only hide that it happened.
            if let Err(PortError(why)) = self
                .ports
                .mailer
                .send_notice(email, RESET_SUBJECT, RESET_NOTICE)
                .await
            {
                eprintln!("TOTP reset notice to account {} failed: {why}", account.id);
            }
        }
        Ok(())
    }

    /// Checks a TOTP code (counted against the account's tries) and records its step, so it works
    /// once even for two requests at the same time; `enable` turns TOTP on with it.
    async fn use_code(&self, account: &Account, code: &str, enable: bool) -> Result<()> {
        self.limit_totp(&account.id).await?;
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
