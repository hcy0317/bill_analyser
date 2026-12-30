use bill_analyser_db::schedule_occurrences::{
    discover_occurrences, list_occurrences, update_occurrence, OccurrenceChange,
};
use chrono::{TimeZone, Utc};
use serde_json::json;
use std::error::Error;
mod postgres_test_support;

#[tokio::test]
async fn concurrent_discovery_rolls_back_audit_failure_and_retains_deleted_plan_history(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("schedule_races")
        .await?
        .ok_or("database required")?;
    let user: i64 = sqlx::query_scalar("INSERT INTO users(username) VALUES('races') RETURNING id")
        .fetch_one(&db.pool)
        .await?;
    let plan:i64=sqlx::query_scalar("INSERT INTO transaction_templates(user_id,template_type,name,scheduled_frequency,scheduled_start_date,source_amount_minor_units,occurrence_not_before,hidden) VALUES($1,2,'daily','daily','2024-01-01',123,'2024-01-01Z',true) RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let now = Utc.with_ymd_and_hms(2024, 1, 2, 0, 0, 0).unwrap();
    sqlx::query(
        "ALTER TABLE schedule_occurrence_events ADD CONSTRAINT reject_test_events CHECK(false)",
    )
    .execute(&db.pool)
    .await?;
    assert!(discover_occurrences(&db.pool, user, now).await.is_err());
    assert!(list_occurrences(&db.pool, user, None, 50, 0)
        .await?
        .is_empty());
    let cursor: Option<chrono::NaiveDate> = sqlx::query_scalar(
        "SELECT occurrence_scanned_through FROM transaction_templates WHERE id=$1",
    )
    .bind(plan)
    .fetch_one(&db.pool)
    .await?;
    assert!(cursor.is_none());
    sqlx::query("ALTER TABLE schedule_occurrence_events DROP CONSTRAINT reject_test_events")
        .execute(&db.pool)
        .await?;
    let (one, two) = tokio::join!(
        discover_occurrences(&db.pool, user, now),
        discover_occurrences(&db.pool, user, now)
    );
    assert_eq!(one?.created + two?.created, 2);
    // Re-scanning remains idempotent even after restart or cursor replay.
    sqlx::query("UPDATE transaction_templates SET occurrence_scanned_through=NULL WHERE id=$1")
        .bind(plan)
        .execute(&db.pool)
        .await?;
    assert_eq!(discover_occurrences(&db.pool, user, now).await?.created, 0);
    let rows = list_occurrences(&db.pool, user, Some("pending"), 1, 1).await?;
    assert_eq!(rows.len(), 1);
    let id = rows[0].id;
    let change = OccurrenceChange {
        expected_version: 1,
        status: Some("skipped".into()),
        amount_cents: None,
        expected_date: Some(chrono::NaiveDate::from_ymd_opt(2024, 1, 9).unwrap()),
        comment: None,
    };
    let (one, two) = tokio::join!(
        update_occurrence(&db.pool, user, id, &change),
        update_occurrence(&db.pool, user, id, &change)
    );
    assert_ne!(one.is_ok(), two.is_ok());
    sqlx::query("DELETE FROM transaction_templates WHERE id=$1")
        .bind(plan)
        .execute(&db.pool)
        .await?;
    let row = list_occurrences(&db.pool, user, Some("skipped"), 50, 0)
        .await?
        .remove(0);
    assert_eq!(row.template_id, None);
    assert_eq!(row.plan_identity, plan);
    assert_eq!(row.occurrence_date.to_string(), "2024-01-02");
    assert_eq!(row.expected_date.to_string(), "2024-01-09");
    for (status, limit, offset) in [
        (Some("paid"), 1, 0),
        (None, 0, 0),
        (None, 101, 0),
        (None, 1, -1),
    ] {
        assert!(list_occurrences(&db.pool, user, status, limit, offset)
            .await
            .is_err());
    }
    for value in [
        json!({"expectedVersion":0,"status":"pending"}),
        json!({"expectedVersion":2,"amountCents":-1}),
        json!({"expectedVersion":2}),
        json!({"expectedVersion":2,"comment":"x".repeat(2001)}),
    ] {
        let patch = serde_json::from_value(value)?;
        assert!(update_occurrence(&db.pool, user, id, &patch).await.is_err());
    }
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn discovery_reports_bad_rules_paginates_and_obeys_saved_offset_and_migration_floor(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::schedule_occurrences::discover_occurrences_page;
    let db = postgres_test_support::isolated_postgres_database("schedule_bounds")
        .await?
        .ok_or("database required")?;
    let user: i64 = sqlx::query_scalar("INSERT INTO users(username) VALUES('bounds') RETURNING id")
        .fetch_one(&db.pool)
        .await?;
    // Legacy rows begin at migration/create time, never their historical start.
    sqlx::query("INSERT INTO transaction_templates(user_id,template_type,name,scheduled_frequency,scheduled_start_date) VALUES($1,2,'legacy','daily','2000-01-01')").bind(user).execute(&db.pool).await?;
    let now = Utc.with_ymd_and_hms(2024, 1, 1, 20, 0, 0).unwrap();
    assert_eq!(discover_occurrences(&db.pool, user, now).await?.created, 0);
    for (name, frequency, offset, amount) in [
        ("bad-rule", "bad", 0, 0),
        ("bad-offset", "daily", 9999, 0),
        ("negative", "daily", 0, -1),
        ("east", "daily", 480, 10),
        ("west", "daily", -300, 10),
    ] {
        sqlx::query("INSERT INTO transaction_templates(user_id,template_type,name,scheduled_frequency,scheduled_start_date,utc_offset,source_amount_minor_units,occurrence_not_before) VALUES($1,2,$2,$3,'2024-01-01',$4,$5,'2024-01-01T12:00Z')").bind(user).bind(name).bind(frequency).bind(offset).bind(amount).execute(&db.pool).await?;
    }
    let summary = discover_occurrences(&db.pool, user, now).await?;
    assert_eq!(summary.invalid_plan_ids.len(), 3);
    assert_eq!(summary.created, 3);
    // A fixed offset does not silently become a different offset on a DST change date.
    sqlx::query("INSERT INTO transaction_templates(user_id,template_type,name,scheduled_frequency,scheduled_start_date,utc_offset,occurrence_not_before) VALUES($1,2,'fixed-offset','daily','2024-11-03',-300,'2024-11-03T05:00Z')").bind(user).execute(&db.pool).await?;
    let dst = Utc.with_ymd_and_hms(2024, 11, 3, 4, 59, 59).unwrap();
    discover_occurrences(&db.pool, user, dst).await?;
    let missing: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM schedule_occurrences WHERE template_snapshot->>'name'='fixed-offset'",
    )
    .fetch_one(&db.pool)
    .await?;
    assert_eq!(missing, 0);
    let dst = Utc.with_ymd_and_hms(2024, 11, 3, 5, 0, 0).unwrap();
    discover_occurrences(&db.pool, user, dst).await?;
    let found: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM schedule_occurrences WHERE template_snapshot->>'name'='fixed-offset'",
    )
    .fetch_one(&db.pool)
    .await?;
    assert_eq!(found, 1);
    sqlx::query("INSERT INTO transaction_templates(user_id,template_type,name,scheduled_frequency,scheduled_start_date) SELECT $1,2,'page-'||n,'daily','2026-01-01' FROM generate_series(1,101) n").bind(user).execute(&db.pool).await?;
    let page = discover_occurrences(&db.pool, user, now).await?;
    assert!(page.next_template_id.is_some());
    assert!(
        discover_occurrences_page(&db.pool, user, now, page.next_template_id.unwrap())
            .await?
            .next_template_id
            .is_none()
    );
    assert!(discover_occurrences_page(&db.pool, user, now, -1)
        .await
        .is_err());
    let far = Utc.with_ymd_and_hms(2029, 1, 1, 0, 0, 0).unwrap();
    let catchup = discover_occurrences(&db.pool, user, far).await?;
    assert!(catchup.has_date_backlog);
    assert!(catchup.created <= 500);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn discovery_is_durable_bounded_and_never_writes_bills() -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("schedule_occurrences")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('schedule') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let plan: i64 = sqlx::query_scalar("INSERT INTO transaction_templates(user_id,template_type,name,scheduled_frequency_type,scheduled_frequency,scheduled_start_date,utc_offset,source_amount_minor_units,occurrence_not_before) VALUES($1,2,'rent',2,'1','2024-01-01',480,12345,'2024-01-01T00:00:00Z') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let now = Utc.with_ymd_and_hms(2024, 3, 1, 0, 0, 0).unwrap();
    assert_eq!(discover_occurrences(&db.pool, user, now).await?.created, 3);
    assert_eq!(discover_occurrences(&db.pool, user, now).await?.created, 0);
    let rows = list_occurrences(&db.pool, user, None, 50, 0).await?;
    assert_eq!(rows.len(), 3);
    let first = &rows[0];
    assert_eq!(first.amount_cents, 12345);
    assert_eq!(first.status, "pending");
    let edit = OccurrenceChange {
        expected_version: first.version,
        status: Some("to_match".into()),
        amount_cents: Some(12000),
        expected_date: None,
        comment: Some("this occurrence only".into()),
    };
    let changed = update_occurrence(&db.pool, user, first.id, &edit)
        .await?
        .unwrap();
    assert_eq!(changed.amount_cents, 12000);
    assert!(update_occurrence(&db.pool, user, first.id, &edit)
        .await
        .is_err());
    assert!(update_occurrence(&db.pool, user + 1, first.id, &edit)
        .await?
        .is_none());
    let source: i64 = sqlx::query_scalar(
        "SELECT source_amount_minor_units FROM transaction_templates WHERE id=$1",
    )
    .bind(plan)
    .fetch_one(&db.pool)
    .await?;
    assert_eq!(source, 12345);
    sqlx::query("UPDATE transaction_templates SET enabled=false WHERE id=$1")
        .bind(plan)
        .execute(&db.pool)
        .await?;
    let later = Utc.with_ymd_and_hms(2024, 4, 1, 0, 0, 0).unwrap();
    assert_eq!(
        discover_occurrences(&db.pool, user, later).await?.created,
        0
    );
    assert_eq!(
        list_occurrences(&db.pool, user, None, 50, 0).await?.len(),
        3
    );
    sqlx::query(
        "UPDATE transaction_templates SET enabled=true,scheduled_frequency='2' WHERE id=$1",
    )
    .bind(plan)
    .execute(&db.pool)
    .await?;
    assert_eq!(discover_occurrences(&db.pool, user, now).await?.created, 0);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills WHERE user_id=$1")
        .bind(user)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(count, 0);
    let skipped = OccurrenceChange {
        expected_version: changed.version,
        status: Some("skipped".into()),
        amount_cents: None,
        expected_date: None,
        comment: None,
    };
    let terminal = update_occurrence(&db.pool, user, first.id, &skipped)
        .await?
        .unwrap();
    assert_eq!(terminal.status, "skipped");
    sqlx::query("UPDATE transaction_templates SET occurrence_scanned_through=NULL WHERE id=$1")
        .bind(plan)
        .execute(&db.pool)
        .await?;
    assert_eq!(
        discover_occurrences(&db.pool, user, now).await?.created,
        0,
        "rule edit must not backfill old dates"
    );
    let floor: chrono::DateTime<Utc> =
        sqlx::query_scalar("SELECT occurrence_not_before FROM transaction_templates WHERE id=$1")
            .bind(plan)
            .fetch_one(&db.pool)
            .await?;
    assert!(
        floor > later,
        "resume and rule edit move generation floor forward"
    );
    let events: serde_json::Value = sqlx::query_scalar(
        "SELECT jsonb_agg(event_payload) FROM schedule_occurrence_events WHERE occurrence_id=$1",
    )
    .bind(first.id)
    .fetch_one(&db.pool)
    .await?;
    assert!(events
        .as_array()
        .unwrap()
        .iter()
        .any(|event| event["after"]["amountCents"] == json!(12000)));
    db.cleanup().await?;
    Ok(())
}
