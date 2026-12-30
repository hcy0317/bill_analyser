use super::super::super::*;
use super::helpers::*;
use axum::{body::to_bytes, http::StatusCode};
use tower::ServiceExt;

#[tokio::test]
async fn preview_route_rejects_media_form_and_file_selection_errors() {
    let state = HttpAppState::new(
        HttpShellConfig::default().with_trusted_user_header_secret(PREVIEW_TEST_SECRET),
    )
    .unwrap();
    let router = import_runtime_router().with_state(state);

    let response = router
        .clone()
        .oneshot(preview_request("application/json", b"{}".to_vec()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let response = router
        .clone()
        .oneshot(preview_request("multipart/form-data", b"broken".to_vec()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let boundary = "empty-preview-form";
    let response = router
        .oneshot(preview_request(
            &format!("multipart/form-data; boundary={boundary}"),
            format!("--{boundary}--\r\n").into_bytes(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn direct_preview_blocks_currency_beyond_sample_without_name_or_hint() {
    let prefix =
        "中国银行信用卡账单(2026年01月)\n交易日,银行记账日,卡号后四位,交易描述,存入,支出,币种\n";
    let text = format!(
        "{prefix}{}2026-01-02,2026-01-03,,synthetic,,1.25,USD\n",
        "2026-01-02,2026-01-03,,synthetic,,1.25,CNY\n".repeat(600)
    );
    let response = preview_file_request("neutral.txt", text.as_bytes(), 1024 * 1024).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["code"],
        "statement_unsupported_currency"
    );
    let forced = super::super::payload::import_file_preview_payload(
        "neutral.csv",
        text.as_bytes(),
        Some(";"),
        "gb18030",
    )
    .unwrap_err();
    assert_eq!(forced.status_code, 422);
    let unrelated = b"date,amount,currency\n2026-01-03,1.25,USD\n";
    assert_eq!(
        preview_file_request("similar.csv", unrelated, 1024 * 1024)
            .await
            .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn direct_preview_route_preserves_literal_tab_delimiter() {
    let text =
        "date\tamount\tmemo,part,detail,extra\n2026-01-15\t-12.50\tbreakfast,tea,toast,fruit\n";
    let auto = preview_file_request("generic.txt", text.as_bytes(), 1024 * 1024).await;
    assert_eq!(auto.status(), StatusCode::OK);
    let body = to_bytes(auto.into_body(), usize::MAX).await.unwrap();
    let auto: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(auto["result"]["delimiter"], ",");
    assert_eq!(
        auto["result"]["headers"],
        json!(["date\tamount\tmemo", "part", "detail", "extra"])
    );

    let state = HttpAppState::new(
        HttpShellConfig::default().with_trusted_user_header_secret(PREVIEW_TEST_SECRET),
    )
    .unwrap();
    let boundary = "literal-tab-preview-form";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"delimiter\"\r\n\r\n\t\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"generic.txt\"\r\nContent-Type: application/octet-stream\r\n\r\n{text}\r\n--{boundary}--\r\n"
    );
    let response = import_runtime_router()
        .with_state(state)
        .oneshot(preview_request(
            &format!("multipart/form-data; boundary={boundary}"),
            body.into_bytes(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["success"], true);
    assert_eq!(payload["result"]["delimiter"], "\t");
    assert_eq!(
        payload["result"]["headers"],
        json!(["date", "amount", "memo,part,detail,extra"])
    );
    assert_eq!(
        payload["result"]["previewRows"],
        json!([["2026-01-15", "-12.50", "breakfast,tea,toast,fruit"]])
    );
    assert_eq!(payload["result"]["totalRows"], 1);
}

#[tokio::test]
async fn direct_preview_preserves_envelope_and_status_contract() {
    let response = preview_file_request(
        "generic.csv",
        b"date,amount\n2026-01-15,-12.50\n",
        1024 * 1024,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["success"], true);
    assert_eq!(payload["result"]["headers"], json!(["date", "amount"]));
    assert_eq!(payload["result"]["totalRows"], 1);

    let response = preview_file_request("oversized.csv", &vec![b'x'; 1025], 1024).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let response = preview_file_request("spoofed.xlsx", b"not-an-xlsx", 1024 * 1024).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = preview_file_request("payload.exe", b"x", 1024 * 1024).await;
    assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let wide_html = format!("<table><tr>{}</tr></table>", "<td>x</td>".repeat(129));
    let response = preview_file_request("wide.xls", wide_html.as_bytes(), 1024 * 1024).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let response = preview_file_request(
        "legacy.xls",
        b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1legacy",
        1024 * 1024,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
