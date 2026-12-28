-- What follows a block, pulled versions and the distribution generation (NOT-534; ADR 0032 §5,
-- §9). A block's history is append-only, each action at most once per block: `confirm` (a second
-- reviewer), `appeal` (the developer), `uphold` (a reviewer answering it) and `lift` (it leaves the
-- revocation list and the catalog). A pulled version's state is `pulled`.
CREATE TABLE block_events (
    id       BIGSERIAL PRIMARY KEY,
    block_id BIGINT NOT NULL REFERENCES version_blocks (id),
    action   TEXT NOT NULL,
    actor    TEXT NOT NULL,
    reason   TEXT NOT NULL,
    at       BIGINT NOT NULL,
    UNIQUE (block_id, action)
);
CREATE TRIGGER block_events_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON block_events
    FOR EACH STATEMENT EXECUTE FUNCTION review_log_append_only();

-- One number every instance reads: it moves, in the same transaction, with each change the
-- catalog or the revocation list is built from, so an instance builds them again only then.
CREATE TABLE distribution (generation BIGINT NOT NULL);
INSERT INTO distribution (generation) VALUES (0);

CREATE FUNCTION distribution_changed() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    UPDATE distribution SET generation = generation + 1;
    RETURN NULL;
END
$$;
CREATE TRIGGER listings_changed AFTER INSERT OR UPDATE ON listings
    FOR EACH STATEMENT EXECUTE FUNCTION distribution_changed();
CREATE TRIGGER listing_versions_changed AFTER INSERT OR UPDATE OF state, sha256, blob
    ON listing_versions FOR EACH STATEMENT EXECUTE FUNCTION distribution_changed();
CREATE TRIGGER version_blocks_changed AFTER INSERT ON version_blocks
    FOR EACH STATEMENT EXECUTE FUNCTION distribution_changed();
CREATE TRIGGER block_events_changed AFTER INSERT ON block_events
    FOR EACH STATEMENT EXECUTE FUNCTION distribution_changed();
CREATE TRIGGER moderation_log_changed AFTER INSERT ON moderation_log
    FOR EACH STATEMENT EXECUTE FUNCTION distribution_changed();
CREATE TRIGGER licenses_changed AFTER UPDATE OF revoked_at ON licenses
    FOR EACH STATEMENT EXECUTE FUNCTION distribution_changed();
