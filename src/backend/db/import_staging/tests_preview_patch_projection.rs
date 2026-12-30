#[test]
fn transfer_review_explanation_expires_only_when_matching_inputs_change() {
    let mut row = preview_row(1);
    row.preview_matching_feedback = json!({"transfer_review":{"reason":"ambiguous","read_only":true}});
    let maps = ImportIdentityMaps {
        active_accounts: BTreeSet::from([11, 12]),
        ..Default::default()
    };
    for (field, value, clears) in [
        (ImportPreviewPatchField::Amount, ImportPreviewPatchValue::Integer(row.preview_amount_cents), false),
        (ImportPreviewPatchField::Selected, ImportPreviewPatchValue::Bool(false), false),
        (ImportPreviewPatchField::Description, ImportPreviewPatchValue::Text("edited note".into()), false),
        (ImportPreviewPatchField::Amount, ImportPreviewPatchValue::Integer(12345), true),
        (ImportPreviewPatchField::Date, ImportPreviewPatchValue::Text("2026-10-04 14:00:00".into()), true),
        (ImportPreviewPatchField::Type, ImportPreviewPatchValue::Text("收入".into()), true),
        (ImportPreviewPatchField::SourceAccountId, ImportPreviewPatchValue::Integer(12), true),
    ] {
        let patch = ImportPreviewPatch::new(row.id).with_changes([(field, value)]);
        let payload = json!({"preview_matching_feedback":row.preview_matching_feedback.clone()});
        let result = project_preview_patch(row.clone(), payload, &patch, &maps).unwrap();
        assert_eq!(result.payload.pointer("/preview_matching_feedback/transfer_review").is_none(), clears, "{field:?}");
    }
}

#[test]
fn preview_patch_projection_expires_parser_default_only_when_source_no_longer_matches() {
    let mut row = preview_row(1);
    row.category_id = Some(42);
    let marker = json!({"parser_id": "abc", "account_id": 11, "review_status": "auto_applied"});
    let parser = json!({"parser_id": "abc"});
    let transfer = json!({
        "review_status": "accepted",
        "owned_fields": {"source_account_id": false}
    });
    let learning = json!({"review_status": "pending", "recommendation_key": "fixture"});
    row.preview_matching_feedback = json!({
        "parser_default_account": marker.clone(),
        "parser": parser.clone(),
        "transfer": transfer.clone(),
        "learning": learning.clone(),
    });
    let payload = json!({
        "preview_source_account_id": row.preview_source_account_id,
        "preview_matching_feedback": row.preview_matching_feedback.clone()
    });
    let maps = ImportIdentityMaps {
        active_accounts: BTreeSet::from([11, 12]),
        active_categories: BTreeMap::from([(42, None)]),
        ..Default::default()
    };
    let source_patch = |value| {
        ImportPreviewPatch::new(row.id).with_change(ImportPreviewPatchField::SourceAccountId, value)
    };
    for (patch, expected_source, expected_marker) in [
        (source_patch(ImportPreviewPatchValue::Null), None, None),
        (
            source_patch(ImportPreviewPatchValue::Integer(12))
                .with_expected_row_version(row.version)
                .with_expected_source(ImportPreviewExpectedSource {
                    source_id: 1,
                    source_version: 1,
                }),
            Some(12),
            None,
        ),
        (
            source_patch(ImportPreviewPatchValue::Integer(11)),
            Some(11),
            Some(&marker),
        ),
    ] {
        let projection = project_preview_patch(row.clone(), payload.clone(), &patch, &maps)
            .expect("parser default account patch projection");
        assert_eq!(projection.preview.preview_source_account_id, expected_source);
        let feedback = &projection.preview.preview_matching_feedback;
        assert_eq!(feedback.get("parser_default_account"), expected_marker);
        assert_eq!(feedback.get("parser"), Some(&parser));
        assert_eq!(feedback.get("transfer"), Some(&transfer));
        assert_eq!(feedback.get("learning"), Some(&learning));

        let persisted: Value = serde_json::from_str(&projection.payload.to_string()).unwrap();
        assert_eq!(persisted["preview_source_account_id"], json!(expected_source));
        assert_eq!(persisted.get("preview_matching_feedback"), Some(feedback));
    }
}

#[test]
fn preview_patch_projection_checks_replaced_feedback_against_validated_source() {
    let mut row = preview_row(1);
    row.category_id = Some(42);
    row.preview_matching_feedback = json!({"parser_default_account": {"account_id": 11}});
    let maps = ImportIdentityMaps {
        active_accounts: BTreeSet::from([11, 12]),
        active_categories: BTreeMap::from([(42, None)]),
        ..Default::default()
    };

    for (assigned, marker, effective_source, keep_marker) in [
        (12, json!({"account_id": 11}), Some(12), false),
        (12, json!({"account_id": 12}), Some(12), true),
        // Identity validation clears the inactive source even when the marker matches the patch.
        (13, json!({"account_id": 13}), None, false),
        (12, json!({"account_id": "11"}), Some(12), true),
        (12, json!({"account_id": null}), Some(12), true),
        (12, json!({"account_id": 0}), Some(12), true),
        (12, json!({"account_id": -11}), Some(12), true),
        (12, json!({"parser_id": "abc"}), Some(12), true),
        (12, Value::Null, Some(12), true),
    ] {
        let patch = ImportPreviewPatch::new(row.id)
            .with_change(
                ImportPreviewPatchField::SourceAccountId,
                ImportPreviewPatchValue::Integer(assigned),
            )
            .with_change(
                ImportPreviewPatchField::MatchingFeedback,
                ImportPreviewPatchValue::Json(json!({"parser_default_account": marker.clone()})),
            );
        let projection = project_preview_patch(row.clone(), json!({}), &patch, &maps)
            .expect("replacement feedback patch projection");
        assert_eq!(
            projection.preview.preview_source_account_id,
            effective_source
        );
        assert_eq!(
            projection
                .preview
                .preview_matching_feedback
                .get("parser_default_account"),
            keep_marker.then_some(&marker),
            "assigned source {assigned}, replacement marker {marker}"
        );
    }
}

#[test]
fn preview_patch_projection_applies_manual_identity_and_clears_decision_signals() {
    let mut row = preview_row(1);
    row.preview_matching_feedback = json!({
        "parser": {"parser_id": "alipay"},
        "transfer_review": {"reason":"ambiguous","read_only":true},
        "transfer": {
            "review_status": "pending",
            "owned_fields": {
                "category_id": true,
                "source_account_id": true,
                "destination_account_id": true
            }
        },
        "learning": {"review_status": "pending"},
        "llm": {"review_status": "pending"}
    });
    let payload = json!({
        "preview_matching_feedback": row.preview_matching_feedback.clone()
    });
    let patch = ImportPreviewPatch::new(row.id)
        .with_changes([
            (
                ImportPreviewPatchField::ManualAnnotation,
                ImportPreviewPatchValue::Bool(true),
            ),
            (
                ImportPreviewPatchField::CategoryId,
                ImportPreviewPatchValue::Integer(42),
            ),
            (
                ImportPreviewPatchField::SourceAccountId,
                ImportPreviewPatchValue::Integer(12),
            ),
        ])
        .with_transfer_decision_cleared()
        .with_learning_decision_cleared()
        .with_llm_decision_cleared();
    let identity_maps = ImportIdentityMaps {
        active_accounts: BTreeSet::from([11, 12]),
        active_categories: BTreeMap::from([(42, Some(3))]),
        ..Default::default()
    };

    let projection = project_preview_patch(row, payload, &patch, &identity_maps)
        .expect("shared preview patch projection");

    assert_eq!(projection.preview.category_id, Some(42));
    assert_eq!(projection.preview.preview_source_account_id, Some(12));
    assert_eq!(projection.amount_cents, 1000);
    assert_eq!(projection.direction, "expense");
    assert_eq!(
        projection
            .payload
            .pointer("/preview_matching_feedback/parser/parser_id"),
        Some(&json!("alipay"))
    );
    for family in ["transfer", "transfer_review", "learning", "llm"] {
        assert_eq!(
            projection
                .payload
                .pointer(&format!("/preview_matching_feedback/{family}")),
            None,
            "cleared {family} decision must not remain observable"
        );
    }
    assert_eq!(
        projection
            .payload
            .pointer("/preview_matching_feedback/annotation/manual_fields/category_id"),
        Some(&json!(true))
    );
    assert_eq!(
        projection
            .payload
            .pointer("/preview_matching_feedback/annotation/manual_fields/source_account_id"),
        Some(&json!(true))
    );
    assert_eq!(
        projection
            .payload
            .pointer("/preview_matching_feedback/annotation/manual_fields/destination_account_id"),
        Some(&json!(false))
    );
    assert!(!projection.signal_projection.transfer);
    assert!(!projection.signal_projection.learning);
    assert!(!projection.signal_projection.llm);
}

#[test]
fn manual_null_identity_patch_releases_ownership_instead_of_claiming_missing_values() {
    let mut row = preview_row(1);
    row.preview_matching_feedback = json!({
        "annotation": {
            "manual_fields": {
                "category_id": true,
                "source_account_id": false,
                "destination_account_id": false
            }
        }
    });
    let payload = json!({
        "preview_matching_feedback": row.preview_matching_feedback.clone()
    });
    let patch = ImportPreviewPatch::new(row.id).with_changes([
        (
            ImportPreviewPatchField::ManualAnnotation,
            ImportPreviewPatchValue::Bool(true),
        ),
        (
            ImportPreviewPatchField::CategoryId,
            ImportPreviewPatchValue::Null,
        ),
        (
            ImportPreviewPatchField::SourceAccountId,
            ImportPreviewPatchValue::Integer(12),
        ),
    ]);
    let identity_maps = ImportIdentityMaps {
        active_accounts: BTreeSet::from([11, 12]),
        active_categories: BTreeMap::new(),
        ..Default::default()
    };

    let projection = project_preview_patch(row, payload, &patch, &identity_maps)
        .expect("manual null identity projection");

    assert_eq!(
        projection
            .payload
            .pointer("/preview_matching_feedback/annotation/manual_fields/category_id"),
        Some(&json!(false))
    );
    assert_eq!(
        projection
            .payload
            .pointer("/preview_matching_feedback/annotation/manual_fields/source_account_id"),
        Some(&json!(true))
    );
    assert_eq!(
        projection
            .payload
            .pointer("/preview_matching_feedback/identity_validation/issues/0/field"),
        Some(&json!("category_id"))
    );
}

#[test]
fn preview_patch_projection_rejects_invalid_field_value_pairs() {
    let row = preview_row(1);
    let patch = ImportPreviewPatch::new(row.id).with_change(
        ImportPreviewPatchField::Date,
        ImportPreviewPatchValue::Bool(false),
    );

    let error = project_preview_patch(row, json!({}), &patch, &ImportIdentityMaps::default())
        .expect_err("a date patch must not silently accept a boolean value");

    assert!(matches!(
        error,
        DbError::InvalidOperation(message)
            if message == "invalid preview patch value for Date"
    ));
}

#[test]
fn preview_patch_projection_accepts_all_declared_fields_with_canonical_values() {
    let cases = [
        (
            ImportPreviewPatchField::Date,
            ImportPreviewPatchValue::Text("2026-08-19 08:00:00".to_string()),
        ),
        (
            ImportPreviewPatchField::Type,
            ImportPreviewPatchValue::Text("收入".to_string()),
        ),
        (
            ImportPreviewPatchField::Amount,
            ImportPreviewPatchValue::Integer(-123),
        ),
        (
            ImportPreviewPatchField::DestinationAmount,
            ImportPreviewPatchValue::Integer(-456),
        ),
        (
            ImportPreviewPatchField::MainCategory,
            ImportPreviewPatchValue::Text("餐饮".to_string()),
        ),
        (
            ImportPreviewPatchField::SubCategory,
            ImportPreviewPatchValue::Text("午餐".to_string()),
        ),
        (
            ImportPreviewPatchField::CategoryId,
            ImportPreviewPatchValue::Integer(42),
        ),
        (
            ImportPreviewPatchField::SourceAccountId,
            ImportPreviewPatchValue::Integer(11),
        ),
        (
            ImportPreviewPatchField::DestinationAccountId,
            ImportPreviewPatchValue::Null,
        ),
        (
            ImportPreviewPatchField::Counterparty,
            ImportPreviewPatchValue::Text("商户".to_string()),
        ),
        (
            ImportPreviewPatchField::PaymentMethod,
            ImportPreviewPatchValue::Text("银行卡".to_string()),
        ),
        (
            ImportPreviewPatchField::Description,
            ImportPreviewPatchValue::Text("说明".to_string()),
        ),
        (
            ImportPreviewPatchField::RecurringId,
            ImportPreviewPatchValue::Integer(7),
        ),
        (
            ImportPreviewPatchField::RecurringName,
            ImportPreviewPatchValue::Text("月付".to_string()),
        ),
        (
            ImportPreviewPatchField::RecurringCandidateCount,
            ImportPreviewPatchValue::Integer(2),
        ),
        (
            ImportPreviewPatchField::RecurringMatchScore,
            ImportPreviewPatchValue::Real(0.75),
        ),
        (
            ImportPreviewPatchField::RecurringMatchReasons,
            ImportPreviewPatchValue::Text("同商户".to_string()),
        ),
        (
            ImportPreviewPatchField::RecurringMatchedDate,
            ImportPreviewPatchValue::Text("2026-08-01".to_string()),
        ),
        (
            ImportPreviewPatchField::Selected,
            ImportPreviewPatchValue::Bool(false),
        ),
        (
            ImportPreviewPatchField::ManualAnnotation,
            ImportPreviewPatchValue::Bool(true),
        ),
        (
            ImportPreviewPatchField::MatchingFeedback,
            ImportPreviewPatchValue::Json(json!({"parser": {"parser_id": "fixture"}})),
        ),
    ];
    assert_eq!(cases.len(), 21, "every patch field must have a canonical case");
    let identity_maps = ImportIdentityMaps {
        active_accounts: BTreeSet::from([11]),
        active_categories: BTreeMap::from([(42, Some(3))]),
        ..Default::default()
    };

    for (field, value) in cases {
        let row = preview_row(1);
        let patch = ImportPreviewPatch::new(row.id).with_change(field, value);
        project_preview_patch(row, json!({}), &patch, &identity_maps)
            .unwrap_or_else(|error| panic!("{field:?} canonical value rejected: {error}"));
    }
}

#[test]
fn preview_patch_transaction_adapters_delegate_projection_to_one_kernel() {
    let generic_source = include_str!("patch_payload_helpers.rs");
    let confirm_source = include_str!("confirm/patches.rs");
    let learning_source = include_str!("preview_learning_lifecycle/decisions.rs");
    let projection_source = include_str!("preview_patch_projection.rs");

    for (adapter, source) in [
        ("generic", generic_source),
        ("confirm", confirm_source),
        ("learning", learning_source),
    ] {
        assert!(
            source.contains("project_preview_patch("),
            "{adapter} preview patch adapter must delegate to the shared projection kernel"
        );
    }
    assert!(
        !confirm_source.contains("apply_patch_value_to_preview(&mut preview"),
        "confirm must not retain a second patch projection loop"
    );
    assert!(
        !learning_source.contains("apply_patch_value_to_preview(&mut preview"),
        "learning must not retain a second patch projection loop"
    );
    assert!(projection_source.contains("fn apply_patch_value_to_preview("));
    assert!(!generic_source.contains("fn apply_patch_value_to_preview("));
    for forbidden in ["sqlx::", "QueryBuilder", ".execute(", ".await"] {
        assert!(
            !projection_source.contains(forbidden),
            "pure preview patch projection must not own {forbidden}"
        );
    }
}
