// 中文说明：在同批导入内识别相反金额的转账配对，保留转出记录并把转入记录折叠为目标账户信息。
#[cfg(test)]
#[path = "transfer_pairs_tests.rs"]
mod transfer_pairs_tests;

#[tracing::instrument(level = "debug", skip_all)]
#[cfg(test)]
fn find_transfer_pairs(bills: &mut [DedupBill]) -> Vec<TransferPair> {
    find_transfer_pairs_with_history(bills, &[])
}

#[cfg(test)]
fn find_transfer_pairs_with_history(bills: &mut [DedupBill], history: &[DedupBill]) -> Vec<TransferPair> {
    let columns = DedupColumns::new(bills);
    find_transfer_pairs_in_batch(bills, history, &columns)
}

fn find_transfer_pairs_in_batch(
    bills: &mut [DedupBill],
    history: &[DedupBill],
    columns: &DedupColumns,
) -> Vec<TransferPair> {
    let mut pairs = Vec::new();
    let DedupColumns { datetimes, timestamps, amount_cents: amounts } = columns;
    let buckets = build_time_amount_buckets(0..bills.len(), timestamps, |i| amounts[i]);
    let mut choices = vec![None; bills.len()];
    let history_index = HistoryDayAmountIndex::build(history);
    let mut history_degrees = vec![0usize;history.len()];
    let mut history_choices = vec![None;bills.len()];
    // Analyze the immutable neighborhood first; consumed rows must not manufacture uniqueness.
    for left in 0..bills.len() {
        if !transfer_row_available(&bills[left]) { continue; }
        let (Some(ts), Some(dt)) = (timestamps[left], datetimes[left]) else { continue; };
        'candidates: for amount in amount_tolerance_values(-amounts[left]) {
            for right in nearby_time_amount_indices(&buckets, ts, amount) {
                if left == right || !transfer_row_available(&bills[right]) { continue; }
                let Some(other_dt) = datetimes[right] else { continue; };
                if !same_day(dt, other_dt)
                    || !time_close(dt, other_dt, TIME_TOLERANCE_SECONDS)
                    || !amount_opposite(bills[left].amount, bills[right].amount)
                    || !transfer_evidence_compatible(&bills[left], &bills[right]) {
                    continue;
                }
                bills[left].has_same_batch_transfer_candidate = true;
                if choices[left].is_some() {
                    choices[left] = None;
                    bills[left].transfer_review_reason = Some("Multiple transfer candidates; original transactions kept separate".into());
                    break 'candidates;
                }
                choices[left] = Some(right);
            }
        }
        let mut history_count = 0usize;
        for (index, _) in history_index
            .nearby_in_order(dt, abs_cents(bills[left].amount), DATABASE_TIME_TOLERANCE_SECONDS)
            .into_iter()
            .filter(|(index, _)| {
                let other = &history[*index];
                transfer_row_available(other)
                    && amount_opposite(bills[left].amount, other.amount)
                    && transfer_evidence_compatible(&bills[left], other)
            })
        {
            history_degrees[index] = (history_degrees[index]+1).min(2);
            history_count = (history_count+1).min(2);
            history_choices[left] = Some(index);
        }
        if history_count > 0 && bills[left].has_same_batch_transfer_candidate {
            choices[left] = None;
            bills[left].transfer_review_reason = Some("Competing current and historical transfer candidates; original transactions kept separate".into());
        } else if history_count > 1 {
            bills[left].transfer_review_reason = Some("Multiple historical transfer candidates; original transactions kept separate".into());
        }
    }
    for (left, choice) in history_choices.into_iter().enumerate() {
        if choice.is_some_and(|index| history_degrees[index] > 1) {
            bills[left].transfer_review_reason = Some("Transfer counterpart has competing candidates; original transactions kept separate".into());
        }
    }
    for left_index in 0..bills.len() {
        let Some(right_index) = choices[left_index] else { continue; };
        if choices[right_index] != Some(left_index) {
            bills[left_index].transfer_review_reason = Some("Transfer counterpart has competing candidates; original transactions kept separate".into());
            continue;
        }
        if right_index <= left_index { continue; }
        let (outgoing_index, incoming_index) = if bills[left_index].amount.is_negative() {
            (left_index, right_index)
        } else {
            (right_index, left_index)
        };
        let [outgoing_bill, incoming_bill] = bills
            .get_disjoint_mut([outgoing_index,incoming_index])
            .expect("same-batch transfer indices must be distinct and in bounds");
        let source_snapshots = vec![
            build_transfer_source_snapshot(outgoing_bill, "outgoing"),
            build_transfer_source_snapshot(incoming_bill, "incoming"),
        ];
        outgoing_bill.transaction_type = "转账".to_string();
        outgoing_bill.dedup_type = Some(DeduplicationType::Transfer.as_str().to_string());
        incoming_bill.transaction_type = "转账".to_string();
        incoming_bill.removed = true;
        incoming_bill.merged_into = outgoing_bill.template_id.clone();
        outgoing_bill.transfer_pair_order = Some("outgoing_first".to_string());
        outgoing_bill.transfer_pair_sources = source_snapshots;
        outgoing_bill.destination_parser_id = incoming_bill.parser_id.clone();
        outgoing_bill.destination_payment_method = incoming_bill.payment_method.clone();
        outgoing_bill.destination_counterparty = incoming_bill.counterparty.clone();
        outgoing_bill.destination_account_id =
            Some(incoming_bill.source_account_id.clone()).filter(|value| !value.is_empty());
        outgoing_bill.destination_account_name = first_non_empty([
            incoming_bill.account_name.as_str(),
            incoming_bill.payment_method.as_str(),
        ]);
        merge_template_ids_from_bill(outgoing_bill, incoming_bill);
        outgoing_bill.counterparty = merge_field_values(
            &outgoing_bill.counterparty,
            &incoming_bill.counterparty,
        );
        outgoing_bill.payment_method = merge_field_values(
            &outgoing_bill.payment_method,
            &incoming_bill.payment_method,
        );
        outgoing_bill.description = merge_field_values(
            &outgoing_bill.description,
            &incoming_bill.description,
        );
        pairs.push(TransferPair {
            outgoing_index,
            incoming_index,
            cross_batch_db_id: None,
        });
    }

    pairs
}

fn transfer_row_available(bill: &DedupBill) -> bool {
    !bill.removed && bill.amount != Money::ZERO
        && match bill.transaction_type.trim() {
            "收入" | "income" => !bill.amount.is_negative(),
            "支出" | "expense" => bill.amount.is_negative(),
            _ => false,
        }
        && !matches!(bill.transaction_type.trim(), "转账" | "transfer")
        && !matches!(bill.dedup_type.as_deref(), Some("transfer" | "transfer_cross_batch"))
        && bill.cross_batch_db_id.is_none()
        && bill.transfer_pair_sources.is_empty()
        && bill.destination_account_id.as_deref().is_none_or(|id| id.trim().is_empty() || id == "0")
}

fn transfer_evidence_compatible(left: &DedupBill, right: &DedupBill) -> bool {
    let account = |bill: &DedupBill| bill.source_account_id.trim().parse::<i64>().ok().filter(|id| *id > 0);
    let (Some(left_id), Some(right_id)) = (account(left), account(right)) else { return false; };
    let (Some(left_currency), Some(right_currency)) = (&left.transfer_account_currency, &right.transfer_account_currency) else { return false; };
    left_id != right_id && left_currency.len() == 3
        && left_currency.bytes().all(|byte| byte.is_ascii_uppercase())
        && left_currency == right_currency
}
