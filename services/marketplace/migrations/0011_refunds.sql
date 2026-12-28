-- Refunds and chargebacks (NOT-490; ADR 0033 §5): a revoked license keeps its revocation's
-- signature by the license key for the revocation list, and a chargeback's order is disputed
-- until the dispute closes, which holds its account's checkouts.
ALTER TABLE licenses ADD COLUMN revoke_signature TEXT;
CREATE INDEX licenses_revoked ON licenses (revoked_at, id) WHERE revoked_at IS NOT NULL;
ALTER TABLE orders ADD COLUMN disputed BOOLEAN NOT NULL DEFAULT FALSE;
CREATE INDEX orders_disputed ON orders (account_id) WHERE disputed;
