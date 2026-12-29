//! Scoped API tokens, and what publishing needs.

use super::*;

impl Marketplace {
    /// Makes a scoped API token, with a TOTP code.
    pub async fn create_token(
        &self,
        principal: &Principal,
        label: &str,
        scopes: &[String],
        code: &str,
    ) -> Result<NewToken> {
        let account = Self::session_of(principal)?;
        let label = label.trim();
        if label.is_empty()
            || label.chars().count() > MAX_NAME_CHARS
            || label.chars().any(char::is_control)
        {
            return Err(Error::InvalidInput("label", "use 1 to 64 characters"));
        }
        let scopes = publish_scopes(scopes.iter().map(String::as_str)).ok_or(
            Error::InvalidInput("scopes", "use publish:* or publish:<plugin id>"),
        )?;
        self.second_factor(principal, Some(code)).await?;
        let (id, token) = self.issue(&account.id, scopes, label, None).await?;
        Ok(NewToken { id, token })
    }

    /// The account's API tokens (not its sessions), oldest first.
    pub async fn tokens(&self, principal: &Principal) -> Result<Vec<TokenInfo>> {
        let account = Self::session_of(principal)?;
        let tokens = self.ports.store.tokens(&account.id).await?;
        Ok(tokens
            .into_iter()
            .filter(|t| !t.scopes.iter().any(|s| s == SESSION_SCOPE))
            .map(|t| TokenInfo {
                id: t.id,
                label: t.label,
                scopes: t.scopes,
                created_at: t.created_at,
            })
            .collect())
    }

    pub async fn revoke_token(&self, principal: &Principal, id: &str) -> Result<()> {
        let account = Self::session_of(principal)?;
        if self.ports.store.delete_token(&account.id, id).await? {
            Ok(())
        } else {
            Err(Error::NotFound)
        }
    }

    /// Whether the request may publish `listing`: a token scoped to it or to every listing, on an
    /// account with a second factor.
    pub fn may_publish(&self, principal: &Principal, listing: &str) -> Result<()> {
        let scoped = principal
            .token
            .scopes
            .iter()
            .any(|s| s == PUBLISH_ALL || s.strip_prefix("publish:") == Some(listing));
        if !scoped {
            return Err(Error::Forbidden);
        }
        if !principal.account.totp_enabled {
            return Err(Error::SecondFactorRequired);
        }
        Ok(())
    }

    /// Whether the request may act as a reviewer or moderator: [`Self::may_review`] with a fresh
    /// TOTP `code`, since a session alone (from an emailed link or GitHub) is one factor.
    pub async fn may_moderate(&self, principal: &Principal, code: Option<&str>) -> Result<()> {
        self.may_review(principal)?;
        self.second_factor(principal, code).await
    }

    /// Whether the request may review uploads: a session (not an API token) of a reviewer
    /// account with TOTP on.
    pub fn may_review(&self, principal: &Principal) -> Result<()> {
        if !Self::session_of(principal)?.reviewer {
            return Err(Error::Forbidden);
        }
        if !principal.account.totp_enabled {
            return Err(Error::SecondFactorRequired);
        }
        Ok(())
    }
}
