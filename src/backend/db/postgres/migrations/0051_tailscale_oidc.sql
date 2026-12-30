CREATE TABLE IF NOT EXISTS oidc_auth_transactions (
    id TEXT PRIMARY KEY,
    purpose TEXT NOT NULL CHECK (purpose IN ('login', 'bind', 'ticket')),
    user_id BIGINT REFERENCES users(id) ON DELETE CASCADE,
    session_hash TEXT NOT NULL DEFAULT '',
    source_hash TEXT NOT NULL DEFAULT '',
    state JSONB NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL DEFAULT now() + interval '5 minutes'
);

CREATE INDEX IF NOT EXISTS idx_oidc_transactions_expiry ON oidc_auth_transactions(expires_at);
CREATE INDEX IF NOT EXISTS idx_oidc_transactions_source ON oidc_auth_transactions(source_hash);
CREATE INDEX IF NOT EXISTS idx_oidc_transactions_user ON oidc_auth_transactions(user_id);
CREATE UNIQUE INDEX IF NOT EXISTS uq_tailscale_oidc_identity ON user_external_auths(external_user_id)
    WHERE external_auth_type = 'tailscale_oidc';
