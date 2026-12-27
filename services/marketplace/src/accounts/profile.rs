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
        let account = self.current(principal).await?;
        let name = change
            .display_name
            .as_deref()
            .map(display_name)
            .transpose()?;
        let url = change.website.as_deref().map(website).transpose()?;
        self.ports
            .store
            .set_profile(
                &account.id,
                name.as_ref().map(Option::as_deref),
                url.as_ref().map(Option::as_deref),
            )
            .await?;
        self.profile(principal).await
    }

    /// Sets the account's domain, unverified until its TXT record holds the returned value.
    pub async fn set_domain(&self, principal: &Principal, domain: &str) -> Result<DomainChallenge> {
        let account = self.current(principal).await?;
        let domain = normalize_domain(domain).ok_or(Error::InvalidInput(
            "domain",
            "use a domain name such as example.com",
        ))?;
        let value = format!("{TXT_PREFIX}{}", self.secret(24));
        let name = format!("{TXT_NAME}.{domain}");
        self.ports
            .store
            .set_domain(&account.id, &domain, &value)
            .await?;
        Ok(DomainChallenge { name, value })
    }

    /// Verifies the domain if its TXT record holds the value [`Self::set_domain`] gave, and no
    /// other account verified it first.
    pub async fn verify_domain(&self, principal: &Principal) -> Result<()> {
        let account = self.current(principal).await?;
        let (Some(domain), Some(value)) = (&account.domain, &account.domain_token) else {
            return Err(Error::InvalidInput("domain", "set a domain first"));
        };
        let records = self.ports.dns.txt(&format!("{TXT_NAME}.{domain}")).await?;
        if !records.iter().any(|r| r == value) {
            return Err(Error::DomainNotVerified);
        }
        match self
            .ports
            .store
            .verify_domain(&account.id, domain, value)
            .await
        {
            Ok(true) => Ok(()),
            // The domain changed while its record was read.
            Ok(false) => Err(Error::Conflict),
            Err(StoreError::Conflict) => Err(Error::DomainTaken),
            Err(error) => Err(error.into()),
        }
    }
}
