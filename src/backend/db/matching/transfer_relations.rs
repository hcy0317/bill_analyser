use super::{MatchingResult, MatchingRuntimeError};
use crate::DbError;
use bill_analyser_core::{
    derive_ledger_balance_effects, LedgerBalanceInput, Money, TransactionType,
};
use serde_json::{json, Value};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;

// Static SQL fragment, never interpolated from request data. g is a user-scoped group alias.
pub(super) const RELATION_JSON: &str = r#"CASE WHEN g.id IS NULL THEN NULL ELSE
    g.signal_payload || jsonb_build_object('groupId',g.id,'groupVersion',g.version,'status',g.decision_status,
        'stale',EXISTS(SELECT 1 FROM import_decision_group_members m
            LEFT JOIN bills b ON b.id=m.history_bill_id AND b.user_id=g.user_id
            WHERE m.group_id=g.id AND (b.id IS NULL OR b.is_deleted
                OR b.version::text IS DISTINCT FROM m.metadata->>'bill_version'
                OR (m.metadata->>'path_group_id' IS NOT NULL AND NOT EXISTS(
                    SELECT 1 FROM import_decision_groups child WHERE child.user_id=g.user_id
                        AND child.id::text=m.metadata->>'path_group_id' AND child.decision_status='accepted'
                        AND child.version::text=m.metadata->>'path_group_version'))
                OR NOT EXISTS(SELECT 1 FROM accounts a WHERE a.user_id=g.user_id AND a.is_active
                    AND a.id::text=m.metadata->>'account_id'
                    AND a.currency=m.metadata->>'currency' AND a.currency ~ '^[A-Z]{3}$'
                    AND a.version::text=m.metadata->>'account_version')))) END"#;

pub(super) async fn load_ledger_members_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    bill_ids: &[i64],
) -> MatchingResult<Vec<Value>> {
    load_ledger_members_inner(tx, user_id, bill_ids, true).await
}

pub(super) async fn load_ledger_members_readonly(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    bill_ids: &[i64],
) -> MatchingResult<Vec<Value>> {
    load_ledger_members_inner(tx, user_id, bill_ids, false).await
}

async fn load_ledger_members_inner(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    bill_ids: &[i64],
    lock_accounts: bool,
) -> MatchingResult<Vec<Value>> {
    let bills=sqlx::query("SELECT id,version,transaction_type,amount_cents,COALESCE(source_account_id,account_id) AS source_id,COALESCE(target_account_id,transfer_target_account_id) AS destination_id,standard_payload FROM bills WHERE user_id=$1 AND id=ANY($2) ORDER BY id")
        .bind(user_id).bind(bill_ids).fetch_all(&mut **tx).await.map_err(DbError::from)?;
    if bills.len() != bill_ids.len() {
        return Err(MatchingRuntimeError::NotFound(
            "Relation member not found".into(),
        ));
    }
    let mut account_ids = Vec::<i64>::new();
    for bill in &bills {
        for key in ["source_id", "destination_id"] {
            if let Some(id) = bill.try_get::<Option<i64>, _>(key).map_err(DbError::from)? {
                account_ids.push(id);
            }
        }
    }
    account_ids.sort_unstable();
    account_ids.dedup();
    let accounts_sql = if lock_accounts {
        "SELECT id,version,currency,is_active FROM accounts WHERE user_id=$1 AND id=ANY($2) ORDER BY id FOR SHARE"
    } else {
        "SELECT id,version,currency,is_active FROM accounts WHERE user_id=$1 AND id=ANY($2) ORDER BY id"
    };
    let accounts = sqlx::query(accounts_sql)
        .bind(user_id)
        .bind(&account_ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(DbError::from)?;
    if accounts.len() != account_ids.len() {
        return Err(MatchingRuntimeError::NotFound(
            "Relation account not found".into(),
        ));
    }
    let mut catalog = BTreeMap::new();
    for account in accounts {
        catalog.insert(
            account.try_get::<i64, _>("id").map_err(DbError::from)?,
            (
                account
                    .try_get::<i64, _>("version")
                    .map_err(DbError::from)?,
                account
                    .try_get::<String, _>("currency")
                    .map_err(DbError::from)?,
                account
                    .try_get::<bool, _>("is_active")
                    .map_err(DbError::from)?,
            ),
        );
    }
    let mut members = Vec::new();
    for bill in bills {
        let bill_id = bill.try_get::<i64, _>("id").map_err(DbError::from)?;
        let bill_version = bill.try_get::<i64, _>("version").map_err(DbError::from)?;
        let payload = bill
            .try_get::<Value, _>("standard_payload")
            .map_err(DbError::from)?;
        let kind = bill
            .try_get::<Option<String>, _>("transaction_type")
            .map_err(DbError::from)?
            .unwrap_or_default();
        let kind = TransactionType::from_backend_name(&kind)
            .map_err(|_| MatchingRuntimeError::Conflict("Unknown ledger member type".into()))?;
        let destination_amount = crate::bills::postgres_reads::destination_amount_cents(&payload);
        let destination_amount_explicit = destination_amount.is_some_and(|amount| amount > 0);
        let effects = derive_ledger_balance_effects(LedgerBalanceInput {
            transaction_type: kind,
            amount: Money::from_cents(bill.try_get("amount_cents").map_err(DbError::from)?),
            destination_amount: destination_amount.map(Money::from_cents),
            source_account_id: bill.try_get("source_id").map_err(DbError::from)?,
            destination_account_id: bill.try_get("destination_id").map_err(DbError::from)?,
        })
        .map_err(|_| MatchingRuntimeError::Conflict("Invalid ledger member amount".into()))?;
        let source_evidence = payload
            .get("transfer_source_evidence")
            .cloned()
            .unwrap_or_else(|| json!({"source_state":"unknown","sources":[]}));
        let mut found = false;
        for (destination, leg) in [(false, effects.source()), (true, effects.destination())] {
            let Some(leg) = leg else {
                continue;
            };
            found = true;
            let (account_version, currency, active) = &catalog[&leg.account_id];
            let currency = (currency.len() == 3
                && currency.bytes().all(|c| c.is_ascii_uppercase()))
            .then_some(currency);
            let original_currency = if destination {
                payload
                    .get("destination_currency")
                    .or_else(|| payload.get("destinationCurrency"))
            } else {
                payload.get("currency")
            };
            let same_currency_destination = effects.source().is_some_and(|source| {
                currency.is_some_and(|destination_currency| {
                    destination_currency == &catalog[&source.account_id].1
                })
            });
            // Copying the outgoing amount is evidence only when both account currencies are known equal.
            let currency_consistent =
                (!destination || same_currency_destination || destination_amount_explicit)
                    && original_currency
                        .filter(|value| !value.is_null())
                        .is_none_or(|value| {
                            value.as_str().is_some_and(|source| {
                                source.trim().is_empty()
                                    || currency.is_some_and(|account| {
                                        source.trim().eq_ignore_ascii_case(account)
                                    })
                            })
                        });
            members.push(json!({"billId":bill_id,"billVersion":bill_version,
                "transactionType":kind.code(),"destinationLeg":destination,"destinationAmountExplicit":destination_amount_explicit,
                "role":if destination || kind==TransactionType::Income {"incoming"} else {"outgoing"},
                "accountId":leg.account_id,"accountVersion":account_version,"accountActive":active,"currency":currency,"currencyConsistent":currency_consistent,
                "amountMinorUnits":leg.delta.to_cents(),"sourceEvidence":source_evidence}));
        }
        if !found {
            members.push(json!({"billId":bill_id,"billVersion":bill_version,"role":"unknown","accountId":null,"accountVersion":null,"currency":null,"amountMinorUnits":null,"sourceEvidence":source_evidence}));
        }
    }
    members.sort_by_key(|member| {
        (
            if member["role"] == "outgoing" {
                0
            } else if member["role"] == "incoming" {
                1
            } else {
                2
            },
            member["billId"].as_i64(),
        )
    });
    Ok(members)
}

pub(super) async fn persist_pair_relation_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    pair_id: i64,
    bill_ids: &[i64],
) -> MatchingResult<Value> {
    let members = load_ledger_members_on_tx(tx, user_id, bill_ids).await?;
    let one_to_one = members.len() == 2
        && members[0]["role"] == "outgoing"
        && members[1]["role"] == "incoming"
        && members[0]["billId"] != members[1]["billId"]
        && !members[0]["currency"].is_null()
        && members[0]["currency"] == members[1]["currency"]
        && members[0]["amountMinorUnits"]
            .as_i64()
            .zip(members[1]["amountMinorUnits"].as_i64())
            .is_some_and(|(a, b)| a < 0 && b > 0 && i128::from(a) + i128::from(b) == 0);
    let mut relation = json!({"schemaVersion":1,"kind":if one_to_one {"one_to_one"} else {"legacy_evidence"},"members":members});
    let group=sqlx::query("INSERT INTO import_decision_groups(session_id,user_id,group_type,group_key,decision_status,signal_payload) VALUES(NULL,$1,'ledger_transfer',$2,'accepted',$3) ON CONFLICT(user_id,group_key) WHERE group_type='ledger_transfer' DO UPDATE SET decision_status='accepted',signal_payload=EXCLUDED.signal_payload,version=import_decision_groups.version+1,updated_at=now() WHERE import_decision_groups.signal_payload->>'schemaVersion'='1' AND import_decision_groups.signal_payload->>'kind' IN ('one_to_one','legacy_evidence') RETURNING id,version")
        .bind(user_id).bind(format!("matching_pair:{pair_id}")).bind(&relation).fetch_optional(&mut **tx).await.map_err(DbError::from)?
        .ok_or_else(|| MatchingRuntimeError::Conflict("Relation schema is not supported by this writer".into()))?;
    let group_id: i64 = group.try_get("id").map_err(DbError::from)?;
    sqlx::query("DELETE FROM import_decision_group_members WHERE group_id=$1")
        .bind(group_id)
        .execute(&mut **tx)
        .await
        .map_err(DbError::from)?;
    for member in &members {
        sqlx::query("INSERT INTO import_decision_group_members(group_id,history_bill_id,member_role,metadata) VALUES($1,$2,$3,$4)")
            .bind(group_id).bind(member["billId"].as_i64()).bind(member["role"].as_str())
            .bind(json!({"bill_version":member["billVersion"],"account_id":member["accountId"],"account_version":member["accountVersion"],"currency":member["currency"]}))
            .execute(&mut **tx).await.map_err(DbError::from)?;
    }
    sqlx::query("UPDATE matching_pairs SET decision_group_id=$1 WHERE user_id=$2 AND id=$3")
        .bind(group_id)
        .bind(user_id)
        .bind(pair_id)
        .execute(&mut **tx)
        .await
        .map_err(DbError::from)?;
    relation["groupId"] = json!(group_id);
    relation["groupVersion"] = json!(group.try_get::<i64, _>("version").map_err(DbError::from)?);
    relation["status"] = json!("accepted");
    relation["stale"] = json!(members
        .iter()
        .any(|member| member["currency"].is_null() || member["accountActive"] != true));
    Ok(relation)
}
