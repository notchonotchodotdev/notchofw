-- Rate-limit windows (NOT-536), shared by every instance and kept across restarts: each key's
-- count in its current fixed window, which ends at `ends` (seconds since 1970, UTC).
CREATE TABLE rate_limits (
    key   TEXT PRIMARY KEY,
    count BIGINT NOT NULL,
    ends  BIGINT NOT NULL
);

CREATE INDEX rate_limits_ends ON rate_limits (ends);
