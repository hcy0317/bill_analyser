use super::*;

fn build_history_reconciliation_preview_plans(
    imported_bills: &[DedupBill],
    history_bills: &[ImportHistoryBillRow],
) -> HistoryReconciliationPreviewPlans {
    let history_dedup_bills = history_bills
        .iter()
        .map(|row| row.bill.clone())
        .collect::<Vec<_>>();
    super::build_history_reconciliation_preview_plans(
        imported_bills,
        history_bills,
        &history_dedup_bills,
    )
}

fn imported(id: i64, seconds: &str, cents: i64, account: &str, merchant: &str) -> DedupBill {
    DedupBill {
        template_id: Some(id.to_string()),
        session_id: Some("fixture".into()),
        source_account_id: account.into(),
        transfer_account_currency: Some("CNY".into()),
        date: format!("2026-10-03 {seconds}"),
        amount: bill_analyser_core::primitives::Money::from_cents(cents),
        transaction_type: if cents < 0 { "支出" } else { "收入" }.into(),
        parser_id: "alipay".into(),
        counterparty: merchant.into(),
        ..Default::default()
    }
}

fn history(id: i64, time: &str, cents: i64, account: &str, merchant: &str) -> ImportHistoryBillRow {
    let version = id + 10;
    ImportHistoryBillRow {
        history_bill_id: id,
        history_bill_version: version,
        bill: DedupBill {
            id: Some(id.to_string()),
            template_id: None,
            session_id: None,
            parser_id: "history_db".into(),
            ..imported(id, time, cents, account, merchant)
        },
        snapshot: json!({"id": id, "version": version}),
    }
}

fn staged_preview(id: i64, draft: &ImportPreviewDraft) -> ImportPreviewRow {
    let mut row = serde_json::to_value(draft).unwrap();
    row["id"] = json!(id);
    row["row_version"] = json!(1);
    row["session_id"] = json!("fixture");
    row["user_id"] = json!(1);
    row["created_at"] = json!("2026-10-03 12:30:00");
    serde_json::from_value(row).unwrap()
}

#[test]
fn history_planner_returns_no_plans_for_empty_or_ineligible_inputs() {
    let row = imported(11, "12:00:00", -10_000, "11", "synthetic store");
    let other = history(101, "12:00:01", 12_000, "12", "synthetic store");
    for (imports, histories) in [
        (&[][..], std::slice::from_ref(&other)),
        (std::slice::from_ref(&row), &[][..]),
        (std::slice::from_ref(&row), std::slice::from_ref(&other)),
    ] {
        let plans = build_history_reconciliation_preview_plans(imports, histories);
        assert!(plans.duplicates.is_empty());
        assert!(plans.transfers.is_empty());
    }
}

#[test]
fn history_planner_prioritizes_score_and_preserves_exclusions_legs_and_pending_confirmation() {
    let imports = [
        imported(12, "12:01:00", -30_000, "11", "synthetic second store"),
        imported(21, "12:04:00", 20_001, "41", "synthetic transfer"),
        imported(11, "12:00:00", -10_000, "11", "synthetic first store"),
        imported(31, "12:00:04", 10_000, "11", ""),
    ];
    let histories = [
        history(302, "12:01:03", -30_000, "13", "synthetic second store"),
        history(301, "12:01:00", -30_000, "13", "synthetic second store"),
        history(202, "12:04:01", -20_000, "31", "synthetic transfer"),
        history(101, "12:00:03", -10_000, "12", "synthetic first store"),
        history(102, "12:00:02", 10_000, "14", "synthetic first store"),
    ];
    // Both cross-direction edges are eligible on their own. In the full batch,
    // the successful duplicate claims the import and history endpoints first.
    for (import, history) in [(&imports[2], &histories[4]), (&imports[3], &histories[3])] {
        let plans = build_history_reconciliation_preview_plans(
            std::slice::from_ref(import),
            std::slice::from_ref(history),
        );
        assert!(plans.duplicates.is_empty());
        assert_eq!(plans.transfers.len(), 1);
        assert_eq!(plans.transfers[0].history_bill_id, history.history_bill_id);
    }

    let plans = build_history_reconciliation_preview_plans(&imports, &histories);
    // The exact-time H301 must beat H302 even though H302 appears first.
    assert_eq!(
        plans
            .duplicates
            .iter()
            .map(|plan| (plan.import_template_id, plan.history_bill_id))
            .collect::<Vec<_>>(),
        [(Some(12), 301), (Some(11), 101)]
    );
    let duplicate = &plans.duplicates[1];
    let duplicate_key = "import_reconciliation:duplicate:bill:101:amount:100.00:2026-10-03";
    let duplicate_id = "reconcile:import:duplicate:bill:101:b19b89f6c5af07a4";
    let draft = &duplicate.preview_draft;
    assert_eq!(duplicate.group_key, duplicate_key);
    assert_eq!(duplicate.import_bill_key, "session:fixture:template:11");
    assert_eq!(draft.preview_date, "2026-10-03 12:00:03");
    assert_eq!(draft.preview_source_account_id, Some(12));
    assert_eq!(draft.dedup_source_ids, [11]);
    assert!(!draft.preview_selected);
    let feedback = &draft.preview_matching_feedback;
    assert_eq!(
        feedback["dedup"]["source_chain"][0]["role"],
        "current_bill_base"
    );
    assert_eq!(
        feedback["dedup"]["source_chain"][1]["role"],
        "import_duplicate"
    );
    assert_eq!(feedback["reconciliation"]["candidate_id"], duplicate_id);
    assert_eq!(feedback["reconciliation"]["review_status"], "pending");
    assert_eq!(duplicate.materialization.history_bill_version, 111);
    assert_eq!(
        duplicate.materialization.materialized_payload["operation"],
        "update_history"
    );
    assert_eq!(
        duplicate.materialization.materialized_payload["history_snapshot"],
        json!({"id":101,"version":111})
    );
    assert_eq!(
        duplicate.materialization.materialized_payload["merged_preview"],
        serde_json::to_value(draft).unwrap()
    );

    assert_eq!(plans.transfers.len(), 1);
    let transfer = &plans.transfers[0];
    let transfer_key = "import_reconciliation:transfer:bill:202:amount:200.01:2026-10-03";
    let transfer_id = "reconcile:import:transfer:bill:202:b19179f6c5a697ef";
    assert_eq!(
        (transfer.import_template_id, transfer.history_bill_id),
        (Some(21), 202)
    );
    assert_eq!(transfer.group_key, transfer_key);
    assert_eq!(
        (
            transfer.history_role.as_str(),
            transfer.import_role.as_str()
        ),
        ("outgoing", "incoming")
    );
    let draft = &transfer.preview_draft;
    assert_eq!(draft.preview_date, "2026-10-03 12:04:01");
    assert_eq!(
        (
            draft.preview_source_account_id,
            draft.preview_destination_account_id
        ),
        (Some(31), Some(41))
    );
    assert_eq!(
        (
            draft.preview_amount_cents,
            draft.preview_destination_amount_cents
        ),
        (20_000, 20_001)
    );
    assert_eq!(draft.dedup_source_ids, [21]);
    assert!(!draft.preview_selected);
    let feedback = &draft.preview_matching_feedback;
    assert_eq!(feedback["reconciliation"]["candidate_id"], transfer_id);
    assert_eq!(feedback["reconciliation"]["review_status"], "pending");
    assert_eq!(
        feedback["dedup"]["source_chain"][0]["role"],
        "current_bill_outgoing"
    );
    assert_eq!(
        feedback["dedup"]["source_chain"][1]["role"],
        "import_incoming"
    );
    assert_eq!(transfer.materialization.history_bill_version, 212);
    assert_eq!(
        transfer.materialization.materialized_payload["candidate_id"],
        transfer_id
    );
    assert_eq!(
        transfer.materialization.materialized_payload["group_key"],
        transfer_key
    );
    assert_eq!(
        transfer.materialization.materialized_payload["operation"],
        "merge_transfer_history"
    );
    assert_eq!(
        transfer.materialization.materialized_payload["history_snapshot"],
        json!({"id":202,"version":212})
    );
    assert_eq!(
        transfer.materialization.materialized_payload["merged_preview"],
        serde_json::to_value(draft).unwrap()
    );

    let preview_rows = [
        staged_preview(501, &duplicate.preview_draft),
        staged_preview(502, draft),
    ];
    let groups = build_import_match_decision_groups(ImportMatchDecisionGroupInput {
        session_id: "fixture",
        duplicate_groups: &[],
        transfer_pairs: &[],
        templates: &[],
        standard_rows: &[],
        preview_rows: &preview_rows,
        history_duplicate_plan: &plans.duplicates,
        history_transfer_plan: &plans.transfers,
    });
    assert_eq!(groups.len(), 2);
    for (group, (key, operation, row_id, historical_id, roles)) in groups.iter().zip([
        (
            duplicate_key,
            "update_history",
            501,
            101,
            ["history_base", "import_duplicate"],
        ),
        (
            transfer_key,
            "merge_transfer_history",
            502,
            202,
            ["history_outgoing", "import_incoming"],
        ),
    ]) {
        assert_eq!(group.group_key, key);
        assert_eq!(group.decision_status, "pending");
        assert_eq!(group.base_preview_row_id, Some(row_id));
        assert_eq!(group.signal_payload["planned_operation"], operation);
        assert_eq!(group.members[0].history_bill_id, Some(historical_id));
        assert_eq!(group.members[1].history_bill_id, None);
        assert_eq!(
            group
                .members
                .iter()
                .map(|member| member.member_role.as_str())
                .collect::<Vec<_>>(),
            roles
        );
    }
}

#[test]
fn contested_transfer_degrees_do_not_suppress_an_independent_unique_pair() {
    let imports = [
        imported(11, "12:00:00", -10_000, "11", "first card"),
        imported(12, "12:00:02", -10_000, "11", "second card"),
        imported(21, "12:02:00", -20_000, "21", "other card"),
    ];
    let histories = [
        history(101, "12:00:01", 10_000, "12", "first history"),
        history(102, "12:00:02", 10_000, "13", "second history"),
        history(202, "12:02:03", 20_000, "22", "other history"),
    ];
    for (imported, history) in [
        (
            vec![imports[0].clone(), imports[2].clone()],
            histories.to_vec(),
        ),
        (
            vec![imports[0].clone(), imports[2].clone()],
            histories.iter().rev().cloned().collect(),
        ),
        (
            imports.to_vec(),
            vec![histories[0].clone(), histories[2].clone()],
        ),
    ] {
        let plans = build_history_reconciliation_preview_plans(&imported, &history);
        assert!(plans.duplicates.is_empty());
        assert_eq!(plans.transfers.len(), 1);
        assert_eq!(plans.transfers[0].history_bill_id, 202);
        assert_eq!(plans.transfers[0].history_role, "incoming");
        assert_eq!(plans.transfers[0].import_role, "outgoing");
    }
}

#[test]
fn same_batch_transfer_evidence_still_prevents_history_upgrade() {
    let mut row = imported(11, "12:00:00", -10_000, "11", "synthetic stranger");
    let other = history(101, "12:00:01", 10_000, "12", "synthetic other leg");
    assert_eq!(
        build_history_reconciliation_preview_plans(
            std::slice::from_ref(&row),
            std::slice::from_ref(&other)
        )
        .transfers
        .len(),
        1
    );
    row.has_same_batch_transfer_candidate = true;
    let plans = build_history_reconciliation_preview_plans(&[row], &[other]);
    assert!(plans.duplicates.is_empty());
    assert!(plans.transfers.is_empty());
}

#[test]
fn failed_duplicate_claim_leaves_both_endpoints_available_for_later_edges() {
    // I1-H1 (1s) wins. I2-H1 (9s) loses without consuming I2, so I2-H2 (20s) succeeds.
    let mut imports = [
        imported(11, "12:00:00", -10_000, "11", "synthetic store"),
        imported(12, "12:00:10", -10_000, "11", "synthetic store"),
    ];
    let mut histories = [
        history(101, "12:00:01", -10_000, "12", "synthetic store"),
        history(102, "12:00:30", -10_000, "12", "synthetic store"),
    ];
    for _ in 0..2 {
        for _ in 0..2 {
            let plans = build_history_reconciliation_preview_plans(&imports, &histories);
            assert_eq!(
                plans
                    .duplicates
                    .iter()
                    .map(|p| (p.import_template_id, p.history_bill_id))
                    .collect::<Vec<_>>(),
                [(Some(11), 101), (Some(12), 102)]
            );
            assert!(plans.transfers.is_empty());
            histories.reverse();
        }
        let fallback = [
            histories[0].clone(),
            history(103, "12:02:00", 10_000, "13", "synthetic store"),
        ];
        let plans = build_history_reconciliation_preview_plans(&imports, &fallback);
        assert_eq!(plans.duplicates.len(), 1);
        assert_eq!(plans.duplicates[0].import_template_id, Some(11));
        assert_eq!(plans.transfers.len(), 1);
        assert_eq!(plans.transfers[0].import_template_id, Some(12));
        assert_eq!(plans.transfers[0].history_bill_id, 103);
        imports.reverse();
    }
}

#[test]
fn duplicate_score_ties_use_history_id_then_import_key() {
    let imports = [
        imported(12, "12:00:00", -500, "11", "store"),
        imported(11, "12:00:00", -500, "11", "store"),
    ];
    let histories = [
        history(102, "12:00:01", -500, "12", "store"),
        history(101, "12:00:01", -500, "12", "store"),
    ];
    let plans = build_history_reconciliation_preview_plans(&imports, &histories);
    assert_eq!(
        plans
            .duplicates
            .iter()
            .map(|p| (p.import_template_id, p.history_bill_id))
            .collect::<Vec<_>>(),
        [(Some(11), 101), (Some(12), 102)]
    );
}
