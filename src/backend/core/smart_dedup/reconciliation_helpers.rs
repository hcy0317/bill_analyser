#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：为导入账单生成稳定 reconciliation key，优先使用 preview/session/template，缺失时才 hash 业务字段。
pub fn build_reconciliation_import_key(bill: &DedupBill) -> String {
    if let Some(preview_id) = &bill.preview_id {
        if !preview_id.trim().is_empty() {
            return format!("preview:{}", preview_id.trim());
        }
    }

    if let (Some(session_id), Some(template_id)) = (&bill.session_id, &bill.template_id) {
        if !session_id.trim().is_empty() && !template_id.trim().is_empty() {
            return format!(
                "session:{}:template:{}",
                session_id.trim(),
                template_id.trim()
            );
        }
    }

    let key = format!(
        "{}|{}|{}|{}|{}|{}",
        bill.date,
        bill.amount.to_yuan_string(),
        bill.counterparty,
        bill.description,
        bill.parser_id,
        bill.source_account_id
    );
    format!("hash:{}", stable_hash_hex(&key))
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：生成 reconciliation 候选 id，把候选类型、历史账单和导入 key 绑定为前端可追踪标识。
fn build_reconciliation_candidate_id(
    candidate_type: ReconciliationCandidateType,
    existing_bill_id: &str,
    import_bill_key: &str,
) -> String {
    format!(
        "reconcile:import:{}:bill:{}:{}",
        candidate_type.as_str(),
        existing_bill_id,
        stable_hash_hex(import_bill_key)
    )
}

fn reconciliation_candidate_time_tolerance_seconds(
    candidate_type: ReconciliationCandidateType,
) -> i64 {
    match candidate_type {
        ReconciliationCandidateType::Duplicate => TIME_TOLERANCE_SECONDS,
        ReconciliationCandidateType::Transfer => DATABASE_TIME_TOLERANCE_SECONDS,
    }
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：判断导入账单与历史账单可提示为重复还是转账，并返回前端展示用 reason token。
fn resolve_reconciliation_candidate_type(
    imported_bill: &DedupBill,
    existing_bill: &DedupBill,
) -> Option<(ReconciliationCandidateType, String)> {
    if (abs_cents(imported_bill.amount) - abs_cents(existing_bill.amount)).abs()
        > AMOUNT_TOLERANCE_CENTS
    {
        return None;
    }

    let duplicate_evidence = has_reconciliation_duplicate_evidence(imported_bill, existing_bill);

    if amount_opposite(imported_bill.amount, existing_bill.amount) {
        if !transfer_row_available(imported_bill) || !transfer_row_available(existing_bill)
            || !transfer_evidence_compatible(imported_bill, existing_bill) {
            return None;
        }
        return Some((
            ReconciliationCandidateType::Transfer,
            "opposite_amount|same_day|time_close".to_string(),
        ));
    }

    if amount_equal_same_direction(imported_bill.amount, existing_bill.amount) && duplicate_evidence
    {
        return Some((
            ReconciliationCandidateType::Duplicate,
            "same_amount|same_direction|same_day|time_close|duplicate_text_evidence".to_string(),
        ));
    }

    None
}

// 中文说明：汇总 counterparty、description、payment 和组合文本相似度，作为历史重复候选的文本证据。
fn has_reconciliation_duplicate_evidence(
    imported_bill: &DedupBill,
    existing_bill: &DedupBill,
) -> bool {
    if conflicting_transaction_refs([imported_bill, existing_bill])
        || has_conflicting_specific_text(&imported_bill.counterparty, &existing_bill.counterparty)
        || has_conflicting_specific_text(&imported_bill.description, &existing_bill.description)
    {
        return false;
    }
    if text_evidence_matches(
        &imported_bill.counterparty,
        &existing_bill.counterparty,
        SIMILARITY_THRESHOLD,
    ) || text_evidence_matches(
        &imported_bill.description,
        &existing_bill.description,
        SIMILARITY_THRESHOLD,
    ) {
        return true;
    }
    if !is_generic_channel_or_bank_label(&imported_bill.payment_method)
        && !is_generic_channel_or_bank_label(&existing_bill.payment_method)
        && text_evidence_matches(
            &imported_bill.payment_method,
            &existing_bill.payment_method,
            SIMILARITY_THRESHOLD,
        )
    {
        return true;
    }

    let has_descriptive_text = [
        &imported_bill.counterparty,
        &imported_bill.description,
        &existing_bill.counterparty,
        &existing_bill.description,
    ]
    .iter()
    .any(|value| !value.trim().is_empty());
    if !has_descriptive_text {
        return false;
    }

    let imported_text = bill_text_for_intent(imported_bill);
    let existing_text = bill_text_for_intent(existing_bill);
    text_evidence_matches(&imported_text, &existing_text, 0.62)
}


// 中文说明：使用固定 FNV-1a 风格 hash 生成跨平台稳定 key，避免 reconciliation id 依赖随机 hasher。
fn stable_hash_hex(input: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

// 中文说明：计算 LCS 长度供轻量文本相似度使用，不引入额外依赖或运行时状态。
fn longest_common_subsequence_len(left: &[char], right: &[char]) -> usize {
    let mut previous = vec![0; right.len() + 1];
    let mut current = vec![0; right.len() + 1];

    for left_char in left {
        for (right_index, right_char) in right.iter().enumerate() {
            current[right_index + 1] = if left_char == right_char {
                previous[right_index] + 1
            } else {
                previous[right_index + 1].max(current[right_index])
            };
        }
        std::mem::swap(&mut previous, &mut current);
        current.fill(0);
    }

    previous[right.len()]
}

fn source_priority(source_id: &str) -> i32 {
    let normalized = normalized_source(source_id);
    match normalized.as_str() {
        "wechat" => 1,
        "alipay" => 2,
        "qq" => 3,
        "jd_finance" => 4,
        "meituan" => 5,
        source if is_bank_source(source) => 10,
        _ => 100,
    }
}

fn normalized_source(source_id: &str) -> String {
    source_id.trim().to_lowercase()
}

fn is_platform_source(source: &str) -> bool {
    PLATFORM_SOURCES.contains(&source)
}

fn is_bank_source(source: &str) -> bool {
    BANK_SOURCES.contains(&source)
}
