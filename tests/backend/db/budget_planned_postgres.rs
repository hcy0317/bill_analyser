mod postgres_test_support;
use bill_analyser_core::UserId;
use bill_analyser_db::schedule_occurrences::matches::{link_occurrence_bill, LinkOccurrenceBill};
use bill_analyser_db::{query_postgres_budget_execution_details, BudgetExecutionFilters};
use serde_json::json;

#[tokio::test]
async fn actual_budget_execution_rejects_mixed_or_unverified_units() -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("budget_mixed_execution")
        .await?
        .ok_or("isolated PostgreSQL is required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-mixed') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let local: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'local','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let foreign: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'foreign','USD') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let budget: i64 = sqlx::query_scalar("INSERT INTO budgets(user_id,name,period_type,amount_cents,start_date,end_date) VALUES($1,'Monthly limit','monthly',100000,'2026-04-01','2026-04-30') RETURNING id")
        .bind(user).fetch_one(&db.pool).await?;
    sqlx::query("INSERT INTO bills(user_id,occurred_at,direction,transaction_type,amount_cents,source_account_id) VALUES ($1,'2026-04-02T10:00:00Z','expense','expense',25000,$2),($1,'2026-04-02T10:00:00Z','expense','expense',10000,$3),($1,'2026-04-02T10:00:00Z','expense','expense',3000,NULL)")
        .bind(user).bind(local).bind(foreign).execute(&db.pool).await?;
    let rows = query_postgres_budget_execution_details(
        &db.pool,
        UserId::new(u64::try_from(user)?)?,
        &BudgetExecutionFilters {
            budget_id: Some(budget),
            budget_type: 3,
            ..Default::default()
        },
    )
    .await?;
    assert!(
        rows[0]["spent_amount_cents"].is_null(),
        "mixed spending must not become one comparable amount: {}",
        rows[0]
    );
    assert!(rows[0]["execution_rate"].is_null());
    assert!(rows[0]["remaining_amount_cents"].is_null());
    assert_eq!(rows[0]["actual_breakdown"]["unknown_count"], 1);
    assert_eq!(
        rows[0]["actual_breakdown"]["currencies"],
        json!([
            {"currency":"CNY", "amount_cents":25000, "count":1},
            {"currency":"USD", "amount_cents":10000, "count":1}
        ])
    );
    assert_eq!(
        rows[0]["actual_breakdown"]["reason"],
        "budget_currency_unknown"
    );
    sqlx::query("UPDATE budgets SET currency='CNY' WHERE id=$1")
        .bind(budget)
        .execute(&db.pool)
        .await?;
    let principal = UserId::new(u64::try_from(user)?)?;
    let filters = BudgetExecutionFilters {
        budget_id: Some(budget),
        budget_type: 3,
        ..Default::default()
    };
    let mixed = query_postgres_budget_execution_details(&db.pool, principal, &filters).await?;
    assert_eq!(mixed[0]["currency"], "CNY");
    assert_eq!(
        mixed[0]["actual_breakdown"]["comparable_subtotal_cents"],
        25000
    );
    assert_eq!(mixed[0]["actual_breakdown"]["excluded_count"], 2);
    assert!(mixed[0]["is_over_budget"].is_null());
    let matched = query_postgres_budget_execution_details(
        &db.pool,
        principal,
        &BudgetExecutionFilters {
            account_ids: Some(vec![local]),
            ..filters.clone()
        },
    )
    .await?;
    assert_eq!(matched[0]["actual_breakdown"]["complete"], true);
    assert_eq!(matched[0]["spent_amount_cents"], 25000);
    assert_eq!(matched[0]["remaining_amount_cents"], 75000);
    assert_eq!(matched[0]["execution_rate"], 25.0);
    assert_eq!(matched[0]["is_over_budget"], false);
    let foreign_only = query_postgres_budget_execution_details(
        &db.pool,
        principal,
        &BudgetExecutionFilters {
            account_ids: Some(vec![foreign]),
            ..filters.clone()
        },
    )
    .await?;
    assert!(foreign_only[0]["spent_amount_cents"].is_null());
    assert!(foreign_only[0]["actual_breakdown"]["comparable_subtotal_cents"].is_null());
    let empty = query_postgres_budget_execution_details(
        &db.pool,
        principal,
        &BudgetExecutionFilters {
            start_date: Some("2026-04-10".into()),
            ..filters
        },
    )
    .await?;
    assert_eq!(empty[0]["spent_amount_cents"], 0);
    assert_eq!(empty[0]["remaining_amount_cents"], 100000);
    assert_eq!(empty[0]["execution_rate"], 0.0);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn planned_projection_bounds_details_and_marks_incomplete_instead_of_returning_partial_totals(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("budget_plan_bounds")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('plan-bounds') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'cash','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let cat:i64=sqlx::query_scalar("INSERT INTO categories(user_id,name,category_type,path) VALUES($1,'rent','3','living/rent') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let budget:i64=sqlx::query_scalar("INSERT INTO budgets(user_id,name,category,period_type,amount_cents,start_date,end_date) VALUES($1,'living','living','yearly',1000000,'2026-01-01','2026-12-31') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let snapshot = json!({"name":"rent","type":"3","categoryId":cat.to_string(),"sourceAccountId":account.to_string(),"sourceCurrency":"CNY","tagIds":[]});
    let uid = UserId::new(user as u64)?;
    let filters = BudgetExecutionFilters {
        budget_type: 3,
        budget_id: Some(budget),
        start_date: Some("2026-01-01".into()),
        end_date: Some("2026-12-31".into()),
        ..Default::default()
    };
    sqlx::query("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) SELECT $1,n,'2026-10-01','2026-10-01',100,$2 FROM generate_series(1,51)n").bind(user).bind(&snapshot).execute(&db.pool).await?;
    let rows = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    let planned = &rows[0]["planned_breakdown"];
    assert_eq!(planned["sources"].as_array().unwrap().len(), 50);
    assert_eq!(planned["has_more_sources"], true);
    assert_eq!(planned["currencies"][0]["remaining_amount_cents"], 5100);
    let children = query_postgres_budget_execution_details(
        &db.pool,
        uid,
        &BudgetExecutionFilters {
            category_id: Some(cat),
            ..filters.clone()
        },
    )
    .await?;
    assert!(
        children.is_empty(),
        "subcategory query does not invent a matching child budget"
    );
    // A large saved corpus may be inspected, but its truncated sum is never called complete.
    sqlx::query("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) SELECT $1,n,'2026-10-01','2026-10-01',100,$2 FROM generate_series(52,5001)n").bind(user).bind(&snapshot).execute(&db.pool).await?;
    let truncated = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(truncated[0]["planned_breakdown"]["complete"], false);
    assert_eq!(
        truncated[0]["planned_breakdown"]["reason"],
        "source_limit_reached"
    );
    assert!(truncated[0]["planned_breakdown"]["currencies"][0]["remaining_amount_cents"].is_null());
    sqlx::query("DELETE FROM schedule_occurrences WHERE user_id=$1")
        .bind(user)
        .execute(&db.pool)
        .await?;
    // Read-only projections also have a total source cap, and malformed rules remain unknown.
    sqlx::query("INSERT INTO transaction_templates(user_id,template_type,name,transaction_type,category_id,source_account_id,source_amount_minor_units,scheduled_frequency,scheduled_start_date,occurrence_not_before) SELECT $1,2,'daily-'||n,'3',$2,$3,100,'daily','2026-01-01','2026-01-01Z' FROM generate_series(1,30)n")
        .bind(user).bind(cat.to_string()).bind(account.to_string()).execute(&db.pool).await?;
    let projected = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(projected[0]["planned_breakdown"]["complete"], false);
    assert_eq!(projected[0]["planned_breakdown"]["source_count"], 10000);
    sqlx::query("DELETE FROM transaction_templates WHERE user_id=$1")
        .bind(user)
        .execute(&db.pool)
        .await?;
    sqlx::query("INSERT INTO transaction_templates(user_id,template_type,name,transaction_type,category_id,source_account_id,source_amount_minor_units,scheduled_frequency,scheduled_start_date,occurrence_not_before) VALUES($1,2,'invalid','3',$2,$3,100,'broken','2026-01-01','2026-01-01Z')")
        .bind(user).bind(cat.to_string()).bind(account.to_string()).execute(&db.pool).await?;
    let invalid = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(invalid[0]["planned_breakdown"]["unknown_count"], 1);
    sqlx::query("UPDATE budgets SET end_date=NULL WHERE id=$1")
        .bind(budget)
        .execute(&db.pool)
        .await?;
    let unbounded = query_postgres_budget_execution_details(
        &db.pool,
        uid,
        &BudgetExecutionFilters {
            end_date: None,
            ..filters.clone()
        },
    )
    .await?;
    assert_eq!(
        unbounded[0]["planned_breakdown"]["reason"],
        "bounded_period_required"
    );
    assert!(query_postgres_budget_execution_details(
        &db.pool,
        UserId::new(user as u64 + 1)?,
        &filters
    )
    .await?
    .is_empty());
    db.cleanup().await?;
    Ok(())
}
use std::error::Error;

#[tokio::test]
async fn budget_projects_rules_read_only_and_respects_saved_identity_pause_filters_and_unknown_evidence(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("budget_rule_projection")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-projection') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'cash','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let category:i64=sqlx::query_scalar("INSERT INTO categories(user_id,name,category_type,path) VALUES($1,'living','3','living') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let tag: i64 =
        sqlx::query_scalar("INSERT INTO tags(user_id,name) VALUES($1,'home') RETURNING id")
            .bind(user)
            .fetch_one(&db.pool)
            .await?;
    let budget:i64=sqlx::query_scalar("INSERT INTO budgets(user_id,name,category,period_type,amount_cents,start_date,end_date) VALUES($1,'living','living','monthly',50000,'2026-10-01','2026-10-31') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let plan:i64=sqlx::query_scalar("INSERT INTO transaction_templates(user_id,template_type,name,transaction_type,category_id,source_account_id,tag_ids,source_amount_minor_units,scheduled_frequency,scheduled_start_date,scheduled_end_date,occurrence_not_before,hidden) VALUES($1,2,'daily','3',$2,$3,$4,10000,'daily','2026-10-01','2026-10-04','2026-10-01Z',true) RETURNING id")
        .bind(user).bind(category.to_string()).bind(account.to_string()).bind(json!([tag.to_string()])).fetch_one(&db.pool).await?;
    let snapshot = json!({"name":"daily","type":"3","categoryId":category.to_string(),"sourceCurrency":"CNY","sourceAccountId":account.to_string(),"tagIds":[tag.to_string()]});
    for (original, expected, status) in [
        ("2026-10-01", "2026-10-01", "skipped"),
        ("2026-10-02", "2026-11-01", "pending"),
    ] {
        sqlx::query("INSERT INTO schedule_occurrences(user_id,template_id,plan_identity,occurrence_date,expected_date,amount_cents,status,template_snapshot) VALUES($1,$2,$2,$3::text::date,$4::text::date,10000,$5,$6)")
            .bind(user).bind(plan).bind(original).bind(expected).bind(status).bind(&snapshot).execute(&db.pool).await?;
    }
    let filters = BudgetExecutionFilters {
        budget_type: 3,
        period_type: Some("monthly".into()),
        start_date: Some("2026-10-01".into()),
        end_date: Some("2026-10-31".into()),
        budget_id: Some(budget),
        tag_ids: Some(vec![tag]),
        ..Default::default()
    };
    let uid = UserId::new(user as u64)?;
    let rows = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    let planned = &rows[0]["planned_breakdown"];
    assert_eq!(planned["complete"], true, "{planned}");
    assert_eq!(planned["source_count"], 2);
    assert_eq!(planned["currencies"][0]["remaining_amount_cents"], 20000);
    assert_eq!(planned["sources"][0]["source_kind"], "rule_projection");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM schedule_occurrences")
            .fetch_one(&db.pool)
            .await?,
        2,
        "budget reads must not discover durable periods"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM bills")
            .fetch_one(&db.pool)
            .await?,
        0
    );
    let absent = query_postgres_budget_execution_details(
        &db.pool,
        uid,
        &BudgetExecutionFilters {
            tag_ids: Some(vec![tag + 100]),
            ..filters.clone()
        },
    )
    .await?;
    assert_eq!(absent[0]["planned_breakdown"]["source_count"], 0);
    sqlx::query("UPDATE transaction_templates SET enabled=false WHERE id=$1")
        .bind(plan)
        .execute(&db.pool)
        .await?;
    let paused = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(paused[0]["planned_breakdown"]["source_count"], 0);
    // A saved period remains authoritative even when its parent is now paused.
    sqlx::query("UPDATE schedule_occurrences SET expected_date='2026-10-02' WHERE plan_identity=$1 AND occurrence_date='2026-10-02'").bind(plan).execute(&db.pool).await?;
    let saved = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(
        saved[0]["planned_breakdown"]["currencies"][0]["remaining_amount_cents"],
        10000
    );
    sqlx::query("UPDATE schedule_occurrences SET template_snapshot=template_snapshot - 'sourceCurrency' WHERE status='pending'").execute(&db.pool).await?;
    let unknown = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(unknown[0]["planned_breakdown"]["complete"], false);
    assert_eq!(unknown[0]["planned_breakdown"]["unknown_count"], 1);
    assert!(unknown[0]["planned_breakdown"]["currencies"][0]["remaining_amount_cents"].is_null());
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn budget_separates_actual_fees_remaining_plans_and_currencies_without_double_counting(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("budget_planned")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-planned') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'cash','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let category:i64=sqlx::query_scalar("INSERT INTO categories(user_id,name,category_type,path) VALUES($1,'rent','3','living/rent') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let budget:i64=sqlx::query_scalar("INSERT INTO budgets(user_id,name,category,sub_category,period_type,amount_cents,start_date,end_date,currency) VALUES($1,'monthly rent','living','rent','monthly',50000,'2026-10-01','2026-10-31','CNY') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let snap = json!({"name":"rent","type":"3","sourceCurrency":"CNY","sourceAccountId":account.to_string(),"categoryId":category.to_string(),"tagIds":[]});
    let period:i64=sqlx::query_scalar("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,1,'2026-10-01','2026-10-01',10000,$2) RETURNING id").bind(user).bind(&snap).fetch_one(&db.pool).await?;
    let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,category_id) VALUES($1,'2026-10-01Z',-6000,'expense','expense',$2,$3) RETURNING id").bind(user).bind(account).bind(category).fetch_one(&db.pool).await?;
    // A real fee bill still belongs in actual expense; no group-level fictional allocation.
    for kind in ["transfer", "investment"] {
        sqlx::query("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,category_id) VALUES($1,'2026-10-02Z',-100000,'expense',$2,$3,$4)").bind(user).bind(kind).bind(account).bind(category).execute(&db.pool).await?;
    }
    sqlx::query("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,category_id,standard_payload) VALUES($1,'2026-10-02Z',-200,'expense','expense',$2,$3,'{\"fee\":true}')").bind(user).bind(account).bind(category).execute(&db.pool).await?;
    link_occurrence_bill(
        &db.pool,
        user,
        period,
        &LinkOccurrenceBill {
            operation_key: "rent-paid".into(),
            expected_version: 1,
            bill_id: bill,
            expected_bill_version: 1,
            amount_cents: 6000,
            effect: "payment".into(),
        },
    )
    .await?;
    let mut foreign = snap.clone();
    foreign["sourceCurrency"] = json!("USD");
    for (identity, status, snapshot, amount) in [
        (2, "pending", foreign, 2000),
        (3, "skipped", snap.clone(), 9000),
    ] {
        sqlx::query("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,status,template_snapshot) VALUES($1,$2,'2026-10-03','2026-10-03',$3,$4,$5)").bind(user).bind(identity as i64).bind(amount as i64).bind(status).bind(snapshot).execute(&db.pool).await?;
    }
    let filters = BudgetExecutionFilters {
        budget_type: 3,
        period_type: Some("monthly".into()),
        start_date: Some("2026-10-01".into()),
        end_date: Some("2026-10-31".into()),
        budget_id: Some(budget),
        ..Default::default()
    };
    let uid = UserId::new(user as u64)?;
    let rows = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(rows[0]["spent_amount_cents"], 6200);
    let planned = &rows[0]["planned_breakdown"];
    assert_eq!(planned["complete"], true, "{planned}");
    assert_eq!(planned["add_to_statistical_forecast"], false);
    let groups = planned["currencies"]
        .as_array()
        .ok_or("missing currency groups")?;
    assert_eq!(
        groups.iter().find(|g| g["currency"] == "CNY").unwrap()["remaining_amount_cents"],
        4000
    );
    assert_eq!(
        groups.iter().find(|g| g["currency"] == "USD").unwrap()["remaining_amount_cents"],
        2000
    );
    assert_eq!(planned["source_count"], 2);
    let refund:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,category_id) VALUES($1,'2026-10-02Z',2000,'income','income',$2,$3) RETURNING id").bind(user).bind(account).bind(category).fetch_one(&db.pool).await?;
    link_occurrence_bill(
        &db.pool,
        user,
        period,
        &LinkOccurrenceBill {
            operation_key: "refund".into(),
            expected_version: 2,
            bill_id: refund,
            expected_bill_version: 1,
            amount_cents: 2000,
            effect: "refund".into(),
        },
    )
    .await?;
    let refunded = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(
        refunded[0]["spent_amount_cents"], 6200,
        "preserve the established actual-expense direction policy"
    );
    assert_eq!(
        refunded[0]["planned_breakdown"]["currencies"][0]["remaining_amount_cents"],
        6000
    );
    let filtered = query_postgres_budget_execution_details(
        &db.pool,
        uid,
        &BudgetExecutionFilters {
            account_ids: Some(vec![account + 100]),
            ..filters.clone()
        },
    )
    .await?;
    assert_eq!(filtered[0]["planned_breakdown"]["source_count"], 0);
    assert_eq!(filtered[0]["spent_amount_cents"], 0);
    sqlx::query("UPDATE bills SET amount_cents=-5000,version=version+1 WHERE id=$1")
        .bind(bill)
        .execute(&db.pool)
        .await?;
    let stale = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    let groups = stale[0]["planned_breakdown"]["currencies"]
        .as_array()
        .unwrap();
    assert!(
        groups.iter().find(|g| g["currency"] == "CNY").unwrap()["remaining_amount_cents"].is_null()
    );
    sqlx::query("UPDATE bills SET is_deleted=true WHERE id=$1")
        .bind(bill)
        .execute(&db.pool)
        .await?;
    let deleted = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    assert_eq!(deleted[0]["spent_amount_cents"], 200);
    let groups = deleted[0]["planned_breakdown"]["currencies"]
        .as_array()
        .unwrap();
    assert_eq!(
        groups.iter().find(|g| g["currency"] == "CNY").unwrap()["remaining_amount_cents"],
        10000
    );
    db.cleanup().await?;
    Ok(())
}
