//! Sign-in: emailed single-use links, GitHub OAuth and sessions.

use super::*;

impl Marketplace {
    /// Mails `email` a single-use sign-in link, asked for from `ip`. It says nothing about whether
    /// an account exists.
    pub async fn request_sign_in(&self, email: &str, ip: &str) -> Result<()> {
        let email = normalize_email(email).ok_or(Error::InvalidEmail)?;
        self.limit_link(&email, ip).await?;
        let token = self
            .put_secret(SecretKind::SignInLink, &email, SIGN_IN_LINK_SECONDS)
            .await?;
        // The website's page posts the token back, so a mail scanner opening the link doesn't use it up.
        let link = format!("{}/sign-in?token={token}", self.site);
        self.ports.mailer.send_sign_in_link(&email, &link).await?;
        Ok(())
    }

    /// Signs in with a mailed link's token, making the account on first use; returns a session.
    pub async fn sign_in_with_link(&self, token: &str) -> Result<String> {
        let email = self.take_secret(SecretKind::SignInLink, token).await?;
        let account = match self.ports.store.account_by_email(&email).await? {
            Some(account) => account,
            None => self.create_account(Some(email), None).await?,
        };
        self.session(&account.id).await
    }

    /// Where to send the browser to sign in with GitHub, asked for from `ip`.
    pub async fn github_sign_in_url(&self, ip: &str) -> Result<String> {
        self.limit_start("github", ip).await?;
        let state = self
            .put_secret(SecretKind::OAuthState, "", OAUTH_STATE_SECONDS)
            .await?;
        Ok(self.ports.github.authorize_url(&state))
    }

    /// Finishes GitHub sign-in: the account linked to the GitHub user, else the one with its
    /// verified email (linking it), else a new one. Returns a session.
    pub async fn sign_in_with_github(&self, code: &str, state: &str) -> Result<String> {
        self.take_secret(SecretKind::OAuthState, state).await?;
        let user = self.ports.github.user(code).await?;
        let email = user.email.as_deref().and_then(normalize_email);
        let store = &self.ports.store;
        let account = if let Some(account) = store.account_by_github(user.id).await? {
            // Its own GitHub user: only the login can have changed.
            store.set_github(&account.id, user.id, &user.login).await?;
            account
        } else if let Some(account) = self.find_by_email(email.as_deref()).await? {
            if !store.set_github(&account.id, user.id, &user.login).await? {
                return Err(Error::AccountConflict);
            }
            account
        } else {
            self.create_account(email, Some((user.id, user.login)))
                .await?
        };
        self.session(&account.id).await
    }

    async fn find_by_email(&self, email: Option<&str>) -> Result<Option<Account>> {
        match email {
            Some(email) => Ok(self.ports.store.account_by_email(email).await?),
            None => Ok(None),
        }
    }

    /// Who a bearer token belongs to.
    pub async fn authenticate(&self, bearer: &str) -> Result<Principal> {
        let token = self
            .ports
            .store
            .token(&hash(bearer))
            .await?
            .ok_or(Error::Unauthorized)?;
        if token.expires_at.is_some_and(|at| at <= self.now()) {
            return Err(Error::Unauthorized);
        }
        let account = self
            .ports
            .store
            .account(&token.account_id)
            .await?
            .ok_or(Error::Unauthorized)?;
        Ok(Principal { account, token })
    }

    /// Ends the token the request came with.
    pub async fn sign_out(&self, principal: &Principal) -> Result<()> {
        self.ports
            .store
            .delete_token(&principal.account.id, &principal.token.id)
            .await?;
        Ok(())
    }
}
