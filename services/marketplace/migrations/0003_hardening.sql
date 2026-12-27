-- Security hardening (NOT-529). A domain is verified by one account only: the first to verify it.
-- It replaces 0002's plain index of the same name.
DROP INDEX accounts_verified_domain;
CREATE UNIQUE INDEX accounts_verified_domain ON accounts (domain) WHERE domain_verified;
