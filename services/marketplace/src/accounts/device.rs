//! The OAuth device authorization grant (RFC 8628) behind `notcho login`.

use super::*;

impl Marketplace {
    /// RFC 8628 §3.1–3.2: a device code for the CLI and a user code to type in the browser,
    /// asked for from `ip`.
    pub async fn start_device(
        &self,
        client_id: &str,
        scope: &str,
        ip: &str,
    ) -> Result<DeviceStart, OAuthError> {
        if client_id != CLI_CLIENT {
            return Err(OAuthError::InvalidClient);
        }
        let scopes = publish_scopes(scope.split_whitespace()).ok_or(OAuthError::InvalidScope)?;
        self.limit_start("device", ip).await.map_err(|error| {
            if error == Error::RateLimited {
                OAuthError::RateLimited
            } else {
                OAuthError::ServerError
            }
        })?;
        let device_code = self.secret(32);
        let user_code = self.user_code();
        let grant = DeviceGrant {
            code_hash: hash(&device_code),
            user_code: user_code.clone(),
            scopes,
            expires_at: self.now() + DEVICE_SECONDS,
            poll_every: DEVICE_POLL_SECONDS,
            last_poll: 0,
            account_id: None,
            denied: false,
        };
        self.ports.store.insert_device(&grant).await?;
        let verification_uri = format!("{}/device", self.site);
        Ok(DeviceStart {
            device_code,
            verification_uri_complete: format!("{verification_uri}?code={user_code}"),
            verification_uri,
            user_code,
            expires_in: DEVICE_SECONDS,
            interval: DEVICE_POLL_SECONDS,
        })
    }

    /// Eight letters from [`USER_CODE_ALPHABET`], as `XXXX-XXXX`.
    fn user_code(&self) -> String {
        let letters: Vec<char> = self
            .ports
            .random
            .bytes(8)
            .into_iter()
            .map(|b| char::from(USER_CODE_ALPHABET[usize::from(b) % USER_CODE_ALPHABET.len()]))
            .collect();
        let (first, second) = letters.split_at(4);
        format!(
            "{}-{}",
            first.iter().collect::<String>(),
            second.iter().collect::<String>()
        )
    }

    /// The browser's answer to a user code: approving needs a TOTP code, denying doesn't. Each
    /// counts as a lookup by `principal` from `ip` (NOT-554), so guessed codes can't deny others'
    /// requests; `RateLimited` past the limit.
    pub async fn decide_device(
        &self,
        principal: &Principal,
        ip: &str,
        user_code: &str,
        approve: bool,
        code: Option<&str>,
    ) -> Result<()> {
        let account = Self::session_of(principal)?;
        self.limit_lookup(principal, ip).await?;
        let grant = self.waiting_device(user_code).await?;
        let grant = grant.ok_or(Error::InvalidToken)?;
        let approver = if approve {
            self.second_factor(principal, code).await?;
            Some(account.id.as_str())
        } else {
            None
        };
        // Another request may have decided it meanwhile.
        if self
            .ports
            .store
            .decide_device(&grant.code_hash, approver)
            .await?
        {
            Ok(())
        } else {
            Err(Error::InvalidToken)
        }
    }

    /// What the device page shows of the request user code `user_code` names while it waits:
    /// its age in seconds and its scopes (RFC 8628 §5.4). Each lookup by `principal` from `ip`
    /// counts, found or not; `RateLimited` past the limit.
    pub async fn device_request(
        &self,
        principal: &Principal,
        ip: &str,
        user_code: &str,
    ) -> Result<Option<(i64, Vec<String>)>> {
        self.limit_lookup(principal, ip).await?;
        let grant = self.waiting_device(user_code).await?;
        let started = |g: &DeviceGrant| g.expires_at - DEVICE_SECONDS;
        Ok(grant.map(|g| (self.now() - started(&g), g.scopes)))
    }

    /// The request user code `user_code` names (typed in any case, with or without its dash),
    /// if it is neither expired nor decided.
    async fn waiting_device(&self, user_code: &str) -> Result<Option<DeviceGrant>> {
        let typed: String = user_code
            .chars()
            .filter(char::is_ascii_alphabetic)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let user_code = format!(
            "{}-{}",
            typed.get(..4).unwrap_or_default(),
            typed.get(4..).unwrap_or_default()
        );
        let grant = self.ports.store.device_by_user_code(&user_code).await?;
        let now = self.now();
        Ok(grant.filter(|g| g.expires_at > now && g.account_id.is_none() && !g.denied))
    }

    /// RFC 8628 §3.4–3.5: the CLI's poll. An approved grant is redeemed once for an API token.
    pub async fn poll_device(
        &self,
        client_id: &str,
        grant_type: &str,
        device_code: &str,
    ) -> Result<Issued, OAuthError> {
        if grant_type != DEVICE_GRANT {
            return Err(OAuthError::UnsupportedGrantType);
        }
        if client_id != CLI_CLIENT {
            return Err(OAuthError::InvalidClient);
        }
        let store = &self.ports.store;
        let code_hash = hash(device_code);
        let mut grant = store
            .device(&code_hash)
            .await?
            .ok_or(OAuthError::InvalidGrant)?;
        let now = self.now();
        if grant.expires_at <= now {
            store.delete_device(&code_hash).await?;
            return Err(OAuthError::ExpiredToken);
        }
        let too_soon = now - grant.last_poll < grant.poll_every;
        if too_soon {
            grant.poll_every += SLOW_DOWN_SECONDS;
        }
        store.record_poll(&code_hash, now, grant.poll_every).await?;
        if too_soon {
            return Err(OAuthError::SlowDown);
        }
        if grant.denied {
            store.delete_device(&code_hash).await?;
            return Err(OAuthError::AccessDenied);
        }
        let Some(account) = &grant.account_id else {
            return Err(OAuthError::AuthorizationPending);
        };
        // Only the poll that deletes the grant redeems it.
        if !store.delete_device(&code_hash).await? {
            return Err(OAuthError::InvalidGrant);
        }
        let scope = grant.scopes.join(" ");
        let (_, token) = self
            .issue(account, grant.scopes, "notcho login", None)
            .await?;
        Ok(Issued { token, scope })
    }
}
