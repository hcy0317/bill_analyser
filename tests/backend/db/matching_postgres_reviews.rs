use super::*;
use bill_analyser_db::matching::{review_postgres_transfer_candidate, TransferCandidateVersions};
#[path = "matching_postgres_allocations.rs"]
mod allocations;
#[path = "matching_postgres_relation_commands.rs"]
mod relation_commands;

#[tokio::test(flavor = "multi_thread")]
async fn accepted_formal_relation_survives_staging_cleanup_without_reposting_ledger(
) -> Result<(), Box<dyn Error>> {
    let Some(db) =
        postgres_test_support::isolated_postgres_database("durable_transfer_relation").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = prepare(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let expected = versions(pool, &f).await;
    let before: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    let accepted = review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "accept",
        &expected,
    )
    .await?;
    let relation = &accepted["pair"]["relation"];
    assert!(
        relation["groupId"].as_i64().is_some_and(|id| id > 0),
        "{accepted}"
    );
    assert_eq!(relation["status"], "accepted");
    assert_eq!(relation["members"].as_array().unwrap().len(), 2);
    assert_eq!(relation["members"][0]["amountMinorUnits"], -1575);
    assert_eq!(relation["members"][1]["amountMinorUnits"], 1575);
    let group_id = relation["groupId"].as_i64().unwrap();
    bill_analyser_db::clear_session_data(pool, &format!("matching-session-{}", f.user_id), user)?;
    let loaded = query_postgres_matching_bill_candidates_payload(pool, user, f.left_bill_id)
        .await?
        .unwrap();
    assert_eq!(loaded["linkedPair"]["relation"]["groupId"], group_id);
    let persisted: Option<i64> = sqlx::query_scalar(
        "SELECT session_id FROM import_decision_groups WHERE id=$1 AND user_id=$2",
    )
    .bind(group_id)
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(
        persisted, None,
        "formal relations are not fake import sessions"
    );
    delete_postgres_manual_matching_pair(
        pool,
        user,
        accepted["pair"]["id"].as_i64().unwrap(),
        Some(&expected_pair_state(&accepted["pair"])),
    )
    .await?;
    let status: String =
        sqlx::query_scalar("SELECT decision_status FROM import_decision_groups WHERE id=$1")
            .bind(group_id)
            .fetch_one(pool)
            .await?;
    assert_eq!(
        status, "rejected",
        "revoking the pair must revoke the durable relation in the same transaction"
    );
    let after: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(
        before, after,
        "relation mapping never writes a second ledger"
    );
    db.cleanup().await?;
    Ok(())
}

async fn prepare(pool: &PostgresPool) -> Result<MatchingFixture, Box<dyn Error>> {
    let f = seed_matching_fixture(pool).await?;
    sqlx::query("DELETE FROM matching_suppressions WHERE user_id=$1")
        .bind(f.user_id)
        .execute(pool)
        .await?;
    sqlx::query("UPDATE bills SET transaction_type=direction,target_account_id=NULL,transfer_target_account_id=NULL WHERE user_id=$1")
        .bind(f.user_id).execute(pool).await?;
    Ok(f)
}

async fn versions(pool: &PostgresPool, f: &MatchingFixture) -> TransferCandidateVersions {
    let value = query_postgres_matching_bill_candidates_payload(
        pool,
        UserId::new(f.user_id as u64).unwrap(),
        f.left_bill_id,
    )
    .await
    .unwrap()
    .unwrap();
    serde_json::from_value(value["candidates"][0]["expectedTransferState"].clone()).unwrap()
}

#[tokio::test]
async fn formal_reviews_are_atomic_versioned_idempotent_and_do_not_write_ledger(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("formal_reviews").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = prepare(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let expected = versions(pool, &f).await;
    let before: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    let accepted = review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "accept",
        &expected,
    )
    .await?;
    let replay = review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "accept",
        &expected,
    )
    .await?;
    assert_eq!(accepted["pair"]["id"], replay["pair"]["id"]);
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM matching_feedback_events WHERE user_id=$1")
            .bind(f.user_id)
            .fetch_one(pool)
            .await?;
    assert_eq!(count, 1);
    let after: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(before, after);
    assert_eq!(
        review_postgres_transfer_candidate(
            pool,
            user,
            f.left_bill_id,
            f.right_bill_id,
            "reject",
            &expected
        )
        .await
        .unwrap_err()
        .status_code(),
        409
    );
    let pair_id = accepted["pair"]["id"].as_i64().unwrap();
    sqlx::query("UPDATE matching_pairs SET metadata=metadata || '{\"original_evidence\":\"preserved\"}'::jsonb WHERE id=$1")
        .bind(pair_id).execute(pool).await?;
    delete_postgres_manual_matching_pair(
        pool,
        user,
        pair_id,
        Some(&expected_pair_state(&accepted["pair"])),
    )
    .await?;
    let renewed = review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "accept",
        &expected,
    )
    .await?;
    assert_eq!(
        renewed["pair"]["id"], pair_id,
        "reactivate the existing relation instead of violating UNIQUE"
    );
    let evidence: String =
        sqlx::query_scalar("SELECT metadata->>'original_evidence' FROM matching_pairs WHERE id=$1")
            .bind(pair_id)
            .fetch_one(pool)
            .await?;
    assert_eq!(evidence, "preserved");
    delete_postgres_manual_matching_pair(
        pool,
        user,
        pair_id,
        Some(&expected_pair_state(&renewed["pair"])),
    )
    .await?;
    sqlx::query("UPDATE matching_pairs SET metadata=metadata || '{\"source\":\"legacy-import\"}'::jsonb WHERE id=$1")
        .bind(pair_id).execute(pool).await?;
    assert_eq!(
        review_postgres_transfer_candidate(
            pool,
            user,
            f.left_bill_id,
            f.right_bill_id,
            "accept",
            &expected
        )
        .await
        .unwrap_err()
        .status_code(),
        409
    );
    sqlx::query("UPDATE matching_pairs SET metadata=metadata || '{\"source\":\"manual\"}'::jsonb WHERE id=$1")
        .bind(pair_id).execute(pool).await?;
    let rejected = review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "reject",
        &expected,
    )
    .await?;
    assert_eq!(rejected["suppressed"], true);
    review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "reject",
        &expected,
    )
    .await?;
    let suppressed: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM matching_suppressions WHERE user_id=$1")
            .bind(f.user_id)
            .fetch_one(pool)
            .await?;
    assert_eq!(suppressed, 1);
    for id in [f.left_bill_id, f.right_bill_id] {
        assert_eq!(
            query_postgres_matching_bill_candidates_payload(pool, user, id)
                .await?
                .unwrap()["candidates"],
            json!([])
        );
    }
    assert_eq!(
        review_postgres_transfer_candidate(
            pool,
            user,
            f.left_bill_id,
            f.right_bill_id,
            "accept",
            &expected
        )
        .await
        .unwrap_err()
        .status_code(),
        409
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn formal_reviews_reject_stale_foreign_invalid_and_changed_evidence(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("formal_review_stale").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = prepare(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let expected = versions(pool, &f).await;
    let invalid = TransferCandidateVersions {
        bill_version: 0,
        ..expected.clone()
    };
    assert_eq!(
        review_postgres_transfer_candidate(
            pool,
            user,
            f.left_bill_id,
            f.right_bill_id,
            "accept",
            &invalid
        )
        .await
        .unwrap_err()
        .status_code(),
        400
    );
    for (action, id, status) in [
        ("clear", f.right_bill_id, 400),
        ("accept", f.left_bill_id, 400),
        ("accept", i64::MAX, 404),
    ] {
        assert_eq!(
            review_postgres_transfer_candidate(pool, user, f.left_bill_id, id, action, &expected)
                .await
                .unwrap_err()
                .status_code(),
            status
        );
    }
    let other = UserId::new(insert_user(pool, "review-other").await? as u64).unwrap();
    assert_eq!(
        review_postgres_transfer_candidate(
            pool,
            other,
            f.left_bill_id,
            f.right_bill_id,
            "accept",
            &expected
        )
        .await
        .unwrap_err()
        .status_code(),
        404
    );
    for (table, id) in [
        ("bills", f.left_bill_id),
        ("bills", f.right_bill_id),
        ("accounts", f.wallet_account_id),
        ("accounts", f.bank_account_id),
    ] {
        sqlx::query(&format!("UPDATE {table} SET version=version+1 WHERE id=$1"))
            .bind(id)
            .execute(pool)
            .await?;
        assert_eq!(
            review_postgres_transfer_candidate(
                pool,
                user,
                f.left_bill_id,
                f.right_bill_id,
                "accept",
                &expected
            )
            .await
            .unwrap_err()
            .status_code(),
            409
        );
        sqlx::query(&format!("UPDATE {table} SET version=version-1 WHERE id=$1"))
            .bind(id)
            .execute(pool)
            .await?;
    }
    sqlx::query("UPDATE accounts SET is_active=false WHERE id=$1")
        .bind(f.wallet_account_id)
        .execute(pool)
        .await?;
    assert_eq!(
        review_postgres_transfer_candidate(
            pool,
            user,
            f.left_bill_id,
            f.right_bill_id,
            "accept",
            &expected
        )
        .await
        .unwrap_err()
        .status_code(),
        409
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM matching_pairs WHERE user_id=$1")
        .bind(f.user_id)
        .fetch_one(pool)
        .await?;
    assert_eq!(count, 0);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn manual_and_candidate_writers_cannot_double_claim_a_bill() -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("formal_review_race").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = prepare(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let expected = versions(pool, &f).await;
    let third:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id) SELECT user_id,occurred_at,amount_cents,direction,transaction_type,account_id,source_account_id FROM bills WHERE id=$1 RETURNING id").bind(f.right_bill_id).fetch_one(pool).await?;
    let (candidate, manual) = tokio::join!(
        review_postgres_transfer_candidate(
            pool,
            user,
            f.left_bill_id,
            f.right_bill_id,
            "accept",
            &expected
        ),
        create_postgres_manual_matching_pair(pool, user, f.left_bill_id, third, "transfer")
    );
    assert_eq!(
        usize::from(candidate.is_ok()) + usize::from(manual.is_ok()),
        1
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM matching_pairs WHERE user_id=$1 AND status='active'",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(count, 1);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn formal_review_audit_failure_rolls_back_pair_and_suppression() -> Result<(), Box<dyn Error>>
{
    let Some(db) =
        postgres_test_support::isolated_postgres_database("formal_review_rollback").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = prepare(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let expected = versions(pool, &f).await;
    sqlx::query("CREATE FUNCTION fail_review_event() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic audit failure'; END $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER fail_review_event BEFORE INSERT ON matching_feedback_events FOR EACH ROW EXECUTE FUNCTION fail_review_event()").execute(pool).await?;
    for action in ["accept", "reject"] {
        assert_eq!(
            review_postgres_transfer_candidate(
                pool,
                user,
                f.left_bill_id,
                f.right_bill_id,
                action,
                &expected
            )
            .await
            .unwrap_err()
            .status_code(),
            500
        );
        let count:i64=sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM matching_pairs WHERE user_id=$1)+(SELECT COUNT(*) FROM matching_suppressions WHERE user_id=$1)+(SELECT COUNT(*) FROM import_decision_groups WHERE user_id=$1 AND group_type='ledger_transfer')").bind(f.user_id).fetch_one(pool).await?;
        assert_eq!(count, 0, "failed audit must roll back {action}");
    }
    sqlx::query("DROP TRIGGER fail_review_event ON matching_feedback_events")
        .execute(pool)
        .await?;
    review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "accept",
        &expected,
    )
    .await?;
    db.cleanup().await?;
    Ok(())
}
