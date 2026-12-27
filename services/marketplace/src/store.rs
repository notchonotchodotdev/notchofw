//! The `Store` port: what the account logic keeps. [`crate::postgres::PgStore`] is the real one;
//! the tests' in-memory fake passes the same contract (`tests/support/contract.rs`).

use crate::ports::BoxFuture;

/// A marketplace account. An `email` is always one the account proved it reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Account {
    pub id: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub website: Option<String>,
    pub github_id: Option<i64>,
    pub github_login: Option<String>,
    pub domain: Option<String>,
    /// What the domain's TXT record must hold.
    pub domain_token: Option<String>,
    pub domain_verified: bool,
    pub totp_secret: Option<Vec<u8>>,
    pub totp_enabled: bool,
    /// The last TOTP time step used, so a code works once.
    pub totp_last_step: i64,
    pub created_at: i64,
}

/// What a single-use secret is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    /// An emailed sign-in link; the subject is the email.
    SignInLink,
    /// A GitHub OAuth `state`; no subject.
    OAuthState,
    /// A signing-key link challenge; the subject is the account.
    KeyChallenge,
}

impl SecretKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SignInLink => "sign-in-link",
            Self::OAuthState => "oauth-state",
            Self::KeyChallenge => "key-challenge",
        }
    }
}

/// A single-use secret, by the SHA-256 of its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Secret {
    pub kind: SecretKind,
    pub hash: String,
    pub subject: String,
    pub expires_at: i64,
}

/// A session or an API token, by the SHA-256 of its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub id: String,
    pub account_id: String,
    pub hash: String,
    pub scopes: Vec<String>,
    pub label: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

/// An OAuth device authorization grant (RFC 8628).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceGrant {
    pub code_hash: String,
    pub user_code: String,
    pub scopes: Vec<String>,
    pub expires_at: i64,
    /// Seconds the client must wait between polls.
    pub poll_every: i64,
    pub last_poll: i64,
    /// Who approved it.
    pub account_id: Option<String>,
    pub denied: bool,
}

/// A signing key linked to an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedKey {
    /// `ed25519:<base64url>`.
    pub key: String,
    pub account_id: String,
    pub linked_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// A unique value (email, GitHub id, key, user code) is taken.
    Conflict,
    /// The database failed.
    Backend(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

/// The account data.
pub trait Store: Send + Sync {
    fn insert_account<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, StoreResult<()>>;
    fn update_account<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, StoreResult<()>>;
    fn account<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Account>>>;
    fn account_by_email<'a>(
        &'a self,
        email: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<Account>>>;
    fn account_by_github(&self, id: i64) -> BoxFuture<'_, StoreResult<Option<Account>>>;

    fn put_secret<'a>(&'a self, secret: &'a Secret) -> BoxFuture<'a, StoreResult<()>>;
    /// Removes and returns the secret, so only one caller ever gets it.
    fn take_secret<'a>(
        &'a self,
        kind: SecretKind,
        hash: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<Secret>>>;

    fn insert_token<'a>(&'a self, token: &'a Token) -> BoxFuture<'a, StoreResult<()>>;
    fn token<'a>(&'a self, hash: &'a str) -> BoxFuture<'a, StoreResult<Option<Token>>>;
    /// The account's tokens, oldest first.
    fn tokens<'a>(&'a self, account_id: &'a str) -> BoxFuture<'a, StoreResult<Vec<Token>>>;
    /// Whether the account had a token with this id.
    fn delete_token<'a>(
        &'a self,
        account_id: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>>;

    fn insert_device<'a>(&'a self, grant: &'a DeviceGrant) -> BoxFuture<'a, StoreResult<()>>;
    fn device_by_user_code<'a>(
        &'a self,
        user_code: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<DeviceGrant>>>;
    fn device<'a>(&'a self, code_hash: &'a str) -> BoxFuture<'a, StoreResult<Option<DeviceGrant>>>;
    fn update_device<'a>(&'a self, grant: &'a DeviceGrant) -> BoxFuture<'a, StoreResult<()>>;
    /// Whether the grant was there, so only one poll ever redeems it.
    fn delete_device<'a>(&'a self, code_hash: &'a str) -> BoxFuture<'a, StoreResult<bool>>;

    fn insert_key<'a>(&'a self, key: &'a LinkedKey) -> BoxFuture<'a, StoreResult<()>>;
    /// The account's keys, oldest first.
    fn keys<'a>(&'a self, account_id: &'a str) -> BoxFuture<'a, StoreResult<Vec<LinkedKey>>>;
}
