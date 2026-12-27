//! Linking a signing key (ADR 0032 §2).

use super::*;

impl Marketplace {
    /// A single-use nonce for [`Self::link_key`], for a session or an API token (`notcho keys link`).
    pub async fn key_challenge(&self, principal: &Principal) -> Result<KeyChallenge> {
        let account = &principal.account;
        let nonce = self
            .put_secret(SecretKind::KeyChallenge, &account.id, KEY_CHALLENGE_SECONDS)
            .await?;
        Ok(KeyChallenge {
            account: account.id.clone(),
            nonce,
        })
    }

    /// Links `key` with its signature over `notcho-account-v1\n` and `{account, nonce}`. With an
    /// API token rather than a session it also takes a fresh TOTP `code`, so a token alone links
    /// no key.
    pub async fn link_key(
        &self,
        principal: &Principal,
        nonce: &str,
        key: &str,
        signature: &str,
        code: Option<&str>,
    ) -> Result<()> {
        let account = &principal.account;
        if !principal.is_session() {
            self.step_up(account, code).await?;
        }
        if self.take_secret(SecretKind::KeyChallenge, nonce).await? != account.id {
            return Err(Error::InvalidToken);
        }
        let key = PublicKey::from_str(key)
            .map_err(|_| Error::InvalidInput("key", "use an ed25519: public key"))?;
        if !key.verifies_account_link(&account.id, nonce, signature) {
            return Err(Error::BadSignature);
        }
        let linked = LinkedKey {
            key: key.to_string(),
            account_id: account.id.clone(),
            linked_at: self.now(),
        };
        match self.ports.store.insert_key(&linked).await {
            Err(StoreError::Conflict) => {
                let own = self.ports.store.keys(&account.id).await?;
                if own.iter().any(|k| k.key == linked.key) {
                    Ok(())
                } else {
                    Err(Error::KeyTaken)
                }
            }
            other => Ok(other?),
        }
    }
}
