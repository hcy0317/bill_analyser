use super::*;
use bill_analyser_db::matching::{
    accept_postgres_transfer_allocation, query_postgres_transfer_allocation_context,
    revoke_postgres_transfer_allocation, TransferAllocationCommand,
};

#[tokio::test(flavor = "multi_thread")]
async fn prepared_import_history_transfer_cannot_rewrite_an_allocated_bill(
) -> Result<(), Box<dyn Error>> {
    protected_import_history_rewrite(false).await
}

#[tokio::test(flavor = "multi_thread")]
async fn prepared_import_history_transfer_cannot_rewrite_a_path_bill() -> Result<(), Box<dyn Error>>
{
    protected_import_history_rewrite(true).await
}

async fn protected_import_history_rewrite(path: bool) -> Result<(), Box<dyn Error>> {
    use bill_analyser_core::{
        build_import_history_rewrite_ack_token, build_import_history_rewrite_operation_id,
        ImportHistoryRewriteOperation,
    };
    use bill_analyser_db::{
        confirm_preview_to_bills_with_ack, get_import_history_candidate_bills_for_session,
        insert_import_history_materializations_batch, insert_preview_bill,
        ImportHistoryMaterializationDraft, ImportHistoryRewriteAcknowledgement,
        ImportHistoryRewriteAcknowledgementOperation, ImportPreviewDraft,
    };
    let Some(db) =
        postgres_test_support::isolated_postgres_database("allocation_import_guard").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let (f, command) = split_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let session = format!("matching-session-{}", f.user_id);
    let operation = ImportHistoryRewriteOperation::MergeTransferHistory;
    let operation_id = build_import_history_rewrite_operation_id(
        operation,
        f.left_bill_id,
        1,
        "before-allocation",
    );
    let token = build_import_history_rewrite_ack_token(
        &session,
        &operation_id,
        operation,
        f.left_bill_id,
        1,
    );
    let category:i64=sqlx::query_scalar("INSERT INTO categories(user_id,name,category_type,path) VALUES($1,'prepared-transfer','transfer','转账/预备') RETURNING id").bind(f.user_id).fetch_one(pool).await?;
    let draft = ImportPreviewDraft {
        preview_date: "2026-04-02 17:00:00".into(),
        preview_type: "转账".into(),
        preview_amount_cents: 1575,
        preview_destination_amount_cents: 1575,
        category_id: Some(category),
        preview_source_account_id: Some(f.wallet_account_id),
        preview_destination_account_id: Some(f.bank_account_id),
        preview_selected: true,
        preview_matching_feedback: json!({"reconciliation":{"planned_operation":operation.as_str(),"history_bill_id":f.left_bill_id,"history_bill_version":1,"group_key":"before-allocation","operation_id":operation_id,"acknowledgement_token":token,"review_status":"accepted"},"transfer":{"review_status":"accepted"}}),
        ..ImportPreviewDraft::default()
    };
    let preview = insert_preview_bill(pool, &session, user, &draft)?;
    let stored:Value=sqlx::query_scalar("SELECT jsonb_build_object('selected',selected,'payload',preview_payload) FROM import_preview_rows WHERE id=$1").bind(preview).fetch_one(pool).await?;
    assert_eq!(
        stored["selected"], true,
        "fixture must be confirmable: {stored}"
    );
    insert_import_history_materializations_batch(
        pool,
        &session,
        user,
        &[ImportHistoryMaterializationDraft {
            history_bill_id: f.left_bill_id,
            history_bill_version: 1,
            materialized_payload: json!({"planned_operation":operation.as_str(),"operation_id":operation_id}),
            rewrite_reason: "prepared before allocation".into(),
        }],
    )?;
    let acknowledgement = ImportHistoryRewriteAcknowledgement {
        acknowledged: true,
        selected_preview_ids: vec![preview],
        operations: vec![ImportHistoryRewriteAcknowledgementOperation {
            preview_id: preview,
            operation_id,
            planned_operation: operation.as_str().into(),
            history_bill_id: f.left_bill_id,
            history_bill_version: 1,
            acknowledgement_token: token,
        }],
        selection_scope: json!({"mode":"selected"}),
    };
    let accepted = if path {
        use bill_analyser_db::matching::{
            accept_postgres_transfer_path, query_postgres_transfer_path_context,
            TransferPathCommand,
        };
        sqlx::query("UPDATE bills SET transaction_type='transfer',target_account_id=$2,transfer_target_account_id=$2 WHERE id=$1")
            .bind(f.left_bill_id).bind(f.bank_account_id).execute(pool).await?;
        let onward = insert_bill(
            pool,
            f.user_id,
            "2026-04-03T10:00:00Z",
            "expense",
            "transfer",
            1000,
            f.bank_account_id,
            Some(f.wallet_account_id),
            category,
            "path-history-onward",
            json!({}),
        )
        .await?;
        let first = query_postgres_transfer_path_context(pool, user, f.left_bill_id).await?;
        let second = query_postgres_transfer_path_context(pool, user, onward).await?;
        let path: TransferPathCommand = serde_json::from_value(
            json!({"operationId":"history-protection-path","hops":[first["options"][0],second["options"][0]]}),
        )?;
        accept_postgres_transfer_path(pool, user, &path).await?
    } else {
        accept_postgres_transfer_allocation(pool, user, &command).await?
    };
    let before: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    let error = confirm_preview_to_bills_with_ack(pool, &session, user, Some(&acknowledgement))
        .expect_err("prepared old binary rewrite must not consume allocated cash");
    assert!(
        error.to_string().contains("active transfer relation"),
        "{error}"
    );
    let after: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(before, after);
    let candidates = get_import_history_candidate_bills_for_session(pool, &session, user)?;
    assert_eq!(
        candidates
            .iter()
            .find(|bill| bill.history_bill_id == f.left_bill_id)
            .unwrap()
            .bill
            .transfer_account_currency,
        None
    );
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM import_confirm_receipts WHERE session_id=$1")
            .bind(f.session_id)
            .fetch_one(pool)
            .await?;
    assert_eq!(receipts, 0);
    if path {
        bill_analyser_db::matching::revoke_postgres_transfer_path(
            pool,
            user,
            accepted["group"]["groupId"].as_i64().unwrap(),
            1,
        )
        .await?;
    } else {
        revoke_postgres_transfer_allocation(
            pool,
            user,
            accepted["group"]["groupId"].as_i64().unwrap(),
            1,
        )
        .await?;
    }
    let candidates = get_import_history_candidate_bills_for_session(pool, &session, user)?;
    assert_eq!(
        candidates
            .iter()
            .find(|bill| bill.history_bill_id == f.left_bill_id)
            .unwrap()
            .bill
            .transfer_account_currency
            .as_deref(),
        Some("CNY")
    );
    assert_eq!(
        confirm_preview_to_bills_with_ack(pool, &session, user, Some(&acknowledgement))?
            .confirmed_count,
        1
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn allocation_partial_amounts_merge_and_legacy_pair_capacity_are_explicit(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("allocation_partial").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let (f, mut command) = split_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    command.members[0].amount_minor_units = 1000;
    command.members[1].amount_minor_units = 500;
    command.members[2].amount_minor_units = 500;
    let first = accept_postgres_transfer_allocation(pool, user, &command).await?;
    let context = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    assert_eq!(context["options"][0]["remainingMinorUnits"], 575);
    let mut remainder = command.clone();
    remainder.operation_id = "remainder".into();
    remainder.members[0].amount_minor_units = 575;
    remainder.members[1].amount_minor_units = 500;
    remainder.members[2].amount_minor_units = 75;
    let second = accept_postgres_transfer_allocation(pool, user, &remainder).await?;
    for group in [&first["group"], &second["group"]] {
        revoke_postgres_transfer_allocation(pool, user, group["groupId"].as_i64().unwrap(), 1)
            .await?;
    }
    let pair:i64=sqlx::query_scalar("INSERT INTO matching_pairs(user_id,left_bill_id,right_bill_id,pair_type,status,metadata) VALUES($1,$2,$3,'transfer','active','{\"source\":\"manual\"}') RETURNING id").bind(f.user_id).bind(f.left_bill_id).bind(f.right_bill_id).fetch_one(pool).await?;
    remainder.operation_id = "legacy-occupied".into();
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &remainder)
            .await
            .unwrap_err()
            .status_code(),
        409
    );
    delete_postgres_manual_matching_pair(
        pool,
        user,
        pair,
        Some(&bill_analyser_db::matching::MatchingPairExpectedState {
            pair_version: 1,
            group_version: None,
        }),
    )
    .await?;
    sqlx::query("UPDATE bills SET direction=CASE direction WHEN 'income' THEN 'expense' ELSE 'income' END,transaction_type=CASE transaction_type WHEN 'income' THEN 'expense' ELSE 'income' END,version=version+1 WHERE user_id=$1").bind(f.user_id).execute(pool).await?;
    remainder.operation_id = "merge".into();
    for member in &mut remainder.members {
        member.expected_bill_version += 1;
        member.role =
            if member.role == bill_analyser_core::matching::allocation::AllocationRole::Incoming {
                bill_analyser_core::matching::allocation::AllocationRole::Outgoing
            } else {
                bill_analyser_core::matching::allocation::AllocationRole::Incoming
            };
    }
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &remainder).await?["group"]
            ["allocationKind"],
        "merge"
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn allocation_rejects_stale_foreign_invalid_evidence_and_rolls_back_audit_failure(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("allocation_failures").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let (f, command) = split_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    for case in 0..8 {
        let mut invalid = command.clone();
        let expected = match case {
            0 => {
                invalid.operation_id.clear();
                400
            }
            1 => {
                invalid.members[0].amount_minor_units = -1;
                400
            }
            2 => {
                invalid.members[1] = invalid.members[0].clone();
                400
            }
            3 => {
                invalid.members[0].expected_bill_version += 1;
                409
            }
            4 => {
                invalid.members[0].expected_account_version += 1;
                409
            }
            5 => {
                invalid.members[0].account_id = i64::MAX;
                409
            }
            6 => {
                invalid.members[0].bill_id = i64::MAX;
                404
            }
            7 => {
                invalid.members[0].amount_minor_units -= 1;
                409
            }
            _ => unreachable!(),
        };
        assert_eq!(
            accept_postgres_transfer_allocation(pool, user, &invalid)
                .await
                .unwrap_err()
                .status_code(),
            expected,
            "case {case}"
        );
    }
    let other = UserId::new(insert_user(pool, "allocation-other").await? as u64).unwrap();
    sqlx::query("UPDATE bills SET standard_payload=standard_payload || '{\"currency\":\"USD\"}'::jsonb WHERE id=$1").bind(f.left_bill_id).execute(pool).await?;
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &command)
            .await
            .unwrap_err()
            .status_code(),
        409,
        "conflicting source currency cannot authorize a same-currency allocation"
    );
    assert_eq!(
        query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?["options"][0]
            ["available"],
        false
    );
    sqlx::query("UPDATE bills SET standard_payload=standard_payload-'currency' WHERE id=$1")
        .bind(f.left_bill_id)
        .execute(pool)
        .await?;
    assert_eq!(
        accept_postgres_transfer_allocation(pool, other, &command)
            .await
            .unwrap_err()
            .status_code(),
        404
    );
    assert_eq!(
        query_postgres_transfer_allocation_context(pool, other, f.left_bill_id)
            .await
            .unwrap_err()
            .status_code(),
        404
    );
    sqlx::query("CREATE FUNCTION fail_allocation_event() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic allocation failure'; END $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER fail_allocation_event BEFORE INSERT ON matching_feedback_events FOR EACH ROW EXECUTE FUNCTION fail_allocation_event()").execute(pool).await?;
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &command)
            .await
            .unwrap_err()
            .status_code(),
        500
    );
    let groups: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM import_decision_groups WHERE group_type='ledger_transfer'",
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(groups, 0);
    sqlx::query("DROP TRIGGER fail_allocation_event ON matching_feedback_events")
        .execute(pool)
        .await?;
    let mut command = command;
    command.members[0].amount_minor_units = 1000;
    command.members[1].amount_minor_units = 500;
    command.members[2].amount_minor_units = 500;
    let accepted = accept_postgres_transfer_allocation(pool, user, &command).await?;
    let group = accepted["group"]["groupId"].as_i64().unwrap();
    for (id, version) in [(0, 1), (group, 0), (group, -1)] {
        assert_eq!(
            revoke_postgres_transfer_allocation(pool, user, id, version)
                .await
                .unwrap_err()
                .status_code(),
            400
        );
    }
    let original: Value =
        sqlx::query_scalar("SELECT signal_payload FROM import_decision_groups WHERE id=$1")
            .bind(group)
            .fetch_one(pool)
            .await?;
    sqlx::query("UPDATE import_decision_groups SET signal_payload=jsonb_set(signal_payload,'{schemaVersion}','3') WHERE id=$1").bind(group).execute(pool).await?;
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, user, group, 1)
            .await
            .unwrap_err()
            .status_code(),
        409
    );
    assert_eq!(
        query_postgres_transfer_allocation_context(pool, user, f.left_bill_id)
            .await
            .unwrap_err()
            .status_code(),
        409
    );
    sqlx::query("UPDATE import_decision_groups SET signal_payload=$2 WHERE id=$1")
        .bind(group)
        .bind(&original)
        .execute(pool)
        .await?;
    sqlx::query("UPDATE accounts SET currency='USD',version=version+1 WHERE id=$1")
        .bind(command.members[0].account_id)
        .execute(pool)
        .await?;
    let stale = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    assert_eq!(
        stale["options"][0]["available"], false,
        "old currency allocations cannot be reused as new currency capacity"
    );
    assert_eq!(stale["groups"][0]["stale"], true);
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, other, group, 1)
            .await
            .unwrap_err()
            .status_code(),
        404
    );
    let mut changed = command.clone();
    changed.members[0].amount_minor_units = 1;
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &changed)
            .await
            .unwrap_err()
            .status_code(),
        409
    );
    sqlx::query("CREATE TRIGGER fail_allocation_event BEFORE INSERT ON matching_feedback_events FOR EACH ROW EXECUTE FUNCTION fail_allocation_event()").execute(pool).await?;
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, user, group, 1)
            .await
            .unwrap_err()
            .status_code(),
        500
    );
    let context = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    assert_eq!(context["groups"][0]["status"], "accepted");
    assert_eq!(context["groups"][0]["groupVersion"], 1);
    sqlx::query("DROP TRIGGER fail_allocation_event ON matching_feedback_events")
        .execute(pool)
        .await?;
    sqlx::query("UPDATE bills SET is_deleted=true,version=version+1 WHERE id=$1")
        .bind(f.right_bill_id)
        .execute(pool)
        .await?;
    assert_eq!(
        query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?["groups"][0]
            ["stale"],
        true
    );
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, user, group, 1).await?["group"]["status"],
        "rejected",
        "deleted source does not trap remaining capacity"
    );
    db.cleanup().await?;
    Ok(())
}

async fn split_fixture(
    pool: &PostgresPool,
) -> Result<(MatchingFixture, TransferAllocationCommand), Box<dyn Error>> {
    let f = prepare(pool).await?;
    sqlx::query("UPDATE bills SET amount_cents=1000 WHERE id=$1")
        .bind(f.right_bill_id)
        .execute(pool)
        .await?;
    let third:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id) SELECT user_id,occurred_at,575,'income','income',account_id,source_account_id FROM bills WHERE id=$1 RETURNING id")
        .bind(f.right_bill_id).fetch_one(pool).await?;
    let mut members = Vec::new();
    for (id, role, amount) in [
        (f.left_bill_id, "outgoing", 1575),
        (f.right_bill_id, "incoming", 1000),
        (third, "incoming", 575),
    ] {
        let row=sqlx::query("SELECT b.version,a.id,a.version AS account_version FROM bills b JOIN accounts a ON a.id=COALESCE(b.source_account_id,b.account_id) WHERE b.id=$1").bind(id).fetch_one(pool).await?;
        members.push(json!({"billId":id,"accountId":row.get::<i64,_>("id"),"role":role,"amountMinorUnits":amount,"expectedBillVersion":row.get::<i64,_>("version"),"expectedAccountVersion":row.get::<i64,_>("account_version")}));
    }
    Ok((
        f,
        serde_json::from_value(json!({"operationId":"split-1","members":members}))?,
    ))
}

#[tokio::test]
async fn allocation_accept_replay_revoke_and_concurrency_preserve_ledger(
) -> Result<(), Box<dyn Error>> {
    let Some(db) =
        postgres_test_support::isolated_postgres_database("transfer_allocations").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let (f, command) = split_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let context = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    assert_eq!(context["options"].as_array().unwrap().len(), 3);
    assert_eq!(context["options"][0]["remainingMinorUnits"], 1575);
    let before: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    let accepted = accept_postgres_transfer_allocation(pool, user, &command).await?;
    assert_eq!(accepted["group"]["allocationKind"], "split");
    assert_eq!(accepted["group"]["totalMinorUnits"], 1575);
    assert_eq!(accepted["group"]["members"][0]["remainingMinorUnits"], 0);
    let context = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    assert_eq!(context["groups"].as_array().unwrap().len(), 1);
    assert!(context["options"]
        .as_array()
        .unwrap()
        .iter()
        .all(|leg| leg["remainingMinorUnits"] == 0));
    let feedback =
        query_postgres_matching_bill_feedback_payload(pool, user, command.members[2].bill_id)
            .await?
            .unwrap();
    assert_eq!(
        feedback["events"].as_array().unwrap().len(),
        1,
        "every member can read the shared audit event"
    );
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &command).await?["replayed"],
        true
    );
    let mut competing = command.clone();
    competing.operation_id = "split-2".into();
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &competing)
            .await
            .unwrap_err()
            .status_code(),
        409
    );
    assert_eq!(
        create_postgres_manual_matching_pair(
            pool,
            user,
            f.left_bill_id,
            f.right_bill_id,
            "transfer"
        )
        .await
        .unwrap_err()
        .status_code(),
        409
    );
    let group = accepted["group"]["groupId"].as_i64().unwrap();
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, user, group, 9)
            .await
            .unwrap_err()
            .status_code(),
        409
    );
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, user, group, 1).await?["group"]["status"],
        "rejected"
    );
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, user, group, 1).await?["replayed"],
        true
    );
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &command).await?["group"]["status"],
        "rejected",
        "replaying an old operation does not reactivate it"
    );
    let mut second = competing.clone();
    second.operation_id = "split-3".into();
    let (left, right) = tokio::join!(
        accept_postgres_transfer_allocation(pool, user, &competing),
        accept_postgres_transfer_allocation(pool, user, &second)
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    let after: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(before, after);
    db.cleanup().await?;
    Ok(())
}
