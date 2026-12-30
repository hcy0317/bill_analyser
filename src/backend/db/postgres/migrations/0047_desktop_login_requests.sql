CREATE TABLE desktop_login_requests (
    id TEXT PRIMARY KEY,
    challenge TEXT NOT NULL,
    user_code TEXT NOT NULL,
    client_name TEXT NOT NULL,
    source_hash TEXT NOT NULL,
    approved_session_id BIGINT REFERENCES token_sessions(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL DEFAULT now() + interval '5 minutes'
);
CREATE INDEX idx_desktop_login_source ON desktop_login_requests(source_hash);
CREATE INDEX idx_desktop_login_expiry ON desktop_login_requests(expires_at);
CREATE INDEX idx_desktop_login_session ON desktop_login_requests(approved_session_id);
