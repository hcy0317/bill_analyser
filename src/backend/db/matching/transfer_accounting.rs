use std::collections::{BTreeMap, BTreeSet};

use bill_analyser_core::{investment::InvestmentIssue, TransactionType};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{PgConnection, Postgres, QueryBuilder, Row};

/// SQL CTE (`transfer_principal_allocations`) computing per-bill post-import transfer principal
/// allocations in minor units for user `$1`. Excludes separate external fee legs (`fee = true`).
pub(crate) const TRANSFER_PRINCIPAL_ALLOCATIONS_CTE_USER_PARAM_1: &str = r#"transfer_principal_allocations AS (
    SELECT bill_id, SUM(allocated_cents)::numeric AS allocated_cents
    FROM (
        SELECT pair_bill.bill_id, pair_bill.allocated_cents
        FROM matching_pairs p
        JOIN bills l ON l.user_id = p.user_id AND l.id = p.left_bill_id AND NOT l.is_deleted
        JOIN bills r ON r.user_id = p.user_id AND r.id = p.right_bill_id AND NOT r.is_deleted
        CROSS JOIN LATERAL (
            VALUES
                (l.id, ABS(l.amount_cents::numeric)),
                (r.id, ABS(r.amount_cents::numeric))
        ) AS pair_bill(bill_id, allocated_cents)
        WHERE p.user_id = $1
          AND p.status = 'active'
          AND p.pair_type IN ('transfer', 'investment')
          AND (
              (lower(trim(l.transaction_type)) IN ('expense', '支出', '3')
               AND lower(trim(r.transaction_type)) IN ('income', '收入', '2'))
              OR
              (lower(trim(l.transaction_type)) IN ('income', '收入', '2')
               AND lower(trim(r.transaction_type)) IN ('expense', '支出', '3'))
          )
        UNION ALL
        SELECT (m->>'billId')::bigint AS bill_id,
               (m->>'allocatedMinorUnits')::numeric AS allocated_cents
        FROM import_decision_groups g
        CROSS JOIN LATERAL jsonb_array_elements(COALESCE(g.signal_payload->'members', '[]'::jsonb)) AS m
        WHERE g.user_id = $1
          AND g.group_type = 'ledger_transfer'
          AND g.decision_status = 'accepted'
          AND g.signal_payload->>'schemaVersion' IN ('2', '4')
          AND COALESCE((m->>'fee')::boolean, false) = false
          AND (m->>'billId') ~ '^[0-9]+$'
          AND (m->>'allocatedMinorUnits') ~ '^[0-9]+$'
          AND NOT EXISTS (
              SELECT 1
              FROM jsonb_array_elements(COALESCE(g.signal_payload->'members', '[]'::jsonb)) AS pm
              LEFT JOIN bills mb
                ON mb.user_id = g.user_id
               AND (pm->>'billId') ~ '^[0-9]+$'
               AND mb.id = (pm->>'billId')::bigint
              WHERE COALESCE((pm->>'fee')::boolean, false) = false
                AND (mb.id IS NULL OR mb.is_deleted)
          )
    ) allocated
    GROUP BY bill_id
)"#;

/// Appends `transfer_principal_allocations AS (...)` to a `QueryBuilder` with bound `user_id`.
pub(crate) fn push_transfer_principal_allocations_cte(
    builder: &mut QueryBuilder<'_, Postgres>,
    user_id: i64,
) {
    builder.push(
        r#"transfer_principal_allocations AS (
    SELECT bill_id, SUM(allocated_cents)::numeric AS allocated_cents
    FROM (
        SELECT pair_bill.bill_id, pair_bill.allocated_cents
        FROM matching_pairs p
        JOIN bills l ON l.user_id = p.user_id AND l.id = p.left_bill_id AND NOT l.is_deleted
        JOIN bills r ON r.user_id = p.user_id AND r.id = p.right_bill_id AND NOT r.is_deleted
        CROSS JOIN LATERAL (
            VALUES
                (l.id, ABS(l.amount_cents::numeric)),
                (r.id, ABS(r.amount_cents::numeric))
        ) AS pair_bill(bill_id, allocated_cents)
        WHERE p.user_id = "#,
    );
    builder.push_bind(user_id);
    builder.push(r#"
          AND p.status = 'active'
          AND p.pair_type IN ('transfer', 'investment')
          AND (
              (lower(trim(l.transaction_type)) IN ('expense', '支出', '3')
               AND lower(trim(r.transaction_type)) IN ('income', '收入', '2'))
              OR
              (lower(trim(l.transaction_type)) IN ('income', '收入', '2')
               AND lower(trim(r.transaction_type)) IN ('expense', '支出', '3'))
          )
        UNION ALL
        SELECT (m->>'billId')::bigint AS bill_id,
               (m->>'allocatedMinorUnits')::numeric AS allocated_cents
        FROM import_decision_groups g
        CROSS JOIN LATERAL jsonb_array_elements(COALESCE(g.signal_payload->'members', '[]'::jsonb)) AS m
        WHERE g.user_id = "#);
    builder.push_bind(user_id);
    builder.push(
        r#"
          AND g.group_type = 'ledger_transfer'
          AND g.decision_status = 'accepted'
          AND g.signal_payload->>'schemaVersion' IN ('2', '4')
          AND COALESCE((m->>'fee')::boolean, false) = false
          AND (m->>'billId') ~ '^[0-9]+$'
          AND (m->>'allocatedMinorUnits') ~ '^[0-9]+$'
          AND NOT EXISTS (
              SELECT 1
              FROM jsonb_array_elements(COALESCE(g.signal_payload->'members', '[]'::jsonb)) AS pm
              LEFT JOIN bills mb
                ON mb.user_id = g.user_id
               AND (pm->>'billId') ~ '^[0-9]+$'
               AND mb.id = (pm->>'billId')::bigint
              WHERE COALESCE((pm->>'fee')::boolean, false) = false
                AND (mb.id IS NULL OR mb.is_deleted)
          )
    ) allocated
    GROUP BY bill_id
)"#,
    );
}

#[derive(Debug, Clone)]
pub(crate) struct ProjectedInvestmentTransfer {
    pub anchor_bill_id: i64,
    pub occurred_at: i64,
    pub source_account_id: Option<i64>,
    pub destination_account_id: Option<i64>,
    pub amount_minor_units: i64,
    pub destination_amount_minor_units: Option<i64>,
    pub source_currency: Option<String>,
    pub destination_currency: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct InvestmentPostImportTransfers {
    pub principal_allocated_by_bill: BTreeMap<i64, i64>,
    pub synthetic_transfers: Vec<ProjectedInvestmentTransfer>,
    pub relation_evidence: Vec<Value>,
    pub issues: Vec<InvestmentIssue>,
}

struct PairLeg {
    id: i64,
    version: i64,
    occurred_at: DateTime<Utc>,
    kind: TransactionType,
    amount_minor_units: i64,
    account_id: Option<i64>,
    account_version: Option<i64>,
    currency: Option<String>,
}

struct GroupLeg {
    bill_id: i64,
    account_id: i64,
    allocated_minor_units: i64,
    currency: String,
    occurred_at: i64,
}

/// Determines whether a directed transfer `(outgoing -> incoming)` belongs to the current
/// reporting window (`loaded_set`), guaranteeing strict additivity across disjoint periods:
/// - Contribution (outside -> inside): anchored at incoming receipt bill
/// - Withdrawal (inside -> outside): anchored at outgoing disbursement bill
/// - Internal transfer (inside -> inside): anchored uniquely at outgoing bill
fn transfer_belongs_to_window(
    out_bill_id: i64,
    out_account_id: Option<i64>,
    in_bill_id: i64,
    in_account_id: Option<i64>,
    scope_accounts: &BTreeSet<i64>,
    loaded_set: &BTreeSet<i64>,
) -> Option<bool> {
    let out_in = out_account_id.is_some_and(|id| scope_accounts.contains(&id));
    let in_in = in_account_id.is_some_and(|id| scope_accounts.contains(&id));
    match (out_in, in_in) {
        (false, true) => loaded_set.contains(&in_bill_id).then_some(false),
        (true, false) | (true, true) => loaded_set.contains(&out_bill_id).then_some(true),
        (false, false) => None,
    }
}

fn projected_group_transfer(
    outgoing: &GroupLeg,
    incoming: &GroupLeg,
    amount_minor_units: i64,
    destination_amount_minor_units: i64,
    anchor_is_outgoing: bool,
) -> ProjectedInvestmentTransfer {
    let (anchor_bill_id, occurred_at) = if anchor_is_outgoing {
        (outgoing.bill_id, outgoing.occurred_at)
    } else {
        (incoming.bill_id, incoming.occurred_at)
    };
    ProjectedInvestmentTransfer {
        anchor_bill_id,
        occurred_at,
        source_account_id: Some(outgoing.account_id),
        destination_account_id: Some(incoming.account_id),
        amount_minor_units,
        destination_amount_minor_units: Some(destination_amount_minor_units),
        source_currency: Some(outgoing.currency.clone()),
        destination_currency: Some(incoming.currency.clone()),
    }
}

/// Loads active 1:1 matching pairs and accepted allocation/settlement groups touching `bill_ids`,
/// projecting post-import paired income/expense legs into explicit transfer movements for
/// investment scope cashflow reporting.
pub(crate) async fn load_investment_post_import_transfer_relations(
    connection: &mut PgConnection,
    user_id: i64,
    bill_ids: &[i64],
    scope_account_ids: &[i64],
    offset_seconds: i64,
) -> Result<InvestmentPostImportTransfers, sqlx::Error> {
    let mut out = InvestmentPostImportTransfers::default();
    if bill_ids.is_empty() {
        return Ok(out);
    }
    let loaded_set: BTreeSet<i64> = bill_ids.iter().copied().collect();
    let scope_accounts: BTreeSet<i64> = scope_account_ids.iter().copied().collect();

    let pair_rows = sqlx::query(
        r#"
        SELECT p.id, p.version, p.pair_type,
               l.id AS left_id, l.version AS left_version, l.occurred_at AS left_occurred_at,
               l.transaction_type AS left_type, l.amount_cents AS left_amount,
               COALESCE(l.source_account_id, l.account_id) AS left_account_id,
               la.version AS left_account_version, la.currency AS left_currency,
               r.id AS right_id, r.version AS right_version, r.occurred_at AS right_occurred_at,
               r.transaction_type AS right_type, r.amount_cents AS right_amount,
               COALESCE(r.source_account_id, r.account_id) AS right_account_id,
               ra.version AS right_account_version, ra.currency AS right_currency
        FROM matching_pairs p
        JOIN bills l ON l.user_id = p.user_id AND l.id = p.left_bill_id AND NOT l.is_deleted
        JOIN bills r ON r.user_id = p.user_id AND r.id = p.right_bill_id AND NOT r.is_deleted
        LEFT JOIN accounts la ON la.user_id = l.user_id AND la.id = COALESCE(l.source_account_id, l.account_id)
        LEFT JOIN accounts ra ON ra.user_id = r.user_id AND ra.id = COALESCE(r.source_account_id, r.account_id)
        WHERE p.user_id = $1
          AND p.status = 'active'
          AND p.pair_type IN ('transfer', 'investment')
          AND (p.left_bill_id = ANY($2) OR p.right_bill_id = ANY($2))
        ORDER BY p.id
        "#,
    )
    .bind(user_id)
    .bind(bill_ids)
    .fetch_all(&mut *connection)
    .await?;

    for row in pair_rows {
        let Ok(left_kind) =
            TransactionType::from_backend_name(&row.try_get::<String, _>("left_type")?)
        else {
            continue;
        };
        let Ok(right_kind) =
            TransactionType::from_backend_name(&row.try_get::<String, _>("right_type")?)
        else {
            continue;
        };
        let left = PairLeg {
            id: row.try_get("left_id")?,
            version: row.try_get("left_version")?,
            occurred_at: row.try_get("left_occurred_at")?,
            kind: left_kind,
            amount_minor_units: row.try_get::<i64, _>("left_amount")?.saturating_abs(),
            account_id: row.try_get("left_account_id")?,
            account_version: row.try_get("left_account_version")?,
            currency: row.try_get("left_currency")?,
        };
        let right = PairLeg {
            id: row.try_get("right_id")?,
            version: row.try_get("right_version")?,
            occurred_at: row.try_get("right_occurred_at")?,
            kind: right_kind,
            amount_minor_units: row.try_get::<i64, _>("right_amount")?.saturating_abs(),
            account_id: row.try_get("right_account_id")?,
            account_version: row.try_get("right_account_version")?,
            currency: row.try_get("right_currency")?,
        };
        let (outgoing, incoming) = match (left.kind, right.kind) {
            (TransactionType::Expense, TransactionType::Income) => (left, right),
            (TransactionType::Income, TransactionType::Expense) => (right, left),
            _ => continue,
        };
        if loaded_set.contains(&outgoing.id) {
            *out.principal_allocated_by_bill
                .entry(outgoing.id)
                .or_default() += outgoing.amount_minor_units;
        }
        if loaded_set.contains(&incoming.id) {
            *out.principal_allocated_by_bill
                .entry(incoming.id)
                .or_default() += incoming.amount_minor_units;
        }
        out.relation_evidence.push(json!([
            "pair",
            row.try_get::<i64, _>("id")?,
            row.try_get::<i64, _>("version")?,
            row.try_get::<String, _>("pair_type")?,
            outgoing.id,
            outgoing.version,
            outgoing.account_id,
            outgoing.account_version,
            outgoing.currency,
            incoming.id,
            incoming.version,
            incoming.account_id,
            incoming.account_version,
            incoming.currency,
        ]));
        let Some(anchor_is_outgoing) = transfer_belongs_to_window(
            outgoing.id,
            outgoing.account_id,
            incoming.id,
            incoming.account_id,
            &scope_accounts,
            &loaded_set,
        ) else {
            continue;
        };
        let (anchor_bill_id, anchor_time) = if anchor_is_outgoing {
            (outgoing.id, outgoing.occurred_at)
        } else {
            (incoming.id, incoming.occurred_at)
        };
        out.synthetic_transfers.push(ProjectedInvestmentTransfer {
            anchor_bill_id,
            occurred_at: anchor_time.timestamp().saturating_sub(offset_seconds),
            source_account_id: outgoing.account_id,
            destination_account_id: incoming.account_id,
            amount_minor_units: outgoing.amount_minor_units,
            destination_amount_minor_units: Some(incoming.amount_minor_units),
            source_currency: outgoing.currency,
            destination_currency: incoming.currency,
        });
    }

    let group_rows = sqlx::query(
        r#"
        SELECT g.id, g.version, g.signal_payload
        FROM import_decision_groups g
        WHERE g.user_id = $1
          AND g.group_type = 'ledger_transfer'
          AND g.decision_status = 'accepted'
          AND g.signal_payload->>'schemaVersion' IN ('2', '4')
          AND EXISTS (
              SELECT 1
              FROM jsonb_array_elements(COALESCE(g.signal_payload->'members', '[]'::jsonb)) AS pm
              WHERE COALESCE((pm->>'fee')::boolean, false) = false
                AND (pm->>'billId') ~ '^[0-9]+$'
                AND (pm->>'billId')::bigint = ANY($2)
          )
          AND NOT EXISTS (
              SELECT 1
              FROM jsonb_array_elements(COALESCE(g.signal_payload->'members', '[]'::jsonb)) AS pm
              LEFT JOIN bills mb
                ON mb.user_id = g.user_id
               AND (pm->>'billId') ~ '^[0-9]+$'
               AND mb.id = (pm->>'billId')::bigint
              WHERE COALESCE((pm->>'fee')::boolean, false) = false
                AND (mb.id IS NULL OR mb.is_deleted)
          )
        ORDER BY g.id
        "#,
    )
    .bind(user_id)
    .bind(bill_ids)
    .fetch_all(&mut *connection)
    .await?;

    if group_rows.is_empty() {
        return Ok(out);
    }

    let mut member_bill_ids = BTreeSet::new();
    let mut member_account_ids = BTreeSet::new();
    let mut parsed_groups = Vec::with_capacity(group_rows.len());
    for row in group_rows {
        let group_id: i64 = row.try_get("id")?;
        let group_version: i64 = row.try_get("version")?;
        let payload: Value = row.try_get("signal_payload")?;
        let Some(members) = payload.get("members").and_then(Value::as_array) else {
            continue;
        };
        for member in members {
            if member.get("fee").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if let Some(id) = member.get("billId").and_then(Value::as_i64) {
                member_bill_ids.insert(id);
            }
            if let Some(account_id) = member.get("accountId").and_then(Value::as_i64) {
                member_account_ids.insert(account_id);
            }
        }
        parsed_groups.push((group_id, group_version, payload));
    }

    let member_id_vec: Vec<i64> = member_bill_ids.into_iter().collect();
    let bill_meta_rows = sqlx::query(
        "SELECT id, version, occurred_at, transaction_type FROM bills WHERE user_id = $1 AND id = ANY($2) AND NOT is_deleted",
    )
    .bind(user_id)
    .bind(&member_id_vec)
    .fetch_all(&mut *connection)
    .await?;
    let mut bill_meta = BTreeMap::<i64, (i64, DateTime<Utc>, TransactionType)>::new();
    for row in bill_meta_rows {
        let id: i64 = row.try_get("id")?;
        let version: i64 = row.try_get("version")?;
        let occurred_at: DateTime<Utc> = row.try_get("occurred_at")?;
        let kind_str: String = row.try_get("transaction_type")?;
        if let Ok(kind) = TransactionType::from_backend_name(&kind_str) {
            bill_meta.insert(id, (version, occurred_at, kind));
        }
    }

    let account_id_vec: Vec<i64> = member_account_ids.into_iter().collect();
    let account_meta_rows = sqlx::query(
        "SELECT id, version, currency FROM accounts WHERE user_id = $1 AND id = ANY($2)",
    )
    .bind(user_id)
    .bind(&account_id_vec)
    .fetch_all(&mut *connection)
    .await?;
    let mut account_meta = BTreeMap::<i64, (i64, String)>::new();
    for row in account_meta_rows {
        account_meta.insert(
            row.try_get::<i64, _>("id")?,
            (
                row.try_get::<i64, _>("version")?,
                row.try_get::<String, _>("currency")?,
            ),
        );
    }

    for (group_id, group_version, payload) in parsed_groups {
        let Some(members) = payload.get("members").and_then(Value::as_array) else {
            continue;
        };
        let mut outgoing = Vec::new();
        let mut incoming = Vec::new();
        let mut has_non_transfer_leg = false;
        let mut has_explicit_transfer_leg = false;
        let mut group_member_evidence = Vec::new();
        for member in members {
            if member.get("fee").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let (Some(bill_id), Some(account_id), Some(role), Some(alloc), Some(currency)) = (
                member.get("billId").and_then(Value::as_i64),
                member.get("accountId").and_then(Value::as_i64),
                member.get("role").and_then(Value::as_str),
                member
                    .get("allocatedMinorUnits")
                    .and_then(Value::as_i64)
                    .filter(|v| *v > 0),
                member.get("currency").and_then(Value::as_str),
            ) else {
                continue;
            };
            let Some((bill_version, occurred_at, kind)) = bill_meta.get(&bill_id) else {
                continue;
            };
            if matches!(kind, TransactionType::Income | TransactionType::Expense) {
                has_non_transfer_leg = true;
            } else {
                has_explicit_transfer_leg = true;
            }
            let (acct_ver, acct_cur) = account_meta
                .get(&account_id)
                .map(|(v, c)| (Some(*v), Some(c.as_str())))
                .unwrap_or((None, None));
            let leg = GroupLeg {
                bill_id,
                account_id,
                allocated_minor_units: alloc,
                currency: currency.to_owned(),
                occurred_at: occurred_at.timestamp().saturating_sub(offset_seconds),
            };
            group_member_evidence.push(json!([
                bill_id,
                bill_version,
                account_id,
                acct_ver,
                acct_cur,
                role,
                alloc,
                currency
            ]));
            match role {
                "outgoing" => outgoing.push(leg),
                "incoming" => incoming.push(leg),
                _ => {}
            }
        }
        // Skip groups whose principal legs are all explicit transfer/investment bills.
        if !has_non_transfer_leg || outgoing.is_empty() || incoming.is_empty() {
            continue;
        }
        out.relation_evidence.push(json!([
            "group",
            group_id,
            group_version,
            group_member_evidence
        ]));
        // Mixed groups combining an explicit transfer leg with an income/expense leg cannot be
        // double-projected alongside the explicit transfer bill; fail closed as incomplete.
        if has_explicit_transfer_leg {
            let issue_bill_id = outgoing
                .iter()
                .chain(&incoming)
                .find(|l| loaded_set.contains(&l.bill_id))
                .map(|l| l.bill_id)
                .unwrap_or(outgoing[0].bill_id);
            out.issues.push(InvestmentIssue {
                bill_id: issue_bill_id,
                reason: "mixed_transfer_relation_ambiguous",
            });
            continue;
        }
        for leg in outgoing.iter().chain(&incoming) {
            if loaded_set.contains(&leg.bill_id) {
                *out.principal_allocated_by_bill
                    .entry(leg.bill_id)
                    .or_default() += leg.allocated_minor_units;
            }
        }
        let out_total: i64 = outgoing.iter().map(|l| l.allocated_minor_units).sum();
        let in_total: i64 = incoming.iter().map(|l| l.allocated_minor_units).sum();
        let same_currency_exact =
            outgoing[0].currency == incoming[0].currency && out_total == in_total;
        if outgoing.len() == 1 && incoming.len() == 1 {
            if let Some(anchor_is_outgoing) = transfer_belongs_to_window(
                outgoing[0].bill_id,
                Some(outgoing[0].account_id),
                incoming[0].bill_id,
                Some(incoming[0].account_id),
                &scope_accounts,
                &loaded_set,
            ) {
                out.synthetic_transfers.push(projected_group_transfer(
                    &outgoing[0],
                    &incoming[0],
                    outgoing[0].allocated_minor_units,
                    incoming[0].allocated_minor_units,
                    anchor_is_outgoing,
                ));
            }
        } else if same_currency_exact {
            for o in &outgoing {
                for i in &incoming {
                    let Some(anchor_is_outgoing) = transfer_belongs_to_window(
                        o.bill_id,
                        Some(o.account_id),
                        i.bill_id,
                        Some(i.account_id),
                        &scope_accounts,
                        &loaded_set,
                    ) else {
                        continue;
                    };
                    let amount = if outgoing.len() == 1 {
                        i.allocated_minor_units
                    } else {
                        o.allocated_minor_units
                    };
                    out.synthetic_transfers.push(projected_group_transfer(
                        o,
                        i,
                        amount,
                        amount,
                        anchor_is_outgoing,
                    ));
                }
            }
        } else {
            let multi_side = if outgoing.len() == 1 {
                &incoming
            } else {
                &outgoing
            };
            let all_in_scope = multi_side
                .iter()
                .all(|l| scope_accounts.contains(&l.account_id));
            let none_in_scope = multi_side
                .iter()
                .all(|l| !scope_accounts.contains(&l.account_id));
            let in_scope_legs: Vec<&GroupLeg> = outgoing
                .iter()
                .chain(&incoming)
                .filter(|l| scope_accounts.contains(&l.account_id))
                .collect();
            let all_in_scope_in_window = !in_scope_legs.is_empty()
                && in_scope_legs
                    .iter()
                    .all(|l| loaded_set.contains(&l.bill_id));
            if (all_in_scope || none_in_scope) && all_in_scope_in_window {
                let anchor_is_outgoing = scope_accounts.contains(&outgoing[0].account_id);
                out.synthetic_transfers.push(projected_group_transfer(
                    &outgoing[0],
                    &incoming[0],
                    out_total,
                    in_total,
                    anchor_is_outgoing,
                ));
            } else {
                let issue_bill_id = in_scope_legs
                    .iter()
                    .find(|l| loaded_set.contains(&l.bill_id))
                    .map(|l| l.bill_id)
                    .unwrap_or(outgoing[0].bill_id);
                out.issues.push(InvestmentIssue {
                    bill_id: issue_bill_id,
                    reason: "currency_evidence_missing",
                });
            }
        }
    }

    Ok(out)
}
