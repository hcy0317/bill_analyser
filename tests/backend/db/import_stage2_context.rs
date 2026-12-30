use std::{env, error::Error};

use bill_analyser_core::UserId;
use bill_analyser_db::{
    load_import_account_catalog_records, load_import_category_catalog_records,
    load_import_stage2_context, load_import_stage2_learning_lifecycle_views,
};
use serde_json::{json, Value};
use sqlx::Row;

mod postgres_test_support;

async fn strict_isolated_postgres_database(
    prefix: &str,
) -> Result<postgres_test_support::IsolatedPostgres, Box<dyn Error>> {
    if env::var_os("BILL_ANALYSER_TEST_POSTGRES_URL").is_none() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "BILL_ANALYSER_TEST_POSTGRES_URL is required for Stage 2 context tests",
        )
        .into());
    }
    postgres_test_support::isolated_postgres_database(prefix)
        .await?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for Stage 2 context tests",
            )
            .into()
        })
}

#[tokio::test]
async fn real_postgres_stage2_context_is_user_scoped_ordered_and_fresh_per_batch(
) -> Result<(), Box<dyn Error>> {
    let database = strict_isolated_postgres_database("import_stage2_context").await?;
    let first_user = insert_user(&database.pool, "stage2-first").await?;
    let second_user = insert_user(&database.pool, "stage2-second").await?;

    let expense_category: i64 = sqlx::query(
        "INSERT INTO categories (user_id,name,category_type,path,display_order) VALUES ($1,'餐饮','3','生活/餐饮',20) RETURNING id",
    )
    .bind(first_user)
    .fetch_one(&database.pool)
    .await?
    .try_get("id")?;
    let cash_transfer_category: i64 = sqlx::query(
        "INSERT INTO categories (user_id,name,category_type,path,display_order) VALUES ($1,'现金转账','4','转账/现金',10) RETURNING id",
    )
    .bind(first_user)
    .fetch_one(&database.pool)
    .await?
    .try_get("id")?;
    sqlx::query(
        "INSERT INTO categories (user_id,name,category_type,path,display_order,is_active) VALUES ($1,'停用分类','3','停用/分类',1,false)",
    )
    .bind(first_user)
    .execute(&database.pool)
    .await?;
    sqlx::query(
        "INSERT INTO categories (user_id,name,category_type,path,display_order) VALUES ($1,'他人分类','3','他人/分类',1)",
    )
    .bind(second_user)
    .execute(&database.pool)
    .await?;

    let account_id: i64 = sqlx::query(
        "INSERT INTO accounts (user_id,name,account_type,display_order) VALUES ($1,'工资卡','asset',2) RETURNING id",
    )
    .bind(first_user)
    .fetch_one(&database.pool)
    .await?
    .try_get("id")?;
    sqlx::query(
        "INSERT INTO accounts (user_id,name,account_type,display_order,is_active) VALUES ($1,'停用账户','asset',1,false)",
    )
    .bind(first_user)
    .execute(&database.pool)
    .await?;
    sqlx::query(
        "INSERT INTO accounts (user_id,name,account_type,display_order) VALUES ($1,'他人账户','asset',1)",
    )
    .bind(second_user)
    .execute(&database.pool)
    .await?;

    sqlx::query(
        "INSERT INTO category_rules (user_id,category_id,name,rule_expression,priority,enabled) VALUES ($1,$2,'餐饮规则',$3,4,true)",
    )
    .bind(first_user)
    .bind(expense_category)
    .bind(json!({"expression":"OR={餐厅}","regex_enabled":false}))
    .execute(&database.pool)
    .await?;
    sqlx::query(
        "INSERT INTO account_rules (user_id,account_id,name,rule_expression,regex_enabled,priority,enabled) VALUES ($1,$2,'工资卡规则',$3,false,5,true)",
    )
    .bind(first_user)
    .bind(account_id)
    .bind(json!({"expression":"OR={工资}","regex_enabled":true}))
    .execute(&database.pool)
    .await?;
    sqlx::query(
        "INSERT INTO import_learning_lifecycle (user_id,recommendation_key,recommendation_type,status,metadata) VALUES ($1,'stage2-learning','expense','accepted',$2)",
    )
    .bind(first_user)
    .bind(json!({"parser_id":"stage2-fixture"}))
    .execute(&database.pool)
    .await?;
    sqlx::query(
        "INSERT INTO transaction_templates (user_id,template_type,name,transaction_type,metadata,display_order) VALUES ($1,2,'月度订阅','3',$2,7)",
    )
    .bind(first_user)
    .bind(json!({"counterparty":"订阅商户"}))
    .execute(&database.pool)
    .await?;

    let catalog_categories =
        load_import_category_catalog_records(&database.pool, first_user).await?;
    assert_eq!(
        catalog_categories
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        vec!["现金转账", "餐饮"]
    );
    assert!(catalog_categories
        .iter()
        .all(|row| row.name != "停用分类" && row.name != "他人分类"));

    let catalog_accounts = load_import_account_catalog_records(&database.pool, first_user).await?;
    assert_eq!(catalog_accounts.len(), 1);
    assert_eq!(catalog_accounts[0].id, account_id);
    assert_eq!(catalog_accounts[0].name, "工资卡");

    let canonical_user = UserId::new(first_user as u64).expect("positive fixture user");
    let first = load_import_stage2_context(&database.pool, canonical_user).await?;
    assert_eq!(first.user_id, first_user);
    assert_eq!(
        first
            .categories
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        vec!["现金转账", "餐饮"]
    );
    assert_eq!(
        first.cash_transfer_category_id,
        Some(cash_transfer_category)
    );
    assert_eq!(first.accounts.len(), 1);
    assert_eq!(first.accounts[0].name, "工资卡");
    assert_eq!(first.category_rules.len(), 1);
    assert_eq!(first.account_rules.len(), 1);
    assert_eq!(first.account_rules[0].rule_expression, "OR={工资}");
    assert!(!first.account_rules[0].regex_enabled);
    assert_eq!(first.learning_rules.len(), 1);
    assert_eq!(first.recurring_templates.len(), 1);

    sqlx::query("UPDATE categories SET name='餐饮更新', path='生活/餐饮更新' WHERE id=$1")
        .bind(expense_category)
        .execute(&database.pool)
        .await?;
    let second = load_import_stage2_context(&database.pool, canonical_user).await?;
    assert_eq!(first.categories[1].name, "餐饮");
    assert_eq!(second.categories[1].name, "餐饮更新");
    assert!(second
        .categories
        .iter()
        .all(|row| !row.name.contains("他人") && !row.name.contains("停用")));

    database.cleanup().await
}

#[tokio::test]
async fn real_postgres_account_rule_tester_matches_stage2_not_display_expression(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_core::account_rules::{
        match_account_rules, AccountRuleMatchContext, ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    };
    use bill_analyser_db::taxonomy::postgres_reads::{
        get_postgres_account_rule, test_postgres_account_rule_match,
    };

    let database = strict_isolated_postgres_database("stage2_rule_parity").await?;
    let pool = &database.pool;
    let owner = insert_user(pool, "parity-owner").await?;
    let other = insert_user(pool, "parity-other").await?;
    let account: i64 = sqlx::query(
        "INSERT INTO accounts (user_id,name,account_type) VALUES ($1,'合成账户','asset') RETURNING id",
    ).bind(owner).fetch_one(pool).await?.try_get("id")?;
    let token = "合成月石";
    let expression = format!("OR={{{token}}}");
    let mut ids = Vec::new();
    // Insert raw JSON after migrations: the older shape must stay displayable, not executable.
    for (name, stored) in [
        ("现代规则", json!({"expression": expression})),
        (
            "历史规则",
            json!({"operator": "contains_any", "values": [token]}),
        ),
    ] {
        let id: i64 = sqlx::query(
            "INSERT INTO account_rules (user_id,account_id,name,rule_expression,regex_enabled,priority,enabled) VALUES ($1,$2,$3,$4,false,1,true) RETURNING id",
        ).bind(owner).bind(account).bind(name).bind(stored).fetch_one(pool).await?.try_get("id")?;
        let display = get_postgres_account_rule(pool, id, owner)
            .await?
            .expect("fixture rule");
        assert_eq!(
            display["rule_expression"].as_str(),
            Some(expression.as_str())
        );
        ids.push(id);
    }
    let [modern, legacy] = ids[..] else {
        unreachable!()
    };
    let context = AccountRuleMatchContext {
        payment_method: token.into(),
        ..Default::default()
    };
    let user = UserId::new(owner as u64).expect("positive fixture user");
    let stage2 = load_import_stage2_context(pool, user).await?;
    for (id, expected) in [(modern, true), (legacy, false)] {
        let candidate = stage2
            .account_rules
            .iter()
            .find(|r| r.rule_id == id)
            .expect("active candidate");
        let actual = match_account_rules(
            std::slice::from_ref(candidate),
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE,
        );
        assert_eq!(
            actual.as_ref().map(|m| (m.rule_id, m.account_id)),
            expected.then_some((id, account))
        );
        let tested = test_postgres_account_rule_match(
            pool,
            id,
            owner,
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE,
        )
        .await?;
        assert_eq!(
            tested, actual,
            "single-rule tester must use the Stage 2 candidate, not its display text"
        );
    }
    // Both filters are exercised separately on the known matching modern rule.
    sqlx::query("UPDATE account_rules SET enabled=false WHERE id=$1")
        .bind(modern)
        .execute(pool)
        .await?;
    assert!(test_postgres_account_rule_match(
        pool,
        modern,
        owner,
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE
    )
    .await?
    .is_none());
    sqlx::query("UPDATE account_rules SET enabled=true WHERE id=$1")
        .bind(modern)
        .execute(pool)
        .await?;
    for (id, requester) in [(modern, other), (-1, owner)] {
        assert!(test_postgres_account_rule_match(
            pool,
            id,
            requester,
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE
        )
        .await?
        .is_none());
    }
    sqlx::query("UPDATE accounts SET is_active=false WHERE id=$1")
        .bind(account)
        .execute(pool)
        .await?;
    assert!(test_postgres_account_rule_match(
        pool,
        modern,
        owner,
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE
    )
    .await?
    .is_none());
    database.cleanup().await
}

#[tokio::test]
async fn real_postgres_stage2_learning_lifecycles_are_loaded_in_one_user_scoped_batch(
) -> Result<(), Box<dyn Error>> {
    let database = strict_isolated_postgres_database("import_stage2_learning_batch").await?;
    let first_user = insert_user(&database.pool, "stage2-learning-first").await?;
    let second_user = insert_user(&database.pool, "stage2-learning-second").await?;

    for (key, status, accepted, rejected, auto_applied, auto_apply, suppressed) in [
        ("accepted-key", "accepted", 3, 0, 0, false, false),
        ("pending-key", "pending", 0, 0, 0, false, false),
        ("suppressed-key", "auto_applied", 4, 1, 2, true, true),
    ] {
        sqlx::query(
            r#"
            INSERT INTO import_learning_lifecycle (
                user_id, recommendation_key, recommendation_type, status,
                accepted_count, rejected_count, auto_applied_count,
                auto_apply_enabled, suppressed_until
            ) VALUES ($1,$2,'expense',$3,$4,$5,$6,$7,
                      CASE WHEN $8 THEN now() + interval '1 day' ELSE NULL END)
            "#,
        )
        .bind(first_user)
        .bind(key)
        .bind(status)
        .bind(accepted)
        .bind(rejected)
        .bind(auto_applied)
        .bind(auto_apply)
        .bind(suppressed)
        .execute(&database.pool)
        .await?;
    }
    sqlx::query(
        "INSERT INTO import_learning_lifecycle (user_id,recommendation_key,recommendation_type,status) VALUES ($1,'accepted-key','income','accepted')",
    )
    .bind(second_user)
    .execute(&database.pool)
    .await?;

    let user_id = UserId::new(first_user as u64).expect("positive fixture user");
    let keys = vec![
        "suppressed-key".to_string(),
        "missing-key".to_string(),
        "accepted-key".to_string(),
        "pending-key".to_string(),
        "accepted-key".to_string(),
    ];
    let views = load_import_stage2_learning_lifecycle_views(&database.pool, user_id, &keys).await?;
    assert_eq!(
        views
            .iter()
            .map(|view| view.recommendation_key.as_str())
            .collect::<Vec<_>>(),
        vec!["accepted-key", "pending-key", "suppressed-key"]
    );
    assert_eq!(views[0].status, "accepted");
    assert_eq!(views[0].signal_state, "yellow");
    assert_eq!(views[0].accepted_count, 3);
    assert!(!views[0].auto_apply_enabled);
    assert_eq!(views[1].status, "pending");
    assert_eq!(views[1].signal_state, "yellow");
    assert_eq!(views[2].status, "auto_applied");
    assert_eq!(views[2].signal_state, "green");
    assert_eq!(views[2].accepted_count, 4);
    assert_eq!(views[2].rejected_count, 1);
    assert_eq!(views[2].auto_applied_count, 2);
    assert!(views[2].auto_apply_enabled);
    assert!(views[2].suppressed);

    assert!(
        load_import_stage2_learning_lifecycle_views(&database.pool, user_id, &[])
            .await?
            .is_empty()
    );
    database.cleanup().await
}

#[tokio::test]
async fn rule_edits_validate_mode_changes_and_reorder_requires_complete_user_set(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::taxonomy::postgres_reads::{
        create_postgres_account_rule, create_postgres_category_rule,
        reorder_postgres_category_rules, update_postgres_account_rule,
        update_postgres_category_rule,
    };
    use bill_analyser_db::DbError;
    let database = strict_isolated_postgres_database("rule_edits").await?;
    let pool = &database.pool;
    let owner = insert_user(pool, "rules-owner").await?;
    let category: i64 = sqlx::query_scalar("INSERT INTO categories (user_id,name,category_type,path) VALUES ($1,'餐饮','3','餐饮') RETURNING id").bind(owner).fetch_one(pool).await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id,name,account_type) VALUES ($1,'卡','asset') RETURNING id",
    )
    .bind(owner)
    .fetch_one(pool)
    .await?;
    let draft = json!({"account_id":account,"category_id":category,"rule_expression":"OR={[}","priority":42});
    let a = create_postgres_account_rule(pool, &draft, owner)
        .await?
        .unwrap();
    let c = create_postgres_category_rule(pool, &draft, owner)
        .await?
        .unwrap();
    for payload in [
        json!({"regex_enabled":true}),
        json!({"regex_enabled":true,"rule_expression":"OR={[}"}),
    ] {
        assert!(matches!(
            update_postgres_account_rule(pool, a, &payload, owner).await,
            Err(DbError::InvalidOperation(_))
        ));
        assert!(matches!(
            update_postgres_category_rule(pool, c, &payload, owner, None).await,
            Err(DbError::InvalidOperation(_))
        ));
    }
    let version = sqlx::query_scalar::<_, i64>("SELECT version FROM category_rules WHERE id=$1")
        .bind(c)
        .fetch_one(pool)
        .await?;
    assert!(matches!(
        update_postgres_category_rule(
            pool,
            c,
            &json!({"regex_enabled":true}),
            owner,
            Some(version)
        )
        .await,
        Err(DbError::InvalidOperation(_))
    ));
    let legacy = json!({"operator":"contains_any","values":["旧关键词"],"extra":12});
    sqlx::query("UPDATE account_rules SET rule_expression=$1 WHERE id=$2")
        .bind(&legacy)
        .bind(a)
        .execute(pool)
        .await?;
    assert!(
        update_postgres_account_rule(pool, a, &json!({"priority":9,"regexEnabled":false}), owner)
            .await?
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>("SELECT rule_expression FROM account_rules WHERE id=$1")
            .bind(a)
            .fetch_one(pool)
            .await?,
        legacy
    );
    let valid = json!({"regex_enabled": true, "rule_expression": "OR={^咖啡$}"});
    assert!(update_postgres_account_rule(pool, a, &valid, owner).await?);
    update_postgres_category_rule(pool, c, &valid, owner, None).await?;
    let d = create_postgres_category_rule(pool, &draft, owner)
        .await?
        .unwrap();
    let snapshot = || {
        sqlx::query_as::<_, (i64, i32, i64)>(
            "SELECT id,priority,version FROM category_rules WHERE user_id=$1 ORDER BY id",
        )
        .bind(owner)
        .fetch_all(pool)
    };
    let original = snapshot().await?;
    for ids in [vec![], vec![c], vec![d, d], vec![c, 0], vec![c, d + 100]] {
        assert!(
            !reorder_postgres_category_rules(pool, &ids, owner).await?,
            "{ids:?}"
        );
        assert_eq!(snapshot().await?, original);
    }
    // Suppress the second UPDATE to prove that the first write is rolled back too.
    sqlx::query("CREATE FUNCTION suppress_second() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.priority = 2 THEN RETURN NULL; END IF; RETURN NEW; END; $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER skip_second BEFORE UPDATE ON category_rules FOR EACH ROW EXECUTE FUNCTION suppress_second()").execute(pool).await?;
    assert!(!reorder_postgres_category_rules(pool, &[d, c], owner).await?);
    assert_eq!(snapshot().await?, original);
    sqlx::query("DROP TRIGGER skip_second ON category_rules")
        .execute(pool)
        .await?;
    assert!(reorder_postgres_category_rules(pool, &[d, c], owner).await?);
    assert_eq!(
        snapshot().await?,
        [(c, 2, original[0].2 + 1), (d, 1, original[1].2 + 1)]
    );
    database.cleanup().await
}

#[tokio::test]
async fn account_rule_reorder_requires_all_visible_ids_and_rolls_back_skipped_updates(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::taxonomy::postgres_reads::{
        create_postgres_account_rule, reorder_postgres_account_rules,
    };
    let database = strict_isolated_postgres_database("account_reorder").await?;
    let pool = &database.pool;
    let owner = insert_user(pool, "rules-owner").await?;
    let other = insert_user(pool, "other-owner").await?;
    let account = |user: i64| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO accounts (user_id,name,account_type) VALUES ($1,'卡','asset') RETURNING id",
        )
        .bind(user)
        .fetch_one(pool)
    };
    let own = account(owner).await?;
    let foreign = account(other).await?;
    let draft = json!({"account_id":own,"rule_expression":"OR={工资}","priority":42});
    let a = create_postgres_account_rule(pool, &draft, owner)
        .await?
        .unwrap();
    let disabled = json!({"account_id":own,"rule_expression":"OR={奖金}","enabled":false});
    let b = create_postgres_account_rule(pool, &disabled, owner)
        .await?
        .unwrap();
    // A legacy reference to another user’s account is not visible in this owner’s list.
    let hidden = sqlx::query_scalar::<_, i64>(
        "INSERT INTO account_rules (user_id,account_id,name) VALUES ($1,$2,'hidden') RETURNING id",
    )
    .bind(owner)
    .bind(foreign)
    .fetch_one(pool)
    .await?;
    let snapshot = || {
        sqlx::query_as::<_, (i64, i32, i64)>(
            "SELECT id,priority,version FROM account_rules WHERE user_id=$1 ORDER BY id",
        )
        .bind(owner)
        .fetch_all(pool)
    };
    let original = snapshot().await?;
    for ids in [
        vec![a],
        vec![],
        vec![a, a],
        vec![a, 0],
        vec![a, -1],
        vec![a, hidden],
        vec![a, b, hidden],
        vec![a, hidden + 1],
    ] {
        assert!(
            !reorder_postgres_account_rules(pool, &ids, owner).await?,
            "{ids:?}"
        );
        assert_eq!(snapshot().await?, original);
    }
    // A zero-row second UPDATE must undo the first priority and version change.
    sqlx::query("CREATE FUNCTION skip_update() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END; $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER skip_second BEFORE UPDATE ON account_rules FOR EACH ROW WHEN (NEW.priority = 2) EXECUTE FUNCTION skip_update()").execute(pool).await?;
    assert!(!reorder_postgres_account_rules(pool, &[b, a], owner).await?);
    assert_eq!(snapshot().await?, original);
    sqlx::query("DROP TRIGGER skip_second ON account_rules")
        .execute(pool)
        .await?;
    assert!(reorder_postgres_account_rules(pool, &[b, a], owner).await?);
    assert_eq!(
        snapshot().await?,
        [
            (a, 2, original[0].2 + 1),
            (b, 1, original[1].2 + 1),
            original[2]
        ]
    );
    database.cleanup().await
}

async fn insert_user(
    pool: &bill_analyser_db::PostgresPool,
    prefix: &str,
) -> Result<i64, sqlx::Error> {
    let unique = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    sqlx::query("INSERT INTO users (username,email) VALUES ($1,$2) RETURNING id")
        .bind(format!("{prefix}-{unique}"))
        .bind(format!("{prefix}-{unique}@example.test"))
        .fetch_one(pool)
        .await?
        .try_get("id")
}
