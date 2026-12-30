// 中文导读：导入 stage2 的重复账单 materialization 辅助逻辑。
// 维护重点：handler 只调用本文件构建 preview、history materialization 和 decision group draft。
// 不变式：这里只生成预览证据和待确认计划，不直接改写正式账单。

#[derive(Debug, Clone)]
struct HistoryDuplicatePreviewPlan {
    import_bill_key: String,
    import_template_id: Option<i64>,
    history_bill_id: i64,
    group_key: String,
    preview_draft: ImportPreviewDraft,
    materialization: ImportHistoryMaterializationDraft,
}

struct ImportMatchDecisionGroupInput<'a> {
    session_id: &'a str,
    duplicate_groups: &'a [DuplicateGroup],
    transfer_pairs: &'a [TransferPair],
    templates: &'a [bill_analyser_db::ImportParserTemplateRow],
    standard_rows: &'a [bill_analyser_db::ImportStandardRow],
    preview_rows: &'a [ImportPreviewRow],
    history_duplicate_plan: &'a [HistoryDuplicatePreviewPlan],
    history_transfer_plan: &'a [HistoryTransferPreviewPlan],
}

fn build_history_duplicate_preview_plan(
    candidates: &[ImportReconciliationCandidate],
    index: &HistoryReconciliationIndex<'_>,
) -> Vec<HistoryDuplicatePreviewPlan> {
    let mut ranked = candidates
        .iter()
        .filter_map(|candidate| {
            if candidate.candidate_type != ReconciliationCandidateType::Duplicate {
                return None;
            }
            let imported_bill = index
                .imported_by_key
                .get(&candidate.import_bill_key)
                .copied()?;
            let history_bill_id = candidate.existing_bill_id.as_deref()?;
            let history_bill = index.history_by_id.get(history_bill_id).copied()?;
            same_amount_direction(imported_bill, &history_bill.bill).then_some((
                candidate,
                imported_bill,
                history_bill,
            ))
        })
        .collect::<Vec<_>>();
    // 中文说明：按匹配质量优先（高分、小时间差）排序，并用稳定主键打破平局，消除输入顺序偏差。
    ranked.sort_by(|(left_cand, _, left_hist), (right_cand, _, right_hist)| {
        right_cand
            .score_percent
            .cmp(&left_cand.score_percent)
            .then_with(|| left_cand.time_diff_seconds.cmp(&right_cand.time_diff_seconds))
            .then_with(|| left_hist.history_bill_id.cmp(&right_hist.history_bill_id))
            .then_with(|| left_cand.import_bill_key.cmp(&right_cand.import_bill_key))
    });

    let mut used_import_keys = HashSet::new();
    let mut used_history_ids = HashSet::new();
    let mut plans = Vec::new();

    for (candidate, imported_bill, history_bill) in ranked {
        // 双端同时校验后再原子占位，避免 history 冲突提前污染 import 槽位。
        if used_import_keys.contains(&candidate.import_bill_key)
            || used_history_ids.contains(&history_bill.history_bill_id)
        {
            continue;
        }
        used_import_keys.insert(candidate.import_bill_key.clone());
        used_history_ids.insert(history_bill.history_bill_id);

        let preview_draft =
            preview_draft_from_history_duplicate(ImportHistoryDuplicatePreviewInput {
                imported_bill,
                history_bill,
                candidate_id: &candidate.candidate_id,
                group_key: &candidate.group_key,
                time_diff_seconds: candidate.time_diff_seconds,
                score_percent: candidate.score_percent,
                level: &candidate.level,
                reason: &candidate.reason,
            });
        plans.push(HistoryDuplicatePreviewPlan {
            import_bill_key: candidate.import_bill_key.clone(),
            import_template_id: imported_bill
                .template_id
                .as_deref()
                .and_then(|value| value.parse::<i64>().ok()),
            history_bill_id: history_bill.history_bill_id,
            group_key: candidate.group_key.clone(),
            materialization: ImportHistoryMaterializationDraft {
                history_bill_id: history_bill.history_bill_id,
                history_bill_version: history_bill.history_bill_version,
                materialized_payload: json!({
                    "candidate_id": &candidate.candidate_id,
                    "group_key": &candidate.group_key,
                    "operation": "update_history",
                    "history_snapshot": &history_bill.snapshot,
                    "import_source_ids": imported_bill.dedup_source_ids(),
                    "merged_preview": &preview_draft,
                }),
                rewrite_reason: candidate.reason.clone(),
            },
            preview_draft,
        });
    }

    plans
}

fn same_amount_direction(left: &DedupBill, right: &DedupBill) -> bool {
    let left_cents = i128::from(left.amount.to_cents());
    let right_cents = i128::from(right.amount.to_cents());
    (left_cents - right_cents).abs() <= 1
        && ((left_cents >= 0 && right_cents >= 0) || (left_cents < 0 && right_cents < 0))
}

fn build_import_match_decision_groups(
    input: ImportMatchDecisionGroupInput<'_>,
) -> Vec<ImportDecisionGroupDraft> {
    let template_standard_rows =
        build_template_standard_row_map(input.templates, input.standard_rows);
    let preview_by_source_id = build_preview_by_source_id(input.preview_rows);
    let preview_by_reconciliation_group_key =
        build_preview_by_reconciliation_group_key(input.preview_rows);
    let templates_by_index = input.templates.iter().collect::<Vec<_>>();
    let mut groups = input
        .duplicate_groups
        .iter()
        .filter_map(|group| {
            build_same_batch_decision_group(
                input.session_id,
                group,
                &templates_by_index,
                &template_standard_rows,
                &preview_by_source_id,
            )
        })
        .collect::<Vec<_>>();
    groups.extend(input.transfer_pairs.iter().filter_map(|pair| {
        build_same_batch_transfer_decision_group(
            input.session_id,
            pair,
            &templates_by_index,
            &template_standard_rows,
            &preview_by_source_id,
        )
    }));
    groups.extend(build_history_duplicate_decision_groups(
        input.history_duplicate_plan,
        &template_standard_rows,
        &preview_by_reconciliation_group_key,
    ));
    groups.extend(build_history_transfer_decision_groups(
        input.history_transfer_plan,
        &template_standard_rows,
        &preview_by_reconciliation_group_key,
    ));
    groups
}

fn refresh_history_duplicate_materialization_payloads(
    history_plan: &mut [HistoryDuplicatePreviewPlan],
    preview_drafts: &[ImportPreviewDraft],
) {
    let preview_by_group_key = build_preview_draft_by_reconciliation_group_key(preview_drafts);
    for plan in history_plan {
        let Some(final_preview) = preview_by_group_key.get(&plan.group_key).copied() else {
            continue;
        };
        let Some(payload) = plan.materialization.materialized_payload.as_object_mut() else {
            continue;
        };
        payload.insert("merged_preview".to_string(), json!(final_preview));
    }
}

fn build_same_batch_decision_group(
    session_id: &str,
    group: &DuplicateGroup,
    templates_by_index: &[&bill_analyser_db::ImportParserTemplateRow],
    template_standard_rows: &HashMap<i64, i64>,
    preview_by_source_id: &HashMap<i64, i64>,
) -> Option<ImportDecisionGroupDraft> {
    if group.dedup_type.as_str() != "same_batch" || group.remove_indices.is_empty() {
        return None;
    }
    let source_ids = group
        .bill_indices
        .iter()
        .filter_map(|index| templates_by_index.get(*index).map(|template| template.id))
        .collect::<Vec<_>>();
    if source_ids.len() <= 1 {
        return None;
    }
    let base_template_id = templates_by_index.get(group.keep_index)?.id;
    let base_preview_row_id = preview_by_source_id.get(&base_template_id).copied();
    let source_chain = group
        .bill_indices
        .iter()
        .filter_map(|index| {
            let template = templates_by_index.get(*index)?;
            let role = if *index == group.keep_index {
                "base"
            } else {
                "duplicate"
            };
            Some(json!({
                "role": role,
                "template_id": template.id,
                "standard_row_id": template_standard_rows.get(&template.id).copied(),
                "parser_id": template.parser_id,
                "parser_name": parser_source_label(&template.parser_id),
                "date": template.parser_date,
                "amount": template.parser_amount_yuan(),
            }))
        })
        .collect::<Vec<_>>();
    let source_label = source_chain
        .iter()
        .enumerate()
        .filter_map(|(index, value)| {
            let parser_name = value.get("parser_name").and_then(Value::as_str)?;
            Some(format!("来源{}: {}", index + 1, parser_name))
        })
        .collect::<Vec<_>>()
        .join(" | ");
    let members = group
        .bill_indices
        .iter()
        .filter_map(|index| {
            let template = templates_by_index.get(*index)?;
            Some(ImportDecisionGroupMemberDraft {
                preview_row_id: if *index == group.keep_index {
                    base_preview_row_id
                } else {
                    None
                },
                standard_row_id: template_standard_rows.get(&template.id).copied(),
                history_bill_id: None,
                member_role: if *index == group.keep_index {
                    "base".to_string()
                } else {
                    "duplicate".to_string()
                },
                parser_name: parser_source_label(&template.parser_id).into_owned(),
                metadata: json!({
                    "template_id": template.id,
                    "parser_id": template.parser_id,
                    "dedup_type": group.dedup_type.as_str(),
                }),
            })
        })
        .collect::<Vec<_>>();
    Some(ImportDecisionGroupDraft {
        group_type: "duplicate".to_string(),
        group_key: format!(
            "same_batch:{}:{}",
            session_id,
            source_ids
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join("-")
        ),
        decision_status: if base_preview_row_id.is_some() {
            "merged".to_string()
        } else {
            "pending".to_string()
        },
        base_preview_row_id,
        signal_payload: json!({
            "signal": "duplicate",
            "dedup_type": group.dedup_type.as_str(),
            "reason": group.reason,
            "source_ids": source_ids,
            "source_chain": source_chain,
            "source_label": source_label,
        }),
        members,
    })
}

fn build_history_duplicate_decision_groups(
    history_plan: &[HistoryDuplicatePreviewPlan],
    template_standard_rows: &HashMap<i64, i64>,
    preview_by_reconciliation_group_key: &HashMap<String, &ImportPreviewRow>,
) -> Vec<ImportDecisionGroupDraft> {
    history_plan
        .iter()
        .filter_map(|plan| {
            let preview = preview_by_reconciliation_group_key
                .get(&plan.group_key)
                .copied()?;
            let standard_row_id = plan
                .import_template_id
                .and_then(|template_id| template_standard_rows.get(&template_id).copied());
            Some(ImportDecisionGroupDraft {
                group_type: "historical_duplicate".to_string(),
                group_key: plan.group_key.clone(),
                decision_status: "pending".to_string(),
                base_preview_row_id: Some(preview.id),
                signal_payload: json!({
                    "signal": "historical_duplicate",
                    "history_bill_id": plan.history_bill_id,
                    "planned_operation": "update_history",
                    "preview_row_id": preview.id,
                    "notice": "将改写/合并历史账单",
                }),
                members: vec![
                    ImportDecisionGroupMemberDraft {
                        preview_row_id: Some(preview.id),
                        standard_row_id: None,
                        history_bill_id: Some(plan.history_bill_id),
                        member_role: "history_base".to_string(),
                        parser_name: "history_db".to_string(),
                        metadata: json!({
                            "planned_operation": "update_history",
                        }),
                    },
                    ImportDecisionGroupMemberDraft {
                        preview_row_id: Some(preview.id),
                        standard_row_id,
                        history_bill_id: None,
                        member_role: "import_duplicate".to_string(),
                        parser_name: "import".to_string(),
                        metadata: json!({
                            "template_id": plan.import_template_id,
                        }),
                    },
                ],
            })
        })
        .collect()
}

fn build_preview_by_source_id(preview_rows: &[ImportPreviewRow]) -> HashMap<i64, i64> {
    let mut map = HashMap::new();
    for row in preview_rows {
        for source_id in &row.dedup_source_ids {
            map.entry(*source_id).or_insert(row.id);
        }
    }
    map
}

fn build_preview_by_reconciliation_group_key(
    preview_rows: &[ImportPreviewRow],
) -> HashMap<String, &ImportPreviewRow> {
    let mut map = HashMap::new();
    for row in preview_rows {
        if let Some(group_key) = preview_reconciliation_group_key(&row.preview_matching_feedback) {
            map.entry(group_key).or_insert(row);
        }
    }
    map
}

fn build_preview_draft_by_reconciliation_group_key(
    preview_drafts: &[ImportPreviewDraft],
) -> HashMap<String, &ImportPreviewDraft> {
    let mut map = HashMap::new();
    for draft in preview_drafts {
        if let Some(group_key) = preview_reconciliation_group_key(&draft.preview_matching_feedback)
        {
            map.entry(group_key).or_insert(draft);
        }
    }
    map
}

fn preview_reconciliation_group_key(feedback: &Value) -> Option<String> {
    feedback
        .pointer("/reconciliation/group_key")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn build_template_standard_row_map(
    templates: &[bill_analyser_db::ImportParserTemplateRow],
    standard_rows: &[bill_analyser_db::ImportStandardRow],
) -> HashMap<i64, i64> {
    let mut standard_by_key: HashMap<String, Vec<i64>> = HashMap::new();
    for row in standard_rows {
        standard_by_key
            .entry(standard_row_match_key(
                &row.occurred_at,
                row.amount_cents,
                &row.parser_id,
                &row.merchant,
                &row.payment_method,
                &row.description,
            ))
            .or_default()
            .push(row.id);
    }
    let mut result = HashMap::new();
    for template in templates {
        let key = standard_row_match_key(
            &template.parser_date,
            template.parser_amount_cents,
            &template.parser_id,
            &template.parser_counterparty,
            &template.parser_payment_method,
            &template.parser_description,
        );
        if let Some(ids) = standard_by_key.get_mut(&key) {
            if let Some(id) = ids.first().copied() {
                result.insert(template.id, id);
                ids.remove(0);
            }
        }
    }
    result
}

fn standard_row_match_key(
    date: &str,
    amount_cents: i64,
    parser_id: &str,
    counterparty: &str,
    payment_method: &str,
    description: &str,
) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        date.trim(),
        amount_cents,
        parser_id.trim(),
        counterparty.trim(),
        payment_method.trim(),
        description.trim()
    )
}

#[cfg(test)]
mod template_standard_row_link_tests {
    use super::*;

    fn parser_template(id: i64, amount_cents: i64) -> bill_analyser_db::ImportParserTemplateRow {
        let parser_type = if amount_cents < 0 { "支出" } else { "收入" };
        bill_analyser_db::ImportParserTemplateRow {
            preview_base_row: None,
            observed_dedicated_parser_id: None,
            observed_native_status: None,
            observed_native_product_remark: None,
            observed_alipay_ref: None,
            observed_transaction_ref: None,
            observed_date_only: false,
            id,
            session_id: "session".into(),
            user_id: 1,
            parser_date: "2026-07-10 10:00:00".into(),
            parser_amount_cents: amount_cents,
            parser_type: parser_type.into(),
            parser_description: "synthetic description".into(),
            parser_id: "fixture".into(),
            parser_tags: vec![],
            parser_counterparty: "synthetic counterparty".into(),
            parser_payment_method: "synthetic payment method".into(),
            parser_original_type: String::new(),
            parser_original_category: String::new(),
            parser_account_id: String::new(),
            parser_is_processed: false,
            created_at: String::new(),
        }
    }

    #[test]
    fn template_links_distinguish_adjacent_large_cent_amounts() {
        const AMOUNT_CENTS: i64 = 1 << 53;
        let first_template = parser_template(11, AMOUNT_CENTS);
        let second_template = parser_template(12, AMOUNT_CENTS + 1);
        let first_row = bill_analyser_db::ImportStandardRow {
            id: 21,
            session_id: first_template.session_id.clone(),
            source_id: 1,
            user_id: first_template.user_id,
            source_index: 0,
            source_row_index: 0,
            parser_id: first_template.parser_id.clone(),
            occurred_at: first_template.parser_date.clone(),
            amount_cents: AMOUNT_CENTS,
            direction: "income".into(),
            transaction_type: "income".into(),
            merchant: first_template.parser_counterparty.clone(),
            payment_method: first_template.parser_payment_method.clone(),
            description: first_template.parser_description.clone(),
            parser_payload: Value::Null,
            standard_payload: Value::Null,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let second_row = bill_analyser_db::ImportStandardRow {
            id: 22,
            source_row_index: 1,
            amount_cents: AMOUNT_CENTS + 1,
            ..first_row.clone()
        };

        // Reverse the rows so iteration order cannot substitute for matching by cents.
        let links = build_template_standard_row_map(
            &[first_template, second_template],
            &[second_row, first_row],
        );
        assert_eq!(links, HashMap::from([(11, 21), (12, 22)]));
    }

    #[test]
    fn same_batch_duplicate_source_chain_keeps_legacy_numeric_yuan() {
        let group = DuplicateGroup {
            dedup_type: bill_analyser_core::DeduplicationType::SameBatch,
            bill_indices: vec![0, 1],
            keep_index: 0,
            remove_indices: vec![1],
            reason: "synthetic same-batch duplicate".into(),
        };
        let standard_rows = HashMap::from([(11, 21), (12, 22)]);
        let preview_rows = HashMap::from([(11, 31)]);

        for (amount_cents, expected_yuan) in [(-4_250, "-42.5"), (4_250, "42.5")] {
            let base = parser_template(11, amount_cents);
            let duplicate = parser_template(12, amount_cents);
            let draft = build_same_batch_decision_group(
                "session",
                &group,
                &[&base, &duplicate],
                &standard_rows,
                &preview_rows,
            )
            .expect("same-batch duplicate decision group");

            assert_eq!(draft.base_preview_row_id, Some(31));
            let source_chain = draft.signal_payload["source_chain"]
                .as_array()
                .expect("legacy source chain array");
            let expected_amount: Value =
                serde_json::from_str(expected_yuan).expect("numeric yuan fixture");
            assert_eq!(source_chain.len(), 2);
            assert_eq!(draft.members.len(), 2);
            for (index, (role, template_id, standard_row_id, preview_row_id)) in
                [("base", 11, 21, Some(31)), ("duplicate", 12, 22, None)]
                    .into_iter()
                    .enumerate()
            {
                assert_eq!(
                    source_chain[index],
                    json!({
                        "role": role,
                        "template_id": template_id,
                        "standard_row_id": standard_row_id,
                        "parser_id": "fixture",
                        "parser_name": "fixture",
                        "date": "2026-07-10 10:00:00",
                        "amount": expected_amount,
                    })
                );
                assert_eq!(draft.members[index].standard_row_id, Some(standard_row_id));
                assert_eq!(draft.members[index].preview_row_id, preview_row_id);
            }
        }
    }
}
