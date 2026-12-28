-- Prices, orders, licenses and their activations (NOT-487; ADR 0033 §2, §3). Times are Unix
-- seconds, prices US cents.

-- A listing's price; a listing without one is free. The cutover is when it went from free to paid
-- and its latest published version then, which hosts grandfather installs up to.
CREATE TABLE listing_prices (
    listing_id      TEXT PRIMARY KEY REFERENCES listings (id),
    model           TEXT NOT NULL,
    cents           BIGINT NOT NULL,
    versions        TEXT,
    period          TEXT,
    trial_days      INTEGER,
    cutover_at      BIGINT,
    cutover_version TEXT,
    updated_at      BIGINT NOT NULL
);

-- A checkout, with the price when it began. Its id is the reference the vendor sends back.
CREATE TABLE orders (
    id         TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts (id),
    listing_id TEXT NOT NULL REFERENCES listings (id),
    model      TEXT NOT NULL,
    cents      BIGINT NOT NULL,
    versions   TEXT,
    period     TEXT,
    created_at BIGINT NOT NULL
);

-- What an account holds: one license per order paid, and one trial per account and listing.
CREATE TABLE licenses (
    id            TEXT PRIMARY KEY,
    account_id    TEXT NOT NULL REFERENCES accounts (id),
    listing_id    TEXT NOT NULL REFERENCES listings (id),
    order_id      TEXT UNIQUE REFERENCES orders (id),
    kind          TEXT NOT NULL,
    versions      TEXT,
    period_end    BIGINT,
    revoked_at    BIGINT,
    revoke_reason TEXT,
    created_at    BIGINT NOT NULL
);
CREATE INDEX licenses_account ON licenses (account_id, created_at, id);
CREATE UNIQUE INDEX licenses_one_trial ON licenses (account_id, listing_id) WHERE kind = 'trial';

-- The device keys a license is activated on.
CREATE TABLE activations (
    license_id   TEXT NOT NULL REFERENCES licenses (id),
    device       TEXT NOT NULL,
    activated_at BIGINT NOT NULL,
    PRIMARY KEY (license_id, device)
);

-- The vendor's webhook events handled, by its event id, so a replay is a no-op.
CREATE TABLE vendor_events (
    id   TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    at   BIGINT NOT NULL
);

-- Refresh nonces, kept until their request's time is refused anyway.
CREATE TABLE refresh_nonces (
    device TEXT NOT NULL,
    nonce  TEXT NOT NULL,
    at     BIGINT NOT NULL,
    PRIMARY KEY (device, nonce)
);
CREATE INDEX refresh_nonces_at ON refresh_nonces (at);
