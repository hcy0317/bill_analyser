#[test]
fn t04_empty_manual_ownership_does_not_block_valid_learning() {
    let mut draft = ImportPreviewDraft {
        preview_type: "支出".into(),
        preview_matching_feedback: json!({"annotation":{"manual_fields":{"category_id":true,"source_account_id":true}}}),
        ..Default::default()
    };
    let rule = learning_rule(1, String::new(), BTreeMap::new());
    apply_learning_rule_projection(
        &mut draft,
        Some("支出"),
        Some(&category(33, 3, "餐饮", "咖啡")),
        &rule,
        false,
    );
    assert_eq!(draft.category_id, Some(33));
    assert_eq!(draft.preview_source_account_id, Some(81));
}

#[test]
fn t04_equal_learning_targets_cannot_depend_on_rule_order() {
    let mut draft = ImportPreviewDraft {
        preview_type: "支出".into(),
        preview_parser_id: "learning-test".into(),
        preview_counterparty: "coffee".into(),
        preview_description: "latte".into(),
        ..Default::default()
    };
    let features = build_composite_match_features("learning-test", "coffee", "latte", "").unwrap();
    let a = learning_rule(1, composite_hash_from_features(&features), features.clone());
    let b = ImportIntelligenceLearningRule {
        learned_source_account_id: Some(99),
        ..a.clone()
    };
    for rules in [vec![a.clone(), b.clone()], vec![b, a]] {
        assert!(
            prepare_learning_rule_match(0, 1, &mut draft, &rules, &BTreeMap::new())
                .unwrap()
                .is_none()
        );
        assert_eq!(draft.preview_source_account_id, None);
        assert!(draft.preview_matching_feedback["learning"]["reason"]
            .as_str()
            .unwrap()
            .contains("conflict"));
    }
}
#[test]
fn t04_transfer_review_keeps_manual_ownership_until_missing_account_is_resolved() {
    let mut draft = ImportPreviewDraft {
        preview_type: "转账".into(),
        preview_source_account_id: Some(11),
        preview_matching_feedback: json!({"transfer":{"candidate_type":"transfer","review_status":"pending"},"annotation":{"is_manually_annotated":true,"manual_fields":{"source_account_id":true}}}),
        ..Default::default()
    };
    annotate_transfer_account_review(&mut draft);
    assert_eq!(
        draft.preview_matching_feedback["annotation"]["manual_fields"]["source_account_id"],
        true
    );
    draft.preview_destination_account_id = Some(22);
    clear_transfer_account_review_annotation(&mut draft);
    assert_eq!(
        draft.preview_matching_feedback["annotation"]["manual_fields"]["source_account_id"],
        true
    );
    assert!(draft.preview_matching_feedback["annotation"]
        .get("type")
        .is_none());
}

#[test]
fn t04_category_conflict_is_explained_and_never_falls_back_or_trains_itself() {
    let rules = vec![
        category_rule(2, 20, 3, "餐饮", "咖啡", "OR={咖啡}"),
        category_rule(1, 21, 3, "食品", "饮品", "OR={咖啡}"),
    ];
    let mut draft = ImportPreviewDraft {
        preview_type: "支出".into(),
        category_id: Some(20),
        preview_parser_id: "learning-test".into(),
        preview_description: "咖啡".into(),
        ..Default::default()
    };
    assert!(apply_non_transfer_category_rule_match(
        &mut draft, &rules, "咖啡"
    ));
    assert!(draft.category_id.is_none());
    assert_eq!(
        draft.preview_matching_feedback["classification_policy"]["category"]["code"],
        "category_rule_conflict"
    );
    assert_eq!(
        draft.preview_matching_feedback["classification_policy"]["category"]["candidate_ids"],
        json!([1, 2])
    );
    assert!(
        prepare_learning_rule_match(0, 1, &mut draft, &[], &BTreeMap::new())
            .unwrap()
            .is_none()
    );
}

#[test]
fn t04_account_conflict_cannot_use_investment_description_fallback_or_an_empty_catalog() {
    let rules = compile_account_rule_candidates(
        &[(11, "fund"), (22, "fund"), (33, "fallback")].map(|(id, text)| AccountRuleCandidate {
            rule_id: id,
            account_id: id,
            rule_expression: format!("OR={{{text}}}"),
            regex_enabled: false,
            enabled: true,
            priority: 1,
        }),
    );
    let accounts = [11, 22, 33].map(|id| ImportIntelligenceAccount {
        id,
        name: id.to_string(),
    });
    let mut draft = ImportPreviewDraft {
        preview_type: "投资".into(),
        preview_source_account_id: Some(7),
        preview_counterparty: "fund".into(),
        preview_description: "fallback".into(),
        ..Default::default()
    };
    assert!(!apply_investment_account_rule_match(
        &mut draft, &rules, &accounts
    ));
    assert!(draft.preview_destination_account_id.is_none());
    assert_eq!(
        draft.preview_matching_feedback["classification_policy"]["destination_account"]["code"],
        "account_rule_conflict"
    );
    draft.preview_type = "支出".into();
    draft.preview_source_account_id = None;
    draft.preview_counterparty = "fallback".into();
    assert!(!apply_standard_account_rule_match(&mut draft, &rules, &[]));
    assert!(draft.preview_source_account_id.is_none());
    assert_eq!(
        draft.preview_matching_feedback["classification_policy"]["source_account"]["code"],
        "account_rule_invalid_target"
    );
}

#[test]
fn t04_builtin_fallback_does_not_choose_between_conflicting_keyword_targets() {
    let categories = vec![
        category(20, 3, "金融保险", "投资支出"),
        category(21, 3, "交通出行", "公交地铁"),
    ];
    let mut draft = ImportPreviewDraft {
        preview_type: "支出".into(),
        ..Default::default()
    };
    assert!(!apply_builtin_category_rule_fallback(
        &mut draft,
        &categories,
        "基金定投 乘车码"
    ));
    assert!(draft.category_id.is_none());
    assert_eq!(
        draft.preview_matching_feedback["classification_policy"]["category"]["code"],
        "category_fallback_conflict"
    );
}

#[test]
fn statement_category_fallback_matches_only_unique_broad_expense_targets() {
    let cases = [
        ("餐饮美食", "餐饮食品"),
        ("餐饮食品", "餐饮食品"),
        ("交通出行", "交通通信"),
        ("交通通信", "交通通信"),
        ("购物衣物", "购物衣物"),
        ("服饰装扮", "购物衣物"),
        ("医疗健康", "医疗健康"),
        ("教育学习", "教育学习"),
        ("教育培训", "教育学习"),
        ("文化娱乐", "文化娱乐"),
        ("生活服务", "生活服务"),
    ];
    for (native, parent) in cases {
        let mut draft = ImportPreviewDraft {
            preview_type: "支出".into(),
            preview_matching_feedback: json!({"parser":{"original_category":native}}),
            ..Default::default()
        };
        let categories = vec![
            category(20, 3, parent, ""),
            category(21, 3, parent, "子分类"),
        ];
        assert!(apply_builtin_category_rule_fallback(
            &mut draft,
            &categories,
            "不明商户"
        ));
        assert_eq!(draft.category_id, Some(20));
        assert_eq!(draft.preview_sub_category, "");
        assert_eq!(draft.preview_type, "支出");
    }
    for (kind, native, categories) in [
        ("收入", "餐饮美食", vec![category(20, 3, "餐饮食品", "")]),
        ("支出", "餐饮退款", vec![category(20, 3, "餐饮食品", "")]),
        (
            "支出",
            "餐饮美食",
            vec![category(20, 3, "餐饮食品", "子分类")],
        ),
        (
            "支出",
            "餐饮美食",
            vec![
                category(20, 3, "餐饮食品", ""),
                category(21, 3, "餐饮食品", ""),
            ],
        ),
    ] {
        let mut draft = ImportPreviewDraft {
            preview_type: kind.into(),
            preview_matching_feedback: json!({"parser":{"original_category":native}}),
            ..Default::default()
        };
        assert!(!apply_builtin_category_rule_fallback(
            &mut draft,
            &categories,
            "不明商户"
        ));
        assert!(draft.category_id.is_none());
    }
}

#[test]
fn t04_learning_validates_accounts_before_automatic_projection_but_keeps_manual_values() {
    for manual in [false, true] {
        let mut draft = ImportPreviewDraft {
            preview_type: "收入".into(),
            preview_parser_id: "learning-test".into(),
            preview_counterparty: "shop".into(),
            preview_description: "item".into(),
            preview_source_account_id: manual.then_some(7),
            preview_destination_account_id: manual.then_some(8),
            preview_matching_feedback: json!({"annotation":{"manual_fields":{"source_account_id":manual,"destination_account_id":manual}}}),
            ..Default::default()
        };
        let features = build_composite_match_features("learning-test", "shop", "item", "").unwrap();
        let context = ImportStage2ContextSnapshot {
            user_id: 1,
            categories: vec![],
            categories_by_id: BTreeMap::new(),
            category_values: vec![],
            category_rules: vec![],
            accounts: [7, 8]
                .map(|id| ImportIntelligenceAccount {
                    id,
                    name: id.to_string(),
                })
                .into(),
            account_values: vec![],
            account_rules: vec![],
            learning_rules: vec![learning_rule(
                1,
                composite_hash_from_features(&features),
                features,
            )],
            recurring_templates: vec![],
            transfer_category: None,
        };
        let (mut stats, prepared, before) =
            prepare_import_intelligence_snapshot(std::slice::from_mut(&mut draft), &context)
                .unwrap();
        let key = prepared[0].recommendation_key.clone();
        let lifecycles = BTreeMap::from([(
            key.clone(),
            ImportLearningLifecycleView {
                recommendation_key: key,
                recommendation_type: "expense".into(),
                status: "green".into(),
                signal_state: "green".into(),
                accepted_count: 4,
                rejected_count: 0,
                auto_applied_count: 0,
                auto_apply_enabled: true,
                suppressed: false,
            },
        )]);
        finish_import_intelligence_snapshot(
            std::slice::from_mut(&mut draft),
            &context,
            prepared,
            before,
            &lifecycles,
            &mut stats,
            None,
        );
        assert_eq!(draft.preview_source_account_id, manual.then_some(7));
        assert_eq!(draft.preview_destination_account_id, manual.then_some(8));
        if manual {
            assert_eq!(draft.preview_type, "支出");
            assert_eq!(stats.learning_applied, 1);
        } else {
            assert_eq!(draft.preview_type, "收入");
            assert_eq!(stats.learning_applied, 0);
            assert_eq!(
                draft.preview_matching_feedback["learning"]["review_status"],
                "skipped"
            );
            assert!(draft.preview_matching_feedback["learning"]["reason"]
                .as_str()
                .unwrap()
                .contains("inactive"));
        }
    }
}

#[test]
fn t04_ambiguous_category_names_and_malformed_policy_do_not_create_an_identity() {
    use ImportClassificationField::{Category, DestinationAccount, SourceAccount};

    let a = category(1, 3, "交通出行", "公交地铁");
    let b = category(2, 3, "交通出行", "公交地铁");
    assert!(
        find_import_intelligence_category(&[a.clone(), b.clone()], 3, "交通出行", "公交地铁")
            .is_none()
    );
    assert!(
        find_import_intelligence_category(&[a.clone(), a], 3, "交通出行", "公交地铁").is_some()
    );
    assert!(find_import_intelligence_category(&[b], 3, "missing", "missing").is_none());
    let unrelated = json!({"kept": true});
    let mut draft = ImportPreviewDraft {
        preview_matching_feedback: json!({
            "classification_policy": true,
            "annotation": true,
            "unrelated": unrelated,
        }),
        ..Default::default()
    };
    assert!(!import_classification_field_abstains(
        &draft.preview_matching_feedback,
        Category
    ));
    record_import_classification_abstention(
        matching_feedback_object_mut(&mut draft),
        Category,
        "category_rule_conflict",
        "category conflict",
        vec![2, 1],
    );
    assert!(import_classification_field_abstains(
        &draft.preview_matching_feedback,
        Category
    ));
    assert!(!import_classification_field_abstains(
        &draft.preview_matching_feedback,
        SourceAccount
    ));
    assert!(!import_classification_field_abstains(
        &draft.preview_matching_feedback,
        DestinationAccount
    ));
    record_import_classification_abstention(
        matching_feedback_object_mut(&mut draft),
        SourceAccount,
        "account_rule_conflict",
        "source account conflict",
        vec![9, 7],
    );
    record_import_classification_abstention(
        matching_feedback_object_mut(&mut draft),
        DestinationAccount,
        "account_rule_conflict",
        "destination account conflict",
        vec![4, 3],
    );
    assert_eq!(
        draft.preview_matching_feedback["classification_policy"],
        json!({
            "category": {"status": "abstained", "code": "category_rule_conflict", "reason": "category conflict", "candidate_ids": [2, 1]},
            "source_account": {"status": "abstained", "code": "account_rule_conflict", "reason": "source account conflict", "candidate_ids": [9, 7]},
            "destination_account": {"status": "abstained", "code": "account_rule_conflict", "reason": "destination account conflict", "candidate_ids": [4, 3]},
        })
    );
    assert!(import_classification_field_abstains(
        &draft.preview_matching_feedback,
        DestinationAccount
    ));
    for status in [json!("Abstained"), json!("abstained "), json!(true)] {
        draft.preview_matching_feedback["classification_policy"]["destination_account"]["status"] =
            status;
        assert!(!import_classification_field_abstains(
            &draft.preview_matching_feedback,
            DestinationAccount
        ));
        assert!(import_classification_field_abstains(
            &draft.preview_matching_feedback,
            SourceAccount
        ));
    }
    assert_eq!(draft.preview_matching_feedback["annotation"], true);
    draft.category_id = Some(1);
    draft.preview_source_account_id = Some(7);
    draft.preview_destination_account_id = Some(4);
    for annotation in [json!(true), json!({"manual_fields": {"unsupported": true}})] {
        draft.preview_matching_feedback["annotation"] = annotation;
        for field in [
            PreviewManualIdentityField::Category,
            PreviewManualIdentityField::SourceAccount,
            PreviewManualIdentityField::DestinationAccount,
        ] {
            assert!(!field.is_marked(&draft.preview_matching_feedback));
            assert!(!preview_manual_identity_field_owned(&draft, field));
        }
    }
    draft.preview_matching_feedback["annotation"] = json!(true);
    annotate_transfer_account_review(&mut draft);
    let annotation = draft.preview_matching_feedback["annotation"].clone();
    assert_eq!(annotation["review_status"], "requires_account_review");
    clear_import_classification_policy(matching_feedback_object_mut(&mut draft));
    assert_eq!(
        draft.preview_matching_feedback,
        json!({"annotation": annotation, "unrelated": unrelated})
    );
    clear_transfer_account_review_annotation(&mut draft);
    assert!(draft.preview_matching_feedback.get("annotation").is_none());
}

#[test]
fn t04_typed_manual_identity_requires_positive_id_and_exact_role_marker() {
    use PreviewManualIdentityField::{Category, DestinationAccount, SourceAccount};

    let roles = [
        (Category, "category_id"),
        (SourceAccount, "source_account_id"),
        (DestinationAccount, "destination_account_id"),
    ];
    for (field, key) in roles {
        let mut draft = ImportPreviewDraft {
            category_id: Some(1),
            preview_source_account_id: Some(7),
            preview_destination_account_id: Some(4),
            ..Default::default()
        };
        for (marker, marked) in [
            (json!({(key): true}), true),
            (json!({}), false),
            (json!({(key): "true"}), false),
            (json!({(key): 1}), false),
        ] {
            draft.preview_matching_feedback = json!({"annotation": {"manual_fields": marker}});
            for id in [Some(9), Some(0), Some(-1), None] {
                match field {
                    Category => draft.category_id = id,
                    SourceAccount => draft.preview_source_account_id = id,
                    DestinationAccount => draft.preview_destination_account_id = id,
                }
                assert_eq!(field.is_marked(&draft.preview_matching_feedback), marked);
                assert_eq!(
                    preview_manual_identity_field_owned(&draft, field),
                    marked && id == Some(9),
                    "role={key}, id={id:?}, marked={marked}"
                );
            }
            for (other, other_key) in roles {
                if other_key != key {
                    assert!(!other.is_marked(&draft.preview_matching_feedback));
                    assert!(!preview_manual_identity_field_owned(&draft, other));
                }
            }
        }
    }
}

mod stage2_parser_default_reasons {
    use super::*;
    use bill_analyser_core::import_pipeline::derive_import_preview_state_snapshot_from_canonical_row;

    const PARSER: &str = "abc";
    const DEFAULT_ACCOUNT: i64 = 41;
    const OTHER_ACCOUNT: i64 = 42;
    const MERCHANT: &str = "synthetic merchant";

    fn kept_bill() -> DedupBill {
        DedupBill {
            template_id: Some("11".into()),
            transaction_type: "支出".into(),
            parser_id: PARSER.into(),
            date: "2026-06-01T00:00:00Z".into(),
            amount: bill_analyser_core::Money::from_cents(-1_234),
            counterparty: MERCHANT.into(),
            description: "synthetic statement line".into(),
            ..DedupBill::default()
        }
    }

    fn kept_draft(bill: &DedupBill) -> (ImportPreviewDraft, Option<Stage2PreviewBaseRow>) {
        let draft = preview_draft_from_dedup_bill(bill);
        let source = Stage2PreviewBaseRow {
            base_row: ImportPreviewBaseRow {
                standard_row_id: 11,
                source_id: 21,
                source_version: 3,
                require_current: false,
            },
            transaction_type: TransactionType::Expense,
            observed_dedicated_parser_id: Some(
                bill_analyser_parsers::find_dedicated_parser_info(PARSER)
                    .expect("registered parser")
                    .id,
            ),
        };
        let proof = Stage2PreviewBaseRow::from_kept_bill(
            bill,
            &draft,
            &HashMap::from([(source.base_row.standard_row_id, source)]),
        );
        (draft, proof)
    }

    fn stage2_context(accounts: &[i64], rule_targets: &[i64]) -> ImportStage2ContextSnapshot {
        ImportStage2ContextSnapshot::from_rows(ImportStage2ContextRows {
            user_id: 1,
            categories: vec![],
            category_rules: vec![],
            accounts: accounts
                .iter()
                .map(|&id| bill_analyser_db::ImportAccountCatalogRecord {
                    id,
                    name: format!("Synthetic account {id}"),
                })
                .collect(),
            account_rules: rule_targets
                .iter()
                .map(|&id| AccountRuleCandidate {
                    rule_id: id,
                    account_id: id,
                    rule_expression: format!("OR={{{MERCHANT}}}"),
                    regex_enabled: false,
                    enabled: true,
                    priority: 1,
                })
                .collect(),
            learning_rules: vec![],
            recurring_templates: vec![],
            cash_transfer_category_id: None,
        })
    }

    fn settings() -> BTreeMap<String, i64> {
        BTreeMap::from([(PARSER.into(), DEFAULT_ACCOUNT)])
    }

    fn evaluate(
        draft: &mut ImportPreviewDraft,
        proof: &mut Option<Stage2PreviewBaseRow>,
        context: &ImportStage2ContextSnapshot,
        configured: Option<BTreeMap<String, i64>>,
    ) -> ImportIntelligenceStats {
        let drafts = std::slice::from_mut(draft);
        let (mut stats, prepared, categories_before) =
            prepare_import_intelligence_snapshot(drafts, context).expect("prepare Stage 2");
        let lifecycle = prepared
            .iter()
            .map(|prepared| {
                let key = prepared.recommendation_key.clone();
                (
                    key.clone(),
                    ImportLearningLifecycleView {
                        recommendation_key: key,
                        recommendation_type: "expense".into(),
                        status: "green".into(),
                        signal_state: "green".into(),
                        accepted_count: 4,
                        rejected_count: 0,
                        auto_applied_count: 0,
                        auto_apply_enabled: true,
                        suppressed: false,
                    },
                )
            })
            .collect();
        finish_import_intelligence_snapshot(
            drafts,
            context,
            prepared,
            categories_before,
            &lifecycle,
            &mut stats,
            configured.map(|accounts_by_parser| Stage2ParserAccountDefaults {
                base_rows: std::slice::from_mut(proof),
                accounts_by_parser,
            }),
        );
        stats
    }

    fn assert_not_applied(draft: &ImportPreviewDraft, proof: Option<Stage2PreviewBaseRow>) {
        assert!(draft
            .preview_matching_feedback
            .get("parser_default_account")
            .is_none());
        assert!(proof.is_none_or(|proof| !proof.base_row.require_current));
    }

    #[test]
    fn applied_only_fills_source_and_marks_the_original_proof_required() {
        let (mut draft, mut proof) = kept_draft(&kept_bill());
        let context = stage2_context(&[DEFAULT_ACCOUNT], &[]);
        let mut expected = draft.clone();
        let control = evaluate(&mut expected, &mut proof, &context, None);
        let original = proof.expect("ordinary row keeps scoped proof").base_row;
        let before = json!(&expected);
        let before =
            derive_import_preview_state_snapshot_from_canonical_row(before.as_object().unwrap());

        let stats = evaluate(&mut draft, &mut proof, &context, Some(settings()));

        assert_eq!(control.account_matched, 0);
        assert_eq!(stats.account_matched, 1);
        assert_eq!(
            stats.parser_defaults,
            ParserDefaultProjectionCounts {
                applied: 1,
                ..Default::default()
            }
        );
        assert_eq!(
            proof.expect("applied row keeps scoped proof").base_row,
            ImportPreviewBaseRow {
                require_current: true,
                ..original
            }
        );
        // Everything else, including the cents, destination, and signal evidence, stays put.
        expected.preview_source_account_id = Some(DEFAULT_ACCOUNT);
        expected.preview_matching_feedback["stage2_baseline"]["preview_source_account_id"] =
            json!(DEFAULT_ACCOUNT);
        expected.preview_matching_feedback["parser_default_account"] = json!({
            "parser_id": PARSER, "account_id": DEFAULT_ACCOUNT, "review_status": "auto_applied",
        });
        assert_eq!(draft, expected);
        let after = json!(&draft);
        let after =
            derive_import_preview_state_snapshot_from_canonical_row(after.as_object().unwrap());
        assert_eq!(before.signals.names(), ["parser"]);
        assert_eq!(after.signals, before.signals);
    }

    #[test]
    fn disposition_changed_wins_before_or_after_learning() {
        for (category_converts, configured) in [(true, true), (false, true), (true, false)] {
            let (mut draft, mut proof) = kept_draft(&kept_bill());
            draft.preview_source_account_id = Some(OTHER_ACCOUNT);
            draft.preview_matching_feedback["annotation"] = json!({"is_manually_annotated": true});
            let mut context = stage2_context(&[OTHER_ACCOUNT], &[]);
            let learned_type = if category_converts {
                context.category_rules.push(category_rule(
                    61,
                    62,
                    2,
                    "Synthetic",
                    "Income",
                    "OR={synthetic merchant}",
                ));
                "支出" // Learning restores the original type but cannot restore invalidated proof.
            } else {
                "收入" // Learning changes the type after the initial proof check.
            };
            let features = build_composite_match_features(
                &draft.preview_parser_id,
                &draft.preview_counterparty,
                &draft.preview_description,
                &draft.preview_payment_method,
            )
            .expect("learning features");
            context.learning_rules.push(ImportIntelligenceLearningRule {
                id: 71,
                recommendation_key: String::new(),
                parser_id: PARSER.into(),
                composite_hash: composite_hash_from_features(&features),
                match_features: features,
                learned_type: Some(learned_type.into()),
                learned_category_id: None,
                learned_source_account_id: None,
                learned_destination_account_id: None,
            });
            let configured_defaults = if configured {
                settings()
            } else {
                BTreeMap::from([("icbc".into(), DEFAULT_ACCOUNT)])
            };

            let stats = evaluate(&mut draft, &mut proof, &context, Some(configured_defaults));

            assert_eq!(
                stats.parser_defaults,
                ParserDefaultProjectionCounts {
                    disposition_changed: if configured { 1 } else { 0 },
                    ..Default::default()
                }
            );
            assert_eq!(stats.learning_applied, 1);
            assert_eq!(draft.preview_type, learned_type);
            assert_eq!(draft.preview_source_account_id, Some(OTHER_ACCOUNT));
            assert_eq!(
                draft.preview_matching_feedback["learning"]["previous_preview"]["preview_type"],
                if category_converts {
                    "收入"
                } else {
                    "支出"
                }
            );
            if category_converts {
                assert_eq!(
                    proof
                        .expect("proof entry still present")
                        .observed_dedicated_parser_id,
                    None
                );
            }
            assert_not_applied(&draft, proof);
        }
    }

    #[test]
    fn existing_source_wins_over_manual_and_unavailable_target() {
        for manual in [false, true] {
            let (mut draft, mut proof) = kept_draft(&kept_bill());
            if manual {
                draft.preview_source_account_id = Some(OTHER_ACCOUNT);
                draft.preview_matching_feedback["annotation"] =
                    json!({"manual_fields": {"source_account_id": true}});
            }
            let context = stage2_context(&[OTHER_ACCOUNT], &[OTHER_ACCOUNT]);
            let stats = evaluate(&mut draft, &mut proof, &context, Some(settings()));

            assert_eq!(
                stats.parser_defaults,
                ParserDefaultProjectionCounts {
                    existing_source: 1,
                    ..Default::default()
                }
            );
            assert_eq!(draft.preview_source_account_id, Some(OTHER_ACCOUNT));
            assert_eq!(draft.preview_destination_account_id, None);
            if manual {
                assert_eq!(
                    draft.preview_matching_feedback["annotation"]["manual_fields"]
                        ["source_account_id"],
                    true
                );
                assert!(draft
                    .preview_matching_feedback
                    .get("account_rule")
                    .is_none());
            } else {
                assert_eq!(
                    draft.preview_matching_feedback["account_rule"]["source"]["account_id"],
                    OTHER_ACCOUNT
                );
            }
            assert_not_applied(&draft, proof);
        }
    }

    #[test]
    fn configured_parser_default_repairs_invalid_automatic_source_but_not_manual_choice() {
        for manual in [false, true] {
            let (mut draft, mut proof) = kept_draft(&kept_bill());
            draft.preview_source_account_id = Some(OTHER_ACCOUNT);
            if manual {
                draft.preview_matching_feedback["annotation"] = json!({"manual_fields":{"source_account_id":true}});
            }
            let context = stage2_context(&[DEFAULT_ACCOUNT], &[]);
            let stats = evaluate(&mut draft, &mut proof, &context, Some(settings()));
            if manual {
                assert_eq!(draft.preview_source_account_id, Some(OTHER_ACCOUNT));
                assert_eq!(stats.parser_defaults.manual_source, 1);
                assert_not_applied(&draft, proof);
            } else {
                assert_eq!(draft.preview_source_account_id, Some(DEFAULT_ACCOUNT));
                assert_eq!(stats.parser_defaults.applied, 1);
                assert!(proof.unwrap().base_row.require_current);
            }
        }
    }

    #[test]
    fn manual_annotation_and_each_explicit_id_role_marker_win_over_abstention() {
        for annotation in [
            json!({"is_manually_annotated": true}),
            json!({"manual_fields": {"source_account_id": true}}),
            json!({"manual_fields": {"destination_account_id": true}}),
        ] {
            let (mut draft, mut proof) = kept_draft(&kept_bill());
            draft.preview_matching_feedback["annotation"] = annotation.clone();
            let context = stage2_context(&[OTHER_ACCOUNT, 43], &[OTHER_ACCOUNT, 43]);
            let stats = evaluate(&mut draft, &mut proof, &context, Some(settings()));

            assert_eq!(
                stats.parser_defaults,
                ParserDefaultProjectionCounts {
                    manual_source: 1,
                    ..Default::default()
                }
            );
            assert!(import_classification_field_abstains(
                &draft.preview_matching_feedback,
                ImportClassificationField::SourceAccount,
            ));
            assert_eq!(draft.preview_matching_feedback["annotation"], annotation);
            assert_eq!(draft.preview_source_account_id, None);
            assert_eq!(draft.preview_destination_account_id, None);
            assert_not_applied(&draft, proof);
        }
    }

    #[test]
    fn source_abstention_wins_over_unavailable_target() {
        let (mut draft, mut proof) = kept_draft(&kept_bill());
        let context = stage2_context(&[OTHER_ACCOUNT, 43], &[OTHER_ACCOUNT, 43]);
        let stats = evaluate(&mut draft, &mut proof, &context, Some(settings()));

        assert_eq!(
            stats.parser_defaults,
            ParserDefaultProjectionCounts {
                source_abstained: 1,
                ..Default::default()
            }
        );
        assert_eq!(
            draft.preview_matching_feedback["classification_policy"]["source_account"]["code"],
            "account_rule_conflict"
        );
        assert_eq!(draft.preview_source_account_id, None);
        assert_eq!(draft.preview_destination_account_id, None);
        assert_not_applied(&draft, proof);
    }

    #[test]
    fn unavailable_configured_target_is_distinct_from_missing_config_or_proof() {
        let (mut draft, mut proof) = kept_draft(&kept_bill());
        // The active catalog omits the configured ID, as it does for deleted or inactive accounts.
        let context = stage2_context(&[OTHER_ACCOUNT], &[]);
        let stats = evaluate(&mut draft, &mut proof, &context, Some(settings()));
        assert_eq!(
            stats.parser_defaults,
            ParserDefaultProjectionCounts {
                target_unavailable: 1,
                ..Default::default()
            }
        );
        assert_eq!(draft.preview_source_account_id, None);
        assert_not_applied(&draft, proof);

        let context = stage2_context(&[DEFAULT_ACCOUNT], &[]);
        let (mut unconfigured, mut proof) = kept_draft(&kept_bill());
        let stats = evaluate(
            &mut unconfigured,
            &mut proof,
            &context,
            Some(BTreeMap::from([("icbc".into(), DEFAULT_ACCOUNT)])),
        );
        assert_eq!(
            stats.parser_defaults,
            ParserDefaultProjectionCounts::default()
        );
        assert_eq!(unconfigured.preview_source_account_id, None);
        assert_not_applied(&unconfigured, proof);

        let (mut unobserved, mut proof) = kept_draft(&kept_bill());
        proof
            .as_mut()
            .expect("ordinary scoped proof")
            .observed_dedicated_parser_id = None;
        let stats = evaluate(&mut unobserved, &mut proof, &context, Some(settings()));
        assert_eq!(
            stats.parser_defaults,
            ParserDefaultProjectionCounts::default()
        );
        assert_eq!(unobserved.preview_source_account_id, None);
        assert_not_applied(&unobserved, proof);

        let mut folded_bill = kept_bill();
        folded_bill.merged_template_ids.push("12".into());
        let (mut folded, mut proof) = kept_draft(&folded_bill);
        assert!(
            proof.is_none(),
            "folded bill cannot claim an original source"
        );
        let stats = evaluate(&mut folded, &mut proof, &context, Some(settings()));
        assert_eq!(
            stats.parser_defaults,
            ParserDefaultProjectionCounts::default()
        );
        assert_eq!(folded.preview_source_account_id, None);
        assert_not_applied(&folded, proof);
    }
}
