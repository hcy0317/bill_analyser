mod bocom_upload_fixture {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/backend/parsers/bocom_credit_fixture.rs"
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn bocom_credit_html_upload_stages_two_postings_without_booking() {
    bocom_stages_postings("statement.html", bocom_upload_fixture::mixed()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bocom_credit_eml_upload_stages_two_postings_without_booking() {
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bocom_upload_fixture::mixed());
    let lines = encoded
        .as_bytes()
        .chunks(76)
        .map(|s| std::str::from_utf8(s).unwrap())
        .collect::<Vec<_>>()
        .join("\r\n");
    bocom_stages_postings("statement.eml", bocom_upload_fixture::eml(&lines, "base64")).await;
}

async fn bocom_stages_postings(filename: &str, content: String) {
    let (state, user_id, base) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let session = format!("{base}-bocom");
    let runtime = state
        .open_postgres_repository_runtime("bocom-stage1")
        .unwrap();
    let (status, body) = recognized_empty_statement_upload(
        &state,
        user_id,
        &session,
        &[(filename, content.as_bytes())],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let data = &body["data"];
    assert_eq!(data["parsed_count"], 2);
    assert_eq!(data["unmatched_files"], json!([]));
    let [file] = data["files"].as_array().unwrap().as_slice() else {
        panic!("expected one matched source: {body}");
    };
    assert_eq!(file["parser_decision"]["status"], "matched");
    assert_eq!(file["parser_id"], "bocom_credit");
    assert_eq!(file["filename"], filename);
    let sources: Vec<String> = sqlx::query_scalar("SELECT src.original_file_name FROM import_sources src JOIN import_sessions s ON s.id=src.session_id WHERE s.user_id=$1 AND s.session_key=$2")
        .bind(user_id).bind(&session).fetch_all(runtime.pool()).await.unwrap();
    assert_eq!(sources, [filename]);
    let rows = sqlx::query_as::<_, (String, i64, String, String, bool)>(
        r#"SELECT src.parser_id, r.amount_cents, r.transaction_type, r.standard_payload->>'date',
                  (r.parser_payload->>'observed_date_only')::boolean
           FROM import_standard_rows r JOIN import_sources src ON src.id=r.source_id
           JOIN import_sessions s ON s.id=r.session_id WHERE s.user_id=$1 AND s.session_key=$2
           ORDER BY r.amount_cents"#,
    )
    .bind(user_id)
    .bind(&session)
    .fetch_all(runtime.pool())
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            (
                "bocom_credit".into(),
                -8736,
                "expense".into(),
                "2044-03-02 00:00:00".into(),
                true
            ),
            (
                "bocom_credit".into(),
                1243,
                "refund".into(),
                "2044-02-29 00:00:00".into(),
                true
            ),
        ]
    );
    let booked: i64 = sqlx::query_scalar("SELECT count(*) FROM bills WHERE user_id=$1")
        .bind(user_id)
        .fetch_one(runtime.pool())
        .await
        .unwrap();
    assert_eq!(booked, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn bocom_credit_html_rejections_leave_no_session_or_generic_file() {
    let (state, user_id, base) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let runtime = state
        .open_postgres_repository_runtime("bocom-stage1-rejected")
        .unwrap();
    let clean = bocom_upload_fixture::mixed();
    // Remove padding ambiguity: the first rogue '=' is inside otherwise valid encoded HTML.
    use base64::Engine as _;
    let mut bad_encoding = base64::engine::general_purpose::STANDARD.encode(&clean);
    bad_encoding.insert(4, '=');
    for (case, filename, content, code) in [
        (
            "unknown",
            "statement.html",
            "<html><body>合成普通页面</body></html>".to_owned(),
            "statement_unsupported_html",
        ),
        (
            "bad-late",
            "statement.html",
            bocom_upload_fixture::bad_late(),
            "statement_unsupported_html",
        ),
        (
            "repaid",
            "statement.html",
            bocom_upload_fixture::repayment_only(),
            "statement_no_importable_transactions",
        ),
        (
            "eml-last",
            "statement.EML",
            bocom_upload_fixture::eml("<body>synthetic</body>", "8bit"),
            "statement_unsupported_eml",
        ),
        (
            "eml-first",
            "statement.eml",
            bocom_upload_fixture::eml(&clean.replace("><", ">\r\n<"), "8bit")
                .replace("--synthetic-boundary--", ""),
            "statement_unsupported_eml",
        ),
        (
            "eml-padding",
            "statement.eml",
            bocom_upload_fixture::eml(&bad_encoding, "base64"),
            "statement_unsupported_eml",
        ),
        (
            "eml-repaid",
            "statement.eml",
            bocom_upload_fixture::eml(
                &bocom_upload_fixture::repayment_only().replace("><", ">\r\n<"),
                "8bit",
            ),
            "statement_no_importable_transactions",
        ),
    ] {
        let session = format!("{base}-{case}");
        let mut files = vec![(filename, content.as_bytes())];
        if case == "eml-first" {
            files.push(("valid.html", clean.as_bytes()));
        } else if code != "statement_no_importable_transactions" {
            files.insert(0, ("valid.html", clean.as_bytes()));
        }
        let (status, body) =
            recognized_empty_statement_upload(&state, user_id, &session, &files).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{case}: {body}");
        assert_eq!(body["code"], code, "{case}: {body}");
        let counts = sqlx::query_as::<_, (i64, i64, i64, i64)>(
            "SELECT (SELECT count(*) FROM import_sessions WHERE user_id=$1 AND session_key=$2),
                    (SELECT count(*) FROM import_sources WHERE user_id=$1),
                    (SELECT count(*) FROM import_standard_rows WHERE user_id=$1),
                    (SELECT count(*) FROM bills WHERE user_id=$1)",
        )
        .bind(user_id)
        .bind(&session)
        .fetch_one(runtime.pool())
        .await
        .unwrap();
        assert_eq!(counts, (0, 0, 0, 0), "{case}");
        let user = UserId::new(user_id as u64).unwrap();
        assert!(
            !temp_import_root()
                .join(import_temp_user_component(user))
                .join(&session)
                .exists(),
            "{case}"
        );
    }
}
