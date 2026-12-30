use super::*;
use bill_analyser_db::matching::MatchingPairExpectedState;

#[tokio::test]
async fn legacy_relation_mapping_is_bounded_idempotent_and_never_reposts_bills(
) -> Result<(), Box<dyn Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("relation_mapping").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = prepare(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let pair: i64 = sqlx::query_scalar("INSERT INTO matching_pairs(user_id,left_bill_id,right_bill_id,pair_type,status,metadata) VALUES($1,$2,$3,'transfer','active','{\"source\":\"manual\"}') RETURNING id")
        .bind(f.user_id).bind(f.left_bill_id).bind(f.right_bill_id).fetch_one(pool).await?;
    let before: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    use bill_analyser_db::matching::map_postgres_legacy_transfer_pairs;
    for limit in [0, 101] {
        assert_eq!(
            map_postgres_legacy_transfer_pairs(pool, user, 0, limit)
                .await
                .unwrap_err()
                .status_code(),
            400
        );
    }
    sqlx::query("CREATE FUNCTION fail_mapping_event() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic mapping failure'; END $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER fail_mapping_event BEFORE INSERT ON matching_feedback_events FOR EACH ROW WHEN (NEW.event_type='mapped') EXECUTE FUNCTION fail_mapping_event()").execute(pool).await?;
    assert_eq!(
        map_postgres_legacy_transfer_pairs(pool, user, 0, 1)
            .await
            .unwrap_err()
            .status_code(),
        500
    );
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM import_decision_groups WHERE group_type='ledger_transfer'",
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(
        remaining, 0,
        "group and pair mapping must roll back with audit failure"
    );
    sqlx::query("DROP TRIGGER fail_mapping_event ON matching_feedback_events")
        .execute(pool)
        .await?;
    let first = map_postgres_legacy_transfer_pairs(pool, user, 0, 1).await?;
    assert_eq!(first["mapped"], 1);
    assert_eq!(first["nextAfterId"], pair);
    assert_eq!(
        map_postgres_legacy_transfer_pairs(pool, user, 0, 1).await?["mapped"],
        0
    );
    let read = query_postgres_matching_bill_candidates_payload(pool, user, f.left_bill_id)
        .await?
        .unwrap();
    assert_eq!(read["linkedPair"]["version"], 2);
    assert_eq!(read["linkedPair"]["relation"]["kind"], "one_to_one");
    assert_eq!(
        read["linkedPair"]["relation"]["members"][0]["sourceEvidence"]["source_state"],
        "unknown"
    );
    let after: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills b WHERE user_id=$1",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(before, after);
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM matching_feedback_events WHERE user_id=$1 AND event_type='mapped' AND actor='system'").bind(f.user_id).fetch_one(pool).await?;
    assert_eq!(events, 1);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn revoke_requires_pair_and_group_versions_rolls_back_and_replays_once(
) -> Result<(), Box<dyn Error>> {
    let Some(db) =
        postgres_test_support::isolated_postgres_database("relation_revoke_versions").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = prepare(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let source = versions(pool, &f).await;
    let accepted = review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "accept",
        &source,
    )
    .await?;
    let pair = &accepted["pair"];
    let pair_id = pair["id"].as_i64().unwrap();
    let group_id = pair["relation"]["groupId"].as_i64().unwrap();
    let expected = expected_pair_state(pair);
    assert_eq!(
        delete_postgres_manual_matching_pair(pool, user, pair_id, None)
            .await
            .unwrap_err()
            .status_code(),
        428
    );
    for (token, status) in [
        (
            MatchingPairExpectedState {
                pair_version: 0,
                ..expected.clone()
            },
            400,
        ),
        (
            MatchingPairExpectedState {
                group_version: Some(0),
                ..expected.clone()
            },
            400,
        ),
        (
            MatchingPairExpectedState {
                group_version: None,
                ..expected.clone()
            },
            428,
        ),
        (
            MatchingPairExpectedState {
                pair_version: expected.pair_version + 1,
                ..expected.clone()
            },
            409,
        ),
        (
            MatchingPairExpectedState {
                group_version: Some(expected.group_version.unwrap() + 1),
                ..expected.clone()
            },
            409,
        ),
    ] {
        assert_eq!(
            delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&token))
                .await
                .unwrap_err()
                .status_code(),
            status
        );
    }
    let other = UserId::new(insert_user(pool, "revoke-foreign").await? as u64).unwrap();
    assert_eq!(
        delete_postgres_manual_matching_pair(pool, other, pair_id, Some(&expected))
            .await
            .unwrap_err()
            .status_code(),
        404
    );
    let snapshot: Value =
        sqlx::query_scalar("SELECT signal_payload FROM import_decision_groups WHERE id=$1")
            .bind(group_id)
            .fetch_one(pool)
            .await?;
    for invalid in [
        json!({"schemaVersion":2,"kind":"one_to_one"}),
        json!({"schemaVersion":1,"kind":"future_multi_leg"}),
    ] {
        sqlx::query("UPDATE import_decision_groups SET signal_payload=$2 WHERE id=$1")
            .bind(group_id)
            .bind(invalid)
            .execute(pool)
            .await?;
        assert_eq!(
            delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&expected))
                .await
                .unwrap_err()
                .status_code(),
            409
        );
    }
    sqlx::query("UPDATE import_decision_groups SET signal_payload=$2 WHERE id=$1")
        .bind(group_id)
        .bind(snapshot)
        .execute(pool)
        .await?;
    sqlx::query("CREATE FUNCTION fail_clear_event() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic clear failure'; END $$").execute(pool).await?;
    sqlx::query("CREATE TRIGGER fail_clear_event BEFORE INSERT ON matching_feedback_events FOR EACH ROW WHEN (NEW.event_type='clear') EXECUTE FUNCTION fail_clear_event()").execute(pool).await?;
    assert_eq!(
        delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&expected))
            .await
            .unwrap_err()
            .status_code(),
        500
    );
    let unchanged = query_postgres_matching_bill_candidates_payload(pool, user, f.left_bill_id)
        .await?
        .unwrap();
    assert_eq!(unchanged["linkedPair"]["version"], expected.pair_version);
    assert_eq!(
        unchanged["linkedPair"]["relation"]["groupVersion"],
        expected.group_version.unwrap()
    );
    assert_eq!(unchanged["linkedPair"]["relation"]["status"], "accepted");
    sqlx::query("DROP TRIGGER fail_clear_event ON matching_feedback_events")
        .execute(pool)
        .await?;
    let cleared =
        delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&expected)).await?;
    assert_eq!(cleared["replayed"], false);
    assert_eq!(cleared["pair"]["relation"]["status"], "rejected");
    assert_eq!(
        delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&expected)).await?
            ["replayed"],
        true
    );
    sqlx::query("UPDATE import_decision_groups SET signal_payload=jsonb_set(signal_payload,'{schemaVersion}','2') WHERE id=$1").bind(group_id).execute(pool).await?;
    assert_eq!(
        review_postgres_transfer_candidate(
            pool,
            user,
            f.left_bill_id,
            f.right_bill_id,
            "accept",
            &source
        )
        .await
        .unwrap_err()
        .status_code(),
        409
    );
    sqlx::query("UPDATE import_decision_groups SET signal_payload=jsonb_set(signal_payload,'{schemaVersion}','1') WHERE id=$1").bind(group_id).execute(pool).await?;
    let renewed = review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "accept",
        &source,
    )
    .await?;
    assert_eq!(
        delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&expected))
            .await
            .unwrap_err()
            .status_code(),
        409,
        "an old clear cannot revoke the reactivated relation"
    );
    let current = expected_pair_state(&renewed["pair"]);
    let (first, second) = tokio::join!(
        delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&current)),
        delete_postgres_manual_matching_pair(pool, user, pair_id, Some(&current))
    );
    let results = [first?, second?];
    assert_eq!(
        results
            .iter()
            .filter(|value| value["replayed"] == false)
            .count(),
        1
    );
    let events: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM matching_feedback_events WHERE user_id=$1 AND event_type='clear'",
    )
    .bind(f.user_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(events, 2);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn durable_group_scope_and_pair_owner_are_database_invariants() -> Result<(), Box<dyn Error>>
{
    let Some(db) =
        postgres_test_support::isolated_postgres_database("relation_scope_constraints").await?
    else {
        return Ok(());
    };
    let pool = &db.pool;
    let f = prepare(pool).await?;
    let user = UserId::new(f.user_id as u64).unwrap();
    let source = versions(pool, &f).await;
    let accepted = review_postgres_transfer_candidate(
        pool,
        user,
        f.left_bill_id,
        f.right_bill_id,
        "accept",
        &source,
    )
    .await?;
    for (kind, session) in [("ledger_transfer", Some(f.session_id)), ("duplicate", None)] {
        let error=sqlx::query("INSERT INTO import_decision_groups(user_id,session_id,group_type,group_key) VALUES($1,$2,$3,'invalid-scope')")
            .bind(f.user_id).bind(session).bind(kind).execute(pool).await.unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
    }
    let other = insert_user(pool, "group-owner-other").await?;
    let foreign:i64=sqlx::query_scalar("INSERT INTO import_decision_groups(user_id,session_id,group_type,group_key) VALUES($1,NULL,'ledger_transfer','foreign') RETURNING id")
        .bind(other).fetch_one(pool).await?;
    let error = sqlx::query("UPDATE matching_pairs SET decision_group_id=$2 WHERE id=$1")
        .bind(accepted["pair"]["id"].as_i64())
        .bind(foreign)
        .execute(pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23503")
    );
    sqlx::query("UPDATE bills SET version=version+1 WHERE id=$1")
        .bind(f.left_bill_id)
        .execute(pool)
        .await?;
    let read = query_postgres_matching_bill_candidates_payload(pool, user, f.left_bill_id)
        .await?
        .unwrap();
    assert_eq!(read["linkedPair"]["relation"]["stale"], true);
    db.cleanup().await?;
    Ok(())
}
