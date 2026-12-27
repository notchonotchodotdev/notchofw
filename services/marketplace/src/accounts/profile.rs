//! The developer profile: display name, website and a DNS-verified domain.

use super::*;

impl Marketplace {
    pub async fn profile(&self, principal: &Principal) -> Result<Profile> {
        let account = self.current(principal).await?;
        let keys = self.ports.store.keys(&account.id).await?;
        Ok(Profile {
            id: account.id,
            email: account.email,
            display_name: account.display_name,
            website: account.website,
            github_login: account.github_login,
            domain: account.domain,
            domain_verified: account.domain_verified,
            second_factor: account.totp_enabled,
            keys: keys.into_iter().map(|k| k.key).collect(),
        })
    }

    pub async fn update_profile(
        &self,
        principal: &Principal,
        change: &ProfileChange,
    ) -> Result<Profile> {
        let mut account = self.current(principal).await?;
        if let Some(name) = &change.display_name {
            account.display_name = display_name(name)?;
        }
        if let Some(url) = &change.website {
            account.website = website(url)?;
        }
        self.ports.store.update_account(&account).await?;
        self.profile(principal).await
    }

    /// Sets the account's domain, unverified until its TXT record holds the returned value.
    pub async fn set_domain(&self, principal: &Principal, domain: &str) -> Result<DomainChallenge> {
        let mut account = self.current(principal).await?;
        let domain = normalize_domain(domain).ok_or(Error::InvalidInput(
            "domain",
            "use a domain name such as example.com",
        ))?;
        let value = format!("{TXT_PREFIX}{}", self.secret(24));
        let name = format!("{TXT_NAME}.{domain}");
        account.domain = Some(domain);
        account.domain_token = Some(value.clone());
        account.domain_verified = false;
        self.ports.store.update_account(&account).await?;
        Ok(DomainChallenge { name, value })
    }

    /// Verifies the domain if its TXT record holds the value [`Self::set_domain`] gave.
    pub async fn verify_domain(&self, principal: &Principal) -> Result<()> {
        let mut account = self.current(principal).await?;
        let (Some(domain), Some(value)) = (&account.domain, &account.domain_token) else {
            return Err(Error::InvalidInput("domain", "set a domain first"));
        };
        let records = self.ports.dns.txt(&format!("{TXT_NAME}.{domain}")).await?;
        if !records.iter().any(|r| r == value) {
            return Err(Error::DomainNotVerified);
        }
        account.domain_verified = true;
        self.ports.store.update_account(&account).await?;
        Ok(())
    }
}
