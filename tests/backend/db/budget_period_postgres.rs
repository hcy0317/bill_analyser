mod postgres_test_support;

use std::{error::Error, io};

use bill_analyser_core::UserId;
use bill_analyser_db::{
    create_postgres_budget, create_postgres_budget_execution_snapshots, delete_postgres_budget,
    export_postgres_budgets, get_postgres_budget_by_id, import_postgres_budgets,
    query_postgres_budget_execution_details, query_postgres_budget_execution_history,
    query_postgres_budget_forecast, run_postgres_migrations, update_postgres_budget,
    BudgetCreateDraft, BudgetExecutionFilters, BudgetForecastFilters, BudgetRecord,
    BudgetUpdateDraft, DbError, PostgresPool,
};
use serde_json::{json, Value};
use sqlx::Row;

use postgres_test_support::isolated_postgres_database;

#[tokio::test]
async fn budget_currency_is_explicit_and_rollups_are_isolated_by_currency(
) -> Result<(), Box<dyn Error>> {
    let db = isolated_postgres_database("budget_currency_rollup")
        .await?
        .ok_or("isolated database required")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username) VALUES('budget-currency-rollup') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let principal = UserId::new(u64::try_from(user)?)?;
    for (currency, sub_category, amount_cents) in
        [(" cny ", "Groceries", 20000), ("USD", "Lunch", 10000)]
    {
        create_postgres_budget(
            &db.pool,
            principal,
            &BudgetCreateDraft {
                fields: json!({
                    "name": sub_category, "category":"Food", "sub_category": sub_category,
                    "currency": currency, "period_type":"monthly", "amount_cents":amount_cents,
                    "start_date":"2026-04-01", "end_date":"2026-04-30"
                })
                .as_object()
                .cloned()
                .expect("draft object"),
            },
        )
        .await?;
    }
    let parent_rows: Vec<(i64, Option<String>, i64)> = sqlx::query_as("SELECT id, currency, amount_cents FROM budgets WHERE user_id=$1 AND period_type='monthly' AND COALESCE(sub_category,'')='' ORDER BY currency NULLS LAST")
        .bind(user).fetch_all(&db.pool).await?;
    assert_eq!(
        parent_rows
            .iter()
            .map(|(_, currency, cents)| (currency.as_deref(), *cents))
            .collect::<Vec<_>>(),
        vec![(Some("CNY"), 20000), (Some("USD"), 10000)]
    );
    delete_postgres_budget(&db.pool, principal, parent_rows[0].0).await?;
    let surviving_units: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT currency FROM budgets WHERE user_id=$1 AND period_type='monthly' ORDER BY id",
    )
    .bind(user)
    .fetch_all(&db.pool)
    .await?;
    assert_eq!(
        surviving_units,
        vec![Some("USD".into()), Some("USD".into())]
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn budget_history_freezes_explicit_snapshot_currency_and_never_rewrites_legacy_amounts(
) -> Result<(), Box<dyn Error>> {
    let db = isolated_postgres_database("budget_history_currency")
        .await?
        .ok_or("isolated database required")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username) VALUES ('budget-history-currency') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let uid = UserId::new(u64::try_from(user)?)?;
    let budget: i64 = sqlx::query_scalar("INSERT INTO budgets(user_id,name,category,period_type,amount_cents,start_date,end_date,currency) VALUES($1,'food','food','monthly',10000,'2026-10-01','2026-10-31','USD') RETURNING id")
        .bind(user).fetch_one(&db.pool).await?;
    let filters = BudgetExecutionFilters {
        budget_type: 3,
        budget_id: Some(budget),
        period_type: Some("monthly".into()),
        start_date: Some("2026-10-01".into()),
        end_date: Some("2026-10-31".into()),
        ..Default::default()
    };
    assert_eq!(
        create_postgres_budget_execution_snapshots(&db.pool, uid, &filters).await?["created_count"],
        1
    );
    sqlx::query("UPDATE budgets SET currency='CNY' WHERE id=$1")
        .bind(budget)
        .execute(&db.pool)
        .await?;
    let verified = query_postgres_budget_execution_history(&db.pool, uid, &filters).await?;
    assert_eq!(verified[0]["currency"], json!("USD"));
    assert_eq!(verified[0]["spent_amount_cents"], json!(0));
    sqlx::query(
        "UPDATE budget_history SET currency=NULL, spent_amount_cents=5432 WHERE budget_id=$1",
    )
    .bind(budget)
    .execute(&db.pool)
    .await?;
    let legacy = query_postgres_budget_execution_history(&db.pool, uid, &filters).await?;
    assert_eq!(legacy[0]["currency"], Value::Null);
    assert_eq!(legacy[0]["spent_amount_cents"], Value::Null);
    assert_eq!(legacy[0]["execution_rate"], Value::Null);
    assert_eq!(legacy[0]["status"], json!("incomplete"));
    let stored: i64 =
        sqlx::query_scalar("SELECT spent_amount_cents FROM budget_history WHERE budget_id=$1")
            .bind(budget)
            .fetch_one(&db.pool)
            .await?;
    assert_eq!(stored, 5432);
    db.cleanup().await?;
    Ok(())
}

/// R7b: run on a disposable PostgreSQL with shared_preload_libraries=pg_stat_statements.
#[tokio::test]
#[ignore = "requires isolated PostgreSQL with pg_stat_statements preloaded"]
async fn budget_execution_perf_baseline() -> Result<(), Box<dyn Error>> {
    let db = isolated_postgres_database("budget_execution_perf")
        .await?
        .ok_or("isolated database required")?;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&db.pool)
        .await?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES ('budget-perf') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let uid = UserId::new(u64::try_from(user)?)?;
    let acct: i64 = sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,currency,balance_cents) VALUES($1,'fixture','cash','CNY',0) RETURNING id").bind(user).fetch_one(&db.pool).await?;
    sqlx::query("INSERT INTO categories(user_id,name,path,category_type) SELECT $1,'perf-' || s,'perf-' || s,'expense' FROM generate_series(1,96) s")
        .bind(user).execute(&db.pool).await?;
    sqlx::query("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,category_id) SELECT $1,'2026-10-15Z',100,'expense','expense',$2,c.id FROM categories c CROSS JOIN generate_series(1,48) WHERE c.user_id=$1")
        .bind(user).bind(acct).execute(&db.pool).await?;
    sqlx::query("INSERT INTO budgets(user_id,name,category,period_type,amount_cents,start_date,end_date,currency,enabled) SELECT $1,name,path,'monthly',10000,'2026-10-01','2026-10-31','CNY',false FROM categories WHERE user_id=$1")
        .bind(user).execute(&db.pool).await?;
    let filters = BudgetExecutionFilters {
        budget_type: 3,
        period_type: Some("monthly".into()),
        start_date: Some("2026-10-01".into()),
        end_date: Some("2026-10-31".into()),
        account_ids: Some(vec![acct]),
        ..Default::default()
    };
    async fn counters(pool: &PostgresPool) -> Result<(i64, i64), sqlx::Error> {
        sqlx::query_as("SELECT COALESCE(sum(calls),0)::bigint, COALESCE(sum(calls) FILTER (WHERE query LIKE 'WITH scope AS (SELECT * FROM jsonb_to_recordset(%'),0)::bigint FROM pg_stat_statements WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database()) AND query NOT LIKE '%pg_stat_statements%'")
            .fetch_one(pool).await
    }
    const RUNS: i64 = 25;
    let mut constant_total_calls: Option<i64> = None;
    for count in [1_i64, 32, 96] {
        sqlx::query("UPDATE budgets SET enabled=(id IN (SELECT id FROM budgets WHERE user_id=$1 ORDER BY id LIMIT $2)) WHERE user_id=$1")
            .bind(user).bind(count).execute(&db.pool).await?;
        let check = |rows: &[Value]| {
            assert_eq!(rows.len(), usize::try_from(count).unwrap());
            assert!(rows.iter().all(|row| row["currency"] == "CNY"
                && row["spent_amount_cents"] == 4800
                && row["execution_rate"] == 48.0));
        };
        check(&query_postgres_budget_execution_details(&db.pool, uid, &filters).await?);
        let before = counters(&db.pool).await?;
        let mut elapsed_ms = Vec::new();
        for _ in 0..RUNS {
            let at = std::time::Instant::now();
            let rows = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
            elapsed_ms.push(at.elapsed().as_secs_f64() * 1000.0);
            check(&rows);
        }
        let (total, actual) = counters(&db.pool).await?;
        let total_calls = total - before.0;
        let actual_calls = actual - before.1;
        assert_eq!(
            actual_calls, RUNS,
            "actual spending SQL must execute once per budget report"
        );
        if let Some(expected) = constant_total_calls {
            // Connection housekeeping can add an isolated statement when a pool slot opens.
            // A query per budget would add at least 31 calls per report at the next size.
            assert!(
                (total_calls - expected).abs() <= 2,
                "end-to-end SQL count grew with budget count: {expected} -> {total_calls}"
            );
        }
        constant_total_calls = Some(total_calls);
        elapsed_ms.sort_by(f64::total_cmp);
        eprintln!("R7b budgets={count} bills=4608 runs={RUNS} actual_query_calls={actual_calls} total_query_calls={total_calls} p50_ms={:.3} p95_ms={:.3}", elapsed_ms[12], elapsed_ms[23]);
    }
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn budget_actuals_batch_matches_individual_windows_and_preserves_unbounded_totals(
) -> Result<(), Box<dyn Error>> {
    let db = isolated_postgres_database("budget_actual_windows")
        .await?
        .ok_or("isolated database required")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username) VALUES ('budget-actual-windows') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let uid = UserId::new(u64::try_from(user)?)?;
    let filters = BudgetExecutionFilters {
        budget_type: 3,
        period_type: Some("monthly".into()),
        ..Default::default()
    };
    assert!(
        query_postgres_budget_execution_details(&db.pool, uid, &filters)
            .await?
            .is_empty()
    );

    let cny: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,account_type,currency,balance_cents)
         VALUES ($1,'wallet','cash','CNY',0) RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    sqlx::query(
        "INSERT INTO accounts(user_id,name,account_type,currency,balance_cents)
         VALUES ($1,'foreign','cash','USD',0)",
    )
    .bind(user)
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "INSERT INTO categories(user_id,name,path,category_type)
         VALUES ($1,'Lunch','Food/Lunch','expense'), ($1,'Tea','Food/Tea','expense')",
    )
    .bind(user)
    .execute(&db.pool)
    .await?;
    sqlx::query(
        r#"INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,
                             source_account_id,category_id,standard_payload)
           SELECT $1,v.at_time::timestamptz,v.cents,'expense','expense',a.id,c.id,v.payload::jsonb
           FROM (VALUES
                ('2026-10-01 00:00Z',100,'wallet','Lunch','{}'),
                ('2026-10-14 23:59:59.999Z',150,'wallet','Lunch','{}'),
                ('2026-10-15 00:00Z',200,'wallet','Lunch','{}'),
                ('2026-10-14 12:00Z',300,'wallet','Tea','{}'),
                ('2026-10-15 00:00Z',400,'wallet','Tea','{}'),
                ('2026-10-31 23:59:59.999Z',500,'wallet','Tea','{}'),
                ('2026-11-01 00:00Z',600,'wallet','Tea','{}'),
                ('2026-10-15 12:00Z',700,'wallet',NULL,'{}'),
                ('2026-10-15 13:00Z',800,'foreign','Tea','{}'),
                ('2026-10-17 12:00Z',900,'wallet',NULL,'{"main_category":"Food","sub_category":"Tea"}')
           ) AS v(at_time,cents,account,category,payload)
           JOIN accounts a ON a.user_id=$1 AND a.name=v.account
           LEFT JOIN categories c ON c.user_id=$1 AND c.name=v.category"#,
    )
    .bind(user)
    .execute(&db.pool)
    .await?;
    sqlx::query(
        "INSERT INTO budgets(user_id,name,category,sub_category,period_type,amount_cents,start_date,end_date,currency)
         VALUES ($1,'Food','Food','','monthly',10000,'2026-10-01','2026-10-31','CNY'),
                ($1,'Lunch','Food','Lunch','monthly',10000,'2026-10-01','2026-10-14','CNY'),
                ($1,'Tea','Food','Tea','monthly',10000,'2026-10-15','2026-10-31','CNY'),
                ($1,'Empty','Other','','monthly',10000,'2026-10-01','2026-10-31','CNY')",
    )
    .bind(user)
    .execute(&db.pool)
    .await?;
    let wallet = BudgetExecutionFilters {
        account_ids: Some(vec![cny]),
        ..filters.clone()
    };
    let scoped = query_postgres_budget_execution_details(&db.pool, uid, &wallet).await?;
    assert_eq!(scoped.len(), 4);
    for (name, expected) in [("Food", 2550), ("Lunch", 250), ("Tea", 1800), ("Empty", 0)] {
        let row = scoped.iter().find(|item| item["name"] == name).unwrap();
        assert_eq!(row["spent_amount_cents"], expected, "{name}");
        let single = BudgetExecutionFilters {
            budget_id: row["id"].as_i64(),
            ..wallet.clone()
        };
        let detail = query_postgres_budget_execution_details(&db.pool, uid, &single).await?;
        assert_eq!(detail.as_slice(), std::slice::from_ref(row));
    }
    let multi_currency = query_postgres_budget_execution_details(&db.pool, uid, &filters).await?;
    let tea = multi_currency
        .iter()
        .find(|row| row["name"] == "Tea")
        .unwrap();
    assert_eq!(tea["spent_amount_cents"], Value::Null);
    assert_eq!(tea["actual_breakdown"]["comparable_subtotal_cents"], 1800);
    assert_eq!(tea["actual_breakdown"]["excluded_count"], 1);

    sqlx::query(
        "INSERT INTO budgets(user_id,name,category,period_type,amount_cents,start_date,end_date,currency)
         VALUES ($1,'All',NULL,'monthly',10000,'2026-10-01','2026-10-31','CNY')",
    )
    .bind(user)
    .execute(&db.pool)
    .await?;
    let mixed = query_postgres_budget_execution_details(&db.pool, uid, &wallet).await?;
    assert_eq!(mixed.len(), 5);
    assert!(scoped.iter().all(|row| mixed.contains(row)));
    let all = mixed.iter().find(|row| row["name"] == "All").unwrap();
    assert_eq!(all["spent_amount_cents"], 3250);

    sqlx::query("UPDATE budgets SET category='Food', start_date='2026-09-01', end_date=NULL WHERE user_id=$1 AND name='All'")
        .bind(user)
        .execute(&db.pool)
        .await?;
    let open = query_postgres_budget_execution_details(&db.pool, uid, &wallet).await?;
    let all = open.iter().find(|row| row["name"] == "All").unwrap();
    assert_eq!(all["spent_amount_cents"], 3150);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn weekly_forecast_uses_the_core_posix_monday_bucket_contract() -> Result<(), Box<dyn Error>>
{
    let database = isolated_postgres_database("budget_period_contract")
        .await?
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for budget period contracts",
            )
        })?;

    let outcome = async {
        let user_id = seed_weekly_forecast_fixture(&database.pool).await?;
        let forecast = query_postgres_budget_forecast(
            &database.pool,
            UserId::new(u64::try_from(user_id)?)?,
            &BudgetForecastFilters {
                budget_type: 3,
                period_type: "weekly".to_string(),
                start_date: "2021-01-01".to_string(),
                end_date: "2021-01-10".to_string(),
                forecast_strategy: "historical_average".to_string(),
                history_periods: 3,
            },
        )
        .await?;

        let food = forecast
            .iter()
            .find(|item| item["category"] == "餐饮")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing food forecast"))?;
        let period_labels = food["periods"]
            .as_array()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "periods is not an array"))?
            .iter()
            .map(|period| {
                period["period"]
                    .as_str()
                    .map(ToString::to_string)
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "period label is not text")
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;

        Ok::<_, Box<dyn Error>>((food["current_spent_cents"].clone(), period_labels))
    }
    .await;

    let cleanup = database.cleanup().await;
    let (current_spent_cents, period_labels) = outcome?;
    cleanup?;

    assert_eq!(current_spent_cents, Value::from(1_200));
    assert_eq!(period_labels, vec!["2021-00", "2021-01"]);
    Ok(())
}

#[tokio::test]
async fn budget_read_models_reject_an_unknown_period_before_querying() -> Result<(), Box<dyn Error>>
{
    let database = isolated_postgres_database("budget_period_invalid")
        .await?
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for budget period contracts",
            )
        })?;
    let forecast_outcome = query_postgres_budget_forecast(
        &database.pool,
        UserId::new(1)?,
        &BudgetForecastFilters {
            budget_type: 3,
            period_type: "fortnight".to_string(),
            start_date: "2021-01-01".to_string(),
            end_date: "2021-01-10".to_string(),
            forecast_strategy: "historical_average".to_string(),
            history_periods: 3,
        },
    )
    .await;
    let history_outcome = query_postgres_budget_execution_history(
        &database.pool,
        UserId::new(1)?,
        &BudgetExecutionFilters {
            budget_type: 3,
            period_type: Some("fortnight".to_string()),
            start_date: Some("2021-01-01".to_string()),
            end_date: Some("2021-01-10".to_string()),
            ..BudgetExecutionFilters::default()
        },
    )
    .await;
    database.cleanup().await?;

    assert!(matches!(
        forecast_outcome,
        Err(DbError::InvalidOperation(message))
            if message == "Invalid period_type: fortnight"
    ));
    assert!(matches!(
        history_outcome,
        Err(DbError::InvalidOperation(message))
            if message == "Invalid period_type: fortnight"
    ));
    Ok(())
}

#[tokio::test]
async fn budget_writers_are_strict_and_bulk_errors_do_not_abort_valid_rows(
) -> Result<(), Box<dyn Error>> {
    let database = isolated_postgres_database("budget_period_writer")
        .await?
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for budget period contracts",
            )
        })?;

    let outcome = async {
        let user_id: i64 = sqlx::query(
            "INSERT INTO users (username) VALUES ('budget-period-writer') RETURNING id",
        )
        .fetch_one(&database.pool)
        .await?
        .try_get("id")?;
        let user = UserId::new(u64::try_from(user_id)?)?;

        let created_id = create_postgres_budget(
            &database.pool,
            user,
            &BudgetCreateDraft {
                fields: budget_record(json!({
                    "name": "规范月度预算",
                    "category": "餐饮",
                    "sub_category": "午餐",
                    "period_type": " monthly ",
                    "amount_cents": 12_345,
                    "start_date": "2026-06-01"
                })),
            },
        )
        .await?;
        let created = get_postgres_budget_by_id(&database.pool, user, created_id)
            .await?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "created budget missing"))?;
        let primary_id = create_postgres_budget(
            &database.pool,
            user,
            &BudgetCreateDraft {
                fields: budget_record(json!({
                    "name": "无子类月度预算",
                    "category": "无子类分类",
                    "period_type": "monthly",
                    "amount_cents": 500,
                    "start_date": "2026-09-01"
                })),
            },
        )
        .await?;
        let deleted_primary = delete_postgres_budget(&database.pool, user, primary_id).await?;
        let daily_id = create_postgres_budget(
            &database.pool,
            user,
            &BudgetCreateDraft {
                fields: budget_record(json!({
                    "name": "每日预算",
                    "category": "日常",
                    "period_type": "daily",
                    "amount_cents": 600,
                    "start_date": "2026-09-01"
                })),
            },
        )
        .await?;

        let invalid_create = create_postgres_budget(
            &database.pool,
            user,
            &BudgetCreateDraft {
                fields: budget_record(json!({
                    "name": "非法周期预算",
                    "category": "餐饮",
                    "period_type": "fortnight",
                    "amount_cents": 99,
                    "start_date": "2026-06-01"
                })),
            },
        )
        .await;
        let invalid_update = update_postgres_budget(
            &database.pool,
            user,
            created_id,
            &BudgetUpdateDraft {
                fields: budget_record(json!({"period_type": "fortnight"})),
            },
        )
        .await;
        let after_invalid_update = get_postgres_budget_by_id(&database.pool, user, created_id)
            .await?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "updated budget missing"))?;
        let valid_update = update_postgres_budget(
            &database.pool,
            user,
            created_id,
            &BudgetUpdateDraft {
                fields: budget_record(json!({"amount_cents": 13_579})),
            },
        )
        .await?;

        let import = import_postgres_budgets(
            &database.pool,
            user,
            &[
                budget_record(json!({
                    "name": "导入非法周期",
                    "category": "餐饮",
                    "period_type": "fortnight",
                    "amount_cents": 100,
                    "start_date": "2026-07-01"
                })),
                budget_record(json!({
                    "name": "导入缺省月度",
                    "category": "餐饮",
                    "amount_cents": 200,
                    "start_date": "2026-07-01"
                })),
                budget_record(json!({
                    "name": "导入空白月度",
                    "category": "餐饮",
                    "period_type": "   ",
                    "amount_cents": 300,
                    "start_date": "2026-08-01"
                })),
                budget_record(json!({
                    "name": "规范月度预算",
                    "category": "餐饮",
                    "sub_category": "午餐",
                    "amount_cents": 22_222,
                    "start_date": "2026-06-01"
                })),
            ],
            true,
        )
        .await?;
        let imported_periods = sqlx::query(
            r#"
            SELECT name, period_type
            FROM budgets
            WHERE user_id = $1 AND name LIKE '导入%' AND period_type = 'monthly'
            ORDER BY name
            "#,
        )
        .bind(user_id)
        .fetch_all(&database.pool)
        .await?
        .into_iter()
        .map(|row| {
            Ok((
                row.try_get::<String, _>("name")?,
                row.try_get::<String, _>("period_type")?,
            ))
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;

        Ok::<_, Box<dyn Error>>((
            created,
            deleted_primary,
            daily_id,
            invalid_create,
            invalid_update,
            after_invalid_update,
            valid_update,
            import,
            imported_periods,
        ))
    }
    .await;

    let cleanup = database.cleanup().await;
    let (
        created,
        deleted_primary,
        daily_id,
        invalid_create,
        invalid_update,
        after_invalid_update,
        valid_update,
        import,
        imported_periods,
    ) = outcome?;
    cleanup?;

    assert_eq!(created["period_type"], "monthly");
    assert_eq!(deleted_primary.len(), 3);
    assert!(daily_id > 0);
    assert!(matches!(
        invalid_create,
        Err(DbError::InvalidOperation(message))
            if message == "Invalid period_type: fortnight"
    ));
    assert!(matches!(
        invalid_update,
        Err(DbError::InvalidOperation(message))
            if message == "Invalid period_type: fortnight"
    ));
    assert_eq!(after_invalid_update["period_type"], "monthly");
    assert!(valid_update);
    assert_eq!(import["created"], 2);
    assert_eq!(import["updated"], 1);
    assert_eq!(import["errors"], 1);
    assert_eq!(
        imported_periods,
        vec![
            ("导入空白月度".to_string(), "monthly".to_string()),
            ("导入缺省月度".to_string(), "monthly".to_string()),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn budget_period_constraint_is_validated_and_rejects_raw_unknown_values(
) -> Result<(), Box<dyn Error>> {
    let database = isolated_postgres_database("budget_period_constraint")
        .await?
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for budget period contracts",
            )
        })?;

    let outcome = async {
        let validated: bool = sqlx::query(
            r#"
            SELECT convalidated
            FROM pg_constraint
            WHERE conname = 'chk_budgets_period_type'
              AND conrelid = 'budgets'::regclass
            "#,
        )
        .fetch_one(&database.pool)
        .await?
        .try_get("convalidated")?;
        let user_id: i64 = sqlx::query(
            "INSERT INTO users (username) VALUES ('budget-period-constraint') RETURNING id",
        )
        .fetch_one(&database.pool)
        .await?
        .try_get("id")?;
        let error = sqlx::query(
            r#"
            INSERT INTO budgets (
                user_id, name, category, period_type, amount_cents, start_date
            )
            VALUES ($1, '非法周期', '餐饮', 'fortnight', 100, '2026-06-01')
            "#,
        )
        .bind(user_id)
        .execute(&database.pool)
        .await
        .expect_err("unknown period must violate the database constraint");
        Ok::<_, Box<dyn Error>>((validated, error))
    }
    .await;

    let cleanup = database.cleanup().await;
    let (validated, error) = outcome?;
    cleanup?;

    assert!(validated);
    let database_error = error
        .as_database_error()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing database error"))?;
    assert_eq!(database_error.code().as_deref(), Some("23514"));
    assert_eq!(database_error.constraint(), Some("chk_budgets_period_type"));
    Ok(())
}

#[tokio::test]
async fn budget_period_migration_upgrades_valid_history_and_rejects_dirty_history(
) -> Result<(), Box<dyn Error>> {
    let database = isolated_postgres_database("budget_period_upgrade")
        .await?
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for budget period contracts",
            )
        })?;

    let outcome = async {
        sqlx::query("ALTER TABLE budgets DROP CONSTRAINT chk_budgets_period_type")
            .execute(&database.pool)
            .await?;
        sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 28")
            .execute(&database.pool)
            .await?;
        let user_id: i64 = sqlx::query(
            "INSERT INTO users (username) VALUES ('budget-period-upgrade') RETURNING id",
        )
        .fetch_one(&database.pool)
        .await?
        .try_get("id")?;
        sqlx::query(
            r#"
            INSERT INTO budgets (
                user_id, name, category, period_type, amount_cents, start_date
            )
            VALUES ($1, '合法旧数据', '餐饮', 'monthly', 100, '2026-06-01')
            "#,
        )
        .bind(user_id)
        .execute(&database.pool)
        .await?;
        run_postgres_migrations(&database.pool).await?;
        let validated_after_upgrade: bool = sqlx::query(
            r#"
            SELECT convalidated
            FROM pg_constraint
            WHERE conname = 'chk_budgets_period_type'
              AND conrelid = 'budgets'::regclass
            "#,
        )
        .fetch_one(&database.pool)
        .await?
        .try_get("convalidated")?;

        sqlx::query("ALTER TABLE budgets DROP CONSTRAINT chk_budgets_period_type")
            .execute(&database.pool)
            .await?;
        sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 28")
            .execute(&database.pool)
            .await?;
        sqlx::query(
            r#"
            INSERT INTO budgets (
                user_id, name, category, period_type, amount_cents, start_date
            )
            VALUES ($1, '非法旧数据', '餐饮', 'fortnight', 100, '2026-07-01')
            "#,
        )
        .bind(user_id)
        .execute(&database.pool)
        .await?;
        let dirty_upgrade = run_postgres_migrations(&database.pool).await;

        Ok::<_, Box<dyn Error>>((validated_after_upgrade, dirty_upgrade))
    }
    .await;

    let cleanup = database.cleanup().await;
    let (validated_after_upgrade, dirty_upgrade) = outcome?;
    cleanup?;

    assert!(validated_after_upgrade);
    assert!(
        dirty_upgrade.is_err(),
        "dirty legacy period must stop migration"
    );
    Ok(())
}

fn budget_record(value: Value) -> BudgetRecord {
    value
        .as_object()
        .cloned()
        .expect("budget fixture must be an object")
}

async fn seed_weekly_forecast_fixture(pool: &PostgresPool) -> Result<i64, Box<dyn Error>> {
    let user_id: i64 =
        sqlx::query("INSERT INTO users (username) VALUES ('budget-period-owner') RETURNING id")
            .fetch_one(pool)
            .await?
            .try_get("id")?;
    let category_id: i64 = sqlx::query(
        r#"
        INSERT INTO categories (user_id, name, category_type, path)
        VALUES ($1, '餐饮', 'expense', '餐饮')
        RETURNING id
        "#,
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?
    .try_get("id")?;

    sqlx::query(
        r#"
        INSERT INTO budgets (
            user_id, name, category, sub_category, period_type,
            amount_cents, start_date, end_date
        )
        VALUES ($1, '每周餐饮', '餐饮', '', 'weekly', 20000, '2020-12-28', '2021-01-31')
        "#,
    )
    .bind(user_id)
    .execute(pool)
    .await?;

    for (occurred_at, amount_cents, source_hash) in [
        ("2021-01-01T12:00:00Z", 1_200_i64, "weekly-2021-00"),
        ("2021-01-04T12:00:00Z", 3_400_i64, "weekly-2021-01-a"),
        ("2021-01-10T12:00:00Z", 5_600_i64, "weekly-2021-01-b"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO bills (
                user_id, occurred_at, amount_cents, direction, transaction_type,
                category_id, source_hash, standard_payload
            )
            VALUES ($1, $2::timestamptz, $3, 'expense', 'expense', $4, $5, '{"type":"支出","currency":"CNY"}')
            "#,
        )
        .bind(user_id)
        .bind(occurred_at)
        .bind(amount_cents)
        .bind(category_id)
        .bind(source_hash)
        .execute(pool)
        .await?;
    }

    Ok(user_id)
}

#[tokio::test]
async fn history_preserves_per_budget_snapshots_fills_missing_windows_and_purges_stale_rows(
) -> Result<(), Box<dyn Error>> {
    let db = isolated_postgres_database("budget_history_gaps")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('history-gaps') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let uid = UserId::new(user as u64)?;
    let mut ids = Vec::new();
    for (name, start, end) in [
        ("food", "2026-08-01", "2026-09-30"),
        ("rent", "2026-08-10", "2026-08-31"),
    ] {
        let id: i64 = sqlx::query_scalar("INSERT INTO budgets(user_id,name,category,period_type,start_date,end_date,currency,amount_cents) VALUES($1,$2,$2,'monthly',$3::date,$4::date,'USD',10000) RETURNING id").bind(user).bind(name).bind(start).bind(end).fetch_one(&db.pool).await?;
        let cat: i64 = sqlx::query_scalar("INSERT INTO categories(user_id,name,path,category_type) VALUES($1,$2,$2,'3') RETURNING id").bind(user).bind(name).fetch_one(&db.pool).await?;
        ids.push((id, cat));
    }
    let filters = BudgetExecutionFilters {
        budget_type: 3,
        period_type: Some("monthly".into()),
        start_date: Some("2026-08-01".into()),
        end_date: Some("2026-08-31".into()),
        ..Default::default()
    };
    let insert = "INSERT INTO bills(user_id,category_id,occurred_at,direction,transaction_type,amount_cents,standard_payload) VALUES($1,$2,$3::timestamptz,'expense','expense',$4,$5)";
    for (idx, day, cents) in [
        (0, "2026-08-01", 150_i64),
        (0, "2026-09-05", 175),
        (1, "2026-08-09", 1000),
        (1, "2026-08-10", 200),
    ] {
        sqlx::query(insert)
            .bind(user)
            .bind(ids[idx].1)
            .bind(day)
            .bind(cents)
            .bind(json!({"currency":"USD"}))
            .execute(&db.pool)
            .await?;
    }
    let created = create_postgres_budget_execution_snapshots(&db.pool, uid, &filters).await?;
    assert_eq!(created["created_count"], 2);
    sqlx::query("DELETE FROM budget_history WHERE budget_id=$1")
        .bind(ids[1].0)
        .execute(&db.pool)
        .await?;
    sqlx::query("UPDATE budget_history SET spent_amount_cents=777 WHERE budget_id=$1")
        .bind(ids[0].0)
        .execute(&db.pool)
        .await?;
    let exact = query_postgres_budget_execution_history(&db.pool, uid, &filters).await?;
    assert_eq!(exact.len(), 2);
    assert_eq!(exact[0]["budget_id"], ids[1].0);
    assert_eq!(exact[0]["spent_amount_cents"], 200);
    assert_eq!(exact[1]["spent_amount_cents"], 777);
    let span = BudgetExecutionFilters {
        end_date: Some("2026-09-30".into()),
        ..filters.clone()
    };
    let rows = query_postgres_budget_execution_history(&db.pool, uid, &span).await?;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["period_start"], "2026-09-01");
    assert_eq!(rows[0]["spent_amount_cents"], 175);
    assert_eq!(rows[0]["actual_breakdown"]["complete"], true);
    assert_eq!(rows[1..], exact);
    let scoped = BudgetExecutionFilters {
        category_id: Some(ids[0].1),
        ..span.clone()
    };
    let scoped_rows = query_postgres_budget_execution_history(&db.pool, uid, &scoped).await?;
    assert_eq!(scoped_rows.len(), 2);
    assert_eq!(scoped_rows[1]["spent_amount_cents"], 150);
    assert_eq!(
        create_postgres_budget_execution_snapshots(&db.pool, uid, &scoped).await?["created_count"],
        1
    );
    sqlx::query(insert)
        .bind(user)
        .bind(ids[0].1)
        .bind("2026-08-15")
        .bind(500_i64)
        .bind(json!({}))
        .execute(&db.pool)
        .await?;
    assert_eq!(
        create_postgres_budget_execution_snapshots(&db.pool, uid, &filters).await?["created_count"],
        1
    );
    let refreshed = query_postgres_budget_execution_history(&db.pool, uid, &filters).await?;
    assert_eq!(refreshed.len(), 2);
    assert_eq!(refreshed[1]["status"], "incomplete");
    assert_eq!(refreshed[1]["spent_amount_cents"], Value::Null);
    assert_eq!(refreshed[1]["actual_breakdown"]["unknown_count"], 1);
    let survivors: i64 =
        sqlx::query_scalar("SELECT count(*) FROM budget_history WHERE budget_id=$1")
            .bind(ids[0].0)
            .fetch_one(&db.pool)
            .await?;
    assert_eq!(
        survivors, 1,
        "only the differently filtered snapshot should remain"
    );
    let no_dates = BudgetExecutionFilters {
        start_date: None,
        end_date: None,
        ..filters
    };
    assert_eq!(
        query_postgres_budget_execution_history(&db.pool, uid, &no_dates)
            .await?
            .len(),
        1
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn manual_rollups_survive_child_moves_overrides_and_last_child_removal(
) -> Result<(), Box<dyn Error>> {
    let db = isolated_postgres_database("budget_parent_origin")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-parents') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let uid = UserId::new(user as u64)?;
    let draft = |sub: &str| BudgetCreateDraft {
        fields: budget_record(json!({
            "category":"food", "sub_category":sub,"name":sub,"period_type":"monthly",
            "amount_cents":1234,"currency":"EUR","start_date":"2026-06-01","end_date":"2026-06-30"
        })),
    };
    let first = create_postgres_budget(&db.pool, uid, &draft("breakfast")).await?;
    let second = create_postgres_budget(&db.pool, uid, &draft("dinner")).await?;
    let get_id = "SELECT id FROM budgets WHERE user_id=$1 AND category='food' AND period_type=$2 AND sub_category=$3";
    let primary: i64 = sqlx::query_scalar(get_id)
        .bind(user)
        .bind("monthly")
        .bind("")
        .fetch_one(&db.pool)
        .await?;
    let quarter: i64 = sqlx::query_scalar(get_id)
        .bind(user)
        .bind("quarterly")
        .bind("dinner")
        .fetch_one(&db.pool)
        .await?;
    for (id, origin) in [(primary, "sub_category_rollup"), (quarter, "period_rollup")] {
        let metadata: Value = sqlx::query_scalar("SELECT metadata FROM budgets WHERE id=$1")
            .bind(id)
            .fetch_one(&db.pool)
            .await?;
        assert_eq!(
            metadata,
            json!({"auto_derived":true,"derived_origin":origin})
        );
    }
    let patch = |fields| BudgetUpdateDraft {
        fields: budget_record(fields),
    };
    update_postgres_budget(
        &db.pool,
        uid,
        first,
        &patch(json!({"category":"travel","end_date":"2026-06-12"})),
    )
    .await?;
    let before = get_postgres_budget_by_id(&db.pool, uid, primary)
        .await?
        .unwrap();
    assert_eq!(before["end_date"], "2026-06-30");
    assert_eq!(before["auto_derived"], true);
    assert_eq!(before["amount_cents"], 2468);
    let moved:i64 = sqlx::query_scalar("SELECT id FROM budgets WHERE category='travel' AND period_type='monthly' AND sub_category=''").fetch_one(&db.pool).await?;
    assert_eq!(
        get_postgres_budget_by_id(&db.pool, uid, moved)
            .await?
            .unwrap()["end_date"],
        "2026-06-12"
    );
    update_postgres_budget(
        &db.pool,
        uid,
        second,
        &patch(json!({"end_date":"2026-06-25"})),
    )
    .await?;
    assert_eq!(
        get_postgres_budget_by_id(&db.pool, uid, primary)
            .await?
            .unwrap()["end_date"],
        "2026-06-25"
    );
    update_postgres_budget(&db.pool, uid, primary, &patch(json!({"amount_cents":5000}))).await?;
    update_postgres_budget(&db.pool, uid, quarter, &patch(json!({"end_date":null}))).await?;
    update_postgres_budget(
        &db.pool,
        uid,
        second,
        &patch(json!({"amount_cents":3000,"end_date":"2026-06-21"})),
    )
    .await?;
    let removed = delete_postgres_budget(&db.pool, uid, second).await?;
    assert_eq!(removed, vec![second]);
    let month = get_postgres_budget_by_id(&db.pool, uid, primary)
        .await?
        .unwrap();
    assert_eq!(month["auto_derived"], false);
    assert_eq!(month["end_date"], "2026-06-25");
    assert_eq!(month["amount_cents"], 5000);
    let q = get_postgres_budget_by_id(&db.pool, uid, quarter)
        .await?
        .unwrap();
    assert_eq!(q["auto_derived"], false);
    assert_eq!(q["end_date"], Value::Null);
    assert_eq!(q["amount_cents"], 3000);
    let removed = delete_postgres_budget(&db.pool, uid, first).await?;
    assert_eq!(removed.len(), 6);
    assert!(removed.contains(&first) && removed.contains(&moved));
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn blank_budget_remarks_round_trip_and_skip_duplicate_import() -> Result<(), Box<dyn Error>> {
    let db = isolated_postgres_database("budget_blank_remarks")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-blank') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let uid = UserId::new(u64::try_from(user)?)?;
    let id = create_postgres_budget(
        &db.pool,
        uid,
        &BudgetCreateDraft {
            fields: budget_record(json!({
                "name": "", "category": "餐饮", "amount_cents": 12345,
                "period_type": "yearly", "start_date": "2026-01-01"
            })),
        },
    )
    .await?;
    let exported = export_postgres_budgets(&db.pool, uid).await?;
    delete_postgres_budget(&db.pool, uid, id).await?;
    let rows: Vec<_> = exported.iter().cloned().map(budget_record).collect();
    let first = import_postgres_budgets(&db.pool, uid, &rows, false).await?;
    let restored = export_postgres_budgets(&db.pool, uid).await?;
    let second = import_postgres_budgets(&db.pool, uid, &rows, false).await?;
    db.cleanup().await?;

    assert_eq!(first["errors"], 0, "{first}");
    assert_eq!(first["created"], 1);
    assert_eq!(restored, exported);
    assert_eq!(restored[0]["name"], "");
    assert_eq!(restored[0]["category"], "餐饮");
    assert_eq!(restored[0]["amount_cents"], 12345);
    assert_eq!(second["errors"], 0, "{second}");
    assert_eq!(second["skipped"], 1);
    assert_eq!(second["created"], 0);
    assert_eq!(second["updated"], 0);
    Ok(())
}

#[tokio::test]
async fn import_matches_first_null_identity_and_isolates_invalid_rows() -> Result<(), Box<dyn Error>>
{
    let db = isolated_postgres_database("budget_import_identity")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-import') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let uid = UserId::new(user as u64)?;
    sqlx::query("INSERT INTO budgets(user_id,name,category,period_type,start_date,amount_cents) SELECT $1,'old',NULL,'daily','2026-02-01',123 FROM generate_series(1,2)").bind(user).execute(&db.pool).await?;
    let rows = [
        budget_record(json!({"name":"invalid","amount_cents":"1.23","start_date":"2026-02-01"})),
        budget_record(json!({"name":"missing","start_date":"2026-02-01"})),
        budget_record(
            json!({"name":"renamed","period_type":"daily","amount_cents":987,"start_date":"2026-02-01"}),
        ),
        budget_record(
            json!({"name":"renamed","period_type":"daily","amount_cents":666,"start_date":"2026-02-02"}),
        ),
    ];
    let result = import_postgres_budgets(&db.pool, uid, &rows, true).await?;
    assert_eq!(result["updated"], 1);
    assert_eq!(result["created"], 1);
    assert_eq!(result["errors"], 2);
    assert_eq!(result["error_details"].as_array().unwrap().len(), 2);
    let amounts: Vec<i64> =
        sqlx::query_scalar("SELECT amount_cents FROM budgets WHERE user_id=$1 ORDER BY id")
            .bind(user)
            .fetch_all(&db.pool)
            .await?;
    assert_eq!(amounts, vec![987, 123, 666]);
    db.cleanup().await?;
    Ok(())
}
