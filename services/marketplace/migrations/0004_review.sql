-- Automated review and the review queue (NOT-479; ADR 0032 §4). A version or build moves
-- `pending` → `in_review` (or `rejected` by the automated checks) → `approved` or `rejected` by a
-- reviewer; `report` is the checks' JSON report and `reason` the reviewer's (or the checks') words
-- the developer sees.

-- Reviewers: granted by an admin in the database only (`UPDATE accounts SET reviewer = TRUE …`).
ALTER TABLE accounts ADD COLUMN reviewer BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE listing_versions ADD COLUMN report TEXT, ADD COLUMN reason TEXT;
ALTER TABLE app_builds ADD COLUMN report TEXT, ADD COLUMN reason TEXT;
-- The checks' and the reviewers' queues.
CREATE INDEX listing_versions_state ON listing_versions (state, created_at);
CREATE INDEX app_builds_state ON app_builds (state, created_at);

-- Each move, append-only: `os` is a build's, null for the package; `actor` an account id, or
-- `checks`.
CREATE TABLE review_log (
    id         BIGSERIAL PRIMARY KEY,
    listing_id TEXT NOT NULL,
    version    TEXT NOT NULL,
    os         TEXT,
    from_state TEXT NOT NULL,
    to_state   TEXT NOT NULL,
    actor      TEXT NOT NULL,
    reason     TEXT,
    moved_at   BIGINT NOT NULL,
    FOREIGN KEY (listing_id, version) REFERENCES listing_versions (listing_id, version)
);
CREATE INDEX review_log_version ON review_log (listing_id, version, id);

CREATE FUNCTION review_log_append_only() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'review_log is append-only';
END
$$;
CREATE TRIGGER review_log_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON review_log
    FOR EACH STATEMENT EXECUTE FUNCTION review_log_append_only();
