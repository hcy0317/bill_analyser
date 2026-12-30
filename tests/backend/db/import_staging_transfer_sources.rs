use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn transfer_sources_survive_confirm_cleanup_replay_and_ordinary_edit(
) -> Result<(), Box<dyn Error>> {
    let db = strict_isolated_postgres_database("transfer_source_persistence").await?;
    let pool = &db.pool;
    let user_id = insert_user(pool, "transfer-source-persistence").await?;
    let user = UserId::new(user_id as u64).unwrap();
    let category = insert_category(pool, user_id, "内部转账", "transfer", "转账/内部").await?;
    let outgoing = insert_account(pool, user_id, "转出账户").await?;
    let incoming = insert_account(pool, user_id, "转入账户").await?;
    let session = "transfer-source-session";
    create_import_session(
        pool,
        &ImportSessionDraft {
            session_id: session.into(),
            user_id: user,
            file_count: 2,
        },
    )?;
    let sources = json!([
        {"role":"outgoing","transaction_type":"支出","date":"2026-10-04 12:00:00","amount_cents":-12345,"currency":"CNY","source_account_id":outgoing.to_string(),"description":"原始转出"},
        {"role":"incoming","transaction_type":"收入","date":"2026-10-04 12:00:01","amount_cents":12345,"currency":"CNY","source_account_id":incoming.to_string(),"description":"原始转入"}
    ]);
    let mut draft = preview_draft(
        "2026-10-04 12:00:00",
        "转账",
        12345,
        Some(category),
        Some(outgoing),
        Some(incoming),
        true,
    );
    draft.preview_destination_amount_cents = 12345;
    draft.preview_matching_feedback = json!({"transfer":{"candidate_type":"same_batch_transfer","review_status":"accepted","source_chain":sources}});
    let preview_id = insert_preview_bill(pool, session, user, &draft)?;
    let command = ConfirmCommand {
        session_id: session.into(),
        expected_session_version: Some(get_import_session(pool, session, user)?.unwrap().version),
        preview_patches: vec![],
        selected_preview_ids: Some(vec![preview_id]),
        preserve_unpatched_selection: false,
        history_acknowledgement: None,
        declared_confirm_time_effects: vec![],
    };
    assert_eq!(
        confirm_import_command(pool, user, &command)?
            .result
            .confirmed_count,
        1
    );
    assert!(confirm_import_command(pool, user, &command)?.replayed);
    assert!(
        get_preview_bill_by_id(pool, preview_id, user)?.is_none(),
        "confirmed staging was cleaned"
    );
    let bill_id: i64 = sqlx::query_scalar("SELECT id FROM bills WHERE user_id=$1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    let bill = bill_analyser_db::get_postgres_bill_by_id(pool, user_id, bill_id)
        .await?
        .unwrap();
    assert_eq!(bill["transfer_source_evidence"]["sources"], sources);
    let before: Vec<(i64, i64)> =
        sqlx::query_as("SELECT id,balance_cents FROM accounts WHERE user_id=$1 ORDER BY id")
            .bind(user_id)
            .fetch_all(pool)
            .await?;
    assert_eq!(before, vec![(outgoing, -12345), (incoming, 12345)]);
    let patch = bill_analyser_db::BillUpdateDraft {
        fields: json!({"description":"修正当前备注"})
            .as_object()
            .unwrap()
            .clone(),
        tag_ids: None,
    };
    assert!(bill_analyser_db::update_postgres_bill(pool, user_id, bill_id, &patch).await?);
    let updated = bill_analyser_db::get_postgres_bill_by_id(pool, user_id, bill_id)
        .await?
        .unwrap();
    assert_eq!(updated["description"], "修正当前备注");
    assert_eq!(
        updated["transfer_source_evidence"]["sources"], sources,
        "editing current fields does not rewrite original sources"
    );
    let after: Vec<(i64, i64)> =
        sqlx::query_as("SELECT id,balance_cents FROM accounts WHERE user_id=$1 ORDER BY id")
            .bind(user_id)
            .fetch_all(pool)
            .await?;
    assert_eq!(before, after);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills WHERE user_id=$1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(
        count, 1,
        "neither evidence nor confirm replay creates another ledger entry"
    );
    db.cleanup().await?;
    Ok(())
}
