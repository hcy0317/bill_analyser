// 同批各轮只合并展示字段、来源证据和状态，不改行序、日期或原始金额。
// 仅共享这些不变列，候选资格仍由每轮按当前账单状态判断。
struct DedupColumns {
    datetimes: Vec<Option<NaiveDateTime>>,
    timestamps: Vec<Option<i64>>,
    amount_cents: Vec<i128>,
}

impl DedupColumns {
    fn new(bills: &[DedupBill]) -> Self {
        let datetimes = bills.iter().map(bill_datetime).collect::<Vec<_>>();
        Self {
            timestamps: timestamps_from_datetimes(&datetimes),
            datetimes,
            amount_cents: amount_cents_for_bills(bills),
        }
    }
}

impl SmartDeduplicationEngine {
    /// 中文说明：按固定顺序执行同批重复、平台银行重复、转账、相似重复和拆分账单识别，返回清理 runtime 标记后的结果。
    #[tracing::instrument(level = "debug", skip_all)]
    pub fn process(&self, bills: Vec<DedupBill>) -> DeduplicationResult {
        self.process_with_history(bills, &[])
    }

    pub fn process_with_history(&self, bills: Vec<DedupBill>, history: &[DedupBill]) -> DeduplicationResult {
        let original_count = bills.len();
        let mut bills = bills;
        // Shared only by destructive duplicate/split passes; transfer and history keep their own evidence rules.
        let mut excluded = bills.iter().map(bill_has_date_only_evidence).collect::<Vec<_>>();
        let mut duplicate_groups = find_exact_duplicates(&mut bills, &mut excluded);
        let columns = DedupColumns::new(&bills);
        duplicate_groups.extend(find_platform_bank_duplicates(&mut bills, &mut excluded, &columns));
        duplicate_groups.extend(find_same_batch_duplicates(&mut bills, &mut excluded, &columns));
        let transfer_pairs = find_transfer_pairs_in_batch(&mut bills, history, &columns);
        duplicate_groups.extend(find_similar_duplicates(&mut bills, &mut excluded, &columns));
        let split_groups = find_split_bills(&mut bills, &excluded, &columns);

        let kept_bills: Vec<DedupBill> = bills
            .into_iter()
            .filter(|bill| !bill.removed)
            .map(clean_runtime_markers)
            .collect();
        let removed_count = original_count.saturating_sub(kept_bills.len());

        DeduplicationResult {
            original_count,
            kept_bills,
            removed_count,
            duplicate_groups,
            transfer_pairs,
            split_groups,
        }
    }
}

/// 中文说明：把本次导入账单与数据库历史账单做去重匹配，命中后标记导入账单为数据库重复。
#[tracing::instrument(level = "debug", skip_all)]
pub fn find_database_duplicates(
    imported_bills: &mut [DedupBill],
    existing_bills: &[DedupBill],
) -> Vec<DatabaseDuplicateMatch> {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "matching",
        operation = "find_database_duplicates",
        "business operation entered"
    );
    let mut matches = Vec::new();
    let history_index = HistoryDayAmountIndex::build(existing_bills);

    for (imported_index, imported_bill) in imported_bills.iter_mut().enumerate() {
        if imported_bill.removed {
            continue;
        }
        let Some(imported_dt) = bill_datetime(imported_bill) else {
            continue;
        };
        for (existing_index, _) in history_index.nearby_in_order(
            imported_dt,
            abs_cents(imported_bill.amount),
            DATABASE_TIME_TOLERANCE_SECONDS,
        ) {
            let existing_bill = &existing_bills[existing_index];

            let is_platform_bank_pair = is_platform_source(&imported_bill.source_type())
                != is_platform_source(&existing_bill.source_type());
            let amount_match = if is_platform_bank_pair {
                abs_amount_close(imported_bill.amount, existing_bill.amount)
            } else {
                amount_equal_same_direction(imported_bill.amount, existing_bill.amount)
            };
            if !amount_match {
                continue;
            }

            if duplicate_text_match(imported_bill, existing_bill, is_platform_bank_pair) {
                let reason_type = if is_platform_bank_pair {
                    "平台-银行跨文件重复"
                } else {
                    "与数据库已有账单重复"
                };
                imported_bill.removed = true;
                imported_bill.dedup_type =
                    Some(DeduplicationType::DatabaseDuplicate.as_str().to_string());
                imported_bill.duplicate_of_db_id = existing_bill.id.clone();
                matches.push(DatabaseDuplicateMatch {
                    imported_index,
                    existing_index,
                    existing_bill_id: existing_bill.id.clone(),
                    is_platform_bank_pair,
                    dedup_type: DeduplicationType::DatabaseDuplicate,
                    reason: format!(
                        "{reason_type} (ID={}, 日期={}, 金额={})",
                        existing_bill.id.as_deref().unwrap_or_default(),
                        existing_bill.date,
                        existing_bill.amount.to_yuan_string()
                    ),
                });
                break;
            }
        }
    }

    matches
}

/// 中文说明：识别本次导入与历史账单之间的跨批次转账配对，并补齐目标账户、来源快照和展示字段。
#[tracing::instrument(level = "debug", skip_all)]
pub fn find_cross_batch_transfer_pairs(
    imported_bills: &mut [DedupBill],
    existing_bills: &[DedupBill],
) -> Vec<CrossBatchTransferMatch> {
    let mut choices = vec![None; imported_bills.len()];
    let mut degrees = vec![0usize; imported_bills.len()];
    let mut history_degrees: HashMap<String, usize> = HashMap::new();
    let history_index = HistoryDayAmountIndex::build(existing_bills);
    for (left, imported) in imported_bills.iter().enumerate() {
        if !transfer_row_available(imported) { continue; }
        let Some(dt) = bill_datetime(imported) else { continue; };
        for (right, _) in history_index.nearby_in_order(dt, abs_cents(imported.amount), DATABASE_TIME_TOLERANCE_SECONDS) {
            let history = &existing_bills[right];
            if !transfer_row_available(history) { continue; }
            let Some(id) = history.id.as_ref().filter(|id| !id.trim().is_empty()) else { continue; };
            if amount_opposite(imported.amount, history.amount)
                && transfer_evidence_compatible(imported, history) {
                choices[left] = Some(right);
                degrees[left] += 1;
                *history_degrees.entry(id.clone()).or_default() += 1;
            }
        }
    }
    let mut matches = Vec::new();
    for (imported_index, imported_bill) in imported_bills.iter_mut().enumerate() {
        let Some(existing_index) = choices[imported_index] else { continue; };
        let existing_bill = &existing_bills[existing_index];
        if degrees[imported_index] != 1 || existing_bill.id.as_ref().and_then(|id| history_degrees.get(id)) != Some(&1) { continue; }
        let import_is_outgoing = imported_bill.amount.is_negative();
        let imported_snapshot = imported_bill.clone();
        let (outgoing, incoming) = if import_is_outgoing { (&imported_snapshot, existing_bill) } else { (existing_bill, &imported_snapshot) };
        imported_bill.transaction_type = "转账".to_string();
        imported_bill.dedup_type = Some("transfer_cross_batch".to_string());
        imported_bill.cross_batch_db_id = existing_bill.id.clone();
        imported_bill.transfer_pair_order = Some(if import_is_outgoing { "outgoing_import" } else { "incoming_import" }.to_string());
        imported_bill.transfer_pair_sources = vec![
            build_transfer_source_snapshot(outgoing, "outgoing"),
            build_transfer_source_snapshot(incoming, "incoming"),
        ];
        imported_bill.amount = outgoing.amount;
        imported_bill.source_account_id = outgoing.source_account_id.clone();
        imported_bill.account_name = outgoing.account_name.clone();
        imported_bill.destination_parser_id = incoming.parser_id.clone();
        imported_bill.destination_payment_method = incoming.payment_method.clone();
        imported_bill.destination_counterparty = incoming.counterparty.clone();
        imported_bill.destination_account_id = Some(incoming.source_account_id.clone());
        imported_bill.destination_account_name = first_non_empty([incoming.account_name.as_str(), incoming.payment_method.as_str()]);
            imported_bill.counterparty =
                merge_field_values(&imported_bill.counterparty, &existing_bill.counterparty);
            imported_bill.payment_method =
                merge_field_values(&imported_bill.payment_method, &existing_bill.payment_method);
            imported_bill.description =
                merge_field_values(&imported_bill.description, &existing_bill.description);
            matches.push(CrossBatchTransferMatch {
                imported_index,
                existing_index,
                existing_bill_id: existing_bill.id.clone(),
                dedup_type: "transfer_cross_batch".to_string(),
            });

    }
    matches
}

/// 中文说明：生成导入账单与历史账单的 reconciliation 候选，用于前端人工确认重复或转账历史关系。
#[tracing::instrument(level = "debug", skip_all)]
pub fn find_import_reconciliation_candidates(
    imported_bills: &[DedupBill],
    existing_bills: &[DedupBill],
) -> Vec<ImportReconciliationCandidate> {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "matching",
        operation = "find_import_reconciliation_candidates",
        "business operation entered"
    );
    let mut candidates = Vec::new();
    let mut matched_pairs = HashSet::new();
    let history_index = HistoryDayAmountIndex::build(existing_bills);

    for imported_bill in imported_bills {
        if imported_bill.skip_reconciliation_candidate {
            continue;
        }
        let Some(imported_dt) = bill_datetime(imported_bill) else {
            continue;
        };
        let import_bill_key = build_reconciliation_import_key(imported_bill);
        for (existing_index, existing_dt) in history_index.nearby_in_order(
            imported_dt,
            abs_cents(imported_bill.amount),
            DATABASE_TIME_TOLERANCE_SECONDS,
        ) {
            let existing_bill = &existing_bills[existing_index];
            let time_diff_seconds = (imported_dt - existing_dt).num_seconds().abs();

            let Some((candidate_type, reason)) =
                resolve_reconciliation_candidate_type(imported_bill, existing_bill)
            else {
                continue;
            };
            let tolerance_seconds = reconciliation_candidate_time_tolerance_seconds(candidate_type);
            if time_diff_seconds > tolerance_seconds {
                continue;
            }
            let existing_bill_id = existing_bill.id.clone();
            let pair_key = format!(
                "{}|{}|{}",
                candidate_type.as_str(),
                existing_bill_id.as_deref().unwrap_or_default(),
                import_bill_key
            );
            if !matched_pairs.insert(pair_key) {
                continue;
            }

            let amount_abs = Money::from_cents(abs_cents(imported_bill.amount) as i64);
            let day_key = imported_dt.date().format("%Y-%m-%d").to_string();
            let group_key = format!(
                "import_reconciliation:{}:bill:{}:amount:{}:{}",
                candidate_type.as_str(),
                existing_bill_id.as_deref().unwrap_or_default(),
                amount_abs.to_yuan_string(),
                day_key
            );
            let time_score_percent =
                100 - ((time_diff_seconds * 100) / tolerance_seconds.max(1)).clamp(0, 100) as u8;
            let score_percent = 80 + ((19 * u16::from(time_score_percent)) / 100) as u8;
            candidates.push(ImportReconciliationCandidate {
                candidate_id: build_reconciliation_candidate_id(
                    candidate_type,
                    existing_bill_id.as_deref().unwrap_or_default(),
                    &import_bill_key,
                ),
                candidate_type,
                import_bill_key: import_bill_key.clone(),
                existing_bill_id,
                group_key,
                amount_abs,
                time_diff_seconds,
                score_percent,
                level: if time_diff_seconds <= TIME_TOLERANCE_SECONDS {
                    "high".to_string()
                } else {
                    "medium".to_string()
                },
                reason,
            });
        }
    }

    candidates
}
