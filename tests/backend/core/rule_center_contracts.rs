use bill_analyser_core::{
    account_rules::{
        compile_account_rule_candidates, match_account_rules, resolve_compiled_account_rules,
        AccountRuleCandidate, AccountRuleMatchContext, AccountRuleSelection,
        ACCOUNT_ROLE_INVESTMENT, ACCOUNT_ROLE_SOURCE, FIELD_DESCRIPTION, TRANSACTION_SCOPE_EXPENSE,
        TRANSACTION_SCOPE_INVESTMENT,
    },
    category_rules::{
        canonicalize_or_only_rule_expression, compile_rule_expression, escape_rule_expression_term,
        match_rule_expression, resolve_category_rule_candidates, CategoryRuleCandidate,
        CategoryRuleCandidateDraft, CategoryRuleSelection,
    },
};

#[test]
fn mixed_script_regex_literals_and_payment_card_tails_match_safely() {
    assert!(match_rule_expression("台北café", "OR={台北CAFÉ}", true));
    let rule = AccountRuleCandidate {
        rule_id: 1,
        account_id: 10,
        priority: 1,
        enabled: true,
        rule_expression: "OR={1234}".into(),
        regex_enabled: false,
    };
    let select = |rules: &[AccountRuleCandidate], context: &AccountRuleMatchContext| {
        resolve_compiled_account_rules(
            &compile_account_rule_candidates(rules),
            context,
            ACCOUNT_ROLE_SOURCE,
            TRANSACTION_SCOPE_EXPENSE,
        )
    };
    let mut context = AccountRuleMatchContext {
        counterparty: "商户(1234)".into(),
        description: "尾号1234 1234 ****1234".into(),
        ..Default::default()
    };
    for payment in ["", "卡****12345", "金额1234.50", "1234.00"] {
        context.payment_method = payment.into();
        assert!(
            matches!(
                select(std::slice::from_ref(&rule), &context),
                AccountRuleSelection::NoMatch
            ),
            "{payment}"
        );
    }
    for payment in [
        "卡****1234",
        "尾号1234",
        "银行(1234)",
        "银行( 1234 )",
        "借记卡（1234）",
    ] {
        context.payment_method = payment.into();
        assert!(
            matches!(select(std::slice::from_ref(&rule), &context), AccountRuleSelection::Unique(hit) if hit.matched_fields == ["payment_method"] && !hit.fallback_used),
            "{payment}"
        );
    }
    context.payment_method.clear();
    context.expense_payment_method = "尾号1234".into();
    context.income_payment_method = "****1234".into();
    let second = AccountRuleCandidate {
        rule_id: 2,
        account_id: 11,
        priority: 2,
        ..rule.clone()
    };
    for pattern in [
        "OR={****1234}",
        "OR={尾号1234}",
        "OR={（1234）}",
        "OR={(1234)}",
    ] {
        let alias = AccountRuleCandidate {
            rule_expression: pattern.into(),
            ..rule.clone()
        };
        assert!(
            matches!(select(&[alias], &context), AccountRuleSelection::Unique(hit) if hit.matched_fields == ["expense_payment_method", "income_payment_method"]),
            "{pattern}"
        );
    }
    let qualified = AccountRuleCandidate {
        rule_id: 3,
        account_id: 13,
        priority: 0,
        rule_expression: "AND={银行,1234}".into(),
        ..rule.clone()
    };
    context.counterparty = "银行".into();
    assert!(
        matches!(select(&[qualified,rule.clone(),second.clone()], &context), AccountRuleSelection::Unique(hit) if hit.account_id==13 && hit.fallback_used)
    );
    assert!(
        matches!(select(&[rule, second], &context), AccountRuleSelection::Conflict(hits) if hits.len() == 2)
    );
}

#[test]
fn arbitration_keeps_domain_targets_and_matching_eligibility_distinct() {
    let category = |id, category_type, priority, expression: &str| {
        CategoryRuleCandidate::compile(CategoryRuleCandidateDraft {
            id,
            category_id: 42,
            category_type,
            priority,
            main_category: "fixture".into(),
            sub_category: String::new(),
            rule_expression: expression.into(),
            regex_enabled: false,
        })
        .unwrap()
    };
    let categories = [
        category(20, 3, 1, "OR={coffee}"),
        category(1, 2, i32::MIN, "OR={coffee}"),
        category(2, 3, i32::MIN, "OR={tea}"),
        category(10, 5, 1, "OR={coffee}"),
    ];
    assert!(
        matches!(resolve_category_rule_candidates(&categories, &[3], "coffee"), CategoryRuleSelection::Unique(rule) if rule.id == 20)
    );
    let CategoryRuleSelection::Conflict(evidence) =
        resolve_category_rule_candidates(&categories, &[3, 5], "coffee")
    else {
        panic!("an equal category ID across different transaction types is not one target");
    };
    assert_eq!(
        evidence.iter().map(|rule| rule.id).collect::<Vec<_>>(),
        [10, 20]
    );

    let account = |rule_id, account_id, priority, enabled, expression: &str| AccountRuleCandidate {
        rule_id,
        account_id,
        priority,
        enabled,
        rule_expression: expression.into(),
        regex_enabled: false,
    };
    let context = AccountRuleMatchContext {
        payment_method: "coffee card".into(),
        ..Default::default()
    };
    let mut accounts = compile_account_rule_candidates(&[
        account(20, 42, -1, true, "OR={coffee}"),
        account(1, 99, i64::MIN, false, "OR={coffee}"),
        account(2, 49, i64::MIN, true, "OR={tea}"),
        account(10, 42, -1, true, "OR={coffee}"),
        account(3, 19, 0, true, "OR={coffee}"),
    ]);
    accounts.reverse(); // production compiles in priority order; the resolver also accepts an arbitrary order.
    assert!(
        matches!(resolve_compiled_account_rules(&accounts, &context, ACCOUNT_ROLE_SOURCE, TRANSACTION_SCOPE_EXPENSE), AccountRuleSelection::Unique(rule) if rule.rule_id == 10 && rule.account_id == 42)
    );
}

#[test]
fn legacy_account_recovery_or_chain_is_canonicalized_to_one_rule_clause() {
    let legacy = r#"(OR={账户余额})|(OR={Alipay})|(OR={民生银行\(6226\)})"#;
    let canonical = canonicalize_or_only_rule_expression(legacy, false);

    assert_eq!(canonical, r#"OR={账户余额,Alipay,民生银行\(6226\)}"#);
    for sample in ["账户余额", "ALIPAY", "民生银行(6226)"] {
        assert_eq!(
            match_rule_expression(sample, legacy, false),
            match_rule_expression(sample, &canonical, false),
        );
    }

    let structured = "OR={余额宝}+NOT={退款}";
    assert_eq!(
        canonicalize_or_only_rule_expression(structured, false),
        structured
    );
}

#[test]
fn category_rule_expression_contract_locks_nested_regex_not_and_escape_semantics() {
    let expression = "(OR={星巴克,瑞幸}+NOT={退款})/REGEX={^coffee\\s+shop$}";

    assert!(match_rule_expression("瑞幸 活动", expression, false));
    assert!(!match_rule_expression("瑞幸 退款", expression, false));
    assert!(match_rule_expression("coffee shop", expression, false));
    assert!(!match_rule_expression("coffee refund", expression, false));

    let escaped = escape_rule_expression_term("早餐,咖啡");
    assert_eq!(escaped, "早餐\\,咖啡");
    assert!(match_rule_expression(
        "本地早餐,咖啡门店",
        &format!("OR={{{escaped}}}"),
        false,
    ));
    assert!(!match_rule_expression(
        "本地早餐 咖啡门店",
        &format!("OR={{{escaped}}}"),
        false,
    ));

    assert!(compile_rule_expression("", false).is_empty);
    assert!(!match_rule_expression("星巴克", "OR={星巴克", false));
}

#[test]
fn account_rule_matching_contract_locks_context_fields_priority_and_token_boundaries() {
    let context = AccountRuleMatchContext {
        parser_id: "broker_parser".to_string(),
        parser_label: "券商账单".to_string(),
        parser_tags: vec!["investment".to_string(), "portfolio".to_string()],
        counterparty: "支付宝".to_string(),
        payment_method: "招商工资卡".to_string(),
        description: "余额宝 转入".to_string(),
        investment_counterparty: "银河证券".to_string(),
        investment_description: "基金申购".to_string(),
        ..AccountRuleMatchContext::default()
    };

    let rules = vec![
        AccountRuleCandidate {
            rule_id: 1,
            account_id: 10,
            rule_expression: "OR={招商}".to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 1,
        },
        AccountRuleCandidate {
            rule_id: 2,
            account_id: 20,
            rule_expression: "OR={银河证券}".to_string(),
            regex_enabled: false,
            enabled: false,
            priority: 2,
        },
        AccountRuleCandidate {
            rule_id: 3,
            account_id: 30,
            rule_expression: "OR={银河证券}".to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 3,
        },
        AccountRuleCandidate {
            rule_id: 4,
            account_id: 40,
            rule_expression: "AND={支付宝,余额宝}".to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 4,
        },
    ];

    let matched = match_account_rules(
        &rules,
        &context,
        ACCOUNT_ROLE_INVESTMENT,
        TRANSACTION_SCOPE_INVESTMENT,
    )
    .expect("investment context should match enabled rule");

    assert_eq!(matched.account_id, 30);
    assert_eq!(matched.rule_id, 3);
    assert_eq!(matched.matched_fields, vec!["investment_counterparty"]);
    assert!(!matched.fallback_used);
    assert_eq!(matched.account_role_scope, ACCOUNT_ROLE_INVESTMENT);
    assert_eq!(matched.transaction_type_scope, TRANSACTION_SCOPE_INVESTMENT);

    let fallback = match_account_rules(
        &[AccountRuleCandidate {
            rule_id: 5,
            account_id: 50,
            rule_expression: "AND={支付宝,余额宝}".to_string(),
            regex_enabled: false,
            enabled: true,
            priority: 1,
        }],
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    )
    .expect("cross-field account rule should match combined context");

    assert_eq!(fallback.account_id, 50);
    assert!(fallback.fallback_used);
    assert!(fallback.matched_fields.is_empty());
    assert_eq!(fallback.account_role_scope, ACCOUNT_ROLE_SOURCE);
    assert_eq!(fallback.transaction_type_scope, TRANSACTION_SCOPE_EXPENSE);

    let direct_description = match_account_rules(
        &[AccountRuleCandidate {
            rule_id: 6,
            account_id: 60,
            rule_expression: "OR={^余额宝\\s+转入$}".to_string(),
            regex_enabled: true,
            enabled: true,
            priority: 1,
        }],
        &context,
        ACCOUNT_ROLE_SOURCE,
        TRANSACTION_SCOPE_EXPENSE,
    )
    .expect("regex-enabled account rule should match description with regex");

    assert_eq!(direct_description.matched_fields, vec![FIELD_DESCRIPTION]);
}
