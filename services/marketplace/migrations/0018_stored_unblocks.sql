-- Unblocks signed once and overdue-block reminders (NOT-542; ADR 0032 §9). A lift keeps the
-- signature of its unblock, signed as it is taken, so building the revocation list signs nothing.
-- A block's reviewers are reminded once that it is overdue: the row says they were.
ALTER TABLE block_events ADD COLUMN unblock TEXT;

CREATE TABLE block_reminders (block_id BIGINT PRIMARY KEY REFERENCES version_blocks (id));
