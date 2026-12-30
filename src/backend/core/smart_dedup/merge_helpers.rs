fn time_bucket_key(timestamp: i64) -> i64 {
    timestamp.div_euclid(TIME_TOLERANCE_SECONDS.max(1) + 1)
}

fn conflicting_alipay_refs<'a>(bills: impl IntoIterator<Item = &'a DedupBill>) -> bool {
    let mut observed = bills
        .into_iter()
        .filter_map(|bill| bill.observed_alipay_ref);
    observed
        .next()
        .is_some_and(|first| observed.any(|other| other != first))
}

fn conflicting_transaction_refs<'a>(bills: impl IntoIterator<Item = &'a DedupBill>) -> bool {
    let bills = bills.into_iter().collect::<Vec<_>>();
    if conflicting_alipay_refs(bills.iter().copied()) {
        return true;
    }
    let mut observed_scoped: Vec<ScopedTransactionRef> = Vec::new();
    for bill in bills {
        let Some(observed) = bill.observed_transaction_ref else {
            continue;
        };
        if observed_scoped
            .iter()
            .any(|existing| existing.conflicts_with(observed))
        {
            return true;
        }
        if !observed_scoped.contains(&observed) {
            observed_scoped.push(observed);
        }
    }
    false
}

fn clean_runtime_markers(mut bill: DedupBill) -> DedupBill {
    bill.observed_alipay_ref = None;
    bill.observed_transaction_ref = None;
    // 中文说明：返回给后续阶段前清理仅用于本轮算法内部的删除和数据库重复标记。
    bill.removed = false;
    bill.duplicate_of_db_id = None;
    bill
}

#[tracing::instrument(level = "debug", skip_all)]
fn merge_template_id(target: &mut DedupBill, template_id: &Option<String>) {
    if let Some(template_id) = template_id {
        append_id(&mut target.merged_template_ids, template_id);
    }
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：把被合并账单的模板 id 传递到保留账单，保留 parser template 来源链。
fn merge_template_ids_from_bill(target: &mut DedupBill, secondary: &DedupBill) {
    append_optional_id(&mut target.merged_template_ids, &secondary.template_id);
    append_ids(
        &mut target.merged_template_ids,
        &secondary.merged_template_ids,
    );
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：合并保留账单与被移除账单的可展示字段、来源记录和模板 id，保留 parser tag 可选合并策略。
fn merge_bill_fields(
    bills: &mut [DedupBill],
    keep_index: usize,
    remove_index: usize,
    merge_parser_tags: bool,
) {
    let [target, secondary] = bills
        .get_disjoint_mut([keep_index, remove_index])
        .expect("merge bill indices must be distinct and in bounds");
    secondary.removed = true;
    if target.observed_alipay_ref.is_none() {
        target.observed_alipay_ref = secondary.observed_alipay_ref;
    }
    if target.observed_transaction_ref.is_none() {
        target.observed_transaction_ref = secondary.observed_transaction_ref;
    }
    target.counterparty = merge_field_values(&target.counterparty, &secondary.counterparty);
    target.payment_method = merge_field_values(&target.payment_method, &secondary.payment_method);
    target.description = merge_field_values(&target.description, &secondary.description);
    target.merged_from.push(MergedBillSource {
        source: secondary.source_identifier(),
        date: secondary.date.clone(),
        amount: Some(secondary.amount.to_yuan_string()),
        template_id: secondary.template_id.clone(),
    });
    merge_template_ids_from_bill(target, secondary);
    if merge_parser_tags {
        merge_parser_tags_from_bill(target, secondary);
    }
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：合并 counterparty/payment/description 等文本字段，去重包含关系并用分隔符保留互补信息。
fn merge_field_values(left: &str, right: &str) -> String {
    let left = left.trim();
    let right = right.trim();
    if left.is_empty() && right.is_empty() {
        return String::new();
    }
    if left.is_empty() {
        return right.to_string();
    }
    if right.is_empty() || left == right || left.contains(right) {
        return left.to_string();
    }
    if right.contains(left) {
        return right.to_string();
    }

    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    for value in [left, right] {
        for part in value
            .split('|')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            if let Some(existing_index) = parts
                .iter()
                .position(|existing: &String| part.contains(existing) || existing.contains(part))
            {
                if part.len() > parts[existing_index].len() {
                    seen.remove(&parts[existing_index]);
                    parts[existing_index] = part.to_string();
                    seen.insert(part.to_string());
                }
            } else if seen.insert(part.to_string()) {
                parts.push(part.to_string());
            }
        }
    }
    parts.join(" | ")
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：合并 parser tags 并去重，确保跨来源合并后仍能追踪 parser 家族。
fn merge_parser_tags_from_bill(target: &mut DedupBill, secondary: &DedupBill) {
    let mut tags = normalized_parser_tags(target);
    for tag in normalized_parser_tags(secondary) {
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    target.parser_tags = tags;
}

fn normalized_parser_tags(bill: &DedupBill) -> Vec<String> {
    // 中文说明：归一 parser tag 并在缺失时回退到 parser 来源，确保合并后的来源链仍可追踪。
    let mut tags = Vec::new();
    for tag in &bill.parser_tags {
        let tag = tag.trim().to_lowercase();
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    if tags.is_empty() {
        let source_type = bill.source_type();
        if !source_type.is_empty() {
            tags.push(format!("parser:{source_type}"));
        }
    }
    tags
}

/// 中文说明：构造转账来源快照，记录原始类型、parser、账户、模板和标签，供前端展示转出/转入链路。
#[tracing::instrument(level = "debug", skip_all)]
pub fn build_transfer_source_snapshot(bill: &DedupBill, role: &str) -> TransferSourceSnapshot {
    TransferSourceSnapshot {
        transaction_type: Some(bill.transaction_type.clone()).filter(|value| !value.is_empty()),
        date: Some(bill.date.clone()).filter(|value| !value.is_empty()),
        amount_cents: Some(bill.amount.to_cents()),
        currency: bill.transfer_account_currency.clone(),
        role: role.to_string(),
        original_type: bill.original_type.clone(),
        parser_id: bill.parser_id.clone(),
        source: bill.source_identifier(),
        payment_method: bill.payment_method.clone(),
        counterparty: bill.counterparty.clone(),
        description: bill.description.clone(),
        source_account_id: Some(bill.source_account_id.clone()).filter(|value| !value.is_empty()),
        account_name: first_non_empty([bill.account_name.as_str(), bill.payment_method.as_str()]),
        bill_id: bill.id.clone(),
        template_id: bill.template_id.clone(),
        tags: normalized_parser_tags(bill),
    }
}

fn first_non_empty<const N: usize>(values: [&str; N]) -> String {
    values
        .into_iter()
        .find_map(|value| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then_some(trimmed.to_string())
        })
        .unwrap_or_default()
}

fn append_optional_id(target: &mut Vec<String>, value: &Option<String>) {
    if let Some(value) = value {
        append_id(target, value);
    }
}

fn append_ids(target: &mut Vec<String>, values: &[String]) {
    for value in values {
        append_id(target, value);
    }
}

fn append_id(target: &mut Vec<String>, value: &str) {
    let value = value.trim();
    if !value.is_empty() && !target.iter().any(|existing| existing == value) {
        target.push(value.to_string());
    }
}
