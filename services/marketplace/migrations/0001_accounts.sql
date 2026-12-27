-- Accounts, sign-in and developer profiles (ADR 0032 §2). Times are Unix seconds; every secret a
-- client holds (sign-in links, sessions, API tokens, device codes) is stored as its SHA-256 only.

CREATE TABLE accounts (
    id              TEXT PRIMARY KEY,
    email           TEXT UNIQUE,
    display_name    TEXT,
    website         TEXT,
    github_id       BIGINT UNIQUE,
    github_login    TEXT,
    domain          TEXT,
    domain_token    TEXT,
    domain_verified BOOLEAN NOT NULL DEFAULT FALSE,
    totp_secret     BYTEA,
    totp_enabled    BOOLEAN NOT NULL DEFAULT FALSE,
    totp_last_step  BIGINT NOT NULL DEFAULT 0,
    created_at      BIGINT NOT NULL
);

-- Single-use secrets: sign-in links, OAuth states and key-link challenges.
CREATE TABLE secrets (
    kind       TEXT NOT NULL,
    hash       TEXT NOT NULL,
    subject    TEXT NOT NULL,
    expires_at BIGINT NOT NULL,
    PRIMARY KEY (kind, hash)
);

-- Sessions and API tokens.
CREATE TABLE tokens (
    id         TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    hash       TEXT NOT NULL UNIQUE,
    scopes     TEXT[] NOT NULL,
    label      TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    expires_at BIGINT
);
CREATE INDEX tokens_account ON tokens (account_id);

-- OAuth device authorization grants (RFC 8628).
CREATE TABLE device_grants (
    code_hash  TEXT PRIMARY KEY,
    user_code  TEXT NOT NULL UNIQUE,
    scopes     TEXT[] NOT NULL,
    expires_at BIGINT NOT NULL,
    poll_every BIGINT NOT NULL,
    last_poll  BIGINT NOT NULL,
    account_id TEXT REFERENCES accounts (id) ON DELETE CASCADE,
    denied     BOOLEAN NOT NULL DEFAULT FALSE
);

-- Signing keys linked to an account. A key links to one account, and stays linked so it can't be reused.
CREATE TABLE linked_keys (
    key        TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts (id),
    linked_at  BIGINT NOT NULL
);
CREATE INDEX linked_keys_account ON linked_keys (account_id);
