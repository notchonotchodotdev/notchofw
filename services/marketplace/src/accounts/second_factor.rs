//! TOTP as the second factor (RFC 6238).

use super::*;

impl Marketplace {
    /// Starts TOTP setup: a new secret, on once [`Self::confirm_totp`] checks a code from it.
    pub async fn begin_totp(&self, principal: &Principal) -> Result<TotpSetup> {
        let mut account = self.current(principal).await?;
        if account.totp_enabled {
            return Err(Error::SecondFactorEnabled);
        }
        let secret = self.ports.random.bytes(20);
        let encoded = BASE32_NOPAD.encode(&secret);
        let label = account.email.clone().unwrap_or_else(|| account.id.clone());
        let label: String = url::form_urlencoded::byte_serialize(label.as_bytes()).collect();
        let uri = format!("otpauth://totp/notcho:{label}?secret={encoded}&issuer=notcho");
        account.totp_secret = Some(secret);
        account.totp_last_step = 0;
        self.ports.store.update_account(&account).await?;
        Ok(TotpSetup {
            secret: encoded,
            uri,
        })
    }

    pub async fn confirm_totp(&self, principal: &Principal, code: &str) -> Result<()> {
        let mut account = self.current(principal).await?;
        if account.totp_enabled {
            return Err(Error::SecondFactorEnabled);
        }
        if account.totp_secret.is_none() {
            return Err(Error::InvalidInput("totp", "start setting up TOTP first"));
        }
        self.use_code(&mut account, code)?;
        account.totp_enabled = true;
        self.ports.store.update_account(&account).await?;
        Ok(())
    }

    /// Checks a TOTP code and records its step, so it can't be used again.
    fn use_code(&self, account: &mut Account, code: &str) -> Result<()> {
        let secret = account.totp_secret.as_deref().unwrap_or_default();
        let step = totp::check(secret, code, self.now(), account.totp_last_step)
            .ok_or(Error::InvalidCode)?;
        account.totp_last_step = step;
        Ok(())
    }

    /// A step-up check for minting publish rights: TOTP on and a fresh code. Saves the used step.
    pub(super) async fn second_factor(
        &self,
        principal: &Principal,
        code: Option<&str>,
    ) -> Result<()> {
        let mut account = self.current(principal).await?;
        if !account.totp_enabled {
            return Err(Error::SecondFactorRequired);
        }
        self.use_code(&mut account, code.ok_or(Error::InvalidCode)?)?;
        self.ports.store.update_account(&account).await?;
        Ok(())
    }
}
