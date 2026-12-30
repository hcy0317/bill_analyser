ALTER TABLE oidc_auth_transactions
    DROP CONSTRAINT IF EXISTS oidc_auth_transactions_purpose_check;

ALTER TABLE oidc_auth_transactions
    ADD CONSTRAINT oidc_auth_transactions_purpose_check
    CHECK (purpose IN ('login', 'bind', 'ticket', 'link'));
