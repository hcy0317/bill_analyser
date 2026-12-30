// 中文导读：Stage 2 历史预览规划器，共享候选生成与查找索引；仍由重复计划先占用匹配两端。

#[derive(Default)]
struct HistoryReconciliationPreviewPlans {
    duplicates: Vec<HistoryDuplicatePreviewPlan>,
    transfers: Vec<HistoryTransferPreviewPlan>,
}

struct HistoryReconciliationIndex<'a> {
    imported_by_key: HashMap<String, &'a DedupBill>,
    history_by_id: HashMap<String, &'a ImportHistoryBillRow>,
}

fn build_history_reconciliation_preview_plans(
    imported_bills: &[DedupBill],
    history_bills: &[ImportHistoryBillRow],
    history_dedup_bills: &[DedupBill],
) -> HistoryReconciliationPreviewPlans {
    if imported_bills.is_empty() || history_bills.is_empty() {
        return HistoryReconciliationPreviewPlans::default();
    }

    let candidates = find_import_reconciliation_candidates(imported_bills, history_dedup_bills);
    let index = HistoryReconciliationIndex {
        imported_by_key: imported_bills
            .iter()
            .map(|bill| (build_reconciliation_import_key(bill), bill))
            .collect(),
        history_by_id: history_bills
            .iter()
            .map(|row| (row.history_bill_id.to_string(), row))
            .collect(),
    };

    let duplicates = build_history_duplicate_preview_plan(&candidates, &index);
    // Only successful duplicate plans exclude transfers, not the duplicate planner's
    // internal attempt to claim a previously used history bill.
    let excluded_import_keys = duplicates
        .iter()
        .map(|plan| plan.import_bill_key.as_str())
        .collect();
    let excluded_history_ids = duplicates.iter().map(|plan| plan.history_bill_id).collect();
    let transfers = build_history_transfer_preview_plan(
        &candidates,
        &index,
        &excluded_import_keys,
        &excluded_history_ids,
    );

    HistoryReconciliationPreviewPlans {
        duplicates,
        transfers,
    }
}
