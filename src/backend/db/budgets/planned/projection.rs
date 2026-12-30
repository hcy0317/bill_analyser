use super::*;
use bill_analyser_core::schedules::ScheduleRule;
use chrono::{DateTime, Duration, Utc};

pub(super) async fn append_rule_projections(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: i64,
    start: NaiveDate,
    end: NaiveDate,
    existing: &BTreeSet<(i64, NaiveDate)>,
    output: &mut PlannedSources,
) -> DbResult<()> {
    let plans=sqlx::query("SELECT t.*,(SELECT currency FROM accounts a WHERE a.user_id=t.user_id AND a.id::text=t.source_account_id) AS source_currency FROM transaction_templates t WHERE t.user_id=$1 AND t.template_type=2 AND t.enabled ORDER BY t.id LIMIT 1001").bind(user).fetch_all(&mut **tx).await?;
    if plans.len() > 1000 {
        output.complete = false;
        output.reason = Some("source_limit_reached");
    }
    for plan in plans.into_iter().take(1000) {
        let plan_id: i64 = plan.try_get("id")?;
        let amount: i64 = plan.try_get("source_amount_minor_units")?;
        let snapshot = json!({"name":plan.try_get::<String,_>("name")?,"type":plan.try_get::<Option<String>,_>("transaction_type")?,"categoryId":plan.try_get::<Option<String>,_>("category_id")?,"sourceAccountId":plan.try_get::<Option<String>,_>("source_account_id")?,"destinationAccountId":plan.try_get::<Option<String>,_>("destination_account_id")?,"tagIds":plan.try_get::<Value,_>("tag_ids")?,"sourceCurrency":plan.try_get::<Option<String>,_>("source_currency")?});
        let kind = plan
            .try_get::<Option<i32>, _>("scheduled_frequency_type")?
            .map(i64::from);
        let frequency = plan
            .try_get::<Option<String>, _>("scheduled_frequency")?
            .unwrap_or_default();
        let rule_start = plan
            .try_get::<Option<String>, _>("scheduled_start_date")?
            .unwrap_or_default();
        let rule_end = plan.try_get::<Option<String>, _>("scheduled_end_date")?;
        let offset: i32 = plan.try_get("utc_offset")?;
        let rule = ScheduleRule::parse(kind, &frequency, &rule_start, rule_end.as_deref());
        let floor: DateTime<Utc> = plan.try_get("occurrence_not_before")?;
        let floor = floor
            .checked_add_signed(Duration::minutes(i64::from(offset)))
            .map(|date| date.date_naive());
        if let (Ok(rule), Some(floor)) = (rule, floor) {
            if (-840..=840).contains(&offset) && amount >= 0 {
                let mut day = start.max(floor);
                while day <= end {
                    if rule.due_on(day) && !existing.contains(&(plan_id, day)) && amount > 0 {
                        if output.items.len() >= MAX_SOURCES {
                            output.complete = false;
                            output.reason = Some("source_limit_reached");
                            return Ok(());
                        }
                        output.items.push(PlannedSource {
                            occurrence_id: None,
                            plan_id,
                            original_date: Some(day),
                            expected_date: Some(day),
                            remaining: Some(amount),
                            snapshot: snapshot.clone(),
                        });
                    }
                    let Some(next) = day.succ_opt() else {
                        break;
                    };
                    day = next;
                }
                continue;
            }
        }
        output.items.push(PlannedSource {
            occurrence_id: None,
            plan_id,
            original_date: None,
            expected_date: None,
            remaining: None,
            snapshot,
        });
    }
    Ok(())
}
