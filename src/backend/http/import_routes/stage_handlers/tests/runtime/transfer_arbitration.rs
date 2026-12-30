#[tokio::test(flavor = "multi_thread")]
async fn dedup_route_preserves_ambiguous_rows_with_trusted_account_evidence() {
    let Some((state,user_id,session_id))=import_postgres_test_state().await else {return;};
    let runtime=state.open_postgres_repository_runtime("transfer-arbitration-route").unwrap();
    let user=UserId::new(user_id as u64).unwrap();
    let mut drafts=Vec::new();
    let mut account_ids=Vec::new();
    for (index,name) in ["甲","乙","丙"].into_iter().enumerate() {
        let account:i64=sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,currency) VALUES($1,$2,'cash','CNY') RETURNING id")
            .bind(user_id).bind(name).fetch_one(runtime.pool()).await.unwrap();
        account_ids.push(account);
        drafts.push(bill_analyser_db::ImportParserTemplateDraft {
            parser_date:format!("2026-10-03 12:00:{index:02}"),parser_amount_cents:if index==0 {-10_000} else {10_000},
            parser_type:if index==0 {"支出"} else {"收入"}.into(),parser_description:name.into(),
            parser_counterparty:name.into(),parser_id:name.into(),parser_account_id:account.to_string(),
            ..Default::default()
        });
    }
    // A real historical record exercises the production evidence/read boundary but is not a match.
    sqlx::query("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id) VALUES($1,'2026-10-03 12:00:00+08',99999,'expense','expense',$2,$2)")
        .bind(user_id).bind(account_ids[0]).execute(runtime.pool()).await.unwrap();
    bill_analyser_db::insert_parser_templates_batch(runtime.pool(),&session_id,user,&drafts).unwrap();
    let (status,body)=import_test_response(import_dedup_runtime_handler(
        State(state),import_test_headers(user_id),Json(json!({"session_id":session_id,"include_preview":true}))
    ).await).await;
    assert_eq!(status,StatusCode::OK,"{body}");
    let preview=body["data"]["preview"].as_array().expect("preview array");
    assert_eq!(preview.len(),3,"{body}");
    for row in preview {
        assert_ne!(row["preview_type"],"转账");
        assert!(row["matching"]["transfer_review"]["reason"].as_str().is_some(),"{row}");
    }
    let id = preview[0]["id"].as_i64().unwrap();
    let before = bill_analyser_db::get_preview_bill_by_id(runtime.pool(), id, user).unwrap().unwrap();
    for (amount, retained) in [(before.preview_amount_cents, true), (12345, false)] {
        let current = bill_analyser_db::get_preview_bill_by_id(runtime.pool(), id, user).unwrap().unwrap();
        let mut patch = bill_analyser_db::ImportPreviewPatch::new(id).with_changes([
            (bill_analyser_db::ImportPreviewPatchField::Amount, bill_analyser_db::ImportPreviewPatchValue::Integer(amount)),
        ]);
        patch.expected_row_version = Some(current.version);
        assert!(bill_analyser_db::update_preview_bill(runtime.pool(), &session_id, user, &patch).unwrap());
        let after = bill_analyser_db::get_preview_bill_by_id(runtime.pool(), id, user).unwrap().unwrap();
        assert_eq!(after.preview_matching_feedback.get("transfer_review").is_some(), retained);
    }
    let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM bills WHERE user_id=$1").bind(user_id).fetch_one(runtime.pool()).await.unwrap();
    assert_eq!(count,1,"dedup does not write the ledger");
}
