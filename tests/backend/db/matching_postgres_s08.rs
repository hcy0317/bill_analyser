use super::*;
use bill_analyser_core::matching::allocation::AllocationRole;
use bill_analyser_db::budgets::{BudgetExecutionFilters, BudgetForecastFilters};
use bill_analyser_db::import_staging::get_import_history_candidate_bills_for_session;
use bill_analyser_db::investment::{
    create_investment_scope, get_investment_report, InvestmentScopeDraft,
};
use bill_analyser_db::matching::{
    accept_postgres_transfer_allocation, clear_postgres_transfer_candidate_suppression,
    query_postgres_transfer_allocation_context, query_postgres_transfer_path_context,
    review_postgres_transfer_candidate, TransferAllocationCommand, TransferCandidateVersions,
};
use bill_analyser_db::statistics::{
    query_postgres_asset_trends_payload, query_postgres_category_statistics_payload,
    query_postgres_transaction_amount_period, StatisticsBillFilters,
};
use bill_analyser_db::{query_postgres_budget_execution_details, query_postgres_budget_forecast};
use chrono::NaiveDate;

#[allow(clippy::too_many_arguments)]
async fn insert_plain_bill(
    pool: &PostgresPool,
    user_id: i64,
    occurred_at: &str,
    direction: &str,
    amount_cents: i64,
    account_id: i64,
    category_id: i64,
    description: &str,
) -> Result<i64, Box<dyn Error>> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO bills (user_id, occurred_at, direction, transaction_type, amount_cents, account_id, source_account_id, category_id, description, standard_payload) VALUES ($1, $2::timestamptz, $3, $3, $4, $5, $5, $6, $7, '{}'::jsonb) RETURNING id",
    )
    .bind(user_id)
    .bind(occurred_at)
    .bind(direction)
    .bind(amount_cents)
    .bind(account_id)
    .bind(category_id)
    .bind(description)
    .fetch_one(pool)
    .await?;
    Ok(id)
}

fn alloc_member(opt: &Value, amount_minor_units: i64) -> Value {
    json!({
        "billId": opt["billId"],
        "accountId": opt["accountId"],
        "role": opt["role"],
        "amountMinorUnits": amount_minor_units,
        "expectedBillVersion": opt["billVersion"],
        "expectedAccountVersion": opt["accountVersion"],
    })
}

#[tokio::test]
async fn s08_post_import_transfer_relations_reconcile_statistics_budgets_and_investments(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("s08_accounting").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let user_id = insert_user(pool, "s08_accounting").await?;
    let user = UserId::new(user_id as u64).unwrap();
    let bank = insert_account(pool, user_id, "Bank").await?;
    let bank2 = insert_account(pool, user_id, "Bank2").await?;
    let broker1 = insert_account(pool, user_id, "Broker1").await?;
    let broker2 = insert_account(pool, user_id, "Broker2").await?;
    let exp_cat = insert_category(pool, user_id, "日常/消费").await?;
    let inc_cat: i64 = sqlx::query_scalar(
        "INSERT INTO categories (user_id, name, category_type, path) VALUES ($1, '入账', 'income', '收入/入账') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    sqlx::query(
        "INSERT INTO budgets (user_id, name, category, period_type, amount_cents, start_date, end_date, currency) VALUES ($1, '日常预算', '日常', 'monthly', 50000, '2026-05-01', '2026-05-31', 'CNY')",
    )
    .bind(user_id)
    .execute(pool)
    .await?;

    let start_ts = chrono::DateTime::parse_from_rfc3339("2026-05-01T00:00:00Z")?.timestamp();
    let end_ts = chrono::DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z")?.timestamp();
    let scope = create_investment_scope(
        pool,
        user,
        &InvestmentScopeDraft {
            name: "S08 Portfolio".into(),
            account_ids: vec![broker1, broker2],
            currency: "CNY".into(),
            start_time: start_ts,
        },
    )
    .await?;

    // 1) 1:1 Bank -> Broker1 pair (10000 cents)
    let p1_out = insert_plain_bill(
        pool,
        user_id,
        "2026-05-05T10:00:00Z",
        "expense",
        10000,
        bank,
        exp_cat,
        "bank out",
    )
    .await?;
    let p1_in = insert_plain_bill(
        pool,
        user_id,
        "2026-05-05T10:01:00Z",
        "income",
        10000,
        broker1,
        inc_cat,
        "broker in",
    )
    .await?;

    let before_period = query_postgres_transaction_amount_period(
        pool,
        user,
        start_ts,
        end_ts,
        "2026-05-01".into(),
        "2026-05-31".into(),
    )
    .await?;
    assert_eq!(before_period.amounts[0].expense_amount_cents, 10000);
    assert_eq!(before_period.amounts[0].income_amount_cents, 10000);
    let before_inv = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert_eq!(before_inv.summary.investment_income_minor_units, 10000);
    assert_eq!(before_inv.summary.contributions_minor_units, 0);

    let cand_payload = query_postgres_matching_bill_candidates_payload(pool, user, p1_out)
        .await?
        .unwrap();
    let expected_v: TransferCandidateVersions =
        serde_json::from_value(cand_payload["candidates"][0]["expectedTransferState"].clone())?;
    let accepted_pair =
        review_postgres_transfer_candidate(pool, user, p1_out, p1_in, "accept", &expected_v)
            .await?;

    // After 1:1 accept: stats/budgets exclude both legs; asset trends keep raw balances; investment report counts contribution!
    let after_p1 = query_postgres_transaction_amount_period(
        pool,
        user,
        start_ts,
        end_ts,
        "2026-05-01".into(),
        "2026-05-31".into(),
    )
    .await?;
    assert!(
        after_p1.amounts.is_empty(),
        "paired legs must be excluded: {after_p1:?}"
    );
    let cat_stats = query_postgres_category_statistics_payload(
        pool,
        user,
        &StatisticsBillFilters {
            start_date: Some("2026-05-01".into()),
            end_date: Some("2026-05-31".into()),
            ..Default::default()
        },
    )
    .await?;
    assert!(cat_stats.is_empty());
    let asset_trends = query_postgres_asset_trends_payload(
        pool,
        user,
        NaiveDate::from_ymd_opt(2026, 5, 1).unwrap(),
        NaiveDate::from_ymd_opt(2026, 5, 6).unwrap(),
    )
    .await?;
    let last_day = asset_trends["items"].as_array().unwrap().last().unwrap();
    let closing_for = |acct: i64| {
        let key = acct.to_string();
        last_day["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["accountId"].as_str() == Some(key.as_str()))
            .unwrap()["accountClosingBalanceCents"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(closing_for(bank), -10000, "raw account delta preserved");
    assert_eq!(closing_for(broker1), 10000, "raw account delta preserved");

    let exec_details = query_postgres_budget_execution_details(
        pool,
        user,
        &BudgetExecutionFilters {
            budget_type: 3,
            start_date: Some("2026-05-01".into()),
            end_date: Some("2026-05-31".into()),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(exec_details[0]["spent_amount_cents"], 0);
    let forecast = query_postgres_budget_forecast(
        pool,
        user,
        &BudgetForecastFilters {
            budget_type: 3,
            period_type: "monthly".into(),
            start_date: "2026-05-01".into(),
            end_date: "2026-05-31".into(),
            forecast_strategy: "historical_average".into(),
            history_periods: 3,
        },
    )
    .await?;
    let daily_forecast = forecast.iter().find(|item| item["category"] == "日常");
    assert!(
        daily_forecast.is_none() || daily_forecast.unwrap()["current_spent_cents"] == 0,
        "forecast must exclude paired transfer: {forecast:?}"
    );

    let inv_p1 = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert_eq!(inv_p1.summary.contributions_minor_units, 10000);
    assert_eq!(inv_p1.summary.investment_income_minor_units, 0);
    assert_eq!(inv_p1.movement_count, 1);
    assert_ne!(inv_p1.basis_token, before_inv.basis_token);

    // 2) Internal investment scope pair Broker1 -> Broker2 (4000 cents)
    let p2_out = insert_plain_bill(
        pool,
        user_id,
        "2026-05-06T10:00:00Z",
        "expense",
        4000,
        broker1,
        exp_cat,
        "internal out",
    )
    .await?;
    let p2_in = insert_plain_bill(
        pool,
        user_id,
        "2026-05-06T10:01:00Z",
        "income",
        4000,
        broker2,
        inc_cat,
        "internal in",
    )
    .await?;
    create_postgres_manual_matching_pair(pool, user, p2_out, p2_in, "investment").await?;
    let inv_p2 = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert_eq!(inv_p2.summary.internal_transfers_minor_units, 4000);
    assert_eq!(inv_p2.summary.contributions_minor_units, 10000);
    assert_eq!(inv_p2.summary.withdrawals_minor_units, 0);
    assert_eq!(inv_p2.summary.investment_income_minor_units, 0);
    assert_eq!(inv_p2.summary.investment_expenses_minor_units, 0);

    // 3) Partial 1:2 split allocation (schemaVersion=2): Bank 8000 -> Broker1 3000 + Bank2 2000 (3000 unallocated expense remains!)
    let s_out = insert_plain_bill(
        pool,
        user_id,
        "2026-05-10T10:00:00Z",
        "expense",
        8000,
        bank,
        exp_cat,
        "split out",
    )
    .await?;
    let s_in_broker = insert_plain_bill(
        pool,
        user_id,
        "2026-05-10T10:02:00Z",
        "income",
        3000,
        broker1,
        inc_cat,
        "split broker",
    )
    .await?;
    let s_in_bank2 = insert_plain_bill(
        pool,
        user_id,
        "2026-05-10T10:03:00Z",
        "income",
        2000,
        bank2,
        inc_cat,
        "split bank2",
    )
    .await?;
    let ctx = query_postgres_transfer_allocation_context(pool, user, s_out).await?;
    let find_opt = |id: i64| {
        ctx["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["billId"] == id)
            .unwrap()
            .clone()
    };
    let split_cmd: TransferAllocationCommand = serde_json::from_value(json!({
        "operationId": "s08-split",
        "members": [
            alloc_member(&find_opt(s_out), 5000),
            alloc_member(&find_opt(s_in_broker), 3000),
            alloc_member(&find_opt(s_in_bank2), 2000),
        ],
    }))?;
    accept_postgres_transfer_allocation(pool, user, &split_cmd).await?;

    let after_split = query_postgres_transaction_amount_period(
        pool,
        user,
        start_ts,
        end_ts,
        "2026-05-01".into(),
        "2026-05-31".into(),
    )
    .await?;
    assert_eq!(after_split.amounts[0].expense_amount_cents, 3000);
    assert_eq!(after_split.amounts[0].income_amount_cents, 0);
    let exec_split = query_postgres_budget_execution_details(
        pool,
        user,
        &BudgetExecutionFilters {
            budget_type: 3,
            start_date: Some("2026-05-01".into()),
            end_date: Some("2026-05-31".into()),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(exec_split[0]["spent_amount_cents"], 3000);
    let inv_split = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert_eq!(inv_split.summary.contributions_minor_units, 13000);

    // 4) Settlement (schemaVersion=4) with includedFee=100 + external fee bill=50 on Broker1 (fee=true preserved!)
    let st_out = insert_plain_bill(
        pool,
        user_id,
        "2026-05-12T10:00:00Z",
        "expense",
        5000,
        bank,
        exp_cat,
        "settle out",
    )
    .await?;
    let st_in = insert_plain_bill(
        pool,
        user_id,
        "2026-05-12T10:01:00Z",
        "income",
        4900,
        broker1,
        inc_cat,
        "settle in",
    )
    .await?;
    let st_fee = insert_plain_bill(
        pool,
        user_id,
        "2026-05-12T10:01:00Z",
        "expense",
        50,
        broker1,
        exp_cat,
        "wire fee",
    )
    .await?;
    let st_ctx = query_postgres_transfer_allocation_context(pool, user, st_out).await?;
    let find_st = |id: i64| {
        st_ctx["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["billId"] == id)
            .unwrap()
            .clone()
    };
    let settle_cmd: TransferAllocationCommand = serde_json::from_value(json!({
        "operationId": "s08-settle",
        "members": [
            alloc_member(&find_st(st_out), 5000),
            alloc_member(&find_st(st_in), 4900),
        ],
        "settlement": {
            "evidence": {"includedFeeMinorUnits": 100, "feeSource": "bank fee statement"},
            "externalFees": [alloc_member(&find_st(st_fee), 50)],
        },
    }))?;
    accept_postgres_transfer_allocation(pool, user, &settle_cmd).await?;

    let after_settle = query_postgres_transaction_amount_period(
        pool,
        user,
        start_ts,
        end_ts,
        "2026-05-01".into(),
        "2026-05-31".into(),
    )
    .await?;
    // 3000 unallocated from split + 50 external fee preserved!
    assert_eq!(after_settle.amounts[0].expense_amount_cents, 3050);
    assert_eq!(after_settle.amounts[0].income_amount_cents, 0);
    let inv_settle = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert_eq!(inv_settle.summary.contributions_minor_units, 18000);
    assert_eq!(inv_settle.summary.investment_expenses_minor_units, 50);

    // 5) N:1 merge allocation (2 Broker outflows -> 1 Bank inflow = withdrawal + partial residual on Broker1)
    let m_out1 = insert_plain_bill(
        pool,
        user_id,
        "2026-05-15T10:00:00Z",
        "expense",
        2500,
        broker1,
        exp_cat,
        "redeem1",
    )
    .await?;
    let m_out2 = insert_plain_bill(
        pool,
        user_id,
        "2026-05-15T10:01:00Z",
        "expense",
        1500,
        broker2,
        exp_cat,
        "redeem2",
    )
    .await?;
    let m_in = insert_plain_bill(
        pool,
        user_id,
        "2026-05-15T10:02:00Z",
        "income",
        3500,
        bank,
        inc_cat,
        "bank redeem",
    )
    .await?;
    let m_ctx = query_postgres_transfer_allocation_context(pool, user, m_in).await?;
    let find_m = |id: i64| {
        m_ctx["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["billId"] == id)
            .unwrap()
            .clone()
    };
    let merge_cmd: TransferAllocationCommand = serde_json::from_value(json!({
        "operationId": "s08-merge",
        "members": [
            alloc_member(&find_m(m_out1), 2000),
            alloc_member(&find_m(m_out2), 1500),
            alloc_member(&find_m(m_in), 3500),
        ],
    }))?;
    accept_postgres_transfer_allocation(pool, user, &merge_cmd).await?;
    let inv_merge = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert_eq!(inv_merge.summary.withdrawals_minor_units, 3500);
    // 50 external fee + 500 unallocated residual expense on Broker1!
    assert_eq!(inv_merge.summary.investment_expenses_minor_units, 550);

    // 6) Revoking Pair 1 restores Bank/Broker1 immediately in statistics, budgets, and investment report
    let pair_id = accepted_pair["pair"]["id"].as_i64().unwrap();
    let expected_pair = bill_analyser_db::matching::MatchingPairExpectedState {
        pair_version: accepted_pair["pair"]["version"].as_i64().unwrap(),
        group_version: accepted_pair["pair"]["relation"]["groupVersion"].as_i64(),
    };
    delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&expected_pair)).await?;
    let after_revoke = query_postgres_transaction_amount_period(
        pool,
        user,
        start_ts,
        end_ts,
        "2026-05-01".into(),
        "2026-05-31".into(),
    )
    .await?;
    // 3050 + 500 residual + 10000 restored Bank expense = 13550; 10000 restored Broker1 income
    assert_eq!(after_revoke.amounts[0].expense_amount_cents, 13550);
    assert_eq!(after_revoke.amounts[0].income_amount_cents, 10000);
    let inv_revoke = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert_eq!(inv_revoke.summary.contributions_minor_units, 8000);
    assert_eq!(inv_revoke.summary.investment_income_minor_units, 10000);

    // 7) Mixed-scope FX/fee 1:2 split flags currency_evidence_missing instead of guessing attribution
    let fx_out = insert_plain_bill(
        pool,
        user_id,
        "2026-05-20T10:00:00Z",
        "expense",
        6000,
        bank,
        exp_cat,
        "fx split out",
    )
    .await?;
    let fx_in_b = insert_plain_bill(
        pool,
        user_id,
        "2026-05-20T10:01:00Z",
        "income",
        3000,
        broker1,
        inc_cat,
        "fx split broker",
    )
    .await?;
    let fx_in_o = insert_plain_bill(
        pool,
        user_id,
        "2026-05-20T10:01:00Z",
        "income",
        2900,
        bank2,
        inc_cat,
        "fx split bank2",
    )
    .await?;
    let fx_ctx = query_postgres_transfer_allocation_context(pool, user, fx_out).await?;
    let find_fx = |id: i64| {
        fx_ctx["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["billId"] == id)
            .unwrap()
            .clone()
    };
    let fx_split_cmd: TransferAllocationCommand = serde_json::from_value(json!({
        "operationId": "s08-mixed-fee-split",
        "members": [
            alloc_member(&find_fx(fx_out), 6000),
            alloc_member(&find_fx(fx_in_b), 3000),
            alloc_member(&find_fx(fx_in_o), 2900),
        ],
        "settlement": {
            "evidence": {"includedFeeMinorUnits": 100, "feeSource": "bank fee"},
            "externalFees": [],
        },
    }))?;
    accept_postgres_transfer_allocation(pool, user, &fx_split_cmd).await?;
    let inv_mixed = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert!(!inv_mixed.summary.cash_flows_complete);
    assert!(inv_mixed
        .summary
        .issues
        .iter()
        .any(|i| i.reason == "currency_evidence_missing"));

    // 8) All-in-scope 1:2 fee split aggregates cleanly without ambiguity
    let scope_b1 = insert_plain_bill(
        pool,
        user_id,
        "2026-05-22T10:00:00Z",
        "expense",
        4000,
        bank,
        exp_cat,
        "allin out",
    )
    .await?;
    let scope_in1 = insert_plain_bill(
        pool,
        user_id,
        "2026-05-22T10:01:00Z",
        "income",
        2000,
        broker1,
        inc_cat,
        "allin b1",
    )
    .await?;
    let scope_in2 = insert_plain_bill(
        pool,
        user_id,
        "2026-05-22T10:01:00Z",
        "income",
        1900,
        broker2,
        inc_cat,
        "allin b2",
    )
    .await?;
    let all_ctx = query_postgres_transfer_allocation_context(pool, user, scope_b1).await?;
    let find_all = |id: i64| {
        all_ctx["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["billId"] == id)
            .unwrap()
            .clone()
    };
    let all_in_cmd: TransferAllocationCommand = serde_json::from_value(json!({
        "operationId": "s08-allin-fee-split",
        "members": [
            alloc_member(&find_all(scope_b1), 4000),
            alloc_member(&find_all(scope_in1), 2000),
            alloc_member(&find_all(scope_in2), 1900),
        ],
        "settlement": {
            "evidence": {"includedFeeMinorUnits": 100, "feeSource": "bank fee"},
            "externalFees": [],
        },
    }))?;
    accept_postgres_transfer_allocation(pool, user, &all_in_cmd).await?;
    let inv_all = get_investment_report(pool, user, scope.id, None, end_ts).await?;
    assert_eq!(inv_all.summary.contributions_minor_units, 12000);

    let _ = AllocationRole::Outgoing;
    db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn s08_cross_midnight_undo_suppression_pair_scoped_history_and_ranked_read_paths(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("s08_matching_p1").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let user_id = insert_user(pool, "s08_matching_p1").await?;
    let user = UserId::new(user_id as u64).unwrap();
    let wallet = insert_account(pool, user_id, "Wallet").await?;
    let bank = insert_account(pool, user_id, "Bank").await?;
    let cat = insert_category(pool, user_id, "日常/转账").await?;

    // 1) Cross-midnight pair (23:59:50+08 -> 00:00:05+08 = 15s apart across Asia/Shanghai midnight)
    let late = insert_plain_bill(
        pool,
        user_id,
        "2026-05-01 23:59:50+08",
        "expense",
        25000,
        wallet,
        cat,
        "midnight out",
    )
    .await?;
    let early = insert_plain_bill(
        pool,
        user_id,
        "2026-05-02 00:00:05+08",
        "income",
        25000,
        bank,
        cat,
        "midnight in",
    )
    .await?;
    let payload = query_postgres_matching_bill_candidates_payload(pool, user, late)
        .await?
        .unwrap();
    assert_eq!(
        payload["candidates"].as_array().unwrap().len(),
        1,
        "cross-midnight candidate missing: {payload}"
    );
    assert_eq!(payload["candidates"][0]["billId"], early);
    assert!(payload["suppressedCandidates"]
        .as_array()
        .unwrap()
        .is_empty());

    // 2) Reject (late, early) -> moves to suppressedCandidates, AND does NOT disqualify `late` in import history!
    let expected: TransferCandidateVersions =
        serde_json::from_value(payload["candidates"][0]["expectedTransferState"].clone())?;
    review_postgres_transfer_candidate(pool, user, late, early, "reject", &expected).await?;
    let after_reject = query_postgres_matching_bill_candidates_payload(pool, user, late)
        .await?
        .unwrap();
    assert!(after_reject["candidates"].as_array().unwrap().is_empty());
    assert_eq!(
        after_reject["suppressedCandidates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(after_reject["suppressedCandidates"][0]["billId"], early);
    assert_eq!(after_reject["suppressedCandidates"][0]["suppressed"], true);

    let session_id = format!("s08-history-session-{user_id}");
    sqlx::query(
        "INSERT INTO import_sessions (session_key, user_id, status) VALUES ($1, $2, 'preview')",
    )
    .bind(&session_id)
    .bind(user_id)
    .execute(pool)
    .await?;
    let history_rows = get_import_history_candidate_bills_for_session(pool, &session_id, user)?;
    let late_id_str = late.to_string();
    let late_history = history_rows
        .iter()
        .find(|r| r.bill.id.as_deref() == Some(late_id_str.as_str()))
        .unwrap();
    assert_eq!(
        late_history.bill.transfer_account_currency.as_deref(),
        Some("CNY"),
        "pair-scoped suppression must not disqualify a bill from future import counterparts"
    );

    // 3) Undo suppression with invalid version -> BadRequest; stale version -> Conflict; valid -> OK + idempotent replay
    let bad_versions = TransferCandidateVersions {
        bill_version: 0,
        candidate_bill_version: 1,
        account_version: 1,
        candidate_account_version: 1,
    };
    let first_sup_id = after_reject["suppressedCandidates"][0]["suppressionId"]
        .as_i64()
        .expect("suppressionId must be present");
    assert!(clear_postgres_transfer_candidate_suppression(
        pool,
        user,
        late,
        early,
        Some(&bad_versions),
        Some(first_sup_id)
    )
    .await
    .is_err());
    assert!(clear_postgres_transfer_candidate_suppression(
        pool,
        user,
        late,
        early,
        Some(&expected),
        Some(0)
    )
    .await
    .is_err());
    let stale_versions = TransferCandidateVersions {
        bill_version: 99,
        ..expected.clone()
    };
    assert!(clear_postgres_transfer_candidate_suppression(
        pool,
        user,
        late,
        early,
        Some(&stale_versions),
        Some(first_sup_id)
    )
    .await
    .is_err());
    let cleared = clear_postgres_transfer_candidate_suppression(
        pool,
        user,
        late,
        early,
        Some(&expected),
        Some(first_sup_id),
    )
    .await?;
    assert_eq!(cleared["cleared"], true);
    assert_eq!(cleared["replayed"], false);
    let replayed = clear_postgres_transfer_candidate_suppression(
        pool,
        user,
        late,
        early,
        None,
        Some(first_sup_id),
    )
    .await?;
    assert_eq!(replayed["replayed"], true);
    review_postgres_transfer_candidate(pool, user, late, early, "reject", &expected).await?;
    assert!(clear_postgres_transfer_candidate_suppression(
        pool,
        user,
        late,
        early,
        Some(&expected),
        Some(first_sup_id)
    )
    .await
    .is_err());
    let clear_new =
        clear_postgres_transfer_candidate_suppression(pool, user, late, early, None, None).await?;
    assert_eq!(clear_new["cleared"], true);
    assert_eq!(clear_new["replayed"], false);
    let restored = query_postgres_matching_bill_candidates_payload(pool, user, late)
        .await?
        .unwrap();
    assert_eq!(restored["candidates"].as_array().unwrap().len(), 1);
    assert!(restored["suppressedCandidates"]
        .as_array()
        .unwrap()
        .is_empty());

    // 4) Allocation context ranks T+4 opposite-direction different-account counterpart inside top 100 despite >100 daily noise expenses
    let anchor = insert_plain_bill(
        pool,
        user_id,
        "2026-06-01 10:00:00+08",
        "expense",
        88888,
        wallet,
        cat,
        "t+4 out",
    )
    .await?;
    let t_plus_4 = insert_plain_bill(
        pool,
        user_id,
        "2026-06-05 11:00:00+08",
        "income",
        88888,
        bank,
        cat,
        "t+4 in",
    )
    .await?;
    for idx in 0..105 {
        let minute = idx % 60;
        let hour = 10 + (idx / 60);
        let ts = format!("2026-06-02 {hour:02}:{minute:02}:00+08");
        insert_plain_bill(
            pool,
            user_id,
            &ts,
            "expense",
            1500 + idx,
            wallet,
            cat,
            "coffee noise",
        )
        .await?;
    }
    let alloc_ctx = query_postgres_transfer_allocation_context(pool, user, anchor).await?;
    assert_eq!(alloc_ctx["candidatesTruncated"], true);
    let option_ids: Vec<i64> = alloc_ctx["options"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["billId"].as_i64())
        .collect();
    assert!(option_ids.contains(&anchor));
    assert!(
        option_ids.contains(&t_plus_4),
        "T+4 matching counterpart must survive top-100 ranking"
    );
    assert_eq!(
        option_ids[1], t_plus_4,
        "T+4 exact-amount opposite-direction counterpart must rank immediately after anchor"
    );

    // 5) Batched lock-free path context loads direct transfer bill + accepted pair group cleanly
    review_postgres_transfer_candidate(pool, user, late, early, "accept", &expected).await?;
    let path_ctx = query_postgres_transfer_path_context(pool, user, late).await?;
    assert_eq!(path_ctx["options"].as_array().unwrap().len(), 1);
    assert_eq!(path_ctx["options"][0]["kind"], "group");

    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn s08_r2_period_additivity_mixed_explicit_group_external_account_basis_and_fee_window(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("s08_r2_guards").await? else {
        return Ok(());
    };
    let pool = &db.pool;
    let user_id = insert_user(pool, "s08_r2_guards").await?;
    let user = UserId::new(user_id as u64).unwrap();
    let bank = insert_account(pool, user_id, "Bank").await?;
    let broker = insert_account(pool, user_id, "Broker").await?;
    let exp_cat = insert_category(pool, user_id, "日常/转出").await?;
    let inc_cat: i64 = sqlx::query_scalar(
        "INSERT INTO categories (user_id, name, category_type, path) VALUES ($1, '入账', 'income', '收入/入账') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    let may_start = chrono::DateTime::parse_from_rfc3339("2026-05-01T00:00:00Z")?.timestamp();
    let may_end = chrono::DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z")?.timestamp();
    let june_end = chrono::DateTime::parse_from_rfc3339("2026-06-30T23:59:59Z")?.timestamp();
    let july_end = chrono::DateTime::parse_from_rfc3339("2026-07-31T23:59:59Z")?.timestamp();
    let scope = create_investment_scope(
        pool,
        user,
        &InvestmentScopeDraft {
            name: "R2 Portfolio".into(),
            account_ids: vec![broker],
            currency: "CNY".into(),
            start_time: may_start,
        },
    )
    .await?;

    // 1) Cross-period split additivity: Bank 10000 (May 30) -> Broker 4000 (May 31) + Broker 6000 (June 2)
    let sp_out = insert_plain_bill(
        pool,
        user_id,
        "2026-05-30T10:00:00Z",
        "expense",
        10000,
        bank,
        exp_cat,
        "split out",
    )
    .await?;
    let sp_may = insert_plain_bill(
        pool,
        user_id,
        "2026-05-31T10:00:00Z",
        "income",
        4000,
        broker,
        inc_cat,
        "split may",
    )
    .await?;
    let sp_jun = insert_plain_bill(
        pool,
        user_id,
        "2026-06-02T10:00:00Z",
        "income",
        6000,
        broker,
        inc_cat,
        "split jun",
    )
    .await?;
    let ctx = query_postgres_transfer_allocation_context(pool, user, sp_out).await?;
    let find_opt = |id: i64| {
        ctx["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["billId"] == id)
            .unwrap()
            .clone()
    };
    let split_cmd: TransferAllocationCommand = serde_json::from_value(json!({
        "operationId": "r2-cross-period-split",
        "members": [
            alloc_member(&find_opt(sp_out), 10000),
            alloc_member(&find_opt(sp_may), 4000),
            alloc_member(&find_opt(sp_jun), 6000),
        ],
    }))?;
    accept_postgres_transfer_allocation(pool, user, &split_cmd).await?;

    let rep_may = get_investment_report(pool, user, scope.id, Some(may_start), may_end).await?;
    let rep_jun = get_investment_report(pool, user, scope.id, Some(may_end), june_end).await?;
    assert_eq!(
        rep_may.summary.contributions_minor_units, 4000,
        "May must only count May leg"
    );
    assert_eq!(
        rep_jun.summary.contributions_minor_units, 6000,
        "June must only count June leg"
    );
    assert_eq!(
        rep_may.summary.contributions_minor_units + rep_jun.summary.contributions_minor_units,
        10000
    );

    // 2) External fee bill in July for a June settlement must NOT pull June principal into July
    let j_out = insert_plain_bill(
        pool,
        user_id,
        "2026-06-29T10:00:00Z",
        "expense",
        5000,
        bank,
        exp_cat,
        "jun settle out",
    )
    .await?;
    let j_in = insert_plain_bill(
        pool,
        user_id,
        "2026-06-29T10:01:00Z",
        "income",
        5000,
        broker,
        inc_cat,
        "jun settle in",
    )
    .await?;
    let july_fee = insert_plain_bill(
        pool,
        user_id,
        "2026-07-02T10:00:00Z",
        "expense",
        50,
        broker,
        exp_cat,
        "july wire fee",
    )
    .await?;
    let j_ctx = query_postgres_transfer_allocation_context(pool, user, j_out).await?;
    let find_j = |id: i64| {
        j_ctx["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["billId"] == id)
            .unwrap()
            .clone()
    };
    let fee_cmd: TransferAllocationCommand = serde_json::from_value(json!({
        "operationId": "r2-july-fee-settlement",
        "members": [
            alloc_member(&find_j(j_out), 5000),
            alloc_member(&find_j(j_in), 5000),
        ],
        "settlement": {
            "evidence": {"includedFeeMinorUnits": 0, "feeSource": "july fee statement"},
            "externalFees": [alloc_member(&find_j(july_fee), 50)],
        },
    }))?;
    accept_postgres_transfer_allocation(pool, user, &fee_cmd).await?;
    let rep_jul = get_investment_report(pool, user, scope.id, Some(june_end), july_end).await?;
    assert_eq!(
        rep_jul.summary.contributions_minor_units, 0,
        "fee-only month must not synthesize principal"
    );
    assert_eq!(rep_jul.summary.investment_expenses_minor_units, 50);

    // 3) External paired account currency change must invalidate basis_token
    let pair_out = insert_plain_bill(
        pool,
        user_id,
        "2026-07-10T10:00:00Z",
        "expense",
        2000,
        bank,
        exp_cat,
        "ext acct out",
    )
    .await?;
    let pair_in = insert_plain_bill(
        pool,
        user_id,
        "2026-07-10T10:01:00Z",
        "income",
        2000,
        broker,
        inc_cat,
        "ext acct in",
    )
    .await?;
    create_postgres_manual_matching_pair(pool, user, pair_out, pair_in, "transfer").await?;
    let before_currency_change =
        get_investment_report(pool, user, scope.id, Some(june_end), july_end).await?;
    assert_eq!(
        before_currency_change.summary.contributions_minor_units,
        2000
    );
    sqlx::query("UPDATE accounts SET currency='USD', version=version+1 WHERE id=$1")
        .bind(bank)
        .execute(pool)
        .await?;
    let after_currency_change =
        get_investment_report(pool, user, scope.id, Some(june_end), july_end).await?;
    assert_ne!(
        before_currency_change.basis_token, after_currency_change.basis_token,
        "changing out-of-scope counterpart account currency must invalidate basis_token"
    );
    assert!(!after_currency_change.summary.cash_flows_complete);
    sqlx::query("UPDATE accounts SET currency='CNY', version=version+1 WHERE id=$1")
        .bind(bank)
        .execute(pool)
        .await?;

    // 4) Mixed explicit transfer (Bank->Broker) + plain expense allocation must fail closed, never double-count 100->200
    let explicit_tr: i64 = sqlx::query_scalar(
        "INSERT INTO bills (user_id, occurred_at, direction, transaction_type, amount_cents, account_id, source_account_id, target_account_id, description, standard_payload) VALUES ($1, '2026-07-15T10:00:00Z'::timestamptz, 'expense', 'transfer', 10000, $2, $2, $3, 'explicit A->B', '{}'::jsonb) RETURNING id",
    )
    .bind(user_id)
    .bind(bank)
    .bind(broker)
    .fetch_one(pool)
    .await?;
    let extra_out = insert_plain_bill(
        pool,
        user_id,
        "2026-07-15T10:01:00Z",
        "expense",
        10000,
        bank,
        exp_cat,
        "plain out C",
    )
    .await?;
    let mix_ctx = query_postgres_transfer_allocation_context(pool, user, extra_out).await?;
    let tr_incoming = mix_ctx["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["billId"] == explicit_tr && o["role"] == "incoming")
        .unwrap()
        .clone();
    let plain_outgoing = mix_ctx["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["billId"] == extra_out && o["role"] == "outgoing")
        .unwrap()
        .clone();
    let mixed_cmd: TransferAllocationCommand = serde_json::from_value(json!({
        "operationId": "r2-mixed-explicit-leg",
        "members": [
            alloc_member(&plain_outgoing, 10000),
            alloc_member(&tr_incoming, 10000),
        ],
    }))?;
    accept_postgres_transfer_allocation(pool, user, &mixed_cmd).await?;
    let rep_mixed = get_investment_report(pool, user, scope.id, Some(june_end), july_end).await?;
    // Must NOT double-count 10000 into 20000 (contributions = 2000 from pair + 10000 from explicit transfer = 12000)
    assert_eq!(rep_mixed.summary.contributions_minor_units, 12000);
    assert!(!rep_mixed.summary.cash_flows_complete);
    assert!(rep_mixed
        .summary
        .issues
        .iter()
        .any(|i| i.reason == "mixed_transfer_relation_ambiguous"));

    db.cleanup().await?;
    Ok(())
}
