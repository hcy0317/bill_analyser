use bill_analyser_db::{
    taxonomy::postgres_reads::{repair_postgres_legacy_preset, review_postgres_legacy_presets},
    DbError,
};
#[path = "postgres_test_support.rs"]
mod postgres_test_support;

#[tokio::test]
async fn legacy_review_is_scoped_reversible_and_conflict_checked(
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("preset_review").await? else {
        return Ok(());
    };
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username,email) VALUES('review','review@example.test') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let id: i64 = sqlx::query_scalar("INSERT INTO categories(user_id,name,category_type,metadata) VALUES($1,'旧餐饮','3','{\"source\":\"register_preset\"}') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let rows = review_postgres_legacy_presets(&db.pool, user).await?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].can_hide);
    assert_eq!(rows[0].references, 0);
    assert!(review_postgres_legacy_presets(&db.pool, user + 1)
        .await?
        .is_empty());
    assert!(!repair_postgres_legacy_preset(&db.pool, user + 1, id, 1, true).await?);
    assert!(repair_postgres_legacy_preset(&db.pool, user, id, 1, true).await?);
    assert!(!repair_postgres_legacy_preset(&db.pool, user, id, 1, false).await?);
    let hidden = review_postgres_legacy_presets(&db.pool, user).await?;
    assert!(hidden[0].hidden);
    assert!(repair_postgres_legacy_preset(&db.pool, user, id, 2, false).await?);
    sqlx::query("INSERT INTO category_rules(user_id,category_id,name) VALUES($1,$2,'keep')")
        .bind(user)
        .bind(id)
        .execute(&db.pool)
        .await?;
    let used = review_postgres_legacy_presets(&db.pool, user).await?;
    assert!(!used[0].can_hide);
    assert!(used[0].references > 0);
    assert!(!repair_postgres_legacy_preset(&db.pool, user, id, 3, true).await?);
    assert!(matches!(
        repair_postgres_legacy_preset(&db.pool, user, id, 0, true).await,
        Err(DbError::InvalidOperation(_))
    ));
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM categories WHERE id=$1")
        .bind(id)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(count, 1);
    db.cleanup().await?;
    Ok(())
}

// A foreign-key writer already owns a key share on the preset row, but its
// new child is invisible until commit. The decision must use a later snapshot.
#[tokio::test]
async fn legacy_hide_rechecks_references_after_waiting_for_writer(
) -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;

    let db = postgres_test_support::isolated_postgres_database("preset_review_lock_wait")
        .await?
        .ok_or("BILL_ANALYSER_TEST_POSTGRES_URL is required for preset review concurrency")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username,email) VALUES('review_race','review_race@example.test') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let id: i64 = sqlx::query_scalar(
        r#"INSERT INTO categories(user_id,name,category_type,metadata)
           VALUES($1,'旧分类','3','{"source":"register_preset"}') RETURNING id"#,
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let mut writer = db.pool.begin().await?;
    sqlx::query("INSERT INTO categories(user_id,name,category_type,parent_id) VALUES($1,'并发子分类','3',$2)")
        .bind(user)
        .bind(id)
        .execute(&mut *writer)
        .await?;

    let pool = db.pool.clone();
    let hide =
        tokio::spawn(async move { repair_postgres_legacy_preset(&pool, user, id, 1, true).await });
    let mut waiting = false;
    for _ in 0..100 {
        waiting = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE '%FOR UPDATE%' AND query LIKE '%categories%')",
        )
        .fetch_one(&db.pool)
        .await?;
        if waiting {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    writer.commit().await?;
    let hidden = tokio::time::timeout(Duration::from_secs(5), hide).await???;
    let review = review_postgres_legacy_presets(&db.pool, user).await?;
    db.cleanup().await?;
    assert!(
        waiting,
        "hide must contend on the preset row before deciding"
    );
    assert!(
        !hidden,
        "a reference committed before lock acquisition must prevent hiding"
    );
    assert_eq!(review.len(), 1);
    assert!(!review[0].hidden);
    assert_eq!(review[0].version, 1);
    assert_eq!(review[0].references, 1);
    Ok(())
}

#[tokio::test]
async fn category_retirement_and_ledger_preserve_both_integrity_guards(
) -> Result<(), Box<dyn std::error::Error>> {
    use bill_analyser_db::{create_postgres_bill, BillCreateDraft};
    use serde_json::json;

    let db = postgres_test_support::isolated_postgres_database("category_retirement_and_ledger")
        .await?
        .ok_or("BILL_ANALYSER_TEST_POSTGRES_URL is required for this contract")?;
    let pool = &db.pool;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username,email) VALUES('retirement','retirement@example.test') RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    let account: i64 = sqlx::query_scalar(
        r#"INSERT INTO accounts(user_id,name,balance_cents,metadata)
           VALUES($1,'wallet',10000,'{"initial_balance_cents":10000}') RETURNING id"#,
    )
    .bind(user)
    .fetch_one(pool)
    .await?;
    let preset: i64 = sqlx::query_scalar(
        r#"INSERT INTO categories(user_id,name,category_type,metadata)
           VALUES($1,'legacy','expense','{"source":"register_preset"}') RETURNING id"#,
    )
    .bind(user)
    .fetch_one(pool)
    .await?;
    let bill = BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".to_string(), json!("2026-05-01 09:00:00")),
            ("type".to_string(), json!("支出")),
            ("amount_cents".to_string(), json!(1250)),
            ("source_account_id".to_string(), json!(account)),
            ("category_id".to_string(), json!(preset)),
        ]),
        tag_ids: Vec::new(),
    };

    assert!(repair_postgres_legacy_preset(pool, user, preset, 1, true).await?);
    let rejected = create_postgres_bill(pool, user, &bill).await;
    assert!(
        matches!(rejected, Err(DbError::InvalidOperation(ref reason)) if reason.contains("category not found"))
    );
    let unposted: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills WHERE user_id=$1")
        .bind(user)
        .fetch_one(pool)
        .await?;
    assert_eq!(unposted, 0);
    let balance: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id=$1")
        .bind(account)
        .fetch_one(pool)
        .await?;
    assert_eq!(balance, 10_000, "a rejected posting has no ledger effect");

    assert!(repair_postgres_legacy_preset(pool, user, preset, 2, false).await?);
    create_postgres_bill(pool, user, &bill).await?;
    let review = review_postgres_legacy_presets(pool, user).await?;
    assert_eq!(review[0].references, 1);
    assert_eq!(review[0].version, 3);
    assert!(!review[0].can_hide);
    assert!(!repair_postgres_legacy_preset(pool, user, preset, 3, true).await?);
    let checks: (bool, i64, i64) = sqlx::query_as(
        "SELECT c.is_active,b.category_id,a.balance_cents FROM categories c JOIN bills b ON b.category_id=c.id JOIN accounts a ON a.id=b.source_account_id WHERE c.id=$1",
    )
    .bind(preset)
    .fetch_one(pool)
    .await?;
    assert_eq!(checks, (true, preset, 8_750));
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn legacy_hide_waits_for_in_flight_budget_reference() -> Result<(), Box<dyn std::error::Error>>
{
    use bill_analyser_core::UserId;
    use bill_analyser_db::{update_postgres_budget, BudgetUpdateDraft};
    use serde_json::json;
    use std::time::Duration;

    let db = postgres_test_support::isolated_postgres_database("preset_budget_reference_race")
        .await?
        .ok_or("BILL_ANALYSER_TEST_POSTGRES_URL is required for budget reference concurrency")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-preset-race') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let preset: i64 = sqlx::query_scalar(
        r#"INSERT INTO categories(user_id,name,category_type,metadata)
           VALUES($1,'旧预算分类','expense','{"source":"register_preset"}') RETURNING id"#,
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let budget: i64 = sqlx::query_scalar(
        "INSERT INTO budgets(user_id,name,period_type,start_date) VALUES($1,'existing','monthly','2026-05-01') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let mut blocker = db.pool.begin().await?;
    sqlx::query("SELECT id FROM budgets WHERE id=$1 FOR UPDATE")
        .bind(budget)
        .execute(&mut *blocker)
        .await?;

    let principal = UserId::new(u64::try_from(user)?)?;
    let pool = db.pool.clone();
    let writer = tokio::spawn(async move {
        update_postgres_budget(
            &pool,
            principal,
            budget,
            &BudgetUpdateDraft {
                fields: json!({"category":"旧预算分类"})
                    .as_object()
                    .unwrap()
                    .clone(),
            },
        )
        .await
    });
    let writer_waiting = wait_for_lock_query(&db.pool, "UPDATE budgets SET %").await?;
    let pool = db.pool.clone();
    let hide =
        tokio::spawn(
            async move { repair_postgres_legacy_preset(&pool, user, preset, 1, true).await },
        );
    let hide_waiting = wait_for_lock_query(&db.pool, "SELECT c.version,%FOR UPDATE OF c").await?;
    blocker.commit().await?;

    let budget_updated = tokio::time::timeout(Duration::from_secs(8), writer).await???;
    let hidden = tokio::time::timeout(Duration::from_secs(8), hide).await???;
    let review = review_postgres_legacy_presets(&db.pool, user).await?;
    db.cleanup().await?;
    assert!(
        writer_waiting,
        "test must observe the real budget writer before hide"
    );
    assert!(budget_updated);
    assert!(
        !hidden,
        "hiding cannot overtake an in-flight budget reference"
    );
    assert!(
        hide_waiting,
        "hide must wait for the budget reference transaction"
    );
    assert_eq!(review.len(), 1);
    assert!(!review[0].hidden);
    assert!(review[0].references > 0);
    Ok(())
}

#[tokio::test]
async fn legacy_hide_waits_for_in_flight_template_reference(
) -> Result<(), Box<dyn std::error::Error>> {
    use bill_analyser_db::taxonomy::postgres_reads::update_postgres_template;
    use serde_json::json;
    use std::time::Duration;

    let db = postgres_test_support::isolated_postgres_database("preset_template_reference_race")
        .await?
        .ok_or("BILL_ANALYSER_TEST_POSTGRES_URL is required for template reference concurrency")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username) VALUES('template-preset-race') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let preset: i64 = sqlx::query_scalar(
        r#"INSERT INTO categories(user_id,name,category_type,metadata)
           VALUES($1,'旧模板分类','expense','{"source":"register_preset"}') RETURNING id"#,
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let template: i64 = sqlx::query_scalar(
        "INSERT INTO transaction_templates(user_id,name) VALUES($1,'existing') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let mut blocker = db.pool.begin().await?;
    sqlx::query("SELECT id FROM transaction_templates WHERE id=$1 FOR UPDATE")
        .bind(template)
        .execute(&mut *blocker)
        .await?;

    let pool = db.pool.clone();
    let writer = tokio::spawn(async move {
        update_postgres_template(
            &pool,
            template,
            &json!({"categoryId":preset.to_string()}),
            user,
            Some(1),
        )
        .await
    });
    let writer_waiting =
        wait_for_lock_query(&db.pool, "%UPDATE transaction_templates%SET name%").await?;
    let pool = db.pool.clone();
    let hide =
        tokio::spawn(
            async move { repair_postgres_legacy_preset(&pool, user, preset, 1, true).await },
        );
    let hide_waiting = wait_for_lock_query(&db.pool, "SELECT c.version,%FOR UPDATE OF c").await?;
    blocker.commit().await?;

    let updated = tokio::time::timeout(Duration::from_secs(8), writer).await???;
    let hidden = tokio::time::timeout(Duration::from_secs(8), hide).await???;
    let review = review_postgres_legacy_presets(&db.pool, user).await?;
    db.cleanup().await?;
    assert!(
        writer_waiting,
        "test must observe the real template writer before hide"
    );
    assert!(updated);
    assert!(
        !hidden,
        "hiding cannot overtake an in-flight template reference"
    );
    assert!(
        hide_waiting,
        "hide must wait for the template reference transaction"
    );
    assert_eq!(review.len(), 1);
    assert!(!review[0].hidden);
    assert_eq!(review[0].references, 1);
    Ok(())
}

async fn wait_for_lock_query(
    pool: &bill_analyser_db::PostgresPool,
    pattern: &str,
) -> Result<bool, sqlx::Error> {
    for _ in 0..100 {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND wait_event_type='Lock' AND query LIKE $1)",
        )
        .bind(pattern)
        .fetch_one(pool)
        .await?;
        if waiting {
            return Ok(true);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Ok(false)
}

#[tokio::test]
async fn reverse_budget_reference_batch_and_ledger_validation_do_not_deadlock(
) -> Result<(), Box<dyn std::error::Error>> {
    use bill_analyser_core::UserId;
    use bill_analyser_db::{batch_create_postgres_bills, import_postgres_budgets, BillCreateDraft};
    use serde_json::json;
    use std::time::Duration;

    let db = postgres_test_support::isolated_postgres_database("preset_reference_lock_order")
        .await?
        .ok_or("isolated PostgreSQL is required for lock order regression")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('preset-lock-order') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let ids: Vec<i64> = sqlx::query_scalar(
        r#"INSERT INTO categories(user_id,name,category_type,metadata)
           VALUES($1,'Alpha','expense','{"source":"register_preset"}'),
                 ($1,'Zulu','expense','{"source":"register_preset"}') RETURNING id"#,
    )
    .bind(user)
    .fetch_all(&db.pool)
    .await?;
    let account: i64 = sqlx::query_scalar(
        r#"INSERT INTO accounts(user_id,name,balance_cents,metadata)
           VALUES($1,'wallet',10000,'{"initial_balance_cents":10000}') RETURNING id"#,
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let row_id: i64 = sqlx::query_scalar(
        "INSERT INTO budgets(user_id,name,period_type,start_date) VALUES($1,'existing','monthly','2026-05-01') RETURNING id",
    ).bind(user).fetch_one(&db.pool).await?;
    let mut blocker = db.pool.begin().await?;
    sqlx::query("SELECT id FROM budgets WHERE id=$1 FOR UPDATE")
        .bind(row_id)
        .execute(&mut *blocker)
        .await?;

    let pool = db.pool.clone();
    let principal = UserId::new(u64::try_from(user)?)?;
    let budget_import = tokio::spawn(async move {
        // Import matches by category, period and currency, locking matches before
        // updating. Pause on the existing unclassified row between the two inserts.
        let rows = [("first", Some("Zulu")), ("existing", None), ("another", Some("Alpha"))].map(|(name, category)| {
            json!({"name":name,"category":category,"period_type":"monthly","start_date":"2026-05-01","amount_cents":1000})
                .as_object().unwrap().clone()
        });
        import_postgres_budgets(&pool, principal, &rows, true).await
    });
    let budget_waiting =
        wait_for_lock_query(&db.pool, "%SELECT id FROM budgets%LIMIT 1 FOR UPDATE%").await?;
    let pool = db.pool.clone();
    let ledger = tokio::spawn(async move {
        let drafts = ids.into_iter().map(|id| BillCreateDraft {
            fields: json!({"date":"2026-05-01 09:00:00","type":"支出","amount_cents":1250,"source_account_id":account,"category_id":id,"description":format!("lock order {id}")})
                .as_object().unwrap().clone(),
            tag_ids: Vec::new(),
        }).collect::<Vec<_>>();
        batch_create_postgres_bills(&pool, user, &drafts).await
    });
    // In the old candidate, the ledger holds Alpha while it waits on Zulu.
    // A compatible read lock lets the exact same ledger operation finish now.
    let mut ledger_observed = false;
    for _ in 0..100 {
        if ledger.is_finished() {
            ledger_observed = true;
            break;
        }
        let awaiting_conflicting_lock: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND wait_event_type='Lock' AND query LIKE '%FROM categories%is_active = true%FOR UPDATE%')",
        ).fetch_one(&db.pool).await?;
        if awaiting_conflicting_lock {
            ledger_observed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    blocker.commit().await?;
    let imported = tokio::time::timeout(Duration::from_secs(8), budget_import).await??;
    let posted = tokio::time::timeout(Duration::from_secs(8), ledger).await??;
    let balance: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id=$1")
        .bind(account)
        .fetch_one(&db.pool)
        .await?;
    db.cleanup().await?;
    assert!(
        budget_waiting && ledger_observed,
        "test must verify actor interleaving"
    );
    assert!(
        posted.is_ok(),
        "ledger operation must not deadlock: {posted:?}"
    );
    let imported = imported?;
    assert_eq!(imported["errors"], 0, "batch must not deadlock: {imported}");
    assert_eq!(imported["updated"], 1);
    assert_eq!(imported["created"], 2);
    assert_eq!(balance, 7_500, "both ledger postings must commit");
    Ok(())
}

#[tokio::test]
async fn shared_ledger_validation_still_serializes_with_preset_hide(
) -> Result<(), Box<dyn std::error::Error>> {
    use bill_analyser_db::{create_postgres_bill, BillCreateDraft};
    use serde_json::json;
    use std::time::Duration;

    let db = postgres_test_support::isolated_postgres_database("preset_ledger_share_guard")
        .await?
        .ok_or("isolated PostgreSQL is required for lock compatibility regression")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username) VALUES('preset-ledger-share') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let id: i64 = sqlx::query_scalar(
        r#"INSERT INTO categories(user_id,name,category_type,metadata)
        VALUES($1,'Ledger preset','expense','{"source":"register_preset"}') RETURNING id"#,
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let account: i64 = sqlx::query_scalar(
        r#"INSERT INTO accounts(user_id,name,balance_cents,metadata)
        VALUES($1,'wallet',10000,'{"initial_balance_cents":10000}') RETURNING id"#,
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let mut blocker = db.pool.begin().await?;
    sqlx::query("SELECT id FROM accounts WHERE id=$1 FOR UPDATE")
        .bind(account)
        .execute(&mut *blocker)
        .await?;
    let pool = db.pool.clone();
    let posting = tokio::spawn(async move {
        create_postgres_bill(&pool, user, &BillCreateDraft {
            fields: json!({"date":"2026-05-01 09:00:00","type":"支出","amount_cents":1250,"source_account_id":account,"category_id":id})
                .as_object().unwrap().clone(),
            tag_ids: Vec::new(),
        }).await
    });
    let bill_waiting =
        wait_for_lock_query(&db.pool, "%FROM accounts%is_active = true%FOR UPDATE%").await?;
    let pool = db.pool.clone();
    let retire =
        tokio::spawn(async move { repair_postgres_legacy_preset(&pool, user, id, 1, true).await });
    let hide_waiting = wait_for_lock_query(&db.pool, "SELECT c.version,%FOR UPDATE OF c").await?;
    blocker.commit().await?;
    let posted = tokio::time::timeout(Duration::from_secs(8), posting).await??;
    let hidden = tokio::time::timeout(Duration::from_secs(8), retire).await???;
    let review = review_postgres_legacy_presets(&db.pool, user).await?;
    db.cleanup().await?;
    assert!(
        bill_waiting && hide_waiting,
        "preset hide must wait for ledger's category validation"
    );
    assert!(posted.is_ok(), "bill should be accepted: {posted:?}");
    assert!(
        !hidden,
        "the committed ledger reference is visible before hide decides"
    );
    assert_eq!(review[0].references, 1);
    Ok(())
}
