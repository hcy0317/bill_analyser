use bill_analyser_db::schedule_occurrences::matches::{
    link_occurrence_bill, occurrence_match_report, unlink_occurrence_bill, LinkOccurrenceBill,
};
use serde_json::json;
use std::error::Error;
mod postgres_test_support;

#[tokio::test]
async fn allocation_requires_current_versions_currency_and_explicit_transfer_legs(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::schedule_occurrences::matches::occurrence_bill_candidates;
    let db = postgres_test_support::isolated_postgres_database("period_evidence")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('period-evidence') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let source: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'cash','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let target: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'savings','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let snapshot = json!({"type":4,"sourceCurrency":"CNY","sourceAccountId":source.to_string(),"destinationAccountId":target.to_string()});
    let period:i64=sqlx::query_scalar("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,1,'2026-10-01','2026-10-01',10000,$2) RETURNING id").bind(user).bind(&snapshot).fetch_one(&db.pool).await?;
    let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id) VALUES($1,'2026-10-01Z',-10000,'expense','transfer',$2,$3) RETURNING id").bind(user).bind(source).bind(target).fetch_one(&db.pool).await?;
    let command = LinkOccurrenceBill {
        operation_key: "transfer".into(),
        expected_version: 1,
        bill_id: bill,
        expected_bill_version: 1,
        amount_cents: 6000,
        effect: "payment".into(),
    };
    for bad in [
        LinkOccurrenceBill {
            operation_key: " ".into(),
            ..command.clone()
        },
        LinkOccurrenceBill {
            amount_cents: 0,
            ..command.clone()
        },
        LinkOccurrenceBill {
            expected_version: 0,
            ..command.clone()
        },
        LinkOccurrenceBill {
            expected_bill_version: 0,
            ..command.clone()
        },
        LinkOccurrenceBill {
            effect: "guess".into(),
            ..command.clone()
        },
        LinkOccurrenceBill {
            expected_version: 2,
            ..command.clone()
        },
        LinkOccurrenceBill {
            expected_bill_version: 2,
            ..command.clone()
        },
        LinkOccurrenceBill {
            effect: "refund".into(),
            ..command.clone()
        },
    ] {
        assert!(link_occurrence_bill(&db.pool, user, period, &bad)
            .await
            .is_err());
    }
    assert!(link_occurrence_bill(&db.pool, user + 1, period, &command)
        .await?
        .is_none());
    assert!(link_occurrence_bill(&db.pool, user, period + 100, &command)
        .await?
        .is_none());
    for bad_snapshot in [
        json!({}),
        json!({"type":"4","sourceCurrency":"USD"}),
        json!({"type":"unknown","sourceCurrency":"CNY"}),
        json!({"type":"4","sourceCurrency":"CNY"}),
    ] {
        sqlx::query("UPDATE schedule_occurrences SET template_snapshot=$2 WHERE id=$1")
            .bind(period)
            .bind(bad_snapshot)
            .execute(&db.pool)
            .await?;
        assert!(link_occurrence_bill(&db.pool, user, period, &command)
            .await
            .is_err());
    }
    sqlx::query(
        "UPDATE schedule_occurrences SET template_snapshot=$2,status='skipped' WHERE id=$1",
    )
    .bind(period)
    .bind(&snapshot)
    .execute(&db.pool)
    .await?;
    assert!(link_occurrence_bill(&db.pool, user, period, &command)
        .await
        .is_err());
    sqlx::query("UPDATE schedule_occurrences SET status='pending' WHERE id=$1")
        .bind(period)
        .execute(&db.pool)
        .await?;
    sqlx::query("UPDATE accounts SET is_active=false WHERE id=$1")
        .bind(source)
        .execute(&db.pool)
        .await?;
    assert!(link_occurrence_bill(&db.pool, user, period, &command)
        .await
        .is_err());
    sqlx::query("UPDATE accounts SET is_active=true WHERE id=$1")
        .bind(source)
        .execute(&db.pool)
        .await?;
    for currency in [json!("USD"), json!(true)] {
        sqlx::query("UPDATE bills SET standard_payload=jsonb_build_object('currency',$2::jsonb) WHERE id=$1").bind(bill).bind(currency).execute(&db.pool).await?;
        assert!(link_occurrence_bill(&db.pool, user, period, &command)
            .await
            .is_err());
        assert!(
            !occurrence_bill_candidates(&db.pool, user, period, Some(bill), 0)
                .await?
                .unwrap()
                .items[0]
                .payment_eligible
        );
    }
    sqlx::query("UPDATE bills SET standard_payload='{}',target_account_id=NULL WHERE id=$1")
        .bind(bill)
        .execute(&db.pool)
        .await?;
    assert!(link_occurrence_bill(&db.pool, user, period, &command)
        .await
        .is_err());
    sqlx::query("UPDATE bills SET target_account_id=$2 WHERE id=$1")
        .bind(bill)
        .bind(target)
        .execute(&db.pool)
        .await?;
    let paid = link_occurrence_bill(&db.pool, user, period, &command)
        .await?
        .unwrap();
    assert_eq!(paid.amounts.remaining_amount_cents, Some(4000));
    let duplicate = LinkOccurrenceBill {
        operation_key: "duplicate".into(),
        expected_version: 2,
        amount_cents: 100,
        ..command.clone()
    };
    assert!(link_occurrence_bill(&db.pool, user, period, &duplicate)
        .await
        .is_err());
    let reverse:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id) VALUES($1,'2026-10-02Z',-1000,'expense','transfer',$2,$3) RETURNING id").bind(user).bind(target).bind(source).fetch_one(&db.pool).await?;
    let refund = LinkOccurrenceBill {
        operation_key: "reverse".into(),
        expected_version: 2,
        bill_id: reverse,
        amount_cents: 1000,
        effect: "refund".into(),
        ..command
    };
    let candidate = occurrence_bill_candidates(&db.pool, user, period, Some(reverse), 0)
        .await?
        .unwrap();
    assert!(candidate.items[0].refund_eligible);
    assert!(!candidate.items[0].payment_eligible);
    assert_eq!(
        link_occurrence_bill(&db.pool, user, period, &refund)
            .await?
            .unwrap()
            .amounts
            .remaining_amount_cents,
        Some(5000)
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn allocation_races_audit_rollback_and_hard_delete_preserve_real_ledger(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("period_races")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('period-races') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'cash','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let mut periods = Vec::new();
    for index in 1..=3 {
        periods.push(sqlx::query_scalar::<_,i64>("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,$2,'2026-10-01','2026-10-01',10000,$3) RETURNING id")
            .bind(user).bind(index as i64).bind(json!({"type":"3","sourceCurrency":"CNY","sourceAccountId":account.to_string()})).fetch_one(&db.pool).await?);
    }
    let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES($1,'2026-10-01Z',-10000,'expense','expense',$2) RETURNING id").bind(user).bind(account).fetch_one(&db.pool).await?;
    let command = LinkOccurrenceBill {
        operation_key: "race-a".into(),
        expected_version: 1,
        bill_id: bill,
        expected_bill_version: 1,
        amount_cents: 7000,
        effect: "payment".into(),
    };
    let second = LinkOccurrenceBill {
        operation_key: "race-b".into(),
        ..command.clone()
    };
    let (a, b) = tokio::join!(
        link_occurrence_bill(&db.pool, user, periods[0], &command),
        link_occurrence_bill(&db.pool, user, periods[1], &second)
    );
    assert_ne!(
        a.is_ok(),
        b.is_ok(),
        "only one period can occupy the same money"
    );
    let (winner, winning) = if a.is_ok() {
        (periods[0], command.clone())
    } else {
        (periods[1], second)
    };
    let report = occurrence_match_report(&db.pool, user, winner)
        .await?
        .unwrap();
    assert_eq!(report.amounts.matched_amount_cents, Some(7000));
    let (a, b) = tokio::join!(
        link_occurrence_bill(&db.pool, user, winner, &winning),
        link_occurrence_bill(&db.pool, user, winner, &winning)
    );
    assert_eq!(a?.unwrap().version, 2);
    assert_eq!(b?.unwrap().version, 2);
    let changed = LinkOccurrenceBill {
        amount_cents: 6000,
        ..winning.clone()
    };
    assert!(link_occurrence_bill(&db.pool, user, winner, &changed)
        .await
        .is_err());
    assert!(
        unlink_occurrence_bill(&db.pool, user, winner, report.matches[0].id, 1)
            .await
            .is_err()
    );
    assert!(
        unlink_occurrence_bill(&db.pool, user, winner, report.matches[0].id, 0)
            .await
            .is_err()
    );
    assert!(
        unlink_occurrence_bill(&db.pool, user + 1, winner, report.matches[0].id, 2)
            .await?
            .is_none()
    );
    // Failing audit storage rolls back the allocation AND the period version.
    sqlx::query("CREATE FUNCTION reject_period_audit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'audit unavailable'; END $$").execute(&db.pool).await?;
    sqlx::query("CREATE TRIGGER reject_period_audit BEFORE INSERT ON schedule_occurrence_events FOR EACH ROW EXECUTE FUNCTION reject_period_audit()").execute(&db.pool).await?;
    let rest = LinkOccurrenceBill {
        operation_key: "audit-retry".into(),
        amount_cents: 3000,
        ..command.clone()
    };
    assert!(link_occurrence_bill(&db.pool, user, periods[2], &rest)
        .await
        .is_err());
    assert_eq!(
        occurrence_match_report(&db.pool, user, periods[2])
            .await?
            .unwrap()
            .version,
        1
    );
    assert!(
        unlink_occurrence_bill(&db.pool, user, winner, report.matches[0].id, 2)
            .await
            .is_err()
    );
    assert!(
        occurrence_match_report(&db.pool, user, winner)
            .await?
            .unwrap()
            .matches[0]
            .active
    );
    sqlx::query("DROP TRIGGER reject_period_audit ON schedule_occurrence_events")
        .execute(&db.pool)
        .await?;
    assert_eq!(
        link_occurrence_bill(&db.pool, user, periods[2], &rest)
            .await?
            .unwrap()
            .version,
        2
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills WHERE user_id=$1")
        .bind(user)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(count, 1);
    sqlx::query("DELETE FROM bills WHERE id=$1")
        .bind(bill)
        .execute(&db.pool)
        .await?;
    let deleted = occurrence_match_report(&db.pool, user, winner)
        .await?
        .unwrap();
    assert_eq!(deleted.amounts.remaining_amount_cents, Some(10000));
    assert_eq!(deleted.matches[0].bill_id, None);
    assert_eq!(deleted.matches[0].bill_identity, bill);
    assert_eq!(deleted.matches[0].evidence_state, "deleted");
    let removed = unlink_occurrence_bill(&db.pool, user, winner, report.matches[0].id, 2)
        .await?
        .unwrap();
    assert!(!removed.matches[0].active);
    assert_eq!(
        unlink_occurrence_bill(&db.pool, user, winner, report.matches[0].id, 2)
            .await?
            .unwrap()
            .version,
        3
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn actual_candidates_are_bounded_and_direct_lookup_supports_early_or_late_bills(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::schedule_occurrences::matches::{
        occurrence_bill_candidates, occurrence_match_report_page,
    };
    let db = postgres_test_support::isolated_postgres_database("period_candidates")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('period-candidates') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'cash','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let period:i64=sqlx::query_scalar("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,1,'2026-10-01','2026-10-01',10000,$2) RETURNING id")
        .bind(user).bind(json!({"type":"3","sourceCurrency":"CNY","sourceAccountId":account.to_string(),"utcOffset":480})).fetch_one(&db.pool).await?;
    sqlx::query("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) SELECT $1,'2026-10-04Z',-100,'expense','expense',$2 FROM generate_series(1,51)").bind(user).bind(account).execute(&db.pool).await?;
    let late:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES($1,'2027-01-01Z',-200,'expense','expense',$2) RETURNING id").bind(user).bind(account).fetch_one(&db.pool).await?;
    let first = occurrence_bill_candidates(&db.pool, user, period, None, 0)
        .await?
        .unwrap();
    assert_eq!(first.items.len(), 50);
    assert!(first.has_more);
    let second = occurrence_bill_candidates(&db.pool, user, period, None, 50)
        .await?
        .unwrap();
    assert_eq!(second.items.len(), 1);
    assert!(!second.has_more);
    let explicit = occurrence_bill_candidates(&db.pool, user, period, Some(late), 0)
        .await?
        .unwrap();
    assert_eq!(explicit.items[0].available_amount_cents, Some(200));
    assert!(
        occurrence_bill_candidates(&db.pool, user + 1, period, None, 0)
            .await?
            .is_none()
    );
    assert!(
        occurrence_bill_candidates(&db.pool, user, period, Some(-1), 0)
            .await
            .is_err()
    );
    assert!(occurrence_bill_candidates(&db.pool, user, period, None, -1)
        .await
        .is_err());
    assert!(occurrence_match_report_page(&db.pool, user, period, -1)
        .await
        .is_err());
    sqlx::query("INSERT INTO schedule_occurrence_matches(user_id,occurrence_id,bill_id,bill_identity,amount_cents,effect,bill_snapshot,operation_key,command) SELECT $1,$2,id,id,1,'payment',jsonb_build_object('sourceAccountId',$3::text,'targetAccountId',NULL,'currency','CNY','direction','expense','transactionType','expense'),'fixture-'||id,'{}'::jsonb FROM bills WHERE user_id=$1 AND id<>$4")
        .bind(user).bind(period).bind(account.to_string()).bind(late).execute(&db.pool).await?;
    let report = occurrence_match_report(&db.pool, user, period)
        .await?
        .unwrap();
    assert_eq!(report.matches.len(), 50);
    assert!(report.has_more_matches);
    assert_eq!(report.amounts.remaining_amount_cents, Some(9949));
    let report = occurrence_match_report_page(&db.pool, user, period, 50)
        .await?
        .unwrap();
    assert_eq!(report.matches.len(), 1);
    assert!(!report.has_more_matches);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn active_and_completed_views_follow_partial_refunds_and_real_source_deletion(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::schedule_occurrences::{
        list_occurrences, update_occurrence, OccurrenceChange,
    };
    let db = postgres_test_support::isolated_postgres_database("period_views")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('period-views') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let account:i64=sqlx::query_scalar("INSERT INTO accounts(user_id,name,currency,balance_cents) VALUES($1,'cash','CNY',100000) RETURNING id").bind(user).fetch_one(&db.pool).await?;
    let period:i64=sqlx::query_scalar("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,1,'2026-10-01','2026-10-01',10000,$2) RETURNING id")
        .bind(user).bind(json!({"type":"3","sourceCurrency":"CNY","sourceAccountId":account.to_string()})).fetch_one(&db.pool).await?;
    let payment:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES($1,'2026-09-01T00:00:00Z',-12000,'expense','expense',$2) RETURNING id").bind(user).bind(account).fetch_one(&db.pool).await?;
    let refund:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES($1,'2026-12-01T00:00:00Z',5000,'income','income',$2) RETURNING id").bind(user).bind(account).fetch_one(&db.pool).await?;
    assert_eq!(
        list_occurrences(&db.pool, user, Some("active"), 50, 0)
            .await?
            .len(),
        1
    );
    let command = LinkOccurrenceBill {
        operation_key: "full-payment".into(),
        expected_version: 1,
        bill_id: payment,
        expected_bill_version: 1,
        amount_cents: 12000,
        effect: "payment".into(),
    };
    let paid = link_occurrence_bill(&db.pool, user, period, &command)
        .await?
        .unwrap();
    assert_eq!(paid.amounts.overpayment_cents, Some(2000));
    assert!(list_occurrences(&db.pool, user, Some("active"), 50, 0)
        .await?
        .is_empty());
    let completed = list_occurrences(&db.pool, user, Some("completed"), 50, 0).await?;
    let complete = serde_json::to_value(&completed[0])?;
    assert_eq!(complete["remainingAmountCents"], 0);
    assert_eq!(complete["matchedAmountCents"], 12000);
    let skip_paid = OccurrenceChange {
        expected_version: 2,
        status: Some("skipped".into()),
        amount_cents: None,
        expected_date: None,
        comment: None,
    };
    update_occurrence(&db.pool, user, period, &skip_paid).await?;
    let restore = OccurrenceChange {
        expected_version: 3,
        status: Some("pending".into()),
        amount_cents: None,
        expected_date: None,
        comment: None,
    };
    assert_eq!(
        update_occurrence(&db.pool, user, period, &restore)
            .await?
            .unwrap()
            .status,
        "to_match",
        "restoring allocated periods must preserve their matching stage"
    );
    assert!(list_occurrences(&db.pool, user, Some("active"), 50, 0)
        .await?
        .is_empty());
    let reversal = LinkOccurrenceBill {
        operation_key: "partial-refund".into(),
        expected_version: 4,
        bill_id: refund,
        expected_bill_version: 1,
        amount_cents: 5000,
        effect: "refund".into(),
    };
    assert_eq!(
        link_occurrence_bill(&db.pool, user, period, &reversal)
            .await?
            .unwrap()
            .amounts
            .remaining_amount_cents,
        Some(3000)
    );
    assert_eq!(
        list_occurrences(&db.pool, user, Some("active"), 50, 0)
            .await?
            .len(),
        1
    );
    sqlx::query("UPDATE bills SET is_deleted=true,version=version+1 WHERE id=$1")
        .bind(payment)
        .execute(&db.pool)
        .await?;
    let active =
        serde_json::to_value(&list_occurrences(&db.pool, user, Some("active"), 50, 0).await?[0])?;
    assert_eq!(active["remainingAmountCents"], 10000);
    let skip = OccurrenceChange {
        expected_version: 5,
        status: Some("skipped".into()),
        amount_cents: None,
        expected_date: None,
        comment: None,
    };
    update_occurrence(&db.pool, user, period, &skip).await?;
    assert!(list_occurrences(&db.pool, user, Some("active"), 50, 0)
        .await?
        .is_empty());
    let balance: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id=$1")
        .bind(account)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(balance, 100000);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn allocations_split_real_amounts_replay_without_resurrection_and_recalculate_after_source_changes(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("period_matches")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('period-matches') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'cash','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let period:i64=sqlx::query_scalar("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,1,'2026-10-01','2026-10-01',10000,$2) RETURNING id")
        .bind(user).bind(json!({"type":"3","sourceCurrency":"CNY","sourceAccountId":account.to_string()})).fetch_one(&db.pool).await?;
    let other:i64=sqlx::query_scalar("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,1,'2026-11-01','2026-11-01',10000,$2) RETURNING id")
        .bind(user).bind(json!({"type":"3","sourceCurrency":"CNY","sourceAccountId":account.to_string()})).fetch_one(&db.pool).await?;
    let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES($1,'2026-10-04Z',-8000,'expense','expense',$2) RETURNING id").bind(user).bind(account).fetch_one(&db.pool).await?;
    let command = LinkOccurrenceBill {
        operation_key: "payment-one".into(),
        expected_version: 1,
        bill_id: bill,
        expected_bill_version: 1,
        amount_cents: 6000,
        effect: "payment".into(),
    };
    let linked = link_occurrence_bill(&db.pool, user, period, &command)
        .await?
        .unwrap();
    assert_eq!(linked.amounts.remaining_amount_cents, Some(4000));
    assert_eq!(linked.version, 2);
    assert_eq!(
        link_occurrence_bill(&db.pool, user, period, &command)
            .await?
            .unwrap()
            .version,
        2
    );
    let over = LinkOccurrenceBill {
        operation_key: "over-capacity".into(),
        amount_cents: 3000,
        ..command.clone()
    };
    assert!(link_occurrence_bill(&db.pool, user, other, &over)
        .await
        .is_err());
    let rest = LinkOccurrenceBill {
        operation_key: "rest".into(),
        amount_cents: 2000,
        ..command.clone()
    };
    assert_eq!(
        link_occurrence_bill(&db.pool, user, other, &rest)
            .await?
            .unwrap()
            .amounts
            .remaining_amount_cents,
        Some(8000)
    );
    assert!(occurrence_match_report(&db.pool, user + 1, period)
        .await?
        .is_none());
    sqlx::query("UPDATE bills SET standard_payload=jsonb_build_object('currency','USD'),version=version+1 WHERE id=$1").bind(bill).execute(&db.pool).await?;
    assert_eq!(
        occurrence_match_report(&db.pool, user, period)
            .await?
            .unwrap()
            .amounts
            .remaining_amount_cents,
        None,
        "source currency must not silently follow account currency"
    );
    sqlx::query("UPDATE bills SET standard_payload=jsonb_build_object('currency','CNY'),version=version+1 WHERE id=$1").bind(bill).execute(&db.pool).await?;
    assert_eq!(
        occurrence_match_report(&db.pool, user, period)
            .await?
            .unwrap()
            .amounts
            .remaining_amount_cents,
        Some(4000)
    );
    // More actual money does not rewrite explicit allocation amounts.
    sqlx::query("UPDATE bills SET amount_cents=-9000,version=version+1 WHERE id=$1")
        .bind(bill)
        .execute(&db.pool)
        .await?;
    assert_eq!(
        occurrence_match_report(&db.pool, user, period)
            .await?
            .unwrap()
            .amounts
            .remaining_amount_cents,
        Some(4000)
    );
    // A reduction below shared capacity is ambiguous, never a forged numeric remainder.
    sqlx::query("UPDATE bills SET amount_cents=-7000,version=version+1 WHERE id=$1")
        .bind(bill)
        .execute(&db.pool)
        .await?;
    assert_eq!(
        occurrence_match_report(&db.pool, user, period)
            .await?
            .unwrap()
            .amounts
            .remaining_amount_cents,
        None
    );
    sqlx::query("UPDATE bills SET is_deleted=true,version=version+1 WHERE id=$1")
        .bind(bill)
        .execute(&db.pool)
        .await?;
    assert_eq!(
        occurrence_match_report(&db.pool, user, period)
            .await?
            .unwrap()
            .amounts
            .remaining_amount_cents,
        Some(10000)
    );
    let removed = unlink_occurrence_bill(&db.pool, user, period, linked.matches[0].id, 2)
        .await?
        .unwrap();
    assert_eq!(removed.version, 3);
    assert_eq!(
        link_occurrence_bill(&db.pool, user, period, &command)
            .await?
            .unwrap()
            .version,
        3,
        "replay must not reactivate revoked allocation"
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills")
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(count, 1, "no new formal transactions");
    db.cleanup().await?;
    Ok(())
}
