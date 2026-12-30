mod cmb_upload_fixture {
    #[allow(dead_code)]
    mod pdf_support {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/backend/parsers/pdf_support.rs"
        ));
    }
    mod cmb_debit_fixture {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/backend/parsers/cmb_debit_fixture.rs"
        ));
    }
    pub(super) fn statement() -> Vec<u8> {
        cmb_debit_fixture::synthetic_salary_statement()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cmb_debit_statement_upload_stages_salary_without_booking() {
    let (state, user_id, base) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let runtime = state
        .open_postgres_repository_runtime("cmb-debit-upload")
        .unwrap();
    let session = format!("{base}-cmb");
    let pdf = cmb_upload_fixture::statement();
    let (status, body) =
        recognized_empty_statement_upload(&state, user_id, &session, &[("statement.pdf", &pdf)])
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let data = &body["data"];
    assert_eq!(data["parsed_count"], 4);
    assert_eq!(data["unmatched_files"], json!([]));
    let [file] = data["files"].as_array().unwrap().as_slice() else {
        panic!("expected one matched PDF: {body}");
    };
    assert_eq!(file["parser_id"], "cmb_debit");
    assert_eq!(file["parser_decision"]["status"], "matched");
    assert_eq!(file["parsed_count"], 4);

    let rows = sqlx::query_as::<_, (i64, String, i64, i64, String, String, bool, String)>(
        r#"SELECT src.source_index::bigint, src.parser_id, r.source_row_index::bigint,
                  r.amount_cents, r.transaction_type, r.standard_payload->>'date',
                  (r.parser_payload->>'observed_date_only')::boolean, r.standard_payload->>'original_type'
           FROM import_standard_rows r
           JOIN import_sources src ON src.id = r.source_id
           JOIN import_sessions s ON s.id = r.session_id
           WHERE s.user_id = $1 AND s.session_key = $2
           ORDER BY r.source_row_index"#,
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
                0,
                "cmb_debit".into(),
                0,
                -246_817,
                "expense".into(),
                "2044-02-28 00:00:00".into(),
                true,
                "银联快捷支付".into()
            ),
            (
                0,
                "cmb_debit".into(),
                1,
                12_309,
                "refund".into(),
                "2044-02-29 00:00:00".into(),
                true,
                "快捷退款".into()
            ),
            (
                0,
                "cmb_debit".into(),
                2,
                321_045,
                "income".into(),
                "2044-03-01 00:00:00".into(),
                true,
                "代发工资".into()
            ),
            (
                0,
                "cmb_debit".into(),
                3,
                -8_736,
                "expense".into(),
                "2044-03-02 00:00:00".into(),
                true,
                "银联无卡自助消费".into()
            ),
        ]
    );

    // Parse prepares a preview; the fresh user's ledger stays empty without confirm.
    let booked: i64 = sqlx::query_scalar("SELECT count(*) FROM bills WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(runtime.pool())
        .await
        .unwrap();
    assert_eq!(booked, 0);
}
