use std::error::Error;

use bill_analyser_core::UserId;
use bill_analyser_db::investment::{
    close_investment_scope, close_investment_scope_with_offset, create_investment_scope,
    delete_investment_scope, delete_investment_snapshot, get_investment_report,
    get_investment_report_with_offset, list_investment_scopes, put_investment_snapshot,
    remove_investment_fee, reopen_investment_scope, set_investment_fee, InvestmentCloseRequest,
    InvestmentError, InvestmentScopeDraft, InvestmentSnapshotDraft,
};

mod postgres_test_support;

type TestResult = Result<(), Box<dyn Error>>;
const START: i64 = 1_735_689_600;
const END: i64 = START + 86400;

async fn account(
    pool: &bill_analyser_db::PostgresPool,
    user: i64,
    currency: &str,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("INSERT INTO accounts (user_id,name,currency) SELECT $1,'投资-'||COUNT(*)::text,$2 FROM accounts WHERE user_id=$1 RETURNING id")
        .bind(user).bind(currency).fetch_one(pool).await
}

fn draft(account: i64) -> InvestmentScopeDraft {
    InvestmentScopeDraft {
        name: "组合".into(),
        account_ids: vec![account],
        currency: "CNY".into(),
        start_time: START,
    }
}

fn closing(report: &bill_analyser_db::investment::InvestmentReport) -> InvestmentCloseRequest {
    InvestmentCloseRequest {
        expected_version: report.scope.version,
        end_time: report.end_time,
        basis_token: report.basis_token.clone(),
        confirm_complete_cash_flows: true,
        confirm_zero_opening_assets: true,
        confirm_no_remaining_assets: true,
    }
}

#[tokio::test]
async fn validates_scope_members_snapshots_and_conflicting_writers() -> TestResult {
    let db = postgres_test_support::isolated_postgres_database("investment_validation")
        .await?
        .ok_or("test database required")?;
    let user: i64 = sqlx::query_scalar("INSERT INTO users (username) VALUES ('iv') RETURNING id")
        .fetch_one(&db.pool)
        .await?;
    let uid = UserId::new(user as u64)?;
    let a = account(&db.pool, user, "CNY").await?;
    for invalid in [
        InvestmentScopeDraft {
            name: " ".into(),
            ..draft(a)
        },
        InvestmentScopeDraft {
            name: "x".repeat(81),
            ..draft(a)
        },
        InvestmentScopeDraft {
            start_time: i64::MAX,
            ..draft(a)
        },
    ] {
        assert!(create_investment_scope(&db.pool, uid, &invalid)
            .await
            .is_err());
    }
    for update in ["is_active=false", "is_active=true,account_type='2'"] {
        sqlx::query(&format!("UPDATE accounts SET {update} WHERE id=$1"))
            .bind(a)
            .execute(&db.pool)
            .await?;
        assert!(create_investment_scope(&db.pool, uid, &draft(a))
            .await
            .is_err());
    }
    sqlx::query("UPDATE accounts SET account_type='1' WHERE id=$1")
        .bind(a)
        .execute(&db.pool)
        .await?;
    let child = account(&db.pool, user, "CNY").await?;
    sqlx::query(
        "UPDATE accounts SET metadata=jsonb_build_object('parent_id',$1::text) WHERE id=$2",
    )
    .bind(a.to_string())
    .bind(child)
    .execute(&db.pool)
    .await?;
    assert!(create_investment_scope(&db.pool, uid, &draft(a))
        .await
        .is_err());
    let scope = create_investment_scope(&db.pool, uid, &draft(child)).await?;
    let snapshot = InvestmentSnapshotDraft {
        as_of_time: START,
        total_assets_minor_units: 0,
        expected_version: None,
    };
    for invalid in [
        InvestmentSnapshotDraft {
            as_of_time: START - 1,
            ..snapshot.clone()
        },
        InvestmentSnapshotDraft {
            expected_version: Some(0),
            ..snapshot.clone()
        },
    ] {
        assert!(put_investment_snapshot(&db.pool, uid, scope.id, &invalid)
            .await
            .is_err());
    }
    let (first, second) = tokio::join!(
        put_investment_snapshot(&db.pool, uid, scope.id, &snapshot),
        put_investment_snapshot(&db.pool, uid, scope.id, &snapshot)
    );
    assert_ne!(
        first.is_ok(),
        second.is_ok(),
        "only one concurrent creator may win"
    );
    assert!(delete_investment_scope(&db.pool, uid, scope.id, 1)
        .await
        .is_err());
    assert!(remove_investment_fee(&db.pool, uid, scope.id, 999, 1)
        .await
        .is_err());
    let report = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert!(
        remove_investment_fee(&db.pool, uid, scope.id, 999, report.scope.version)
            .await
            .is_err()
    );
    assert!(
        set_investment_fee(&db.pool, uid, scope.id, 999, true, report.scope.version)
            .await
            .is_err()
    );
    assert!(
        reopen_investment_scope(&db.pool, uid, scope.id, report.scope.version)
            .await
            .is_err()
    );
    for (start, end) in [(Some(START - 1), END), (None, START), (None, i64::MAX)] {
        assert!(get_investment_report(&db.pool, uid, scope.id, start, end)
            .await
            .is_err());
    }
    sqlx::query("UPDATE accounts SET currency='USD' WHERE id=$1")
        .bind(child)
        .execute(&db.pool)
        .await?;
    let changed = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert_eq!(changed.summary.issues[0].reason, "scope_accounts_changed");
    assert!(
        close_investment_scope(&db.pool, uid, scope.id, &closing(&changed))
            .await
            .is_err()
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn exact_boundaries_and_closure_require_complete_current_evidence() -> TestResult {
    let db = postgres_test_support::isolated_postgres_database("investment_boundaries")
        .await?
        .ok_or("test database required")?;
    let user: i64 = sqlx::query_scalar("INSERT INTO users (username) VALUES ('ib') RETURNING id")
        .fetch_one(&db.pool)
        .await?;
    let uid = UserId::new(user as u64)?;
    let inside = account(&db.pool, user, "CNY").await?;
    let outside = account(&db.pool, user, "CNY").await?;
    let scope = create_investment_scope(&db.pool, uid, &draft(inside)).await?;
    for time in [START, START + 1, END, END + 1] {
        sqlx::query("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id,standard_payload) VALUES ($1,to_timestamp($2),100,'expense','transfer',$3,$4,'{\"destinationAmountCents\":90}')")
            .bind(user).bind(time as f64).bind(outside).bind(inside).execute(&db.pool).await?;
    }
    let report = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert_eq!(report.bill_count, 2);
    assert_eq!(report.movement_count, 2);
    assert_eq!(report.movements[0].source_account_id, Some(outside));
    assert_eq!(report.movements[0].destination_account_id, Some(inside));
    assert_eq!(report.movements[0].amount_minor_units, 100);
    assert_eq!(report.movements[0].destination_amount_minor_units, Some(90));
    assert_eq!(
        report.summary.contributions_minor_units, 200,
        "investor-side amount includes costs only once"
    );
    let mut request = closing(&report);
    request.confirm_zero_opening_assets = false;
    assert!(close_investment_scope(&db.pool, uid, scope.id, &request)
        .await
        .is_err());
    request = closing(&report);
    request.basis_token = "stale".into();
    assert!(close_investment_scope(&db.pool, uid, scope.id, &request)
        .await
        .is_err());
    let snapshot = InvestmentSnapshotDraft {
        as_of_time: END,
        total_assets_minor_units: 1,
        expected_version: None,
    };
    put_investment_snapshot(&db.pool, uid, scope.id, &snapshot).await?;
    let report = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert!(
        close_investment_scope(&db.pool, uid, scope.id, &closing(&report))
            .await
            .is_err()
    );
    delete_investment_snapshot(&db.pool, uid, scope.id, END, 1).await?;
    let report = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    let request = closing(&report);
    close_investment_scope(&db.pool, uid, scope.id, &request).await?;
    assert!(close_investment_scope(&db.pool, uid, scope.id, &request)
        .await
        .is_err());
    // A newly linked later expense must invalidate an old final result, but not get deducted in the earlier period.
    let fee: i64 = sqlx::query_scalar("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES ($1,to_timestamp($2),20,'expense','expense',$3) RETURNING id")
        .bind(user).bind((END+2) as f64).bind(outside).fetch_one(&db.pool).await?;
    let report = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    set_investment_fee(&db.pool, uid, scope.id, fee, false, report.scope.version).await?;
    let stale = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert_eq!(stale.profit_basis, "stale_closure");
    assert_eq!(stale.summary.deducted_fees_minor_units, 0);
    assert!(!stale.fees[0].in_period);
    reopen_investment_scope(&db.pool, uid, scope.id, stale.scope.version).await?;
    let report = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert_eq!(report.closure_history.len(), 1);
    assert!(
        close_investment_scope(&db.pool, uid, scope.id, &closing(&report))
            .await
            .is_err()
    );
    // Corrections to a fee's ledger identity/type are reported as missing evidence.
    sqlx::query("UPDATE bills SET transaction_type='income',version=version+1 WHERE id=$1")
        .bind(fee)
        .execute(&db.pool)
        .await?;
    let report = get_investment_report(&db.pool, uid, scope.id, None, END + 5).await?;
    assert_eq!(report.summary.issues[0].reason, "fee_bill_unavailable");
    assert!(
        set_investment_fee(&db.pool, uid, scope.id, fee, true, report.scope.version)
            .await
            .is_err()
    );
    sqlx::query("UPDATE bills SET transaction_type='expense',source_account_id=$1 WHERE id=$2")
        .bind(inside)
        .bind(fee)
        .execute(&db.pool)
        .await?;
    assert!(
        set_investment_fee(&db.pool, uid, scope.id, fee, false, report.scope.version)
            .await
            .is_err()
    );
    assert!(set_investment_fee(&db.pool, uid, scope.id, fee, true, 0)
        .await
        .is_err());
    set_investment_fee(&db.pool, uid, scope.id, fee, true, report.scope.version).await?;
    assert_eq!(
        get_investment_report(&db.pool, uid, scope.id, None, END + 5)
            .await?
            .summary
            .deducted_fees_minor_units,
        0
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_group_scope_is_persistent_user_owned_and_does_not_modify_accounts(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("investment_scope")
        .await?
        .ok_or("isolated PostgreSQL test database is required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users (username) VALUES ('investment-user') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let other: i64 =
        sqlx::query_scalar("INSERT INTO users (username) VALUES ('investment-other') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let account: i64 = sqlx::query_scalar("INSERT INTO accounts (user_id, name, currency, balance_cents) VALUES ($1, '投资账户', 'CNY', 12345) RETURNING id")
        .bind(user).fetch_one(&db.pool).await?;
    let user_id = UserId::new(user as u64)?;
    let draft = InvestmentScopeDraft {
        name: "长期投资".to_owned(),
        account_ids: vec![account, account],
        currency: "cny".to_owned(),
        start_time: 1_735_689_600,
    };
    let created = create_investment_scope(&db.pool, user_id, &draft).await?;
    assert_eq!(created.version, 1);
    assert_eq!(created.account_ids, vec![account]);
    assert_eq!(created.currency, "CNY");
    assert_eq!(
        list_investment_scopes(&db.pool, user_id).await?,
        vec![created.clone()]
    );
    assert!(list_investment_scopes(&db.pool, UserId::new(other as u64)?)
        .await?
        .is_empty());
    assert!(
        create_investment_scope(&db.pool, UserId::new(other as u64)?, &draft)
            .await
            .is_err()
    );
    let balance: i64 =
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE user_id=$1 AND id=$2")
            .bind(user)
            .bind(account)
            .fetch_one(&db.pool)
            .await?;
    assert_eq!(balance, 12_345, "reporting does not write ledger balances");
    let outside: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id, name, currency) VALUES ($1, '银行', 'CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    sqlx::query("INSERT INTO bills (user_id, occurred_at, amount_cents, direction, transaction_type, source_account_id, target_account_id) VALUES ($1, to_timestamp($2), 1000000, 'expense', 'investment', $3, $4)")
        .bind(user).bind(1_735_776_000_f64).bind(outside).bind(account).execute(&db.pool).await?;
    let report = get_investment_report(&db.pool, user_id, created.id, None, 1_735_862_400).await?;
    assert_eq!(report.summary.contributions_minor_units, 1_000_000);
    assert_eq!(report.summary.profit_minor_units, None);
    assert!(report.summary.cash_flows_complete);
    assert_eq!(report.bill_count, 1);
    assert!(get_investment_report(
        &db.pool,
        UserId::new(other as u64)?,
        created.id,
        None,
        1_735_862_400
    )
    .await
    .is_err());
    for (as_of_time, total) in [(draft.start_time, 0), (1_735_862_400, 1_050_000)] {
        let snapshot = InvestmentSnapshotDraft {
            as_of_time,
            total_assets_minor_units: total,
            expected_version: None,
        };
        let saved = put_investment_snapshot(&db.pool, user_id, created.id, &snapshot).await?;
        assert_eq!(saved.version, 1);
        assert!(
            put_investment_snapshot(&db.pool, user_id, created.id, &snapshot)
                .await
                .is_err(),
            "duplicate creation cannot overwrite a snapshot"
        );
    }
    let report = get_investment_report(&db.pool, user_id, created.id, None, 1_735_862_400).await?;
    assert_eq!(report.summary.profit_minor_units, Some(50_000));
    let stale = InvestmentSnapshotDraft {
        as_of_time: 1_735_862_400,
        total_assets_minor_units: 0,
        expected_version: Some(10),
    };
    assert!(
        put_investment_snapshot(&db.pool, user_id, created.id, &stale)
            .await
            .is_err()
    );
    assert_eq!(
        get_investment_report(&db.pool, user_id, created.id, None, 1_735_862_400)
            .await?
            .summary
            .profit_minor_units,
        Some(50_000)
    );
    put_investment_snapshot(
        &db.pool,
        user_id,
        created.id,
        &InvestmentSnapshotDraft {
            as_of_time: 1_735_862_400,
            total_assets_minor_units: 0,
            expected_version: Some(1),
        },
    )
    .await?;
    let returned: i64 = sqlx::query_scalar("INSERT INTO bills (user_id, occurred_at, amount_cents, direction, transaction_type, source_account_id, target_account_id) VALUES ($1,to_timestamp($2),1080000,'expense','investment',$3,$4) RETURNING id")
        .bind(user).bind(1_735_862_399_f64).bind(account).bind(outside).fetch_one(&db.pool).await?;
    let fee: i64 = sqlx::query_scalar("INSERT INTO bills (user_id, occurred_at, amount_cents, direction, transaction_type, source_account_id) VALUES ($1,to_timestamp($2),2000,'expense','expense',$3) RETURNING id")
        .bind(user).bind(1_735_862_398_f64).bind(outside).fetch_one(&db.pool).await?;
    let report = get_investment_report(&db.pool, user_id, created.id, None, 1_735_862_400).await?;
    set_investment_fee(
        &db.pool,
        user_id,
        created.id,
        fee,
        false,
        report.scope.version,
    )
    .await?;
    let report = get_investment_report(&db.pool, user_id, created.id, None, 1_735_862_400).await?;
    let request = InvestmentCloseRequest {
        expected_version: report.scope.version,
        end_time: report.end_time,
        basis_token: report.basis_token,
        confirm_complete_cash_flows: true,
        confirm_zero_opening_assets: true,
        confirm_no_remaining_assets: true,
    };
    close_investment_scope(&db.pool, user_id, created.id, &request).await?;
    let closed_report =
        get_investment_report(&db.pool, user_id, created.id, None, request.end_time).await?;
    assert_eq!(closed_report.profit_basis, "closed");
    assert_eq!(closed_report.summary.profit_minor_units, Some(78_000));
    // Moving a related fee beyond the cutoff cannot silently preserve final profit.
    sqlx::query("UPDATE bills SET occurred_at=to_timestamp($1), version=version+1 WHERE id=$2 AND user_id=$3")
        .bind(1_735_862_401_f64).bind(fee).bind(user).execute(&db.pool).await?;
    let moved =
        get_investment_report(&db.pool, user_id, created.id, None, request.end_time).await?;
    assert_eq!(moved.profit_basis, "stale_closure");
    assert_eq!(moved.summary.profit_minor_units, None);
    assert_eq!(
        moved.fees.len(),
        1,
        "out-of-interval associations remain visible"
    );
    sqlx::query("UPDATE bills SET occurred_at=to_timestamp($1), version=version+1 WHERE id=$2 AND user_id=$3")
        .bind(1_735_862_398_f64).bind(fee).bind(user).execute(&db.pool).await?;
    // Simulate a later import correction through the shared ledger boundary.
    sqlx::query(
        "UPDATE bills SET amount_cents=1100000, version=version+1 WHERE id=$1 AND user_id=$2",
    )
    .bind(returned)
    .bind(user)
    .execute(&db.pool)
    .await?;
    let changed =
        get_investment_report(&db.pool, user_id, created.id, None, request.end_time).await?;
    assert_eq!(changed.profit_basis, "stale_closure");
    assert_eq!(changed.summary.profit_minor_units, None);
    reopen_investment_scope(&db.pool, user_id, created.id, changed.scope.version).await?;
    let archived: serde_json::Value = sqlx::query_scalar(
        "SELECT confirmation FROM investment_closure_history WHERE user_id=$1 AND scope_id=$2",
    )
    .bind(user)
    .bind(created.id)
    .fetch_one(&db.pool)
    .await?;
    assert_eq!(archived["basisToken"], request.basis_token);
    assert_eq!(
        get_investment_report(&db.pool, user_id, created.id, None, request.end_time)
            .await?
            .profit_basis,
        "period"
    );
    let current =
        get_investment_report(&db.pool, user_id, created.id, None, request.end_time).await?;
    remove_investment_fee(&db.pool, user_id, created.id, fee, current.scope.version).await?;
    assert_eq!(
        get_investment_report(&db.pool, user_id, created.id, None, request.end_time)
            .await?
            .summary
            .deducted_fees_minor_units,
        0
    );
    assert!(
        delete_investment_snapshot(&db.pool, user_id, created.id, request.end_time, 1)
            .await
            .is_err()
    );
    delete_investment_snapshot(&db.pool, user_id, created.id, request.end_time, 2).await?;
    let current =
        get_investment_report(&db.pool, user_id, created.id, None, request.end_time).await?;
    assert_eq!(current.summary.profit_minor_units, None);
    delete_investment_scope(&db.pool, user_id, created.id, current.scope.version).await?;
    assert!(list_investment_scopes(&db.pool, user_id).await?.is_empty());
    let remaining_bills: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills WHERE user_id=$1")
        .bind(user)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(
        remaining_bills, 3,
        "removing reporting evidence never deletes ledger entries"
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn legacy_zero_destination_hidden_account_offset_and_closure_errors() -> TestResult {
    let db = postgres_test_support::isolated_postgres_database("investment_s01_regressions")
        .await?
        .ok_or("test database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users (username) VALUES ('inv_s01') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let uid = UserId::new(user as u64)?;
    let inside = account(&db.pool, user, "CNY").await?;
    let outside = account(&db.pool, user, "CNY").await?;
    let scope = create_investment_scope(&db.pool, uid, &draft(inside)).await?;

    // Wall-clock +08:00 stored in bills.occurred_at as UTC (START + 8h + 60s and END + 8h - 60s).
    let offset_minutes = 480;
    let offset_secs = i64::from(offset_minutes) * 60;
    let contrib_utc = START + 60;
    let withdraw_utc = END - 60;
    // Contribution (outside -> inside)
    sqlx::query("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id,standard_payload) VALUES ($1,to_timestamp($2),50000,'expense','investment',$3,$4,'{\"destination_amount_cents\":0}')")
        .bind(user).bind((contrib_utc + offset_secs) as f64).bind(outside).bind(inside).execute(&db.pool).await?;
    // Withdrawal (inside -> outside) with legacy zero sentinel destination_amount_cents: 0
    sqlx::query("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id,standard_payload) VALUES ($1,to_timestamp($2),62000,'expense','transfer',$3,$4,'{\"destination_amount_cents\":0}')")
        .bind(user).bind((withdraw_utc + offset_secs) as f64).bind(inside).bind(outside).execute(&db.pool).await?;

    let report =
        get_investment_report_with_offset(&db.pool, uid, scope.id, None, END, offset_minutes)
            .await?;
    assert_eq!(report.bill_count, 2);
    assert_eq!(report.summary.contributions_minor_units, 50_000);
    assert_eq!(
        report.summary.withdrawals_minor_units, 62_000,
        "legacy zero sentinel must fall back to same-currency amount"
    );
    assert_eq!(
        report.movements[0].occurred_at, withdraw_utc,
        "movement timestamp must convert back to true UTC epoch"
    );
    assert_eq!(
        report.movements[0].destination_amount_minor_units,
        Some(62_000)
    );

    // Non-zero boundary snapshot returns Invalid (400), not Conflict (409).
    put_investment_snapshot(
        &db.pool,
        uid,
        scope.id,
        &InvestmentSnapshotDraft {
            as_of_time: END,
            total_assets_minor_units: 100,
            expected_version: None,
        },
    )
    .await?;
    let report_with_snap =
        get_investment_report_with_offset(&db.pool, uid, scope.id, None, END, offset_minutes)
            .await?;
    let err = close_investment_scope_with_offset(
        &db.pool,
        uid,
        scope.id,
        &closing(&report_with_snap),
        offset_minutes,
    )
    .await
    .expect_err("non-zero closing snapshot must fail");
    assert!(matches!(err, InvestmentError::Invalid(_)), "got {err:?}");
    delete_investment_snapshot(&db.pool, uid, scope.id, END, 1).await?;

    // Out-of-period linked fee returns Invalid (400) when closing.
    let late_fee: i64 = sqlx::query_scalar("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES ($1,to_timestamp($2),500,'expense','expense',$3) RETURNING id")
        .bind(user).bind((END + offset_secs + 120) as f64).bind(outside).fetch_one(&db.pool).await?;
    let r_before_fee =
        get_investment_report_with_offset(&db.pool, uid, scope.id, None, END, offset_minutes)
            .await?;
    set_investment_fee(
        &db.pool,
        uid,
        scope.id,
        late_fee,
        false,
        r_before_fee.scope.version,
    )
    .await?;
    let r_with_late_fee =
        get_investment_report_with_offset(&db.pool, uid, scope.id, None, END, offset_minutes)
            .await?;
    assert!(!r_with_late_fee.fees[0].in_period);
    let err = close_investment_scope_with_offset(
        &db.pool,
        uid,
        scope.id,
        &closing(&r_with_late_fee),
        offset_minutes,
    )
    .await
    .expect_err("out-of-period fee must fail close");
    assert!(matches!(err, InvestmentError::Invalid(_)), "got {err:?}");
    remove_investment_fee(
        &db.pool,
        uid,
        scope.id,
        late_fee,
        r_with_late_fee.scope.version,
    )
    .await?;

    // Close cleanly, then hide the retired investment account -> closed profit must remain intact.
    let ready =
        get_investment_report_with_offset(&db.pool, uid, scope.id, None, END, offset_minutes)
            .await?;
    close_investment_scope_with_offset(&db.pool, uid, scope.id, &closing(&ready), offset_minutes)
        .await?;
    sqlx::query("UPDATE accounts SET is_active = false WHERE id = $1")
        .bind(inside)
        .execute(&db.pool)
        .await?;
    let after_hide =
        get_investment_report_with_offset(&db.pool, uid, scope.id, None, END, offset_minutes)
            .await?;
    assert_eq!(after_hide.profit_basis, "closed");
    assert!(after_hide.summary.cash_flows_complete);
    assert_eq!(after_hide.summary.profit_minor_units, Some(12_000));

    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn investment_report_validates_offset_currency_fallback_and_legacy_utc_closure() -> TestResult
{
    let db = postgres_test_support::isolated_postgres_database("investment_edge_s01")
        .await?
        .ok_or("test database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users (username) VALUES ('inv_edge_s01') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let uid = UserId::new(user as u64)?;
    let inside = account(&db.pool, user, "CNY").await?;
    let outside_lower = account(&db.pool, user, "cny").await?;
    let scope = create_investment_scope(&db.pool, uid, &draft(inside)).await?;

    // 1) Direct DB call rejects out-of-range utc_offset_minutes.
    let invalid_offset =
        get_investment_report_with_offset(&db.pool, uid, scope.id, None, END, 900).await;
    assert!(matches!(invalid_offset, Err(InvestmentError::Invalid(_))));

    // 2) Case-insensitive same currency falls back cleanly, while (None, None) does not fabricate.
    sqlx::query("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id,standard_payload) VALUES ($1,to_timestamp($2),5000,'expense','investment',$3,$4,'{\"destination_amount_cents\":0}')")
        .bind(user).bind((START + 60) as f64).bind(outside_lower).bind(inside).execute(&db.pool).await?;
    sqlx::query("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id,standard_payload) VALUES ($1,to_timestamp($2),3000,'expense','transfer',$3,NULL,'{\"destination_amount_cents\":0}')")
        .bind(user).bind((START + 120) as f64).bind(inside).execute(&db.pool).await?;
    let rep = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    let lower_mv = rep
        .movements
        .iter()
        .find(|m| m.source_account_id == Some(outside_lower))
        .unwrap();
    assert_eq!(lower_mv.destination_amount_minor_units, Some(5000));
    let dangling_mv = rep
        .movements
        .iter()
        .find(|m| m.destination_account_id.is_none())
        .unwrap();
    assert_eq!(dangling_mv.destination_amount_minor_units, None);

    // 3) Pre-S01 legacy UTC+0 basis_token in stored closure remains valid at offset 0.
    sqlx::query("DELETE FROM bills WHERE user_id = $1 AND target_account_id IS NULL")
        .bind(user)
        .execute(&db.pool)
        .await?;
    let clean_rep = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    // Reconstruct pre-S01 legacy token for the single-account, single-bill UTC+0 scope.
    let bill_row = sqlx::query("SELECT id, version, occurred_at FROM bills WHERE user_id = $1")
        .bind(user)
        .fetch_one(&db.pool)
        .await?;
    let bill_id: i64 = sqlx::Row::try_get(&bill_row, "id")?;
    let bill_ver: i64 = sqlx::Row::try_get(&bill_row, "version")?;
    let bill_at: chrono::DateTime<chrono::Utc> = sqlx::Row::try_get(&bill_row, "occurred_at")?;
    let orig_curr: serde_json::Value =
        sqlx::query_scalar("SELECT member_currencies FROM investment_scopes WHERE id = $1")
            .bind(scope.id)
            .fetch_one(&db.pool)
            .await?;
    let acc_kind: Option<String> =
        sqlx::query_scalar("SELECT account_type FROM accounts WHERE id = $1")
            .bind(inside)
            .fetch_one(&db.pool)
            .await?;
    let legacy_payload = serde_json::json!([
        scope.id,
        scope.account_ids,
        scope.currency,
        START,
        END,
        orig_curr,
        [[inside, "CNY", true, false, acc_kind]],
        [[
            bill_id,
            bill_ver,
            bill_at,
            "investment",
            outside_lower,
            inside,
            5000,
            0,
            "cny",
            "CNY"
        ]],
        [],
        []
    ]);
    use sha2::Digest;
    let legacy_token = format!(
        "{:x}",
        sha2::Sha256::digest(legacy_payload.to_string().as_bytes())
    );
    assert_ne!(legacy_token, clean_rep.basis_token);
    let legacy_closure = serde_json::json!({
        "expectedVersion": clean_rep.scope.version,
        "endTime": END,
        "basisToken": legacy_token,
        "confirmCompleteCashFlows": true,
        "confirmZeroOpeningAssets": true,
        "confirmNoRemainingAssets": true
    });
    sqlx::query("UPDATE investment_scopes SET closure = $1 WHERE id = $2")
        .bind(legacy_closure)
        .bind(scope.id)
        .execute(&db.pool)
        .await?;
    let legacy_rep = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert_eq!(legacy_rep.profit_basis, "closed");

    // 4) Pre-S01 legacy closure WITH a legacy-0 withdrawal bill whose math changed MUST become stale_closure.
    sqlx::query("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id,standard_payload) VALUES ($1,to_timestamp($2),6000,'expense','transfer',$3,$4,'{\"destination_amount_cents\":0}')")
        .bind(user).bind((START + 180) as f64).bind(inside).bind(outside_lower).execute(&db.pool).await?;
    let w_row = sqlx::query(
        "SELECT id, version, occurred_at FROM bills WHERE user_id = $1 AND source_account_id = $2",
    )
    .bind(user)
    .bind(inside)
    .fetch_one(&db.pool)
    .await?;
    let w_id: i64 = sqlx::Row::try_get(&w_row, "id")?;
    let w_ver: i64 = sqlx::Row::try_get(&w_row, "version")?;
    let w_at: chrono::DateTime<chrono::Utc> = sqlx::Row::try_get(&w_row, "occurred_at")?;
    let stale_legacy_payload = serde_json::json!([
        scope.id,
        scope.account_ids,
        scope.currency,
        START,
        END,
        orig_curr,
        [[inside, "CNY", true, false, acc_kind]],
        [
            [
                w_id,
                w_ver,
                w_at,
                "transfer",
                inside,
                outside_lower,
                6000,
                0,
                "CNY",
                "cny"
            ],
            [
                bill_id,
                bill_ver,
                bill_at,
                "investment",
                outside_lower,
                inside,
                5000,
                0,
                "cny",
                "CNY"
            ]
        ],
        [],
        []
    ]);
    let stale_legacy_token = format!(
        "{:x}",
        sha2::Sha256::digest(stale_legacy_payload.to_string().as_bytes())
    );
    let stale_closure = serde_json::json!({
        "expectedVersion": clean_rep.scope.version,
        "endTime": END,
        "basisToken": stale_legacy_token,
        "confirmCompleteCashFlows": true,
        "confirmZeroOpeningAssets": true,
        "confirmNoRemainingAssets": true
    });
    sqlx::query("UPDATE investment_scopes SET closure = $1 WHERE id = $2")
        .bind(stale_closure)
        .bind(scope.id)
        .execute(&db.pool)
        .await?;
    let stale_rep = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert_eq!(stale_rep.profit_basis, "stale_closure");

    // 5) Fractional sub-second fee timestamp (START + 0.5s) is strictly > bill_start via DateTime<Utc>.
    let fee_bill: i64 = sqlx::query_scalar("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,standard_payload) VALUES ($1,to_timestamp($2),250,'expense','expense',$3,'{}') RETURNING id")
        .bind(user).bind(START as f64 + 0.5).bind(outside_lower).fetch_one(&db.pool).await?;
    set_investment_fee(
        &db.pool,
        uid,
        scope.id,
        fee_bill,
        false,
        stale_rep.scope.version,
    )
    .await?;
    let fee_rep = get_investment_report(&db.pool, uid, scope.id, None, END).await?;
    assert_eq!(fee_rep.fees.len(), 1);
    assert!(
        fee_rep.fees[0].in_period,
        "START + 0.5s must be in_period without timestamp() truncation"
    );

    db.cleanup().await?;
    Ok(())
}
