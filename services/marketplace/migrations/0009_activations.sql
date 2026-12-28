-- When each device last refreshed its token (NOT-535; ADR 0033 §8); none before its first refresh.
ALTER TABLE activations ADD COLUMN refreshed_at BIGINT;
