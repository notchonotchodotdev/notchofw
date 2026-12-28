-- The ledger (NOT-489; ADR 0033 §6): each payment, renewal, refund and chargeback the vendor
-- reported, in US cents net of tax and its fee, with the marketplace's fee. Append-only, so no
-- balance exists without its rows. Its id makes the vendor's retries book once.
CREATE TABLE ledger (
    id         TEXT PRIMARY KEY,
    listing_id TEXT NOT NULL REFERENCES listings (id),
    order_id   TEXT NOT NULL REFERENCES orders (id),
    kind       TEXT NOT NULL,
    net        BIGINT NOT NULL,
    fee        BIGINT NOT NULL,
    at         BIGINT NOT NULL
);
CREATE INDEX ledger_listing ON ledger (listing_id, at, id);

CREATE FUNCTION ledger_append_only() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'the ledger is append-only';
END;
$$;
CREATE TRIGGER ledger_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON ledger
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_append_only();

-- A listing's licenses, for its developer's trials and subscriptions.
CREATE INDEX licenses_listing ON licenses (listing_id, created_at, id);
