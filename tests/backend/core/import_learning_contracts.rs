use bill_analyser_core::import_learning_lifecycle::normalize_import_learning_lifecycle_feedback;
use bill_analyser_core::{
    amount_cents_bucket, build_composite_match_features, build_composite_match_hash,
    build_import_learning_recommendation_key, build_llm_preview_apply_plan,
    learning_lifecycle_is_auto_eligible, learning_lifecycle_signal_state,
    normalize_import_learning_suggestion_id, normalize_import_learning_text,
    normalize_learning_text, normalize_llm_preview_review_decision, parse_composite_match_value,
    should_revert_llm_preview_application, transition_import_learning_lifecycle,
    ImportLearningLifecycleState, ImportLearningRecommendationKeyInput, LlmPreviewSnapshot,
    LlmPreviewSuggestion, DEFAULT_FEATURE_DIMENSION, FEATURE_SCHEMA_VERSION,
    LEARNING_LIFECYCLE_ACCEPTS_TO_GREEN, LEARNING_LIFECYCLE_GREEN_REJECTS_TO_DOWNGRADE,
    LEARNING_LIFECYCLE_STATUS_AUTO_APPLIED, LEARNING_LIFECYCLE_STATUS_DOWNGRADED,
    LEARNING_LIFECYCLE_STATUS_GREEN, LEARNING_LIFECYCLE_STATUS_SUPPRESSED,
    LEARNING_LIFECYCLE_STATUS_YELLOW, LEARNING_LIFECYCLE_YELLOW_REJECTS_TO_SUPPRESS,
    RECOMMENDATION_KEY_SCHEMA_VERSION,
};
use serde_json::json;

#[test]
fn composite_match_hash_and_parser_preserve_learning_rule_contract() {
    assert_eq!(
        normalize_import_learning_text(Some(&json!("  A | b || c  "))),
        "a | b | c"
    );
    assert_eq!(
        build_composite_match_hash("WeChat", " 早餐店 ", "豆浆 | 包子", ""),
        Some("c=早餐店|d=豆浆 | 包子|p=wechat".to_string())
    );
    assert!(build_composite_match_hash("wechat", "", "", "").is_none());

    let parsed = parse_composite_match_value(Some(&json!(
        "parser=wechat|counterparty=早餐店|payment=零钱"
    )))
    .unwrap();
    assert_eq!(parsed.get("parser_id").map(String::as_str), Some("wechat"));
    assert_eq!(
        parsed.get("payment_method").map(String::as_str),
        Some("零钱")
    );

    let features = build_composite_match_features("wechat", "早餐店", "", "零钱").unwrap();
    assert_eq!(
        features.keys().cloned().collect::<Vec<_>>(),
        vec![
            "counterparty".to_string(),
            "parser_id".to_string(),
            "payment_method".to_string()
        ]
    );
    assert_eq!(
        normalize_import_learning_suggestion_id(Some(&json!("9"))),
        Some(9)
    );
    assert_eq!(
        normalize_import_learning_suggestion_id(Some(&json!(0))),
        None
    );
}

#[test]
fn recommendation_key_is_stable_for_similar_features_and_invalidates_on_schema_or_tuple() {
    assert_eq!(
        RECOMMENDATION_KEY_SCHEMA_VERSION,
        "import-learning-recommendation-key-v1"
    );
    let base = ImportLearningRecommendationKeyInput {
        user_id: 42,
        recommendation_type: "import_preview".to_string(),
        recommended_type: "支出".to_string(),
        recommended_category_id: Some(12),
        recommended_source_account_id: Some(3),
        recommended_destination_account_id: None,
        transaction_type_scope: "支出".to_string(),
        parser_bucket: " WeChat ".to_string(),
        counterparty_bucket: " 早餐  店 ".to_string(),
        payment_bucket: "零钱".to_string(),
        description_bucket: "豆浆 | 包子".to_string(),
        amount_bucket: Some("lt20".to_string()),
        suppression_scope: "default".to_string(),
        transfer_protected: false,
        ..ImportLearningRecommendationKeyInput::default()
    };
    let same = ImportLearningRecommendationKeyInput {
        parser_bucket: "wechat".to_string(),
        counterparty_bucket: "早餐 店".to_string(),
        payment_bucket: " 零钱 ".to_string(),
        description_bucket: "豆浆|包子".to_string(),
        ..base.clone()
    };
    assert_eq!(
        build_import_learning_recommendation_key(&base),
        build_import_learning_recommendation_key(&same)
    );

    let changed_tuple = ImportLearningRecommendationKeyInput {
        recommended_category_id: Some(13),
        ..base.clone()
    };
    assert_ne!(
        build_import_learning_recommendation_key(&base),
        build_import_learning_recommendation_key(&changed_tuple)
    );

    let current_schema = ImportLearningRecommendationKeyInput {
        feature_schema_version: "import-learning-recommendation-key-v2".to_string(),
        ..base.clone()
    };
    assert_ne!(
        build_import_learning_recommendation_key(&base),
        build_import_learning_recommendation_key(&current_schema)
    );
}

#[test]
fn learning_lifecycle_thresholds_have_no_off_by_one_and_transfer_signal_states() {
    assert_eq!(LEARNING_LIFECYCLE_ACCEPTS_TO_GREEN, 3);
    assert_eq!(LEARNING_LIFECYCLE_GREEN_REJECTS_TO_DOWNGRADE, 2);
    assert_eq!(LEARNING_LIFECYCLE_YELLOW_REJECTS_TO_SUPPRESS, 3);

    let yellow_two_accepts = ImportLearningLifecycleState {
        accepted_count: 2,
        rejected_count: 2,
        ..ImportLearningLifecycleState::default()
    };
    let third_accept = transition_import_learning_lifecycle(&yellow_two_accepts, "accept");
    assert_eq!(
        third_accept.previous_status,
        LEARNING_LIFECYCLE_STATUS_YELLOW
    );
    assert_eq!(third_accept.next_status, LEARNING_LIFECYCLE_STATUS_GREEN);
    assert_eq!(third_accept.signal_state, "green");
    assert_eq!(third_accept.rejected_count, 0);
    assert!(third_accept.auto_apply_enabled);

    let first_green_reject = transition_import_learning_lifecycle(
        &ImportLearningLifecycleState {
            status: LEARNING_LIFECYCLE_STATUS_GREEN.to_string(),
            accepted_count: third_accept.accepted_count,
            rejected_count: third_accept.rejected_count,
            auto_applied_count: 0,
        },
        "reject",
    );
    assert_eq!(
        first_green_reject.next_status,
        LEARNING_LIFECYCLE_STATUS_GREEN
    );
    assert_eq!(first_green_reject.accepted_count, 3);
    assert_eq!(first_green_reject.rejected_count, 1);

    let green_one_reject = ImportLearningLifecycleState {
        status: LEARNING_LIFECYCLE_STATUS_GREEN.to_string(),
        accepted_count: 3,
        rejected_count: 1,
        auto_applied_count: 0,
    };
    let second_green_reject = transition_import_learning_lifecycle(&green_one_reject, "reject");
    assert_eq!(
        second_green_reject.next_status,
        LEARNING_LIFECYCLE_STATUS_DOWNGRADED
    );
    assert_eq!(second_green_reject.event_type, "downgrade");
    assert_eq!(second_green_reject.signal_state, "yellow");
    assert_eq!(second_green_reject.accepted_count, 0);
    assert_eq!(second_green_reject.rejected_count, 0);
    assert!(!second_green_reject.auto_apply_enabled);

    let yellow_two_rejects = ImportLearningLifecycleState {
        rejected_count: 2,
        ..ImportLearningLifecycleState::default()
    };
    let third_yellow_reject = transition_import_learning_lifecycle(&yellow_two_rejects, "reject");
    assert_eq!(
        third_yellow_reject.next_status,
        LEARNING_LIFECYCLE_STATUS_SUPPRESSED
    );
    assert_eq!(third_yellow_reject.event_type, "suppress");
    assert_eq!(third_yellow_reject.signal_state, "suppressed");
    assert!(third_yellow_reject.suppressed);

    let auto_applied = transition_import_learning_lifecycle(
        &ImportLearningLifecycleState {
            status: LEARNING_LIFECYCLE_STATUS_GREEN.to_string(),
            accepted_count: 3,
            rejected_count: 0,
            auto_applied_count: 0,
        },
        "auto_apply",
    );
    assert_eq!(
        auto_applied.next_status,
        LEARNING_LIFECYCLE_STATUS_AUTO_APPLIED
    );
    assert_eq!(auto_applied.auto_applied_count, 1);
    assert!(learning_lifecycle_is_auto_eligible(
        &auto_applied.next_status
    ));
    assert_eq!(
        learning_lifecycle_signal_state(LEARNING_LIFECYCLE_STATUS_DOWNGRADED),
        "yellow"
    );
}

#[test]
fn learning_lifecycle_feedback_vocabulary_rejects_illegal_actions_explicitly() {
    for (raw, expected) in [
        ("accept", Some("accept")),
        (" Accepted ", Some("accept")),
        ("rejected", Some("reject")),
        ("auto-applied", Some("auto_apply")),
        ("suppressed", Some("suppress")),
        ("clear", None),
        ("unknown", None),
    ] {
        assert_eq!(normalize_import_learning_lifecycle_feedback(raw), expected);
    }

    let current = ImportLearningLifecycleState::default();
    let illegal = transition_import_learning_lifecycle(&current, "unknown");
    assert_eq!(illegal.previous_status, LEARNING_LIFECYCLE_STATUS_YELLOW);
    assert_eq!(illegal.next_status, LEARNING_LIFECYCLE_STATUS_YELLOW);
    assert_eq!(illegal.accepted_count, 0);
    assert_eq!(illegal.rejected_count, 0);
    assert_eq!(illegal.event_type, "invalid");
}

#[test]
fn learning_feature_schema_normalization_and_cents_buckets_are_stable() {
    assert_eq!(FEATURE_SCHEMA_VERSION, "import-learning-features-v1");
    assert_eq!(DEFAULT_FEATURE_DIMENSION, 96);

    assert_eq!(
        normalize_learning_text(Some(&json!("  WeChat   Pay  "))),
        "wechat pay"
    );
    assert_eq!(amount_cents_bucket(Some(&json!(0))), "zero");
    assert_eq!(amount_cents_bucket(Some(&json!(1999))), "lt20");
    assert_eq!(amount_cents_bucket(Some(&json!(9999))), "lt100");
    assert_eq!(amount_cents_bucket(Some(&json!(49999))), "lt500");
    assert_eq!(amount_cents_bucket(Some(&json!(50000))), "gte500");
    assert_eq!(amount_cents_bucket(Some(&json!(-1860))), "lt20");
}

#[test]
fn llm_preview_memory_only_fills_blank_fields_and_reject_revert_is_guarded() {
    let current = LlmPreviewSnapshot {
        preview_main_category: "   ".to_string(),
        preview_sub_category: " ".to_string(),
        preview_source_account_id: None,
        preview_destination_account_id: Some(8),
    };
    let suggestion = LlmPreviewSuggestion {
        suggested_main_category: "餐饮".to_string(),
        suggested_sub_category: "早餐".to_string(),
        suggested_source_account: "微信钱包".to_string(),
        suggested_destination_account: "银行卡".to_string(),
        confidence: 0.81,
        reason: "merchant history".to_string(),
    };
    let plan = build_llm_preview_apply_plan(current.clone(), &suggestion, Some(3), Some(9));
    assert_eq!(plan.previous_preview_snapshot, current);
    assert_eq!(plan.applied_preview_snapshot.preview_main_category, "餐饮");
    assert_eq!(
        plan.applied_preview_snapshot.preview_source_account_id,
        Some(3)
    );
    assert_eq!(
        plan.applied_preview_snapshot.preview_destination_account_id,
        Some(8)
    );
    assert_eq!(
        plan.applied_fields,
        vec![
            "preview_main_category",
            "preview_sub_category",
            "preview_source_account_id"
        ]
    );

    assert_eq!(
        normalize_llm_preview_review_decision(" Accept "),
        Some("accept")
    );
    assert_eq!(
        normalize_llm_preview_review_decision("reject"),
        Some("reject")
    );
    assert_eq!(normalize_llm_preview_review_decision("other"), None);
    assert!(should_revert_llm_preview_application(
        "reject",
        Some(&plan.previous_preview_snapshot),
        Some(&plan.applied_preview_snapshot),
        &plan.applied_preview_snapshot,
    ));
    assert!(!should_revert_llm_preview_application(
        "reject",
        Some(&plan.previous_preview_snapshot),
        Some(&plan.applied_preview_snapshot),
        &LlmPreviewSnapshot::default(),
    ));
}
