use std::{collections::BTreeMap, error::Error};

use bill_analyser_core::adapters::transaction::ReconciliationBill;
use bill_analyser_core::{LedgerListQuery, Money, TransactionType, UserId};
use bill_analyser_db::taxonomy::postgres_reads::{
    clear_postgres_account_transactions, list_postgres_categories,
    move_all_postgres_account_transactions, query_postgres_category_statistics,
};
use bill_analyser_db::{
    batch_create_postgres_bills, batch_update_postgres_bills, create_postgres_bill,
    delete_postgres_bill, get_postgres_bill_by_id, get_postgres_bill_tags,
    get_postgres_bill_tags_by_ids, list_postgres_bill_records_snapshot,
    list_postgres_reconciliation_bill_windows, list_postgres_reconciliation_categories,
    list_postgres_user_data_categories, query_postgres_bills, resolve_postgres_category_by_id,
    sync_all_postgres_account_balances, update_postgres_bill, BillCategoryFilter, BillCreateDraft,
    BillFilters, BillUpdateDraft, DbError, PostgresLedgerQueries, PostgresPool,
};
use serde_json::{json, Value};
use sqlx::Row;

mod postgres_test_support;

async fn required_isolated_postgres_database(
    prefix: &str,
) -> Result<postgres_test_support::IsolatedPostgres, Box<dyn Error>> {
    postgres_test_support::isolated_postgres_database(prefix)
        .await?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for PostgreSQL bills contract tests",
            )
            .into()
        })
}

#[tokio::test]
async fn ledger_queries_list_returns_typed_page_with_cents_tags_and_user_scope(
) -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("ledger_list_boundary").await?;
    let fixture = seed_bills_fixture(&test_db.pool).await?;
    let principal = UserId::new(u64::try_from(fixture.user_id)?)?;

    let queries = PostgresLedgerQueries::new(&test_db.pool);
    let page = queries
        .list(
            principal,
            LedgerListQuery {
                page: 1,
                page_size: 10,
                account_ids: vec![fixture.wallet_account_id],
                category_ids: vec![fixture.coffee_category_id],
                tag_ids: vec![fixture.coffee_tag_id],
                amount_filter_cents: Some("between:12000:13000".to_string()),
                keyword: Some("Cafe".to_string()),
                ..LedgerListQuery::default()
            },
        )
        .await?;

    assert_eq!(page.total, 1);
    assert_eq!(page.page, 1);
    assert_eq!(page.page_size, 10);
    let entry = page.items.first().expect("typed ledger entry");
    assert_eq!(entry.id, fixture.coffee_bill_id);
    assert_eq!(entry.transaction_type, TransactionType::Expense);
    assert_eq!(entry.amount, Money::from_cents(12_345));
    assert_eq!(entry.destination_amount, Money::ZERO);
    assert_eq!(entry.category_id, Some(fixture.coffee_category_id));
    assert_eq!(entry.main_category, "餐饮");
    assert_eq!(entry.sub_category, "咖啡");
    assert_eq!(entry.source_account_id, Some(fixture.wallet_account_id));
    assert_eq!(entry.destination_account_id, None);
    assert_eq!(
        entry.tags,
        vec![bill_analyser_core::LedgerTag {
            id: fixture.coffee_tag_id,
            name: "咖啡标签".to_string(),
        }]
    );

    let full_page = queries
        .list(
            principal,
            LedgerListQuery {
                page_size: 10,
                ..LedgerListQuery::default()
            },
        )
        .await?;
    assert_eq!(full_page.total, 3);
    assert!(
        full_page
            .items
            .iter()
            .all(|entry| entry.id != fixture.other_user_bill_id),
        "typed Ledger query must enforce principal scope"
    );

    let empty_page = queries
        .list(
            principal,
            LedgerListQuery {
                page: 0,
                page_size: 999,
                keyword: Some("does-not-exist".to_string()),
                ..LedgerListQuery::default()
            },
        )
        .await?;
    assert_eq!(empty_page.total, 0);
    assert!(empty_page.items.is_empty());
    assert_eq!(empty_page.page, 1);
    assert_eq!(empty_page.page_size, 500);

    let missing_month_range = queries
        .list_month(principal, LedgerListQuery::default())
        .await
        .expect_err("unbounded month query must fail closed");
    assert!(matches!(
        missing_month_range,
        DbError::InvalidOperation(message)
            if message == "monthly ledger query requires a bounded date range"
    ));

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn ledger_month_preserves_storage_fallbacks_without_exposing_detail_fields(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("ledger_projection").await?;
    let fixture = seed_bills_fixture(&db.pool).await?;
    let principal = UserId::new(fixture.user_id as u64)?;
    let repo = PostgresLedgerQueries::new(&db.pool);
    assert!(matches!(
        repo.list(UserId::new(u64::MAX)?, LedgerListQuery::default()).await,
        Err(DbError::InvalidOperation(message)) if message == "user id exceeds PostgreSQL BIGINT"
    ));
    let month = LedgerListQuery {
        page: 42,
        page_size: 1,
        date_from: Some("2026-04-01".into()),
        date_to: Some("2026-04-30".into()),
        ..Default::default()
    };
    sqlx::query(
        r#"UPDATE bills SET source_account_id = NULL, target_account_id = NULL,
              account_id = $2, transfer_target_account_id = $3,
              transaction_type = ' 4 ', description = '  test  ',
              standard_payload = $4
           WHERE id = $1"#,
    )
    .bind(fixture.transfer_bill_id)
    .bind(fixture.wallet_account_id)
    .bind(fixture.bank_account_id)
    .bind(json!({
        "main_category": 42, "sub_category": " 手工 ",
        "destinationAmountCents": " 12345 ", "transfer_source_evidence": {"sources":[1,2]}
    }))
    .execute(&db.pool)
    .await?;
    sqlx::query("UPDATE bills SET description = E'\\t', standard_payload = $2 WHERE id = $1")
        .bind(fixture.coffee_bill_id)
        .bind(json!({
            "main_category": "　", "sub_category": "",
            "destination_amount_cents": null, "destinationAmountCents": 77
        }))
        .execute(&db.pool)
        .await?;

    let page = repo.list_month(principal, month.clone()).await?;
    assert_eq!((page.page, page.page_size, page.total), (1, 100_000, 3));
    let transfer = &page.items[0];
    assert_eq!(transfer.transaction_type, TransactionType::Transfer);
    assert_eq!(transfer.date, "2026-04-03 09:00:00");
    assert_eq!(transfer.main_category, "转账");
    assert_eq!(transfer.sub_category, " 手工 ");
    assert_eq!(transfer.description, "  test  ");
    assert_eq!(transfer.source_account_id, Some(fixture.wallet_account_id));
    assert_eq!(
        transfer.destination_account_id,
        Some(fixture.bank_account_id)
    );
    assert_eq!(transfer.destination_amount, Money::from_cents(12345));
    let coffee = &page.items[1];
    assert_eq!(coffee.main_category, "");
    assert_eq!(coffee.sub_category, "咖啡");
    assert_eq!(coffee.description, "");
    assert_eq!(coffee.destination_amount, Money::ZERO);
    assert_eq!(coffee.tags[0].id, fixture.coffee_tag_id);
    let second = repo
        .list(
            principal,
            LedgerListQuery {
                page: 2,
                ..month.clone()
            },
        )
        .await?;
    assert_eq!(second.total, 3);
    assert_eq!(second.items, std::slice::from_ref(coffee));
    let beyond = repo.list(principal, month.clone()).await?;
    assert_eq!(beyond.total, 3);
    assert!(beyond.items.is_empty());
    sqlx::query("UPDATE bills SET transaction_type='unknown' WHERE id=$1")
        .bind(fixture.coffee_bill_id)
        .execute(&db.pool)
        .await?;
    assert!(matches!(
        repo.list_month(principal, month).await,
        Err(DbError::InvalidOperation(message)) if message.contains("invalid backend transaction type")
    ));
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn ledger_month_accepts_exact_limit_and_rejects_one_extra_row() -> Result<(), Box<dyn Error>>
{
    let db = required_isolated_postgres_database("ledger_month_capacity").await?;
    let user_id = insert_user(&db.pool, "month-capacity").await?;
    let principal = UserId::new(user_id as u64)?;
    let repo = PostgresLedgerQueries::new(&db.pool);
    let month = LedgerListQuery {
        date_from: Some("2026-04-01".into()),
        date_to: Some("2026-04-30".into()),
        ..Default::default()
    };
    // The complete window needs a lookahead even when every row has the same date.
    sqlx::query(
        "INSERT INTO bills (user_id, occurred_at, direction, amount_cents)
         SELECT $1, TIMESTAMPTZ '2026-04-12 12:00:00Z', 'expense', n
         FROM generate_series(1, 100000) AS n",
    )
    .bind(user_id)
    .execute(&db.pool)
    .await?;
    let page = repo.list_month(principal, month.clone()).await?;
    assert_eq!(page.items.len(), 100_000);
    assert_eq!(page.total, 100_000);
    assert!(page.items.windows(2).all(|pair| pair[0].id > pair[1].id));
    drop(page);
    sqlx::query(
        "INSERT INTO bills (user_id, occurred_at, direction, amount_cents)
         VALUES ($1, TIMESTAMPTZ '2026-04-12 12:00:00Z', 'expense', 100001)",
    )
    .bind(user_id)
    .execute(&db.pool)
    .await?;
    assert!(matches!(
        repo.list_month(principal, month).await,
        Err(DbError::InvalidOperation(message))
            if message == "monthly ledger exceeds bounded read limit: 100000"
    ));
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn asset_trends_keep_account_and_ledger_reads_on_the_same_snapshot(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::query_postgres_asset_trends_payload;

    let db = required_isolated_postgres_database("asset_snapshot").await?;
    let user_id = insert_user(&db.pool, "asset-snapshot").await?;
    let principal = UserId::new(user_id as u64)?;
    let account = insert_account(&db.pool, user_id, "original").await?;
    let day = chrono::NaiveDate::from_ymd_opt(2026, 4, 1).unwrap();
    sqlx::query(
        "INSERT INTO bills (user_id, occurred_at, direction, amount_cents, account_id)
         VALUES ($1, TIMESTAMPTZ '2026-04-01 12:00:00Z', 'expense', 1357, $2)",
    )
    .bind(user_id)
    .bind(account)
    .execute(&db.pool)
    .await?;

    // Hold the second SELECT until the new account and the move commit together.
    let mut writer = db.pool.begin().await?;
    sqlx::query("LOCK TABLE bills IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *writer)
        .await?;
    let target: i64 =
        sqlx::query_scalar("INSERT INTO accounts (user_id, name) VALUES ($1, 'new') RETURNING id")
            .bind(user_id)
            .fetch_one(&mut *writer)
            .await?;
    sqlx::query("UPDATE bills SET account_id=$1 WHERE user_id=$2")
        .bind(target)
        .bind(user_id)
        .execute(&mut *writer)
        .await?;
    let pool = db.pool.clone();
    let reader = tokio::spawn(async move {
        query_postgres_asset_trends_payload(&pool, principal, day, day).await
    });
    wait_for_relation_lock_waiters(&db.pool, "bills", 1).await?;
    writer.commit().await?;
    let before = tokio::time::timeout(std::time::Duration::from_secs(10), reader).await???;
    let before = &before["items"][0]["items"];
    assert_eq!(before.as_array().unwrap().len(), 1);
    assert_eq!(before[0]["accountId"], account.to_string());
    assert_eq!(before[0]["accountClosingBalanceCents"], -1357);

    let after = query_postgres_asset_trends_payload(&db.pool, principal, day, day).await?;
    let after = &after["items"][0]["items"];
    assert_eq!(after.as_array().unwrap().len(), 2);
    assert_eq!(after[0]["accountClosingBalanceCents"], 0);
    assert_eq!(after[1]["accountId"], target.to_string());
    assert_eq!(after[1]["accountClosingBalanceCents"], -1357);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn bill_tag_batch_preserves_order_projection_and_user_scope() -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("bills_tag_batch_contract").await?;
    let pool = &test_db.pool;
    let fixture = seed_bills_fixture(pool).await?;
    let user_id = fixture.user_id;

    // Zulu sorts first by display_order; the other two tie and are inserted in reverse name order.
    let zulu = insert_tag(pool, user_id, "R69 Zulu").await?;
    let bravo = insert_tag(pool, user_id, "R69 Bravo").await?;
    let alpha = insert_tag(pool, user_id, "R69 Alpha").await?;
    sqlx::query("UPDATE tags SET display_order = -1, color = NULL, metadata = '{}' WHERE id = $1")
        .bind(zulu)
        .execute(pool)
        .await?;
    for tag_id in [zulu, bravo, alpha] {
        link_tag(pool, user_id, fixture.transfer_bill_id, tag_id).await?;
    }
    let other_tag = insert_tag(pool, fixture.other_user_id, "R69 Other").await?;
    link_tag(
        pool,
        fixture.other_user_id,
        fixture.other_user_bill_id,
        other_tag,
    )
    .await?;

    let standard_tag = |id: i64, name: &str| json!({"id": id.to_string(), "name": name, "color": "#663300", "icon": "coffee"});
    assert!(get_postgres_bill_tags_by_ids(pool, user_id, &[])
        .await?
        .is_empty());
    assert!(
        get_postgres_bill_tags_by_ids(pool, user_id, &[fixture.older_bill_id])
            .await?
            .is_empty()
    );
    assert_eq!(
        get_postgres_bill_tags_by_ids(pool, fixture.other_user_id, &[fixture.other_user_bill_id])
            .await?,
        BTreeMap::from([(
            fixture.other_user_bill_id,
            vec![standard_tag(other_tag, "R69 Other")],
        )]),
        "the excluded bill has a tag visible to its owner"
    );

    let bill_ids = [
        fixture.transfer_bill_id,
        fixture.other_user_bill_id,
        fixture.older_bill_id,
        fixture.coffee_bill_id,
    ];
    let batch = get_postgres_bill_tags_by_ids(pool, user_id, &bill_ids).await?;
    assert_eq!(
        batch,
        BTreeMap::from([
            (
                fixture.coffee_bill_id,
                vec![standard_tag(fixture.coffee_tag_id, "咖啡标签")],
            ),
            (
                fixture.transfer_bill_id,
                vec![
                    json!({"id": zulu.to_string(), "name": "R69 Zulu", "color": null, "icon": null}),
                    standard_tag(alpha, "R69 Alpha"),
                    standard_tag(bravo, "R69 Bravo"),
                ],
            ),
        ]),
        "only tagged bills in the current user's scope are projected"
    );
    for bill_id in bill_ids {
        let single = get_postgres_bill_tags(pool, user_id, bill_id).await?;
        assert_eq!(
            single.as_slice(),
            batch.get(&bill_id).map(Vec::as_slice).unwrap_or_default(),
            "single and batch tag reads must agree for bill {bill_id}"
        );
    }

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn category_path_projection_is_shared_across_ledger_taxonomy_and_export_adapters(
) -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("category_path_projection").await?;
    let user_id = insert_user(&test_db.pool, "category-path-projection").await?;
    let principal = UserId::new(u64::try_from(user_id)?)?;
    let account_id = insert_account(&test_db.pool, user_id, "分类投影账户").await?;
    let category_id = insert_category(
        &test_db.pool,
        user_id,
        "午餐 fallback",
        "\t\u{a0}餐饮\u{a0} //\n 工作日 / 午餐\u{3000}\t",
    )
    .await?;
    let bill_id = insert_bill(
        &test_db.pool,
        user_id,
        "2026-08-19T12:00:00Z",
        "expense",
        "expense",
        2_500,
        account_id,
        None,
        category_id,
        "午餐",
        "分类路径投影合同",
        json!({}),
        false,
    )
    .await?;

    let ledger = PostgresLedgerQueries::new(&test_db.pool)
        .list(principal, LedgerListQuery::default())
        .await?;
    let ledger_entry = ledger
        .items
        .iter()
        .find(|entry| entry.id == bill_id)
        .expect("ledger entry");
    assert_eq!(ledger_entry.main_category, "餐饮");
    assert_eq!(ledger_entry.sub_category, "工作日/午餐");

    let filtered_ledger = PostgresLedgerQueries::new(&test_db.pool)
        .list(
            principal,
            LedgerListQuery {
                main_category: Some("餐饮".to_string()),
                sub_category: Some("工作日/午餐".to_string()),
                ..LedgerListQuery::default()
            },
        )
        .await?;
    assert_eq!(
        filtered_ledger
            .items
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>(),
        vec![bill_id]
    );

    let taxonomy = list_postgres_categories(&test_db.pool, user_id).await?;
    let taxonomy_entry = taxonomy
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_i64) == Some(category_id))
        .expect("taxonomy category");
    assert_eq!(
        taxonomy_entry.get("main_category").and_then(Value::as_str),
        Some("餐饮")
    );
    assert_eq!(
        taxonomy_entry.get("sub_category").and_then(Value::as_str),
        Some("工作日/午餐")
    );

    let exported = list_postgres_user_data_categories(&test_db.pool, principal).await?;
    let export_entry = exported
        .iter()
        .find(|entry| entry.id == category_id)
        .expect("export category");
    assert_eq!(export_entry.main_category, "餐饮");
    assert_eq!(export_entry.sub_category, "工作日/午餐");

    assert_eq!(
        resolve_postgres_category_by_id(&test_db.pool, user_id, category_id).await?,
        Some(("餐饮".to_string(), "工作日/午餐".to_string()))
    );
    let reconciliation_categories =
        list_postgres_reconciliation_categories(&test_db.pool, user_id).await?;
    let reconciliation_category = reconciliation_categories
        .iter()
        .find(|entry| entry.id == category_id)
        .expect("reconciliation category");
    assert_eq!(reconciliation_category.main_category, "餐饮");
    assert_eq!(reconciliation_category.sub_category, "工作日/午餐");

    let statistics = query_postgres_category_statistics(
        &test_db.pool,
        Some("2026-08-19"),
        Some("2026-08-19"),
        user_id,
    )
    .await?;
    assert_eq!(
        statistics,
        vec![bill_analyser_db::taxonomy::categories::CategoryStatistic {
            main_category: "餐饮".to_string(),
            sub_category: "工作日/午餐".to_string(),
            count: 1,
            total_amount_cents: 2_500,
        }]
    );

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_balance_sync_never_reuses_unverified_current_balance_as_opening(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("balance_sync_no_opening_fallback").await?;
    let fixture = seed_bills_fixture(&db.pool).await?;
    sqlx::query("UPDATE accounts SET balance_cents=5000, metadata='{}' WHERE id=$1")
        .bind(fixture.bank_account_id)
        .execute(&db.pool)
        .await?;
    let before = balance_versions(&db.pool, fixture.user_id).await?;
    for _ in 0..2 {
        let result = sync_all_postgres_account_balances(&db.pool, fixture.user_id).await;
        assert!(
            result.is_err(),
            "missing opening balance was accepted: {result:?}"
        );
        assert_eq!(balance_versions(&db.pool, fixture.user_id).await?, before);
    }
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_balance_sync_rolls_back_on_failure_of_a_later_account(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("balance_sync_atomic_failure").await?;
    let fixture = seed_bills_fixture(&db.pool).await?;
    sqlx::query("UPDATE accounts SET balance_cents = 0, metadata = '{\"initial_balance_cents\":0}' WHERE user_id = $1")
        .bind(fixture.user_id).execute(&db.pool).await?;
    sqlx::query(&format!("ALTER TABLE accounts ADD CONSTRAINT fail_later_balance CHECK (id <> {} OR balance_cents = 0)", fixture.bank_account_id))
        .execute(&db.pool).await?;
    let before = balance_versions(&db.pool, fixture.user_id).await?;
    assert!(
        sync_all_postgres_account_balances(&db.pool, fixture.user_id)
            .await
            .is_err()
    );
    assert_eq!(balance_versions(&db.pool, fixture.user_id).await?, before);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_balance_sync_rejects_invalid_amounts_and_integer_overflow_without_writes(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("balance_sync_strict_arithmetic").await?;
    let fixture = seed_bills_fixture(&db.pool).await?;
    sqlx::query("UPDATE accounts SET metadata=jsonb_build_object('initial_balance_cents',$1::bigint) WHERE id=$2")
        .bind(i64::MAX).bind(fixture.bank_account_id).execute(&db.pool).await?;
    let before = balance_versions(&db.pool, fixture.user_id).await?;
    let overflow = sync_all_postgres_account_balances(&db.pool, fixture.user_id)
        .await
        .unwrap_err();
    assert!(overflow.to_string().contains("exceeds integer cents"));
    assert_eq!(balance_versions(&db.pool, fixture.user_id).await?, before);
    sqlx::query("UPDATE bills SET standard_payload=jsonb_set(standard_payload, '{destination_amount_cents}', to_jsonb('invalid'::text),true) WHERE id=$1")
        .bind(fixture.transfer_bill_id).execute(&db.pool).await?;
    let malformed = sync_all_postgres_account_balances(&db.pool, fixture.user_id)
        .await
        .unwrap_err();
    assert!(malformed
        .to_string()
        .contains("Invalid ledger destination amount in cents"));
    assert_eq!(balance_versions(&db.pool, fixture.user_id).await?, before);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_balance_sync_preserves_explicit_zero_and_same_account_legs(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("balance_sync_explicit_legs").await?;
    let fixture = seed_bills_fixture(&db.pool).await?;
    let user = fixture.user_id;
    let account = fixture.wallet_account_id;
    sqlx::query("DELETE FROM bills WHERE user_id=$1")
        .bind(user)
        .execute(&db.pool)
        .await?;
    for (target_amount, expected) in [(Some(0_i64), -1000_i64), (None, 0), (Some(400), -600)] {
        sqlx::query("DELETE FROM bills WHERE user_id=$1")
            .bind(user)
            .execute(&db.pool)
            .await?;
        let mut payload = json!({});
        if let Some(target_amount) = target_amount {
            payload["destination_amount_cents"] = json!(target_amount);
        }
        sqlx::query("INSERT INTO bills (user_id, occurred_at, transaction_type, direction, amount_cents, account_id, target_account_id, standard_payload) VALUES ($1,now(),'transfer','expense',1000,$2,$2,$3)")
            .bind(user).bind(account).bind(payload).execute(&db.pool).await?;
        sync_all_postgres_account_balances(&db.pool, user).await?;
        assert_eq!(account_balance_cents(&db.pool, account).await?, expected);
        let before = balance_versions(&db.pool, user).await?;
        assert_eq!(
            sync_all_postgres_account_balances(&db.pool, user)
                .await?
                .synced_accounts,
            0
        );
        assert_eq!(balance_versions(&db.pool, user).await?, before);
    }
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_balance_sync_full_transaction_clear_preserves_verified_opening(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("balance_sync_user_clear").await?;
    let fixture = seed_bills_fixture(&db.pool).await?;
    let user = fixture.user_id;
    let account = fixture.wallet_account_id;
    sqlx::query("UPDATE accounts SET metadata=jsonb_build_object('initial_balance_cents',1500), balance_cents=2468 WHERE id=$1")
        .bind(account).execute(&db.pool).await?;
    let principal = UserId::new(u64::try_from(user)?)?;
    let removed = bill_analyser_db::clear_postgres_user_transactions(&db.pool, principal).await?;
    assert!(removed > 0);
    assert_eq!(account_balance_cents(&db.pool, account).await?, 1500);
    assert_eq!(
        sync_all_postgres_account_balances(&db.pool, user)
            .await?
            .synced_accounts,
        0
    );
    assert!(
        get_postgres_bill_by_id(&db.pool, user, fixture.coffee_bill_id)
            .await?
            .is_none()
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_balance_sync_does_not_overwrite_a_committed_bill_change_while_waiting(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("balance_sync_concurrent_bill").await?;
    let fixture = seed_bills_fixture(&db.pool).await?;
    let user_id = fixture.user_id;
    let wallet = fixture.wallet_account_id;
    sqlx::query("UPDATE accounts SET balance_cents=0, metadata=jsonb_build_object('initial_balance_cents',0) WHERE user_id=$1")
        .bind(user_id).execute(&db.pool).await?;
    // Hold the ledger transaction's account row lock while reconciliation starts. The
    // existing writer has already staged the formal bill and its matching incremental effect.
    let mut writer = db.pool.begin().await?;
    sqlx::query("UPDATE bills SET amount_cents=amount_cents+1000, version=version+1 WHERE id=$1 AND user_id=$2")
        .bind(fixture.coffee_bill_id).bind(user_id).execute(&mut *writer).await?;
    sqlx::query(
        "UPDATE accounts SET balance_cents=-1000, version=version+1 WHERE id=$1 AND user_id=$2",
    )
    .bind(wallet)
    .bind(user_id)
    .execute(&mut *writer)
    .await?;
    let pool = db.pool.clone();
    let sync =
        tokio::spawn(async move { sync_all_postgres_account_balances(&pool, user_id).await });
    wait_for_relation_lock_waiters(&db.pool, "accounts", 1).await?;
    writer.commit().await?;
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(10), sync).await??;
    let balance: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id=$1")
        .bind(wallet)
        .fetch_one(&db.pool)
        .await?;
    if outcome.is_ok() {
        assert_eq!(
            balance, -38_345,
            "stale recomputation discarded the committed 1000-cent expense"
        );
    } else {
        assert_eq!(
            balance, -1_000,
            "a conflict must not overwrite the writer balance"
        );
        assert_eq!(
            sync_all_postgres_account_balances(&db.pool, user_id)
                .await?
                .synced_accounts,
            2
        );
        let rebuilt: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id=$1")
            .bind(wallet)
            .fetch_one(&db.pool)
            .await?;
        assert_eq!(rebuilt, -38_345);
    }
    db.cleanup().await?;
    Ok(())
}

async fn balance_versions(
    pool: &PostgresPool,
    user_id: i64,
) -> Result<Vec<(i64, i64, i64)>, sqlx::Error> {
    sqlx::query_as("SELECT id, balance_cents, version FROM accounts WHERE user_id=$1 ORDER BY id")
        .bind(user_id)
        .fetch_all(pool)
        .await
}

#[tokio::test]
async fn account_balance_sync_replays_authoritative_bills_with_user_scope(
) -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("account_balance_sync").await?;
    let fixture = seed_bills_fixture(&test_db.pool).await?;
    let unchanged_account_id = insert_account(&test_db.pool, fixture.user_id, "无流水账户").await?;
    let other_account_id: i64 =
        sqlx::query_scalar("SELECT source_account_id FROM bills WHERE id = $1")
            .bind(fixture.other_user_bill_id)
            .fetch_one(&test_db.pool)
            .await?;

    sqlx::query("UPDATE accounts SET balance_cents = $1, metadata = $2 WHERE id = $3")
        .bind(1_i64)
        .bind(json!({"initial_balance_cents": "100000"}))
        .bind(fixture.wallet_account_id)
        .execute(&test_db.pool)
        .await?;
    sqlx::query("UPDATE accounts SET balance_cents = $1, metadata = $2 WHERE id = $3")
        .bind(5_000_i64)
        .bind(json!({"initial_balance_cents": 5_000}))
        .bind(fixture.bank_account_id)
        .execute(&test_db.pool)
        .await?;
    sqlx::query("UPDATE accounts SET balance_cents = $1, metadata = $2 WHERE id = $3")
        .bind(7_777_i64)
        .bind(json!({"initial_balance_cents": 7_777}))
        .bind(unchanged_account_id)
        .execute(&test_db.pool)
        .await?;

    let before_versions = sqlx::query_as::<_, (i64, i64)>(
        "SELECT id, version FROM accounts WHERE id = ANY($1) ORDER BY id",
    )
    .bind(vec![
        fixture.wallet_account_id,
        fixture.bank_account_id,
        unchanged_account_id,
    ])
    .fetch_all(&test_db.pool)
    .await?;

    let result = sync_all_postgres_account_balances(&test_db.pool, fixture.user_id).await?;

    assert_eq!(result.total_accounts, 3);
    assert_eq!(result.synced_accounts, 2);
    assert!(result.errors.is_empty());
    assert_eq!(result.discrepancies.len(), 2);
    let wallet = result
        .discrepancies
        .iter()
        .find(|item| item.account_id == fixture.wallet_account_id)
        .expect("wallet discrepancy");
    assert_eq!(wallet.old_balance_cents, 1);
    assert_eq!(wallet.new_balance_cents, 62_655);
    assert_eq!(wallet.diff_cents, 62_654);
    let bank = result
        .discrepancies
        .iter()
        .find(|item| item.account_id == fixture.bank_account_id)
        .expect("bank discrepancy");
    assert_eq!(bank.old_balance_cents, 5_000);
    assert_eq!(bank.new_balance_cents, 25_150);
    assert_eq!(bank.diff_cents, 20_150);

    let after_accounts = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT id, balance_cents, version FROM accounts WHERE id = ANY($1) ORDER BY id",
    )
    .bind(vec![
        fixture.wallet_account_id,
        fixture.bank_account_id,
        unchanged_account_id,
    ])
    .fetch_all(&test_db.pool)
    .await?;
    for ((before_id, before_version), (after_id, _, after_version)) in
        before_versions.iter().zip(&after_accounts)
    {
        assert_eq!(before_id, after_id);
        let expected_increment = i64::from(*after_id != unchanged_account_id);
        assert_eq!(*after_version, *before_version + expected_increment);
    }
    assert_eq!(
        after_accounts
            .iter()
            .find(|(id, _, _)| *id == fixture.wallet_account_id)
            .map(|(_, balance, _)| *balance),
        Some(62_655)
    );
    assert_eq!(
        after_accounts
            .iter()
            .find(|(id, _, _)| *id == fixture.bank_account_id)
            .map(|(_, balance, _)| *balance),
        Some(25_150)
    );
    assert_eq!(
        after_accounts
            .iter()
            .find(|(id, _, _)| *id == unchanged_account_id)
            .map(|(_, balance, _)| *balance),
        Some(7_777)
    );
    assert_eq!(
        account_balance_cents(&test_db.pool, other_account_id).await?,
        0
    );

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_transaction_rebuild_failure_rolls_back_move_and_clear(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("account_mutation_rebuild_failure").await?;
    let fixture = seed_bills_fixture(&db.pool).await?;
    let user = fixture.user_id;
    sqlx::query("UPDATE accounts SET balance_cents=1234, metadata=jsonb_build_object('initial_balance_cents',0) WHERE user_id=$1")
        .bind(user).execute(&db.pool).await?;
    sqlx::query(&format!("ALTER TABLE accounts ADD CONSTRAINT reject_rebuild CHECK (user_id <> {user} OR balance_cents = 1234)"))
        .execute(&db.pool).await?;
    let before = balance_versions(&db.pool, user).await?;
    let move_result = move_all_postgres_account_transactions(
        &db.pool,
        fixture.wallet_account_id,
        fixture.bank_account_id,
        user,
    )
    .await;
    assert!(
        move_result.is_err(),
        "move must not commit if required balance write fails"
    );
    let clear_result =
        clear_postgres_account_transactions(&db.pool, fixture.wallet_account_id, user).await;
    assert!(
        clear_result.is_err(),
        "clear must not commit if required balance write fails"
    );
    let bill: (Option<i64>, bool, i64) =
        sqlx::query_as("SELECT source_account_id,is_deleted,version FROM bills WHERE id=$1")
            .bind(fixture.coffee_bill_id)
            .fetch_one(&db.pool)
            .await?;
    assert_eq!(bill, (Some(fixture.wallet_account_id), false, 1));
    assert_eq!(
        get_postgres_bill_tags(&db.pool, user, fixture.coffee_bill_id)
            .await?
            .len(),
        1
    );
    assert_eq!(balance_versions(&db.pool, user).await?, before);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_transaction_move_rewrites_active_user_scoped_references_only(
) -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("account_transaction_move").await?;
    let fixture = seed_bills_fixture(&test_db.pool).await?;

    sqlx::query("UPDATE accounts SET balance_cents = CASE WHEN id = $1 THEN 111 ELSE 222 END WHERE id = ANY($2)")
        .bind(fixture.wallet_account_id)
        .bind(vec![fixture.wallet_account_id, fixture.bank_account_id])
        .execute(&test_db.pool)
        .await?;

    let result = move_all_postgres_account_transactions(
        &test_db.pool,
        fixture.wallet_account_id,
        fixture.bank_account_id,
        fixture.user_id,
    )
    .await?;

    assert!(result.success);
    assert_eq!(result.message, "Transactions moved successfully");
    assert_eq!(result.moved_count, 3);

    let active_rows = sqlx::query_as::<_, (i64, i64, Option<i64>, Option<i64>, Option<i64>, i64)>(
        r#"
        SELECT id, account_id, source_account_id, target_account_id,
               transfer_target_account_id, version
        FROM bills
        WHERE user_id = $1 AND is_deleted = false
        ORDER BY id
        "#,
    )
    .bind(fixture.user_id)
    .fetch_all(&test_db.pool)
    .await?;
    assert_eq!(active_rows.len(), 3);
    for (
        id,
        account_id,
        source_account_id,
        target_account_id,
        transfer_target_account_id,
        version,
    ) in &active_rows
    {
        assert_eq!(*account_id, fixture.bank_account_id, "bill {id} account");
        assert_eq!(
            *source_account_id,
            Some(fixture.bank_account_id),
            "bill {id} source"
        );
        if *id == fixture.transfer_bill_id {
            assert_eq!(*target_account_id, Some(fixture.bank_account_id));
            assert_eq!(*transfer_target_account_id, Some(fixture.bank_account_id));
        } else {
            assert_eq!(*target_account_id, None);
            assert_eq!(*transfer_target_account_id, None);
        }
        assert_eq!(*version, 2, "bill {id} version");
    }

    let deleted_row = sqlx::query_as::<_, (i64, Option<i64>, i64)>(
        "SELECT account_id, source_account_id, version FROM bills WHERE id = $1",
    )
    .bind(fixture.deleted_bill_id)
    .fetch_one(&test_db.pool)
    .await?;
    assert_eq!(
        deleted_row,
        (
            fixture.wallet_account_id,
            Some(fixture.wallet_account_id),
            1
        )
    );
    let other_user_source: Option<i64> =
        sqlx::query_scalar("SELECT source_account_id FROM bills WHERE id = $1")
            .bind(fixture.other_user_bill_id)
            .fetch_one(&test_db.pool)
            .await?;
    assert_ne!(other_user_source, Some(fixture.bank_account_id));

    let balances = sqlx::query_as::<_, (i64, i64)>(
        "SELECT id, balance_cents FROM accounts WHERE id = ANY($1) ORDER BY id",
    )
    .bind(vec![fixture.wallet_account_id, fixture.bank_account_id])
    .fetch_all(&test_db.pool)
    .await?;
    assert_eq!(
        balances,
        vec![
            (fixture.wallet_account_id, 0),
            (fixture.bank_account_id, -17_195)
        ]
    );

    let same_account = move_all_postgres_account_transactions(
        &test_db.pool,
        fixture.bank_account_id,
        fixture.bank_account_id,
        fixture.user_id,
    )
    .await?;
    assert_eq!(
        same_account.message,
        "Source and target accounts must be different"
    );
    assert_eq!(same_account.moved_count, 0);

    let missing_source = move_all_postgres_account_transactions(
        &test_db.pool,
        i64::MAX,
        fixture.bank_account_id,
        fixture.user_id,
    )
    .await?;
    assert_eq!(missing_source.message, "Source account not found");
    assert_eq!(missing_source.moved_count, 0);

    let missing_target = move_all_postgres_account_transactions(
        &test_db.pool,
        fixture.bank_account_id,
        i64::MAX,
        fixture.user_id,
    )
    .await?;
    assert_eq!(missing_target.message, "Target account not found");
    assert_eq!(missing_target.moved_count, 0);

    let versions_after_failures = sqlx::query_as::<_, (i64, i64)>(
        "SELECT id, version FROM bills WHERE user_id = $1 AND is_deleted = false ORDER BY id",
    )
    .bind(fixture.user_id)
    .fetch_all(&test_db.pool)
    .await?;
    assert_eq!(
        versions_after_failures,
        active_rows
            .iter()
            .map(|(id, _, _, _, _, version)| (*id, *version))
            .collect::<Vec<_>>()
    );

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_transaction_clear_soft_deletes_active_user_scoped_bills_and_tags(
) -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("account_transaction_clear").await?;
    let fixture = seed_bills_fixture(&test_db.pool).await?;

    sqlx::query("UPDATE accounts SET balance_cents = CASE WHEN id = $1 THEN 333 ELSE 444 END WHERE id = ANY($2)")
        .bind(fixture.wallet_account_id)
        .bind(vec![fixture.wallet_account_id, fixture.bank_account_id])
        .execute(&test_db.pool)
        .await?;
    let affected_before = sqlx::query_as::<_, (i64, i64)>(
        r#"
        SELECT id, version
        FROM bills
        WHERE user_id = $1 AND is_deleted = false
          AND (
              account_id = $2 OR source_account_id = $2 OR target_account_id = $2
              OR transfer_target_account_id = $2
          )
        ORDER BY id
        "#,
    )
    .bind(fixture.user_id)
    .bind(fixture.wallet_account_id)
    .fetch_all(&test_db.pool)
    .await?;
    assert_eq!(affected_before.len(), 3);

    let result = clear_postgres_account_transactions(
        &test_db.pool,
        fixture.wallet_account_id,
        fixture.user_id,
    )
    .await?;

    assert!(result.success);
    assert_eq!(result.message, "Transactions deleted successfully");
    assert_eq!(result.deleted_count, 3);
    let affected_after = sqlx::query_as::<_, (i64, bool, i64)>(
        "SELECT id, is_deleted, version FROM bills WHERE id = ANY($1) ORDER BY id",
    )
    .bind(
        affected_before
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>(),
    )
    .fetch_all(&test_db.pool)
    .await?;
    assert_eq!(affected_after.len(), 3);
    for ((before_id, before_version), (after_id, is_deleted, after_version)) in
        affected_before.iter().zip(&affected_after)
    {
        assert_eq!(before_id, after_id);
        assert!(*is_deleted);
        assert_eq!(*after_version, *before_version + 1);
    }

    let coffee_tag_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM bill_tags WHERE bill_id = $1")
            .bind(fixture.coffee_bill_id)
            .fetch_one(&test_db.pool)
            .await?;
    assert_eq!(coffee_tag_count, 0);
    let prior_deleted =
        sqlx::query_as::<_, (bool, i64)>("SELECT is_deleted, version FROM bills WHERE id = $1")
            .bind(fixture.deleted_bill_id)
            .fetch_one(&test_db.pool)
            .await?;
    assert_eq!(prior_deleted, (true, 1));
    let other_user_row =
        sqlx::query_as::<_, (bool, i64)>("SELECT is_deleted, version FROM bills WHERE id = $1")
            .bind(fixture.other_user_bill_id)
            .fetch_one(&test_db.pool)
            .await?;
    assert_eq!(other_user_row, (false, 1));

    let balances = sqlx::query_as::<_, (i64, i64)>(
        "SELECT id, balance_cents FROM accounts WHERE id = ANY($1) ORDER BY id",
    )
    .bind(vec![fixture.wallet_account_id, fixture.bank_account_id])
    .fetch_all(&test_db.pool)
    .await?;
    assert_eq!(
        balances,
        vec![(fixture.wallet_account_id, 0), (fixture.bank_account_id, 0)]
    );

    let missing =
        clear_postgres_account_transactions(&test_db.pool, i64::MAX, fixture.user_id).await?;
    assert!(!missing.success);
    assert_eq!(missing.message, "Account not found");
    assert_eq!(missing.deleted_count, 0);

    let versions_after_failure = sqlx::query_as::<_, (i64, i64)>(
        "SELECT id, version FROM bills WHERE id = ANY($1) ORDER BY id",
    )
    .bind(
        affected_after
            .iter()
            .map(|(id, _, _)| *id)
            .collect::<Vec<_>>(),
    )
    .fetch_all(&test_db.pool)
    .await?;
    assert_eq!(
        versions_after_failure,
        affected_after
            .iter()
            .map(|(id, _, version)| (*id, *version))
            .collect::<Vec<_>>()
    );

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn bills_postgres_queries_preserve_cents_filters_paging_and_user_scope(
) -> Result<(), Box<dyn Error>> {
    let Some(test_db) = postgres_test_support::isolated_postgres_database("bills_contract").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let fixture = seed_bills_fixture(pool).await?;

    let page = query_postgres_bills(pool, fixture.user_id, 1, 2, &BillFilters::default()).await?;
    assert_eq!(
        page.total, 3,
        "only current user's non-deleted bills are counted"
    );
    assert_eq!(page.bills.len(), 2, "page_size bounds the first page");
    assert_eq!(page.bills[0]["id"], fixture.transfer_bill_id);
    assert_eq!(page.bills[0]["amount_cents"], 20000);
    assert_eq!(page.bills[0]["destination_amount_cents"], 20150);
    assert_eq!(
        page.bills[0]["source_account_id"],
        fixture.wallet_account_id
    );
    assert_eq!(
        page.bills[0]["destination_account_id"],
        fixture.bank_account_id
    );
    assert_eq!(page.bills[1]["id"], fixture.coffee_bill_id);

    let second_page =
        query_postgres_bills(pool, fixture.user_id, 2, 1, &BillFilters::default()).await?;
    assert_eq!(second_page.bills[0]["id"], fixture.coffee_bill_id);

    let filtered = query_postgres_bills(
        pool,
        fixture.user_id,
        1,
        10,
        &BillFilters {
            account_ids: vec![fixture.wallet_account_id, -1, fixture.wallet_account_id],
            categories: vec![BillCategoryFilter {
                main: "餐饮".to_string(),
                sub: Some("咖啡".to_string()),
            }],
            tag_ids: vec![fixture.coffee_tag_id, 0],
            amount_filter_cents: Some("between:12000:13000".to_string()),
            keyword: Some("Cafe".to_string()),
            ..BillFilters::default()
        },
    )
    .await?;
    assert_eq!(filtered.total, 1);
    let coffee = filtered.bills.first().expect("coffee bill");
    assert_eq!(coffee["id"], fixture.coffee_bill_id);
    assert_eq!(coffee["amount_cents"], 12345);
    assert_eq!(coffee["destination_amount_cents"], 0);
    assert_eq!(coffee["main_category"], "餐饮");
    assert_eq!(coffee["sub_category"], "咖啡");
    assert_eq!(
        coffee["category_id"],
        fixture.coffee_category_id.to_string()
    );

    let gte_filtered = query_postgres_bills(
        pool,
        fixture.user_id,
        1,
        10,
        &BillFilters {
            amount_filter_cents: Some("gte:20000".to_string()),
            ..BillFilters::default()
        },
    )
    .await?;
    assert_eq!(gte_filtered.total, 1);
    assert_eq!(gte_filtered.bills[0]["id"], fixture.transfer_bill_id);

    let bank_inflow = query_postgres_bills(
        pool,
        fixture.user_id,
        1,
        10,
        &BillFilters {
            account_ids: vec![fixture.bank_account_id],
            flow_direction: Some("inflow".to_string()),
            ..BillFilters::default()
        },
    )
    .await?;
    assert_eq!(bank_inflow.total, 1);
    assert_eq!(bank_inflow.bills[0]["id"], fixture.transfer_bill_id);

    let wallet_outflow = query_postgres_bills(
        pool,
        fixture.user_id,
        1,
        10,
        &BillFilters {
            account_ids: vec![fixture.wallet_account_id],
            flow_direction: Some("outflow".to_string()),
            ..BillFilters::default()
        },
    )
    .await?;
    assert_eq!(wallet_outflow.total, 3);

    assert!(
        get_postgres_bill_by_id(pool, fixture.user_id, fixture.deleted_bill_id)
            .await?
            .is_none(),
        "deleted bills are not projected"
    );
    assert!(
        get_postgres_bill_by_id(pool, fixture.user_id, fixture.other_user_bill_id)
            .await?
            .is_none(),
        "other users' bills are not projected"
    );
    let tags = get_postgres_bill_tags(pool, fixture.user_id, fixture.coffee_bill_id).await?;
    assert_eq!(
        tags,
        vec![
            json!({"id": fixture.coffee_tag_id.to_string(), "name": "咖啡标签", "color": "#663300", "icon": "coffee"})
        ]
    );

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn bills_postgres_export_returns_complete_ordered_user_scoped_legacy_records(
) -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("bills_export_contract").await?;
    let pool = &test_db.pool;
    let (fixture, expected_ids) = seed_bills_fixture_with_timestamp_ties(pool).await?;
    let empty_user_id = insert_user(pool, "bills-export-empty").await?;

    let exported = list_postgres_bill_records_snapshot(pool, fixture.user_id, None).await?;
    let actual_ids = exported
        .iter()
        .map(|bill| bill["id"].as_i64().expect("numeric bill ID"))
        .collect::<Vec<_>>();
    // Exact ID equality also rules out duplicates, omissions and leakage of the two newer
    // seeded records (one soft-deleted and one belonging to the other user).
    assert_eq!(actual_ids, expected_ids);

    // Both excluded rows are newer than this prefix, so they must not consume its limit.
    const LIMIT: usize = 3;
    let limited = list_postgres_bill_records_snapshot(pool, fixture.user_id, Some(LIMIT)).await?;
    assert_eq!(limited.as_slice(), &exported[..LIMIT]);

    let transfer = &exported[0];
    assert_eq!(transfer["amount_cents"], 20_000);
    assert_eq!(transfer["destination_amount_cents"], 20_150);
    let legacy = &exported[1];
    assert_eq!(legacy["amount_cents"], 10_101);
    assert_eq!(legacy["main_category"], "历史餐饮");
    assert_eq!(legacy["sub_category"], "咖啡");
    assert_eq!(
        legacy["category_id"],
        fixture.coffee_category_id.to_string()
    );

    // Compare the complete compatibility projection against both pages of the old read.
    let filters = BillFilters::default();
    let first = query_postgres_bills(pool, fixture.user_id, 1, 500, &filters).await?;
    let second = query_postgres_bills(pool, fixture.user_id, 2, 500, &filters).await?;
    assert_eq!(first.bills.len(), 500);
    assert_eq!(second.bills.len(), 4);
    assert_eq!(
        exported,
        first
            .bills
            .into_iter()
            .chain(second.bills)
            .collect::<Vec<_>>()
    );
    assert!(
        list_postgres_bill_records_snapshot(pool, empty_user_id, None)
            .await?
            .is_empty()
    );

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn reconciliation_bill_snapshot_preserves_window_bounds_order_scope_and_amount_presence(
) -> Result<(), Box<dyn Error>> {
    const START_DATE: &str = "2026-04-04";
    const WINDOW_LIMIT: usize = 10_000;
    const PREFIX_LIMIT: usize = 501;
    let test_db = required_isolated_postgres_database("bills_reconciliation_snapshot").await?;
    let pool = &test_db.pool;
    let (fixture, expected_opening_ids) = seed_bills_fixture_with_timestamp_ties(pool).await?;

    // Reuse the opening transfer for the missing amount and add a single current
    // transfer with an explicit zero at the exact start of the database day.
    sqlx::query("UPDATE bills SET standard_payload = '{}'::jsonb WHERE id = $1")
        .bind(fixture.transfer_bill_id)
        .execute(pool)
        .await?;
    let zero_destination_id = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, target_account_id, category_id, source_hash,
            standard_payload
        )
        SELECT user_id, $2::date, direction, transaction_type, amount_cents,
               account_id, source_account_id, target_account_id, category_id,
               'reconciliation-explicit-zero', '{"destination_amount_cents":0}'::jsonb
        FROM bills WHERE id = $1
        RETURNING id
        "#,
    )
    .bind(fixture.transfer_bill_id)
    .bind(START_DATE)
    .fetch_one(pool)
    .await?;

    let opening_filters = BillFilters {
        date_before: Some(START_DATE.to_string()),
        ..BillFilters::default()
    };
    let current_filters = BillFilters {
        date_from: Some(START_DATE.to_string()),
        date_to: Some("2026-04-05".to_string()),
        ..BillFilters::default()
    };
    let windows = list_postgres_reconciliation_bill_windows(
        pool,
        fixture.user_id,
        WINDOW_LIMIT,
        &current_filters,
        Some(&opening_filters),
    )
    .await?;
    let opening: Vec<ReconciliationBill> = windows.opening;
    assert_eq!(
        opening.len(),
        504,
        "the opening window exceeds the old page cap"
    );
    assert_eq!(
        opening
            .iter()
            .map(|bill| bill.id.as_str())
            .collect::<Vec<_>>(),
        expected_opening_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>(),
        "the opening window contains only visible bills before the start date in stable order"
    );
    let opening_types_and_cents = [(TransactionType::Transfer, 20_000)]
        .into_iter()
        .chain(std::iter::repeat_n((TransactionType::Expense, 10_101), 501))
        .chain([
            (TransactionType::Expense, 12_345),
            (TransactionType::Expense, 5_000),
        ]);
    for (bill, (transaction_type, cents)) in opening.iter().zip(opening_types_and_cents) {
        assert_eq!(
            bill.transaction_type,
            Some(transaction_type),
            "opening bill {}",
            bill.id
        );
        assert_eq!(
            bill.amount,
            Money::from_cents(cents),
            "opening bill {}",
            bill.id
        );
        assert_eq!(bill.destination_amount, None, "opening bill {}", bill.id);
    }

    // Exact membership also excludes the seeded soft-deleted and other-user rows.
    assert_eq!(
        windows
            .current
            .iter()
            .map(|row| row.bill_id)
            .collect::<Vec<_>>(),
        [zero_destination_id],
        "the current window includes the exact lower bound and excludes opening bills"
    );
    assert_eq!(
        windows.current[0].ledger_bill.destination_amount,
        Some(Money::ZERO)
    );
    assert_eq!(
        windows.current[0].frontend_record,
        get_postgres_bill_by_id(pool, fixture.user_id, zero_destination_id)
            .await?
            .expect("current bill compatibility record")
    );

    let limited = list_postgres_reconciliation_bill_windows(
        pool,
        fixture.user_id,
        PREFIX_LIMIT,
        &current_filters,
        Some(&opening_filters),
    )
    .await?;
    // The limit is per window, not a budget shared between opening and current.
    assert_eq!(limited.opening.as_slice(), &opening[..PREFIX_LIMIT]);
    assert_eq!(limited.current, windows.current);

    let current_only = list_postgres_reconciliation_bill_windows(
        pool,
        fixture.user_id,
        WINDOW_LIMIT,
        &current_filters,
        None,
    )
    .await?;
    assert!(current_only.opening.is_empty());
    assert_eq!(current_only.current, windows.current);

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn recovered_account_rule_or_chain_migration_preserves_one_rule_with_many_terms(
) -> Result<(), Box<dyn Error>> {
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("account_rule_or_chain_migration")
            .await?
    else {
        return Ok(());
    };
    let user_id = insert_user(&test_db.pool, "account-rule-or-chain").await?;
    let account_id = insert_account(&test_db.pool, user_id, "恢复账户").await?;
    let rule_id: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO account_rules (
            user_id, account_id, name, rule_expression, regex_enabled, source, source_key
        )
        VALUES ($1, $2, '恢复规则', $3, false, 'sqlite_account_recovery', 'fixture:or-chain')
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(account_id)
    .bind(json!({
        "expression": "(OR={账户余额})|(OR={Alipay})|(OR={余额宝})",
        "regex_enabled": false,
    }))
    .fetch_one(&test_db.pool)
    .await?;

    sqlx::raw_sql(include_str!(
        "../../../src/backend/db/postgres/migrations/0042_canonicalize_recovered_account_rule_or_chains.sql"
    ))
    .execute(&test_db.pool)
    .await?;

    let (expression, version): (String, i64) = sqlx::query_as(
        "SELECT rule_expression->>'expression', version FROM account_rules WHERE id = $1",
    )
    .bind(rule_id)
    .fetch_one(&test_db.pool)
    .await?;
    assert_eq!(expression, "OR={账户余额,Alipay,余额宝}");
    assert_eq!(version, 2);

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn bill_source_hash_persists_exact_cents_and_explicit_override() -> Result<(), Box<dyn Error>>
{
    const LOWER_CENTS: i64 = 9_007_199_254_740_992;
    const HIGHER_CENTS: i64 = 9_007_199_254_740_993;
    const EXPLICIT_HASH: &str = "r81-source-fixture:AbC123";

    async fn persisted_fields(
        pool: &PostgresPool,
        user_id: i64,
        bill_id: i64,
    ) -> Result<(i64, String, String), sqlx::Error> {
        sqlx::query_as(
            "SELECT amount_cents, description, source_hash FROM bills WHERE user_id = $1 AND id = $2",
        )
        .bind(user_id)
        .bind(bill_id)
        .fetch_one(pool)
        .await
    }

    let test_db = required_isolated_postgres_database("bill_source_hash_contract").await?;
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-source-hash-contract").await?;
    let account_id = insert_account(pool, user_id, "Synthetic hash test account").await?;
    let mut draft = BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".to_string(), json!("2026-05-01 09:00:00")),
            ("type".to_string(), json!("支出")),
            ("amount_cents".to_string(), json!(LOWER_CENTS)),
            ("source_account_id".to_string(), json!(account_id)),
            ("counterparty".to_string(), json!("合成商户")),
            ("description".to_string(), json!("original description")),
        ]),
        tag_ids: Vec::new(),
    };
    let lower_id = create_postgres_bill(pool, user_id, &draft).await?;
    draft
        .fields
        .insert("amount_cents".to_string(), json!(HIGHER_CENTS));
    let higher_id = create_postgres_bill(pool, user_id, &draft).await?;

    let (lower_amount, _, lower_hash) = persisted_fields(pool, user_id, lower_id).await?;
    let (higher_amount, _, higher_hash) = persisted_fields(pool, user_id, higher_id).await?;
    assert_eq!((lower_amount, higher_amount), (LOWER_CENTS, HIGHER_CENTS));
    assert_ne!(
        lower_hash, higher_hash,
        "adjacent integer cents must not collide"
    );
    // UTF-8 MD5 of date|type|amount_cents|counterparty|description, using the input type on create.
    assert_eq!(lower_hash, "ea64822ae260324440c4e1451fbb16fd");
    assert_eq!(higher_hash, "232ccc1d2f10ce1f31ba7dde138debdc");

    // Recalculation uses the merged persisted record, whose type is now the canonical "expense".
    for (description, explicit_hash, expected_hash) in [
        (
            "updated description",
            None,
            "bb28cb7197199f759bf076eebd272cc1",
        ),
        ("explicit hash override", Some(EXPLICIT_HASH), EXPLICIT_HASH),
    ] {
        let mut fields =
            serde_json::Map::from_iter([("description".to_string(), json!(description))]);
        if let Some(hash) = explicit_hash {
            fields.insert("hash".to_string(), json!(hash));
        }
        let update = BillUpdateDraft {
            fields,
            tag_ids: None,
        };
        assert!(update_postgres_bill(pool, user_id, higher_id, &update).await?);
        let (amount, stored_description, stored_hash) =
            persisted_fields(pool, user_id, higher_id).await?;
        assert_eq!(amount, HIGHER_CENTS);
        assert_eq!(stored_description, description);
        assert_eq!(stored_hash, expected_hash);
    }

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn batch_category_names_update_identity_payload_and_readback() -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("bill_category_names").await?;
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-category-names").await?;
    let account_id = insert_account(pool, user_id, "钱包").await?;
    let old_id = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;
    let parent_id = insert_category(pool, user_id, "交通", "交通").await?;
    let child_id = insert_category(pool, user_id, "地铁", " 交通 // 通勤 / 地铁　").await?;
    let mut ids = Vec::new();
    for amount in [500, 800] {
        ids.push(
            create_postgres_bill(
                pool,
                user_id,
                &expense_bill_draft(account_id, old_id, amount, "batch-category"),
            )
            .await?,
        );
    }

    for (fields, expected_id, main, sub) in [
        (
            json!({"main_category": " 交通 ", "sub_category": "通勤 // 地铁"}),
            Some(child_id),
            "交通",
            "通勤/地铁",
        ),
        (
            json!({"description": "updated"}),
            Some(child_id),
            "交通",
            "通勤/地铁",
        ),
        (
            json!({"main_category": "交通", "sub_category": ""}),
            Some(parent_id),
            "交通",
            "",
        ),
        (
            json!({"main_category": "", "sub_category": ""}),
            None,
            "",
            "",
        ),
    ] {
        let result =
            batch_update_postgres_bills(pool, user_id, &ids, fields.as_object().unwrap()).await?;
        assert_eq!(result.success_count, ids.len());
        for &id in &ids {
            let (stored_id, payload): (Option<i64>, Value) = sqlx::query_as(
                "SELECT category_id, standard_payload FROM bills WHERE user_id = $1 AND id = $2",
            )
            .bind(user_id)
            .bind(id)
            .fetch_one(pool)
            .await?;
            assert_eq!(stored_id, expected_id);
            assert_eq!(payload["main_category"], main);
            assert_eq!(payload["sub_category"], sub);
            if fields.get("main_category").is_some() {
                assert_eq!(payload["category_id"], json!(expected_id));
            }
            let bill = get_postgres_bill_by_id(pool, user_id, id).await?.unwrap();
            assert_eq!(
                bill["category_id"],
                json!(expected_id.map(|v| v.to_string()))
            );
            assert_eq!(
                bill["main_category"].as_str(),
                (!main.is_empty()).then_some(main)
            );
            assert_eq!(
                bill["sub_category"].as_str(),
                (!sub.is_empty()).then_some(sub)
            );
        }
    }

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn batch_category_names_reject_unavailable_paths_atomically() -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("bill_category_rollback").await?;
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-category-rollback").await?;
    let account = insert_account(pool, user_id, "钱包").await?;
    let salary = insert_category_with_type(pool, user_id, "工资", "income", "工资").await?;
    let coffee = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;
    insert_category_with_type(pool, user_id, "奖金", "income", "奖金").await?;
    let other = insert_user(pool, "bill-category-other").await?;
    insert_category(pool, other, "奖金", "奖金").await?;
    let inactive = insert_category(pool, user_id, "停用", "奖金").await?;
    sqlx::query("UPDATE categories SET is_active = false WHERE id = $1")
        .bind(inactive)
        .execute(pool)
        .await?;

    // The first bill can resolve 奖金, but the second has no active expense match.
    let mut income = expense_bill_draft(account, salary, 2000, "income");
    income.fields.insert("type".into(), json!("income"));
    let first = create_postgres_bill(pool, user_id, &income).await?;
    let second = create_postgres_bill(
        pool,
        user_id,
        &expense_bill_draft(account, coffee, 500, "expense"),
    )
    .await?;
    let snapshot = || bill_category_snapshot(pool, user_id);
    let before = snapshot().await?;
    for main in ["奖金", "不存在"] {
        let fields = json!({"main_category": main, "sub_category": ""});
        let result = batch_update_postgres_bills(
            pool,
            user_id,
            &[first, second],
            fields.as_object().unwrap(),
        )
        .await;
        assert!(matches!(result, Err(DbError::InvalidOperation(_))));
        assert_eq!(snapshot().await?, before);
    }

    test_db.cleanup().await?;
    Ok(())
}

async fn bill_category_snapshot(
    pool: &PostgresPool,
    user_id: i64,
) -> Result<Vec<(Option<i64>, i64, Value)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT category_id, version, standard_payload FROM bills WHERE user_id = $1 ORDER BY id",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

#[tokio::test]
async fn category_names_reject_sub_without_main() -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("bill_category_no_main").await?;
    let pool = &db.pool;
    let fixture = seed_bills_fixture(pool).await?;
    let user_id = fixture.user_id;
    // A top-level match must not turn an orphaned subcategory into a valid main.
    insert_category(pool, user_id, "顶级咖啡", "咖啡").await?;
    let mut draft = expense_bill_draft(
        fixture.wallet_account_id,
        fixture.coffee_category_id,
        123,
        "no-main",
    );
    draft.fields.remove("category_id");
    let uncategorized = create_postgres_bill(pool, user_id, &draft).await?;
    let before = bill_category_snapshot(pool, user_id).await?;
    let mut results = Vec::new();
    for (id, fields) in [
        (uncategorized, json!({"sub_category": "咖啡"})),
        (fixture.coffee_bill_id, json!({"main_category": ""})),
    ] {
        results.push(
            batch_update_postgres_bills(pool, user_id, &[id], fields.as_object().unwrap()).await,
        );
    }
    let after = bill_category_snapshot(pool, user_id).await?;
    db.cleanup().await?;
    for result in results {
        assert!(matches!(result, Err(DbError::InvalidOperation(message))
            if message == "category main_category is required when sub_category is set: 咖啡"));
    }
    assert_eq!(after, before);
    Ok(())
}

#[tokio::test]
async fn batch_category_names_reject_ambiguous_paths_atomically() -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("bill_category_ambiguous").await?;
    let pool = &db.pool;
    let fixture = seed_bills_fixture(pool).await?;
    let user_id = fixture.user_id;
    insert_category(pool, user_id, "午餐", "餐饮/午餐").await?;
    let duplicate = insert_category(pool, user_id, "另一份午餐", "餐饮 // 午餐").await?;
    let ids = [fixture.older_bill_id, fixture.coffee_bill_id];
    let before = bill_category_snapshot(pool, user_id).await?;
    let fields = json!({"main_category": "餐饮", "sub_category": "午餐"});
    for category_type in [Some("expense"), None] {
        sqlx::query("UPDATE categories SET category_type = $1 WHERE id = $2")
            .bind(category_type)
            .bind(duplicate)
            .execute(pool)
            .await?;
        let result =
            batch_update_postgres_bills(pool, user_id, &ids, fields.as_object().unwrap()).await;
        assert!(matches!(result, Err(DbError::InvalidOperation(message))
            if message == "ambiguous category name: 餐饮/午餐"));
        assert_eq!(bill_category_snapshot(pool, user_id).await?, before);
    }
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn batch_category_names_recheck_concurrent_rename_under_lock() -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("bill_category_rename").await?;
    let pool = &db.pool;
    let fixture = seed_bills_fixture(pool).await?;
    let user_id = fixture.user_id;
    let target = insert_category(pool, user_id, "午餐", "餐饮/午餐").await?;
    let ids = [fixture.older_bill_id, fixture.coffee_bill_id];
    let before = bill_category_snapshot(pool, user_id).await?;

    // The lookup sees the committed old path, but FOR SHARE must wait for the rename.
    let mut writer = pool.begin().await?;
    sqlx::query("UPDATE categories SET path = '餐饮/晚餐', name = '晚餐' WHERE id = $1")
        .bind(target)
        .execute(&mut *writer)
        .await?;
    let batch_pool = pool.clone();
    let batch = tokio::spawn(async move {
        let fields = json!({"main_category": "餐饮", "sub_category": "午餐"});
        batch_update_postgres_bills(&batch_pool, user_id, &ids, fields.as_object().unwrap()).await
    });
    wait_for_relation_lock_waiters(pool, "categories", 1).await?;
    writer.commit().await?;
    let result = tokio::time::timeout(std::time::Duration::from_secs(10), batch).await??;
    let after = bill_category_snapshot(pool, user_id).await?;
    db.cleanup().await?;
    assert!(matches!(result, Err(DbError::InvalidOperation(message))
        if message == format!("category name changed: {target}")));
    assert_eq!(after, before);
    Ok(())
}

#[tokio::test]
async fn batch_category_sub_update_resolves_merged_path_while_single_preserves_fk(
) -> Result<(), Box<dyn Error>> {
    let test_db = required_isolated_postgres_database("bill_category_single").await?;
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-category-single").await?;
    let account = insert_account(pool, user_id, "钱包").await?;
    let coffee = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;
    insert_category_with_type(pool, user_id, "收入茶", "income", "餐饮/茶").await?;
    let tea = insert_category(pool, user_id, "茶", "餐饮/茶").await?;
    let id = create_postgres_bill(
        pool,
        user_id,
        &expense_bill_draft(account, coffee, 500, "single"),
    )
    .await?;

    let batch = batch_update_postgres_bills(
        pool,
        user_id,
        &[id],
        json!({"sub_category": "茶"}).as_object().unwrap(),
    )
    .await?;
    assert_eq!(batch.success_count, 1);
    let bill = get_postgres_bill_by_id(pool, user_id, id).await?.unwrap();
    assert_eq!(bill["category_id"], tea.to_string());
    assert_eq!(bill["main_category"], "餐饮");
    assert_eq!(bill["sub_category"], "茶");

    let explicit_draft = BillUpdateDraft {
        fields: json!({"main_category": "餐饮", "sub_category": "咖啡", "category_id": coffee})
            .as_object()
            .unwrap()
            .clone(),
        tag_ids: None,
    };
    assert!(update_postgres_bill(pool, user_id, id, &explicit_draft).await?);
    let bill = get_postgres_bill_by_id(pool, user_id, id).await?.unwrap();
    assert_eq!(bill["category_id"], coffee.to_string());

    // Single-bill name-only refresh keeps stored FK per ledger_list_contract characterization.
    let refresh_draft = BillUpdateDraft {
        fields: json!({"main_category": "餐饮", "sub_category": "茶"})
            .as_object()
            .unwrap()
            .clone(),
        tag_ids: None,
    };
    assert!(update_postgres_bill(pool, user_id, id, &refresh_draft).await?);
    let bill = get_postgres_bill_by_id(pool, user_id, id).await?.unwrap();
    assert_eq!(bill["category_id"], coffee.to_string());
    assert_eq!(bill["sub_category"], "茶");

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn create_bill_prefers_explicit_category_id_over_same_name_path() -> Result<(), Box<dyn Error>>
{
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_category_id_contract").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-category-id-contract").await?;
    let account_id = insert_account(pool, user_id, "现金钱包").await?;
    let explicit_category_id = insert_category(pool, user_id, "理财收益", "理财/理财收益").await?;
    let path_category_id = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;

    let bill_id = create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: serde_json::Map::from_iter([
                ("date".to_string(), json!("2026-05-01 09:00:00")),
                ("type".to_string(), json!("支出")),
                ("amount_cents".to_string(), json!(1234)),
                ("source_account_id".to_string(), json!(account_id)),
                ("category_id".to_string(), json!(explicit_category_id)),
                ("main_category".to_string(), json!("餐饮")),
                ("sub_category".to_string(), json!("咖啡")),
                ("counterparty".to_string(), json!("显式分类")),
                ("description".to_string(), json!("category_id must win")),
                ("payment_method".to_string(), json!("现金")),
            ]),
            tag_ids: Vec::new(),
        },
    )
    .await?;

    let bill = get_postgres_bill_by_id(pool, user_id, bill_id)
        .await?
        .expect("created bill");
    assert_eq!(bill["category_id"], explicit_category_id.to_string());
    assert_ne!(bill["category_id"], path_category_id.to_string());

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn create_bill_persists_camel_category_id_as_canonical_identity() -> Result<(), Box<dyn Error>>
{
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_camel_category_id_contract")
            .await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-camel-category-id-contract").await?;
    let account_id = insert_account(pool, user_id, "现金钱包").await?;
    let category_id = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;

    let bill_id = create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: serde_json::Map::from_iter([
                ("date".to_string(), json!("2026-05-01 09:00:00")),
                ("type".to_string(), json!("支出")),
                ("amount_cents".to_string(), json!(1234)),
                ("source_account_id".to_string(), json!(account_id)),
                ("categoryId".to_string(), json!(category_id)),
                ("counterparty".to_string(), json!("camel 分类")),
                ("description".to_string(), json!("categoryId must persist")),
            ]),
            tag_ids: Vec::new(),
        },
    )
    .await?;

    let bill = get_postgres_bill_by_id(pool, user_id, bill_id)
        .await?
        .expect("created bill");
    assert_eq!(bill["category_id"], category_id.to_string());

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn bill_batch_keeps_input_order_and_distinct_tag_links_across_chunks(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("batch_tags").await?;
    let pool = &db.pool;
    let user = insert_user(pool, "batch-tags").await?;
    let account = insert_account(pool, user, "钱包").await?;
    let category = insert_category(pool, user, "咖啡", "餐饮/咖啡").await?;
    let mut tags = Vec::new();
    for name in ["甲", "乙", "丙", "丁", "戊"] {
        tags.push(insert_tag(pool, user, name).await?);
    }
    let draft = |index: usize, tag_ids: Vec<i64>| BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".into(), json!("2026-05-02 09:00:00")),
            ("type".into(), json!("支出")),
            ("source_account_id".into(), json!(account)),
            ("category_id".into(), json!(category)),
            ("amount_cents".into(), json!(100 + index)),
            ("counterparty".into(), json!(format!("merchant-{index}"))),
        ]),
        tag_ids,
    };
    // 501 rows exceed the bill chunk; four unique tags each exceed the link chunk.
    let tagged = (0..501)
        .map(|i| {
            let mut ids = tags.clone();
            ids.remove(i % tags.len());
            ids.push(ids[0]);
            draft(i, ids)
        })
        .collect::<Vec<_>>();
    let mut ids = batch_create_postgres_bills(pool, user, &tagged).await?;
    assert_eq!(ids.len(), 501);
    ids.extend(
        batch_create_postgres_bills(pool, user, &[draft(501, vec![]), draft(502, vec![])]).await?,
    );
    ids.push(create_postgres_bill(pool, user, &draft(503, vec![tags[0], tags[0]])).await?);
    assert_eq!(ids.len(), 504);
    let invalid = draft(505, vec![9999999]);
    let errors = [
        create_postgres_bill(pool, user, &invalid)
            .await
            .unwrap_err(),
        batch_create_postgres_bills(pool, user, &[draft(504, tags.clone()), invalid])
            .await
            .unwrap_err(),
    ];
    for error in errors {
        assert!(
            matches!(error,DbError::InvalidOperation(ref message) if message=="tag not found: 9999999"),
            "{error}"
        );
    }
    let rows = sqlx::query_as::<_, (i64, String, Vec<i64>)>(
        r#"SELECT b.id,b.merchant,
        ARRAY(SELECT tag_id FROM bill_tags WHERE bill_id=b.id ORDER BY tag_id)
        FROM bills b WHERE b.user_id=$1 ORDER BY b.amount_cents"#,
    )
    .bind(user)
    .fetch_all(pool)
    .await?;
    assert_eq!(
        rows.len(),
        ids.len(),
        "missing tags must roll back all inserted bills"
    );
    for (index, (id, merchant, links)) in rows.into_iter().enumerate() {
        assert_eq!(id, ids[index]);
        assert_eq!(merchant, format!("merchant-{index}"));
        let expected = match index {
            0..=500 => tags
                .iter()
                .copied()
                .filter(|tag| *tag != tags[index % tags.len()])
                .collect(),
            503 => vec![tags[0]],
            _ => vec![],
        };
        assert_eq!(links, expected, "bill {index}");
    }
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn batch_create_rolls_back_all_bills_when_any_identity_is_invalid(
) -> Result<(), Box<dyn Error>> {
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_batch_identity_contract").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-batch-identity-contract").await?;
    let account_id = insert_account(pool, user_id, "现金钱包").await?;
    let category_id = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;

    let valid = BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".to_string(), json!("2026-05-01 09:00:00")),
            ("type".to_string(), json!("支出")),
            ("amount_cents".to_string(), json!(1234)),
            ("source_account_id".to_string(), json!(account_id)),
            ("category_id".to_string(), json!(category_id)),
            ("counterparty".to_string(), json!("有效账单")),
            ("description".to_string(), json!("must rollback")),
        ]),
        tag_ids: Vec::new(),
    };
    let invalid = BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".to_string(), json!("2026-05-02 09:00:00")),
            ("type".to_string(), json!("支出")),
            ("amount_cents".to_string(), json!(5678)),
            ("source_account_id".to_string(), json!(account_id)),
            ("category_id".to_string(), json!(9_999_999_i64)),
            ("counterparty".to_string(), json!("无效分类")),
            ("description".to_string(), json!("must fail")),
        ]),
        tag_ids: Vec::new(),
    };

    let error = batch_create_postgres_bills(pool, user_id, &[valid, invalid])
        .await
        .expect_err("invalid category fails the batch");
    assert!(
        error.to_string().contains("category not found"),
        "unexpected error: {error}"
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM bills WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(count, 0, "valid row must be rolled back with invalid row");

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn postgres_bill_mutations_reject_i64_min_without_writing_rows() -> Result<(), Box<dyn Error>>
{
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_i64_min_contract").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-i64-min-contract").await?;

    let invalid_amount = BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".to_string(), json!("2026-05-03 09:00:00")),
            ("type".to_string(), json!("支出")),
            ("amount_cents".to_string(), json!(i64::MIN)),
        ]),
        tag_ids: Vec::new(),
    };
    let error = create_postgres_bill(pool, user_id, &invalid_amount)
        .await
        .expect_err("i64::MIN amount must fail before PostgreSQL mutation");
    assert!(
        error.to_string().contains("invalid bill amount_cents"),
        "unexpected error: {error}"
    );

    let invalid_destination_amount = BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".to_string(), json!("2026-05-03 10:00:00")),
            ("type".to_string(), json!("转账")),
            ("amount_cents".to_string(), json!(100)),
            ("destination_amount_cents".to_string(), json!(i64::MIN)),
        ]),
        tag_ids: Vec::new(),
    };
    let error = batch_create_postgres_bills(pool, user_id, &[invalid_destination_amount])
        .await
        .expect_err("i64::MIN destination amount must fail the batch");
    assert!(
        error
            .to_string()
            .contains("invalid bill destination_amount_cents"),
        "unexpected error: {error}"
    );

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM bills WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(count, 0, "extreme amounts must not write partial rows");

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn create_bill_rejects_invalid_account_and_category_identity() -> Result<(), Box<dyn Error>> {
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_invalid_identity_contract").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-invalid-identity-contract").await?;
    let account_id = insert_account(pool, user_id, "现金钱包").await?;
    let income_category_id =
        insert_category_with_type(pool, user_id, "工资", "income", "收入/工资").await?;

    let invalid_source = create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: serde_json::Map::from_iter([
                ("date".to_string(), json!("2026-05-01 09:00:00")),
                ("type".to_string(), json!("支出")),
                ("amount_cents".to_string(), json!(1234)),
                ("source_account_id".to_string(), json!(9_999_999_i64)),
                ("counterparty".to_string(), json!("无效账户")),
                ("description".to_string(), json!("must fail")),
            ]),
            tag_ids: Vec::new(),
        },
    )
    .await
    .expect_err("invalid source account is rejected");
    assert!(
        invalid_source
            .to_string()
            .contains("source_account_id not found"),
        "unexpected error: {invalid_source}"
    );

    let same_transfer_accounts = create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: serde_json::Map::from_iter([
                ("date".to_string(), json!("2026-05-01 10:00:00")),
                ("type".to_string(), json!("转账")),
                ("amount_cents".to_string(), json!(1234)),
                ("source_account_id".to_string(), json!(account_id)),
                ("destination_account_id".to_string(), json!(account_id)),
                ("counterparty".to_string(), json!("同账户转账")),
                ("description".to_string(), json!("must fail")),
            ]),
            tag_ids: Vec::new(),
        },
    )
    .await
    .expect_err("same transfer accounts are rejected");
    assert!(
        same_transfer_accounts
            .to_string()
            .contains("source and destination accounts must differ"),
        "unexpected error: {same_transfer_accounts}"
    );

    let category_mismatch = create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: serde_json::Map::from_iter([
                ("date".to_string(), json!("2026-05-01 11:00:00")),
                ("type".to_string(), json!("支出")),
                ("amount_cents".to_string(), json!(1234)),
                ("source_account_id".to_string(), json!(account_id)),
                ("category_id".to_string(), json!(income_category_id)),
                ("counterparty".to_string(), json!("分类类型错误")),
                ("description".to_string(), json!("must fail")),
            ]),
            tag_ids: Vec::new(),
        },
    )
    .await
    .expect_err("category type mismatch is rejected");
    assert!(
        category_mismatch
            .to_string()
            .contains("category type mismatch"),
        "unexpected error: {category_mismatch}"
    );

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM bills WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(count, 0);

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn create_bill_drops_destination_account_for_non_transfer_types() -> Result<(), Box<dyn Error>>
{
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_non_transfer_destination_contract")
            .await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-non-transfer-destination-contract").await?;
    let other_user_id = insert_user(pool, "bill-non-transfer-destination-other").await?;
    let account_id = insert_account(pool, user_id, "现金钱包").await?;
    let other_account_id = insert_account(pool, other_user_id, "别人账户").await?;
    let category_id = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;

    let bill_id = create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: serde_json::Map::from_iter([
                ("date".to_string(), json!("2026-05-01 12:00:00")),
                ("type".to_string(), json!("支出")),
                ("amount_cents".to_string(), json!(1234)),
                ("source_account_id".to_string(), json!(account_id)),
                (
                    "destination_account_id".to_string(),
                    json!(other_account_id),
                ),
                ("destinationAccountId".to_string(), json!(other_account_id)),
                ("category_id".to_string(), json!(category_id)),
                ("counterparty".to_string(), json!("普通支出")),
                (
                    "description".to_string(),
                    json!("destination account must be dropped"),
                ),
            ]),
            tag_ids: Vec::new(),
        },
    )
    .await?;

    let row = sqlx::query(
        "SELECT transfer_target_account_id, standard_payload FROM bills WHERE id = $1 AND user_id = $2",
    )
    .bind(bill_id)
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let transfer_target_account_id: Option<i64> = row.try_get("transfer_target_account_id")?;
    let standard_payload: Value = row.try_get("standard_payload")?;
    assert_eq!(transfer_target_account_id, None);
    assert!(standard_payload.get("destination_account_id").is_none());
    assert!(standard_payload.get("destinationAccountId").is_none());

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_bill_updates_keep_account_balance_equal_to_committed_bill(
) -> Result<(), Box<dyn Error>> {
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_concurrent_update_update").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-concurrent-update-update").await?;
    let account_id = insert_account(pool, user_id, "并发钱包").await?;
    let category_id = insert_category(pool, user_id, "并发支出", "支出/并发支出").await?;
    let bill_id = create_postgres_bill(
        pool,
        user_id,
        &expense_bill_draft(account_id, category_id, 1_000, "update-update"),
    )
    .await?;

    let mut blocker = pool.begin().await?;
    sqlx::query("SELECT id FROM bills WHERE id=$1 FOR UPDATE")
        .bind(bill_id)
        .fetch_one(&mut *blocker)
        .await?;
    let first = spawn_bill_update(pool.clone(), user_id, bill_id, 1_500);
    let second = spawn_bill_update(pool.clone(), user_id, bill_id, 2_200);
    wait_for_bill_lock_waiters(pool, 2).await?;
    blocker.commit().await?;
    assert!(first.await??, "first update must commit exactly once");
    assert!(second.await??, "second update must commit exactly once");

    assert_balance_matches_authoritative_bills(pool, user_id, account_id).await?;
    let version: i64 = sqlx::query_scalar("SELECT version FROM bills WHERE id=$1")
        .bind(bill_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(
        version, 3,
        "two serialized updates each advance one version"
    );

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_bill_update_and_delete_leave_no_balance_residue() -> Result<(), Box<dyn Error>>
{
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_concurrent_update_delete").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-concurrent-update-delete").await?;
    let account_id = insert_account(pool, user_id, "并发删除钱包").await?;
    let category_id = insert_category(pool, user_id, "并发删除", "支出/并发删除").await?;
    let bill_id = create_postgres_bill(
        pool,
        user_id,
        &expense_bill_draft(account_id, category_id, 1_000, "update-delete"),
    )
    .await?;

    let mut blocker = pool.begin().await?;
    sqlx::query("SELECT id FROM bills WHERE id=$1 FOR UPDATE")
        .bind(bill_id)
        .fetch_one(&mut *blocker)
        .await?;
    let update = spawn_bill_update(pool.clone(), user_id, bill_id, 2_500);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let delete_pool = pool.clone();
    let delete =
        tokio::spawn(async move { delete_postgres_bill(&delete_pool, user_id, bill_id).await });
    wait_for_bill_lock_waiters(pool, 2).await?;
    blocker.commit().await?;
    let _update_committed = update.await??;
    assert!(delete.await??, "delete must commit once");

    assert!(get_postgres_bill_by_id(pool, user_id, bill_id)
        .await?
        .is_none());
    assert_eq!(account_balance_cents(pool, account_id).await?, 0);

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_batch_and_single_update_preserve_authoritative_balance_sum(
) -> Result<(), Box<dyn Error>> {
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_concurrent_batch_single").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-concurrent-batch-single").await?;
    let account_id = insert_account(pool, user_id, "批量并发钱包").await?;
    let category_id = insert_category(pool, user_id, "批量并发", "支出/批量并发").await?;
    let first_bill_id = create_postgres_bill(
        pool,
        user_id,
        &expense_bill_draft(account_id, category_id, 1_000, "batch-first"),
    )
    .await?;
    let second_bill_id = create_postgres_bill(
        pool,
        user_id,
        &expense_bill_draft(account_id, category_id, 2_000, "batch-second"),
    )
    .await?;

    let mut blocker = pool.begin().await?;
    sqlx::query("SELECT id FROM bills WHERE id=$1 FOR UPDATE")
        .bind(first_bill_id)
        .fetch_one(&mut *blocker)
        .await?;
    let batch_pool = pool.clone();
    let batch = tokio::spawn(async move {
        batch_update_postgres_bills(
            &batch_pool,
            user_id,
            &[first_bill_id, second_bill_id],
            &serde_json::Map::from_iter([("amount_cents".to_string(), json!(3_000))]),
        )
        .await
    });
    let single = spawn_bill_update(pool.clone(), user_id, first_bill_id, 4_500);
    wait_for_bill_lock_waiters(pool, 2).await?;
    blocker.commit().await?;
    let batch_result = batch.await??;
    assert_eq!(batch_result.success_count, 2);
    assert!(single.await??, "single update must commit once");

    assert_balance_matches_authoritative_bills(pool, user_id, account_id).await?;

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_reverse_transfer_updates_use_one_account_lock_order(
) -> Result<(), Box<dyn Error>> {
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_reverse_transfer_accounts").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-reverse-transfer-accounts").await?;
    let account_a = insert_account(pool, user_id, "反向账户 A").await?;
    let account_b = insert_account(pool, user_id, "反向账户 B").await?;
    let category_a =
        insert_category_with_type(pool, user_id, "反向转账 A", "transfer", "转账/反向 A").await?;
    let category_b =
        insert_category_with_type(pool, user_id, "反向转账 B", "transfer", "转账/反向 B").await?;
    let bill_ab = create_postgres_bill(
        pool,
        user_id,
        &transfer_bill_draft(account_a, account_b, category_a, 1_000, "A-to-B"),
    )
    .await?;
    let bill_ba = create_postgres_bill(
        pool,
        user_id,
        &transfer_bill_draft(account_b, account_a, category_b, 2_000, "B-to-A"),
    )
    .await?;

    let mut blocker = pool.begin().await?;
    sqlx::query("SELECT id FROM accounts WHERE id IN ($1, $2) ORDER BY id FOR UPDATE")
        .bind(account_a)
        .bind(account_b)
        .fetch_all(&mut *blocker)
        .await?;
    let update_ab = spawn_bill_update_fields(
        pool.clone(),
        user_id,
        bill_ab,
        serde_json::Map::from_iter([
            ("source_account_id".to_string(), json!(account_b)),
            ("destination_account_id".to_string(), json!(account_a)),
        ]),
    );
    let update_ba = spawn_bill_update_fields(
        pool.clone(),
        user_id,
        bill_ba,
        serde_json::Map::from_iter([
            ("source_account_id".to_string(), json!(account_a)),
            ("destination_account_id".to_string(), json!(account_b)),
        ]),
    );
    wait_for_relation_lock_waiters(pool, "accounts", 2).await?;
    blocker.commit().await?;

    let (update_ab, update_ba) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(update_ab, update_ba)
    })
    .await
    .map_err(|_| "reverse transfer updates exceeded the bounded lock deadline")?;
    let update_ab = update_ab?;
    let update_ba = update_ba?;
    assert!(
        matches!(update_ab, Ok(true)) && matches!(update_ba, Ok(true)),
        "reverse transfer updates must both serialize without a deadlock: {update_ab:?}, {update_ba:?}"
    );
    assert_balance_matches_transfer_bills(pool, user_id, account_a).await?;
    assert_balance_matches_transfer_bills(pool, user_id, account_b).await?;

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_reverse_category_updates_use_one_category_lock_order(
) -> Result<(), Box<dyn Error>> {
    let Some(test_db) =
        postgres_test_support::isolated_postgres_database("bill_reverse_categories").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-reverse-categories").await?;
    let account_a = insert_account(pool, user_id, "分类账户 A").await?;
    let account_b = insert_account(pool, user_id, "分类账户 B").await?;
    let category_x = insert_category(pool, user_id, "分类 X", "支出/分类 X").await?;
    let category_y = insert_category(pool, user_id, "分类 Y", "支出/分类 Y").await?;
    let bill_x = create_postgres_bill(
        pool,
        user_id,
        &expense_bill_draft(account_a, category_x, 1_100, "category-X"),
    )
    .await?;
    let bill_y = create_postgres_bill(
        pool,
        user_id,
        &expense_bill_draft(account_b, category_y, 2_200, "category-Y"),
    )
    .await?;

    let mut blocker = pool.begin().await?;
    sqlx::query("SELECT id FROM categories WHERE id IN ($1, $2) ORDER BY id FOR UPDATE")
        .bind(category_x)
        .bind(category_y)
        .fetch_all(&mut *blocker)
        .await?;
    let update_x = spawn_bill_update_fields(
        pool.clone(),
        user_id,
        bill_x,
        serde_json::Map::from_iter([("category_id".to_string(), json!(category_y))]),
    );
    let update_y = spawn_bill_update_fields(
        pool.clone(),
        user_id,
        bill_y,
        serde_json::Map::from_iter([("category_id".to_string(), json!(category_x))]),
    );
    wait_for_relation_lock_waiters(pool, "categories", 2).await?;
    blocker.commit().await?;

    let (update_x, update_y) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(update_x, update_y)
    })
    .await
    .map_err(|_| "reverse category updates exceeded the bounded lock deadline")?;
    let update_x = update_x?;
    let update_y = update_y?;
    assert!(
        matches!(update_x, Ok(true)) && matches!(update_y, Ok(true)),
        "reverse category updates must both serialize without a deadlock: {update_x:?}, {update_y:?}"
    );
    assert_balance_matches_authoritative_bills(pool, user_id, account_a).await?;
    assert_balance_matches_authoritative_bills(pool, user_id, account_b).await?;

    test_db.cleanup().await?;
    Ok(())
}

fn spawn_bill_update(
    pool: PostgresPool,
    user_id: i64,
    bill_id: i64,
    amount_cents: i64,
) -> tokio::task::JoinHandle<bill_analyser_db::DbResult<bool>> {
    spawn_bill_update_fields(
        pool,
        user_id,
        bill_id,
        serde_json::Map::from_iter([("amount_cents".to_string(), json!(amount_cents))]),
    )
}

fn spawn_bill_update_fields(
    pool: PostgresPool,
    user_id: i64,
    bill_id: i64,
    fields: serde_json::Map<String, Value>,
) -> tokio::task::JoinHandle<bill_analyser_db::DbResult<bool>> {
    tokio::spawn(async move {
        update_postgres_bill(
            &pool,
            user_id,
            bill_id,
            &BillUpdateDraft {
                fields,
                tag_ids: None,
            },
        )
        .await
    })
}

async fn wait_for_bill_lock_waiters(
    pool: &PostgresPool,
    expected: i64,
) -> Result<(), Box<dyn Error>> {
    for _ in 0..100 {
        let waiting: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*)::BIGINT
            FROM pg_stat_activity
            WHERE datname = current_database()
              AND wait_event_type = 'Lock'
              AND query ILIKE '%bills%'
            "#,
        )
        .fetch_one(pool)
        .await?;
        if waiting >= expected {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Err(format!("timed out waiting for {expected} blocked bill mutations").into())
}

async fn wait_for_relation_lock_waiters(
    pool: &PostgresPool,
    relation_name: &str,
    expected: i64,
) -> Result<(), Box<dyn Error>> {
    let query_pattern = format!("%{relation_name}%");
    for _ in 0..100 {
        let waiting: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*)::BIGINT
            FROM pg_stat_activity
            WHERE datname = current_database()
              AND pid <> pg_backend_pid()
              AND wait_event_type = 'Lock'
              AND query ILIKE $1
            "#,
        )
        .bind(&query_pattern)
        .fetch_one(pool)
        .await?;
        if waiting >= expected {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Err(format!("timed out waiting for {expected} blocked {relation_name} mutations").into())
}

fn expense_bill_draft(
    account_id: i64,
    category_id: i64,
    amount_cents: i64,
    description: &str,
) -> BillCreateDraft {
    BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".to_string(), json!("2026-07-14 12:00:00")),
            ("type".to_string(), json!("支出")),
            ("amount_cents".to_string(), json!(amount_cents)),
            ("source_account_id".to_string(), json!(account_id)),
            ("category_id".to_string(), json!(category_id)),
            ("counterparty".to_string(), json!("并发测试商户")),
            ("description".to_string(), json!(description)),
            ("payment_method".to_string(), json!("现金")),
        ]),
        tag_ids: Vec::new(),
    }
}

fn transfer_bill_draft(
    source_account_id: i64,
    destination_account_id: i64,
    category_id: i64,
    amount_cents: i64,
    description: &str,
) -> BillCreateDraft {
    BillCreateDraft {
        fields: serde_json::Map::from_iter([
            ("date".to_string(), json!("2026-07-14 12:00:00")),
            ("type".to_string(), json!("转账")),
            ("amount_cents".to_string(), json!(amount_cents)),
            ("destination_amount_cents".to_string(), json!(amount_cents)),
            ("source_account_id".to_string(), json!(source_account_id)),
            (
                "destination_account_id".to_string(),
                json!(destination_account_id),
            ),
            ("category_id".to_string(), json!(category_id)),
            ("counterparty".to_string(), json!("反向转账测试")),
            ("description".to_string(), json!(description)),
            ("payment_method".to_string(), json!("内部转账")),
        ]),
        tag_ids: Vec::new(),
    }
}

async fn account_balance_cents(
    pool: &PostgresPool,
    account_id: i64,
) -> Result<i64, Box<dyn Error>> {
    Ok(
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id=$1")
            .bind(account_id)
            .fetch_one(pool)
            .await?,
    )
}

async fn assert_balance_matches_authoritative_bills(
    pool: &PostgresPool,
    user_id: i64,
    account_id: i64,
) -> Result<(), Box<dyn Error>> {
    let expected: i64 = sqlx::query_scalar(
        "SELECT -COALESCE(SUM(amount_cents), 0)::BIGINT FROM bills WHERE user_id=$1 AND source_account_id=$2 AND is_deleted=false",
    )
    .bind(user_id)
    .bind(account_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(account_balance_cents(pool, account_id).await?, expected);
    Ok(())
}

async fn assert_balance_matches_transfer_bills(
    pool: &PostgresPool,
    user_id: i64,
    account_id: i64,
) -> Result<(), Box<dyn Error>> {
    let expected: i64 = sqlx::query_scalar(
        r#"
        SELECT COALESCE(SUM(
            CASE WHEN source_account_id = $2 THEN -amount_cents ELSE 0 END
            + CASE WHEN transfer_target_account_id = $2 THEN
                COALESCE((standard_payload->>'destination_amount_cents')::BIGINT, amount_cents)
              ELSE 0 END
        ), 0)::BIGINT
        FROM bills
        WHERE user_id = $1 AND is_deleted = false
        "#,
    )
    .bind(user_id)
    .bind(account_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(account_balance_cents(pool, account_id).await?, expected);
    Ok(())
}

struct BillsFixture {
    user_id: i64,
    other_user_id: i64,
    wallet_account_id: i64,
    bank_account_id: i64,
    coffee_category_id: i64,
    coffee_tag_id: i64,
    older_bill_id: i64,
    coffee_bill_id: i64,
    transfer_bill_id: i64,
    deleted_bill_id: i64,
    other_user_bill_id: i64,
}

async fn seed_bills_fixture(pool: &PostgresPool) -> Result<BillsFixture, Box<dyn Error>> {
    let user_id = insert_user(pool, "bills-contract").await?;
    let other_user_id = insert_user(pool, "bills-contract-other").await?;
    let wallet_account_id = insert_account(pool, user_id, "现金钱包").await?;
    let bank_account_id = insert_account(pool, user_id, "银行卡").await?;
    let coffee_category_id = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;
    let transfer_category_id = insert_category(pool, user_id, "转账", "转账").await?;
    let coffee_tag_id = insert_tag(pool, user_id, "咖啡标签").await?;

    let older_bill_id = insert_bill(
        pool,
        user_id,
        "2026-04-01T09:00:00Z",
        "expense",
        "expense",
        5000,
        wallet_account_id,
        None,
        coffee_category_id,
        "Older Cafe",
        "旧咖啡",
        json!({"main_category": "餐饮", "sub_category": "咖啡"}),
        false,
    )
    .await?;
    let coffee_bill_id = insert_bill(
        pool,
        user_id,
        "2026-04-02T09:00:00Z",
        "expense",
        "expense",
        12345,
        wallet_account_id,
        None,
        coffee_category_id,
        "Cafe Contract",
        "B007 咖啡账单",
        json!({"main_category": "餐饮", "sub_category": "咖啡"}),
        false,
    )
    .await?;
    link_tag(pool, user_id, coffee_bill_id, coffee_tag_id).await?;
    let transfer_bill_id = insert_bill(
        pool,
        user_id,
        "2026-04-03T09:00:00Z",
        "expense",
        "transfer",
        20000,
        wallet_account_id,
        Some(bank_account_id),
        transfer_category_id,
        "Bank Transfer",
        "内部转账",
        json!({"destination_amount_cents": 20150}),
        false,
    )
    .await?;
    let deleted_bill_id = insert_bill(
        pool,
        user_id,
        "2026-04-04T09:00:00Z",
        "expense",
        "expense",
        99999,
        wallet_account_id,
        None,
        coffee_category_id,
        "Deleted Cafe",
        "已删除",
        json!({}),
        true,
    )
    .await?;
    let other_account_id = insert_account(pool, other_user_id, "其他钱包").await?;
    let other_category_id = insert_category(pool, other_user_id, "其他", "其他").await?;
    let other_user_bill_id = insert_bill(
        pool,
        other_user_id,
        "2026-04-05T09:00:00Z",
        "expense",
        "expense",
        100,
        other_account_id,
        None,
        other_category_id,
        "Other",
        "其他用户",
        json!({}),
        false,
    )
    .await?;

    assert!(older_bill_id > 0);

    Ok(BillsFixture {
        user_id,
        other_user_id,
        wallet_account_id,
        bank_account_id,
        coffee_category_id,
        coffee_tag_id,
        older_bill_id,
        coffee_bill_id,
        transfer_bill_id,
        deleted_bill_id,
        other_user_bill_id,
    })
}

async fn seed_bills_fixture_with_timestamp_ties(
    pool: &PostgresPool,
) -> Result<(BillsFixture, Vec<i64>), Box<dyn Error>> {
    let fixture = seed_bills_fixture(pool).await?;
    // These newer IDs tie with the coffee bill, but precede the transfer in occurred_at.
    // The tie therefore straddles the old 500-row page boundary.
    let mut tied_ids = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, category_id, source_hash, standard_payload
        )
        SELECT $1, TIMESTAMPTZ '2026-04-02T09:00:00Z', 'expense', 'expense', 10101,
               $2, $2, $3, 'bills-export-fixture-' || n,
               jsonb_build_object('main_category', '历史餐饮')
        FROM generate_series(1, 501) AS ties(n)
        RETURNING id
        "#,
    )
    .bind(fixture.user_id)
    .bind(fixture.wallet_account_id)
    .bind(fixture.coffee_category_id)
    .fetch_all(pool)
    .await?;
    assert_eq!(tied_ids.len(), 501);
    tied_ids.sort_unstable_by(|left, right| right.cmp(left));
    let expected_ids = [fixture.transfer_bill_id]
        .into_iter()
        .chain(tied_ids)
        .chain([fixture.coffee_bill_id, fixture.older_bill_id])
        .collect::<Vec<_>>();
    Ok((fixture, expected_ids))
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
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        "INSERT INTO accounts (user_id, name, account_type, currency, balance_cents, metadata) VALUES ($1, $2, 'cash', 'CNY', 0, jsonb_build_object('initial_balance_cents',0)) RETURNING id",
    )
    .bind(user_id)
    .bind(name)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

async fn insert_category(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
    path: &str,
) -> Result<i64, Box<dyn Error>> {
    insert_category_with_type(pool, user_id, name, "expense", path).await
}

async fn insert_category_with_type(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
    category_type: &str,
    path: &str,
) -> Result<i64, Box<dyn Error>> {
    Ok(
        sqlx::query("INSERT INTO categories (user_id, name, category_type, path) VALUES ($1, $2, $3, $4) RETURNING id")
            .bind(user_id)
            .bind(name)
            .bind(category_type)
            .bind(path)
            .fetch_one(pool)
            .await?
            .try_get("id")?,
    )
}

async fn insert_tag(pool: &PostgresPool, user_id: i64, name: &str) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        "INSERT INTO tags (user_id, name, color, metadata) VALUES ($1, $2, '#663300', $3) RETURNING id",
    )
    .bind(user_id)
    .bind(name)
    .bind(json!({"icon": "coffee"}))
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

async fn link_tag(
    pool: &PostgresPool,
    user_id: i64,
    bill_id: i64,
    tag_id: i64,
) -> Result<(), Box<dyn Error>> {
    sqlx::query("INSERT INTO bill_tags (user_id, bill_id, tag_id) VALUES ($1, $2, $3)")
        .bind(user_id)
        .bind(bill_id)
        .bind(tag_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_bill(
    pool: &PostgresPool,
    user_id: i64,
    occurred_at: &str,
    direction: &str,
    transaction_type: &str,
    amount_cents: i64,
    account_id: i64,
    target_account_id: Option<i64>,
    category_id: i64,
    merchant: &str,
    description: &str,
    standard_payload: Value,
    is_deleted: bool,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, target_account_id, transfer_target_account_id,
            category_id, merchant, payment_method, description, source_hash, standard_payload,
            is_deleted
        )
        VALUES ($1, $2::timestamptz, $3, $4, $5, $6, $6, $7, $7, $8, $9, '现金', $10, $11, $12, $13)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(occurred_at)
    .bind(direction)
    .bind(transaction_type)
    .bind(amount_cents)
    .bind(account_id)
    .bind(target_account_id)
    .bind(category_id)
    .bind(merchant)
    .bind(description)
    .bind(format!("bills-{user_id}-{merchant}-{amount_cents}"))
    .bind(standard_payload)
    .bind(is_deleted)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

#[tokio::test]
async fn transfer_create_and_update_default_destination_amount_preserve_account_balances(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("bills_transfer_dest_default").await?;
    let pool = &db.pool;
    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, password_hash) VALUES ('dest_default_user', 'hash') RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    let src_id = insert_account(pool, user_id, "源账户").await?;
    let dst_id = insert_account(pool, user_id, "目标账户").await?;

    // 1. Creating a transfer without destination_amount_cents credits destination +amount_cents.
    let mut transfer_fields = serde_json::Map::new();
    transfer_fields.insert("date".to_string(), json!("2026-04-06 10:00:00"));
    transfer_fields.insert("type".to_string(), json!("transfer"));
    transfer_fields.insert("amount_cents".to_string(), json!(15_000));
    transfer_fields.insert("source_account_id".to_string(), json!(src_id));
    transfer_fields.insert("destination_account_id".to_string(), json!(dst_id));
    let transfer_id = create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: transfer_fields,
            tag_ids: Vec::new(),
        },
    )
    .await?;
    let src_bal: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
        .bind(src_id)
        .fetch_one(pool)
        .await?;
    let dst_bal: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
        .bind(dst_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(src_bal, -15_000);
    assert_eq!(dst_bal, 15_000);
    let stored = get_postgres_bill_by_id(pool, user_id, transfer_id)
        .await?
        .expect("created transfer");
    assert_eq!(stored["destination_amount_cents"], 15_000);

    // 2. Updating amount_cents on a same-amount transfer keeps destination_amount_cents synced.
    let mut amount_patch = serde_json::Map::new();
    amount_patch.insert("amount_cents".to_string(), json!(20_000));
    assert!(
        update_postgres_bill(
            pool,
            user_id,
            transfer_id,
            &BillUpdateDraft {
                fields: amount_patch,
                tag_ids: None,
            },
        )
        .await?
    );
    let src_bal: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
        .bind(src_id)
        .fetch_one(pool)
        .await?;
    let dst_bal: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
        .bind(dst_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(src_bal, -20_000);
    assert_eq!(dst_bal, 20_000);

    // 3. Converting back to expense resets destination_amount_cents to 0 and reverses dst credit.
    let mut to_expense = serde_json::Map::new();
    to_expense.insert("type".to_string(), json!("expense"));
    assert!(
        update_postgres_bill(
            pool,
            user_id,
            transfer_id,
            &BillUpdateDraft {
                fields: to_expense,
                tag_ids: None,
            },
        )
        .await?
    );
    let dst_bal: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
        .bind(dst_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(dst_bal, 0);

    // 4. Converting an expense (with stored destination_amount_cents=0) to investment credits dst.
    let mut to_investment = serde_json::Map::new();
    to_investment.insert("type".to_string(), json!("investment"));
    to_investment.insert("destination_account_id".to_string(), json!(dst_id));
    assert!(
        update_postgres_bill(
            pool,
            user_id,
            transfer_id,
            &BillUpdateDraft {
                fields: to_investment,
                tag_ids: None,
            },
        )
        .await?
    );
    let dst_bal: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
        .bind(dst_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(dst_bal, 20_000);

    // 5. Explicit cross-currency destination_amount_cents is preserved when amount_cents changes.
    let mut fx_patch = serde_json::Map::new();
    fx_patch.insert("destination_amount_cents".to_string(), json!(2_800));
    assert!(
        update_postgres_bill(
            pool,
            user_id,
            transfer_id,
            &BillUpdateDraft {
                fields: fx_patch,
                tag_ids: None,
            },
        )
        .await?
    );
    let mut fx_amount_patch = serde_json::Map::new();
    fx_amount_patch.insert("amount_cents".to_string(), json!(21_000));
    assert!(
        update_postgres_bill(
            pool,
            user_id,
            transfer_id,
            &BillUpdateDraft {
                fields: fx_amount_patch,
                tag_ids: None,
            },
        )
        .await?
    );
    let dst_bal: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
        .bind(dst_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(dst_bal, 2_800);

    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn cross_currency_omitted_or_zero_destination_is_rejected_and_legacy_zero_delete_reverses_safely(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres_database("bills_fx_dest_guard").await?;
    let pool = &db.pool;
    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, password_hash) VALUES ('bills_fx_guard', 'hash') RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    let cny_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id, name, currency) VALUES ($1, '人民币户', 'CNY') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let cny_dst: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id, name, currency) VALUES ($1, '人民币证券', 'CNY') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let usd_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id, name, currency) VALUES ($1, '美元户', 'USD') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    // 1) Cross-currency transfer omitting destination_amount_cents OR setting explicit 0 is rejected.
    for dest_val in [None, Some(json!(0))] {
        let mut fields = serde_json::Map::new();
        fields.insert("date".to_string(), json!("2026-06-30 10:00:00"));
        fields.insert("type".to_string(), json!("转账"));
        fields.insert("amount_cents".to_string(), json!(-10_000));
        fields.insert("source_account_id".to_string(), json!(cny_id));
        fields.insert("destination_account_id".to_string(), json!(usd_id));
        if let Some(val) = dest_val {
            fields.insert("destination_amount_cents".to_string(), val);
        }
        let err = create_postgres_bill(
            pool,
            user_id,
            &BillCreateDraft {
                fields,
                tag_ids: Vec::new(),
            },
        )
        .await
        .expect_err("cross-currency without explicit positive destination must fail");
        assert!(err.to_string().contains("cross-currency"), "err={err}");
    }

    // 2) Cross-currency transfer where explicit USD destination happens to equal CNY amount (10_000 == 10_000)
    //    does NOT get overwritten when amount_cents is later edited without destination_amount_cents.
    let mut fx_fields = serde_json::Map::new();
    fx_fields.insert("date".to_string(), json!("2026-06-30 11:00:00"));
    fx_fields.insert("type".to_string(), json!("transfer"));
    fx_fields.insert("amount_cents".to_string(), json!(-10_000));
    fx_fields.insert("destination_amount_cents".to_string(), json!(10_000));
    fx_fields.insert("source_account_id".to_string(), json!(cny_id));
    fx_fields.insert("destination_account_id".to_string(), json!(usd_id));
    let fx_id = create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: fx_fields,
            tag_ids: Vec::new(),
        },
    )
    .await?;
    let mut amt_edit = serde_json::Map::new();
    amt_edit.insert("amount_cents".to_string(), json!(-12_500));
    assert!(
        update_postgres_bill(
            pool,
            user_id,
            fx_id,
            &BillUpdateDraft {
                fields: amt_edit,
                tag_ids: None
            }
        )
        .await?
    );
    let (cny_bal, usd_bal): (i64, i64) = (
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(cny_id)
            .fetch_one(pool)
            .await?,
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(usd_id)
            .fetch_one(pool)
            .await?,
    );
    assert_eq!((cny_bal, usd_bal), (-12_500, 10_000));

    // 3) Same-currency new transfer with explicit 0 normalizes to amount_cents (consistent with investment).
    let mut same_zero = serde_json::Map::new();
    same_zero.insert("date".to_string(), json!("2026-06-30 12:00:00"));
    same_zero.insert("type".to_string(), json!("转账"));
    same_zero.insert("amount_cents".to_string(), json!(-5_000));
    same_zero.insert("destination_amount_cents".to_string(), json!(0));
    same_zero.insert("source_account_id".to_string(), json!(cny_id));
    same_zero.insert("destination_account_id".to_string(), json!(cny_dst));
    create_postgres_bill(
        pool,
        user_id,
        &BillCreateDraft {
            fields: same_zero,
            tag_ids: Vec::new(),
        },
    )
    .await?;
    let cny_dst_bal: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
        .bind(cny_dst)
        .fetch_one(pool)
        .await?;
    assert_eq!(cny_dst_bal, 5_000);

    // 4) Legacy stored bill with destination_amount_cents=0 reverses -0 on delete without corrupting dst.
    let legacy_id: i64 = sqlx::query_scalar(
        "INSERT INTO bills (user_id, occurred_at, amount_cents, direction, transaction_type, account_id, source_account_id, target_account_id, transfer_target_account_id, standard_payload) VALUES ($1, '2026-06-30T13:00:00Z', 4000, 'expense', 'transfer', $2, $2, $3, $3, '{\"date\":\"2026-06-30 13:00:00\",\"type\":\"转账\",\"amount_cents\":-4000,\"destination_amount_cents\":0}') RETURNING id",
    )
    .bind(user_id).bind(cny_id).bind(cny_dst).fetch_one(pool).await?;
    sqlx::query("UPDATE accounts SET balance_cents = balance_cents - 4000 WHERE id = $1")
        .bind(cny_id)
        .execute(pool)
        .await?;
    // 4a) Metadata-only (description), tag-only, cross-currency category-only, and mixed batch updates
    //     on legacy destination_amount_cents=0 rows must preserve stored 0 (never credit or reject).
    let legacy_fx_id: i64 = sqlx::query_scalar(
        "INSERT INTO bills (user_id, occurred_at, amount_cents, direction, transaction_type, account_id, source_account_id, target_account_id, transfer_target_account_id, standard_payload) VALUES ($1, '2026-06-30T13:30:00Z', 3000, 'expense', 'transfer', $2, $2, $3, $3, '{\"date\":\"2026-06-30 13:30:00\",\"type\":\"转账\",\"amount_cents\":-3000,\"destination_amount_cents\":0}') RETURNING id",
    )
    .bind(user_id).bind(cny_id).bind(usd_id).fetch_one(pool).await?;
    let transfer_cat: i64 = sqlx::query_scalar(
        "INSERT INTO categories (user_id, name, category_type, path) VALUES ($1, '迁移转账', 'transfer', '转账/迁移转账') RETURNING id",
    )
    .bind(user_id).fetch_one(pool).await?;
    let tag_id: i64 = sqlx::query_scalar(
        "INSERT INTO tags (user_id, name, color, metadata) VALUES ($1, '历史校验', '#336699', '{}'::jsonb) RETURNING id",
    )
    .bind(user_id).fetch_one(pool).await?;

    assert!(
        update_postgres_bill(
            pool,
            user_id,
            legacy_id,
            &BillUpdateDraft {
                fields: serde_json::Map::from_iter([(
                    "description".to_string(),
                    json!("仅改备注")
                )]),
                tag_ids: None,
            },
        )
        .await?
    );
    assert!(
        update_postgres_bill(
            pool,
            user_id,
            legacy_id,
            &BillUpdateDraft {
                fields: serde_json::Map::new(),
                tag_ids: Some(vec![tag_id]),
            },
        )
        .await?
    );
    assert!(
        update_postgres_bill(
            pool,
            user_id,
            legacy_fx_id,
            &BillUpdateDraft {
                fields: serde_json::Map::from_iter([(
                    "category_id".to_string(),
                    json!(transfer_cat)
                )]),
                tag_ids: None,
            },
        )
        .await?
    );
    let batch_res = batch_update_postgres_bills(
        pool,
        user_id,
        &[legacy_id, legacy_fx_id],
        &serde_json::Map::from_iter([("description".to_string(), json!("批量备注"))]),
    )
    .await?;
    assert_eq!(batch_res.success_count, 2);
    let (cny_dst_after_meta, usd_after_meta): (i64, i64) = (
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(cny_dst)
            .fetch_one(pool)
            .await?,
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(usd_id)
            .fetch_one(pool)
            .await?,
    );
    assert_eq!((cny_dst_after_meta, usd_after_meta), (5_000, 10_000));

    assert!(delete_postgres_bill(pool, user_id, legacy_id).await?);
    let cny_dst_after_del: i64 =
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(cny_dst)
            .fetch_one(pool)
            .await?;
    assert_eq!(
        cny_dst_after_del, 5_000,
        "deleting legacy zero-dest bill must reverse -0, not -4000"
    );

    db.cleanup().await?;
    Ok(())
}
