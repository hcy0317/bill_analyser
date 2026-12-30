#[cfg(test)]
mod tests {
    use bill_analyser_core::category_rules::{compile_rule_expression, match_rule_expression};

    use super::{
        STANDARD_DAILY_V1_ACCOUNTS, STANDARD_DAILY_V1_ACCOUNT_RULES, STANDARD_DAILY_V1_CATEGORIES,
        STANDARD_DAILY_V1_CATEGORY_RULES,
    };
    use crate::auth_registration::RegisterDefaultSeedPackage;

    #[test]
    fn standard_daily_v1_category_rule_expressions_compile_non_empty() {
        for rule in STANDARD_DAILY_V1_CATEGORY_RULES {
            let compiled = compile_rule_expression(rule.rule_expression, false);

            assert!(
                !compiled.is_empty,
                "{} should compile: {}",
                rule.name, rule.rule_expression
            );
        }
    }

    #[test]
    fn standard_daily_v1_account_rule_expressions_compile_non_empty() {
        for rule in STANDARD_DAILY_V1_ACCOUNT_RULES {
            let compiled = compile_rule_expression(rule.rule_expression, false);

            assert!(
                !compiled.is_empty,
                "{} should compile: {}",
                rule.name, rule.rule_expression
            );
        }
    }

    #[test]
    fn standard_daily_v1_representative_category_rules_match_expected_text() {
        let cases = [
            (
                "美团外卖订单",
                "default:standard_daily_v1:餐饮食品/外卖",
                true,
            ),
            (
                "饿了么午餐",
                "default:standard_daily_v1:餐饮食品/外卖",
                true,
            ),
            ("滴滴出行", "default:standard_daily_v1:交通通信/打车", true),
            ("高德打车", "default:standard_daily_v1:交通通信/打车", true),
            ("本月工资", "default:standard_daily_v1:职业收入/工资", false),
            ("薪资入账", "default:standard_daily_v1:职业收入/工资", true),
            (
                "信用卡还款",
                "default:standard_daily_v1:账户互转/信用卡还款",
                true,
            ),
            (
                "黄金礼品",
                "default:standard_daily_v1:投资理财/黄金贵金属",
                false,
            ),
            (
                "借款还款",
                "default:standard_daily_v1:账户互转/信用卡还款",
                false,
            ),
            ("退款到账", "default:standard_daily_v1:职业收入/工资", false),
        ];

        for (text, rule_name, expected) in cases {
            let rule = STANDARD_DAILY_V1_CATEGORY_RULES
                .iter()
                .find(|item| item.name == rule_name)
                .expect("rule exists");

            assert_eq!(
                match_rule_expression(text, rule.rule_expression, false),
                expected,
                "{text} against {}",
                rule.rule_expression
            );
        }
    }

    #[test]
    fn standard_daily_v1_representative_account_rules_match_expected_text() {
        let cases = [
            ("现金支付", Some("现金")),
            ("借记卡支付", Some("银行卡")),
            ("信用卡支付", Some("信用卡")),
            ("微信零钱支付", Some("微信")),
            ("支付宝余额支付", Some("支付宝")),
            ("花呗支付", Some("花呗/消费信贷")),
            ("白条支付", Some("花呗/消费信贷")),
            ("本人投资账户", Some("理财/投资账户")),
            ("本人应收款账户", Some("应收款")),
            ("本人应付款账户", Some("应付款/借款")),
            ("现金", Some("现金")),
            ("零钱", Some("微信")),
            ("支付宝余额", Some("支付宝")),
            ("信用卡", Some("信用卡")),
            ("微信支付-餐饮", None),
            ("财付通付款", None),
            ("支付宝消费", None),
            ("余额宝转入", None),
            ("花呗", Some("花呗/消费信贷")),
            ("银联快捷支付", None),
            ("某银行", None),
            ("理财产品申购", None),
            ("收款", None),
            ("借款", None),
        ];

        for (text, expected) in cases {
            let matches: Vec<_> = STANDARD_DAILY_V1_ACCOUNT_RULES
                .iter()
                .filter(|rule| match_rule_expression(text, rule.rule_expression, false))
                .map(|rule| rule.account_name)
                .collect();
            assert_eq!(matches, expected.into_iter().collect::<Vec<_>>(), "{text}");
        }
    }

    #[test]
    fn standard_daily_v1_catalog_and_selection_are_consistent() {
        assert_eq!(STANDARD_DAILY_V1_CATEGORY_RULES.len(), 35);
        assert_eq!(STANDARD_DAILY_V1_ACCOUNT_RULES.len(), 9);
        assert_eq!(
            STANDARD_DAILY_V1_CATEGORIES
                .iter()
                .map(|category| 1 + category.sub_categories.len())
                .sum::<usize>(),
            89
        );
        for rule in STANDARD_DAILY_V1_CATEGORY_RULES {
            assert!(STANDARD_DAILY_V1_CATEGORIES.iter().any(|category| {
                category.name == rule.main_category
                    && category
                        .sub_categories
                        .iter()
                        .any(|sub| sub.name == rule.sub_category)
            }));
        }
        for rule in STANDARD_DAILY_V1_ACCOUNT_RULES {
            assert_eq!(
                STANDARD_DAILY_V1_ACCOUNTS
                    .iter()
                    .filter(|account| account.name == rule.account_name)
                    .count(),
                1
            );
        }
        for (name, accounts, categories) in [
            (None, false, false),
            (Some("none"), false, false),
            (Some("standard_accounts_v1"), true, false),
            (Some("standard_categories_v1"), false, true),
            (Some("standard_daily_v1"), true, true),
        ] {
            let package = RegisterDefaultSeedPackage::from_optional_name(name).unwrap();
            assert_eq!(package.includes_accounts(), accounts);
            assert_eq!(package.includes_categories(), categories);
        }
    }

    #[test]
    fn downloadable_starter_settings_matches_registration_catalog() {
        let bundle: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../starter-settings/bill-analyser-starter-settings.json"
        ))
        .unwrap();
        let sections = &bundle["sections"];
        let categories = sections["transactionCategories"].as_array().unwrap();
        let category_rules = sections["categoryRecognitionRules"].as_array().unwrap();
        let accounts = sections["accounts"].as_array().unwrap();
        let account_rules = sections["accountRecognitionRules"].as_array().unwrap();
        assert_eq!(bundle["schemaVersion"], 1);
        assert_eq!(categories.len(), 89);
        assert_eq!(accounts.len(), STANDARD_DAILY_V1_ACCOUNTS.len());
        assert_eq!(category_rules.len(), STANDARD_DAILY_V1_CATEGORY_RULES.len());
        assert_eq!(account_rules.len(), STANDARD_DAILY_V1_ACCOUNT_RULES.len());
        for rule in STANDARD_DAILY_V1_CATEGORY_RULES {
            let matches = category_rules
                .iter()
                .filter(|item| {
                    item["name"] == rule.name
                        && item["mainCategory"] == rule.main_category
                        && item["subCategory"] == rule.sub_category
                        && item["ruleExpression"] == rule.rule_expression
                        && item["priority"] == rule.priority
                        && item["regexEnabled"] == false
                        && item["enabled"] == true
                })
                .count();
            assert_eq!(matches, 1, "{}", rule.name);
        }
        for rule in STANDARD_DAILY_V1_ACCOUNT_RULES {
            let matches = account_rules
                .iter()
                .filter(|item| {
                    item["name"] == rule.name
                        && item["accountName"] == rule.account_name
                        && item["ruleExpression"] == rule.rule_expression
                        && item["priority"] == rule.priority
                        && item["sourceKey"] == rule.source_key
                        && item["regexEnabled"] == false
                        && item["enabled"] == true
                })
                .count();
            assert_eq!(matches, 1, "{}", rule.name);
        }
    }
}
