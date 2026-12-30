use super::*;

fn transfer(source: i64, target: i64, debit: i64, credit: i64) -> StatisticsBillInput {
    StatisticsBillInput {
        bill_type: "transfer".into(),
        amount_cents: debit,
        source_account_id: Some(source),
        destination_account_id: Some(target),
        destination_amount_cents: Some(credit),
        ..Default::default()
    }
}

#[test]
fn replay_nets_same_account_before_checking_the_balance_range() {
    let mut balances = BTreeMap::from([(1, i64::MIN)]);
    apply_statistics_bill_balance_effects(&mut balances, &transfer(1, 1, 100, 123)).unwrap();
    assert_eq!(balances[&1], i64::MIN + 23);

    let before = balances.clone();
    let error = apply_statistics_bill_balance_effects(&mut balances, &transfer(1, 1, 124, 100))
        .unwrap_err();
    assert_eq!(
        error.message,
        "statistics account balance exceeds integer cents range"
    );
    assert_eq!(balances, before);
}

#[test]
fn replay_checks_both_accounts_before_writing_either() {
    let mut balances = BTreeMap::from([(1, 300), (2, i64::MAX)]);
    let before = balances.clone();
    assert!(apply_statistics_bill_balance_effects(&mut balances, &transfer(1, 2, 40, 31)).is_err());
    assert_eq!(balances, before);
    assert!(
        apply_statistics_bill_balance_effects(&mut balances, &transfer(1, 2, i64::MIN, 0)).is_err()
    );
    assert_eq!(balances, before);
    apply_statistics_bill_balance_effects(&mut balances, &transfer(2, 1, 40, 31)).unwrap();
    assert_eq!(balances, BTreeMap::from([(1, 331), (2, i64::MAX - 40)]));
}

#[test]
fn replay_applies_only_known_legs_and_preserves_explicit_zero() {
    let mut balances = BTreeMap::from([(1, 300)]);
    for bill in [
        transfer(2, 1, 40, 31),
        transfer(1, 2, 47, 16),
        transfer(2, 3, 32, 100),
        transfer(0, 1, 7, 0),
        transfer(0, 0, 21, 22),
    ] {
        apply_statistics_bill_balance_effects(&mut balances, &bill).unwrap();
    }
    assert_eq!(balances, BTreeMap::from([(1, 284)]));
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

#[test]
fn ledger_and_bill_trends_match_on_leap_day_gaps_and_account_order() {
    let accounts = [11, 2, 3].map(|id| StatisticsAccountInput {
        id,
        initial_balance_cents: if id == 11 { 1_200 } else { 0 },
        ..Default::default()
    });
    let history = BTreeMap::from([(11, -150), (2, 160)]);
    let start = day("2024-02-28");
    let leap = day("2024-02-29");
    let end = day("2024-03-01");
    let bills = [
        StatisticsBillInput {
            date: "2024-03-01 02:03:04".into(),
            ..transfer(2, 11, 120, 113)
        },
        StatisticsBillInput {
            date: "2024-02-29 08:30:00".into(),
            ..transfer(11, 2, 100, 90)
        },
        StatisticsBillInput {
            date: "2024-02-29T22:33:44".into(),
            ..transfer(11, 2, 30, 0)
        },
        // An invalid type outside the window or on a malformed date must not be applied.
        StatisticsBillInput {
            date: "2024-02-27".into(),
            ..Default::default()
        },
        StatisticsBillInput {
            date: "2024-02-30".into(),
            ..Default::default()
        },
        StatisticsBillInput {
            date: "短".into(),
            ..Default::default()
        },
    ];
    let to_ledger = |bill: &StatisticsBillInput| LedgerBalanceInput {
        transaction_type: TransactionType::Transfer,
        amount: Money::from_cents(bill.amount_cents),
        destination_amount: bill.destination_amount_cents.map(Money::from_cents),
        source_account_id: bill.source_account_id,
        destination_account_id: bill.destination_account_id,
    };
    let by_day = BTreeMap::from([
        (leap, vec![to_ledger(&bills[1]), to_ledger(&bills[2])]),
        (end, vec![to_ledger(&bills[0])]),
    ]);
    let days = build_asset_trends_from_ledger(&by_day, &accounts, &history, start, end).unwrap();
    assert_eq!(
        days,
        build_asset_trends(&bills, &accounts, &history, start, end).unwrap()
    );
    assert_eq!(days.len(), 3);
    assert_eq!(days[0].items[0].account_opening_balance_cents, 1_050);
    assert_eq!(days[0].items[0].account_closing_balance_cents, 1_050);
    assert_eq!(days[1].items[0].account_closing_balance_cents, 920);
    assert_eq!(days[1].items[1].account_closing_balance_cents, 250);
    assert_eq!(days[2].items[0].account_closing_balance_cents, 1_033);
    assert_eq!(days[2].items[1].account_closing_balance_cents, 130);
    assert_eq!(
        build_asset_trend_legend(&accounts, &days)
            .into_iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        ["11", "2"]
    );
}

#[test]
fn ledger_trends_check_opening_then_each_bill_in_order() {
    let day = day("2024-03-01");
    let accounts = [StatisticsAccountInput {
        id: 1,
        initial_balance_cents: i64::MAX,
        ..Default::default()
    }];
    let income = LedgerBalanceInput {
        transaction_type: TransactionType::Income,
        amount: Money::from_cents(1),
        destination_amount: None,
        source_account_id: Some(1),
        destination_account_id: None,
    };
    let expense = LedgerBalanceInput {
        transaction_type: TransactionType::Expense,
        ..income
    };
    let mut daily = BTreeMap::from([(day, vec![income, expense])]);
    let opening_error =
        build_asset_trends_from_ledger(&daily, &accounts, &BTreeMap::from([(1, 1)]), day, day)
            .unwrap_err();
    assert_eq!(
        opening_error.message,
        "asset trend opening balance exceeds integer cents range"
    );
    assert!(build_asset_trends_from_ledger(&daily, &accounts, &BTreeMap::new(), day, day).is_err());
    daily.get_mut(&day).unwrap().reverse();
    let days =
        build_asset_trends_from_ledger(&daily, &accounts, &BTreeMap::new(), day, day).unwrap();
    assert_eq!(days[0].items[0].account_closing_balance_cents, i64::MAX);
}

#[test]
fn category_and_monthly_statistics_share_legacy_keys_fallbacks_and_lexical_order() {
    let categories = [(1, "A-B", ""), (10, "A", "B"), (2, "C", "")].map(|(id, main, sub)| {
        StatisticsCategoryInput {
            id,
            main_category: main.into(),
            sub_category: sub.into(),
        }
    });
    let accounts = [10, 2].map(|id| StatisticsAccountInput {
        id,
        name: "重复账户名".into(),
        ..Default::default()
    });
    let bills = [
        ("A-B", "", Some(10), " EXPENSE ", 12),
        ("A", "B", Some(10), "收入", -7),
        ("A", "B", Some(404), " InCoMe ", 5),
        ("C", "", None, " 投资 ", -9),
        ("未匹配", "", None, "transfer", 123),
    ]
    .map(|(main, sub, id, kind, cents)| StatisticsBillInput {
        date: "2024-03-05".into(),
        bill_type: kind.into(),
        main_category: main.into(),
        sub_category: sub.into(),
        source_account_id: id,
        channel: if main == "未匹配" {
            "未知"
        } else {
            "重复账户名"
        }
        .into(),
        destination_account: "其他账户".into(),
        amount_cents: cents,
        ..Default::default()
    });
    let items = build_category_statistics_items(&bills, &categories, &accounts);
    let rows: Vec<_> = items
        .iter()
        .map(|item| {
            (
                item.category_id.as_str(),
                item.account_id.as_str(),
                item.amount_cents,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("0", "0", -123),
            ("10", "10", -5),
            ("10", "2", 5),
            ("2", "2", -9)
        ]
    );

    let StatisticsYearMonthRangeMode::Bounded(range) =
        parse_statistics_year_month_range(Some("202402"), Some("202404")).unwrap()
    else {
        panic!("expected a bounded range")
    };
    let trends = build_category_trend_statistics(&bills, &categories, &accounts, &range);
    assert_eq!(trends.len(), 3);
    assert!(trends[0].items.is_empty());
    assert_eq!(trends[1].items, items);
    assert!(trends[2].items.is_empty());
}

#[test]
fn calendar_and_analyzer_keep_chronology_while_skipping_invalid_dates_only_in_trends() {
    let start = day("2024-02-01");
    let end = day("2024-03-31");
    let bills = [
        ("2024-03-03 03:00", "收入", 17),
        ("2024-02-29 00:01", "支出", -54),
        ("2024-02-29 00:02", "EXPENSE", -31),
        ("2024-02-30 00:03", "Income", 11),
        ("2024-03-03 10:00", " 转账 ", -14),
        ("2024-02-29 00:04", "投资", -3),
    ]
    .map(|(date, kind, amount_cents)| StatisticsBillInput {
        date: date.into(),
        bill_type: kind.into(),
        amount_cents,
        main_category: "分类".into(),
        sub_category: "子类".into(),
        ..Default::default()
    });
    let calendar = build_calendar_events_data(&bills, &[], start, end);
    assert_eq!(calendar.events.len(), 2);
    assert_eq!(calendar.events[0].date, "2024-02-29");
    assert_eq!(calendar.events[0].expense_cents, 85);
    assert_eq!(calendar.events[0].bills[2].amount_cents, -3);
    assert_eq!(calendar.events[1].date, "2024-03-03");
    assert_eq!(calendar.events[1].income_cents, 17);
    assert_eq!(calendar.events[1].transfer_out_cents, 14);

    let period = statistics_analyzer_period_range("year", start);
    let report = build_statistics_analyzer_report("year", &period, &bills, "now");
    assert_eq!(report["total_records"], 6);
    assert_eq!(report["summary"]["total_income_cents"], 28);
    assert_eq!(report["by_type"]["EXPENSE"]["total_cents"], -31);
    assert_eq!(
        report["by_category"]["分类"]["sub_categories"]["子类"]["count"],
        6
    );
    assert_eq!(
        report["trend"],
        json!([
            {"date":"2024-02-29","income_cents":0,"expense_cents":-85,"net_cents":-85},
            {"date":"2024-03-31","income_cents":17,"expense_cents":0,"net_cents":17}
        ])
    );
    let weekly = statistics_analyzer_report_trend(&bills, "quarter");
    assert_eq!(weekly.len(), 1);
    assert_eq!(weekly[0]["date"], "2024-03-03");
    assert_eq!(weekly[0]["net_cents"], -68);
}

#[test]
fn merchant_ranking_groups_blank_names_and_breaks_ties_before_truncation() {
    let bills: Vec<_> = [("Z", -300), ("　", 201), ("A", 300), ("", -100), ("B", 300)]
        .into_iter()
        .map(|(name, amount_cents)| StatisticsBillInput {
            counterparty: name.to_owned(),
            amount_cents,
            ..Default::default()
        })
        .collect();
    let all = build_top_merchants_data(&bills, usize::MAX);
    let order: Vec<_> = all
        .iter()
        .map(|item| (item.name.as_str(), item.amount_cents, item.count))
        .collect();
    assert_eq!(
        order,
        [
            ("未知商家", 301, 2),
            ("A", 300, 1),
            ("B", 300, 1),
            ("Z", 300, 1)
        ]
    );
    for limit in 0..=all.len() {
        assert_eq!(build_top_merchants_data(&bills, limit), &all[..limit]);
    }
    assert!(MerchantTotals::default().into_ranked(0).is_empty());
}

#[test]
fn analyzer_top_entries_preserve_ties_and_exact_type_matching() {
    let bills: Vec<_> = (0..18)
        .map(|i| StatisticsBillInput {
            date: "2024-05-18".into(),
            bill_type: if i == 17 { "expense" } else { "支出" }.into(),
            amount_cents: match i {
                12 => -900,
                14 => 800,
                17 => -2_000,
                _ => -500,
            },
            counterparty: i.to_string(),
            ..Default::default()
        })
        .collect();
    let rows = statistics_analyzer_top_bills(&bills, "支出", 10, true);
    let names: Vec<_> = rows
        .iter()
        .map(|item| item["counterparty"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["12", "14", "0", "1", "2", "3", "4", "5", "6", "7"]);
    assert!(rows.iter().all(|item| item.get("category").is_some()));
    assert!(statistics_analyzer_top_bills(&bills, "支出", 0, false).is_empty());
    let english = statistics_analyzer_top_bills(&bills, "expense", 20, false);
    assert_eq!(english.len(), 1);
    assert_eq!(english[0]["amount_cents"], -2_000);
    assert!(english[0].get("category").is_none());
}
