CREATE TABLE auth_challenges (
    id TEXT PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    purpose TEXT NOT NULL CHECK (purpose IN ('register','authenticate')),
    session_hash TEXT NOT NULL,
    source_hash TEXT NOT NULL,
    state JSONB NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL DEFAULT now() + interval '5 minutes'
);
CREATE INDEX idx_auth_challenges_expiry ON auth_challenges(expires_at);
CREATE INDEX idx_auth_challenges_user ON auth_challenges(user_id);
CREATE INDEX idx_auth_challenges_source ON auth_challenges(source_hash);
CREATE TABLE user_passkeys (
    credential_id TEXT PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    credential JSONB NOT NULL,
    version BIGINT NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at TIMESTAMPTZ
);
CREATE INDEX idx_user_passkeys_user ON user_passkeys(user_id);
CREATE UNIQUE INDEX uq_tailscale_identity ON user_external_auths(external_user_id)
    WHERE external_auth_type = 'tailscale';
