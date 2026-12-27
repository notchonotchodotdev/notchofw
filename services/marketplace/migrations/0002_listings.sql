-- Listings, uploaded versions and app builds (ADR 0032 §2, §4, §11). A listing's id is the plugin
-- id it claims; listings are never deleted, so an id stays claimed. Files are kept by the blob
-- store under their SHA-256 (`blob`); times are Unix seconds.

CREATE TABLE listings (
    id          TEXT PRIMARY KEY,
    account_id  TEXT NOT NULL REFERENCES accounts (id),
    kind        TEXT NOT NULL,
    name        TEXT NOT NULL,
    summary     TEXT NOT NULL,
    description TEXT NOT NULL,
    categories  TEXT[] NOT NULL,
    homepage    TEXT,
    source      TEXT,
    support     TEXT,
    icon        TEXT,
    screenshots TEXT[] NOT NULL,
    created_at  BIGINT NOT NULL,
    updated_at  BIGINT NOT NULL
);
CREATE INDEX listings_name ON listings (name COLLATE "C", id);

CREATE TABLE listing_versions (
    listing_id TEXT NOT NULL REFERENCES listings (id),
    version    TEXT NOT NULL,
    state      TEXT NOT NULL,
    sha256     TEXT NOT NULL,
    size       BIGINT NOT NULL,
    blob       TEXT NOT NULL,
    developer  TEXT NOT NULL,
    manifest   TEXT NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts (id),
    created_at BIGINT NOT NULL,
    PRIMARY KEY (listing_id, version)
);

CREATE TABLE app_builds (
    listing_id TEXT NOT NULL,
    version    TEXT NOT NULL,
    os         TEXT NOT NULL,
    file       TEXT NOT NULL,
    state      TEXT NOT NULL,
    sha256     TEXT NOT NULL,
    size       BIGINT NOT NULL,
    blob       TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (listing_id, version, os),
    FOREIGN KEY (listing_id, version) REFERENCES listing_versions (listing_id, version)
);

-- Who verified a domain, for plugin-id claims.
CREATE INDEX accounts_verified_domain ON accounts (domain) WHERE domain_verified;
