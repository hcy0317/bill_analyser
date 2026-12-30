-- no-transaction
CREATE INDEX CONCURRENTLY idx_bill_tags_user_tag_bill
    ON bill_tags (user_id, tag_id, bill_id);
