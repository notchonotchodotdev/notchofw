-- Subscriptions after refunds and disputes, and double checkouts (NOT-544; ADR 0033 §5). A closed
-- dispute stays closed, so a later chargeback event can't hold the account again. A won dispute
-- gives its order a new license beside the revoked one (hosts keep a revoked id for good), so an
-- order has one live license rather than one in all. A checkout finds its account's unpaid orders
-- of the listing, to check one out again.
ALTER TABLE orders ADD COLUMN dispute_closed BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE licenses DROP CONSTRAINT licenses_order_id_key;
CREATE UNIQUE INDEX licenses_one_live_order ON licenses (order_id) WHERE revoked_at IS NULL;
CREATE INDEX licenses_order ON licenses (order_id);
CREATE INDEX orders_account_listing ON orders (account_id, listing_id, created_at);
