CREATE TABLE runtime_cluster_control (
    singleton SMALLINT PRIMARY KEY CHECK (singleton=1),
    ledger_id UUID NOT NULL DEFAULT gen_random_uuid(),
    managed BOOLEAN NOT NULL DEFAULT false,
    active_node_id TEXT,
    epoch BIGINT NOT NULL DEFAULT 1 CHECK (epoch>0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO runtime_cluster_control(singleton) VALUES(1);
CREATE TABLE http_write_operations (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    operation_key TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    method TEXT NOT NULL,
    path TEXT NOT NULL,
    status_code INTEGER,
    response JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    completed_at TIMESTAMPTZ,
    reviewed_at TIMESTAMPTZ,
    PRIMARY KEY (user_id,operation_key)
);
CREATE INDEX idx_http_write_operations_user_created ON http_write_operations(user_id,created_at);
