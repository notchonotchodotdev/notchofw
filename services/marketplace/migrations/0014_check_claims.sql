-- Check claims (NOT-532): with several instances of the service, the one that claims a pending
-- file scans it; another may once the claim ends (`check_claim`, Unix seconds).
ALTER TABLE listing_versions ADD COLUMN check_claim BIGINT NOT NULL DEFAULT 0;
ALTER TABLE app_builds ADD COLUMN check_claim BIGINT NOT NULL DEFAULT 0;
