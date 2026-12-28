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
    /// Reviews uploads (NOT-479). Only an admin grants it, in the database; no API sets it.
    pub reviewer: bool,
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

/// The account data. Each change writes only its own columns, and those that depend on what the
/// request read say so in a condition (returning whether it held), so two simultaneous requests
/// never undo each other's changes.
pub trait Store: Send + Sync {
    /// A verified domain is unique too.
    fn insert_account<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, StoreResult<()>>;
    fn account<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Account>>>;
    fn account_by_email<'a>(
        &'a self,
        email: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<Account>>>;
    fn account_by_github(&self, id: i64) -> BoxFuture<'_, StoreResult<Option<Account>>>;
    /// Sets the display name and website; a field that is `None` stays as it is.
    fn set_profile<'a>(
        &'a self,
        id: &'a str,
        display_name: Option<Option<&'a str>>,
        website: Option<Option<&'a str>>,
    ) -> BoxFuture<'a, StoreResult<()>>;
    /// Sets the domain, unverified, with the value its TXT record must hold.
    fn set_domain<'a>(
        &'a self,
        id: &'a str,
        domain: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, StoreResult<()>>;
    /// Marks the domain verified if the account still has `domain` with `token`. `Conflict` when
    /// another account verified the domain first.
    fn verify_domain<'a>(
        &'a self,
        id: &'a str,
        domain: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// Links GitHub user `github_id`, with its login, unless the account has another one.
    /// `Conflict` when another account has that GitHub user.
    fn set_github<'a>(
        &'a self,
        id: &'a str,
        github_id: i64,
        login: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// Starts TOTP setup with `secret` (no step used yet), unless TOTP is on.
    fn set_totp_secret<'a>(
        &'a self,
        id: &'a str,
        secret: &'a [u8],
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// Records `step` as the last TOTP step used (and turns TOTP on if `enable`) if the secret is
    /// still `secret` and no step as late was used: of two requests with one code, one wins.
    fn use_totp_step<'a>(
        &'a self,
        id: &'a str,
        secret: &'a [u8],
        step: i64,
        enable: bool,
    ) -> BoxFuture<'a, StoreResult<bool>>;

    /// Replaces the account's TOTP recovery codes with `hashes` (their SHA-256).
    fn set_recovery_codes<'a>(
        &'a self,
        id: &'a str,
        hashes: &'a [String],
    ) -> BoxFuture<'a, StoreResult<()>>;
    /// Uses up recovery code `hash` to turn TOTP off: deletes it, the account's other codes and
    /// its tokens but `keep` (the session resetting it), and clears the TOTP secret. Whether the
    /// account had the code: of two requests with one code, one wins.
    fn reset_totp<'a>(
        &'a self,
        id: &'a str,
        hash: &'a str,
        keep: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>>;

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
    /// Records a poll: its time and the interval from now on.
    fn record_poll<'a>(
        &'a self,
        code_hash: &'a str,
        last_poll: i64,
        poll_every: i64,
    ) -> BoxFuture<'a, StoreResult<()>>;
    /// Approves the grant for `account_id`, or denies it (`None`), unless it was decided first.
    fn decide_device<'a>(
        &'a self,
        code_hash: &'a str,
        account_id: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// Whether the grant was there, so only one poll ever redeems it.
    fn delete_device<'a>(&'a self, code_hash: &'a str) -> BoxFuture<'a, StoreResult<bool>>;

    fn insert_key<'a>(&'a self, key: &'a LinkedKey) -> BoxFuture<'a, StoreResult<()>>;
    /// The account's keys, oldest first.
    fn keys<'a>(&'a self, account_id: &'a str) -> BoxFuture<'a, StoreResult<Vec<LinkedKey>>>;

    /// Deletes the secrets, device grants and tokens expired at `now`; how many.
    fn delete_expired(&self, now: i64) -> BoxFuture<'_, StoreResult<u64>>;
}
