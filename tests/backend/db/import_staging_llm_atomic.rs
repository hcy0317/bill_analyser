use super::*;
use bill_analyser_db::{
    DbError, ImportPreviewPatch, ImportPreviewPatchField as Field,
    ImportPreviewPatchValue as PatchValue,
};

#[path = "import_staging_trusted_learning.rs"]
mod trusted_learning;

struct Fixture {
    db: postgres_test_support::IsolatedPostgres,
    user: UserId,
    id: i64,
    account: i64,
    category: i64,
}
impl Fixture {
    fn apply(
        &self,
        suggestion: &ImportPreviewLlmSuggestion,
        version: i64,
    ) -> Result<bill_analyser_db::ImportPreviewLlmDecisionResult, DbError> {
        apply_preview_llm_recommendation(
            &self.db.pool,
            &ImportPreviewLlmApplyRequest {
                session_id: "atomic",
                preview_id: self.id,
                user_id: self.user,
                expected_row_version: version,
                suggestion,
                prompt_text: Some("fixture"),
                llm_provider: Some("fixture"),
                llm_model: Some("fixture"),
            },
        )
    }
    fn suggestion(&self) -> ImportPreviewLlmSuggestion {
        ImportPreviewLlmSuggestion {
            suggested_type: "expense".into(),
            suggested_category_id: Some(self.category),
            resolved_source_account_id: Some(self.account),
            confidence: 0.9,
            ..Default::default()
        }
    }
    fn row(&self) -> bill_analyser_db::ImportPreviewRow {
        get_preview_bill_by_id(&self.db.pool, self.id, self.user)
            .unwrap()
            .unwrap()
    }
    fn events(&self) -> Vec<bill_analyser_db::LlmMemoryEventRow> {
        bill_analyser_db::get_llm_memory_events(&self.db.pool, self.user, None, 100).unwrap()
    }
}
async fn fixture() -> Result<Fixture, Box<dyn Error>> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let prefix = format!(
        "llm_atomic_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let db = strict_isolated_postgres_database(&prefix).await?;
    let user = UserId::new(insert_user(&db.pool, "atomic-owner").await? as u64)?;
    let account = insert_account(&db.pool, user.get() as i64, "bank").await?;
    let category = insert_category(
        &db.pool,
        user.get() as i64,
        "coffee",
        "expense",
        "food/coffee",
    )
    .await?;
    create_import_session(
        &db.pool,
        &ImportSessionDraft {
            session_id: "atomic".into(),
            user_id: user,
            file_count: 1,
        },
    )?;
    insert_preview_bills_batch(
        &db.pool,
        "atomic",
        user,
        &[preview_draft("atomic", json!({}))],
    )?;
    let id = sqlx::query_scalar("SELECT id FROM import_preview_rows WHERE user_id=$1")
        .bind(user.get() as i64)
        .fetch_one(&db.pool)
        .await?;
    Ok(Fixture {
        db,
        user,
        id,
        account,
        category,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generation_is_pending_atomic_and_replay_safe() -> Result<(), Box<dyn Error>> {
    let f = fixture().await?;
    let suggestion = f.suggestion();
    let first = f.apply(&suggestion, 1)?;
    let replay = f.apply(&suggestion, 1)?;
    assert_eq!(first.event_id, replay.event_id);
    assert_eq!(f.row().version, 2);
    assert_eq!(
        first.applied_fields,
        vec![
            "category_id",
            "main_category",
            "sub_category",
            "source_account_id"
        ]
    );
    let events = f.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "preview_generated");
    assert!(events[0].decision.is_none());
    assert_eq!(
        events[0].snapshot_before.as_ref().unwrap()["row_version"],
        1
    );
    assert_eq!(events[0].snapshot_after.as_ref().unwrap()["row_version"], 2);
    assert_eq!(events[0].metadata.as_ref().unwrap()["actor"], "system");
    assert_eq!(
        events[0].metadata.as_ref().unwrap()["evidence_state"],
        "pending"
    );
    let different = ImportPreviewLlmSuggestion {
        reason: "different generation".into(),
        ..suggestion.clone()
    };
    assert!(matches!(
        f.apply(&different, 1),
        Err(DbError::PreviewVersionConflict { .. })
    ));
    let patch = ImportPreviewPatch::new(f.id)
        .with_expected_row_version(2)
        .with_change(Field::Description, PatchValue::Text("edited".into()));
    bill_analyser_db::replace_preview_selection_with_patches(
        &f.db.pool,
        "atomic",
        f.user,
        &[patch],
    )?;
    assert!(matches!(
        f.apply(&suggestion, 1),
        Err(DbError::PreviewVersionConflict { .. })
    ));
    assert_eq!(f.row().version, 3);
    assert_eq!(f.events().len(), 1);
    assert!(f.apply(&suggestion, 0).is_err());
    bill_analyser_db::create_llm_memory_event(
        &f.db.pool,
        &bill_analyser_db::LlmMemoryEventDraft {
            user_id: f.user,
            session_id: Some("atomic".into()),
            preview_id: Some(f.id),
            event_type: "preview_apply".into(),
            decision: Some("accept".into()),
            prompt_text: None,
            llm_response_raw: None,
            llm_provider: None,
            llm_model: None,
            suggested_main_category: Some("legacy".into()),
            suggested_sub_category: None,
            suggested_source_account: None,
            suggested_destination_account: None,
            confidence: 0.9,
            user_correction_category: None,
            user_correction_account: None,
            snapshot_before: None,
            snapshot_after: None,
            metadata: None,
        },
    )?;
    assert_eq!(
        f.events().len(),
        2,
        "the existing raw audit writer stays compatible"
    );
    assert!(bill_analyser_db::get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?.is_empty());
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn patch_and_event_failures_both_roll_back_every_effect() -> Result<(), Box<dyn Error>> {
    for boundary in ["patch", "event"] {
        let f = fixture().await?;
        sqlx::query("CREATE FUNCTION fail_llm_write() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected LLM persistence failure'; END $$").execute(&f.db.pool).await?;
        let trigger = if boundary == "patch" {
            "CREATE TRIGGER fail_llm BEFORE UPDATE ON import_preview_rows FOR EACH ROW EXECUTE FUNCTION fail_llm_write()"
        } else {
            "CREATE TRIGGER fail_llm BEFORE INSERT ON llm_memory_events FOR EACH ROW EXECUTE FUNCTION fail_llm_write()"
        };
        sqlx::query(trigger).execute(&f.db.pool).await?;
        assert!(f.apply(&f.suggestion(), 1).is_err());
        assert_eq!(f.row().version, 1);
        assert!(f.row().category_id.is_none());
        assert!(f.events().is_empty());
        let outbox: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM vector_outbox_events WHERE user_id=$1")
                .bind(f.user.get() as i64)
                .fetch_one(&f.db.pool)
                .await?;
        assert_eq!(outbox, 0);
        f.db.cleanup().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inactive_identities_terminal_state_and_manual_ownership_are_not_overwritten(
) -> Result<(), Box<dyn Error>> {
    let f = fixture().await?;
    sqlx::query("UPDATE accounts SET is_active=false WHERE id=$1")
        .bind(f.account)
        .execute(&f.db.pool)
        .await?;
    assert!(f.apply(&f.suggestion(), 1).is_err());
    assert_eq!(f.row().version, 1);
    assert!(f.events().is_empty());
    sqlx::query("UPDATE accounts SET is_active=true WHERE id=$1")
        .bind(f.account)
        .execute(&f.db.pool)
        .await?;
    sqlx::query("UPDATE categories SET is_active=false WHERE id=$1")
        .bind(f.category)
        .execute(&f.db.pool)
        .await?;
    assert!(f.apply(&f.suggestion(), 1).is_err());
    assert!(f.events().is_empty());
    sqlx::query("UPDATE categories SET is_active=true WHERE id=$1")
        .bind(f.category)
        .execute(&f.db.pool)
        .await?;
    let patch = ImportPreviewPatch::new(f.id)
        .with_expected_row_version(1)
        .with_change(Field::CategoryId, PatchValue::Integer(f.category))
        .with_change(Field::SourceAccountId, PatchValue::Integer(f.account))
        .with_change(Field::ManualAnnotation, PatchValue::Bool(true));
    bill_analyser_db::replace_preview_selection_with_patches(
        &f.db.pool,
        "atomic",
        f.user,
        &[patch],
    )?;
    let other = insert_account(&f.db.pool, f.user.get() as i64, "different").await?;
    let suggestion = ImportPreviewLlmSuggestion {
        resolved_source_account_id: Some(other),
        ..f.suggestion()
    };
    let applied = f.apply(&suggestion, 2)?;
    assert!(applied.applied_fields.is_empty());
    assert_eq!(
        f.events()[0].metadata.as_ref().unwrap()["action"],
        "recommend"
    );
    assert_eq!(f.row().preview_source_account_id, Some(f.account));
    let reviewed = bill_analyser_db::review_preview_llm_recommendation(
        &f.db.pool,
        &bill_analyser_db::ImportPreviewLlmReviewRequest {
            session_id: "atomic",
            preview_id: f.id,
            user_id: f.user,
            decision: bill_analyser_db::ImportPreviewDecision::Reject,
            suggestion: Some(&suggestion),
            user_correction_category: None,
            user_correction_account: None,
            expected_state: Some(&bill_analyser_db::ImportPreviewExpectedState {
                expected_row_version: Some(3),
                ..Default::default()
            }),
        },
    )?;
    assert_eq!(reviewed.preview.unwrap().version, 4);
    let trusted = bill_analyser_db::get_trusted_llm_memory_events(&f.db.pool, f.user, 20)?;
    assert_eq!(trusted.len(), 1);
    assert_eq!(trusted[0].decision.as_deref(), Some("reject"));
    assert_eq!(
        trusted[0].snapshot_after.as_ref().unwrap()["row_version"],
        4
    );
    assert!(matches!(
        f.apply(&suggestion, 4),
        Err(DbError::PreviewLlmStateConflict)
    ));
    assert_eq!(
        f.row().preview_matching_feedback["llm"]["review_status"],
        "rejected"
    );
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_boolean_manual_source_marker_blocks_llm_backfill() -> Result<(), Box<dyn Error>> {
    let f = fixture().await?;
    let user_id = f.user.get() as i64;
    let destination = insert_account(&f.db.pool, user_id, "transfer destination").await?;
    let alternative = insert_account(&f.db.pool, user_id, "suggested destination").await?;
    let category =
        insert_category(&f.db.pool, user_id, "move", "transfer", "transfer/move").await?;
    let patch = ImportPreviewPatch::new(f.id)
        .with_expected_row_version(1)
        .with_change(Field::Type, PatchValue::Text("转账".into()))
        .with_change(Field::CategoryId, PatchValue::Integer(category))
        .with_change(
            Field::DestinationAccountId,
            PatchValue::Integer(destination),
        );
    bill_analyser_db::replace_preview_selection_with_patches(
        &f.db.pool,
        "atomic",
        f.user,
        &[patch],
    )?;
    let suggestion = ImportPreviewLlmSuggestion {
        resolved_destination_account_id: Some(alternative),
        ..f.suggestion()
    };

    for (marker, expected_source, applied_fields) in [
        (json!(true), None, vec![]),
        (json!("true"), Some(f.account), vec!["source_account_id"]),
    ] {
        // Seed raw fixture metadata without going through the manual-edit marker writer.
        sqlx::query(
            "UPDATE import_preview_rows
             SET preview_payload = jsonb_set(preview_payload,
                 '{preview_matching_feedback,annotation}', $1::jsonb)
             WHERE id = $2 AND user_id = $3",
        )
        .bind(json!({"manual_fields": {"source_account_id": marker.clone()}}))
        .bind(f.id)
        .bind(user_id)
        .execute(&f.db.pool)
        .await?;
        let before = f.row();
        assert_eq!(before.preview_source_account_id, None);
        assert_eq!(
            before.preview_matching_feedback["annotation"]["manual_fields"]["source_account_id"],
            marker
        );
        let applied = f.apply(&suggestion, before.version)?;
        assert_eq!(applied.applied_fields, applied_fields);
        let after = f.row();
        assert_eq!(after.version, before.version + 1);
        assert_eq!(after.preview_source_account_id, expected_source);
        assert_eq!(after.category_id, Some(category));
        assert_eq!(after.preview_destination_account_id, Some(destination));
    }
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_identical_results_have_one_effect_and_one_event() -> Result<(), Box<dyn Error>>
{
    let f = fixture().await?;
    let spawn = || {
        let pool = f.db.pool.clone();
        let user = f.user;
        let id = f.id;
        let suggestion = f.suggestion();
        tokio::task::spawn_blocking(move || {
            apply_preview_llm_recommendation(
                &pool,
                &ImportPreviewLlmApplyRequest {
                    session_id: "atomic",
                    preview_id: id,
                    user_id: user,
                    expected_row_version: 1,
                    suggestion: &suggestion,
                    prompt_text: None,
                    llm_provider: None,
                    llm_model: None,
                },
            )
        })
    };
    let (a, b) = tokio::join!(spawn(), spawn());
    let a = a??;
    let b = b??;
    assert_eq!(a.event_id, b.event_id);
    assert_eq!(f.row().version, 2);
    assert_eq!(f.events().len(), 1);
    f.db.cleanup().await?;
    Ok(())
}
