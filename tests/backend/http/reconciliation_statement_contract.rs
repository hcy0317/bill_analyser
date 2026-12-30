use std::{error::Error, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use bill_analyser_db::PostgresPool;
use bill_analyser_http::{bill_runtime_router, HttpAppState, HttpShellConfig};
use chrono::{DateTime, Duration as ChronoDuration, Local, NaiveDate, TimeZone};
use serde_json::{json, Value};
use sqlx::Row;
use tower::ServiceExt;

#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

const TRUST_SECRET: &str = "reconciliation-statement-contract-secret";

#[tokio::test]
async fn bounded_reconciliation_replays_start_day_only_in_current_window(
) -> Result<(), Box<dyn Error>> {
    let test_db = postgres_test_support::isolated_postgres_database("reconciliation_window_http")
        .await?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for reconciliation REST contract tests",
            )
        })?;
    let user_id = insert_user(&test_db.pool, "reconciliation-window-user").await?;
    let account_id = insert_account(&test_db.pool, user_id, "对账账户", 1_000).await?;
    let other_user_id = insert_user(&test_db.pool, "reconciliation-window-other").await?;
    let other_account_id =
        insert_account(&test_db.pool, other_user_id, "其他用户账户", 50_000).await?;
    let start_time = local_start_time()?;
    let start_date = local_date(start_time)?;
    let previous_date = previous_date(&start_date)?;

    insert_bill(
        &test_db.pool,
        user_id,
        account_id,
        "expense",
        100,
        &previous_date,
        "previous-expense",
    )
    .await?;
    let start_bill_id = insert_bill(
        &test_db.pool,
        user_id,
        account_id,
        "income",
        200,
        &start_date,
        "start-income",
    )
    .await?;
    insert_bill(
        &test_db.pool,
        other_user_id,
        other_account_id,
        "income",
        99_999,
        &start_date,
        "other-user-income",
    )
    .await?;

    let payload = get_reconciliation_statement(
        &test_db.db_name,
        user_id,
        account_id,
        start_time,
        start_time,
    )
    .await?;

    assert_eq!(payload["success"], true);
    let result = &payload["result"];
    assert_eq!(result["openingBalanceCents"], 900);
    assert_eq!(result["closingBalanceCents"], 1_100);
    assert_eq!(result["totalInflowsCents"], 200);
    assert_eq!(result["totalOutflowsCents"], 0);
    assert_eq!(result["itemCount"], 1);
    let transactions = result["transactions"].as_array().unwrap();
    assert_eq!(transactions.len(), 1);
    assert_eq!(transactions[0]["id"], start_bill_id.to_string());
    assert_eq!(transactions[0]["amountCents"], 200);
    assert_eq!(transactions[0]["accountOpeningBalanceCents"], 900);
    assert_eq!(transactions[0]["accountClosingBalanceCents"], 1_100);

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn bounded_reconciliation_without_prior_bills_preserves_account_initial_balance(
) -> Result<(), Box<dyn Error>> {
    let test_db = postgres_test_support::isolated_postgres_database("reconciliation_initial_http")
        .await?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for reconciliation REST contract tests",
            )
        })?;
    let user_id = insert_user(&test_db.pool, "reconciliation-initial-user").await?;
    let account_id = insert_account(&test_db.pool, user_id, "初始余额账户", 700).await?;
    let start_time = local_start_time()?;
    let start_date = local_date(start_time)?;
    insert_bill(
        &test_db.pool,
        user_id,
        account_id,
        "expense",
        50,
        &start_date,
        "start-expense",
    )
    .await?;

    let payload = get_reconciliation_statement(
        &test_db.db_name,
        user_id,
        account_id,
        start_time,
        start_time,
    )
    .await?;

    assert_eq!(payload["success"], true);
    let result = &payload["result"];
    assert_eq!(result["openingBalanceCents"], 700);
    assert_eq!(result["closingBalanceCents"], 650);
    assert_eq!(result["totalInflowsCents"], 0);
    assert_eq!(result["totalOutflowsCents"], 50);
    assert_eq!(result["itemCount"], 1);

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn bounded_reconciliation_keeps_opening_and_current_in_one_snapshot(
) -> Result<(), Box<dyn Error>> {
    let test_db = postgres_test_support::isolated_postgres_database("reconciliation_r72_http")
        .await?
        .ok_or(
            "BILL_ANALYSER_TEST_POSTGRES_URL is required for the reconciliation snapshot contract",
        )?;

    // Drop the whole disposable database even when setup, the gate, or the request fails.
    let scenario = tokio::time::timeout(
        Duration::from_secs(45),
        reconciliation_snapshot_responses(&test_db.pool, &test_db.db_name),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(20), test_db.cleanup()).await??;
    let (in_flight, fresh, current_bill_id) = scenario??;

    for (label, payload, opening, closing, income) in [
        ("in-flight GET", in_flight, 900, 1_100, 200),
        ("fresh GET", fresh, 600, 1_300, 700),
    ] {
        assert_eq!(payload["success"], true, "{label}: {payload}");
        let result = &payload["result"];
        // Compare the two balances together so a mixed-snapshot failure shows both values.
        assert_eq!(
            (
                &result["openingBalanceCents"],
                &result["closingBalanceCents"]
            ),
            (&json!(opening), &json!(closing)),
            "{label}: {result}"
        );
        assert_eq!(result["totalInflowsCents"], income, "{label}");
        let transactions = result["transactions"].as_array().unwrap();
        assert_eq!(transactions.len(), 1, "{label}");
        assert_eq!(
            transactions[0]["id"],
            current_bill_id.to_string(),
            "{label}"
        );
        assert_eq!(transactions[0]["amountCents"], income, "{label}");
    }
    Ok(())
}

const SNAPSHOT_GATE_KEY: i64 = 72_000_001;

async fn reconciliation_snapshot_responses(
    pool: &PostgresPool,
    database: &str,
) -> Result<(Value, Value, i64), Box<dyn Error>> {
    let state = state_for_database(database)?;
    let runtime = state.open_postgres_repository_runtime("bills")?;
    let mut ddl = pool.begin().await?;
    require_snapshot_database(&mut *ddl, database).await?;
    require_snapshot_database(runtime.pool(), database).await?;

    let user_id = insert_user(pool, "reconciliation-r72-synthetic-user").await?;
    let account_id = insert_account(pool, user_id, "Synthetic snapshot account", 1_000).await?;
    let start_time = local_start_time()?;
    let start_date = local_date(start_time)?;
    let opening_bill_id = insert_bill(
        pool,
        user_id,
        account_id,
        "expense",
        100,
        &previous_date(&start_date)?,
        "r72-opening-expense",
    )
    .await?;
    let current_bill_id = insert_bill(
        pool,
        user_id,
        account_id,
        "income",
        200,
        &start_date,
        "r72-current-income",
    )
    .await?;

    // Hold inside the current SELECT's executor, after it has its MVCC snapshot. The
    // unchanged description is a projection (not a filter or sort key for this GET).
    sqlx::raw_sql(&format!(
        r#"
        SET LOCAL lock_timeout = '5s';
        SET LOCAL statement_timeout = '5s';
        ALTER TABLE public.bills RENAME TO r72_synthetic_bills;
        CREATE FUNCTION public.r72_reconciliation_gate(original text) RETURNS text
        LANGUAGE plpgsql VOLATILE SET lock_timeout TO '25s' AS $$
        BEGIN
            PERFORM pg_catalog.pg_advisory_xact_lock({SNAPSHOT_GATE_KEY}::bigint);
            RETURN original;
        END;
        $$;
        CREATE VIEW public.bills AS
        SELECT id, user_id, occurred_at, transaction_type, amount_cents, merchant,
            CASE WHEN id = {current_bill_id} THEN public.r72_reconciliation_gate(description)
                 ELSE description END AS description,
            payment_method, standard_payload, source_hash, created_at, updated_at,
            account_id, source_account_id, target_account_id, transfer_target_account_id,
            category_id, is_deleted
        FROM public.r72_synthetic_bills;
        "#
    ))
    .execute(&mut *ddl)
    .await?;
    ddl.commit().await?;

    let mut gate = pool.begin().await?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *gate)
        .await?;
    let holder_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *gate)
        .await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(SNAPSHOT_GATE_KEY)
        .execute(&mut *gate)
        .await?;

    let reader = request_reconciliation_statement(
        state.clone(),
        user_id,
        account_id,
        start_time,
        start_time,
    );
    let writer = async move {
        let write =
            commit_snapshot_changes(pool, holder_pid, user_id, opening_bill_id, current_bill_id)
                .await;
        // Release even if the observer or writer failed; the transaction also rolls back on drop.
        let release = gate.rollback().await;
        write?;
        release?;
        Ok::<_, Box<dyn Error>>(())
    };
    let (in_flight, write) = tokio::join!(reader, writer);
    write?;
    let in_flight = in_flight?;
    let fresh =
        request_reconciliation_statement(state, user_id, account_id, start_time, start_time)
            .await?;
    Ok((in_flight, fresh, current_bill_id))
}

async fn require_snapshot_database<'e>(
    connection: impl sqlx::PgExecutor<'e>,
    database: &str,
) -> Result<(), Box<dyn Error>> {
    let connected: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(connection)
        .await?;
    if connected != database {
        return Err(format!("expected disposable database {database}, got {connected}").into());
    }
    Ok(())
}

async fn commit_snapshot_changes(
    pool: &PostgresPool,
    holder_pid: i32,
    user_id: i64,
    opening_bill_id: i64,
    current_bill_id: i64,
) -> Result<(), Box<dyn Error>> {
    let reader_pid = tokio::time::timeout(Duration::from_secs(10), async {
        let mut probes = tokio::time::interval(Duration::from_millis(10));
        probes.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            probes.tick().await;
            // Each probe is a new statement, not a long-lived statistics snapshot. The
            // dedicated holder owns just this advisory lock in the isolated database.
            let waiting: Option<i32> = sqlx::query_scalar(
                r#"
                SELECT a.pid FROM pg_catalog.pg_stat_activity a
                WHERE a.datname = current_database() AND a.state = 'active'
                    AND a.wait_event_type = 'Lock' AND a.wait_event = 'advisory'
                    AND $1 = ANY(pg_catalog.pg_blocking_pids(a.pid))
                    AND a.query LIKE '%FROM bills b%'
                    AND a.query LIKE '%b.occurred_at >= %'
                "#,
            )
            .bind(holder_pid)
            .fetch_optional(pool)
            .await?;
            if let Some(pid) = waiting {
                return Ok::<_, sqlx::Error>(pid);
            }
        }
    })
    .await
    .map_err(|_| "current reconciliation SELECT never waited on the snapshot gate")??;
    eprintln!("Observed current reconciliation SELECT (PID {reader_pid}) blocked by gate holder (PID {holder_pid})");

    // This transaction uses another connection while the holder is checked out. Update
    // the base table directly: its row writes are compatible with the reader's table lock.
    let mut tx = pool.begin().await?;
    sqlx::raw_sql("SET LOCAL lock_timeout = '5s'; SET LOCAL statement_timeout = '5s';")
        .execute(&mut *tx)
        .await?;
    let updated = sqlx::query(
        r#"
        UPDATE public.r72_synthetic_bills AS b SET amount_cents = changes.amount_cents
        FROM (VALUES ($2::bigint, 400::bigint), ($3::bigint, 700::bigint)) AS changes(id, amount_cents)
        WHERE b.user_id = $1 AND b.id = changes.id
        "#,
    )
    .bind(user_id)
    .bind(opening_bill_id)
    .bind(current_bill_id)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() != 2 {
        return Err("snapshot writer did not update both synthetic bills".into());
    }
    tx.commit().await?;
    Ok(())
}

#[tokio::test]
async fn reconciliation_preserves_destination_amount_presence_and_replays_all_ledger_legs(
) -> Result<(), Box<dyn Error>> {
    let test_db = postgres_test_support::isolated_postgres_database("reconciliation_ledger_http")
        .await?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for reconciliation REST contract tests",
            )
        })?;
    let user_id = insert_user(&test_db.pool, "reconciliation-ledger-user").await?;
    let account_id = insert_account(&test_db.pool, user_id, "目标账户", 1_000).await?;
    let source_account_id = insert_account(&test_db.pool, user_id, "来源账户", 5_000).await?;
    let start_time = local_start_time()?;
    let start_date = local_date(start_time)?;

    let missing_destination_amount_id = insert_balance_effect_bill(
        &test_db.pool,
        user_id,
        source_account_id,
        account_id,
        "transfer",
        300,
        None,
        &start_date,
        "missing-destination-amount",
    )
    .await?;
    let explicit_zero_destination_amount_id = insert_balance_effect_bill(
        &test_db.pool,
        user_id,
        source_account_id,
        account_id,
        "transfer",
        400,
        Some(0),
        &start_date,
        "zero-destination-amount",
    )
    .await?;
    let investment_id = insert_balance_effect_bill(
        &test_db.pool,
        user_id,
        source_account_id,
        account_id,
        "investment",
        500,
        Some(250),
        &start_date,
        "investment-destination-amount",
    )
    .await?;
    let same_account_id = insert_balance_effect_bill(
        &test_db.pool,
        user_id,
        account_id,
        account_id,
        "transfer",
        700,
        Some(650),
        &start_date,
        "same-account-dual-legs",
    )
    .await?;

    // Insertion order differs from display order and the name tie-breaker.
    let alpha_tag_id = insert_tag(&test_db.pool, user_id, "alpha", 20).await?;
    let zulu_tag_id = insert_tag(&test_db.pool, user_id, "zulu", 10).await?;
    let mike_tag_id = insert_tag(&test_db.pool, user_id, "mike", 10).await?;
    sqlx::query(
        "INSERT INTO bill_tags (user_id, bill_id, tag_id) VALUES ($1, $2, $3), ($1, $2, $4), ($1, $2, $5)",
    )
    .bind(user_id)
    .bind(investment_id)
    .bind(alpha_tag_id)
    .bind(zulu_tag_id)
    .bind(mike_tag_id)
    .execute(&test_db.pool)
    .await?;

    let other_user_id = insert_user(&test_db.pool, "reconciliation-ledger-other").await?;
    let other_source_id = insert_account(&test_db.pool, other_user_id, "其他来源", 10_000).await?;
    let other_destination_id =
        insert_account(&test_db.pool, other_user_id, "其他目标", 20_000).await?;
    insert_balance_effect_bill(
        &test_db.pool,
        other_user_id,
        other_source_id,
        other_destination_id,
        "investment",
        99_999,
        Some(88_888),
        &start_date,
        "other-user-investment",
    )
    .await?;

    let payload = get_reconciliation_statement(
        &test_db.db_name,
        user_id,
        account_id,
        start_time,
        start_time,
    )
    .await?;

    assert_eq!(payload["success"], true);
    let result = &payload["result"];
    assert_eq!(result["openingBalanceCents"], 1_000);
    assert_eq!(result["closingBalanceCents"], 1_500);
    assert_eq!(result["totalInflowsCents"], 1_200);
    assert_eq!(result["totalOutflowsCents"], 700);
    assert_eq!(result["netFlowCents"], 500);
    assert_eq!(result["itemCount"], 4);
    let transactions = result["transactions"].as_array().unwrap();
    let has_bill_id = |transaction: &Value, bill_id: i64| {
        transaction["id"]
            .as_str()
            .and_then(|value| value.parse::<i64>().ok())
            == Some(bill_id)
    };
    for expected_id in [
        missing_destination_amount_id,
        explicit_zero_destination_amount_id,
        investment_id,
        same_account_id,
    ] {
        assert!(
            transactions
                .iter()
                .any(|transaction| has_bill_id(transaction, expected_id)),
            "missing reconciliation transaction {expected_id}"
        );
    }
    let balance_delta = |bill_id: i64| {
        let transaction = transactions
            .iter()
            .find(|transaction| has_bill_id(transaction, bill_id))
            .expect("reconciliation transaction should exist");
        transaction["accountClosingBalanceCents"]
            .as_i64()
            .expect("closing balance should be cents")
            - transaction["accountOpeningBalanceCents"]
                .as_i64()
                .expect("opening balance should be cents")
    };
    assert_eq!(balance_delta(missing_destination_amount_id), 300);
    assert_eq!(balance_delta(explicit_zero_destination_amount_id), 0);
    assert_eq!(balance_delta(investment_id), 250);
    assert_eq!(balance_delta(same_account_id), -50);

    let investment = transactions
        .iter()
        .find(|transaction| has_bill_id(transaction, investment_id))
        .unwrap();
    assert_eq!(investment["destinationAmountCents"], 250);
    assert_eq!(
        investment["tagIds"],
        json!([
            mike_tag_id.to_string(),
            zulu_tag_id.to_string(),
            alpha_tag_id.to_string(),
        ])
    );
    assert_eq!(
        investment["tags"],
        json!([
            {"id": mike_tag_id.to_string(), "name": "mike"},
            {"id": zulu_tag_id.to_string(), "name": "zulu"},
            {"id": alpha_tag_id.to_string(), "name": "alpha"},
        ])
    );

    let untagged_transfer = transactions
        .iter()
        .find(|transaction| has_bill_id(transaction, explicit_zero_destination_amount_id))
        .unwrap();
    assert_eq!(untagged_transfer["tagIds"], json!([]));
    assert_eq!(untagged_transfer["tags"], json!([]));

    test_db.cleanup().await?;
    Ok(())
}

async fn get_reconciliation_statement(
    database: &str,
    user_id: i64,
    account_id: i64,
    start_time: i64,
    end_time: i64,
) -> Result<Value, Box<dyn Error>> {
    request_reconciliation_statement(
        state_for_database(database)?,
        user_id,
        account_id,
        start_time,
        end_time,
    )
    .await
}

async fn request_reconciliation_statement(
    state: HttpAppState,
    user_id: i64,
    account_id: i64,
    start_time: i64,
    end_time: i64,
) -> Result<Value, Box<dyn Error>> {
    let app = bill_runtime_router().with_state(state);
    let request = Request::builder()
        .uri(format!(
            "/api/bills/reconciliation_statements?account_id={account_id}&start_time={start_time}&end_time={end_time}"
        ))
        .header("x-user-id", user_id.to_string())
        .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
        .body(Body::empty())?;
    let response = app.oneshot(request).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    if status != StatusCode::OK {
        return Err(format!(
            "reconciliation GET returned {status}: {}",
            String::from_utf8_lossy(&body)
        )
        .into());
    }
    Ok(serde_json::from_slice(&body)?)
}

fn state_for_database(database: &str) -> Result<HttpAppState, Box<dyn Error>> {
    let base_url = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?;
    let mut url = url::Url::parse(&base_url)?;
    url.set_path(&format!("/{database}"));
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_trusted_user_header_secret(TRUST_SECRET);
    Ok(HttpAppState::new(config)?)
}

fn local_date(timestamp: i64) -> Result<String, Box<dyn Error>> {
    let date = DateTime::from_timestamp(timestamp, 0)
        .ok_or("invalid test timestamp")?
        .with_timezone(&Local)
        .date_naive();
    Ok(date.format("%Y-%m-%d").to_string())
}

fn local_start_time() -> Result<i64, Box<dyn Error>> {
    Local
        .with_ymd_and_hms(2026, 4, 2, 12, 0, 0)
        .single()
        .map(|value| value.timestamp())
        .ok_or_else(|| "invalid local reconciliation test datetime".into())
}

fn previous_date(date: &str) -> Result<String, Box<dyn Error>> {
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d")? - ChronoDuration::days(1);
    Ok(date.format("%Y-%m-%d").to_string())
}

async fn insert_user(pool: &PostgresPool, name: &str) -> Result<i64, Box<dyn Error>> {
    Ok(
        sqlx::query("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(name)
            .bind(format!("{name}@example.test"))
            .fetch_one(pool)
            .await?
            .try_get("id")?,
    )
}

async fn insert_account(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
    initial_balance_cents: i64,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        "INSERT INTO accounts (user_id, name, account_type, currency, balance_cents, metadata) VALUES ($1, $2, 'cash', 'CNY', $3, jsonb_build_object('initial_balance_cents', $3::bigint)) RETURNING id",
    )
    .bind(user_id)
    .bind(name)
    .bind(initial_balance_cents)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

async fn insert_tag(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
    display_order: i32,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query_scalar(
        r#"
        INSERT INTO tags (user_id, name, color, display_order, metadata)
        VALUES ($1, $2, '#663300', $3, '{"icon": "fixture"}'::jsonb)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(name)
    .bind(display_order)
    .fetch_one(pool)
    .await?)
}

async fn insert_bill(
    pool: &PostgresPool,
    user_id: i64,
    account_id: i64,
    transaction_type: &str,
    amount_cents: i64,
    occurred_on: &str,
    description: &str,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, description, source_hash, standard_payload
        )
        VALUES ($1, ($6 || ' 12:00:00+00')::timestamptz, $3, $3, $4,
                $2, $2, $7, $5, '{}'::jsonb)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(account_id)
    .bind(transaction_type)
    .bind(amount_cents)
    .bind(format!("reconciliation-{user_id}-{description}"))
    .bind(occurred_on)
    .bind(description)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

#[allow(clippy::too_many_arguments)]
async fn insert_balance_effect_bill(
    pool: &PostgresPool,
    user_id: i64,
    source_account_id: i64,
    destination_account_id: i64,
    transaction_type: &str,
    amount_cents: i64,
    destination_amount_cents: Option<i64>,
    occurred_on: &str,
    description: &str,
) -> Result<i64, Box<dyn Error>> {
    let standard_payload = destination_amount_cents.map_or_else(
        || serde_json::json!({}),
        |amount| serde_json::json!({"destination_amount_cents": amount}),
    );
    Ok(sqlx::query(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, target_account_id,
            transfer_target_account_id, description, source_hash, standard_payload
        )
        VALUES ($1, ($7 || ' 12:00:00+00')::timestamptz, 'expense', $4, $5,
                $2, $2, $3, $3, $8, $6, $9)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(source_account_id)
    .bind(destination_account_id)
    .bind(transaction_type)
    .bind(amount_cents)
    .bind(format!("reconciliation-{user_id}-{description}"))
    .bind(occurred_on)
    .bind(description)
    .bind(standard_payload)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}
