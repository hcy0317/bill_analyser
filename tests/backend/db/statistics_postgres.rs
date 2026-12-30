use std::{env, error::Error, str::FromStr};

use bill_analyser_core::{
    statistics::{parse_statistics_year_month_range, StatisticsYearMonthRangeMode},
    UserId,
};
use bill_analyser_db::{
    query_postgres_asset_trends_payload, query_postgres_bills,
    query_postgres_category_statistics_payload, query_postgres_category_trends_payload,
    query_postgres_filtered_transaction_amount_period,
    query_postgres_statistics_analyzer_report_payload,
    query_postgres_statistics_analyzer_trends_payload, query_postgres_transaction_amount_period,
    query_postgres_transaction_amount_windows, run_postgres_migrations, BillCategoryFilter,
    BillFilters, StatisticsBillFilters, TransactionAmountExclusions, TransactionAmountWindow,
};
use chrono::{Datelike, Local, Months, NaiveDate};
use serde_json::{json, Value};
use sqlx::{postgres::PgConnectOptions, postgres::PgPoolOptions, Executor, Row};

mod postgres_test_support;

#[tokio::test]
async fn asset_replay_uses_ordered_raw_legs_across_the_opening_boundary(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("asset_replay")
        .await?
        .expect("asset replay requires an isolated PostgreSQL database");
    let pool = &db.pool;
    let user_id: i64 =
        sqlx::query_scalar("INSERT INTO users (username) VALUES ('assets') RETURNING id")
            .fetch_one(pool)
            .await?;
    let user = UserId::new(user_id as u64)?;
    let cash = insert_account(pool, user_id, "现金", 0, 1200).await?;
    let bank = insert_account(pool, user_id, "银行", 0, 700).await?;
    let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
    sqlx::query(
        r#"INSERT INTO bills (user_id, occurred_at, amount_cents, direction,
               transaction_type, account_id, transfer_target_account_id, standard_payload, is_deleted)
           VALUES
            ($1, '2026-01-01 23:59:59.999999Z', 501, 'expense', '投资', $2, $3,
                '{"destinationAmountCents":" 333 "}', false),
            ($1, '2026-01-01 23:59:59.999999Z', 3, 'expense', '4', $3, $2,
                '{"destination_amount_cents":null,"destinationAmountCents":99}', false),
            ($1, '2026-01-01 23:59:59.999999Z', 99, 'expense', 'unknown', $2, NULL, '{}', true),
            ($1, '2026-01-02 00:00:00Z', -69, 'income', ' INCOME ', $2, NULL, '{}', false),
            ($1, '2026-01-02 23:59:59.999999Z', 200, 'expense', 'transfer', $2, $3,
                '{"destination_amount_cents":0}', false),
            ($1, '2026-01-03 00:00:00Z', 99, 'expense', 'unknown', $2, NULL, '{}', false)"#,
    )
    .bind(user_id)
    .bind(cash)
    .bind(bank)
    .execute(pool)
    .await?;
    let payload = query_postgres_asset_trends_payload(pool, user, day, day).await?;
    assert_json_asset_amount(&payload["items"][0], cash, 702, 571);
    assert_json_asset_amount(&payload["items"][0], bank, 1030, 1030);

    // The history delta itself fits, but adding it to this initial balance cannot.
    sqlx::query("UPDATE accounts SET metadata=$1 WHERE id=$2")
        .bind(json!({"initial_balance_cents": i64::MAX}))
        .bind(bank)
        .execute(pool)
        .await?;
    let invalid_opening = query_postgres_asset_trends_payload(pool, user, day, day)
        .await
        .expect_err("opening balance must not wrap or return a partial chart");
    assert!(invalid_opening
        .to_string()
        .contains("asset trend opening balance exceeds integer cents range"));
    sqlx::query("UPDATE accounts SET metadata=$1 WHERE id=$2")
        .bind(json!({"initial_balance_cents": 700}))
        .bind(bank)
        .execute(pool)
        .await?;

    // The existing SQL window follows the session timezone, while the chart groups UTC
    // dates. A row on the previous UTC day in this window is neither history nor today.
    let local = PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone())
        .await?;
    local.execute("SET TIME ZONE 'Asia/Shanghai'").await?;
    sqlx::query("UPDATE bills SET is_deleted=false WHERE user_id=$1 AND is_deleted")
        .bind(user_id)
        .execute(&local)
        .await?;
    let local_day = query_postgres_asset_trends_payload(&local, user, day, day).await?;
    assert_json_asset_amount(&local_day["items"][0], cash, 1200, 1269);
    assert_json_asset_amount(&local_day["items"][0], bank, 700, 700);
    local.close().await;
    let invalid = query_postgres_asset_trends_payload(pool, user, day, day)
        .await
        .expect_err("the same unsupported transaction is in the UTC opening balance");
    assert!(invalid
        .to_string()
        .contains("invalid backend transaction type"));

    // All three movements share a timestamp. Summing the period first would conceal
    // the intermediate overflow even though the net change fits into an i64.
    sqlx::query(
        r#"INSERT INTO bills (user_id, occurred_at, direction, transaction_type, amount_cents, account_id)
           VALUES ($1, '2025-01-01Z', 'income', 'income', 9223372036854775807, $2),
                  ($1, '2025-01-01Z', 'income', 'income', 1, $2),
                  ($1, '2025-01-01Z', 'expense', 'expense', 1, $2)"#,
    )
    .bind(user_id)
    .bind(cash)
    .execute(pool)
    .await?;
    let overflow = query_postgres_asset_trends_payload(pool, user, day, day)
        .await
        .expect_err("history must be applied in (occurred_at, id) order");
    assert!(overflow
        .to_string()
        .contains("statistics account balance exceeds integer cents range"));
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn calendar_resolves_only_owned_category_labels_and_keeps_partial_overrides(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("statistics_labels")
        .await?
        .expect("category projection requires an isolated PostgreSQL database");
    let pool = &db.pool;
    let uid: i64 =
        sqlx::query_scalar("INSERT INTO users (username) VALUES ('labels') RETURNING id")
            .fetch_one(pool)
            .await?;
    let other: i64 =
        sqlx::query_scalar("INSERT INTO users (username) VALUES ('other') RETURNING id")
            .fetch_one(pool)
            .await?;
    let own = insert_category(pool, uid, "fallback", "　餐饮 // 工作日 / 午餐　").await?;
    let foreign = insert_category(pool, other, "private", "其他/私密").await?;
    sqlx::query(
        r#"INSERT INTO bills (user_id, category_id, occurred_at, direction, amount_cents, standard_payload)
           VALUES ($1, $2, '2026-01-02 12:00Z', 'expense', 101, '{"main_category":"覆盖主类"}'),
                  ($1, $2, '2026-01-02 12:00Z', 'expense', 102, '{"main_category":"","sub_category":"覆盖子类"}'),
                  ($1, $3, '2026-01-02 12:00Z', 'expense', 103, '{}'),
                  ($1, NULL, '2026-01-02 12:00Z', 'expense', 104, '{"main_category":42}')"#,
    )
    .bind(uid)
    .bind(own)
    .bind(foreign)
    .execute(pool)
    .await?;
    let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
    let calendar = bill_analyser_db::query_postgres_calendar_events_payload(
        pool,
        UserId::new(uid as u64)?,
        day,
        day,
    )
    .await?;
    let labels: Vec<_> = calendar.events[0]
        .bills
        .iter()
        .map(|bill| (bill.main_category.as_str(), bill.sub_category.as_str()))
        .collect();
    assert_eq!(
        labels,
        [
            ("覆盖主类", "工作日/午餐"),
            ("餐饮", "覆盖子类"),
            ("", ""),
            ("42", "")
        ]
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn analyzer_trends_trim_rust_whitespace_around_types() -> Result<(), Box<dyn Error>> {
    let Some(database) =
        postgres_test_support::isolated_postgres_database("statistics_trim").await?
    else {
        return Ok(());
    };
    let pool = &database.pool;
    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email) VALUES ('trim', 'trim@example.test') RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    let user = UserId::new(user_id as u64).unwrap();
    let cash = insert_account(pool, user_id, "现金", 0, 0).await?;
    let category = insert_category(pool, user_id, "测试", "测试").await?;
    let day = Local::now()
        .date_naive()
        .with_day(1)
        .unwrap()
        .checked_sub_months(Months::new(1))
        .unwrap();
    for (kind, raw, cents) in [
        ("expense", "\texpense\n", 123),
        ("income", "\u{3000}INCOME\u{85}", 17),
    ] {
        insert_bill(
            pool,
            user_id,
            &format!("{day}T12:00:00Z"),
            kind,
            raw,
            cents,
            cash,
            None,
            category,
            kind,
            json!({}),
        )
        .await?;
    }
    let payload =
        query_postgres_statistics_analyzer_trends_payload(pool, user, "month", None).await?;
    let last = &payload["trends"][11];
    assert_eq!(last["expenseCents"], -123);
    assert_eq!(last["incomeCents"], 17);
    assert_eq!(last["netCents"], -106);
    database.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn windowed_statistics_keep_overlaps_allocations_and_wall_clock_days(
) -> Result<(), Box<dyn Error>> {
    let Some(database) =
        postgres_test_support::isolated_postgres_database("statistics_windows").await?
    else {
        return Ok(());
    };
    let pool = &database.pool;
    let user_id: i64 = sqlx::query_scalar("INSERT INTO users (username, email) VALUES ('windows', 'windows@example.test') RETURNING id")
        .fetch_one(pool).await?;
    let user = UserId::new(user_id as u64).unwrap();
    let cash = insert_account(pool, user_id, "现金", 0, 0).await?;
    let bank = insert_account(pool, user_id, "银行卡", 0, 0).await?;
    let food = insert_category(pool, user_id, "餐饮", "餐饮").await?;
    let breakfast = insert_category(pool, user_id, "早餐", "餐饮/早餐").await?;
    let salary = insert_category(pool, user_id, "工资", "工资").await?;
    sqlx::query("UPDATE categories SET parent_id=$1 WHERE id=$2")
        .bind(food)
        .bind(breakfast)
        .execute(pool)
        .await?;
    let day = Local::now()
        .date_naive()
        .with_day(1)
        .unwrap()
        .checked_sub_months(Months::new(1))
        .unwrap();
    let next = day.succ_opt().unwrap();
    for (date, time, kind, cents, account, category, merchant, payload) in [
        (
            day,
            "00:00:00",
            "expense",
            1205,
            cash,
            breakfast,
            "付款",
            json!({}),
        ),
        (
            day,
            "23:59:59.999",
            "income",
            1000,
            bank,
            salary,
            "收款",
            json!({}),
        ),
        (
            next,
            "00:00:00",
            "expense",
            37,
            cash,
            breakfast,
            "手续费",
            json!({}),
        ),
        (
            next,
            "01:00:00",
            "income",
            9,
            bank,
            salary,
            "其他收入",
            json!({"currency":"USD"}),
        ),
        (
            next,
            "02:00:00",
            "expense",
            13,
            cash,
            breakfast,
            "其他支出",
            json!({"currency":false, "main_category":"其他"}),
        ),
    ] {
        insert_bill(
            pool,
            user_id,
            &format!("{date}T{time}Z"),
            kind,
            kind,
            cents,
            account,
            None,
            category,
            merchant,
            payload,
        )
        .await?;
    }
    sqlx::query(r#"INSERT INTO import_decision_groups (user_id, group_type, group_key, decision_status, signal_payload)
        SELECT $1, 'ledger_transfer', 'partial', 'accepted',
          jsonb_build_object('schemaVersion', 4, 'members', jsonb_agg(jsonb_build_object(
            'billId', id, 'allocatedMinorUnits', 1000, 'fee', merchant='手续费')))
        FROM bills WHERE user_id=$1 AND merchant IN ('付款', '收款', '手续费')"#)
        .bind(user_id).execute(pool).await?;

    let expenses = StatisticsBillFilters {
        start_date: Some(day.to_string()),
        end_date: Some(next.to_string()),
        transaction_type: Some("支出".into()),
        ..Default::default()
    };
    let top =
        bill_analyser_db::query_postgres_top_merchants_payload(pool, user, &expenses, 2).await?;
    assert_eq!(
        serde_json::to_value(top)?,
        json!([
            {"name": "付款", "amount_cents": 205, "count": 1},
            {"name": "手续费", "amount_cents": 37, "count": 1}
        ])
    );
    let pie = bill_analyser_db::query_postgres_category_pie_payload(pool, user, &expenses).await?;
    assert_eq!(
        serde_json::to_value(pie)?,
        json!([
            {"name": "餐饮", "value_cents": 242},
            {"name": "其他", "value_cents": 13}
        ])
    );
    let filtered = StatisticsBillFilters {
        keyword: Some("手续".into()),
        ..expenses
    };
    let only_fee =
        bill_analyser_db::query_postgres_top_merchants_payload(pool, user, &filtered, 5).await?;
    assert_eq!(only_fee.len(), 1);
    assert_eq!(only_fee[0].name, "手续费");

    let zoned = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(pool.connect_options().as_ref().clone())
        .await?;
    zoned.execute("SET TIME ZONE 'America/New_York'").await?;
    let one_day = TransactionAmountWindow {
        start_time: 123,
        end_time: 456,
        start_date: day,
        end_date: day,
    };
    let windows = [
        TransactionAmountWindow {
            end_time: 789,
            end_date: next,
            ..one_day
        },
        one_day,
        TransactionAmountWindow {
            start_date: day.pred_opt().unwrap(),
            end_date: day.pred_opt().unwrap(),
            ..one_day
        },
        one_day,
    ];
    let no_exclusions = TransactionAmountExclusions::default();
    assert!(
        query_postgres_transaction_amount_windows(&zoned, user, &[], &no_exclusions)
            .await?
            .is_empty()
    );
    let result =
        query_postgres_transaction_amount_windows(&zoned, user, &windows, &no_exclusions).await?;
    assert_eq!(result.len(), 4);
    assert_eq!((result[0].start_time, result[0].end_time), (123, 789));
    assert_eq!(result[0].amounts[0].expense_amount_cents, 242);
    assert_eq!(result[0].amounts[0].income_amount_cents, 0);
    assert_eq!(result[0].unknown_currency_income_count, 1);
    assert_eq!(result[0].unknown_currency_expense_count, 1);
    assert_eq!(result[1].amounts[0].expense_amount_cents, 205);
    assert_eq!(result[1].unknown_currency_income_count, 0);
    assert!(result[2].amounts.is_empty());
    assert_eq!(result[2].unknown_currency_expense_count, 0);
    assert_eq!(result[1], result[3]);
    let exclusions = TransactionAmountExclusions {
        account_ids: vec![bank],
        category_ids: vec![food],
    };
    let excluded =
        query_postgres_transaction_amount_windows(&zoned, user, &windows, &exclusions).await?;
    assert!(excluded.iter().all(|r| r.amounts.is_empty()
        && r.unknown_currency_income_count == 0
        && r.unknown_currency_expense_count == 0));

    for (category, income, expense) in [
        (None, 9, -255),
        (Some("餐饮"), 0, -242),
        (Some("其他"), 0, -13),
    ] {
        let payload =
            query_postgres_statistics_analyzer_trends_payload(&zoned, user, "month", category)
                .await?;
        let buckets = payload["trends"].as_array().unwrap();
        assert_eq!(buckets.len(), 12);
        assert!(buckets[..11].iter().all(|b| b["netCents"] == 0));
        assert_eq!(
            buckets[11],
            json!({
                "period": day.format("%Y-%m").to_string(), "incomeCents": income,
                "expenseCents": expense, "netCents": income + expense,
            })
        );
    }
    zoned.close().await;

    // The raw balance ledger sees both original legs; adjusted statistics only see residuals.
    let asset = query_postgres_asset_trends_payload(pool, user, day, day).await?;
    assert_json_asset_amount(&asset["items"][0], cash, 0, -1205);
    assert_json_asset_amount(&asset["items"][0], bank, 0, 1000);
    let filters = StatisticsBillFilters {
        start_date: Some(day.to_string()),
        end_date: Some(day.to_string()),
        ..Default::default()
    };
    let adjusted = query_postgres_category_statistics_payload(pool, user, &filters).await?;
    assert_eq!(adjusted.len(), 1);
    assert_statistic_amount(
        &adjusted,
        breakfast,
        cash,
        -205,
        "partial transfer principal",
    );

    // The list always joins categories; COUNT only needs that join for category expressions.
    for (filter, expected) in [
        (BillFilters::default(), 5),
        (
            BillFilters {
                keyword: Some("其他".into()),
                ..Default::default()
            },
            2,
        ),
        (
            BillFilters {
                keyword: Some("早餐".into()),
                ..Default::default()
            },
            0,
        ),
        (
            BillFilters {
                main_category: Some("餐饮".into()),
                ..Default::default()
            },
            2,
        ),
        (
            BillFilters {
                sub_category: Some("早餐".into()),
                ..Default::default()
            },
            3,
        ),
        (
            BillFilters {
                categories: vec![BillCategoryFilter {
                    main: "餐饮".into(),
                    sub: Some("早餐".into()),
                }],
                ..Default::default()
            },
            2,
        ),
        (
            BillFilters {
                categories: vec![BillCategoryFilter {
                    main: " ".into(),
                    sub: Some("早餐".into()),
                }],
                ..Default::default()
            },
            5,
        ),
    ] {
        let page = query_postgres_bills(pool, user_id, 1, 10, &filter).await?;
        assert_eq!(page.total, expected, "{filter:?}");
        assert_eq!(page.total, page.bills.len() as i64);
    }
    database.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn statistics_postgres_queries_preserve_explicit_cents_and_transfer_boundaries(
) -> Result<(), Box<dyn Error>> {
    let postgres_url = env::var("BILL_ANALYSER_TEST_POSTGRES_URL").map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "BILL_ANALYSER_TEST_POSTGRES_URL is required for PostgreSQL statistics contracts",
        )
    })?;

    let unique = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let test_db = format!("statistics_contract_{unique}");
    let base_options = PgConnectOptions::from_str(&postgres_url)?;
    let admin_pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(base_options.clone().database("postgres"))
        .await?;
    admin_pool
        .execute(format!(r#"CREATE DATABASE "{}""#, test_db).as_str())
        .await?;

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect_with(base_options.database(&test_db))
        .await?;
    run_postgres_migrations(&pool).await?;

    let user_id = seed_statistics_fixture(&pool, unique).await?;
    let cash_id = account_id(&pool, user_id, &format!("现金-{unique}")).await?;
    let bank_id = account_id(&pool, user_id, &format!("工资卡-{unique}")).await?;
    let breakfast_id = category_id(&pool, user_id, "餐饮/早餐").await?;
    let salary_id = category_id(&pool, user_id, "工资/主业").await?;
    let transfer_id = category_id(&pool, user_id, "转账").await?;
    let scoped_user_id = UserId::new(user_id as u64).expect("seeded positive user id");

    let filters = StatisticsBillFilters {
        start_date: Some("2026-03-01".to_string()),
        end_date: Some("2026-03-31".to_string()),
        ..StatisticsBillFilters::default()
    };
    let category_items =
        query_postgres_category_statistics_payload(&pool, scoped_user_id, &filters).await?;
    assert_statistic_amount(
        &category_items,
        breakfast_id,
        cash_id,
        -1234,
        "expense cents are projected as a negative minor-unit statistic",
    );
    assert_statistic_amount(
        &category_items,
        salary_id,
        bank_id,
        5678,
        "income cents are projected as a positive minor-unit statistic",
    );
    assert_statistic_amount(
        &category_items,
        transfer_id,
        bank_id,
        2000,
        "category statistics keep transfers positive when no destination name is projected",
    );

    let trend_range = match parse_statistics_year_month_range(Some("202603"), Some("202603"))
        .expect("bounded March range")
    {
        StatisticsYearMonthRangeMode::Bounded(range) => range,
        StatisticsYearMonthRangeMode::All => panic!("expected bounded March range"),
    };
    let trend =
        query_postgres_category_trends_payload(&pool, scoped_user_id, &filters, &trend_range)
            .await?;
    assert_eq!(trend[0]["year"], 2026);
    assert_eq!(trend[0]["month"], 3);
    assert_json_statistic_amount(
        &trend[0]["items"],
        breakfast_id,
        cash_id,
        -1234,
        "trend expense amount",
    );

    let amounts = query_postgres_transaction_amount_period(
        &pool,
        scoped_user_id,
        1_772_496_000,
        1_775_087_999,
        "2026-03-01".to_string(),
        "2026-03-31".to_string(),
    )
    .await?;
    assert_eq!(amounts.amounts[0].currency, "CNY");
    assert_eq!(amounts.amounts[0].income_amount_cents, 5678);
    assert_eq!(amounts.amounts[0].expense_amount_cents, 1234);

    sqlx::query("UPDATE accounts SET currency = 'USD' WHERE user_id=$1 AND id=$2")
        .bind(user_id)
        .bind(cash_id)
        .execute(&pool)
        .await?;
    let mixed = query_postgres_transaction_amount_period(
        &pool,
        scoped_user_id,
        1_772_496_000,
        1_775_087_999,
        "2026-03-01".into(),
        "2026-03-31".into(),
    )
    .await?;
    assert_eq!(
        serde_json::to_value(&mixed.amounts)?,
        json!([
            {"currency":"CNY", "incomeAmountCents":5678, "expenseAmountCents":0},
            {"currency":"USD", "incomeAmountCents":0, "expenseAmountCents":1234}
        ]),
        "original currency buckets must not be summed together"
    );
    let parent = insert_category(&pool, user_id, "食品", "食品").await?;
    sqlx::query("UPDATE categories SET parent_id=$1 WHERE id=$2")
        .bind(parent)
        .bind(breakfast_id)
        .execute(&pool)
        .await?;
    let excluded = query_postgres_filtered_transaction_amount_period(
        &pool,
        scoped_user_id,
        1_772_496_000,
        1_775_087_999,
        "2026-03-01".into(),
        "2026-03-31".into(),
        &TransactionAmountExclusions {
            account_ids: vec![bank_id],
            category_ids: vec![parent],
        },
    )
    .await?;
    assert!(
        excluded.amounts.is_empty(),
        "account and parent category exclusions must remove both buckets"
    );
    assert_eq!(excluded.unknown_currency_expense_count, 0);
    sqlx::query("UPDATE bills SET standard_payload=standard_payload || '{\"currency\":\"JPY\"}' WHERE user_id=$1 AND category_id=$2 AND NOT is_deleted")
        .bind(user_id).bind(breakfast_id).execute(&pool).await?;
    let conflicting = query_postgres_transaction_amount_period(
        &pool,
        scoped_user_id,
        1_772_496_000,
        1_775_087_999,
        "2026-03-01".into(),
        "2026-03-31".into(),
    )
    .await?;
    assert_eq!(conflicting.amounts.len(), 1);
    assert_eq!(conflicting.amounts[0].currency, "CNY");
    assert_eq!(conflicting.unknown_currency_expense_count, 1);
    assert_eq!(conflicting.unknown_currency_income_count, 0);
    sqlx::query("UPDATE bills SET standard_payload=standard_payload - 'currency' WHERE user_id=$1 AND category_id=$2 AND NOT is_deleted")
        .bind(user_id).bind(breakfast_id).execute(&pool).await?;
    sqlx::query("UPDATE categories SET parent_id=NULL WHERE id=$1")
        .bind(breakfast_id)
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM categories WHERE id=$1")
        .bind(parent)
        .execute(&pool)
        .await?;
    sqlx::query("UPDATE accounts SET currency = 'CNY' WHERE user_id=$1 AND id=$2")
        .bind(user_id)
        .bind(cash_id)
        .execute(&pool)
        .await?;

    let analyzer =
        query_postgres_statistics_analyzer_report_payload(&pool, scoped_user_id, "year").await?;
    assert_eq!(analyzer["summary"]["total_income_cents"], 5678);
    assert_eq!(analyzer["summary"]["total_expense_cents"], -1234);
    assert_eq!(analyzer["summary"]["net_income_cents"], 4444);
    assert_eq!(analyzer["by_type"]["expense"]["total_cents"], -1234);
    assert_eq!(analyzer["by_type"]["transfer"]["total_cents"], -2300);
    let march_analyzer_trend = analyzer["trend"]
        .as_array()
        .expect("analyzer trend array")
        .iter()
        .find(|bucket| {
            bucket["date"]
                .as_str()
                .is_some_and(|date| date.starts_with("2026-03"))
        })
        .expect("March analyzer trend");
    assert_eq!(march_analyzer_trend["expense_cents"], -1234);
    assert_eq!(march_analyzer_trend["net_cents"], 4444);

    let asset = query_postgres_asset_trends_payload(
        &pool,
        scoped_user_id,
        NaiveDate::from_ymd_opt(2026, 3, 1).expect("start date"),
        NaiveDate::from_ymd_opt(2026, 3, 1).expect("end date"),
    )
    .await?;
    let first_day = &asset["items"][0];
    assert_json_asset_amount(first_day, cash_id, 10375, 11741);
    assert_json_asset_amount(first_day, bank_id, 49400, 52678);
    let explicit_id = account_id(&pool, user_id, &format!("零钱包-{unique}")).await?;
    assert_json_asset_amount(first_day, explicit_id, 1234, 1234);
    let cash_id_text = cash_id.to_string();
    assert!(asset["legend"]
        .as_array()
        .expect("asset legend")
        .iter()
        .any(|entry| entry["id"].as_str() == Some(cash_id_text.as_str())));

    // Missing and non-integer values fall back to the source amount (2000).
    // JSON null must not fall through to camelCase, and zero must remain explicit.
    let day = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
    for (payload, destination) in [
        (json!({"destinationAmountCents": " 2177 "}), 2177),
        (
            json!({"destination_amount_cents": null, "destinationAmountCents": 99}),
            2000,
        ),
        (
            json!({"destination_amount_cents": 0, "destinationAmountCents": 99}),
            0,
        ),
        (
            json!({"destination_amount_cents": 2.75, "destinationAmountCents": 99}),
            2000,
        ),
        (json!({}), 2000),
    ] {
        sqlx::query("UPDATE bills SET standard_payload=$1 WHERE user_id=$2 AND merchant='现金'")
            .bind(payload)
            .bind(user_id)
            .execute(&pool)
            .await?;
        let asset = query_postgres_asset_trends_payload(&pool, scoped_user_id, day, day).await?;
        assert_json_asset_amount(&asset["items"][0], cash_id, 10375, 9591 + destination);
    }

    insert_bill(
        &pool,
        user_id,
        "2026-03-01T13:00:00Z",
        "expense",
        "expense",
        i64::MIN,
        cash_id,
        None,
        breakfast_id,
        "非法最小金额",
        json!({"main_category": "餐饮", "sub_category": "早餐"}),
    )
    .await?;
    let minimum_amount_error = query_postgres_asset_trends_payload(
        &pool,
        scoped_user_id,
        NaiveDate::from_ymd_opt(2026, 3, 1).expect("start date"),
        NaiveDate::from_ymd_opt(2026, 3, 1).expect("end date"),
    )
    .await
    .expect_err("i64::MIN statistics amount must fail closed");
    assert!(minimum_amount_error
        .to_string()
        .contains("invalid statistics amount_cents"));

    pool.close().await;
    admin_pool
        .execute(format!(r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#, test_db).as_str())
        .await?;

    Ok(())
}

async fn seed_statistics_fixture(
    pool: &bill_analyser_db::PostgresPool,
    unique: i64,
) -> Result<i64, Box<dyn Error>> {
    let user_id: i64 =
        sqlx::query("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(format!("statistics-{unique}"))
            .bind(format!("statistics-{unique}@example.test"))
            .fetch_one(pool)
            .await?
            .try_get("id")?;

    let cash_id = insert_account(pool, user_id, &format!("现金-{unique}"), 123_456, 10_025).await?;
    let bank_id =
        insert_account(pool, user_id, &format!("工资卡-{unique}"), 45_678, 50_000).await?;
    insert_explicit_initial_balance_account(pool, user_id, &format!("零钱包-{unique}")).await?;
    let breakfast_id = insert_category(pool, user_id, "早餐", "餐饮/早餐").await?;
    let salary_id = insert_category(pool, user_id, "主业", "工资/主业").await?;
    let transfer_id = insert_category(pool, user_id, "转账", "转账").await?;
    let investment_id = insert_category(pool, user_id, "投资", "投资").await?;

    insert_bill(
        pool,
        user_id,
        "2026-03-01T08:00:00Z",
        "expense",
        "expense",
        1234,
        cash_id,
        None,
        breakfast_id,
        "早餐店",
        json!({"main_category": "餐饮", "sub_category": "早餐"}),
    )
    .await?;
    insert_bill(
        pool,
        user_id,
        "2026-03-01T09:00:00Z",
        "income",
        "income",
        5678,
        bank_id,
        None,
        salary_id,
        "公司",
        json!({"main_category": "工资", "sub_category": "主业"}),
    )
    .await?;
    insert_bill(
        pool,
        user_id,
        "2026-03-01T10:00:00Z",
        "expense",
        "transfer",
        2000,
        bank_id,
        Some(cash_id),
        transfer_id,
        "现金",
        json!({
            "main_category": "转账",
            "destination_amount_cents": 2150
        }),
    )
    .await?;
    insert_bill(
        pool,
        user_id,
        "2026-02-28T10:00:00Z",
        "expense",
        "investment",
        300,
        bank_id,
        Some(cash_id),
        investment_id,
        "区间前投资",
        json!({
            "main_category": "投资",
            "destination_amount_cents": 350
        }),
    )
    .await?;
    insert_bill(
        pool,
        user_id,
        "2026-03-01T11:00:00Z",
        "expense",
        "investment",
        400,
        bank_id,
        Some(cash_id),
        investment_id,
        "区间内投资",
        json!({
            "main_category": "投资",
            "destination_amount_cents": 450
        }),
    )
    .await?;
    insert_bill(
        pool,
        user_id,
        "2026-02-28T11:00:00Z",
        "expense",
        "transfer",
        300,
        bank_id,
        Some(cash_id),
        transfer_id,
        "显式零目的金额",
        json!({
            "main_category": "转账",
            "destination_amount_cents": 0
        }),
    )
    .await?;

    Ok(user_id)
}

async fn insert_explicit_initial_balance_account(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    name: &str,
) -> Result<i64, Box<dyn Error>> {
    let id = sqlx::query(
        r#"
        INSERT INTO accounts (user_id, name, account_type, currency, balance_cents, metadata)
        VALUES ($1, $2, 'cash', 'CNY', 9999, $3)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(name)
    .bind(json!({"initial_balance_cents": 1234, "icon": "wallet"}))
    .fetch_one(pool)
    .await?
    .try_get("id")?;
    Ok(id)
}

async fn insert_account(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    name: &str,
    balance_cents: i64,
    initial_balance_cents: i64,
) -> Result<i64, Box<dyn Error>> {
    let id = sqlx::query(
        r#"
        INSERT INTO accounts (user_id, name, account_type, currency, balance_cents, metadata)
        VALUES ($1, $2, 'cash', 'CNY', $3, $4)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(name)
    .bind(balance_cents)
    .bind(json!({"initial_balance_cents": initial_balance_cents, "icon": "wallet"}))
    .fetch_one(pool)
    .await?
    .try_get("id")?;
    Ok(id)
}

async fn insert_category(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    name: &str,
    path: &str,
) -> Result<i64, Box<dyn Error>> {
    let id = sqlx::query(
        r#"
        INSERT INTO categories (user_id, name, category_type, path)
        VALUES ($1, $2, 'expense', $3)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(name)
    .bind(path)
    .fetch_one(pool)
    .await?
    .try_get("id")?;
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
async fn insert_bill(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    occurred_at: &str,
    direction: &str,
    transaction_type: &str,
    amount_cents: i64,
    source_account_id: i64,
    target_account_id: Option<i64>,
    category_id: i64,
    merchant: &str,
    standard_payload: Value,
) -> Result<(), Box<dyn Error>> {
    sqlx::query(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, target_account_id, transfer_target_account_id,
            category_id, merchant, payment_method, description, source_hash, standard_payload
        )
        VALUES ($1, $2::timestamptz, $3, $4, $5, $6, $6, $7, $7, $8, $9, $10, $11, $12, $13)
        "#,
    )
    .bind(user_id)
    .bind(occurred_at)
    .bind(direction)
    .bind(transaction_type)
    .bind(amount_cents)
    .bind(source_account_id)
    .bind(target_account_id)
    .bind(category_id)
    .bind(merchant)
    .bind("现金")
    .bind(format!("statistics contract {merchant}"))
    .bind(format!("statistics-{user_id}-{merchant}-{amount_cents}"))
    .bind(standard_payload)
    .execute(pool)
    .await?;
    Ok(())
}

async fn account_id(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    name: &str,
) -> Result<i64, Box<dyn Error>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM accounts WHERE user_id = $1 AND name = $2")
            .bind(user_id)
            .bind(name)
            .fetch_one(pool)
            .await?,
    )
}

async fn category_id(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    path: &str,
) -> Result<i64, Box<dyn Error>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM categories WHERE user_id = $1 AND path = $2")
            .bind(user_id)
            .bind(path)
            .fetch_one(pool)
            .await?,
    )
}

fn assert_statistic_amount(
    items: &[bill_analyser_core::statistics::CategoryStatisticItem],
    category_id: i64,
    account_id: i64,
    expected: i64,
    context: &str,
) {
    let item = items
        .iter()
        .find(|item| {
            item.category_id == category_id.to_string() && item.account_id == account_id.to_string()
        })
        .unwrap_or_else(|| panic!("missing statistic item: {context}"));
    assert_eq!(item.amount_cents, expected, "{context}");
}

fn assert_json_statistic_amount(
    items: &Value,
    category_id: i64,
    account_id: i64,
    expected: i64,
    context: &str,
) {
    let expected_category_id = category_id.to_string();
    let expected_account_id = account_id.to_string();
    let item = items
        .as_array()
        .expect("statistic items")
        .iter()
        .find(|item| {
            item["categoryId"].as_str() == Some(expected_category_id.as_str())
                && item["accountId"].as_str() == Some(expected_account_id.as_str())
        })
        .unwrap_or_else(|| panic!("missing statistic item: {context}"));
    assert_eq!(item["amountCents"], expected, "{context}");
}

fn assert_json_asset_amount(day: &Value, account_id: i64, opening: i64, closing: i64) {
    let expected_account_id = account_id.to_string();
    let item = day["items"]
        .as_array()
        .expect("asset trend items")
        .iter()
        .find(|item| item["accountId"].as_str() == Some(expected_account_id.as_str()))
        .unwrap_or_else(|| panic!("missing asset trend item for account {account_id}"));
    assert_eq!(item["accountOpeningBalanceCents"], opening);
    assert_eq!(item["accountClosingBalanceCents"], closing);
}
