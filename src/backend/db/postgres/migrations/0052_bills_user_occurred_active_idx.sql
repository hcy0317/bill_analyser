-- no-transaction
CREATE INDEX CONCURRENTLY idx_bills_user_occurred_active
    ON bills (user_id, occurred_at DESC, id DESC) WHERE NOT is_deleted;
