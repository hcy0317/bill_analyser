// 中文导读：账户识别规则匹配的模块内合同测试。
// 维护重点：这些测试锁定拆分前语义，后续字段准备或匹配函数移动必须保持断言不变。

use serde_json::json;

#[test]
fn equal_priority_account_conflicts_abstain_but_duplicate_targets_are_stable() {
    let context = AccountRuleMatchContext {
        payment_method: "bank".into(),
        ..Default::default()
    };
    let a = AccountRuleCandidate {
        rule_id: 2,
        account_id: 20,
        rule_expression: "OR={bank}".into(),
        regex_enabled: false,
        enabled: true,
        priority: 1,
    };
    let b = AccountRuleCandidate {
        rule_id: 1,
        account_id: 10,
        ..a.clone()
    };
    for rules in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]] {
        assert!(match_account_rules(
            &rules,
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE
        )
        .is_none());
    }
    let duplicate = AccountRuleCandidate {
        account_id: 20,
        ..b.clone()
    };
    assert_eq!(
        match_account_rules(
            &[a.clone(), duplicate],
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE
        )
        .unwrap()
        .rule_id,
        1
    );
    let lower = AccountRuleCandidate { priority: 2, ..b };
    assert_eq!(
        match_account_rules(
            &[lower, a],
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE
        )
        .unwrap()
        .account_id,
        20
    );
}

use crate::category_rules::{match_rule_expression, RuleExpressionNodeDto};

use super::{
    account_rule_cross_field_match, account_rule_plain_pattern_matches,
    compile_account_rule_candidates, match_account_rule_expression,
    match_account_rule_expression_node, match_account_rules, match_compiled_account_rules,
    normalize_account_role_scope, normalize_account_rule_field_scope,
    normalize_transaction_type_scope, resolve_compiled_account_rules, AccountRuleCandidate,
    AccountRuleMatchContext, AccountRuleSelection, ACCOUNT_ROLE_SOURCE, FIELD_COUNTERPARTY,
    FIELD_DESCRIPTION, FIELD_EXPENSE_COUNTERPARTY, FIELD_EXPENSE_DESCRIPTION,
    FIELD_EXPENSE_PAYMENT_METHOD, FIELD_INCOME_COUNTERPARTY, FIELD_INCOME_DESCRIPTION,
    FIELD_INCOME_PAYMENT_METHOD, FIELD_INVESTMENT_COUNTERPARTY, FIELD_INVESTMENT_DESCRIPTION,
    FIELD_PARSER, FIELD_PAYMENT_METHOD, TRANSACTION_SCOPE_ALL, TRANSACTION_SCOPE_EXPENSE,
    TRANSACTION_SCOPE_TRANSFER,
};

#[test]
fn account_rule_scopes_normalize_and_reject_unknown_values() {
    assert_eq!(
        normalize_account_role_scope(Some("payment-method-source")).unwrap(),
        "payment_method_source"
    );
    assert_eq!(
        normalize_transaction_type_scope(Some("Transfer")).unwrap(),
        TRANSACTION_SCOPE_TRANSFER
    );
    assert_eq!(
        normalize_transaction_type_scope(Some("any")).unwrap(),
        TRANSACTION_SCOPE_ALL
    );
    assert_eq!(normalize_account_role_scope(Some(" ")).unwrap(), "any");
    assert!(normalize_account_role_scope(Some("wallet")).is_err());
    assert!(normalize_transaction_type_scope(Some("refund")).is_err());
    assert_eq!(
        normalize_account_rule_field_scope(None).unwrap(),
        vec![
            FIELD_COUNTERPARTY.to_string(),
            FIELD_PAYMENT_METHOD.to_string(),
            FIELD_DESCRIPTION.to_string()
        ]
    );
    assert_eq!(
        normalize_account_rule_field_scope(Some(&json!(null))).unwrap(),
        vec![
            FIELD_COUNTERPARTY.to_string(),
            FIELD_PAYMENT_METHOD.to_string(),
            FIELD_DESCRIPTION.to_string()
        ]
    );
    assert_eq!(
        normalize_account_rule_field_scope(Some(&json!([
            "counterparty",
            "counterparty",
            "parser"
        ])))
        .unwrap(),
        vec![FIELD_COUNTERPARTY.to_string(), FIELD_PARSER.to_string()]
    );
    assert!(normalize_account_rule_field_scope(Some(&json!(["counterparty", "bad"]))).is_err());
    assert!(normalize_account_rule_field_scope(Some(&json!(true))).is_err());
    assert!(normalize_account_rule_field_scope(Some(&json!([]))).is_err());
    assert!(normalize_account_rule_field_scope(Some(&json!(" "))).is_err());
    assert!(normalize_account_rule_field_scope(Some(&json!([1, true, null, {"x": 1}]))).is_err());
}

#[test]
fn account_rule_matching_uses_priority_and_requested_context() {
    let context = AccountRuleMatchContext {
        parser_id: "wechat_pay".to_string(),
        counterparty: "招商银行".to_string(),
        payment_method: "工资卡".to_string(),
        description: "午餐 支付".to_string(),
        ..AccountRuleMatchContext::default()
    };
    let rules = vec![
        AccountRuleCandidate {
            rule_id: 2,
            account_id: 20,
            rule_expression: "OR={招商银行}".to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 1,
        },
        AccountRuleCandidate {
            rule_id: 1,
            account_id: 10,
            rule_expression: "OR={工资卡}".to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 5,
        },
    ];
    let matched = match_account_rules(
        &rules,
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    )
    .expect("source account match");
    assert_eq!(matched.account_id, 20);
    assert_eq!(matched.matched_fields, vec![FIELD_COUNTERPARTY]);
    assert_eq!(matched.account_role_scope, ACCOUNT_ROLE_SOURCE);
    assert_eq!(matched.transaction_type_scope, TRANSACTION_SCOPE_EXPENSE);

    let transfer_matched = match_account_rules(
        &rules,
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_TRANSFER,
    )
    .expect("requested transaction scope is reflected");
    assert_eq!(transfer_matched.account_id, 20);
    assert_eq!(
        transfer_matched.transaction_type_scope,
        TRANSACTION_SCOPE_TRANSFER
    );
}

#[test]
fn account_rule_matching_reports_combined_field_fallback() {
    let context = AccountRuleMatchContext {
        counterparty: "支付宝".to_string(),
        description: "余额宝 转入".to_string(),
        ..AccountRuleMatchContext::default()
    };
    let rules = vec![AccountRuleCandidate {
        rule_id: 7,
        account_id: 70,
        rule_expression: "AND={支付宝,余额宝}".to_string(),
        regex_enabled: false,
        enabled: true,
        priority: 1,
    }];
    let matched = match_account_rules(
        &rules,
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    )
    .expect("combined match");
    assert_eq!(matched.account_id, 70);
    assert!(matched.fallback_used);
    assert!(matched.matched_fields.is_empty());
}

#[test]
fn compiled_regex_account_rules_keep_conflict_order_and_use_current_context() {
    let context = AccountRuleMatchContext {
        counterparty: "示例银行".into(),
        description: "午餐消费".into(),
        ..Default::default()
    };
    // 两条正则都要求完整的「交易对手 描述」，任一原始单字段都不够。
    let broad = AccountRuleCandidate {
        rule_id: 8,
        account_id: 10,
        rule_expression: r"OR={^示例银行 \p{Han}+消费$}".into(),
        regex_enabled: true,
        enabled: true,
        priority: 1,
    };
    let exact = AccountRuleCandidate {
        rule_id: 3,
        account_id: 20,
        rule_expression: "OR={^示例银行 午餐消费$}".into(),
        ..broad.clone()
    };

    for rules in [[broad.clone(), exact.clone()], [exact, broad]] {
        let compiled = compile_account_rule_candidates(&rules);
        let resolve = |context: &AccountRuleMatchContext| {
            resolve_compiled_account_rules(
                &compiled,
                context,
                ACCOUNT_ROLE_SOURCE,
                TRANSACTION_SCOPE_EXPENSE,
            )
        };
        let AccountRuleSelection::Conflict(evidence) = resolve(&context) else {
            panic!("equal-priority fallback matches for different accounts must conflict");
        };
        assert_eq!(
            evidence
                .iter()
                .map(|matched| (matched.rule_id, matched.account_id))
                .collect::<Vec<_>>(),
            [(3, 20), (8, 10)]
        );
        assert!(evidence
            .iter()
            .all(|matched| matched.fallback_used && matched.matched_fields.is_empty()));

        let mut changed = AccountRuleMatchContext {
            description: "示例银行 晚餐消费".into(),
            ..context.clone()
        };
        let AccountRuleSelection::Unique(matched) = resolve(&changed) else {
            panic!("changing the description must leave only the direct match");
        };
        assert_eq!((matched.rule_id, matched.account_id), (8, 10));
        assert!(!matched.fallback_used);
        assert_eq!(matched.matched_fields, [FIELD_DESCRIPTION]);

        changed.description = "退款".into();
        assert!(matches!(resolve(&changed), AccountRuleSelection::NoMatch));
    }
}

#[test]
fn compiled_regex_account_rules_preserve_untrimmed_direct_conflict_matches() {
    let context = AccountRuleMatchContext {
        counterparty: "unrelated".into(),
        description: " CaFÉ 示例 ".into(),
        ..Default::default()
    };
    // Both anchored regexes require the original description's surrounding spaces.
    let broad = AccountRuleCandidate {
        rule_id: 8,
        account_id: 10,
        rule_expression: "OR={^ café .* $}".into(),
        regex_enabled: true,
        enabled: true,
        priority: 1,
    };
    let exact = AccountRuleCandidate {
        rule_id: 3,
        account_id: 20,
        rule_expression: "OR={^ café 示例 $}".into(),
        ..broad.clone()
    };

    for rules in [[broad.clone(), exact.clone()], [exact, broad]] {
        let compiled = compile_account_rule_candidates(&rules);
        let AccountRuleSelection::Conflict(evidence) = resolve_compiled_account_rules(
            &compiled,
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE,
        ) else {
            panic!("both regexes must match the untrimmed description directly");
        };
        assert_eq!(
            evidence
                .iter()
                .map(|matched| (matched.rule_id, matched.account_id))
                .collect::<Vec<_>>(),
            [(3, 20), (8, 10)]
        );
        assert!(evidence.iter().all(|matched| {
            !matched.fallback_used && matched.matched_fields == [FIELD_DESCRIPTION]
        }));
    }

    let plain = AccountRuleCandidate {
        rule_id: 1,
        account_id: 30,
        rule_expression: "OR={café 示例}".into(),
        regex_enabled: false,
        enabled: true,
        priority: 1,
    };
    let matched = match_compiled_account_rules(
        &compile_account_rule_candidates(&[plain]),
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    )
    .expect("plain rules still match the normalized description");
    assert_eq!((matched.rule_id, matched.account_id), (1, 30));
    assert_eq!(matched.matched_fields, [FIELD_DESCRIPTION]);
    assert!(!matched.fallback_used);
}

#[test]
fn prepared_account_regex_matches_checked_dtos_on_fields_and_joined_text() {
    use crate::category_rules::{compile_rule_expression, match_compiled_rule};

    let context = AccountRuleMatchContext {
        counterparty: " Café ".into(),
        payment_method: "\t\u{3000}".into(),
        description: "冷饮12".into(),
        ..Default::default()
    };
    for expression in [
        "OR={^ café $}",
        "AND={é,冷饮}",
        "(OR={^冷饮[0-9]+$}|OR={cafÉ})×OR={退款}",
        "OR={^ café   冷饮12$}",
        "OR={^ café  冷饮12$}",
        "NOT={^ café $}",
        "OR={café}|NOT={[}",
        "AND={café,冷饮}+NOT={[}",
        "OR={冷饮}+",
    ] {
        let checked = compile_rule_expression(expression, true);
        let expected_fields = [
            (FIELD_COUNTERPARTY, context.counterparty.as_str()),
            (FIELD_DESCRIPTION, context.description.as_str()),
        ]
        .into_iter()
        .filter(|(_, value)| match_compiled_rule(value, &checked))
        .map(|(field, _)| field)
        .collect::<Vec<_>>();
        let fallback = expected_fields.is_empty() && match_compiled_rule(" Café  冷饮12", &checked);
        let candidates = compile_account_rule_candidates(&[AccountRuleCandidate {
            rule_id: 1,
            account_id: 2,
            rule_expression: expression.into(),
            regex_enabled: true,
            enabled: true,
            priority: 1,
        }]);
        let result = match_compiled_account_rules(
            &candidates,
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE,
        );
        assert_eq!(
            result.is_some(),
            !expected_fields.is_empty() || fallback,
            "{expression}"
        );
        if let Some(hit) = result {
            assert_eq!(hit.matched_fields, expected_fields, "{expression}");
            assert_eq!(hit.fallback_used, fallback, "{expression}");
        }
    }
}

#[test]
fn invalid_regex_account_rules_do_not_assign_accounts() {
    let context = AccountRuleMatchContext {
        counterparty: "bank".into(),
        description: "purchase".into(),
        ..Default::default()
    };
    let fields = [
        (FIELD_COUNTERPARTY.to_string(), context.counterparty.clone()),
        (FIELD_DESCRIPTION.to_string(), context.description.clone()),
    ];
    for (expression, regex_enabled) in [
        ("OR={bank,[}", true),
        ("OR={bank}+NOT={[}", true),
        ("AND={bank,purchase}+NOT={[}", true),
        ("OR={bank}/REGEX={[}", false),
        ("AND={bank,purchase}×REGEX={[}", false),
    ] {
        assert!(
            !match_account_rule_expression("bank", expression, regex_enabled),
            "direct: {expression}"
        );
        assert!(
            !match_account_rule_expression("bank purchase", expression, regex_enabled),
            "combined text: {expression}"
        );
        assert!(
            !account_rule_cross_field_match(&fields, expression, regex_enabled),
            "cross-field: {expression}"
        );
        let invalid = AccountRuleCandidate {
            rule_id: 1,
            account_id: 10,
            rule_expression: expression.into(),
            regex_enabled,
            enabled: true,
            priority: 1,
        };
        let resolve = |rules: &[AccountRuleCandidate]| {
            resolve_compiled_account_rules(
                &compile_account_rule_candidates(rules),
                &context,
                ACCOUNT_ROLE_SOURCE,
                TRANSACTION_SCOPE_EXPENSE,
            )
        };
        assert!(matches!(
            resolve(std::slice::from_ref(&invalid)),
            AccountRuleSelection::NoMatch
        ));

        for (valid_expression, fallback_used) in
            [("OR={^bank$}", false), ("OR={^bank purchase$}", true)]
        {
            for priority in [1, 2] {
                let valid = AccountRuleCandidate {
                    rule_id: 2,
                    account_id: 20,
                    rule_expression: valid_expression.into(),
                    regex_enabled: true,
                    priority,
                    ..invalid.clone()
                };
                let AccountRuleSelection::Unique(expected) = resolve(std::slice::from_ref(&valid))
                else {
                    panic!("valid expression must match: {valid_expression}");
                };
                assert_eq!(expected.fallback_used, fallback_used);
                assert_eq!((expected.rule_id, expected.account_id), (2, 20));
                for rules in [[invalid.clone(), valid.clone()], [valid, invalid.clone()]] {
                    let AccountRuleSelection::Unique(matched) = resolve(&rules) else {
                        panic!("invalid expression altered account selection: {expression}");
                    };
                    assert_eq!(matched, expected);
                }
            }
        }
    }
}

#[test]
fn leading_or_account_rules_do_not_assign_accounts() {
    let context = AccountRuleMatchContext {
        counterparty: "bank".into(),
        description: "purchase".into(),
        ..Default::default()
    };
    let fields = [
        (FIELD_COUNTERPARTY.to_string(), context.counterparty.clone()),
        (FIELD_DESCRIPTION.to_string(), context.description.clone()),
    ];
    for expression in [
        "|OR={bank}",
        "/OR={bank}",
        " ( |OR={bank})",
        " ( /OR={bank})",
        "OR={bank}|(/OR={purchase})",
        "OR={bank}/(|OR={purchase})",
        "AND={bank}+(|AND={purchase})",
        "AND={bank}+(/AND={purchase})",
    ] {
        assert!(
            !match_account_rule_expression("bank", expression, false),
            "direct: {expression}"
        );
        assert!(
            !match_account_rule_expression("bank purchase", expression, false),
            "combined text: {expression}"
        );
        assert!(
            !account_rule_cross_field_match(&fields, expression, false),
            "cross-field: {expression}"
        );
        let invalid = AccountRuleCandidate {
            rule_id: 1,
            account_id: 10,
            rule_expression: expression.into(),
            regex_enabled: false,
            enabled: true,
            priority: 1,
        };
        let resolve = |rules: &[AccountRuleCandidate]| {
            resolve_compiled_account_rules(
                &compile_account_rule_candidates(rules),
                &context,
                ACCOUNT_ROLE_SOURCE,
                TRANSACTION_SCOPE_EXPENSE,
            )
        };
        assert!(matches!(
            resolve(std::slice::from_ref(&invalid)),
            AccountRuleSelection::NoMatch
        ));

        for (valid_expression, fallback_used) in
            [("OR={bank}", false), ("AND={bank,purchase}", true)]
        {
            for priority in [1, 2] {
                let valid = AccountRuleCandidate {
                    rule_id: 2,
                    account_id: 20,
                    rule_expression: valid_expression.into(),
                    priority,
                    ..invalid.clone()
                };
                let AccountRuleSelection::Unique(expected) = resolve(std::slice::from_ref(&valid))
                else {
                    panic!("valid expression must match: {valid_expression}");
                };
                assert_eq!(expected.fallback_used, fallback_used);
                assert_eq!((expected.rule_id, expected.account_id), (2, 20));
                for rules in [[invalid.clone(), valid.clone()], [valid, invalid.clone()]] {
                    let AccountRuleSelection::Unique(matched) = resolve(&rules) else {
                        panic!("leading OR altered account selection: {expression}");
                    };
                    assert_eq!(matched, expected);
                }
            }
        }
    }
}

#[test]
fn compiled_account_rules_preserve_priority_and_direct_match_semantics() {
    let context = AccountRuleMatchContext {
        counterparty: "支付宝".to_string(),
        payment_method: "招商工资卡".to_string(),
        description: "余额宝 转入".to_string(),
        ..AccountRuleMatchContext::default()
    };
    let rules = vec![
        AccountRuleCandidate {
            rule_id: 2,
            account_id: 20,
            rule_expression: "AND={支付宝,余额宝}".to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 5,
        },
        AccountRuleCandidate {
            rule_id: 1,
            account_id: 10,
            rule_expression: "OR={招商工资卡}".to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 1,
        },
    ];

    let compiled = compile_account_rule_candidates(&rules);

    assert_eq!(compiled[0].rule.rule_id, 1);
    let matched = match_compiled_account_rules(
        &compiled,
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    )
    .expect("compiled account rule match");
    assert_eq!(matched.account_id, 10);
    assert_eq!(matched.matched_fields, vec![FIELD_PAYMENT_METHOD]);
}

#[test]
fn account_rule_matching_does_not_match_embedded_pos_channel_text() {
    let context = AccountRuleMatchContext {
        payment_method: "本行POS".to_string(),
        description: "消费".to_string(),
        ..AccountRuleMatchContext::default()
    };
    let rules = vec![AccountRuleCandidate {
        rule_id: 11,
        account_id: 110,
        rule_expression: "OR={本行}".to_string(),
        regex_enabled: false,
        enabled: true,
        priority: 1,
    }];

    let matched = match_account_rules(
        &rules,
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    );
    assert!(matched.is_none());
}

#[test]
fn category_and_account_match_nested_rules_with_distinct_plain_text_boundaries() {
    let expression = "(OR={本行}/AND={bank,card})+AND={消费}×(OR={退款}/OR={撤销})+NOT={冲正}";

    for (text, category_expected, account_expected) in [
        ("本行 消费", true, true),
        ("BANK CARD 消费", true, true),
        ("BANK 消费", false, false),
        ("本行", false, false),
        ("本行 消费 退款", false, false),
        ("本行 消费 撤销", false, false),
        ("本行 消费 冲正", false, false),
        // “本行”是分类子串，但不是账户字段里的独立词项。
        ("本行POS 消费", true, false),
    ] {
        assert_eq!(
            match_rule_expression(text, expression, false),
            category_expected,
            "category: {text}"
        );
        assert_eq!(
            match_account_rule_expression(text, expression, false),
            account_expected,
            "account: {text}"
        );
    }
}

#[test]
fn account_rule_expression_matching_covers_regex_empty_value_and_or_clause() {
    assert!(match_account_rule_expression(
        "招商银行",
        "OR={招商.*}",
        true
    ));
    assert!(!match_account_rule_expression("", "OR={招商银行}", false));
    assert!(match_account_rule_expression(
        "招商银行",
        "OR={招商银行,工资卡}",
        false,
    ));
}

#[test]
fn account_rule_expression_node_preserves_empty_and_unknown_node_semantics() {
    for (kind, operator, expected) in [
        ("unknown", "", false),
        ("all", "", false),
        ("any", "", false),
        ("not", "", false),
        ("clause", "OR", false),
        ("clause", "AND", false),
        ("clause", "NOT", true),
    ] {
        let node = RuleExpressionNodeDto {
            kind: kind.to_string(),
            operator: operator.to_string(),
            patterns: Vec::new(),
            children: Vec::new(),
        };
        assert_eq!(
            match_account_rule_expression_node("招商银行", &node),
            expected,
            "kind={kind}, operator={operator}"
        );
    }
}

#[test]
fn account_rule_cross_field_match_rejects_empty_or_ambiguous_rules() {
    let mut fields = vec![
        (FIELD_COUNTERPARTY.to_string(), "支付宝".to_string()),
        (FIELD_DESCRIPTION.to_string(), "余额宝".to_string()),
    ];

    assert!(account_rule_cross_field_match(
        &fields,
        "AND={支付宝,余额宝}",
        false,
    ));
    for expression in [
        "OR={支付宝}",
        "AND={支付宝,余额宝}+OR={余额宝}",
        "OR={支付宝 余额宝}",
        "AND={支付宝 余额宝}",
        "AND={支付宝余额宝}",
    ] {
        assert!(
            !account_rule_cross_field_match(&fields, expression, false),
            "unexpected literal fallback: {expression}"
        );
    }
    assert!(!account_rule_cross_field_match(
        &[(FIELD_COUNTERPARTY.to_string(), String::new())],
        "AND={支付宝}",
        false,
    ));
    assert!(account_rule_cross_field_match(
        &fields,
        "AND={支付宝,余额宝}",
        true,
    ));

    let excluding_refunds = "AND={支付宝,余额宝}+NOT={退款}";
    assert!(account_rule_cross_field_match(
        &fields,
        excluding_refunds,
        false
    ));
    fields.push((FIELD_PAYMENT_METHOD.to_string(), "退款".to_string()));
    assert!(!account_rule_cross_field_match(
        &fields,
        excluding_refunds,
        false
    ));
    assert!(!account_rule_plain_pattern_matches("支付宝", ""));
}

#[test]
fn account_rule_cross_field_regex_joins_nonblank_values_in_input_order() {
    let fields = [
        (FIELD_DESCRIPTION.to_string(), " Beta ".to_string()),
        (FIELD_PAYMENT_METHOD.to_string(), String::new()),
        (FIELD_PARSER.to_string(), "\u{00a0}\u{3000}".to_string()),
        (FIELD_COUNTERPARTY.to_string(), " Alpha ".to_string()),
    ];

    // 保留两侧原值的空格，并在两个非空字段之间加一个空格。
    assert!(account_rule_cross_field_match(
        &fields,
        "OR={^ Beta   Alpha $}",
        true,
    ));

    let blank_fields = [
        (FIELD_COUNTERPARTY.to_string(), String::new()),
        (FIELD_PAYMENT_METHOD.to_string(), " \t".to_string()),
        (FIELD_DESCRIPTION.to_string(), "\u{3000}".to_string()),
    ];
    assert!(!account_rule_cross_field_match(
        &blank_fields,
        "OR={^$}",
        true,
    ));
}

#[test]
fn account_rule_matching_uses_context_derived_fields() {
    let context = AccountRuleMatchContext {
        payment_method: "默认付款账户".to_string(),
        expense_counterparty: "支出方".to_string(),
        expense_payment_method: "支出卡".to_string(),
        expense_description: "支出备注".to_string(),
        income_counterparty: "收入方".to_string(),
        income_payment_method: "收入卡".to_string(),
        income_description: "收入备注".to_string(),
        investment_counterparty: "券商账户".to_string(),
        investment_description: "投资备注".to_string(),
        ..AccountRuleMatchContext::default()
    };

    let default_scope_rule = AccountRuleCandidate {
        rule_id: 8,
        account_id: 80,
        rule_expression: "OR={默认付款账户}".to_string(),
        regex_enabled: false,
        enabled: true,
        priority: 1,
    };
    let matched = match_account_rules(
        &[default_scope_rule],
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    )
    .expect("default scope");
    assert_eq!(matched.matched_fields, vec![FIELD_PAYMENT_METHOD]);

    for (index, (field, term)) in [
        (FIELD_EXPENSE_COUNTERPARTY, "支出方"),
        (FIELD_EXPENSE_PAYMENT_METHOD, "支出卡"),
        (FIELD_EXPENSE_DESCRIPTION, "支出备注"),
        (FIELD_INCOME_COUNTERPARTY, "收入方"),
        (FIELD_INCOME_PAYMENT_METHOD, "收入卡"),
        (FIELD_INCOME_DESCRIPTION, "收入备注"),
        (FIELD_INVESTMENT_COUNTERPARTY, "券商账户"),
        (FIELD_INVESTMENT_DESCRIPTION, "投资备注"),
    ]
    .into_iter()
    .enumerate()
    {
        let rule = AccountRuleCandidate {
            rule_id: 100 + index as i64,
            account_id: 900 + index as i64,
            rule_expression: format!("OR={{{term}}}"),
            regex_enabled: false,
            enabled: true,
            priority: 1,
        };
        let matched = match_account_rules(
            &[rule],
            &context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_TRANSFER,
        )
        .expect("hidden field match");
        assert_eq!(matched.matched_fields, vec![field.to_string()]);
    }
}
