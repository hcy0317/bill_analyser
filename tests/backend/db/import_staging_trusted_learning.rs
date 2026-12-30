use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn independent_accepts_enable_learning_but_conflicting_evidence_does_not(
) -> Result<(), Box<dyn Error>> {
    let mut f = fixture().await?;
    for day in 1..=4 {
        let mut draft = preview_draft("independent", json!({}));
        draft.preview_date = format!("2026-10-0{day} 12:00:00");
        insert_preview_bills_batch(&f.db.pool, "atomic", f.user, &[draft])?;
        f.id = sqlx::query_scalar("SELECT MAX(id) FROM import_preview_rows")
            .fetch_one(&f.db.pool)
            .await?;
        f.apply(&f.suggestion(), 1)?;
        review(
            &f,
            if day == 4 {
                ImportPreviewDecision::Reject
            } else {
                ImportPreviewDecision::Accept
            },
        )?;
        let row=sqlx::query("SELECT accepted_count,rejected_count,auto_apply_enabled,metadata FROM import_learning_lifecycle").fetch_one(&f.db.pool).await?;
        assert_eq!(row.try_get::<i32, _>("accepted_count")?, day.min(3));
        assert_eq!(
            row.try_get::<i32, _>("rejected_count")?,
            i32::from(day == 4)
        );
        assert_eq!(row.try_get::<bool, _>("auto_apply_enabled")?, day == 3);
        assert!(!row.try_get::<Value, _>("metadata")?["match_value"]
            .as_str()
            .unwrap()
            .is_empty());
    }
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeated_learning_sources_do_not_inflate_public_support_counts(
) -> Result<(), Box<dyn Error>> {
    let f = fixture().await?;
    let feedback = json!({"learning":{"recommendation_key":"dedup-rule","review_status":"pending","recommended_type":"expense"}});
    insert_preview_bills_batch(
        &f.db.pool,
        "atomic",
        f.user,
        &[
            preview_draft("same-learning", feedback.clone()),
            preview_draft("same-learning", feedback),
        ],
    )?;
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM import_preview_rows WHERE id<>$1 ORDER BY id")
            .bind(f.id)
            .fetch_all(&f.db.pool)
            .await?;
    for id in ids {
        let result = bill_analyser_db::apply_preview_learning_decision(
            &f.db.pool,
            "atomic",
            id,
            f.user,
            ImportPreviewDecision::Accept,
            None,
            Some(&ImportPreviewExpectedState {
                expected_row_version: Some(1),
                ..Default::default()
            }),
        )?;
        let row = result.preview.unwrap();
        assert_eq!(
            row.preview_matching_feedback["learning"]["accepted_count"],
            1
        );
        assert_eq!(
            row.preview_matching_feedback["learning"]["auto_apply"],
            false
        );
    }
    f.db.cleanup().await?;
    Ok(())
}
use bill_analyser_db::taxonomy::postgres_reads as learning_rules;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn correction_rule_controls_and_identity_changes_never_rehydrate_old_evidence(
) -> Result<(), Box<dyn Error>> {
    let f = fixture().await?;
    f.apply(&f.suggestion(), 1)?;
    review(&f, ImportPreviewDecision::Accept)?;
    let category = insert_category(
        &f.db.pool,
        f.user.get() as i64,
        "train",
        "expense",
        "travel/train",
    )
    .await?;
    let patch = ImportPreviewPatch::new(f.id)
        .with_expected_row_version(f.row().version)
        .with_change(Field::CategoryId, PatchValue::Integer(category))
        .with_change(Field::MainCategory, PatchValue::Text("travel".into()))
        .with_change(Field::SubCategory, PatchValue::Text("train".into()))
        .with_change(Field::ManualAnnotation, PatchValue::Bool(true));
    bill_analyser_db::replace_preview_selection_with_patches(
        &f.db.pool,
        "atomic",
        f.user,
        &[patch],
    )?;
    let trusted = get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?;
    assert_eq!(trusted.len(), 1);
    assert_eq!(trusted[0].metadata.as_ref().unwrap()["action"], "correct");
    assert_eq!(
        trusted[0].snapshot_after.as_ref().unwrap()["category_id"],
        category
    );
    let sources =
        bill_analyser_db::load_import_learning_feature_vector_sources(&f.db.pool, None, 20).await?;
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].target_payload["category_id"], category);
    assert!(
        sources[0].target_payload["source_account_id"].is_null(),
        "category correction does not endorse the untouched account"
    );
    let rule: i64 =
        sqlx::query_scalar("SELECT id FROM import_learning_lifecycle WHERE recommendation_key=$1")
            .bind(
                sources[0].source_payload["recommendation_key"]
                    .as_str()
                    .unwrap(),
            )
            .fetch_one(&f.db.pool)
            .await?;
    sqlx::query("UPDATE categories SET is_active=false WHERE id=$1")
        .bind(category)
        .execute(&f.db.pool)
        .await?;
    assert!(get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?.is_empty());
    assert!(
        bill_analyser_db::load_import_learning_feature_vector_sources(&f.db.pool, None, 20)
            .await?
            .is_empty()
    );
    sqlx::query("UPDATE categories SET is_active=true WHERE id=$1")
        .bind(category)
        .execute(&f.db.pool)
        .await?;
    let update = learning_rules::PostgresLearningRuleUpdate {
        enabled: Some(false),
        ..Default::default()
    };
    assert!(learning_rules::update_postgres_learning_rule(
        &f.db.pool,
        f.user.get() as i64 + 999,
        rule,
        &update
    )
    .await?
    .is_none());
    learning_rules::update_postgres_learning_rule(&f.db.pool, f.user.get() as i64, rule, &update)
        .await?;
    learning_rules::update_postgres_learning_rule(
        &f.db.pool,
        f.user.get() as i64,
        rule,
        &learning_rules::PostgresLearningRuleUpdate {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .await?;
    assert!(
        bill_analyser_db::load_import_learning_feature_vector_sources(&f.db.pool, None, 20)
            .await?
            .is_empty(),
        "enable cannot revive invalidated evidence"
    );
    assert!(get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?.is_empty());
    assert!(
        learning_rules::delete_postgres_learning_rule(&f.db.pool, f.user.get() as i64, rule)
            .await?
    );
    let suppressed: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM import_learning_suppressions WHERE user_id=$1")
            .bind(f.user.get() as i64)
            .fetch_one(&f.db.pool)
            .await?;
    assert_eq!(suppressed, 1);
    f.db.cleanup().await?;
    Ok(())
}
use bill_analyser_db::{
    get_trusted_llm_memory_events, review_preview_llm_recommendation, ImportPreviewDecision,
    ImportPreviewExpectedState, ImportPreviewLlmReviewRequest,
};

fn review(f: &Fixture, decision: ImportPreviewDecision) -> Result<(), DbError> {
    let expected = ImportPreviewExpectedState {
        expected_row_version: Some(f.row().version),
        ..Default::default()
    };
    let stale = ImportPreviewLlmSuggestion {
        suggested_main_category: "not the final category".into(),
        ..f.suggestion()
    };
    let result = review_preview_llm_recommendation(
        &f.db.pool,
        &ImportPreviewLlmReviewRequest {
            session_id: "atomic",
            preview_id: f.id,
            user_id: f.user,
            decision,
            suggestion: Some(&stale),
            user_correction_category: Some("unvalidated client hint"),
            user_correction_account: None,
            expected_state: Some(&expected),
        },
    )?;
    assert!(!result.state_conflict);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accepted_evidence_uses_final_values_and_material_edit_revokes_it(
) -> Result<(), Box<dyn Error>> {
    let f = fixture().await?;
    f.apply(&f.suggestion(), 1)?;
    review(&f, ImportPreviewDecision::Accept)?;
    let trusted = get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?;
    assert_eq!(trusted.len(), 1);
    assert_eq!(trusted[0].suggested_main_category.as_deref(), Some("food"));
    let sources = bill_analyser_db::load_import_learning_feature_vector_sources(
        &f.db.pool,
        Some(f.user.get() as i64),
        50,
    )
    .await?;
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].target_payload["category_id"], f.category);
    let patch = ImportPreviewPatch::new(f.id)
        .with_expected_row_version(f.row().version)
        .with_change(
            Field::Description,
            PatchValue::Text(f.row().preview_description),
        );
    bill_analyser_db::replace_preview_selection_with_patches(
        &f.db.pool,
        "atomic",
        f.user,
        &[patch],
    )?;
    assert_eq!(
        get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?.len(),
        1,
        "no-op edit preserves evidence"
    );
    let patch = ImportPreviewPatch::new(f.id)
        .with_expected_row_version(f.row().version)
        .with_change(
            Field::Description,
            PatchValue::Text("materially different".into()),
        );
    bill_analyser_db::replace_preview_selection_with_patches(
        &f.db.pool,
        "atomic",
        f.user,
        &[patch],
    )?;
    assert!(get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?.is_empty());
    assert!(
        bill_analyser_db::load_import_learning_feature_vector_sources(
            &f.db.pool,
            Some(f.user.get() as i64),
            50
        )
        .await?
        .is_empty()
    );
    assert!(
        !bill_analyser_db::has_import_learning_feature_vector_sources(
            &f.db.pool,
            f.user.get() as i64
        )
        .await?
    );
    let jobs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM vector_outbox_events WHERE user_id=$1")
            .bind(f.user.get() as i64)
            .fetch_one(&f.db.pool)
            .await?;
    assert_eq!(jobs, 2, "accept and revoke each publish one reconcile job");
    assert!(f.events().iter().any(|e| e
        .metadata
        .as_ref()
        .is_some_and(|m| m["evidence_state"] == "invalidated")));
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_sources_clear_negative_feedback_and_outbox_failure() -> Result<(), Box<dyn Error>>
{
    let mut f = fixture().await?;
    f.apply(&f.suggestion(), 1)?;
    review(&f, ImportPreviewDecision::Accept)?;
    insert_preview_bills_batch(
        &f.db.pool,
        "atomic",
        f.user,
        &[preview_draft("atomic", json!({}))],
    )?;
    f.id = sqlx::query_scalar("SELECT MAX(id) FROM import_preview_rows")
        .fetch_one(&f.db.pool)
        .await?;
    f.apply(&f.suggestion(), 1)?;
    review(&f, ImportPreviewDecision::Accept)?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM import_learning_samples")
        .fetch_one(&f.db.pool)
        .await?;
    assert_eq!(count, 1, "the same transaction is one source of support");
    let accepts: i32 = sqlx::query_scalar("SELECT accepted_count FROM import_learning_lifecycle")
        .fetch_one(&f.db.pool)
        .await?;
    assert_eq!(accepts, 1);
    assert_eq!(
        get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?.len(),
        1
    );
    let patch = ImportPreviewPatch::new(f.id)
        .with_expected_row_version(f.row().version)
        .with_llm_decision_cleared();
    bill_analyser_db::replace_preview_selection_with_patches(
        &f.db.pool,
        "atomic",
        f.user,
        &[patch],
    )?;
    assert!(get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?.is_empty());
    assert!(
        bill_analyser_db::load_import_learning_feature_vector_sources(&f.db.pool, None, 50)
            .await?
            .is_empty()
    );
    f.apply(&f.suggestion(), f.row().version)?;
    review(&f, ImportPreviewDecision::Reject)?;
    let trusted = get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?;
    assert_eq!(trusted.len(), 1);
    assert_eq!(trusted[0].decision.as_deref(), Some("reject"));
    assert!(
        bill_analyser_db::load_import_learning_feature_vector_sources(&f.db.pool, None, 50)
            .await?
            .is_empty()
    );
    f.db.cleanup().await?;

    let f = fixture().await?;
    f.apply(&f.suggestion(), 1)?;
    sqlx::query("CREATE FUNCTION fail_learning_outbox() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected'; END $$").execute(&f.db.pool).await?;
    sqlx::query("CREATE TRIGGER fail_learning_outbox BEFORE INSERT ON vector_outbox_events FOR EACH ROW EXECUTE FUNCTION fail_learning_outbox()").execute(&f.db.pool).await?;
    assert!(review(&f, ImportPreviewDecision::Accept).is_err());
    assert_eq!(f.row().version, 2);
    assert!(get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?.is_empty());
    let samples: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM import_learning_samples")
        .fetch_one(&f.db.pool)
        .await?;
    assert_eq!(samples, 0);
    f.db.cleanup().await?;
    Ok(())
}
