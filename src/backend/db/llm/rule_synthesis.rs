//! Persisted bill facts for LLM analysis. Prompt formatting belongs to the HTTP adapter.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use sqlx::{Postgres, QueryBuilder, Row};

use super::row_text;
use crate::{DbResult, PostgresPool};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmRuleSynthesisBill {
    pub id: i64,
    pub occurred_at: DateTime<Utc>,
    pub amount_cents: i64,
    pub merchant: String,
    pub description: String,
    pub payment_method: String,
}

/// `None` requests uncategorized bills; an explicit selection never falls back to that scope.
#[tracing::instrument(level = "debug", skip_all)]
pub async fn list_postgres_llm_rule_synthesis_bills(
    pool: &PostgresPool,
    user_id: i64,
    bill_ids: Option<&[i64]>,
    limit: usize,
) -> DbResult<Vec<LlmRuleSynthesisBill>> {
    let mut builder = QueryBuilder::<Postgres>::new(
        "SELECT b.id, b.occurred_at, b.amount_cents, b.merchant, b.description, b.payment_method
         FROM bills b
         LEFT JOIN categories c ON c.user_id = b.user_id AND c.id = b.category_id
         WHERE b.user_id = ",
    );
    builder.push_bind(user_id).push(" AND b.is_deleted = false");

    if let Some(bill_ids) = bill_ids {
        let mut seen_ids = BTreeSet::new();
        let bill_ids = bill_ids
            .iter()
            .copied()
            .filter(|value| *value > 0)
            .filter(|value| seen_ids.insert(*value))
            .take(limit)
            .collect::<Vec<_>>();
        if bill_ids.is_empty() {
            return Ok(Vec::new());
        }
        builder
            .push(" AND b.id = ANY(")
            .push_bind(bill_ids)
            .push(")");
    } else {
        builder.push(
            " AND (
                b.category_id IS NULL
                OR COALESCE(NULLIF(c.path, ''), c.name, '') = ''
                OR COALESCE(c.path, c.name, '') = '未分类'
            )",
        );
    }

    builder.push(" ORDER BY b.occurred_at DESC, b.id DESC LIMIT ");
    builder.push_bind(i64::try_from(limit).unwrap_or(i64::MAX));
    let rows = builder.build().fetch_all(pool).await?;
    rows.into_iter()
        .map(|row| {
            Ok(LlmRuleSynthesisBill {
                id: row.try_get("id")?,
                occurred_at: row.try_get("occurred_at")?,
                amount_cents: row.try_get("amount_cents")?,
                merchant: row_text(&row, "merchant")?,
                description: row_text(&row, "description")?,
                payment_method: row_text(&row, "payment_method")?,
            })
        })
        .collect()
}
