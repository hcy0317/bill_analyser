#[test]
fn preview_bulk_insert_value_preserves_amount_and_category_identity() {
    let draft = ImportPreviewDraft {
        preview_date: "2026-01-01 09:00:00".to_string(),
        preview_type: "收入".to_string(),
        preview_amount_cents: 1234,
        category_id: Some(42),
        preview_main_category: "理财".to_string(),
        preview_sub_category: "理财收益".to_string(),
        preview_counterparty: "基金平台".to_string(),
        preview_payment_method: "招商卡".to_string(),
        preview_description: "收益".to_string(),
        preview_selected: true,
        dedup_source_ids: vec![7, 8],
        ..ImportPreviewDraft::default()
    };

    let value = preview_row_batch_value_from_draft(&draft).expect("preview batch value");
    let payload: Value = serde_json::from_str(&value.preview_payload).expect("valid payload");

    assert_eq!(value.amount_cents, 1234);
    assert_eq!(value.direction, "income");
    assert_eq!(value.category_id, Some(42));
    assert_eq!(value.merged_source_ids, vec![7, 8]);
    assert_eq!(payload["category_id"], json!(42));
    assert_eq!(payload["categoryId"], json!(42));
}

#[test]
fn preview_bulk_insert_binds_provenance_without_expanding_payload_or_bind_budget() {
    let draft = ImportPreviewDraft {
        preview_date: "2026-01-01 09:00:00".to_string(),
        dedup_source_ids: vec![7, 8],
        ..ImportPreviewDraft::default()
    };
    let unlinked = preview_row_batch_value_from_draft(&draft).expect("unlinked preview batch value");
    assert_eq!(unlinked.base_standard_row_id, None);

    let mut linked = preview_row_batch_value_from_draft(&draft).expect("linked preview batch value");
    linked.base_standard_row_id = Some(42);
    let payload: Value = serde_json::from_str(&linked.preview_payload).expect("valid payload");
    assert!(payload.get("base_standard_row_id").is_none());

    let rows = [unlinked, linked];
    let mut query = build_preview_rows_insert_query(1, 2, &rows, false);
    let query = query.build();
    let sql = query.sql();
    assert!(sql.contains("session_id, user_id, base_standard_row_id, page_sort_key"));
    assert!(sql.contains("$4, 'insert'"));
    assert!(sql.contains("$48, now(), now()"));
    assert!(!sql.contains("$49"));
}

fn test_preview_base_row(standard_row_id: i64) -> ImportPreviewBaseRow {
    ImportPreviewBaseRow {
        standard_row_id,
        source_id: 42,
        source_version: 2,
        require_current: false,
    }
}

#[test]
fn preview_base_row_link_validation_requires_one_slot_per_draft() {
    assert!(matches!(
        collect_preview_base_row_ids(2, &[Some(test_preview_base_row(7))]),
        Err(DbError::InvalidOperation(_))
    ));
    assert!(matches!(
        collect_preview_base_row_ids(0, &[None]),
        Err(DbError::InvalidOperation(_))
    ));
}

#[test]
fn preview_base_row_link_validation_rejects_duplicate_ids_but_allows_missing_links() {
    let row = test_preview_base_row(7);
    let stale_version = ImportPreviewBaseRow {
        source_version: 1,
        ..row
    };
    assert!(matches!(
        collect_preview_base_row_ids(3, &[Some(row), None, Some(stale_version)]),
        Err(DbError::InvalidOperation(_))
    ));
    assert!(collect_preview_base_row_ids(2, &[None, None])
        .expect("missing links allowed")
        .is_empty());
    assert_eq!(
        collect_preview_base_row_ids(3, &[Some(row), None, Some(test_preview_base_row(8))])
            .expect("unique linked rows"),
        vec![7, 8]
    );
}

#[test]
fn preview_base_row_links_keep_draft_order_and_drop_only_stale_links() {
    let base_rows = [
        Some(test_preview_base_row(11)),
        Some(test_preview_base_row(8)),
        None,
        Some(test_preview_base_row(9)),
        Some(test_preview_base_row(7)),
    ];
    let scoped_rows = BTreeMap::from([(7, (42, 2)), (8, (41, 2)), (9, (42, 3)), (11, (42, 2))]);

    assert_eq!(
        resolve_preview_base_row_ids(&base_rows, &scoped_rows).expect("all referenced rows in scope"),
        vec![Some(11), None, None, None, Some(7)]
    );
}

#[test]
fn preview_account_default_requires_current_source_generation() {
    let required = ImportPreviewBaseRow {
        require_current: true,
        ..test_preview_base_row(7)
    };
    let base_rows = [Some(test_preview_base_row(8)), Some(required)];
    assert_eq!(
        resolve_preview_base_row_ids(&base_rows, &BTreeMap::from([(7, (42, 2)), (8, (42, 2))]))
            .expect("configured parser still has the same source witness"),
        vec![Some(8), Some(7)],
    );
    assert!(matches!(
        resolve_preview_base_row_ids(&base_rows, &BTreeMap::from([(7, (42, 3)), (8, (42, 2))])),
        Err(DbError::PreviewSourceConflict)
    ));
}

#[test]
fn preview_base_row_link_resolution_rejects_a_row_missing_from_scope() {
    let base_rows = [Some(test_preview_base_row(7)), Some(test_preview_base_row(8))];
    let scoped_rows = BTreeMap::from([(7, (42, 3))]);

    assert!(matches!(
        resolve_preview_base_row_ids(&base_rows, &scoped_rows),
        Err(DbError::InvalidOperation(_))
    ));
}
