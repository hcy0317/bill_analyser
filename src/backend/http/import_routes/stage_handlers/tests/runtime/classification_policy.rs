#[tokio::test(flavor = "multi_thread")]
async fn category_text_tester_and_stage2_differ_on_contains_any_operator_case() {
    use bill_analyser_core::category_rules::select_category_rule_candidate;
    use tower::ServiceExt as _;

    const TERM: &str = "fixture-orchid";
    let (state, user_id, _) = import_postgres_test_state().await.unwrap();
    let runtime = state
        .open_postgres_repository_runtime("category-text-contract")
        .unwrap();
    let pool = runtime.pool();
    let user = UserId::new(user_id as u64).unwrap();
    let category_id: i64 = sqlx::query_scalar(
        "INSERT INTO categories(user_id,name,category_type,path,is_active) \
         VALUES($1,'fixture-category','3','fixture-category',true) RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let rule_id: i64 = sqlx::query_scalar(
        "INSERT INTO category_rules(user_id,category_id,name,rule_expression,priority,enabled) \
         VALUES($1,$2,'fixture-rule',$3,1,true) RETURNING id",
    )
    .bind(user_id)
    .bind(category_id)
    .bind(json!({"operator":"CONTAINS_ANY", "values":[TERM]}))
    .fetch_one(pool)
    .await
    .unwrap();
    let router = crate::taxonomy_routes::taxonomy_runtime_router().with_state(state.clone());
    for (operator, term, non_match) in [
        ("CONTAINS_ANY", TERM, None),
        ("contains_any", TERM, None),
        // An unescaped comma would turn this single value into two alternatives.
        ("contains_any", "fixture-orchid,fixture-lily", Some(TERM)),
    ] {
        let expression = json!({"operator":operator, "values":[term]});
        if operator == "contains_any" {
            sqlx::query("UPDATE category_rules SET rule_expression=$1 WHERE id=$2 AND user_id=$3")
                .bind(expression.clone())
                .bind(rule_id)
                .bind(user_id)
                .execute(pool)
                .await
                .unwrap();
        }
        let rows = load_import_stage2_context(pool, user).await.unwrap();
        assert_eq!(rows.category_rules.len(), 1);
        assert_eq!(rows.category_rules[0].id, rule_id);
        assert_eq!(rows.category_rules[0].rule_expression, expression);
        let snapshot = ImportStage2ContextSnapshot::from_rows(rows);
        assert!(snapshot.categories_by_id.contains_key(&category_id));
        let candidates: Vec<_> = snapshot.category_rules.iter().map(|r| r.id).collect();
        if operator == "CONTAINS_ANY" {
            assert!(
                candidates.is_empty(),
                "unexpected Stage 2 candidates: {candidates:?}"
            );
        } else {
            assert_eq!(candidates, [rule_id]);
        }

        let test_texts = std::iter::once((term, true)).chain(non_match.map(|text| (text, false)));
        for (text, matched) in test_texts {
            let mut request =
                axum::http::Request::post(format!("/api/category-rules/{rule_id}/test"))
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(json!({"text": text}).to_string()))
                    .unwrap();
            request.headers_mut().extend(import_test_headers(user_id));
            let response = router.clone().oneshot(request).await.unwrap();
            let (status, body) = import_test_response(response).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["success"], true);
            assert_eq!(
                body["data"]["matched"],
                matched,
                "text tester: {operator}, {text}"
            );

            let selected = select_category_rule_candidate(&snapshot.category_rules, &[3], text);
            assert_eq!(
                selected.map(|rule| rule.id),
                (operator == "contains_any" && matched).then_some(rule_id),
                "Stage 2: {operator}, {text}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn category_text_tester_and_stage2_differ_on_camel_case_regex_flag() {
    use bill_analyser_core::category_rules::select_category_rule_candidate;
    use tower::ServiceExt as _;

    // The OR clause uses the global flag; a REGEX clause would force regex in both readers.
    const PATTERN: &str = "^星巴克.*咖啡$";
    let camel_only = json!({"expression": format!("OR={{{PATTERN}}}"), "regexEnabled": true});
    let mut snake_false = camel_only.clone();
    snake_false["regex_enabled"] = json!(false);

    let (state, user_id, _) = import_postgres_test_state().await.unwrap();
    let runtime = state
        .open_postgres_repository_runtime("category-regex-flag-contract")
        .unwrap();
    let pool = runtime.pool();
    let user = UserId::new(user_id as u64).unwrap();
    let category_id: i64 = sqlx::query_scalar(
        "INSERT INTO categories(user_id,name,category_type,path,is_active) \
         VALUES($1,'fixture-category','3','fixture-category',true) RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let rule_id: i64 = sqlx::query_scalar(
        "INSERT INTO category_rules(user_id,category_id,name,rule_expression,priority,enabled) \
         VALUES($1,$2,'fixture-rule',$3,1,true) RETURNING id",
    )
    .bind(user_id)
    .bind(category_id)
    .bind(camel_only.clone())
    .fetch_one(pool)
    .await
    .unwrap();
    let router = crate::taxonomy_routes::taxonomy_runtime_router().with_state(state.clone());

    for (expression, stage2_regex) in [(camel_only, true), (snake_false, false)] {
        if !stage2_regex {
            sqlx::query("UPDATE category_rules SET rule_expression=$1 WHERE id=$2 AND user_id=$3")
                .bind(expression.clone())
                .bind(rule_id)
                .bind(user_id)
                .execute(pool)
                .await
                .unwrap();
        }
        let rows = load_import_stage2_context(pool, user).await.unwrap();
        assert_eq!(rows.category_rules.len(), 1);
        assert_eq!(rows.category_rules[0].id, rule_id);
        assert_eq!(rows.category_rules[0].rule_expression, expression);
        let snapshot = ImportStage2ContextSnapshot::from_rows(rows);

        for (text, management_match, stage2_match) in [
            ("星巴克燕麦咖啡", false, stage2_regex),
            (PATTERN, true, !stage2_regex),
        ] {
            let mut request =
                axum::http::Request::post(format!("/api/category-rules/{rule_id}/test"))
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(json!({"text": text}).to_string()))
                    .unwrap();
            request.headers_mut().extend(import_test_headers(user_id));
            let response = router.clone().oneshot(request).await.unwrap();
            let (status, body) = import_test_response(response).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["success"], true);
            assert_eq!(
                body["data"]["matched"],
                management_match,
                "text tester: {expression}, text {text:?}"
            );

            let selected = select_category_rule_candidate(&snapshot.category_rules, &[3], text);
            assert_eq!(
                selected.map(|rule| (rule.id, rule.category_id)),
                stage2_match.then_some((rule_id, category_id)),
                "Stage 2: {expression}, text {text:?}"
            );
        }
    }
}

async fn t04_reclassify_row(
    state: &HttpAppState,
    pool: &PostgresPool,
    user_id: i64,
    session_id: &str,
    preview_id: i64,
) -> Value {
    let user = UserId::new(user_id as u64).unwrap();
    let before = bill_analyser_db::get_preview_bill_by_id(pool, preview_id, user)
        .unwrap()
        .unwrap();
    let (status, body) = import_test_response(import_reclassify_runtime_handler(
        State(state.clone()), Path(session_id.into()), import_test_headers(user_id),
        Json(json!({"preview_updates":[{"id":preview_id,"expected_row_version":before.version}]})),
    ).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["preview"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"]["preview"][0]["id"], preview_id);
    body["data"]["preview"][0].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn t04_reclassification_explains_conflict_preserves_manual_scope_and_clears_resolved_policy()
{
    let (state, user_id, session_id) = import_postgres_test_state().await.unwrap();
    let runtime = state
        .open_postgres_repository_runtime("t04-classification-policy")
        .unwrap();
    let pool = runtime.pool();
    let user = UserId::new(user_id as u64).unwrap();
    let account: i64 = sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,is_active) VALUES($1,'manual','asset',true) RETURNING id")
        .bind(user_id).fetch_one(pool).await.unwrap();
    let mut categories = Vec::new();
    let mut rules = Vec::new();
    for name in ["food", "shopping"] {
        let category: i64 = sqlx::query_scalar("INSERT INTO categories(user_id,name,category_type,path,is_active) VALUES($1,$2,'3',$2,true) RETURNING id")
            .bind(user_id).bind(name).fetch_one(pool).await.unwrap();
        categories.push(category);
        let rule: i64 = sqlx::query_scalar("INSERT INTO category_rules(user_id,category_id,name,rule_expression,priority,enabled) VALUES($1,$2,$3,$4,10,true) RETURNING id")
            .bind(user_id).bind(category).bind(name)
            .bind(json!({"expression":"OR={t04-shop}"})).fetch_one(pool).await.unwrap();
        rules.push(rule);
    }
    let draft = ImportPreviewDraft {
        preview_date: "2026-10-03 12:00:00".into(),
        preview_type: "支出".into(),
        preview_amount_cents: 12_345,
        preview_counterparty: "t04-shop".into(),
        preview_source_account_id: Some(account),
        preview_selected: true,
        preview_matching_feedback: json!({"annotation":{"is_manually_annotated":true,"manual_fields":{"source_account_id":true}}}),
        ..Default::default()
    };
    let automatic = bill_analyser_db::insert_preview_bill(pool, &session_id, user, &draft).unwrap();
    let manual = bill_analyser_db::insert_preview_bill(pool, &session_id, user, &ImportPreviewDraft {
        category_id: Some(categories[1]), preview_main_category: "shopping".into(),
        preview_matching_feedback: json!({"annotation":{"is_manually_annotated":true,"manual_fields":{"category_id":true,"source_account_id":true}}}),
        ..draft
    }).unwrap();
    let manual_before = bill_analyser_db::get_preview_bill_by_id(pool, manual, user).unwrap();
    for _ in 0..2 {
        let row = t04_reclassify_row(&state, pool, user_id, &session_id, automatic).await;
        assert!(row["category_id"].is_null());
        assert_eq!(
            row["matching"]["classification_policy"]["category"]["code"],
            "category_rule_conflict"
        );
        assert_eq!(
            row["matching"]["classification_policy"]["category"]["candidate_ids"],
            json!(rules)
        );
        assert!(row["preview_state"]["issues"]
            .as_array()
            .unwrap()
            .contains(&json!("missing_category")));
        assert_eq!(row["preview_source_account_id"], account);
        assert_eq!(row["preview_amount_cents"], 12_345);
        assert_eq!(
            bill_analyser_db::get_preview_bill_by_id(pool, manual, user).unwrap(),
            manual_before
        );
    }
    let row = t04_reclassify_row(&state, pool, user_id, &session_id, manual).await;
    assert_eq!(row["category_id"], categories[1]);
    assert_eq!(row["preview_source_account_id"], account);
    assert!(row["matching"].get("classification_policy").is_none());
    sqlx::query("UPDATE category_rules SET priority=1 WHERE id=$1 AND user_id=$2")
        .bind(rules[0])
        .bind(user_id)
        .execute(pool)
        .await
        .unwrap();
    for _ in 0..2 {
        let row = t04_reclassify_row(&state, pool, user_id, &session_id, automatic).await;
        assert_eq!(row["category_id"], categories[0]);
        assert_eq!(row["preview_type"], "支出");
        assert!(row["matching"].get("classification_policy").is_none());
        assert!(!row["preview_state"]["issues"]
            .as_array()
            .unwrap()
            .contains(&json!("missing_category")));
    }
    sqlx::query("UPDATE category_rules SET enabled=false WHERE user_id=$1")
        .bind(user_id).execute(pool).await.unwrap();
    let row = t04_reclassify_row(&state, pool, user_id, &session_id, automatic).await;
    assert!(row["category_id"].is_null());
    assert!(row["preview_matching_feedback"].get("category_rule").is_none());
    assert_eq!(row["preview_source_account_id"], account);
    let manual_row = t04_reclassify_row(&state, pool, user_id, &session_id, manual).await;
    assert_eq!(manual_row["category_id"], categories[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn t04_reclassification_rejects_inactive_foreign_and_unauthorized_transfer_targets() {
    let (state, user_id, session_id) = import_postgres_test_state().await.unwrap();
    let runtime = state
        .open_postgres_repository_runtime("t04-invalid-identities")
        .unwrap();
    let pool = runtime.pool();
    let foreign_user: i64 =
        sqlx::query_scalar("INSERT INTO users(username,email) VALUES($1,$2) RETURNING id")
            .bind(format!("foreign-{session_id}"))
            .bind(format!("foreign-{session_id}@example.test"))
            .fetch_one(pool)
            .await
            .unwrap();
    for (owner, active, category_type) in [
        (user_id, false, "3"),
        (foreign_user, true, "3"),
        (user_id, true, "4"),
    ] {
        let category: i64 = sqlx::query_scalar("INSERT INTO categories(user_id,name,category_type,path,is_active) VALUES($1,'unsafe',$2,'unsafe',$3) RETURNING id")
            .bind(owner).bind(category_type).bind(active).fetch_one(pool).await.unwrap();
        sqlx::query("INSERT INTO category_rules(user_id,category_id,name,rule_expression,priority,enabled) VALUES($1,$2,'unsafe',$3,1,true)")
            .bind(user_id).bind(category).bind(json!({"expression":"OR={t04-invalid}"})).execute(pool).await.unwrap();
        if category_type != "4" {
            let account: i64 = sqlx::query_scalar("INSERT INTO accounts(user_id,name,account_type,is_active) VALUES($1,'unsafe','asset',$2) RETURNING id")
                .bind(owner).bind(active).fetch_one(pool).await.unwrap();
            sqlx::query("INSERT INTO account_rules(user_id,account_id,name,rule_expression,priority,enabled) VALUES($1,$2,'unsafe',$3,1,true)")
                .bind(user_id).bind(account).bind(json!({"expression":"OR={t04-invalid}"})).execute(pool).await.unwrap();
        }
    }
    let preview_id = bill_analyser_db::insert_preview_bill(pool, &session_id, UserId::new(user_id as u64).unwrap(), &ImportPreviewDraft {
        preview_date:"2026-10-03 12:00:00".into(), preview_type:"支出".into(), preview_amount_cents:500,
        preview_counterparty:"t04-invalid".into(), preview_description:"转账".into(),
        preview_matching_feedback:json!({"llm":{"suggested_type":"转账","review_status":"pending"}}),
        ..Default::default()
    }).unwrap();
    for _ in 0..2 {
        let row = t04_reclassify_row(&state, pool, user_id, &session_id, preview_id).await;
        assert_eq!(row["preview_type"], "支出");
        assert!(row["category_id"].is_null());
        assert!(row["preview_source_account_id"].is_null());
        assert!(row["preview_destination_account_id"].is_null());
        let issues = row["preview_state"]["issues"].as_array().unwrap();
        assert!(issues.contains(&json!("missing_category")));
        assert!(issues.contains(&json!("missing_source_account")));
    }
}
