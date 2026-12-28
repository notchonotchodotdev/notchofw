-- Ratings, reviews, reports and takedowns (NOT-484; ADR 0032 §9, §10). Times are Unix seconds.

-- One rating per account per listing, with an optional review and the developer's one reply. A
-- hidden review leaves the listing's page and its rating; it is deleted a year after it was
-- hidden.
CREATE TABLE ratings (
    id         TEXT PRIMARY KEY,
    listing_id TEXT NOT NULL REFERENCES listings (id),
    account_id TEXT NOT NULL REFERENCES accounts (id),
    stars      INTEGER NOT NULL CHECK (stars BETWEEN 1 AND 5),
    text       TEXT NOT NULL,
    reply      TEXT,
    replied_at BIGINT,
    hidden_at  BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    UNIQUE (listing_id, account_id)
);
CREATE INDEX ratings_page ON ratings (listing_id, created_at DESC, id) WHERE hidden_at IS NULL;

-- Reports of a listing, a version or a review: `open` in the moderation queue, then `resolved` or
-- `dismissed`; deleted a year after the decision.
CREATE TABLE reports (
    id         TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts (id),
    listing_id TEXT NOT NULL REFERENCES listings (id),
    version    TEXT,
    review_id  TEXT,
    category   TEXT NOT NULL,
    text       TEXT NOT NULL,
    state      TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    decided_at BIGINT
);
CREATE INDEX reports_open ON reports (created_at, id) WHERE state = 'open';

-- Each moderator action, append-only: takedowns (`delist`, `hide`, `block`) and report decisions
-- (`resolve`, `dismiss`), with the reason the developer sees. A listing is delisted, and a
-- version blocked, once.
CREATE TABLE moderation_log (
    id         BIGSERIAL PRIMARY KEY,
    action     TEXT NOT NULL,
    listing_id TEXT NOT NULL REFERENCES listings (id),
    version    TEXT,
    review_id  TEXT,
    report_id  TEXT,
    actor      TEXT NOT NULL,
    reason     TEXT NOT NULL,
    at         BIGINT NOT NULL
);
CREATE INDEX moderation_log_listing ON moderation_log (listing_id, id);
CREATE UNIQUE INDEX moderation_log_once ON moderation_log (action, listing_id, COALESCE(version, ''))
    WHERE action IN ('delist', 'block');

CREATE FUNCTION moderation_log_append_only() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'moderation_log is append-only';
END
$$;
CREATE TRIGGER moderation_log_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON moderation_log
    FOR EACH STATEMENT EXECUTE FUNCTION moderation_log_append_only();
