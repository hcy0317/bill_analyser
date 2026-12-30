#[cfg(test)]
mod response_payload_tests {
    use super::*;
    use bill_analyser_core::Money;
    use std::io::{self, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    #[tokio::test]
    async fn inline_parse_keeps_authentication_and_runtime_error_order() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt as _;

        let mut config = crate::config::HttpShellConfig::default()
            .with_trusted_user_header_secret("import-test-secret");
        config.postgres_url = None;
        let state = HttpAppState::new(config).unwrap();
        let app = import_runtime_router().with_state(state);
        for (path, authenticated_status) in [
            ("/api/bills/import/v2/parse", StatusCode::BAD_REQUEST),
            (
                "/api/bills/import/v2/parse_generic",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ] {
            for authenticated in [false, true] {
                let mut request = Request::post(path).header("content-type", "application/json");
                if authenticated {
                    request = request
                        .header(TRUSTED_USER_SECRET_HEADER, "import-test-secret")
                        .header("x-user-id", "1");
                }
                let request = request
                    .body(Body::from(r#"{"session_id":"r83-synthetic","bills":{}}"#))
                    .unwrap();
                let response = app.clone().oneshot(request).await.unwrap();
                let expected = if authenticated {
                    authenticated_status
                } else {
                    StatusCode::UNAUTHORIZED
                };
                assert_eq!(response.status(), expected, "{path}, authenticated={authenticated}");
            }
        }
    }

    #[tokio::test]
    async fn multipart_handler_rejects_invalid_password_utf8_without_echoing_input() {
        let state = HttpAppState::new(crate::config::HttpShellConfig::default()
            .with_trusted_user_header_secret("import-test-secret")).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(TRUSTED_USER_SECRET_HEADER, axum::http::HeaderValue::from_static("import-test-secret"));
        headers.insert("x-user-id", axum::http::HeaderValue::from_static("1"));
        let body = b"--boundary\r\nContent-Disposition: form-data; name=\"pdf_password\"\r\n\r\n\xff\r\n--boundary--\r\n";
        let response = import_parse_multipart_runtime_response(&state, &headers, "multipart/form-data; boundary=boundary", body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), json!({"success":false,"error":"PDF password must be valid UTF-8"}));
    }

    #[tokio::test]
    async fn multipart_currency_block_leaves_earlier_unmatched_file_unstaged() {
        let state = HttpAppState::new(crate::config::HttpShellConfig::default()
            .with_trusted_user_header_secret("import-test-secret")).unwrap();
        let user = UserId::new(9227).unwrap();
        let session = generate_import_session_id();
        let temp = temp_import_root().join(import_temp_user_component(user)).join(&session);
        let mut headers = HeaderMap::new();
        headers.insert(TRUSTED_USER_SECRET_HEADER, axum::http::HeaderValue::from_static("import-test-secret"));
        headers.insert("x-user-id", axum::http::HeaderValue::from_static("9227"));
        let mut body = format!("--boundary\r\nContent-Disposition: form-data; name=\"session_id\"\r\n\r\n{session}\r\n--boundary\r\nContent-Disposition: form-data; name=\"parser_id\"\r\n\r\ngeneric\r\n").into_bytes();
        body.extend_from_slice(b"--boundary\r\nContent-Disposition: form-data; name=\"files\"; filename=\"first.csv\"\r\n\r\ndate,amount\n2026-01-02,-1.00\r\n");
        body.extend_from_slice(b"--boundary\r\nContent-Disposition: form-data; name=\"files\"; filename=\"statement.txt\"\r\n\r\n");
        let text = "中国银行信用卡账单(2026年01月)\n交易日,银行记账日,卡号后四位,交易描述,存入,支出,币种\n2026-01-02,2026-01-03,,合成外币,,1.23,USD";
        let (encoded, _, failed) = encoding_rs::GBK.encode(text);
        assert!(!failed);
        body.extend_from_slice(&encoded);
        body.extend_from_slice(b"\r\n--boundary--\r\n");
        let response = import_parse_multipart_runtime_response(&state, &headers, "multipart/form-data; boundary=boundary", &body).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bytes = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
        let error: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(error["success"], false);
        assert_eq!(error["code"], "statement_unsupported_currency");
        assert!(!temp.exists());
    }

    #[tokio::test]
    async fn multipart_pdf_password_reaches_encrypted_statement_parser_unchanged() {
        // Synthetic ICBC pages generated by tests/backend/parsers/pdf_support.rs:
        // pdf(&[sparse_statement()], false, Some(password)). No personal data.
        let fixtures = include_str!("../../../../tests/backend/http/fixtures/pdf_passwords.hex");
        for (hex, password) in fixtures.lines().zip([" fixture-pass ", "   "]) {
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect::<Vec<_>>();
            for name in ["pdf_password", "pdfPassword"] {
                for supplied in [Some(password), None, Some(""), Some("wrong")] {
                    let mut body = Vec::new();
                    if let Some(value) = supplied {
                        body.extend_from_slice(format!("--boundary\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
                    }
                    body.extend_from_slice(b"--boundary\r\nContent-Disposition: form-data; name=\"files\"; filename=\"synthetic.pdf\"\r\nContent-Type: application/pdf\r\n\r\n");
                    body.extend_from_slice(&bytes);
                    body.extend_from_slice(b"\r\n--boundary--\r\n");
                    let form =
                        parse_multipart_form_data("multipart/form-data; boundary=boundary", &body)
                            .unwrap();
                    let extracted = form.pdf_password().unwrap();
                    let parts = form.into_file_parts();
                    assert_eq!(parts[0].body, bytes);
                    let results =
                        parse_multipart_import_files_bounded(parts, "auto", extracted.as_deref())
                            .await
                            .unwrap();
                    if supplied == Some(password) {
                        let parsed = results[0].parsed.as_ref().unwrap();
                        assert_eq!(parsed.bills.len(), 4);
                        assert_eq!(parsed.bills[0].amount.to_cents(), -1000);
                    } else {
                        assert_eq!(
                            results[0].decision.error_code(),
                            Some("pdf_password_required")
                        );
                        assert!(results[0].parsed.is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn multipart_pdf_password_preserves_opaque_utf8_and_aliases() {
        for name in ["pdf_password", "pdfPassword"] {
            for password in [" fixture-pass ", "   ", "", "\u{feff}测试 "] {
                let body = format!("--boundary\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{password}\r\n--boundary--\r\n");
                let form = parse_multipart_form_data(
                    "multipart/form-data; boundary=boundary",
                    body.as_bytes(),
                )
                .unwrap();
                assert_eq!(
                    form.pdf_password().unwrap(),
                    (!password.is_empty()).then(|| password.to_string())
                );
                assert_eq!(
                    form.text_value(&[name]),
                    (!password.trim_start_matches('\u{feff}').trim().is_empty())
                        .then(|| password.trim_start_matches('\u{feff}').trim().to_string())
                );
            }
        }
        assert_eq!(MultipartForm::default().pdf_password().unwrap(), None);
        let invalid = MultipartForm {
            parts: vec![MultipartPart {
                name: "pdf_password".into(),
                filename: None,
                content_type: None,
                body: vec![0xff],
            }],
        };
        let error = invalid.pdf_password().unwrap_err();
        assert_eq!(error.status_code, 400);
        assert_eq!(error.body["error"], "PDF password must be valid UTF-8");
    }

    #[test]
    fn import_response_contract_keeps_error_message_and_status_envelopes() {
        let missing_session_id = import_v2_error_response(400, "Missing session_id");
        assert_eq!(missing_session_id.status_code, 400);
        assert_eq!(
            missing_session_id.body,
            json!({"success": false, "error": "Missing session_id"})
        );
        assert_eq!(
            import_v2_error_response(400, "Invalid request").body,
            json!({"success": false, "error": "Invalid request"})
        );
        assert_eq!(
            preview_state_conflict_response().body,
            json!({"success": false, "error": "Preview state changed, please refresh"})
        );
        assert_eq!(preview_state_conflict_response().status_code, 409);
        assert_eq!(import_session_not_found_response().status_code, 404);
        assert_eq!(
            import_session_cancel_missing_response().body,
            json!({"success": false, "message": "Session not found"})
        );
        assert_eq!(
            import_session_cancel_success_response().body,
            json!({"success": true, "message": "Session cleared"})
        );

        let invalid_status = route_response(import_v2_error_response(99, "invalid status"));
        assert_eq!(invalid_status.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn import_stage_response_contract_keeps_typed_data_envelopes() {
        let parse = import_stage_parse_success(ImportStageParseData {
            session_id: "sess-parse".to_string(),
            parsed_count: 2,
            files: vec![json!({"file": "a.csv", "success": true})],
            unmatched_files: vec![json!({"file": "unknown.csv"})],
            errors: vec![],
        });
        assert_eq!(parse.body["data"]["parsed_count"], 2);
        assert_eq!(
            parse.body["data"]["unmatched_files"][0]["file"],
            "unknown.csv"
        );

        let dedup = import_stage_dedup_success(ImportStageDedupData {
            session_id: "sess-preview".to_string(),
            preview: vec![json!({"id": 1})],
            preview_included: true,
            total: 2,
            after_dedup: 1,
            dedup_stats: json!({"removed": 1}),
            match_stats: json!({"transfer": 0}),
        });
        assert_eq!(dedup.body["data"]["preview_included"], true);
        assert_eq!(dedup.body["data"]["dedup_stats"]["removed"], 1);

        let confirm = import_stage_confirm_success(ImportStageConfirmData {
            imported_count: 1,
            skipped_count: 1,
            errors: vec!["duplicate".to_string()],
        });
        assert_eq!(confirm.body["data"]["imported_count"], 1);
        assert_eq!(confirm.body["data"]["errors"][0], "duplicate");
    }

    #[test]
    fn import_success_response_contract_keeps_session_and_preview_keys() {
        let session = ImportSessionSummary {
            session_id: "sess-1".to_string(),
            session_version: 7,
            status: "previewing".to_string(),
            created_at: "2026-05-01 08:00:00".to_string(),
            parsed_count: 3,
            preview_count: 2,
            file_paths: json!("a.csv"),
        };
        let response = import_session_success(session);
        assert_eq!(response.status_code, 200);
        assert_eq!(response.body["data"]["session_id"], "sess-1");
        assert_eq!(response.body["data"]["session_version"], 7);
        assert_eq!(response.body["data"]["preview_count"], 2);
        assert_eq!(response.body["data"]["file_paths"], "a.csv");

        let page = import_preview_page_success(ImportPreviewPageData {
            preview: vec![json!({"id": 1})],
            total: 1,
            page: 1,
            page_size: 50,
            query: Some(json!({"page": 1, "page_size": 50})),
            metadata: Some(json!({"counts": {"total": 1}})),
        });
        assert_eq!(
            page.body,
            json!({
                "success": true,
                "data": {
                    "preview": [{"id": 1}],
                    "total": 1,
                    "page": 1,
                    "page_size": 50,
                    "query": {"page": 1, "page_size": 50},
                    "metadata": {"counts": {"total": 1}}
                }
            })
        );

        let preview_value = json!({"id": 1, "preview_type": "expense"});
        let index_item = build_import_preview_filter_index_item(
            preview_value.as_object().expect("preview object"),
            &BTreeMap::<i64, CategoryLookup>::new(),
            &BTreeMap::<i64, AccountLookup>::new(),
        );
        let index = import_preview_index_success(ImportPreviewIndexData {
            items: vec![index_item],
            total: 1,
        });
        assert_eq!(index.body["data"]["items"][0]["id"], 1);
        assert_eq!(index.body["data"]["total"], 1);
    }

    #[test]
    fn request_budget_rejects_aggregate_materialized_bill_output() {
        let bill = StandardBill {
            observed_date_only: false,
            observed_native_product_remark: None,
            date: "2026-07-18 00:00:00".to_string(),
            amount: Money::ZERO,
            transaction_type: "支出".to_string(),
            description: "x".repeat(256),
            source_account_id: String::new(),
            counterparty: String::new(),
            payment_method: String::new(),
            parser_tags: vec!["tag".to_string()],
            original_type: String::new(),
            original_category: String::new(),
            transaction_id: String::new(),
            merchant_id: String::new(),
            status: String::new(),
            main_category: String::new(),
            sub_category: String::new(),
        };
        let one_bill_bytes = standard_bill_materialized_bytes(&bill);
        let mut budget = ImportParseRequestBudget::new(one_bill_bytes);

        budget.consume_bills(std::slice::from_ref(&bill)).expect("first bill fits");
        let error = budget.consume_bills(&[bill]).expect_err("aggregate output must be bounded");

        assert_eq!(error.status_code, 413);
        assert_eq!(
            error.body.get("error").and_then(Value::as_str),
            Some("Import parser request exceeds the materialized output limit")
        );
    }

    #[test]
    fn request_budget_counts_native_product_remark_bytes() {
        use bill_analyser_parsers::NativeProductRemark;

        let mut bill = StandardBill::from_json_value(&json!({}));
        let baseline = standard_bill_materialized_bytes(&bill);
        let mut budget = ImportParseRequestBudget::new(baseline);
        budget.consume_bills(std::slice::from_ref(&bill)).expect("no witness fits baseline");

        for (product, remark) in [("商品", ""), ("", "备忘"), ("商品", "备忘")] {
            bill.observed_native_product_remark = NativeProductRemark::from_fields(product, remark);
            assert_eq!(
                standard_bill_materialized_bytes(&bill),
                baseline + product.len() + remark.len()
            );
            let mut budget = ImportParseRequestBudget::new(baseline);
            let error = budget.consume_bills(std::slice::from_ref(&bill))
                .expect_err("native evidence exceeds prior budget");
            assert_eq!(error.status_code, 413);
        }
    }

    #[test]
    fn stage1_response_exposes_component_server_timing() {
        let mut response = route_response(import_v2_data_response(json!({})));
        attach_import_parse_server_timing(
            &mut response,
            ImportParseServerTiming {
                multipart_ms: 12,
                parser_ms: 34,
                staging_ms: 56,
                total_ms: 78,
            },
        );

        assert_eq!(
            response
                .headers()
                .get("server-timing")
                .and_then(|value| value.to_str().ok()),
            Some("multipart;dur=12, parser;dur=34, staging;dur=56, total;dur=78")
        );
    }

    async fn stage1_postgres_fixture() -> (HttpAppState, PostgresRepositoryRuntime, UserId, HeaderMap)
    {
        let postgres_url = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")
            .expect("BILL_ANALYSER_TEST_POSTGRES_URL is required for the staging response test");
        let state = HttpAppState::new(
            crate::config::HttpShellConfig::default()
                .with_postgres_url(postgres_url)
                .expect("test postgres URL")
                .with_trusted_user_header_secret("import-test-secret"),
        )
        .expect("test state");
        let runtime = state
            .open_postgres_repository_runtime("stage1-response-test")
            .expect("postgres runtime");
        bill_analyser_db::run_postgres_migrations(runtime.pool())
            .await
            .expect("postgres migrations");
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let username = format!("stage1-response-{}-{nonce}", std::process::id());
        let user_id: i64 = sqlx::query_scalar(
            "INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id",
        )
        .bind(&username)
        .bind(format!("{username}@example.test"))
        .fetch_one(runtime.pool())
        .await
        .expect("insert test user");
        let mut headers = HeaderMap::new();
        headers.insert(
            TRUSTED_USER_SECRET_HEADER,
            axum::http::HeaderValue::from_static("import-test-secret"),
        );
        headers.insert(
            "x-user-id",
            axum::http::HeaderValue::from_str(&user_id.to_string()).expect("user header"),
        );
        let user = UserId::new(u64::try_from(user_id).expect("positive test user id"))
            .expect("valid test user id");
        (state, runtime, user, headers)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stage1_json_runtime_response_attaches_server_timing_after_staging() {
        use axum::http::{header::CONTENT_TYPE, HeaderValue};
        use bill_analyser_db::{get_import_sources_by_session, get_parser_templates_by_session};

        let (state, runtime, user, mut headers) = stage1_postgres_fixture().await;
        let session_id = generate_import_session_id();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let payload = json!({
            "session_id": session_id,
            "parser_id": "abc",
            "bills": [{
                "date": "2026-08-15 12:00:00",
                "amount": "12.34",
                "transaction_type": "支出",
                "description": "stage1 timing contract",
                "status": "交易成功",
                "observed_native_status": "交易成功",
                "native_product_remark": {"product": "forged product", "remark": "forged remark"},
                "observed_native_product_remark": {"product": "forged observed product", "remark": "forged observed remark"},
                "parser_decision": {"status": "matched", "selected_parser_id": "abc"}
            }]
        });
        let response =
            import_parse_runtime_handler(State(state), headers, Bytes::from(payload.to_string()))
                .await;

        let pool = runtime.pool();
        let sources = get_import_sources_by_session(pool, &session_id, user);
        let rows = get_import_standard_rows_by_session(pool, &session_id, user);
        let templates = get_parser_templates_by_session(pool, &session_id, user);
        let session_cleanup = clear_session_data(pool, &session_id, user);
        let user_cleanup = sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(i64::try_from(user.get()).expect("test user id came from PostgreSQL"))
            .execute(pool)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(session_cleanup.expect("clear owned session").session_count, 1);
        assert_eq!(user_cleanup.expect("remove test user").rows_affected(), 1);

        let sources = sources.expect("read owned sources");
        let rows = rows.expect("read owned standard rows");
        assert_eq!(sources.len(), 1);
        assert_eq!(rows.len(), 1);
        let source = &sources[0];
        let row = &rows[0];
        assert_eq!(source.parser_id, "abc");
        assert_eq!(source.parser_signal, "provided");
        assert_eq!(source.metadata["parser_decision"]["status"], "provided");
        assert_eq!(
            source.metadata["parser_decision"]["selected_parser_id"],
            "abc"
        );
        assert_eq!(row.source_id, source.id);
        assert_eq!(row.parser_payload["parser_id"], "abc");
        for key in [
            "observed_dedicated_parser_id",
            "observed_dedicated_source_version",
            "observed_native_status",
            "native_product_remark",
            "observed_native_product_remark",
        ] {
            assert!(row.parser_payload.get(key).is_none(), "unexpected {key}");
        }

        assert_eq!(row.standard_payload["status"], "交易成功");
        let templates = templates.expect("read owned templates");
        assert_eq!(templates.len(), 1);
        assert!(templates[0].observed_native_status.is_none());
        assert!(templates[0].observed_native_product_remark.is_none());
        for key in ["native_product_remark", "observed_native_product_remark"] {
            assert!(row.standard_payload.get(key).is_none(), "unexpected {key}");
        }

        let timing = response
            .headers()
            .get("server-timing")
            .and_then(|value| value.to_str().ok())
            .expect("stage1 server timing header");
        for metric in ["multipart", "parser", "staging", "total"] {
            assert!(
                timing
                    .split(',')
                    .any(|entry| entry.trim().starts_with(&format!("{metric};dur="))),
                "missing {metric} metric in {timing}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn multipart_native_status_survives_staging_without_becoming_wire_authority() {
        use axum::http::{header::CONTENT_TYPE, HeaderValue};
        use bill_analyser_db::get_parser_templates_by_session;

        const BOUNDARY: &str = "stage1-native-status";
        const SAMPLE: &[u8] =
            include_bytes!("../../../../tests/fixtures/import_samples/alipay_statement_sample.csv");
        let (state, runtime, user, mut headers) = stage1_postgres_fixture().await;
        let session_id = generate_import_session_id();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&format!("multipart/form-data; boundary={BOUNDARY}")).unwrap(),
        );
        let mut multipart = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"session_id\"\r\n\r\n{session_id}\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"alipay_statement_sample.csv\"\r\nContent-Type: text/csv\r\n\r\n"
        )
        .into_bytes();
        multipart.extend_from_slice(SAMPLE);
        write!(multipart, "\r\n--{BOUNDARY}--\r\n").unwrap();

        let response =
            import_parse_runtime_handler(State(state), headers, Bytes::from(multipart)).await;
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("stage1 response body");
        let response: Value = serde_json::from_slice(&bytes).expect("stage1 JSON");
        let pool = runtime.pool();
        let rows = get_import_standard_rows_by_session(pool, &session_id, user);
        let templates = get_parser_templates_by_session(pool, &session_id, user);
        let session_cleanup = clear_session_data(pool, &session_id, user);
        let user_cleanup = sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(i64::try_from(user.get()).expect("test user id came from PostgreSQL"))
            .execute(pool)
            .await;

        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(
            session_cleanup.expect("clear owned session").session_count,
            1
        );
        assert_eq!(user_cleanup.expect("remove test user").rows_affected(), 1);
        assert_eq!(response["data"]["parsed_count"], 6);
        let file = &response["data"]["files"][0];
        assert_eq!(file["parser_id"], "alipay");
        assert_eq!(file["parser_decision"]["status"], "matched");
        assert!(file.get("observed_native_status").is_none());

        let rows = rows.expect("read owned standard rows");
        let templates = templates.expect("read owned templates");
        assert_eq!(rows.len(), 6);
        assert_eq!(templates.len(), 6);
        for row in rows {
            assert_eq!(row.parser_payload["observed_native_status"], "交易成功");
            assert_eq!(row.standard_payload["status"], "交易成功");
            let template = templates
                .iter()
                .find(|template| template.id == row.id)
                .expect("template for staged row");
            assert_eq!(
                template.observed_dedicated_parser_id.as_deref(),
                Some("alipay")
            );
            assert_eq!(template.observed_native_status.as_deref(), Some("交易成功"));
            let wire = serde_json::to_value(template).expect("serialize template");
            assert!(wire.get("observed_native_status").is_none());
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn multipart_native_product_remark_survives_staging_without_becoming_wire_authority() {
        use axum::http::{header::CONTENT_TYPE, HeaderValue};
        use bill_analyser_db::get_parser_templates_by_session;

        const BOUNDARY: &str = "stage1-native-product-remark";
        const SAMPLE: &str = concat!(
            "支付宝交易记录明细查询\n",
            "交易时间,交易分类,交易对方,对方账号,商品说明,收/支,金额,收/付款方式,交易状态,交易订单号,商家订单号,备注\n",
            "2026-01-02 03:04:05,商户消费,测试商户,/,独立商品,支出,12.34,余额,交易成功,R211-SYNTHETIC-TXN,,独立备注\n",
        );
        let (state, runtime, user, mut headers) = stage1_postgres_fixture().await;
        let session_id = generate_import_session_id();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&format!("multipart/form-data; boundary={BOUNDARY}")).unwrap(),
        );
        let mut multipart = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"session_id\"\r\n\r\n{session_id}\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"alipay_statement_sample.csv\"\r\nContent-Type: text/csv\r\n\r\n"
        )
        .into_bytes();
        multipart.extend_from_slice(SAMPLE.as_bytes());
        write!(multipart, "\r\n--{BOUNDARY}--\r\n").unwrap();

        let response = import_parse_runtime_handler(State(state), headers, Bytes::from(multipart)).await;
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("stage1 response body");
        let response: Value = serde_json::from_slice(&bytes).expect("stage1 JSON");
        let pool = runtime.pool();
        let rows = get_import_standard_rows_by_session(pool, &session_id, user);
        let templates = get_parser_templates_by_session(pool, &session_id, user);
        let session_cleanup = clear_session_data(pool, &session_id, user);
        let user_cleanup = sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(i64::try_from(user.get()).expect("test user id came from PostgreSQL"))
            .execute(pool)
            .await;

        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(session_cleanup.expect("clear owned session").session_count, 1);
        assert_eq!(user_cleanup.expect("remove test user").rows_affected(), 1);
        assert_eq!(response["data"]["parsed_count"], 1);
        let file = &response["data"]["files"][0];
        assert_eq!(file["parser_id"], "alipay");
        assert_eq!(file["parser_decision"]["status"], "matched");
        for key in ["native_product_remark", "observed_native_product_remark"] {
            assert!(file.get(key).is_none());
        }

        let rows = rows.expect("read owned standard rows");
        let templates = templates.expect("read owned templates");
        assert_eq!(rows.len(), 1);
        assert_eq!(templates.len(), 1);
        for row in rows {
            assert_eq!(
                row.parser_payload["observed_native_product_remark"],
                json!({"product": "独立商品", "remark": "独立备注"})
            );
            assert_eq!(row.parser_payload["observed_native_status"], "交易成功");
            assert_eq!(
                row.standard_payload["description"],
                "独立商品 | 测试商户 | 独立备注 | 余额 | 商户消费 | 支出"
            );
            assert_eq!(row.standard_payload["status"], "交易成功");
            let template = templates
                .iter()
                .find(|template| template.id == row.id)
                .expect("template for staged row");
            assert_eq!(template.observed_dedicated_parser_id.as_deref(), Some("alipay"));
            assert_eq!(template.observed_native_status.as_deref(), Some("交易成功"));
            let wire = serde_json::to_value(template).expect("serialize template");
            let native = template
                .observed_native_product_remark
                .as_ref()
                .expect("trusted native observation");
            assert_eq!(native.product.as_deref(), Some("独立商品"));
            assert_eq!(native.remark.as_deref(), Some("独立备注"));
            assert_eq!(
                template.parser_description,
                "独立商品 | 测试商户 | 独立备注 | 余额 | 商户消费 | 支出"
            );
            for key in ["native_product_remark", "observed_native_product_remark"] {
                assert!(wire.get(key).is_none());
                assert!(row.standard_payload.get(key).is_none());
            }
        }
    }

    const ABC_STATEMENT_SAMPLE: &[u8] =
        include_bytes!("../../../../tests/fixtures/import_samples/abc_statement_sample.csv");

    #[test]
    fn matched_multipart_row_drafts_only_keep_the_two_witness_fields() {
        let result = parse_multipart_import_file(ImportMultipartFileParseInput {
            index: 0,
            original_name: "abc_statement_sample.csv".to_string(),
            body: ABC_STATEMENT_SAMPLE.to_vec(),
            requested_parser: "auto".to_string(),
            pdf_password: None,
        });
        let parsed = result.parsed.expect("dedicated ABC parse");
        assert_eq!(parsed.parser_id, "abc");
        assert!(!observed_dedicated_match(&result.decision, "alipay"));
        let rows = parsed_standard_bills_from_standard_bills(
            parsed.bills,
            &parsed.parser_id,
            0,
            observed_dedicated_match(&result.decision, &parsed.parser_id),
        )
        .collect::<Vec<_>>();
        let drafts = import_standard_row_drafts_from_parsed_bills(&rows);

        assert_eq!(drafts.len(), 2);
        for draft in drafts {
            assert_eq!(draft.parser_payload["parser_id"], "abc");
            assert_eq!(
                draft.parser_payload["parser_decision"],
                json!({"status": "matched", "selected_parser_id": "abc"})
            );
        }
    }

    #[tokio::test]
    async fn bounded_multipart_parse_preserves_order_and_defaults_missing_filename() {
        let body = ABC_STATEMENT_SAMPLE.to_vec();
        let file_parts = vec![
            MultipartPart {
                name: "files".to_string(),
                filename: Some("abc_statement_sample.csv".to_string()),
                content_type: None,
                body: body.clone(),
            },
            MultipartPart {
                name: "file".to_string(),
                filename: None,
                content_type: None,
                body,
            },
        ];

        let results = parse_multipart_import_files_bounded(file_parts, "auto", None)
            .await
            .expect("bounded multipart parsing");

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].index, 0);
        assert_eq!(results[1].index, 1);
        assert_eq!(results[0].original_name, "abc_statement_sample.csv");
        assert_eq!(results[1].original_name, "import-file.csv");
        assert!(results[0].parsed.is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn multipart_staging_preserves_dedicated_row_indices_across_a_no_match() {
        use axum::http::{header::CONTENT_TYPE, HeaderValue};
        use bill_analyser_db::get_import_sources_by_session;

        const BOUNDARY: &str = "stage1-mixed-source-order";
        const GENERIC_SAMPLE: &[u8] = include_bytes!(
            "../../../../tests/fixtures/import_samples/generic_statement_sample.csv"
        );
        const ALIPAY_SAMPLE: &[u8] =
            include_bytes!("../../../../tests/fixtures/import_samples/alipay_statement_sample.csv");
        let uploads = [
            ("abc_statement_sample.csv", ABC_STATEMENT_SAMPLE),
            ("generic_statement_sample.csv", GENERIC_SAMPLE),
            ("alipay_statement_sample.csv", ALIPAY_SAMPLE),
        ];
        let (state, runtime, user, mut headers) = stage1_postgres_fixture().await;
        let session_id = generate_import_session_id();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&format!("multipart/form-data; boundary={BOUNDARY}")).unwrap(),
        );
        let mut multipart = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"session_id\"\r\n\r\n{session_id}\r\n"
        )
        .into_bytes();
        for (name, bytes) in uploads {
            write!(
                multipart,
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\nContent-Type: text/csv\r\n\r\n"
            )
            .unwrap();
            multipart.extend_from_slice(bytes);
            multipart.extend_from_slice(b"\r\n");
        }
        write!(multipart, "--{BOUNDARY}--\r\n").unwrap();

        let response =
            import_parse_runtime_handler(State(state), headers, Bytes::from(multipart)).await;
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("stage1 response body");
        let response: Value = serde_json::from_slice(&bytes).expect("stage1 JSON");
        let data = &response["data"];
        let pool = runtime.pool();
        let sources = get_import_sources_by_session(pool, &session_id, user);
        let rows = get_import_standard_rows_by_session(pool, &session_id, user);
        let mapping_bytes = data["unmatched_files"][0]["temp_path"]
            .as_str()
            .and_then(|path| validate_import_temp_path(path, user, Some(&session_id)).ok())
            .and_then(|path| fs::read(path).ok());

        // Clean only this new test user's session and temp files before checking the snapshot.
        let temp_user_dir = temp_import_root().join(import_temp_user_component(user));
        let temp_cleanup = fs::remove_dir_all(temp_user_dir.join(&session_id));
        let _ = fs::remove_dir(&temp_user_dir);
        let session_cleanup = clear_session_data(pool, &session_id, user);
        let user_cleanup = sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(i64::try_from(user.get()).expect("test user id came from PostgreSQL"))
            .execute(pool)
            .await;

        assert_eq!(status, StatusCode::OK, "{response}");
        temp_cleanup.expect("remove owned temp files");
        assert_eq!(session_cleanup.expect("clear owned session").session_count, 1);
        assert_eq!(user_cleanup.expect("remove test user").rows_affected(), 1);
        assert_eq!(data["session_id"], session_id);
        assert_eq!(data["parsed_count"], 8);
        assert_eq!(mapping_bytes.as_deref(), Some(GENERIC_SAMPLE));
        let matched = data["files"].as_array().expect("matched files");
        let unmatched = data["unmatched_files"].as_array().expect("unmatched files");
        assert_eq!(matched.len(), 2);
        assert_eq!(unmatched.len(), 1);

        let sources = sources.expect("read owned sources");
        let rows = rows.expect("read owned standard rows");
        assert_eq!(sources.len(), 3);
        let mut rows = rows.iter();
        let expected: [(&Value, &str, &[i64]); 3] = [
            (&matched[0], "abc", &[-1_860, 20_000]),
            (&unmatched[0], "rust-import", &[]),
            (&matched[1], "alipay", &[22, -1_500, -1_500, -1_000, 1_000, 1_500]),
        ];
        for (index, (file, parser, cents)) in expected.into_iter().enumerate() {
            let source = &sources[index];
            let decision = &file["parser_decision"];
            let filename = uploads[index].0;
            assert_eq!(source.source_index, index as i64, "{filename}");
            assert_eq!(source.original_file_name, filename);
            assert_eq!(file["filename"], filename);
            assert_eq!(source.parser_id, parser, "{filename}");
            assert_eq!(file["parser_id"], parser, "{filename}");
            assert_eq!(&source.metadata["parser_decision"], decision, "{filename}");
            assert_eq!(decision["requested_parser"], "auto", "{filename}");
            let (signal, confidence) = if cents.is_empty() {
                assert!(decision["selected_parser_id"].is_null());
                assert_eq!(decision["candidates"], json!([]));
                ("no_match", 0.0)
            } else {
                assert_eq!(decision["selected_parser_id"], parser);
                assert_eq!(file["parsed_count"], cents.len());
                let candidates = decision["candidates"].as_array().expect("parser candidates");
                assert_eq!(candidates.len(), 1);
                assert_eq!(candidates[0]["parser_id"], parser);
                assert_eq!(candidates[0]["confidence"].as_f64(), Some(1.0));
                ("matched", 1.0)
            };
            assert_eq!(source.parser_signal, signal);
            assert_eq!(decision["status"], signal);
            assert_eq!(source.parser_confidence, confidence);
            for (row_index, &amount_cents) in cents.iter().enumerate() {
                let row = rows.next().expect("staged dedicated row");
                assert_eq!(row.source_id, source.id, "{filename}, row {row_index}");
                assert_eq!(row.source_index, index as i64);
                assert_eq!(row.source_row_index, row_index as i64);
                assert_eq!(row.parser_id, parser);
                assert_eq!(row.parser_payload["parser_id"], decision["selected_parser_id"]);
                assert_eq!(
                    row.parser_payload["observed_dedicated_parser_id"],
                    decision["selected_parser_id"],
                    "{filename}, row {row_index}"
                );
                assert!(
                    row.parser_payload["observed_dedicated_source_version"]
                        .as_i64()
                        .is_some_and(|generation| generation > 0),
                    "{filename}, row {row_index}"
                );
                assert!(row.parser_payload.get("parser_decision").is_none());
                assert_eq!(row.amount_cents, amount_cents);
            }
        }
        assert!(rows.next().is_none(), "no rows from the unmatched file");
    }

    #[test]
    fn unmatched_payload_maps_malformed_binary_xls_to_invalid_spreadsheet() {
        let result = parse_multipart_import_file(ImportMultipartFileParseInput {
            index: 0,
            original_name: "legacy.xls".to_string(),
            body: b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec(),
            requested_parser: "auto".to_string(),
            pdf_password: None,
        });
        let parser_decision = parser_decision_json(&result.decision);
        let payload = unmatched_import_file_payload(
            &result.original_name,
            "user-1/session/file.xls",
            "rust-import",
            &result.decision,
            &parser_decision,
        );

        assert_eq!(payload["parser_decision"], parser_decision);
        assert_eq!(
            payload.get("error_code").and_then(Value::as_str),
            Some("invalid_spreadsheet")
        );
        assert_eq!(
            payload.get("errorCode").and_then(Value::as_str),
            Some("invalid_spreadsheet")
        );
        assert!(payload.get("reason").and_then(Value::as_str).is_some());
    }

    #[test]
    fn stage1_auto_rejects_hostile_xlsx_before_dedicated_parser_materialization() {
        let result = parse_multipart_import_file(ImportMultipartFileParseInput {
            index: 0,
            original_name: "far-reference.xlsx".to_string(),
            body: hostile_far_reference_xlsx(),
            requested_parser: "auto".to_string(),
            pdf_password: None,
        });

        assert!(result.parsed.is_none());
        assert_eq!(result.decision.status, "no_match");
        assert_eq!(
            result.decision.reason,
            "Import preview worksheet cell reference exceeds the row or column limit"
        );
    }

    fn hostile_far_reference_xlsx() -> Vec<u8> {
        let cursor = io::Cursor::new(Vec::new());
        let mut writer = ZipWriter::new(cursor);
        let options = SimpleFileOptions::default();
        for (name, contents) in [
            ("[Content_Types].xml", "<Types/>"),
            (
                "xl/workbook.xml",
                r#"<workbook><sheets><sheet name="Sheet1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><dimension ref="A1:A1"/><sheetData><row r="1"><c r="XFD1048576"><v>1</v></c></row></sheetData></worksheet>"#,
            ),
        ] {
            writer.start_file(name, options).expect("start XLSX entry");
            writer
                .write_all(contents.as_bytes())
                .expect("write XLSX entry");
        }
        writer.finish().expect("finish XLSX").into_inner()
    }
}
