// Share the generated PDF fixture with parser tests; no real statement files.
#[allow(dead_code)]
mod recognized_empty_pdf_fixture {
    mod pdf_support {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/backend/parsers/pdf_support.rs"
        ));
    }
    mod psbc_zero_pdf {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/backend/parsers/psbc_zero_pdf.rs"
        ));
    }
    pub(super) use psbc_zero_pdf::{statement, unknown, Case};

    pub(super) fn spdb_repayment_only() -> Vec<u8> {
        let page = vec![
            (100.0, 740.0, "204002信用卡账单"),
            (100.0, 700.0, "交易日期"),
            (180.0, 700.0, "记账日期"),
            (260.0, 700.0, "交易摘要"),
            (380.0, 700.0, "卡号末四位"),
            (460.0, 700.0, "交易金额"),
            (560.0, 700.0, "原始交易金额&币种"),
            (100.0, 660.0, "20400225"),
            (180.0, 660.0, "20400226"),
            (260.0, 660.0, "信用卡还款"),
            (380.0, 660.0, "0000"),
            (460.0, 660.0, "￥-50.25"),
            (560.0, 660.0, "-50.25(CNY)"),
            (100.0, 620.0, "本期积分情况"),
            (100.0, 580.0, "上海浦东发展银行信用卡"),
        ];
        pdf_support::pdf(&[page], false, None)
    }

    pub(super) fn ccb_repayment_only() -> Vec<u8> {
        let cover = vec![(100.0, 740.0, "中国建设银行信用卡电子账单")];
        let details = vec![
            (100.0, 740.0, "【交易明细】"),
            (100.0, 700.0, "交易日"),
            (180.0, 700.0, "银行记账日"),
            (260.0, 700.0, "卡号后四位"),
            (350.0, 700.0, "交易描述"),
            (500.0, 700.0, "交易币/金额"),
            (620.0, 700.0, "结算币/金额"),
            (100.0, 680.0, "T-Date"),
            (180.0, 680.0, "P-Date"),
            (260.0, 680.0, "Card Number"),
            (350.0, 680.0, "Description"),
            (500.0, 680.0, "Trans.Curr/Amt"),
            (620.0, 680.0, "Sett.Curr/Amt"),
            (100.0, 660.0, "[人民币账户] RMB Account"),
            (350.0, 660.0, "上期账单余额"),
            (620.0, 660.0, "50.25"),
            (100.0, 640.0, "2040-02-25"),
            (180.0, 640.0, "2040-02-26"),
            (260.0, 640.0, "0000"),
            (350.0, 640.0, "转账还款"),
            (500.0, 640.0, "CNY −50.25"),
            (620.0, 640.0, "CNY −50.25"),
            (100.0, 600.0, "***结束The End***"),
        ];
        pdf_support::pdf(&[cover, details], false, None)
    }
}

async fn recognized_empty_statement_upload(
    state: &HttpAppState,
    user_id: i64,
    session_id: &str,
    files: &[(&str, &[u8])],
) -> (StatusCode, Value) {
    use tower::ServiceExt as _;
    const BOUNDARY: &str = "synthetic-recognized-empty-pdf-contract";
    let mut bytes = format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"session_id\"\r\n\r\n{session_id}\r\n").into_bytes();
    for (name, content) in files {
        bytes.extend_from_slice(format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\n\r\n").as_bytes());
        bytes.extend_from_slice(content);
        bytes.extend_from_slice(b"\r\n");
    }
    bytes.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/bills/import/v2/parse")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(axum::body::Body::from(bytes))
        .unwrap();
    request.headers_mut().extend(import_test_headers(user_id));
    let response = import_runtime_router()
        .with_state(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    import_test_response(response).await
}

const RECOGNIZED_EMPTY_MIXED_CSV: &[u8] = concat!(
    "支付宝交易记录明细查询\n",
    "交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n",
    "2040-02-26 12:00:00,合成店铺,账单夹具,支出,12.34,SYNTHETIC-A,\n",
)
.as_bytes();

// Exact BOC converted CSV layout with a synthetic, positive CNY repayment only.
const RECOGNIZED_EMPTY_BOC_CSV: &[u8] = concat!(
    "中国银行信用卡账单(2040年02月)\n",
    "交易日,银行记账日,卡号后四位,交易描述,存入,支出,币种\n",
    "2040-02-25,2040-02-26,0000,信用卡还款,50.25,,CNY\n",
)
.as_bytes();

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_mixed_upload_preserves_each_files_source_and_rows() {
    let pdf =
        recognized_empty_pdf_fixture::statement(recognized_empty_pdf_fixture::Case::RepaymentOnly);
    assert_recognized_empty_mixed_upload(
        ("statement.pdf", &pdf),
        "psbc_credit",
        "psbc_repayment_only",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_boc_credit_mixed_upload_preserves_zero_row_evidence() {
    assert_recognized_empty_mixed_upload(
        ("statement.csv", RECOGNIZED_EMPTY_BOC_CSV),
        "boc_credit",
        "boc_repayment_only",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_spdb_credit_mixed_upload_preserves_zero_row_evidence() {
    let pdf = recognized_empty_pdf_fixture::spdb_repayment_only();
    assert_recognized_empty_mixed_upload(
        ("statement.pdf", &pdf),
        "spdb_credit",
        "spdb_repayment_only",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_ccb_credit_mixed_upload_preserves_zero_row_evidence() {
    let pdf = recognized_empty_pdf_fixture::ccb_repayment_only();
    assert_recognized_empty_mixed_upload(
        ("statement.pdf", &pdf),
        "ccb_credit",
        "ccb_repayment_only",
    )
    .await;
}

async fn assert_recognized_empty_mixed_upload(
    statement: (&str, &[u8]),
    parser_id: &str,
    evidence: &str,
) {
    for empty_first in [false, true] {
        // Each request gets a fresh test user so the prior order cannot occupy a recovery slot.
        let (state, user_id, base) = import_postgres_test_state()
            .await
            .expect("isolated PostgreSQL fixture");
        let runtime = state
            .open_postgres_repository_runtime("recognized-empty-mixed")
            .unwrap();
        let session = format!("{base}-mixed-{empty_first}");
        let mut files = [("purchase.csv", RECOGNIZED_EMPTY_MIXED_CSV), statement];
        if empty_first {
            files.reverse();
        }
        let (status, body) =
            recognized_empty_statement_upload(&state, user_id, &session, &files).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let result = &body["data"];
        assert_eq!(result["parsed_count"], 1);
        assert_eq!(result["unmatched_files"], json!([]));
        assert!(result.get("parser_id").is_none());
        let items = result["files"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let empty_index = usize::from(!empty_first);
        let row_index = usize::from(empty_first);
        for (index, parser, count) in [
            (empty_index, parser_id, 0_i64),
            (row_index, "alipay", 1_i64),
        ] {
            assert_eq!(items[index]["filename"], files[index].0);
            assert_eq!(items[index]["parser_id"], parser);
            assert_eq!(items[index]["parsed_count"], count);
            assert_eq!(items[index]["parser_decision"]["status"], "matched");
            assert!(items[index].get("source_index").is_none());
            assert!(items[index].get("temp_path").is_none());
        }
        let decision = &items[empty_index]["parser_decision"];
        assert_eq!(decision["requested_parser"], "auto");
        assert_eq!(decision["selected_parser_id"], parser_id);
        let [candidate] = decision["candidates"].as_array().unwrap().as_slice() else {
            panic!("expected one dedicated parser candidate: {decision}");
        };
        assert_eq!(candidate["parser_id"], parser_id);
        assert_eq!(candidate["parsed_count"], 0);
        let candidate_evidence = candidate["evidence"].as_array().unwrap();
        assert!(
            candidate_evidence.contains(&json!(evidence)),
            "missing recognized-empty machine evidence: {candidate}"
        );
        let sources = sqlx::query_as::<_, (i64, String, String)>(
            "SELECT src.source_index::bigint, src.parser_id, src.parser_signal FROM import_sources src JOIN import_sessions s ON s.id=src.session_id WHERE s.user_id=$1 AND s.session_key=$2 ORDER BY src.source_index",
        ).bind(user_id).bind(&session).fetch_all(runtime.pool()).await.unwrap();
        let expected = if empty_first {
            [parser_id, "alipay"]
        } else {
            ["alipay", parser_id]
        };
        assert_eq!(
            sources,
            expected
                .into_iter()
                .enumerate()
                .map(|(index, parser)| (index as i64, parser.to_owned(), "matched".to_owned()))
                .collect::<Vec<_>>()
        );
        let rows = sqlx::query_as::<_, (i64, String, i64)>(
            "SELECT src.source_index::bigint, src.parser_id, r.amount_cents FROM import_standard_rows r JOIN import_sources src ON src.id=r.source_id JOIN import_sessions s ON s.id=r.session_id WHERE s.user_id=$1 AND s.session_key=$2",
        ).bind(user_id).bind(&session).fetch_all(runtime.pool()).await.unwrap();
        assert_eq!(rows, [(row_index as i64, "alipay".to_owned(), -1_234)]);
        let preview_count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM import_preview_rows p
             JOIN import_sessions s ON s.id=p.session_id
             WHERE s.user_id=$1 AND s.session_key=$2",
        )
        .bind(user_id)
        .bind(&session)
        .fetch_one(runtime.pool())
        .await
        .unwrap();
        assert_eq!(preview_count, 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_only_upload_rejects_atomically() {
    let pdf =
        recognized_empty_pdf_fixture::statement(recognized_empty_pdf_fixture::Case::RepaymentOnly);
    assert_recognized_empty_only_upload([
        ("statement.pdf", pdf.as_slice()),
        ("another.pdf", pdf.as_slice()),
    ])
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_boc_credit_only_upload_rejects_atomically() {
    assert_recognized_empty_only_upload([
        ("statement.csv", RECOGNIZED_EMPTY_BOC_CSV),
        ("another.csv", RECOGNIZED_EMPTY_BOC_CSV),
    ])
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_spdb_credit_only_upload_rejects_atomically() {
    let pdf = recognized_empty_pdf_fixture::spdb_repayment_only();
    assert_recognized_empty_only_upload([
        ("statement.pdf", pdf.as_slice()),
        ("another.pdf", pdf.as_slice()),
    ])
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_ccb_credit_only_upload_rejects_atomically() {
    let pdf = recognized_empty_pdf_fixture::ccb_repayment_only();
    assert_recognized_empty_only_upload([
        ("statement.pdf", pdf.as_slice()),
        ("another.pdf", pdf.as_slice()),
    ])
    .await;
}

async fn assert_recognized_empty_only_upload(files: [(&str, &[u8]); 2]) {
    let (state, user_id, base) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let runtime = state
        .open_postgres_repository_runtime("recognized-empty-only")
        .unwrap();
    for file_count in [1, 2] {
        let session = format!("{base}-only-{file_count}");
        let (status, body) =
            recognized_empty_statement_upload(&state, user_id, &session, &files[..file_count])
                .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(
            body,
            json!({"success":false, "error":"账单仅包含信用卡还款，没有可导入的交易。", "code":"statement_no_importable_transactions"})
        );
        let staged: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM import_sessions WHERE user_id=$1 AND session_key=$2",
        )
        .bind(user_id)
        .bind(&session)
        .fetch_one(runtime.pool())
        .await
        .unwrap();
        assert_eq!(staged, 0);
        let user = UserId::new(user_id as u64).unwrap();
        assert!(!temp_import_root()
            .join(import_temp_user_component(user))
            .join(&session)
            .exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn recognized_empty_statement_does_not_exempt_unknown_or_broken_pdfs() {
    let (state, user_id, base) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let clean =
        recognized_empty_pdf_fixture::statement(recognized_empty_pdf_fixture::Case::RepaymentOnly);
    let unknown = recognized_empty_pdf_fixture::unknown();
    let (status, body) = recognized_empty_statement_upload(
        &state,
        user_id,
        &format!("{base}-unknown"),
        &[
            ("statement.pdf", &clean),
            ("unknown.pdf", &unknown),
            ("broken.pdf", b"%PDF-1.5\nbroken"),
        ],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "preserve the existing unmatched-file response: {body}"
    );
    let result = &body["data"];
    assert_eq!(result["parsed_count"], 0);
    let matched = result["files"].as_array().unwrap();
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0]["parser_id"], "psbc_credit");
    let unmatched = result["unmatched_files"].as_array().unwrap();
    assert_eq!(unmatched.len(), 2);
    for (index, name) in ["unknown.pdf", "broken.pdf"].into_iter().enumerate() {
        assert_eq!(unmatched[index]["filename"], name);
        assert_eq!(unmatched[index]["parser_decision"]["status"], "no_match");
        assert!(unmatched[index]["parser_decision"]["selected_parser_id"].is_null());
        remove_generic_mapping_temp_file(unmatched[index]["temp_path"].as_str().unwrap());
    }
}
