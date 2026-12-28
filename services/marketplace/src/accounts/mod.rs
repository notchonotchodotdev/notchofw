//! Accounts and sign-in (ADR 0032 §2): emailed single-use links, GitHub OAuth, sessions,
//! developer profiles with a DNS-verified domain, TOTP, scoped API tokens, the OAuth device
//! authorization grant (RFC 8628) for `notcho login`, and linking a signing key. Every secret a
//! client holds is stored as its SHA-256 only.

use std::str::FromStr;
use std::sync::Arc;

use data_encoding::{BASE32_NOPAD, BASE64URL_NOPAD, HEXLOWER};
use notcho_core::signature::PublicKey;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::ports::{Clock, Dns, GitHub, Limiter, Mailer, PortError, Random};
use crate::store::{Account, DeviceGrant, LinkedKey, Secret, SecretKind, Store, StoreError, Token};
use crate::totp;

mod device;
mod keys;
mod limits;
mod profile;
mod second_factor;
mod sign_in;
mod tokens;
mod validate;

use validate::{display_name, normalize_domain, normalize_email, publish_scopes, website};

const SIGN_IN_LINK_SECONDS: i64 = 15 * 60;
const OAUTH_STATE_SECONDS: i64 = 10 * 60;
const KEY_CHALLENGE_SECONDS: i64 = 10 * 60;
/// How long a session lasts.
pub const SESSION_SECONDS: i64 = 30 * 86_400;
const DEVICE_SECONDS: i64 = 10 * 60;
const DEVICE_POLL_SECONDS: i64 = 5;
/// RFC 8628 §3.5: each `slow_down` adds 5 seconds to the interval.
const SLOW_DOWN_SECONDS: i64 = 5;
const SESSION_SCOPE: &str = "session";
const PUBLISH_ALL: &str = "publish:*";
/// The one client the device grant serves: the `notcho` CLI.
pub const CLI_CLIENT: &str = "notcho-cli";
/// RFC 8628 §3.4's `grant_type`.
pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// RFC 8628 §6.1: no vowels (no words), no look-alike digits.
const USER_CODE_ALPHABET: &[u8; 20] = b"BCDFGHJKLMNPQRSTVWXZ";
const TXT_PREFIX: &str = "notcho-verify=";
const TXT_NAME: &str = "_notcho-challenge";
const MAX_NAME_CHARS: usize = 64;
const MAX_URL_BYTES: usize = 2048;
/// Recovery codes made at a time (NOT-529).
const RECOVERY_CODES: usize = 10;
/// The notice a recovery-code reset mails the account (NOT-536).
const RESET_SUBJECT: &str = "Your notcho marketplace TOTP was turned off";
const RESET_NOTICE: &str = "A recovery code just turned off TOTP on your notcho marketplace \
account, and every other session and API token was signed out. If that wasn't you, sign in \
and set up TOTP again at once.";

/// Why a request failed; [`Error::code`] is the API's stable `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidEmail,
    /// A sign-in link, OAuth state, user code or key challenge that is unknown, used or expired.
    InvalidToken,
    /// A field that doesn't read, and why.
    InvalidInput(&'static str, &'static str),
    InvalidCode,
    Unauthorized,
    Forbidden,
    SecondFactorRequired,
    SecondFactorEnabled,
    DomainNotVerified,
    BadSignature,
    KeyTaken,
    /// GitHub's verified email belongs to an account linked to another GitHub user.
    AccountConflict,
    /// Another request changed the same thing; trying again works.
    Conflict,
    /// Another account verified the domain first.
    DomainTaken,
    /// Too many requests of this kind for now.
    RateLimited,
    NotFound,
    /// Mail, GitHub or DNS failed.
    Upstream(String),
    /// The database failed.
    Internal(String),
}

impl Error {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidEmail => "invalid_email",
            Self::InvalidToken => "invalid_token",
            Self::InvalidInput(..) => "invalid_input",
            Self::InvalidCode => "invalid_code",
            Self::Unauthorized => "unauthorized",
            Self::Forbidden => "forbidden",
            Self::SecondFactorRequired => "second_factor_required",
            Self::SecondFactorEnabled => "second_factor_enabled",
            Self::DomainNotVerified => "domain_not_verified",
            Self::BadSignature => "bad_signature",
            Self::KeyTaken => "key_taken",
            Self::AccountConflict => "account_conflict",
            Self::Conflict => "conflict",
            Self::DomainTaken => "domain_taken",
            Self::RateLimited => "rate_limited",
            Self::NotFound => "not_found",
            Self::Upstream(_) => "upstream",
            Self::Internal(_) => "internal",
        }
    }

    /// What the caller reads. Upstream and database details stay in the log.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::InvalidEmail => "that isn't an email address".to_owned(),
            Self::InvalidToken => "that link or code is unknown, used or expired".to_owned(),
            Self::InvalidInput(field, why) => format!("{field}: {why}"),
            Self::InvalidCode => "that one-time code doesn't match".to_owned(),
            Self::Unauthorized => "sign in first".to_owned(),
            Self::Forbidden => "this token can't do that".to_owned(),
            Self::SecondFactorRequired => "set up a second factor (TOTP) first".to_owned(),
            Self::SecondFactorEnabled => "a second factor is already set up".to_owned(),
            Self::DomainNotVerified => "the domain's TXT record wasn't found".to_owned(),
            Self::BadSignature => "the signature doesn't verify with that key".to_owned(),
            Self::KeyTaken => "that key is linked to another account".to_owned(),
            Self::AccountConflict => {
                "that email belongs to an account linked to another GitHub user".to_owned()
            }
            Self::Conflict => "something else changed it at the same time; try again".to_owned(),
            Self::DomainTaken => "another account verified that domain first".to_owned(),
            Self::RateLimited => "too many requests; wait and try again".to_owned(),
            Self::NotFound => "not found".to_owned(),
            Self::Upstream(_) => {
                "a service the marketplace depends on failed; try again".to_owned()
            }
            Self::Internal(_) => "the marketplace failed; try again".to_owned(),
        }
    }
}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Conflict => Self::Conflict,
            StoreError::Backend(message) => Self::Internal(message),
        }
    }
}

impl From<PortError> for Error {
    fn from(PortError(message): PortError) -> Self {
        Self::Upstream(message)
    }
}

/// The token endpoint's errors (RFC 6749 §5.2, RFC 8628 §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthError {
    InvalidRequest,
    InvalidClient,
    InvalidScope,
    InvalidGrant,
    UnsupportedGrantType,
    AuthorizationPending,
    SlowDown,
    AccessDenied,
    ExpiredToken,
    /// Too many device grants from one IP; not one of OAuth's codes, answered with 429.
    RateLimited,
    ServerError,
}

impl OAuthError {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::InvalidClient => "invalid_client",
            Self::InvalidScope => "invalid_scope",
            Self::InvalidGrant => "invalid_grant",
            Self::UnsupportedGrantType => "unsupported_grant_type",
            Self::AuthorizationPending => "authorization_pending",
            Self::SlowDown => "slow_down",
            Self::AccessDenied => "access_denied",
            Self::ExpiredToken => "expired_token",
            Self::RateLimited => "rate_limited",
            Self::ServerError => "server_error",
        }
    }
}

impl From<StoreError> for OAuthError {
    fn from(_: StoreError) -> Self {
        Self::ServerError
    }
}

/// Who a request is from: the account and the token it came with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub account: Account,
    pub token: Token,
}

impl Principal {
    /// Whether it came with a session (a browser's sign-in), not an API token.
    #[must_use]
    pub fn is_session(&self) -> bool {
        self.token.scopes.iter().any(|s| s == SESSION_SCOPE)
    }
}

/// The account as its owner sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Profile {
    pub id: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub website: Option<String>,
    pub github_login: Option<String>,
    pub domain: Option<String>,
    pub domain_verified: bool,
    pub second_factor: bool,
    /// Linked signing keys, oldest first.
    pub keys: Vec<String>,
}

/// A profile edit: a field left out stays, an empty one is cleared.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub struct ProfileChange {
    pub display_name: Option<String>,
    pub website: Option<String>,
}

/// The TXT record that proves a domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DomainChallenge {
    pub name: String,
    pub value: String,
}

/// A TOTP secret to enter in an authenticator app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TotpSetup {
    /// Base32, as authenticator apps take it.
    pub secret: String,
    pub uri: String,
}

/// A new API token; its value is shown this once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewToken {
    pub id: String,
    pub token: String,
}

/// An API token as listed, without its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TokenInfo {
    pub id: String,
    pub label: String,
    pub scopes: Vec<String>,
    pub created_at: i64,
}

/// RFC 8628 §3.2's device authorization response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: i64,
    pub interval: i64,
}

/// A token the device grant issued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issued {
    pub token: String,
    /// The scopes, space-separated.
    pub scope: String,
}

/// A key-link challenge: sign `{account, nonce}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyChallenge {
    pub account: String,
    pub nonce: String,
}

/// The ports the account logic uses.
pub struct Ports {
    pub store: Arc<dyn Store>,
    pub clock: Arc<dyn Clock>,
    pub random: Arc<dyn Random>,
    pub mailer: Arc<dyn Mailer>,
    pub github: Arc<dyn GitHub>,
    pub dns: Arc<dyn Dns>,
    pub limiter: Arc<dyn Limiter>,
}

/// The account rules.
pub struct Marketplace {
    ports: Ports,
    /// The website's origin, e.g. `https://market.notchonotcho.dev`: links point at its pages.
    site: String,
}

/// The hex SHA-256 of a secret: what is stored instead of it.
#[must_use]
pub fn hash(secret: &str) -> String {
    HEXLOWER.encode(&Sha256::digest(secret.as_bytes()))
}

type Result<T, E = Error> = std::result::Result<T, E>;

impl Marketplace {
    #[must_use]
    pub fn new(ports: Ports, site: impl Into<String>) -> Self {
        Self {
            ports,
            site: site.into(),
        }
    }

    fn now(&self) -> i64 {
        self.ports.clock.now()
    }

    /// The website's origin; published files download from under it too.
    #[must_use]
    pub fn site(&self) -> &str {
        &self.site
    }

    /// `len` random bytes in base64url.
    fn secret(&self, len: usize) -> String {
        BASE64URL_NOPAD.encode(&self.ports.random.bytes(len))
    }

    fn id(&self) -> String {
        HEXLOWER.encode(&self.ports.random.bytes(16))
    }

    /// Stores a single-use secret for `subject`; returns its value.
    async fn put_secret(&self, kind: SecretKind, subject: &str, seconds: i64) -> Result<String> {
        let value = self.secret(32);
        let secret = Secret {
            kind,
            hash: hash(&value),
            subject: subject.to_owned(),
            expires_at: self.now() + seconds,
        };
        self.ports.store.put_secret(&secret).await?;
        Ok(value)
    }

    /// The subject of a single-use secret, used up; an unknown or expired one is `InvalidToken`.
    async fn take_secret(&self, kind: SecretKind, value: &str) -> Result<String> {
        match self.ports.store.take_secret(kind, &hash(value)).await? {
            Some(secret) if secret.expires_at > self.now() => Ok(secret.subject),
            _ => Err(Error::InvalidToken),
        }
    }

    /// Stores a new token for `account`; returns its value.
    async fn issue(
        &self,
        account: &str,
        scopes: Vec<String>,
        label: &str,
        expires_at: Option<i64>,
    ) -> Result<(String, String), StoreError> {
        let value = format!("nmk_{}", self.secret(32));
        let token = Token {
            id: self.id(),
            account_id: account.to_owned(),
            hash: hash(&value),
            scopes,
            label: label.to_owned(),
            created_at: self.now(),
            expires_at,
        };
        self.ports.store.insert_token(&token).await?;
        Ok((token.id, value))
    }

    async fn session(&self, account: &str) -> Result<String> {
        let expires = self.now() + SESSION_SECONDS;
        Ok(self
            .issue(
                account,
                vec![SESSION_SCOPE.to_owned()],
                "session",
                Some(expires),
            )
            .await?
            .1)
    }

    async fn create_account(
        &self,
        email: Option<String>,
        github: Option<(i64, String)>,
    ) -> Result<Account> {
        let (github_id, github_login) = github.unzip();
        let account = Account {
            id: self.id(),
            email,
            github_id,
            github_login,
            created_at: self.now(),
            ..Account::default()
        };
        self.ports.store.insert_account(&account).await?;
        Ok(account)
    }

    /// The account of a session; an API token is `Forbidden`.
    fn session_of(principal: &Principal) -> Result<&Account> {
        if principal.is_session() {
            Ok(&principal.account)
        } else {
            Err(Error::Forbidden)
        }
    }

    /// Mails `to` a notice, when there is an address. A notice is never what a request is for, so
    /// one that can't be sent is logged rather than failing what already happened.
    pub(crate) async fn notify(&self, to: Option<&str>, subject: &str, body: &str) {
        let Some(to) = to else { return };
        if let Err(PortError(why)) = self.ports.mailer.send_notice(to, subject, body).await {
            eprintln!("the notice \"{subject}\" failed: {why}");
        }
    }

    /// The session's account as stored now, to change it.
    async fn current(&self, principal: &Principal) -> Result<Account> {
        let id = &Self::session_of(principal)?.id;
        self.ports
            .store
            .account(id)
            .await?
            .ok_or(Error::Unauthorized)
    }
}
