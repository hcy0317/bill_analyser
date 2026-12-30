// Synthetic Meituan export; no real bill or account identifiers.
fn meituan_statement_fixture(repayment_only: bool) -> String {
    let summary = if repayment_only {
        "共：1笔记录\n支出：1笔 8.00元\n收入：0笔 0.00元\n"
    } else {
        "共：3笔记录\n支出：2笔 20.00元\n收入：1笔 3.00元\n"
    };
    let mut statement = format!(
        concat!(
            "美团交易账单明细\n",
            "美团用户名：[示例]\n",
            "起始时间：[2026-01-01] 终止时间：[2026-12-31]\n",
            "导出交易类型：[全部]\n",
            "导出时间：[2026-12-31 23:59:59]\n\n",
            "{}",
            "不计收支：0笔 0.00元\n\n",
            "特别提示：\n",
            "1.示例账单说明\n\n",
            "【美团交易账单明细列表】\n",
            "交易创建时间,交易成功时间,交易类型,订单标题,收/支,支付方式,订单金额,实付金额,交易单号,商家单号,备注\n",
        ),
        summary
    );
    if !repayment_only {
        statement.push_str(concat!(
            "2026-03-01 12:00:00,2026-03-01 12:00:01,支付,合成消费,支出,示例银行储蓄卡,¥15.00,¥12.00,SYNTH-MT-PAY,SYNTH-MERCHANT-PAY,\n",
            "2026-03-02 12:00:00,2026-03-02 12:00:01,退款,合成退款,收入,示例银行储蓄卡,¥3.00,¥3.00,SYNTH-MT-REFUND,SYNTH-MERCHANT-REFUND,\n",
        ));
    }
    statement.push_str("2026-03-03 12:00:00,2026-03-03 12:00:01,还款,【美团月付】主动还款2026年1月账单,支出,示例银行储蓄卡,¥8.00,¥8.00,SYNTH-MT-REPAY,SYNTH-MERCHANT-REPAY,\n");
    statement
}

#[tokio::test(flavor = "multi_thread")]
async fn meituan_statement_upload_stages_paid_amount_and_refund_without_booking() {
    let (state, user_id, base) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let runtime = state
        .open_postgres_repository_runtime("meituan-upload")
        .unwrap();
    let session = format!("{base}-meituan");
    let csv = meituan_statement_fixture(false);
    let (status, body) = recognized_empty_statement_upload(
        &state,
        user_id,
        &session,
        &[("statement.csv", csv.as_bytes())],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let data = &body["data"];
    assert_eq!(data["parsed_count"], 2);
    assert_eq!(data["unmatched_files"], json!([]));
    let [file] = data["files"].as_array().unwrap().as_slice() else {
        panic!("expected one matched CSV: {body}");
    };
    assert_eq!(file["parser_id"], "meituan");
    assert_eq!(file["parser_decision"]["status"], "matched");
    assert_eq!(file["parsed_count"], 2);

    let rows = sqlx::query_as::<_, (String, i64, String, String, String, String)>(
        r#"SELECT src.parser_id, r.amount_cents, r.transaction_type,
                  r.standard_payload->>'transaction_id', r.standard_payload->>'merchant_id',
                  r.standard_payload->>'status'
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
                "meituan".into(),
                -1_200,
                "expense".into(),
                "SYNTH-MT-PAY".into(),
                "SYNTH-MERCHANT-PAY".into(),
                String::new(),
            ),
            (
                "meituan".into(),
                300,
                "refund".into(),
                "SYNTH-MT-REFUND".into(),
                "SYNTH-MERCHANT-REFUND".into(),
                String::new(),
            ),
        ]
    );
    let booked: i64 = sqlx::query_scalar("SELECT count(*) FROM bills WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(runtime.pool())
        .await
        .unwrap();
    assert_eq!(booked, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn meituan_statement_repayment_only_upload_rejects_before_staging() {
    let csv = meituan_statement_fixture(true);
    assert_recognized_empty_only_upload([
        ("statement.csv", csv.as_bytes()),
        ("another.csv", csv.as_bytes()),
    ])
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn meituan_statement_repayment_only_mixed_upload_preserves_zero_row_evidence() {
    let csv = meituan_statement_fixture(true);
    assert_recognized_empty_mixed_upload(
        ("statement.csv", csv.as_bytes()),
        "meituan",
        "meituan_repayment_only",
    )
    .await;
}
