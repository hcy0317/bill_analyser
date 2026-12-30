fn is_platform_bank_duplicate_candidate(platform_bill: &DedupBill, bank_bill: &DedupBill) -> bool {
    amount_same_direction(platform_bill.amount, bank_bill.amount)
}

const GENERIC_CHANNEL_PREFIXES: &[&str] = &[
    "财付通-",
    "财付通/",
    "微信支付-",
    "微信支付/",
    "微信-",
    "支付宝-",
    "支付宝/",
    "银联-",
    "银联/",
    "网联-",
    "快捷支付-",
];

const GENERIC_BANK_OR_CHANNEL_LABELS: &[&str] = &[
    "财付通",
    "微信支付",
    "微信",
    "支付宝",
    "支付宝(中国)网络技术有限公司",
    "支付宝（中国）网络技术有限公司",
    "银联",
    "中国银联",
    "网联",
    "网银",
    "网上消费",
    "银行消费",
    "银行卡消费",
    "信用卡消费",
    "刷卡消费",
    "pos消费",
    "快捷支付",
    "消费",
    "支付",
    "付款",
    "收款",
    "交易",
    "代扣",
    "银行卡",
    "信用卡",
    "储蓄卡",
    "借记卡",
    "pos",
    "商户",
    "未知",
    "其他",
    "/",
    "-",
];

fn normalize_merchant_label(raw: &str) -> String {
    let mut normalized = raw.trim().to_lowercase();
    for prefix in GENERIC_CHANNEL_PREFIXES {
        if let Some(rest) = normalized.strip_prefix(prefix) {
            normalized = rest.trim().to_string();
            break;
        }
    }
    normalized
}

fn is_generic_channel_or_bank_label(raw: &str) -> bool {
    let normalized = normalize_merchant_label(raw);
    normalized.is_empty()
        || GENERIC_BANK_OR_CHANNEL_LABELS.contains(&normalized.as_str())
        || is_platform_source(&normalized)
        || is_bank_source(&normalized)
}

fn has_conflicting_specific_text(left: &str, right: &str) -> bool {
    let left_norm = normalize_merchant_label(left);
    let right_norm = normalize_merchant_label(right);
    if left_norm.is_empty()
        || right_norm.is_empty()
        || is_generic_channel_or_bank_label(&left_norm)
        || is_generic_channel_or_bank_label(&right_norm)
    {
        return false;
    }
    !text_evidence_matches(&left_norm, &right_norm, SIMILARITY_THRESHOLD)
}

fn has_conflicting_platform_bank_merchants(
    platform_bill: &DedupBill,
    bank_bill: &DedupBill,
) -> bool {
    if !has_conflicting_specific_text(&platform_bill.counterparty, &bank_bill.counterparty) {
        return false;
    }
    !text_evidence_matches(
        &platform_bill.description,
        &bank_bill.description,
        SIMILARITY_THRESHOLD,
    ) && !text_evidence_matches(
        &platform_bill.counterparty,
        &bank_bill.description,
        SIMILARITY_THRESHOLD,
    ) && !text_evidence_matches(
        &platform_bill.description,
        &bank_bill.counterparty,
        SIMILARITY_THRESHOLD,
    )
}

struct HistoryDayAmountIndex {
    buckets: HashMap<(chrono::NaiveDate, i128), Vec<(usize, NaiveDateTime)>>,
}

impl HistoryDayAmountIndex {
    fn build(existing_bills: &[DedupBill]) -> Self {
        let mut buckets: HashMap<(chrono::NaiveDate, i128), Vec<(usize, NaiveDateTime)>> =
            HashMap::new();
        for (index, bill) in existing_bills.iter().enumerate() {
            let Some(dt) = bill_datetime(bill) else {
                continue;
            };
            buckets
                .entry((dt.date(), abs_cents(bill.amount)))
                .or_default()
                .push((index, dt));
        }
        Self { buckets }
    }

    fn nearby_in_order(
        &self,
        dt: NaiveDateTime,
        target_abs_cents: i128,
        tolerance_seconds: i64,
    ) -> Vec<(usize, NaiveDateTime)> {
        let day = dt.date();
        let mut matched = Vec::new();
        for amount in amount_tolerance_values(target_abs_cents) {
            if amount < 0 {
                continue;
            }
            if let Some(entries) = self.buckets.get(&(day, amount)) {
                for &(index, existing_dt) in entries {
                    if time_close(dt, existing_dt, tolerance_seconds) {
                        matched.push((index, existing_dt));
                    }
                }
            }
        }
        matched.sort_unstable_by_key(|(index, _)| *index);
        matched
    }
}

// 中文说明：判断两笔账单是否有足够文本证据可合并，平台-银行组合比同源去重更严格。
fn duplicate_text_match(left: &DedupBill, right: &DedupBill, is_platform_bank_pair: bool) -> bool {
    let desc_similar =
        text_evidence_matches(&left.description, &right.description, SIMILARITY_THRESHOLD);
    let counterparty_similar = text_evidence_matches(
        &left.counterparty,
        &right.counterparty,
        SIMILARITY_THRESHOLD,
    );
    if is_platform_bank_pair {
        desc_similar || counterparty_similar
    } else {
        desc_similar
            || counterparty_similar
            || (left.description.is_empty() && right.description.is_empty())
    }
}

fn text_evidence_matches(left: &str, right: &str, threshold: f64) -> bool {
    let left = left.trim().to_lowercase();
    let right = right.trim().to_lowercase();
    if left.is_empty() || right.is_empty() {
        return false;
    }
    left.contains(&right)
        || right.contains(&left)
        || normalized_similarity(&left, &right) >= threshold
}

fn bill_text_for_intent(bill: &DedupBill) -> String {
    [
        &bill.counterparty,
        &bill.payment_method,
        &bill.description,
        &bill.original_category,
        &bill.main_category,
        &bill.sub_category,
    ]
    .iter()
    .filter_map(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    })
    .collect::<Vec<_>>()
    .join(" ")
}

fn bill_has_date_only_evidence(bill: &DedupBill) -> bool {
    bill.observed_date_only || is_bill_calendar_date(&bill.date)
}

fn bill_datetime(bill: &DedupBill) -> Option<NaiveDateTime> {
    parse_bill_datetime(&bill.date).map(|value| value.inner())
}

fn time_close(left: NaiveDateTime, right: NaiveDateTime, tolerance_seconds: i64) -> bool {
    (left - right).num_seconds().abs() <= tolerance_seconds
}

fn same_day(left: NaiveDateTime, right: NaiveDateTime) -> bool {
    left.date() == right.date()
}

fn abs_amount_close(left: Money, right: Money) -> bool {
    (abs_cents(left) - abs_cents(right)).abs() <= AMOUNT_TOLERANCE_CENTS
}

fn amount_equal_same_direction(left: Money, right: Money) -> bool {
    abs_amount_close(left, right) && amount_same_direction(left, right)
}

fn amount_opposite(left: Money, right: Money) -> bool {
    abs_amount_close(left, right) && i128::from(left.to_cents()) * i128::from(right.to_cents()) < 0
}

fn amount_same_direction(left: Money, right: Money) -> bool {
    (left.to_cents() >= 0 && right.to_cents() >= 0) || (left.to_cents() < 0 && right.to_cents() < 0)
}

fn abs_cents(amount: Money) -> i128 {
    let cents = i128::from(amount.to_cents());
    if cents < 0 {
        -cents
    } else {
        cents
    }
}

fn normalized_similarity(left: &str, right: &str) -> f64 {
    // 中文说明：用包含关系和 LCS 相似度判断账单文本接近程度，支撑重复、相似和 reconciliation 证据。
    let left = left.trim().to_lowercase();
    let right = right.trim().to_lowercase();
    if left.is_empty() && right.is_empty() {
        return 1.0;
    }
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    if left == right || left.contains(&right) || right.contains(&left) {
        return 1.0;
    }

    let left_chars: Vec<char> = left.chars().collect();
    let right_chars: Vec<char> = right.chars().collect();
    let lcs = longest_common_subsequence_len(&left_chars, &right_chars);
    (2.0 * lcs as f64) / (left_chars.len() + right_chars.len()) as f64
}
