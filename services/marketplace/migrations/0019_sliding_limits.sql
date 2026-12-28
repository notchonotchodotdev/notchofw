-- Rate limits count in a sliding window, not fixed ones whose end let twice the limit through
-- (NOT-543): each key keeps the times of the events it counted, and `ends` is when the last of
-- them leaves its window. The counts kept so far start over.
ALTER TABLE rate_limits DROP COLUMN count;
ALTER TABLE rate_limits ADD COLUMN hits BIGINT[] NOT NULL DEFAULT '{}';
