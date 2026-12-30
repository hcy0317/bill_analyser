/// 更新当前用户的一笔正式账单，并重新同步标签与受影响账户余额。
pub async fn update_postgres_bill(
    pool: &PostgresPool,
    user_id: i64,
    bill_id: i64,
    draft: &BillUpdateDraft,
) -> DbResult<bool> {
    if draft.fields.is_empty() && draft.tag_ids.is_none() {
        return Ok(false);
    }
    let mut tx = pool.begin().await?;
    if !update_postgres_bill_cas_in_transaction(
        &mut tx,
        user_id,
        bill_id,
        &draft.fields,
        draft.tag_ids.as_deref(),
    )
    .await?
    {
        return Ok(false);
    }
    tx.commit().await?;
    Ok(true)
}

/// 在已有事务内锁定并 CAS 更新账单；读取、身份校验与余额差额共享同一快照。
pub(crate) async fn update_postgres_bill_cas_in_transaction(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    bill_id: i64,
    fields: &BillRecord,
    tag_ids: Option<&[i64]>,
) -> DbResult<bool> {
    let Some(locked) = get_postgres_bill_for_update_on_tx(tx, user_id, bill_id).await? else {
        return Ok(false);
    };
    let mut prepared = prepare_postgres_bill_update(locked, fields, false)?;
    lock_and_validate_postgres_bill_mutations_on_tx(
        tx,
        user_id,
        &mut [&mut prepared.old_mutation, &mut prepared.new_mutation],
    )
    .await?;
    apply_prepared_postgres_bill_update_on_tx(tx, user_id, &prepared, tag_ids).await
}

fn updates_category_by_name(fields: &BillRecord) -> bool {
    (fields.contains_key("main_category") || fields.contains_key("sub_category"))
        && !fields.contains_key("category_id")
        && !fields.contains_key("categoryId")
}

fn prepare_postgres_bill_update(
    locked: LockedPostgresBill,
    fields: &BillRecord,
    resolve_category_by_name: bool,
) -> DbResult<PreparedPostgresBillUpdate> {
    let old_mutation = prepare_stored_postgres_bill_mutation(&locked.record)?;
    let mut merged = locked.record;
    if resolve_category_by_name && updates_category_by_name(fields) {
        merged.remove("category_id");
        merged.remove("categoryId");
    }
    for (key, value) in fields {
        merged.insert(key.clone(), value.clone());
    }
    let mut sync_if_same_currency = false;
    let mut preserve_stored_destination = false;
    if !fields.contains_key("destination_amount_cents") {
        let old_uses_dest = bill_type_uses_destination_account(&old_mutation.transaction_type);
        let next_type = optional_value_string(merged.get("type"))
            .map(|value| canonical_transaction_type(&value))
            .unwrap_or_else(|| old_mutation.transaction_type.clone());
        let new_uses_dest = bill_type_uses_destination_account(&next_type);
        if !old_uses_dest && new_uses_dest {
            merged.remove("destination_amount_cents");
        } else if old_uses_dest && !new_uses_dest {
            merged.insert("destination_amount_cents".to_string(), json_i64(0));
        } else if old_uses_dest && new_uses_dest {
            let amount_changed = fields
                .get("amount_cents")
                .and_then(value_to_i64)
                .and_then(i64::checked_abs)
                .is_some_and(|next_amount| next_amount != old_mutation.amount_cents);
            if amount_changed {
                let old_dest = destination_amount_cents(&old_mutation.standard_payload).unwrap_or(0);
                if old_dest == 0 {
                    merged.remove("destination_amount_cents");
                } else if old_dest == old_mutation.amount_cents {
                    sync_if_same_currency = true;
                }
            } else {
                preserve_stored_destination = true;
            }
        }
    }
    if update_requires_hash_recalculation(fields) && !fields.contains_key("hash") {
        let hash = calculate_bill_hash_from_record(&merged)?;
        merged.insert("hash".to_string(), Value::String(hash));
    }
    let mut new_mutation = if preserve_stored_destination {
        prepare_stored_postgres_bill_mutation(&merged)?
    } else {
        prepare_postgres_bill_mutation(&merged)?
    };
    if sync_if_same_currency
        && new_mutation.destination_resolution == DestinationAmountResolution::Resolved
    {
        new_mutation.destination_resolution = DestinationAmountResolution::SyncIfSameCurrency;
    }
    Ok(PreparedPostgresBillUpdate {
        bill_id: locked.bill_id,
        expected_version: locked.version,
        old_mutation,
        new_mutation,
    })
}

async fn resolve_postgres_bill_update_categories_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    fields: &BillRecord,
    updates: &mut [PreparedPostgresBillUpdate],
) -> DbResult<BTreeMap<i64, (String, String)>> {
    let mut expected_names = BTreeMap::new();
    if !updates_category_by_name(fields) || updates.is_empty() {
        return Ok(expected_names);
    }

    // Resolve once per batch; the existing validator locks old and new IDs together in order.
    let rows = sqlx::query_as::<_, (i64, Option<String>, String, Option<String>)>(
        "SELECT id, path, name, category_type FROM categories
         WHERE user_id = $1 AND is_active = true ORDER BY id",
    )
    .bind(user_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut categories = BTreeMap::new();
    for (id, path, name, category_type) in rows {
        let names = category_names_from_postgres_path(path.as_deref(), name.trim());
        categories.entry(names).or_insert_with(Vec::new).push((
            id,
            category_type
                .as_deref()
                .and_then(postgres_category_type_code),
        ));
    }

    for update in updates {
        let mutation = &mut update.new_mutation;
        let payload = &mut mutation.standard_payload;
        let main = optional_value_string(payload.get("main_category")).unwrap_or_default();
        let sub = optional_value_string(payload.get("sub_category")).unwrap_or_default();
        if main.is_empty() && sub.is_empty() {
            mutation.category_id = None;
            payload["main_category"] = json!("");
            payload["sub_category"] = json!("");
            continue;
        }
        if main.is_empty() {
            return Err(DbError::InvalidOperation(format!(
                "category main_category is required when sub_category is set: {sub}"
            )));
        }

        let path = format!("{main}/{sub}");
        let names = category_names_from_postgres_path(Some(&path), "");
        let matches = categories
            .get(&names)
            .into_iter()
            .flatten()
            .filter(|(_, category_type)| {
                postgres_category_type_matches_transaction_type(
                    *category_type,
                    &mutation.transaction_type,
                )
            })
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        let id = match matches.as_slice() {
            [id] => *id,
            [] => {
                return Err(DbError::InvalidOperation(format!(
                    "category not found or type mismatch: {path}"
                )));
            }
            _ => {
                return Err(DbError::InvalidOperation(format!(
                    "ambiguous category name: {path}"
                )));
            }
        };
        mutation.category_id = Some(id);
        expected_names.entry(id).or_insert_with(|| names.clone());
        payload["category_id"] = json_i64(id);
        payload["main_category"] = Value::String(names.0);
        payload["sub_category"] = Value::String(names.1);
    }
    Ok(expected_names)
}

async fn apply_prepared_postgres_bill_update_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    prepared: &PreparedPostgresBillUpdate,
    tag_ids: Option<&[i64]>,
) -> DbResult<bool> {
    let updated = update_postgres_bill_on_tx(
        tx,
        user_id,
        prepared.bill_id,
        prepared.expected_version,
        &prepared.new_mutation,
    )
    .await?;
    if updated != 1 {
        return Ok(false);
    }
    if let Some(tag_ids) = tag_ids {
        replace_postgres_bill_tags(tx, user_id, prepared.bill_id, tag_ids).await?;
    }
    let mut deltas = prepared
        .old_mutation
        .balance_deltas()?
        .into_iter()
        .map(|(account_id, amount)| (account_id, -amount))
        .collect::<Vec<_>>();
    deltas.extend(prepared.new_mutation.balance_deltas()?);
    apply_postgres_balance_deltas(tx, user_id, &deltas).await?;
    Ok(true)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 批量更新正式账单，确保每条更新的身份校验和余额同步在事务内完成。
pub async fn batch_update_postgres_bills(
    pool: &PostgresPool,
    user_id: i64,
    bill_ids: &[i64],
    fields: &BillRecord,
) -> DbResult<BatchUpdateBillsResult> {
    let bill_ids = normalize_ids(bill_ids);
    if bill_ids.is_empty() || fields.is_empty() {
        return Ok(BatchUpdateBillsResult::default());
    }
    validate_batch_route_update_fields(fields.keys().map(String::as_str))
        .map_err(|error| DbError::InvalidOperation(error.to_string()))?;

    let mut tx = pool.begin().await?;
    let locked = get_postgres_bills_for_update_on_tx(&mut tx, user_id, &bill_ids).await?;
    let mut locked_by_id = locked
        .into_iter()
        .map(|locked| (locked.bill_id, locked))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut failed_ids = Vec::new();
    let mut prepared = Vec::with_capacity(locked_by_id.len());
    for bill_id in bill_ids {
        let Some(locked) = locked_by_id.remove(&bill_id) else {
            failed_ids.push(bill_id);
            continue;
        };
        prepared.push(prepare_postgres_bill_update(locked, fields, true)?);
    }
    let expected_names =
        resolve_postgres_bill_update_categories_on_tx(&mut tx, user_id, fields, &mut prepared)
            .await?;
    let mut mutations = prepared
        .iter_mut()
        .flat_map(|prepared| [&mut prepared.old_mutation, &mut prepared.new_mutation])
        .collect::<Vec<_>>();
    lock_and_validate_postgres_bill_mutations_with_names_on_tx(
        &mut tx,
        user_id,
        &mut mutations,
        &expected_names,
    )
    .await?;

    let mut success_count = 0_usize;
    for prepared in prepared {
        let bill_id = prepared.bill_id;
        let updated =
            apply_prepared_postgres_bill_update_on_tx(&mut tx, user_id, &prepared, None).await?;
        if !updated {
            failed_ids.push(bill_id);
            continue;
        }
        success_count += 1;
    }
    tx.commit().await?;
    Ok(BatchUpdateBillsResult {
        success_count,
        failed_count: failed_ids.len(),
        failed_ids,
    })
}
