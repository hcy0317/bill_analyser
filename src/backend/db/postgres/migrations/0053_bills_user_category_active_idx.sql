-- no-transaction
CREATE INDEX CONCURRENTLY idx_bills_user_category_active
    ON bills (user_id, category_id) WHERE NOT is_deleted;
