fn parser_template_fixture() -> ImportParserTemplateRow {
    ImportParserTemplateRow {
        preview_base_row: None,
        observed_dedicated_parser_id: None,
        observed_native_status: None,
        observed_native_product_remark: None,
        observed_alipay_ref: None,
        observed_transaction_ref: None,
        observed_date_only: false,
        id: 1,
        session_id: "sign-test".into(),
        user_id: 1,
        parser_date: "2026-10-04 12:00:00".into(),
        parser_amount_cents: 0,
        parser_type: String::new(),
        parser_description: String::new(),
        parser_id: "fixture".into(),
        parser_tags: vec!["original".into()],
        parser_counterparty: String::new(),
        parser_payment_method: String::new(),
        parser_original_type: "原始类型".into(),
        parser_original_category: String::new(),
        parser_account_id: "11".into(),
        parser_is_processed: false,
        created_at: String::new(),
    }
}

#[test]
fn parser_template_runtime_provenance_is_not_wire_evidence() {
    let template = parser_template_fixture();
    let legacy = serde_json::to_value(&template).unwrap();
    assert!(legacy.get("preview_base_row").is_none());
    assert!(legacy.get(OBSERVED_DEDICATED_PARSER_ID).is_none());
    assert!(legacy.get(OBSERVED_NATIVE_STATUS).is_none());
    assert!(legacy.get(OBSERVED_NATIVE_PRODUCT_REMARK).is_none());
    assert_eq!(
        serde_json::from_value::<ImportParserTemplateRow>(legacy.clone()).unwrap(),
        template
    );

    let mut staged = template.clone();
    staged.preview_base_row = Some(ImportPreviewBaseRow {
        standard_row_id: staged.id,
        source_id: 2,
        source_version: 3,
        require_current: false,
    });
    staged.observed_dedicated_parser_id = Some("abc".to_owned());
    staged.observed_native_status = Some("交易成功".to_owned());
    staged.observed_native_product_remark =
        bill_analyser_parsers::NativeProductRemark::from_fields("商品", "备注");
    assert_eq!(serde_json::to_value(&staged).unwrap(), legacy);

    let mut injected = legacy;
    injected["preview_base_row"] = json!({
        "standard_row_id": staged.id,
        "source_id": 2,
        "source_version": 3,
        "require_current": true,
    });
    injected[OBSERVED_DEDICATED_PARSER_ID] = json!("abc");
    injected[OBSERVED_NATIVE_STATUS] = json!("交易成功");
    injected[OBSERVED_NATIVE_PRODUCT_REMARK] = json!({"product": "商品", "remark": "备注"});
    assert_eq!(
        serde_json::from_value::<ImportParserTemplateRow>(injected).unwrap(),
        template
    );
}

#[test]
fn parser_template_restores_signed_minor_units_without_reinterpreting_other_types() {
    let mut template = parser_template_fixture();
    for (kind, input_cents, expected_cents) in [
        ("支出", 1988, -1988),
        ("expense", -1988, -1988),
        ("收入", -1988, 1988),
        ("income", 1988, 1988),
        ("转账", -1988, -1988),
        ("investment", 1988, 1988),
        ("unknown", -1, -1),
        ("支出", 0, 0),
        ("支出", i64::MIN, 0),
        ("收入", i64::MIN, 0),
        ("转账", i64::MIN, 0),
    ] {
        template.parser_type = kind.into();
        template.parser_amount_cents = input_cents;
        let bill = dedup_bill_from_parser_template(&template);
        assert_eq!(
            bill.amount.to_cents(),
            expected_cents,
            "{kind}: {input_cents}"
        );
        assert_eq!(bill.parser_tags, template.parser_tags);
        assert_eq!(bill.original_type, template.parser_original_type);
    }
}

#[test]
fn standard_row_bulk_insert_value_preserves_parser_payload_and_amount() {
    let draft = ImportParserTemplateDraft {
        parser_date: "2026-01-01 09:00:00".to_string(),
        parser_amount_cents: -1988,
        parser_type: "支出".to_string(),
        parser_description: "午餐".to_string(),
        parser_id: "abc".to_string(),
        parser_counterparty: "餐厅".to_string(),
        parser_payment_method: "招商卡".to_string(),
        parser_original_type: "消费".to_string(),
        parser_original_category: "餐饮".to_string(),
        parser_account_id: "11".to_string(),
        ..ImportParserTemplateDraft::default()
    };

    let value = standard_row_batch_value_from_parser_template(5, 3, &draft);
    let parser_payload: Value =
        serde_json::from_str(&value.parser_payload).expect("valid parser payload");

    assert_eq!(value.source_id, 5);
    assert_eq!(value.source_row_index, 3);
    assert_eq!(value.amount_cents, 1988);
    assert_eq!(value.direction, "expense");
    assert_eq!(parser_payload["parser_id"], json!("abc"));
    assert!(parser_payload.get(OBSERVED_DEDICATED_PARSER_ID).is_none());
    assert_eq!(parser_payload["parser_amount"], json!(-19.88));
    assert!(parser_payload.get("parser_amount_cents").is_none());

    let min_draft = ImportParserTemplateDraft {
        parser_amount_cents: i64::MIN,
        ..draft.clone()
    };
    let values = standard_row_batch_values_from_parser_templates(5, &[draft, min_draft]);
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].source_row_index, 0);
    assert_eq!(values[0].parser_payload, value.parser_payload);
    assert_eq!(values[1].amount_cents, 0);
}

#[test]
fn standard_row_batch_value_preserves_normalized_parser_tag_payload() {
    let draft = ImportParserTemplateDraft {
        parser_date: "2026-01-01 09:00:00".into(),
        parser_amount_cents: -1988,
        parser_type: "支出".into(),
        parser_description: "fixture item".into(),
        parser_id: "wechat".into(),
        parser_counterparty: "fixture merchant".into(),
        parser_payment_method: "wallet".into(),
        parser_original_type: "消费".into(),
        parser_original_category: "fixture category".into(),
        parser_account_id: "fixture-account".into(),
        ..ImportParserTemplateDraft::default()
    };
    for (raw_tags, expected_tags) in [
        (
            Some(json!([" Zeta ", "ALPHA", "zeta", "", " alpha ", "Beta"])),
            json!(["zeta", "alpha", "beta"]),
        ),
        (None, json!(["parser:wechat", "channel:wallet"])),
        (Some(json!([])), json!(["parser:wechat", "channel:wallet"])),
        (
            Some(json!(["", "  "])),
            json!(["parser:wechat", "channel:wallet"]),
        ),
    ] {
        let draft = ImportParserTemplateDraft {
            parser_tags: raw_tags,
            ..draft.clone()
        };
        let value = standard_row_batch_value_from_parser_template(5, 3, &draft);
        let parser_payload: Value = serde_json::from_str(&value.parser_payload).unwrap();
        let standard_payload: Value = serde_json::from_str(&value.standard_payload).unwrap();

        assert_eq!(value.source_id, 5);
        assert_eq!(value.source_row_index, 3);
        assert_eq!(value.amount_cents, 1988);
        assert_eq!(value.direction, "expense");
        assert_eq!(
            parser_payload,
            json!({
                "parser_date": "2026-01-01 09:00:00",
                "parser_amount": -19.88,
                "parser_type": "支出",
                "parser_description": "fixture item",
                "parser_id": "wechat",
                "parser_tags": expected_tags,
                "parser_counterparty": "fixture merchant",
                "parser_payment_method": "wallet",
                "parser_original_type": "消费",
                "parser_original_category": "fixture category",
                "parser_account_id": "fixture-account",
                "parser_is_processed": false,
            })
        );
        assert_eq!(
            standard_payload,
            json!({
                "parser_original_type": "消费",
                "parser_original_category": "fixture category",
                "parser_account_id": "fixture-account",
            })
        );
    }
}

#[test]
fn standard_row_batch_values_from_drafts_use_source_fallback_and_parser_payload() {
    let parser_draft = ImportParserTemplateDraft {
        parser_id: "abc".to_string(),
        parser_original_type: "交易".to_string(),
        parser_original_category: "餐饮".to_string(),
        parser_account_id: "card-1".to_string(),
        ..ImportParserTemplateDraft::default()
    };
    let standard_row = ImportStandardRowDraft {
        source_index: 99,
        source_row_index: 3,
        occurred_at: "2026-01-01 09:00:00".to_string(),
        amount_cents: 1234,
        direction: "expense".to_string(),
        transaction_type: "支出".to_string(),
        merchant: "餐厅".to_string(),
        payment_method: "招商卡".to_string(),
        description: "午餐".to_string(),
        parser_payload: json!({
            "parser_id": "abc",
            "parser_decision": {"status": "matched", "selected_parser_id": "abc"},
        }),
        standard_payload: json!({"normalized": true}),
    };
    let exact_index_row = ImportStandardRowDraft {
        source_index: 0,
        source_row_index: 4,
        ..standard_row.clone()
    };
    let sources = BTreeMap::from([(
        0,
        StagedImportSource {
            id: 100,
            version: 7,
        },
    )]);

    let values = standard_row_batch_values_from_standard_row_drafts(
        &[parser_draft.clone(), parser_draft],
        &[standard_row, exact_index_row],
        &sources,
    )
    .expect("source fallback value");

    assert_eq!(values.len(), 2);
    assert_eq!(values[0].source_id, 100);
    assert_eq!(values[0].source_row_index, 3);
    let parser_payload: Value =
        serde_json::from_str(&values[0].parser_payload).expect("parser payload json");
    let standard_payload: Value =
        serde_json::from_str(&values[0].standard_payload).expect("standard payload json");
    assert_eq!(parser_payload["parser_id"], json!("abc"));
    assert_eq!(parser_payload["parser_original_category"], json!("餐饮"));
    assert_eq!(standard_payload["normalized"], json!(true));
    assert!(parser_payload.get(OBSERVED_DEDICATED_PARSER_ID).is_none());
    assert!(parser_payload
        .get(OBSERVED_DEDICATED_SOURCE_VERSION)
        .is_none());

    let exact_payload: Value = serde_json::from_str(&values[1].parser_payload).unwrap();
    assert_eq!(exact_payload[OBSERVED_DEDICATED_PARSER_ID], "abc");
    assert_eq!(exact_payload[OBSERVED_DEDICATED_SOURCE_VERSION], 7);

    let missing = standard_row_batch_values_from_standard_row_drafts(&[], &[], &sources);
    assert_eq!(missing.expect("empty standard rows").len(), 0);
    let missing_source = standard_row_batch_values_from_standard_row_drafts(
        &[],
        &[ImportStandardRowDraft {
            source_index: 1,
            source_row_index: 0,
            occurred_at: String::new(),
            amount_cents: 0,
            direction: String::new(),
            transaction_type: String::new(),
            merchant: String::new(),
            payment_method: String::new(),
            description: String::new(),
            parser_payload: json!({}),
            standard_payload: json!({}),
        }],
        &std::collections::BTreeMap::new(),
    );
    assert!(missing_source.is_err());
}

#[test]
fn standard_row_only_writes_registered_matched_parser_witness() {
    let mut row = ImportStandardRowDraft {
        source_index: 0,
        source_row_index: 0,
        occurred_at: String::new(),
        amount_cents: 0,
        direction: "expense".to_owned(),
        transaction_type: "expense".to_owned(),
        merchant: String::new(),
        payment_method: String::new(),
        description: String::new(),
        parser_payload: Value::Null,
        standard_payload: json!({}),
    };
    for (parser_id, status, selected, expected) in [
        ("abc", "matched", Some("abc"), Some("abc")),
        ("alipay", "matched", Some("alipay"), Some("alipay")),
        ("alipay", "provided", Some("alipay"), None),
        ("abc", "no_match", Some("abc"), None),
        ("abc", "matched", Some("icbc"), None),
        ("abc", "matched", None, None),
        ("generic", "matched", Some("generic"), None),
        ("", "matched", Some(""), None),
    ] {
        row.parser_payload = json!({
            "parser_id": parser_id,
            "parser_decision": {"status": status, "selected_parser_id": selected},
            "observed_dedicated_parser_id": "abc",
            "observed_dedicated_source_version": 999,
            "observed_date_only": true,
        });
        let template = ImportParserTemplateDraft {
            parser_id: parser_id.to_owned(),
            ..ImportParserTemplateDraft::default()
        };
        let payload = parser_payload_from_standard_row(&row, Some(&template), Some(17));
        assert_eq!(payload[OBSERVED_DEDICATED_PARSER_ID].as_str(), expected);
        assert_eq!(
            payload[OBSERVED_DEDICATED_SOURCE_VERSION].as_i64(),
            expected.map(|_| 17)
        );
        if expected == Some("alipay") {
            assert_eq!(payload[OBSERVED_ALIPAY_STATEMENT], true);
            assert_eq!(payload[OBSERVED_DATE_ONLY], true);
        }
    }

    row.parser_payload = json!({
        "parser_id": "abc",
        "parser_decision": {"status": "matched", "selected_parser_id": "abc"},
    });
    let mismatched_template = ImportParserTemplateDraft {
        parser_id: "icbc".to_owned(),
        ..ImportParserTemplateDraft::default()
    };
    let mismatched = parser_payload_from_standard_row(&row, Some(&mismatched_template), Some(17));
    assert!(mismatched.get(OBSERVED_DEDICATED_PARSER_ID).is_none());
    assert!(mismatched.get(OBSERVED_DEDICATED_SOURCE_VERSION).is_none());
    let no_template = parser_payload_from_standard_row(&row, None, Some(17));
    assert_eq!(no_template[OBSERVED_DEDICATED_PARSER_ID], "abc");
    assert_eq!(no_template[OBSERVED_DEDICATED_SOURCE_VERSION], 17);
}

#[test]
fn standard_row_native_status_requires_matched_current_source() {
    let mut row = ImportStandardRowDraft {
        source_index: 0,
        source_row_index: 0,
        occurred_at: String::new(),
        amount_cents: 0,
        direction: "expense".to_owned(),
        transaction_type: "expense".to_owned(),
        merchant: String::new(),
        payment_method: String::new(),
        description: String::new(),
        parser_payload: Value::Null,
        standard_payload: json!({}),
    };
    let status = " 交易成功 ";
    for (parser_id, signal, selected, version, template_id, native, expected) in [
        (
            "alipay",
            "matched",
            Some("alipay"),
            Some(17),
            "alipay",
            json!(status),
            Some(status),
        ),
        (
            "alipay",
            "provided",
            Some("alipay"),
            Some(17),
            "alipay",
            json!(status),
            None,
        ),
        (
            "alipay",
            "no_match",
            Some("alipay"),
            Some(17),
            "alipay",
            json!(status),
            None,
        ),
        (
            "alipay",
            "matched",
            None,
            Some(17),
            "alipay",
            json!(status),
            None,
        ),
        (
            "alipay",
            "matched",
            Some("abc"),
            Some(17),
            "alipay",
            json!(status),
            None,
        ),
        (
            "generic",
            "matched",
            Some("generic"),
            Some(17),
            "generic",
            json!(status),
            None,
        ),
        (
            "alipay",
            "matched",
            Some("alipay"),
            None,
            "alipay",
            json!(status),
            None,
        ),
        (
            "alipay",
            "matched",
            Some("alipay"),
            Some(17),
            "abc",
            json!(status),
            None,
        ),
        (
            "alipay",
            "matched",
            Some("alipay"),
            Some(17),
            "alipay",
            Value::Null,
            None,
        ),
        (
            "alipay",
            "matched",
            Some("alipay"),
            Some(17),
            "alipay",
            json!(" \t"),
            None,
        ),
        (
            "alipay",
            "matched",
            Some("alipay"),
            Some(17),
            "alipay",
            json!(true),
            None,
        ),
    ] {
        row.parser_payload = json!({
            "parser_id": parser_id,
            "parser_decision": {"status": signal, "selected_parser_id": selected},
            "status": native,
            "observed_native_status": "forged",
        });
        let template = ImportParserTemplateDraft {
            parser_id: template_id.to_owned(),
            ..ImportParserTemplateDraft::default()
        };
        let payload = parser_payload_from_standard_row(&row, Some(&template), version);
        assert_eq!(payload[OBSERVED_NATIVE_STATUS].as_str(), expected);
        if expected.is_none() {
            assert!(payload.get(OBSERVED_NATIVE_STATUS).is_none());
        }
        let observed_parser_id = observed_dedicated_parser_id_from_payload(
            &payload,
            Some(parser_id),
            Some("matched"),
            17,
        );
        assert_eq!(
            observed_native_status_from_payload(&payload, observed_parser_id),
            expected
        );
        assert_eq!(observed_native_status_from_payload(&payload, None), None);
        for (joined_parser, joined_signal, joined_version) in [
            (Some(parser_id), Some("matched"), 18),
            (Some(parser_id), Some("provided"), 17),
            (Some(parser_id), None, 17),
            (Some("icbc"), Some("matched"), 17),
            (None, Some("matched"), 17),
        ] {
            let observed_parser_id = observed_dedicated_parser_id_from_payload(
                &payload,
                joined_parser,
                joined_signal,
                joined_version,
            );
            assert_eq!(
                observed_native_status_from_payload(&payload, observed_parser_id),
                None
            );
        }
    }
    for malformed in [Value::Null, json!(" \t"), json!(true)] {
        let payload = json!({"observed_native_status": malformed});
        assert_eq!(
            observed_native_status_from_payload(&payload, Some("alipay")),
            None
        );
    }
}

#[test]
fn standard_row_native_product_remark_requires_current_matched_source() {
    use bill_analyser_parsers::NativeProductRemark;

    let mut row = ImportStandardRowDraft {
        source_index: 0,
        source_row_index: 0,
        occurred_at: String::new(),
        amount_cents: 0,
        direction: "expense".to_owned(),
        transaction_type: "expense".to_owned(),
        merchant: "not native product".to_owned(),
        payment_method: String::new(),
        description: "not native remark".to_owned(),
        parser_payload: Value::Null,
        standard_payload: json!({}),
    };
    let read_current = |payload: &Value, parser_id: &str| {
        let observed = observed_dedicated_parser_id_from_payload(
            payload,
            Some(parser_id),
            Some("matched"),
            17,
        );
        observed_native_product_remark_from_payload(payload, observed)
    };
    for parser_id in ["alipay", "wechat"] {
        let template = ImportParserTemplateDraft {
            parser_id: parser_id.to_owned(),
            ..ImportParserTemplateDraft::default()
        };
        for (native, expected) in [
            (
                json!({"product": " 商品 ", "remark": " 备注 "}),
                NativeProductRemark::from_fields(" 商品 ", " 备注 "),
            ),
            (
                json!({"product": " 商品 ", "remark": " \t"}),
                NativeProductRemark::from_fields(" 商品 ", ""),
            ),
            (
                json!({"product": null, "remark": " 备注 "}),
                NativeProductRemark::from_fields("", " 备注 "),
            ),
            (json!({"product": " \t", "remark": " "}), None),
            (json!({"product": true, "remark": "备注"}), None),
            (json!({"product": "商品", "unknown": "备注"}), None),
            (json!("商品"), None),
            (Value::Null, None),
        ] {
            row.parser_payload = json!({
                "parser_id": parser_id,
                "parser_decision": {"status": "matched", "selected_parser_id": parser_id},
                "native_product_remark": native,
                "observed_native_product_remark": {"product": "forged", "remark": "forged"},
                "observed_dedicated_source_version": 999,
            });
            let payload = parser_payload_from_standard_row(&row, Some(&template), Some(17));
            assert_eq!(payload[OBSERVED_DEDICATED_SOURCE_VERSION], 17);
            assert_eq!(
                payload.get(OBSERVED_NATIVE_PRODUCT_REMARK),
                expected.as_ref().map(|value| json!(value)).as_ref()
            );
            assert_eq!(read_current(&payload, parser_id), expected);
            assert_eq!(
                observed_native_product_remark_from_payload(&payload, None),
                None
            );
            for (joined_parser, joined_signal, joined_version) in [
                (Some(parser_id), Some("matched"), 18),
                (Some(parser_id), Some("provided"), 17),
                (Some(parser_id), None, 17),
                (Some("icbc"), Some("matched"), 17),
                (None, Some("matched"), 17),
            ] {
                let observed = observed_dedicated_parser_id_from_payload(
                    &payload,
                    joined_parser,
                    joined_signal,
                    joined_version,
                );
                assert_eq!(
                    observed_native_product_remark_from_payload(&payload, observed),
                    None
                );
            }
        }
    }

    for (parser_id, signal, selected, version, template_id) in [
        ("alipay", "provided", Some("alipay"), Some(17), "alipay"),
        ("alipay", "no_match", Some("alipay"), Some(17), "alipay"),
        ("alipay", "matched", None, Some(17), "alipay"),
        ("alipay", "matched", Some("wechat"), Some(17), "alipay"),
        ("alipay", "matched", Some("alipay"), None, "alipay"),
        ("alipay", "matched", Some("alipay"), Some(17), "wechat"),
        ("generic", "matched", Some("generic"), Some(17), "generic"),
    ] {
        row.parser_payload = json!({
            "parser_id": parser_id,
            "parser_decision": {"status": signal, "selected_parser_id": selected},
            "native_product_remark": {"product": "商品", "remark": "备注"},
            "observed_native_product_remark": {"product": "forged"},
            "observed_dedicated_parser_id": parser_id,
            "observed_dedicated_source_version": 17,
        });
        let template = ImportParserTemplateDraft {
            parser_id: template_id.to_owned(),
            ..ImportParserTemplateDraft::default()
        };
        let payload = parser_payload_from_standard_row(&row, Some(&template), version);
        assert!(payload.get(OBSERVED_NATIVE_PRODUCT_REMARK).is_none());
        assert_eq!(read_current(&payload, parser_id), None);
    }
}

#[test]
fn parser_template_reads_witness_only_for_its_scoped_registered_source() {
    let abc = json!({
        "parser_id": "abc",
        "observed_dedicated_parser_id": "abc",
        "observed_dedicated_source_version": 5,
    });
    let mut mismatched = abc.clone();
    mismatched["parser_id"] = json!("icbc");
    let mut malformed = abc.clone();
    malformed[OBSERVED_DEDICATED_PARSER_ID] = json!(true);
    let generic = json!({
        "parser_id": "generic",
        "observed_dedicated_parser_id": "generic",
        "observed_dedicated_source_version": 5,
    });
    let legacy = json!({"parser_id": "abc", "observed_dedicated_parser_id": "abc"});
    let no_witness = json!({"parser_id": "abc"});
    for (payload, joined_parser_id, expected) in [
        (&abc, Some("abc"), Some("abc")),
        (&abc, None, None),
        (&abc, Some("icbc"), None),
        (&mismatched, Some("abc"), None),
        (&generic, Some("generic"), None),
        (&malformed, Some("abc"), None),
        (&legacy, Some("abc"), None),
        (&no_witness, Some("abc"), None),
    ] {
        assert_eq!(
            observed_dedicated_parser_id_from_payload(
                payload,
                joined_parser_id,
                Some("matched"),
                5,
            ),
            expected,
        );
    }
}

#[test]
fn restaged_source_does_not_inherit_a_tail_rows_dedicated_witness() {
    let tail_payload = json!({
        "parser_id": "abc",
        "observed_dedicated_parser_id": "abc",
        "observed_dedicated_source_version": 5,
    });
    for (signal, version, expected) in [
        (Some("matched"), 5, Some("abc")),
        (Some("provided"), 5, None),
        (None, 5, None),
        (Some("provided"), 6, None),
        (Some("matched"), 6, None),
    ] {
        // Both shorter restages can reuse the same source and parser IDs and
        // leave this tail row untouched; neither produced the tail row.
        assert_eq!(
            observed_dedicated_parser_id_from_payload(&tail_payload, Some("abc"), signal, version),
            expected,
        );
    }
}

#[tokio::test]
async fn confirm_selection_updates_only_changed_rows_and_handles_empty_selection(
) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(url) = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
        return Ok(());
    };
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        r#"CREATE TEMP TABLE import_preview_rows ON COMMIT DROP AS
        SELECT id, session_id, user_id, selected, 1::bigint AS version, now() AS updated_at,
               jsonb_build_object('preview_selected', selected) AS preview_payload
        FROM (VALUES (1,7,9,true),(2,7,9,true),(3,7,9,false),(4,7,9,false),
                     (5,8,9,true),(6,7,10,true)) AS rows(id, session_id, user_id, selected)"#,
    )
    .execute(&mut *tx)
    .await?;
    let query="SELECT selected, version, (preview_payload->>'preview_selected')::boolean FROM import_preview_rows ORDER BY id";
    for (ids, expected) in [
        (
            &[1_i64, 3][..],
            [
                (true, 1),
                (false, 2),
                (true, 2),
                (false, 1),
                (true, 1),
                (true, 1),
            ],
        ),
        (
            &[][..],
            [
                (false, 2),
                (false, 2),
                (false, 3),
                (false, 1),
                (true, 1),
                (true, 1),
            ],
        ),
    ] {
        for _ in 0..2 {
            set_confirm_session_selection(&mut tx, 7, 9, ids).await?;
            let rows = sqlx::query_as::<_, (bool, i64, bool)>(query)
                .fetch_all(&mut *tx)
                .await?;
            assert_eq!(
                rows,
                expected.map(|(selected, version)| (selected, version, selected))
            );
        }
    }
    tx.rollback().await?;
    Ok(())
}

#[test]
fn parser_template_batch_drafts_preserve_order_and_exact_minor_units() {
    assert!(parser_template_drafts_from_standard_bills(&[], "alipay").is_empty());

    let expense = StandardBill {
        observed_native_product_remark: None,
        observed_date_only: false,
        date: "2026-10-04 12:00:00".into(),
        amount: Money::from_cents(-1988),
        transaction_type: "支出".into(),
        description: "午餐".into(),
        source_account_id: "source-expense".into(),
        counterparty: "餐厅".into(),
        payment_method: "余额".into(),
        parser_tags: vec!["original".into(), "meal".into()],
        original_type: "消费".into(),
        original_category: "餐饮".into(),
        transaction_id: String::new(),
        merchant_id: String::new(),
        status: String::new(),
        main_category: String::new(),
        sub_category: String::new(),
    };
    let income = StandardBill {
        date: "2026-10-03 08:00:00".into(),
        amount: Money::from_cents(9_007_199_254_740_993),
        transaction_type: "收入".into(),
        description: "退款".into(),
        source_account_id: "source-income".into(),
        counterparty: "商户".into(),
        payment_method: "银行卡".into(),
        parser_tags: vec![],
        original_type: "退回".into(),
        original_category: "退款分类".into(),
        ..expense.clone()
    };

    let drafts = parser_template_drafts_from_standard_bills(&[expense, income], "alipay");
    assert_eq!(
        drafts,
        vec![
            ImportParserTemplateDraft {
                parser_date: "2026-10-04 12:00:00".into(),
                parser_amount_cents: -1988,
                parser_type: "支出".into(),
                parser_description: "午餐".into(),
                parser_id: "alipay".into(),
                parser_tags: Some(json!(["original", "meal"])),
                parser_counterparty: "餐厅".into(),
                parser_payment_method: "余额".into(),
                parser_original_type: "消费".into(),
                parser_original_category: "餐饮".into(),
                parser_account_id: "source-expense".into(),
            },
            ImportParserTemplateDraft {
                parser_date: "2026-10-03 08:00:00".into(),
                parser_amount_cents: 9_007_199_254_740_993,
                parser_type: "收入".into(),
                parser_description: "退款".into(),
                parser_id: "alipay".into(),
                parser_tags: None,
                parser_counterparty: "商户".into(),
                parser_payment_method: "银行卡".into(),
                parser_original_type: "退回".into(),
                parser_original_category: "退款分类".into(),
                parser_account_id: "source-income".into(),
            },
        ]
    );
}
