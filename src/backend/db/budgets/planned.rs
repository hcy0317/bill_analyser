//! Read-only plan projection. It neither discovers durable occurrences nor writes ledger entries.
use super::{record_text, resolve_budget_execution_window, BudgetExecutionFilters, BudgetRecord};
use crate::{DbError, DbResult, PostgresPool};
use bill_analyser_core::TransactionType;
use chrono::NaiveDate;
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::{BTreeMap, BTreeSet};

mod projection;
const MAX_SOURCES: usize = 10_000;

pub(super) struct PlannedSource {
    occurrence_id: Option<i64>,
    plan_id: i64,
    original_date: Option<NaiveDate>,
    expected_date: Option<NaiveDate>,
    remaining: Option<i64>,
    snapshot: Value,
}

pub(super) struct PlannedSources {
    items: Vec<PlannedSource>,
    complete: bool,
    reason: Option<&'static str>,
}

fn invalid(message: &str) -> DbError {
    DbError::InvalidOperation(message.into())
}
fn date(value: Option<String>) -> Option<NaiveDate> {
    value.and_then(|value| NaiveDate::parse_from_str(value.get(..10)?, "%Y-%m-%d").ok())
}
fn id(value: Option<&Value>) -> Option<i64> {
    value.and_then(|value| value.as_i64().or_else(|| value.as_str()?.parse().ok()))
}

pub(super) async fn load_planned_sources(
    pool: &PostgresPool,
    user: i64,
    budgets: &[BudgetRecord],
    filters: &BudgetExecutionFilters,
) -> DbResult<PlannedSources> {
    let mut output = PlannedSources {
        items: Vec::new(),
        complete: true,
        reason: None,
    };
    if budgets.is_empty() {
        return Ok(output);
    }
    let windows = budgets
        .iter()
        .map(|budget| resolve_budget_execution_window(budget, filters))
        .collect::<Vec<_>>();
    let starts = windows
        .iter()
        .map(|(start, _)| date(start.clone()))
        .collect::<Option<Vec<_>>>();
    let ends = windows
        .iter()
        .map(|(_, end)| date(end.clone()))
        .collect::<Option<Vec<_>>>();
    let range = starts
        .zip(ends)
        .and_then(|(starts, ends)| Some((*starts.iter().min()?, *ends.iter().max()?)));
    let Some((start, end)) =
        range.filter(|(start, end)| end >= start && (*end - *start).num_days() < 366)
    else {
        output.complete = false;
        output.reason = Some("bounded_period_required");
        return Ok(output);
    };
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    // Include original identities even when the user moved or skipped a period outside this window.
    let rows=sqlx::query("SELECT * FROM schedule_occurrences WHERE user_id=$1 AND (expected_date BETWEEN $2 AND $3 OR occurrence_date BETWEEN $2 AND $3) ORDER BY id LIMIT 5001")
        .bind(user).bind(start).bind(end).fetch_all(&mut *tx).await?;
    if rows.len() > 5000 {
        output.complete = false;
        output.reason = Some("source_limit_reached");
    }
    let periods = rows
        .iter()
        .map(|row| {
            Ok((
                row.try_get::<i64, _>("id")?,
                row.try_get::<i64, _>("amount_cents")?,
            ))
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let mut amounts =
        crate::schedule_occurrences::matches::period_amounts_on_tx(&mut tx, user, &periods).await?;
    let mut existing = BTreeSet::new();
    for row in rows {
        let period: i64 = row.try_get("id")?;
        let plan: i64 = row.try_get("plan_identity")?;
        let original: NaiveDate = row.try_get("occurrence_date")?;
        let expected: NaiveDate = row.try_get("expected_date")?;
        existing.insert((plan, original));
        if row.try_get::<String, _>("status")? == "skipped" || expected < start || expected > end {
            continue;
        }
        let remaining = amounts
            .remove(&period)
            .ok_or_else(|| invalid("missing occurrence amounts"))?
            .remaining_amount_cents;
        if remaining == Some(0) {
            continue;
        }
        output.items.push(PlannedSource {
            occurrence_id: Some(period),
            plan_id: plan,
            original_date: Some(original),
            expected_date: Some(expected),
            remaining,
            snapshot: row.try_get("template_snapshot")?,
        });
    }
    projection::append_rule_projections(&mut tx, user, start, end, &existing, &mut output).await?;
    tx.commit().await?;
    Ok(output)
}

struct IndexedSource<'a> {
    source: &'a PlannedSource,
    sub_category: Option<&'a str>,
    currency: Option<&'a str>,
    remaining: Option<i64>,
}

pub(super) struct PlannedIndex<'a> {
    items: Vec<IndexedSource<'a>>,
    by_category: BTreeMap<Option<&'a str>, BTreeSet<usize>>,
    complete: bool,
    reason: Option<&'static str>,
}

impl PlannedSources {
    pub(super) fn index<'a>(
        &'a self,
        filters: &BudgetExecutionFilters,
        categories: &'a [Value],
    ) -> PlannedIndex<'a> {
        let mut index = PlannedIndex {
            items: Vec::new(),
            by_category: BTreeMap::new(),
            complete: self.complete,
            reason: self.reason,
        };
        let category_map = categories
            .iter()
            .filter_map(|row| Some((id(row.get("id"))?, row)))
            .collect::<BTreeMap<_, _>>();
        let expected_type = if filters.budget_type == 5 {
            TransactionType::Investment
        } else {
            TransactionType::Expense
        };
        // Type, account and tag constraints are identical for every budget in this request.
        for source in &self.items {
            let raw_type = source
                .snapshot
                .get("type")
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string())
                })
                .unwrap_or_default();
            let kind = TransactionType::from_backend_name(&raw_type).ok();
            if kind.is_some_and(|kind| kind != expected_type) {
                continue;
            }
            if let Some(accounts) = filters.account_ids.as_ref().filter(|ids| !ids.is_empty()) {
                if !["sourceAccountId", "destinationAccountId"]
                    .iter()
                    .any(|key| {
                        id(source.snapshot.get(key)).is_some_and(|id| accounts.contains(&id))
                    })
                {
                    continue;
                }
            }
            if let Some(tags) = filters.tag_ids.as_ref().filter(|ids| !ids.is_empty()) {
                if !source
                    .snapshot
                    .get("tagIds")
                    .and_then(Value::as_array)
                    .is_some_and(|values| {
                        values
                            .iter()
                            .any(|value| id(Some(value)).is_some_and(|id| tags.contains(&id)))
                    })
                {
                    continue;
                }
            }
            let identity =
                id(source.snapshot.get("categoryId")).and_then(|id| category_map.get(&id));
            let currency = source
                .snapshot
                .get("sourceCurrency")
                .and_then(Value::as_str)
                .filter(|value| {
                    value.len() == 3 && value.bytes().all(|byte| byte.is_ascii_uppercase())
                });
            let remaining = if identity.is_none() || kind.is_none() || currency.is_none() {
                None
            } else {
                source.remaining
            };
            let main = identity.and_then(|row| row["main_category"].as_str());
            let sub_category = identity.and_then(|row| row["sub_category"].as_str());
            index
                .by_category
                .entry(main)
                .or_default()
                .insert(index.items.len());
            index.items.push(IndexedSource {
                source,
                sub_category,
                currency,
                remaining,
            });
        }
        index
    }
}

impl PlannedIndex<'_> {
    pub(super) fn for_budget(
        &self,
        budget: &BudgetRecord,
        filters: &BudgetExecutionFilters,
    ) -> DbResult<Value> {
        let (start, end) = resolve_budget_execution_window(budget, filters);
        let (start, end) = (date(start), date(end));
        let category = record_text(budget, "category");
        let subcategory = record_text(budget, "sub_category");
        let mut currencies: BTreeMap<Option<&str>, (i128, usize, usize)> = BTreeMap::new();
        let mut sources = Vec::new();
        let mut source_count = 0;
        let mut unknown_count = 0;
        // Unknown identities must still make matching budgets incomplete. Union preserves
        // original source order, including the first 50 details shown to the user.
        let empty = BTreeSet::new();
        let matching = self
            .by_category
            .get(&Some(category.as_str()))
            .unwrap_or(&empty);
        let unknown = self.by_category.get(&None).unwrap_or(&empty);
        let candidates: Box<dyn Iterator<Item = usize> + '_> = if category.is_empty() {
            Box::new(0..self.items.len())
        } else {
            Box::new(matching.union(unknown).copied())
        };
        for i in candidates {
            let IndexedSource {
                source,
                sub_category,
                currency,
                remaining,
            } = self.items[i];
            if source.expected_date.is_some_and(|when| {
                start.is_some_and(|start| when < start) || end.is_some_and(|end| when > end)
            }) || (!subcategory.is_empty() && sub_category.is_some_and(|sub| sub != subcategory))
            {
                continue;
            }
            let group = currencies.entry(currency).or_default();
            group.1 += 1;
            match remaining {
                Some(value) => group.0 += i128::from(value),
                None => {
                    group.2 += 1;
                    unknown_count += 1;
                }
            }
            source_count += 1;
            if sources.len() < 50 {
                sources.push(json!({"occurrence_id":source.occurrence_id,"plan_id":source.plan_id,"original_date":source.original_date,"expected_date":source.expected_date,"name":source.snapshot.get("name"),"source_kind":if source.occurrence_id.is_some(){"occurrence"}else{"rule_projection"},"currency":currency,"remaining_amount_cents":remaining}));
            }
        }
        let groups=currencies.into_iter().map(|(currency,(total,count,unknown))|{
            let amount=if self.complete && unknown==0 {Some(i64::try_from(total).map_err(|_|invalid("planned amount overflow"))?)}else{None};
            Ok(json!({"currency":currency,"remaining_amount_cents":amount,"source_count":count,"unknown_count":unknown}))
        }).collect::<DbResult<Vec<_>>>()?;
        Ok(
            json!({"complete":self.complete&&unknown_count==0,"reason":self.reason,"add_to_statistical_forecast":false,"currencies":groups,"source_count":source_count,"unknown_count":unknown_count,"sources":sources,"has_more_sources":source_count>50}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planned_index_merges_unknown_and_known_sources_in_input_order() {
        let categories = [
            json!({"id":1,"main_category":"food","sub_category":"lunch"}),
            json!({"id":2,"main_category":"food","sub_category":"tea"}),
            json!({"id":3,"main_category":"travel","sub_category":"rail"}),
        ];
        let source = |plan_id, category, kind| PlannedSource {
            occurrence_id: None,
            plan_id,
            original_date: None,
            expected_date: None,
            remaining: Some(111),
            snapshot: json!({"type":kind,"categoryId":category,"destinationAccountId":"4","tagIds":[5],"sourceCurrency":"USD"}),
        };
        let input = PlannedSources {
            items: vec![
                source(1, 1, 5),
                source(2, 9, 5),
                source(3, 2, 5),
                source(4, 3, 5),
                source(5, 1, 3),
            ],
            complete: true,
            reason: None,
        };
        let filters = BudgetExecutionFilters {
            budget_type: 5,
            account_ids: Some(vec![4]),
            tag_ids: Some(vec![5]),
            ..Default::default()
        };
        let index = input.index(&filters, &categories);
        let budget = json!({"category":"food","sub_category":"lunch"});
        let projected = index
            .for_budget(budget.as_object().unwrap(), &filters)
            .unwrap();
        assert_eq!(projected["source_count"], 2);
        assert_eq!(projected["sources"][0]["plan_id"], 1);
        assert_eq!(projected["sources"][1]["plan_id"], 2);
        assert_eq!(projected["unknown_count"], 1);
        assert!(projected["currencies"][0]["remaining_amount_cents"].is_null());
        assert_eq!(
            index.for_budget(&BudgetRecord::new(), &filters).unwrap()["source_count"],
            4
        );
    }
}
