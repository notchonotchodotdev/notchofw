-- Countersigning, publishing and what hosts check (NOT-480; ADR 0032 §3, §5, §9). A published
-- version's or build's `sha256`, `size` and `blob` become the public file's
-- (`p/<id>/<version>/<sha256>.notchoplugin`, `a/<id>/<version>/<os>/<file>`); the log keeps the
-- uploaded hash.

-- Marketplace-signed blocks of some versions of a listing, served in the revocation list.
-- Append-only: who blocked what stays on record.
CREATE TABLE version_blocks (
    id         BIGSERIAL PRIMARY KEY,
    listing_id TEXT NOT NULL REFERENCES listings (id),
    versions   TEXT NOT NULL,
    reason     TEXT NOT NULL,
    signature  TEXT NOT NULL,
    actor      TEXT NOT NULL,
    blocked_at BIGINT NOT NULL
);
CREATE TRIGGER version_blocks_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON version_blocks
    FOR EACH STATEMENT EXECUTE FUNCTION review_log_append_only();

-- Each listing's developer-signed update feed, served as uploaded.
CREATE TABLE listing_feeds (
    listing_id TEXT PRIMARY KEY REFERENCES listings (id),
    feed       TEXT NOT NULL,
    updated_at BIGINT NOT NULL
);
