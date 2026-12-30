use super::*;
use bill_analyser_db::matching::{
    accept_postgres_transfer_path, query_postgres_transfer_path_context,
    revoke_postgres_transfer_path, TransferPathCommand,
};

#[tokio::test]
async fn settlement_path_preserves_fee_fx_proof_and_atomic_capacity() -> Result<(), Box<dyn Error>>
{
    use bill_analyser_db::matching::{
        accept_postgres_transfer_allocation, query_postgres_transfer_allocation_context,
        revoke_postgres_transfer_allocation,
    };
    let Some(db) = postgres_test_support::isolated_postgres_database("path_fee_fx").await? else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = seed_matching_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let destination = insert_account(pool, f.user_id, "USD destination").await?;
    sqlx::query("UPDATE accounts SET currency='USD' WHERE id=ANY($1)")
        .bind(vec![f.bank_account_id, destination])
        .execute(pool)
        .await?;
    sqlx::query("UPDATE bills SET transaction_type=CASE WHEN id=$1 THEN 'expense' ELSE 'income' END,amount_cents=CASE WHEN id=$1 THEN 10000 ELSE 1372 END,target_account_id=NULL,transfer_target_account_id=NULL WHERE user_id=$2")
        .bind(f.left_bill_id).bind(f.user_id).execute(pool).await?;
    let category = insert_category(pool, f.user_id, "path fee FX").await?;
    let fee = insert_bill(pool,f.user_id,"2026-04-02T09:00:00Z","expense","expense",50,
        f.wallet_account_id,None,category,"bank fee",json!({"transfer_source_evidence":{"source_state":"captured","sources":[{"description":"fee receipt"}]}})).await?;
    let onward = insert_bill(
        pool,
        f.user_id,
        "2026-04-03T10:00:00Z",
        "expense",
        "transfer",
        1000,
        f.bank_account_id,
        Some(destination),
        category,
        "onward USD",
        json!({}),
    )
    .await?;
    let context = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    let pick = |id| {
        let m = context["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["billId"] == id)
            .unwrap();
        json!({"billId":id,"accountId":m["accountId"],"role":m["role"],"amountMinorUnits":m["capacityMinorUnits"],"expectedBillVersion":m["billVersion"],"expectedAccountVersion":m["accountVersion"]})
    };
    let child = accept_postgres_transfer_allocation(pool,user,&serde_json::from_value(json!({
        "operationId":"path-settlement","members":[pick(f.left_bill_id),pick(f.right_bill_id)],
        "settlement":{"externalFees":[pick(fee)],"evidence":{"includedFeeMinorUnits":200,"feeSource":"bank receipt",
            "fx":{"rate":"0.14","source":"historical quote","effectiveDate":"2026-04-02"}}}
    }))?).await?;
    let first = query_postgres_transfer_path_context(pool, user, fee).await?;
    assert_eq!(first["options"].as_array().unwrap().len(), 1);
    assert_eq!(
        first["options"][0]["expectedEvidence"]["settlement"]["fx"]["rate"],
        "0.14"
    );
    let next = query_postgres_transfer_path_context(pool, user, onward).await?;
    let command: TransferPathCommand = serde_json::from_value(
        json!({"operationId":"path-fee-fx","hops":[first["options"][0],next["options"][0]]}),
    )?;
    let before: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    let other = UserId::new(insert_user(pool, "fee-path-other").await? as u64).unwrap();
    assert!(accept_postgres_transfer_path(pool, other, &command)
        .await
        .is_err());
    for case in 0..3 {
        let mut invalid = command.clone();
        match case {
            0 => invalid.hops[0].expected_evidence["settlement"]["fx"]["rate"] = json!("0.15"),
            1 => invalid.hops[0].expected_evidence["members"][2]["fee"] = json!(false),
            _ => invalid.hops[0].expected_evidence["version"] = json!(99),
        }
        assert!(accept_postgres_transfer_path(pool, user, &invalid)
            .await
            .is_err());
    }
    sqlx::query("CREATE FUNCTION fail_fee_path_audit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic audit failure'; END $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER fail_fee_path_audit BEFORE INSERT ON matching_feedback_events FOR EACH ROW EXECUTE FUNCTION fail_fee_path_audit()").execute(pool).await?;
    assert!(accept_postgres_transfer_path(pool, user, &command)
        .await
        .is_err());
    assert_eq!(
        query_postgres_transfer_path_context(pool, user, fee).await?["paths"],
        json!([])
    );
    sqlx::query("DROP TRIGGER fail_fee_path_audit ON matching_feedback_events")
        .execute(pool)
        .await?;
    let mut rival = command.clone();
    rival.operation_id = "rival-fee-path".into();
    let (a, b) = tokio::join!(
        accept_postgres_transfer_path(pool, user, &command),
        accept_postgres_transfer_path(pool, user, &rival)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let winner = if a.is_ok() { &command } else { &rival };
    let accepted = a.or(b)?;
    let group = &accepted["group"];
    let projection = &group["projection"];
    assert!(projection["currency"].is_null());
    assert!(projection["rootAmountMinorUnits"].is_null());
    let remaining = projection["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["accountId"] == f.bank_account_id)
        .unwrap();
    assert_eq!(remaining["currency"], "USD");
    assert_eq!(remaining["unlinkedMinorUnits"], 372);
    assert_eq!(projection["hops"][0]["fees"][0]["billId"], fee);
    let fee_snapshot = group["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["billId"] == fee)
        .unwrap();
    assert_eq!(fee_snapshot["fee"], true);
    assert_eq!(fee_snapshot["allocatedMinorUnits"], 50);
    assert_eq!(
        fee_snapshot["sourceEvidence"]["sources"][0]["description"],
        "fee receipt"
    );
    for (id, expected) in [(fee, 50), (f.left_bill_id, 10000)] {
        let capacity = query_postgres_transfer_allocation_context(pool, user, id).await?;
        assert_eq!(
            capacity["options"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["billId"] == id)
                .unwrap()["reservedMinorUnits"],
            expected
        );
    }
    bill_analyser_db::upsert_postgres_user_custom_exchange_rate(pool, user, "CNY", "USD", 0.3)
        .await?;
    let replay = accept_postgres_transfer_path(pool, user, winner).await?;
    assert_eq!(replay["replayed"], true);
    assert_eq!(
        replay["group"]["projection"]["hops"][0]["settlement"]["fx"]["rate"],
        "0.14"
    );
    let after: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(before, after);
    revoke_postgres_transfer_allocation(pool, user, child["group"]["groupId"].as_i64().unwrap(), 1)
        .await?;
    assert_eq!(
        query_postgres_transfer_path_context(pool, user, onward).await?["paths"][0]["stale"],
        true
    );
    revoke_postgres_transfer_path(pool, user, group["groupId"].as_i64().unwrap(), 1).await?;
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn multi_hop_paths_keep_ledger_provenance_and_capacity_across_reentry(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("transfer_paths").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = seed_matching_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    sqlx::query("UPDATE bills SET source_account_id=$2,account_id=$2,target_account_id=$3,transfer_target_account_id=$3 WHERE id=$1")
        .bind(f.right_bill_id).bind(f.bank_account_id).bind(f.wallet_account_id).execute(pool).await?;
    let context = query_postgres_transfer_path_context(pool, user, f.left_bill_id).await?;
    let second = query_postgres_transfer_path_context(pool, user, f.right_bill_id).await?;
    let options: Vec<_> = context["options"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["options"].as_array().unwrap())
        .collect();
    let hops: Vec<_> = [f.left_bill_id, f.right_bill_id]
        .iter()
        .map(|id| {
            options
                .iter()
                .find(|option| option["kind"] == "bill" && option["id"] == *id)
                .unwrap()
        })
        .collect();
    let command: TransferPathCommand =
        serde_json::from_value(json!({"operationId":"path-first","hops":hops}))?;
    let before: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    let accepted = accept_postgres_transfer_path(pool, user, &command).await?;
    assert_eq!(accepted["group"]["kind"], "path");
    assert_eq!(
        accepted["group"]["projection"]["hops"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(accepted["group"]["stale"], false);
    let allocations = bill_analyser_db::matching::query_postgres_transfer_allocation_context(
        pool,
        user,
        f.left_bill_id,
    )
    .await?;
    assert_eq!(
        allocations["groups"],
        json!([]),
        "paths have their own display and revoke controls"
    );
    assert!(allocations["options"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["billId"] == f.left_bill_id)
        .all(|m| m["available"] == false));
    assert_eq!(
        accept_postgres_transfer_path(pool, user, &command).await?["replayed"],
        true
    );
    let mut duplicate = command.clone();
    duplicate.operation_id = "path-second".into();
    assert!(accept_postgres_transfer_path(pool, user, &duplicate)
        .await
        .is_err());
    let other = UserId::new(insert_user(pool, "path-other").await? as u64).unwrap();
    assert!(
        query_postgres_transfer_path_context(pool, other, f.left_bill_id)
            .await
            .is_err()
    );
    assert!(accept_postgres_transfer_path(pool, other, &command)
        .await
        .is_err());
    let read = query_postgres_transfer_path_context(pool, user, f.right_bill_id).await?;
    assert_eq!(read["paths"][0]["groupId"], accepted["group"]["groupId"]);
    let after: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(before, after);
    assert!(create_postgres_manual_matching_pair(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        TRANSFER_PAIR_TYPE
    )
    .await
    .is_err());
    let id = accepted["group"]["groupId"].as_i64().unwrap();
    assert!(revoke_postgres_transfer_path(pool, user, id, 2)
        .await
        .is_err());
    assert_eq!(
        revoke_postgres_transfer_path(pool, user, id, 1).await?["group"]["status"],
        "rejected"
    );
    assert_eq!(
        revoke_postgres_transfer_path(pool, user, id, 1).await?["replayed"],
        true
    );
    assert_eq!(
        accept_postgres_transfer_path(pool, user, &duplicate).await?["group"]["status"],
        "accepted"
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn paths_reference_allocations_without_reallocating_and_detect_child_revocation(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::matching::{
        accept_postgres_transfer_allocation, revoke_postgres_transfer_allocation,
        TransferAllocationCommand,
    };
    let Some(db) = postgres_test_support::isolated_postgres_database("path_child").await? else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = seed_matching_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    sqlx::query("UPDATE bills SET transaction_type=CASE WHEN id=$1 THEN 'expense' ELSE 'income' END,target_account_id=NULL,transfer_target_account_id=NULL WHERE user_id=$2").bind(f.left_bill_id).bind(f.user_id).execute(pool).await?;
    let command: TransferAllocationCommand = serde_json::from_value(
        json!({"operationId":"path-allocation","members":[
        {"billId":f.left_bill_id,"accountId":f.wallet_account_id,"role":"outgoing","amountMinorUnits":1575,"expectedBillVersion":1,"expectedAccountVersion":1},
        {"billId":f.right_bill_id,"accountId":f.bank_account_id,"role":"incoming","amountMinorUnits":1575,"expectedBillVersion":1,"expectedAccountVersion":1}]}),
    )?;
    let allocation = accept_postgres_transfer_allocation(pool, user, &command).await?;
    let category = insert_category(pool, f.user_id, "path onward").await?;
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
        "onward",
        json!({}),
    )
    .await?;
    let first = query_postgres_transfer_path_context(pool, user, f.left_bill_id).await?;
    let second = query_postgres_transfer_path_context(pool, user, onward).await?;
    let command: TransferPathCommand = serde_json::from_value(
        json!({"operationId":"child-path","hops":[first["options"][0],second["options"][0]]}),
    )?;
    let path = accept_postgres_transfer_path(pool, user, &command).await?;
    let capacity = bill_analyser_db::matching::query_postgres_transfer_allocation_context(
        pool,
        user,
        f.left_bill_id,
    )
    .await?;
    assert_eq!(
        capacity["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["billId"] == f.left_bill_id)
            .unwrap()["reservedMinorUnits"],
        1575,
        "referencing a confirmed allocation must not reserve its principal twice"
    );
    assert_eq!(path["group"]["projection"]["rootAmountMinorUnits"], 1575);
    assert_eq!(
        path["group"]["projection"]["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["accountId"] == f.bank_account_id)
            .unwrap()["unlinkedMinorUnits"],
        575
    );
    let mut duplicate = command.clone();
    duplicate.operation_id = "duplicate-child".into();
    assert!(accept_postgres_transfer_path(pool, user, &duplicate)
        .await
        .is_err());
    revoke_postgres_transfer_allocation(
        pool,
        user,
        allocation["group"]["groupId"].as_i64().unwrap(),
        1,
    )
    .await?;
    assert_eq!(
        query_postgres_transfer_path_context(pool, user, onward).await?["paths"][0]["stale"],
        true
    );
    revoke_postgres_transfer_path(pool, user, path["group"]["groupId"].as_i64().unwrap(), 1)
        .await?;
    assert!(accept_postgres_transfer_path(pool, user, &duplicate)
        .await
        .is_err());
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn path_concurrency_snapshot_conflicts_and_audit_rollback_are_atomic(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("path_atomic").await? else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = seed_matching_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let a = query_postgres_transfer_path_context(pool, user, f.left_bill_id).await?;
    let b = query_postgres_transfer_path_context(pool, user, f.right_bill_id).await?;
    let command: TransferPathCommand = serde_json::from_value(
        json!({"operationId":"atomic-path","hops":[a["options"][0],b["options"][0]]}),
    )?;
    for mutation in 0..4 {
        let mut invalid = command.clone();
        match mutation {
            0 => invalid.hops[0].expected_evidence["version"] = json!(999),
            1 => invalid.hops[0].expected_evidence["members"][0]["billVersion"] = json!(999),
            2 => invalid.operation_id = "".into(),
            _ => invalid.hops.reverse(),
        };
        assert!(accept_postgres_transfer_path(pool, user, &invalid)
            .await
            .is_err());
    }
    sqlx::query("CREATE FUNCTION fail_path_audit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'test audit unavailable'; END $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER fail_path_audit BEFORE INSERT ON matching_feedback_events FOR EACH ROW EXECUTE FUNCTION fail_path_audit()").execute(pool).await?;
    assert!(accept_postgres_transfer_path(pool, user, &command)
        .await
        .is_err());
    assert_eq!(
        query_postgres_transfer_path_context(pool, user, f.left_bill_id).await?["paths"],
        json!([])
    );
    sqlx::query("DROP TRIGGER fail_path_audit ON matching_feedback_events")
        .execute(pool)
        .await?;
    let mut second = command.clone();
    second.operation_id = "race-path".into();
    let (a, b) = tokio::join!(
        accept_postgres_transfer_path(pool, user, &command),
        accept_postgres_transfer_path(pool, user, &second)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let path = a.or(b)?;
    let id = path["group"]["groupId"].as_i64().unwrap();
    sqlx::query("UPDATE bills SET is_deleted=true,version=version+1 WHERE id=$1")
        .bind(f.right_bill_id)
        .execute(pool)
        .await?;
    assert_eq!(
        query_postgres_transfer_path_context(pool, user, f.left_bill_id).await?["paths"][0]
            ["stale"],
        true
    );
    assert_eq!(
        revoke_postgres_transfer_path(pool, user, id, 1).await?["group"]["status"],
        "rejected"
    );
    db.cleanup().await?;
    Ok(())
}
