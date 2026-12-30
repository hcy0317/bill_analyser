use super::*;
use bill_analyser_db::matching::{
    accept_postgres_transfer_allocation, query_postgres_transfer_allocation_context,
    revoke_postgres_transfer_allocation, TransferAllocationCommand,
};

fn command_member(option: &Value) -> Value {
    json!({"billId":option["billId"],"accountId":option["accountId"],"role":option["role"],"amountMinorUnits":option["capacityMinorUnits"],"expectedBillVersion":option["billVersion"],"expectedAccountVersion":option["accountVersion"]})
}

#[tokio::test]
async fn fx_settlement_keeps_historical_rate_and_rejects_changed_replays_and_concurrent_claims(
) -> Result<(), Box<dyn Error>> {
    let Some(db) =
        postgres_test_support::isolated_postgres_database("transfer_settlement_fx").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = seed_matching_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    sqlx::query("UPDATE accounts SET currency='USD' WHERE id=$1")
        .bind(f.bank_account_id)
        .execute(pool)
        .await?;
    sqlx::query("UPDATE bills SET transaction_type=CASE WHEN id=$1 THEN 'expense' ELSE 'income' END,amount_cents=CASE WHEN id=$1 THEN 10000 ELSE 1400 END,target_account_id=NULL,transfer_target_account_id=NULL WHERE user_id=$2")
        .bind(f.left_bill_id).bind(f.user_id).execute(pool).await?;
    let context = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    let members: Vec<_> = context["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(command_member)
        .collect();
    let mut request =
        json!({"operationId":"fx-statement","members":members,"settlement":{"evidence":{}}});
    assert!(accept_postgres_transfer_allocation(
        pool,
        user,
        &serde_json::from_value(request.clone())?
    )
    .await
    .is_err());
    request["settlement"]["evidence"]["fx"] =
        json!({"rate":"0.14","source":"bank FX statement","effectiveDate":"2026-04-02"});
    let command: TransferAllocationCommand = serde_json::from_value(request.clone())?;
    for case in 0..4 {
        let mut invalid = command.clone();
        match case {
            0 => invalid.operation_id.clear(),
            1 => invalid.members[0].expected_bill_version = 0,
            2 => {
                invalid.settlement.as_mut().unwrap().external_fees =
                    vec![invalid.members[1].clone()]
            }
            _ => {
                let mut missing = invalid.members[0].clone();
                missing.bill_id = i64::MAX;
                invalid.settlement.as_mut().unwrap().external_fees = vec![missing];
            }
        }
        assert!(
            accept_postgres_transfer_allocation(pool, user, &invalid)
                .await
                .is_err(),
            "case {case}"
        );
    }
    assert!(
        accept_postgres_transfer_allocation(pool, UserId::new(u64::MAX).unwrap(), &command)
            .await
            .is_err()
    );
    let mut alternative = command.clone();
    alternative.operation_id = "concurrent-fx".into();
    let (first, second) = tokio::join!(
        accept_postgres_transfer_allocation(pool, user, &command),
        accept_postgres_transfer_allocation(pool, user, &alternative)
    );
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
    let winning_id = if first.is_ok() {
        "fx-statement"
    } else {
        "concurrent-fx"
    };
    let accepted = first.or(second)?;
    request["operationId"] = json!(winning_id);
    bill_analyser_db::upsert_postgres_user_custom_exchange_rate(pool, user, "CNY", "USD", 0.15)
        .await?;
    let replay =
        accept_postgres_transfer_allocation(pool, user, &serde_json::from_value(request.clone())?)
            .await?;
    assert_eq!(
        replay["group"]["settlement"]["fx"]["rate"], "0.14",
        "today's settings must not rewrite historical evidence"
    );
    assert_eq!(
        replay["group"]["settlement"]["totalPaidByCurrency"],
        json!({"CNY":10000})
    );
    request["settlement"]["evidence"]["fx"]["rate"] = json!("0.15");
    assert!(
        accept_postgres_transfer_allocation(pool, user, &serde_json::from_value(request)?)
            .await
            .is_err()
    );
    sqlx::query("UPDATE accounts SET version=version+1,currency='EUR' WHERE id=$1")
        .bind(f.bank_account_id)
        .execute(pool)
        .await?;
    assert_eq!(
        query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?["groups"][0]
            ["stale"],
        true
    );
    assert!(accept_postgres_transfer_allocation(
        pool,
        user,
        &TransferAllocationCommand {
            operation_id: "stale-fx".into(),
            ..command
        }
    )
    .await
    .is_err());
    revoke_postgres_transfer_allocation(
        pool,
        user,
        accepted["group"]["groupId"].as_i64().unwrap(),
        1,
    )
    .await?;
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn direct_fx_requires_original_destination_amount_and_currency_evidence(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("direct_fx_evidence").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = seed_matching_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    sqlx::query("UPDATE accounts SET currency='USD' WHERE id=$1")
        .bind(f.bank_account_id)
        .execute(pool)
        .await?;
    sqlx::query("UPDATE bills SET amount_cents=10000,standard_payload=jsonb_build_object('currency','CNY') WHERE id=$1").bind(f.left_bill_id).execute(pool).await?;
    for (destination, rate, valid) in [(None, "1", false), (Some(1400), "0.14", true)] {
        if let Some(amount) = destination {
            sqlx::query("UPDATE bills SET standard_payload=standard_payload || jsonb_build_object('destination_amount_cents',$2::bigint) WHERE id=$1").bind(f.left_bill_id).bind(amount as i64).execute(pool).await?;
        }
        let context =
            query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
        if !valid {
            assert_eq!(context["options"].as_array().unwrap().iter().find(|m|m["billId"]==f.left_bill_id && m["role"]=="incoming").unwrap()["currencyConsistent"],false,"missing original FX destination amount must also block the ordinary allocation writer");
        }
        let members: Vec<_> = context["options"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["billId"] == f.left_bill_id)
            .map(command_member)
            .collect();
        let command: TransferAllocationCommand = serde_json::from_value(
            json!({"operationId":"direct-fx","members":members,"settlement":{"evidence":{"fx":{"rate":rate,"source":"original bank receipt","effectiveDate":"2026-04-02"}}}}),
        )?;
        let result = accept_postgres_transfer_allocation(pool, user, &command).await;
        assert_eq!(result.is_ok(), valid, "{result:?}");
        if let Ok(result) = result {
            revoke_postgres_transfer_allocation(
                pool,
                user,
                result["group"]["groupId"].as_i64().unwrap(),
                1,
            )
            .await?;
        }
    }
    sqlx::query("UPDATE bills SET standard_payload=standard_payload || jsonb_build_object('destination_currency','EUR') WHERE id=$1").bind(f.left_bill_id).execute(pool).await?;
    let context = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    assert_eq!(
        context["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["billId"] == f.left_bill_id && m["role"] == "incoming")
            .unwrap()["currencyConsistent"],
        false
    );
    sqlx::query("UPDATE bills SET source_account_id=NULL,account_id=NULL,standard_payload=jsonb_build_object('currency','CNY') WHERE id=$1").bind(f.left_bill_id).execute(pool).await?;
    let unknown_source =
        query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    assert_eq!(
        unknown_source["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["billId"] == f.left_bill_id && m["role"] == "incoming")
            .unwrap()["currencyConsistent"],
        false,
        "unknown source currency cannot authorize a copied destination amount"
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn settlement_explains_included_and_separate_fees_without_ledger_writes(
) -> Result<(), Box<dyn Error>> {
    let Some(db) =
        postgres_test_support::isolated_postgres_database("transfer_settlement_fees").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = seed_matching_fixture(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    sqlx::query("UPDATE bills SET transaction_type=CASE WHEN id=$1 THEN 'expense' ELSE 'income' END,amount_cents=CASE WHEN id=$1 THEN 10000 ELSE 9900 END,target_account_id=NULL,transfer_target_account_id=NULL WHERE user_id=$2")
        .bind(f.left_bill_id).bind(f.user_id).execute(pool).await?;
    let category = insert_category(pool, f.user_id, "费用/转账").await?;
    let fee = insert_bill(
        pool,
        f.user_id,
        "2026-04-02T09:00:00Z",
        "expense",
        "expense",
        50,
        f.wallet_account_id,
        None,
        category,
        "actual separate fee",
        json!({}),
    )
    .await?;
    let context = query_postgres_transfer_allocation_context(pool, user, f.left_bill_id).await?;
    let options = context["options"].as_array().unwrap();
    let pick = |id| {
        command_member(
            options
                .iter()
                .find(|option| option["billId"] == id)
                .unwrap(),
        )
    };
    let request = json!({"operationId":"settlement-fee","members":[pick(f.left_bill_id),pick(f.right_bill_id)],"settlement":{"evidence":{"includedFeeMinorUnits":100,"feeSource":"bank statement"},"externalFees":[pick(fee)]}});
    let command: TransferAllocationCommand = serde_json::from_value(request.clone())?;
    let before: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    sqlx::query("CREATE FUNCTION fail_settlement_audit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic audit failure'; END $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER fail_settlement_audit BEFORE INSERT ON matching_feedback_events FOR EACH ROW EXECUTE FUNCTION fail_settlement_audit()").execute(pool).await?;
    assert!(accept_postgres_transfer_allocation(pool, user, &command)
        .await
        .is_err());
    assert_eq!(
        query_postgres_transfer_allocation_context(pool, user, fee).await?["groups"],
        json!([])
    );
    sqlx::query("DROP TRIGGER fail_settlement_audit ON matching_feedback_events")
        .execute(pool)
        .await?;
    let accepted = accept_postgres_transfer_allocation(pool, user, &command).await?;
    assert_eq!(accepted["group"]["schemaVersion"], 4);
    assert_eq!(accepted["group"]["kind"], "settlement");
    assert_eq!(
        accepted["group"]["settlement"]["totalPaidByCurrency"]["CNY"],
        10050
    );
    assert_eq!(
        accepted["group"]["settlement"]["targetAmountMinorUnits"],
        9900
    );
    assert_eq!(
        accept_postgres_transfer_allocation(pool, user, &command).await?["replayed"],
        true
    );
    let after: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(before, after);
    let context = query_postgres_transfer_allocation_context(pool, user, fee).await?;
    assert_eq!(
        context["groups"][0]["groupId"],
        accepted["group"]["groupId"]
    );
    assert_eq!(
        context["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|option| option["billId"] == fee)
            .unwrap()["remainingMinorUnits"],
        0
    );
    let mut changed = request;
    changed["settlement"]["evidence"]["includedFeeMinorUnits"] = json!(99);
    assert!(
        accept_postgres_transfer_allocation(pool, user, &serde_json::from_value(changed)?)
            .await
            .is_err()
    );
    let id = accepted["group"]["groupId"].as_i64().unwrap();
    sqlx::query("CREATE TRIGGER fail_settlement_audit BEFORE INSERT ON matching_feedback_events FOR EACH ROW EXECUTE FUNCTION fail_settlement_audit()").execute(pool).await?;
    assert!(revoke_postgres_transfer_allocation(pool, user, id, 1)
        .await
        .is_err());
    assert_eq!(
        query_postgres_transfer_allocation_context(pool, user, fee).await?["groups"][0]["status"],
        "accepted"
    );
    sqlx::query("DROP TRIGGER fail_settlement_audit ON matching_feedback_events")
        .execute(pool)
        .await?;
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, user, id, 1).await?["group"]["status"],
        "rejected"
    );
    assert_eq!(
        revoke_postgres_transfer_allocation(pool, user, id, 1).await?["replayed"],
        true
    );
    db.cleanup().await?;
    Ok(())
}
