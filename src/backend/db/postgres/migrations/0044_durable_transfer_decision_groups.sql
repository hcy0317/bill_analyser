ALTER TABLE import_decision_groups ALTER COLUMN session_id DROP NOT NULL;
ALTER TABLE import_decision_groups DROP CONSTRAINT chk_import_decision_groups_group_type;
ALTER TABLE import_decision_groups
    ADD CONSTRAINT chk_import_decision_groups_group_type CHECK (group_type IN (
        'duplicate', 'historical_duplicate', 'same_batch_transfer', 'historical_transfer', 'ledger_transfer'
    )),
    ADD CONSTRAINT chk_import_decision_groups_scope CHECK (
        (group_type = 'ledger_transfer' AND session_id IS NULL AND base_preview_row_id IS NULL)
        OR (group_type <> 'ledger_transfer' AND session_id IS NOT NULL)
    ),
    ADD CONSTRAINT uq_import_decision_groups_id_user UNIQUE (id, user_id);

CREATE UNIQUE INDEX uq_ledger_transfer_group_key ON import_decision_groups (user_id, group_key)
    WHERE group_type = 'ledger_transfer';

ALTER TABLE matching_pairs ADD COLUMN decision_group_id BIGINT;
ALTER TABLE matching_pairs ADD CONSTRAINT fk_matching_pairs_group_user
    FOREIGN KEY (decision_group_id, user_id) REFERENCES import_decision_groups (id, user_id);
CREATE INDEX idx_matching_pairs_decision_group ON matching_pairs (decision_group_id)
    WHERE decision_group_id IS NOT NULL;

COMMENT ON COLUMN matching_pairs.decision_group_id IS 'Durable decision relation; compatibility pair and group share one transaction, never another ledger';
