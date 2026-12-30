// 中文导读：导入 stage2 的账户规则匹配 pass，负责把 account_rules 应用到转账、投资、收入和支出预览行。
// 维护重点：本文件只组合导入预览上下文与 core account_rules，不重新实现规则表达式语义。
// 不变式：导入账户识别不得回退到账户别名直接匹配；别名只作为账户规则迁移输入。

fn apply_transfer_account_rule_match(
    draft: &mut ImportPreviewDraft,
    rules: &[CompiledAccountRuleCandidate],
    accounts: &[ImportIntelligenceAccount],
) -> bool {
    if rules.is_empty() {
        return false;
    }

    let source_chain = transfer_source_chain(draft).unwrap_or_default();
    let outgoing = transfer_chain_entry_for_roles(
        &source_chain,
        &["outgoing", "source", "from", "debit", "out"],
        Some(0),
    )
    .cloned();
    let incoming = transfer_chain_entry_for_roles(
        &source_chain,
        &["incoming", "destination", "to", "credit", "in"],
        Some(1),
    )
    .cloned();

    let mut changed = false;
    if draft.preview_source_account_id.is_none()
        && !preview_manual_identity_field_owned(draft, PreviewManualIdentityField::SourceAccount)
    {
        let context = transfer_account_rule_context(draft, outgoing.as_ref(), true);
        if let Some(rule_match) = valid_account_rule_match(
            draft,
            rules,
            accounts,
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_TRANSFER,
        ) {
            draft.preview_source_account_id = Some(rule_match.account_id);
            annotate_account_rule_match(draft, accounts, "source", &rule_match, None);
            changed = true;
        }
    }

    if draft.preview_destination_account_id.is_none()
        && !preview_manual_identity_field_owned(
            draft,
            PreviewManualIdentityField::DestinationAccount,
        )
    {
        let context = transfer_account_rule_context(draft, incoming.as_ref(), false);
        if let Some(rule_match) = valid_account_rule_match(
            draft,
            rules,
            accounts,
            &context,
            ACCOUNT_ROLE_DESTINATION,
            TRANSACTION_SCOPE_TRANSFER,
        )
        .filter(|rule_match| draft.preview_source_account_id != Some(rule_match.account_id))
        {
            draft.preview_destination_account_id = Some(rule_match.account_id);
            annotate_account_rule_match(draft, accounts, "destination", &rule_match, None);
            changed = true;
        }
    }

    if changed {
        annotate_transfer_account_rule_resolution(draft);
    }
    changed
}

fn apply_investment_account_rule_match(
    draft: &mut ImportPreviewDraft,
    rules: &[CompiledAccountRuleCandidate],
    accounts: &[ImportIntelligenceAccount],
) -> bool {
    if rules.is_empty() {
        return false;
    }

    let mut changed = false;
    if draft.preview_source_account_id.is_none()
        && !preview_manual_identity_field_owned(draft, PreviewManualIdentityField::SourceAccount)
    {
        let context = investment_source_account_rule_context(draft);
        if let Some(rule_match) = valid_account_rule_match(
            draft,
            rules,
            accounts,
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_INVESTMENT,
        ) {
            draft.preview_source_account_id = Some(rule_match.account_id);
            annotate_account_rule_match(draft, accounts, "source", &rule_match, None);
            changed = true;
        }
    }

    if draft.preview_destination_account_id.is_none()
        && !preview_manual_identity_field_owned(
            draft,
            PreviewManualIdentityField::DestinationAccount,
        )
    {
        let counterparty_context = investment_counterparty_account_rule_context(draft);
        let matched = valid_account_rule_match(
            draft,
            rules,
            accounts,
            &counterparty_context,
            ACCOUNT_ROLE_INVESTMENT,
            TRANSACTION_SCOPE_INVESTMENT,
        )
        .map(|rule_match| (rule_match, None))
        .or_else(|| {
            if import_classification_field_abstains(
                &draft.preview_matching_feedback,
                ImportClassificationField::DestinationAccount,
            ) {
                return None;
            }
            let description_context = investment_description_account_rule_context(draft);
            valid_account_rule_match(
                draft,
                rules,
                accounts,
                &description_context,
                ACCOUNT_ROLE_INVESTMENT,
                TRANSACTION_SCOPE_INVESTMENT,
            )
            .map(|rule_match| (rule_match, Some("description")))
        });

        if let Some((rule_match, fallback)) = matched {
            draft.preview_destination_account_id = Some(rule_match.account_id);
            annotate_account_rule_match(draft, accounts, "investment", &rule_match, fallback);
            changed = true;
        }
    }

    changed
}

fn apply_standard_account_rule_match(
    draft: &mut ImportPreviewDraft,
    rules: &[CompiledAccountRuleCandidate],
    accounts: &[ImportIntelligenceAccount],
) -> bool {
    if rules.is_empty()
        || draft.preview_source_account_id.is_some()
        || preview_manual_identity_field_owned(draft, PreviewManualIdentityField::SourceAccount)
    {
        return false;
    }

    let Some(transaction_scope) = (match preview_type_code(&draft.preview_type) {
        Some(2) => Some(TRANSACTION_SCOPE_INCOME),
        Some(3) => Some(TRANSACTION_SCOPE_EXPENSE),
        _ => None,
    }) else {
        return false;
    };
    let context = visible_account_rule_context(draft);
    let Some(rule_match) = valid_account_rule_match(
        draft,
        rules,
        accounts,
        &context,
        ACCOUNT_ROLE_SOURCE,
        transaction_scope,
    ) else {
        return false;
    };

    draft.preview_source_account_id = Some(rule_match.account_id);
    annotate_account_rule_match(draft, accounts, "source", &rule_match, None);
    true
}

fn valid_account_rule_match(
    draft: &mut ImportPreviewDraft,
    rules: &[CompiledAccountRuleCandidate],
    accounts: &[ImportIntelligenceAccount],
    context: &AccountRuleMatchContext,
    requested_role_scope: &str,
    transaction_type: &str,
) -> Option<AccountRuleMatch> {
    let field = if requested_role_scope == ACCOUNT_ROLE_SOURCE {
        ImportClassificationField::SourceAccount
    } else {
        ImportClassificationField::DestinationAccount
    };
    let rule = match resolve_compiled_account_rules(
        rules,
        context,
        requested_role_scope,
        transaction_type,
    ) {
        AccountRuleSelection::NoMatch => return None,
        AccountRuleSelection::Unique(rule) => rule,
        AccountRuleSelection::Conflict(leading) => {
            record_import_classification_abstention(
                matching_feedback_object_mut(draft),
                field,
                "account_rule_conflict",
                "同优先级规则指向不同账户，请人工选择",
                leading.iter().map(|candidate| candidate.rule_id).collect(),
            );
            return None;
        }
    };
    if !account_rule_account_exists(accounts, rule.account_id) {
        record_import_classification_abstention(
            matching_feedback_object_mut(draft),
            field,
            "account_rule_invalid_target",
            "规则目标账户已停用或不属于当前用户",
            vec![rule.rule_id],
        );
        return None;
    }
    Some(rule)
}

fn account_rule_account_exists(accounts: &[ImportIntelligenceAccount], account_id: i64) -> bool {
    accounts.iter().any(|account| account.id == account_id)
}

fn visible_account_rule_context(draft: &ImportPreviewDraft) -> AccountRuleMatchContext {
    AccountRuleMatchContext {
        parser_id: draft.preview_parser_id.clone(),
        parser_label: parser_source_label(&draft.preview_parser_id).to_string(),
        parser_tags: parser_tags_from_value(draft.preview_parser_tags.as_ref()),
        counterparty: draft.preview_counterparty.clone(),
        payment_method: draft.preview_payment_method.clone(),
        description: draft.preview_description.clone(),
        ..AccountRuleMatchContext::default()
    }
}

fn transfer_account_rule_context(
    draft: &ImportPreviewDraft,
    entry: Option<&Value>,
    source_side: bool,
) -> AccountRuleMatchContext {
    let mut context = visible_account_rule_context(draft);
    let counterparty;
    let payment_method;
    let description;
    if let Some(entry) = entry {
        let parser_id = transfer_entry_text(entry.get("parser_id"))
            .unwrap_or_else(|| draft.preview_parser_id.clone());
        context.parser_id = parser_id.clone();
        context.parser_label = parser_source_label(&parser_id).to_string();
        let parser_tags = transfer_entry_tags(entry);
        if !parser_tags.is_empty() {
            context.parser_tags = parser_tags;
        }
        counterparty = transfer_entry_text(entry.get("counterparty")).unwrap_or_default();
        payment_method = transfer_entry_text(entry.get("payment_method")).unwrap_or_default();
        description = transfer_entry_text(entry.get("description")).unwrap_or_default();
        context.counterparty = counterparty.clone();
        context.payment_method = payment_method.clone();
        context.description = description.clone();
    } else {
        counterparty = draft.preview_counterparty.clone();
        payment_method = draft.preview_payment_method.clone();
        description = draft.preview_description.clone();
    }

    if source_side {
        context.expense_counterparty = counterparty;
        context.expense_payment_method = payment_method;
        context.expense_description = description;
    } else {
        context.income_counterparty = counterparty;
        context.income_payment_method = payment_method;
        context.income_description = description;
    }
    context
}

fn investment_source_account_rule_context(draft: &ImportPreviewDraft) -> AccountRuleMatchContext {
    let mut context = visible_account_rule_context(draft);
    context.counterparty.clear();
    context.description.clear();
    context
}

fn investment_counterparty_account_rule_context(
    draft: &ImportPreviewDraft,
) -> AccountRuleMatchContext {
    let mut context = visible_account_rule_context(draft);
    context.payment_method.clear();
    context.description.clear();
    context.investment_counterparty = draft.preview_counterparty.clone();
    context
}

fn investment_description_account_rule_context(
    draft: &ImportPreviewDraft,
) -> AccountRuleMatchContext {
    let mut context = visible_account_rule_context(draft);
    context.counterparty.clear();
    context.payment_method.clear();
    context.investment_description = draft.preview_description.clone();
    context
}

fn transfer_source_chain(draft: &ImportPreviewDraft) -> Option<Vec<Value>> {
    draft
        .preview_matching_feedback
        .get("transfer")
        .and_then(|transfer| transfer.get("source_chain"))
        .and_then(Value::as_array)
        .cloned()
        .filter(|chain| !chain.is_empty())
}

fn transfer_entry_tags(entry: &Value) -> Vec<String> {
    ["tags", "parser_tags"]
        .into_iter()
        .filter_map(|field| entry.get(field).and_then(Value::as_array))
        .flat_map(|tags| tags.iter().filter_map(value_to_text))
        .map(|tag| tag.trim().to_string())
        .filter(|tag| !tag.is_empty())
        .collect()
}

fn parser_tags_from_value(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(value_to_text)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn import_preview_transfer_rule_text(
    preview_rule_text: &str,
    draft: &ImportPreviewDraft,
) -> String {
    let mut parts = vec![preview_rule_text.to_string()];
    if let Some(source_chain) = transfer_source_chain(draft) {
        for entry in source_chain {
            for field in [
                "counterparty",
                "payment_method",
                "description",
                "parser_id",
                "parser_label",
            ] {
                if let Some(text) = transfer_entry_text(entry.get(field)) {
                    parts.push(text);
                }
            }
            parts.extend(transfer_entry_tags(&entry));
        }
    }
    parts
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn annotate_account_rule_match(
    draft: &mut ImportPreviewDraft,
    accounts: &[ImportIntelligenceAccount],
    key: &str,
    rule_match: &AccountRuleMatch,
    fallback: Option<&str>,
) {
    let mut payload = json!({
        "account_id": rule_match.account_id,
        "rule_id": rule_match.rule_id,
        "matched_fields": rule_match.matched_fields.clone(),
        "priority": rule_match.priority,
        "fallback_used": rule_match.fallback_used,
        "match_role": rule_match.account_role_scope.clone(),
        "transaction_type": rule_match.transaction_type_scope.clone(),
        "reason": "account rule expression matched",
        "review_status": "auto_applied",
    });
    if let Some(account_name) = account_name_for_id(accounts, rule_match.account_id) {
        if let Some(object) = payload.as_object_mut() {
            object.insert("account_name".to_string(), json!(account_name));
        }
    }
    if let Some(fallback) = fallback {
        if let Some(object) = payload.as_object_mut() {
            object.insert("fallback".to_string(), json!(fallback));
        }
    }

    let feedback = matching_feedback_object_mut(draft);
    let account_rule = feedback
        .entry("account_rule".to_string())
        .or_insert_with(|| json!({}));
    if !account_rule.is_object() {
        *account_rule = json!({});
    }
    if let Some(object) = account_rule.as_object_mut() {
        object.insert(key.to_string(), payload);
    }
    annotate_account_rule_summary(draft, accounts);
}

fn annotate_account_rule_summary(
    draft: &mut ImportPreviewDraft,
    accounts: &[ImportIntelligenceAccount],
) {
    let source_account_id = draft.preview_source_account_id;
    let destination_account_id = draft.preview_destination_account_id;
    let source_account_name = draft
        .preview_source_account_id
        .and_then(|account_id| account_name_for_id(accounts, account_id));
    let destination_account_name = draft
        .preview_destination_account_id
        .and_then(|account_id| account_name_for_id(accounts, account_id));
    matching_feedback_object_mut(draft).insert(
        "account".to_string(),
        json!({
            "source": "account_rules",
            "source_account_id": source_account_id,
            "source_account_name": source_account_name,
            "destination_account_id": destination_account_id,
            "destination_account_name": destination_account_name,
            "reason": "account rule expression matched",
            "review_status": "auto_applied",
        }),
    );
}

fn annotate_transfer_account_rule_resolution(draft: &mut ImportPreviewDraft) {
    let source_account_id = draft.preview_source_account_id;
    let destination_account_id = draft.preview_destination_account_id;
    let feedback = matching_feedback_object_mut(draft);
    let transfer = feedback
        .entry("transfer".to_string())
        .or_insert_with(|| json!({}));
    if !transfer.is_object() {
        *transfer = json!({});
    }
    if let Some(transfer_object) = transfer.as_object_mut() {
        transfer_object.insert("account_resolution".to_string(), json!("account_rules"));
        transfer_object.insert(
            "resolved_source_account_id".to_string(),
            json!(source_account_id),
        );
        transfer_object.insert(
            "resolved_destination_account_id".to_string(),
            json!(destination_account_id),
        );
    }
}

fn account_name_for_id(accounts: &[ImportIntelligenceAccount], account_id: i64) -> Option<String> {
    accounts
        .iter()
        .find(|account| account.id == account_id)
        .map(|account| account.name.clone())
}

#[cfg(test)]
mod account_rule_matcher_tests {
    use super::*;

    fn candidate(account_id: i64, expression: &str) -> AccountRuleCandidate {
        AccountRuleCandidate {
            rule_id: account_id + 100,
            account_id,
            rule_expression: expression.to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 1,
        }
    }

    fn account(id: i64, name: &str) -> ImportIntelligenceAccount {
        ImportIntelligenceAccount {
            id,
            name: name.to_string(),
        }
    }

    fn compiled_rules(rules: &[AccountRuleCandidate]) -> Vec<CompiledAccountRuleCandidate> {
        compile_account_rule_candidates(rules)
    }

    #[test]
    fn account_rules_consume_final_preview_type_after_semantic_projection() {
        let mut draft = ImportPreviewDraft {
            preview_type: "支出".to_string(),
            preview_counterparty: "星巴克".to_string(),
            preview_payment_method: "招商工资卡".to_string(),
            preview_description: "学习已把原收入行投影为支出".to_string(),
            ..ImportPreviewDraft::default()
        };
        let rules = compiled_rules(&[candidate(42, "OR={招商工资卡}")]);
        let accounts = vec![account(42, "招商银行")];

        assert!(apply_account_rule_match_after_semantic_projection(
            &mut draft, &rules, &accounts
        ));

        assert_eq!(draft.preview_source_account_id, Some(42));
        let account_rule = draft
            .preview_matching_feedback
            .pointer("/account_rule/source")
            .expect("account rule feedback");
        assert_eq!(account_rule["match_role"], "source");
        assert_eq!(account_rule["transaction_type"], "expense");
        assert!(account_rule.get("account_role_scope").is_none());
        assert!(account_rule.get("transaction_type_scope").is_none());
    }

    #[test]
    fn explicit_projected_account_wins_over_account_rule() {
        let mut draft = ImportPreviewDraft {
            preview_type: "支出".to_string(),
            preview_source_account_id: Some(7),
            preview_payment_method: "招商工资卡".to_string(),
            ..ImportPreviewDraft::default()
        };
        let rules = compiled_rules(&[candidate(42, "OR={招商工资卡}")]);
        let accounts = vec![account(42, "招商银行")];

        assert!(!apply_account_rule_match_after_semantic_projection(
            &mut draft, &rules, &accounts
        ));

        assert_eq!(draft.preview_source_account_id, Some(7));
        assert!(draft
            .preview_matching_feedback
            .pointer("/account_rule/source")
            .is_none());
    }

    #[test]
    fn semantic_projection_dispatch_handles_transfer_investment_and_unknown_types() {
        let mut transfer = ImportPreviewDraft {
            preview_type: "转账".to_string(),
            ..ImportPreviewDraft::default()
        };
        let mut investment = ImportPreviewDraft {
            preview_type: "投资".to_string(),
            ..ImportPreviewDraft::default()
        };
        let mut unknown = ImportPreviewDraft {
            preview_type: "待确认".to_string(),
            ..ImportPreviewDraft::default()
        };

        assert!(!apply_account_rule_match_after_semantic_projection(
            &mut transfer,
            &[],
            &[]
        ));
        assert!(!apply_account_rule_match_after_semantic_projection(
            &mut investment,
            &[],
            &[]
        ));
        assert!(!apply_account_rule_match_after_semantic_projection(
            &mut unknown,
            &[],
            &[]
        ));
    }

    #[test]
    fn transfer_rules_resolve_distinct_source_and_destination_accounts() {
        let mut draft = ImportPreviewDraft {
            preview_type: "转账".to_string(),
            preview_matching_feedback: json!({
                "transfer": {
                    "source_chain": [
                        {
                            "role": "outgoing",
                            "counterparty": "转出账户标记",
                            "description": "转出账户标记"
                        },
                        {
                            "role": "incoming",
                            "counterparty": "转入账户标记",
                            "description": "转入账户标记"
                        }
                    ]
                }
            }),
            ..ImportPreviewDraft::default()
        };
        let rules = compiled_rules(&[
            candidate(11, "OR={转出账户标记}"),
            candidate(22, "OR={转入账户标记}"),
        ]);
        let accounts = vec![account(11, "转出账户"), account(22, "转入账户")];

        assert!(apply_transfer_account_rule_match(
            &mut draft, &rules, &accounts
        ));

        assert_eq!(draft.preview_source_account_id, Some(11));
        assert_eq!(draft.preview_destination_account_id, Some(22));
        assert_eq!(
            draft
                .preview_matching_feedback
                .pointer("/account_rule/source/account_id"),
            Some(&json!(11))
        );
        assert_eq!(
            draft
                .preview_matching_feedback
                .pointer("/account_rule/destination/account_id"),
            Some(&json!(22))
        );
        assert_eq!(
            draft
                .preview_matching_feedback
                .pointer("/transfer/account_resolution"),
            Some(&json!("account_rules"))
        );
    }

    #[test]
    fn investment_rules_resolve_payment_source_and_counterparty_investment_account() {
        let mut draft = ImportPreviewDraft {
            preview_type: "投资".to_string(),
            preview_counterparty: "基金平台标记".to_string(),
            preview_payment_method: "扣款账户标记".to_string(),
            preview_description: "定投计划".to_string(),
            ..ImportPreviewDraft::default()
        };
        let rules = compiled_rules(&[
            candidate(31, "OR={扣款账户标记}"),
            candidate(32, "OR={基金平台标记}"),
        ]);
        let accounts = vec![account(31, "扣款账户"), account(32, "基金账户")];

        assert!(apply_investment_account_rule_match(
            &mut draft, &rules, &accounts
        ));

        assert_eq!(draft.preview_source_account_id, Some(31));
        assert_eq!(draft.preview_destination_account_id, Some(32));
        assert_eq!(
            draft
                .preview_matching_feedback
                .pointer("/account_rule/source/account_id"),
            Some(&json!(31))
        );
        assert_eq!(
            draft
                .preview_matching_feedback
                .pointer("/account_rule/investment/account_id"),
            Some(&json!(32))
        );
    }

    #[test]
    fn manual_or_out_of_scope_accounts_are_never_overwritten() {
        let rules = compiled_rules(&[candidate(42, "OR={受保护渠道}")]);
        let accounts = vec![account(7, "当前用户账户")];
        let mut manual = ImportPreviewDraft {
            preview_type: "支出".to_string(),
            preview_payment_method: "受保护渠道".to_string(),
            preview_matching_feedback: json!({
                "annotation": {
                    "manual_fields": {"source_account_id": true}
                }
            }),
            ..ImportPreviewDraft::default()
        };

        assert!(!apply_standard_account_rule_match(
            &mut manual,
            &rules,
            &accounts
        ));
        assert_eq!(manual.preview_source_account_id, None);

        let mut out_of_scope = ImportPreviewDraft {
            preview_type: "支出".to_string(),
            preview_payment_method: "受保护渠道".to_string(),
            ..ImportPreviewDraft::default()
        };
        assert!(!apply_standard_account_rule_match(
            &mut out_of_scope,
            &rules,
            &accounts
        ));
        assert_eq!(out_of_scope.preview_source_account_id, None);
    }
}
