use bill_analyser_core::primitives::Money;
use bill_analyser_core::{
    find_cross_batch_transfer_pairs, find_database_duplicates,
    find_import_reconciliation_candidates, DedupBill, DeduplicationType,
    ReconciliationCandidateType, SmartDeduplicationEngine,
};
use serde_json::json;
use std::time::{Duration, Instant};

fn money(yuan: &str) -> Money {
    Money::from_yuan_str(yuan).unwrap()
}

fn bill(parser_id: &str, date: &str, amount: &str) -> DedupBill {
    DedupBill {
        date: date.to_string(),
        amount: money(amount),
        transaction_type: if amount.starts_with('-') {
            "支出".to_string()
        } else {
            "收入".to_string()
        },
        source_account_id: (parser_id.bytes().map(u64::from).sum::<u64>() + 1).to_string(),
        transfer_account_currency: Some("CNY".to_string()),
        parser_id: parser_id.to_string(),
        source: parser_id.to_string(),
        counterparty: "测试商户".to_string(),
        payment_method: parser_id.to_string(),
        description: "测试交易".to_string(),
        ..Default::default()
    }
}

const OBSERVED_ORDER_A: &str = "2026010222001001010140469491";
const OBSERVED_ORDER_B: &str = "2026010222001001010140469492";

fn observed(mut bill: DedupBill, number: &str) -> DedupBill {
    bill.observed_alipay_ref =
        bill_analyser_core::AlipayTransactionRef::from_observed_number(number);
    assert!(bill.observed_alipay_ref.is_some());
    bill
}

fn scoped(mut row: DedupBill, number: &str) -> DedupBill {
    row.observed_transaction_ref =
        bill_analyser_core::ScopedTransactionRef::from_observed(&row.parser_id, number);
    assert!(row.observed_transaction_ref.is_some());
    row
}

#[test]
fn scoped_reference_validates_and_never_crosses_the_wire() {
    use bill_analyser_core::ScopedTransactionRef as Ref;
    for invalid in [
        "", " 12345 ", "none", "NULL", "n/a", "------", "00000000", "*#@#@*",
    ] {
        assert!(Ref::from_observed("wechat", invalid).is_none());
    }
    assert!(Ref::from_observed(" ", OBSERVED_ORDER_A).is_none());
    let value = Ref::from_observed(" WeChat ", " wx1234 ").unwrap();
    assert_eq!(value, Ref::from_observed("wechat", "wx1234").unwrap());
    assert!(!value.conflicts_with(Ref::from_observed("icbc", "abc123").unwrap()));
    assert!(value.conflicts_with(Ref::from_observed("wechat", "wx1235").unwrap()));
    assert_eq!(format!("{value:?}"), "ScopedTransactionRef([redacted])");
    let mut forged: DedupBill =
        serde_json::from_value(json!({"observed_transaction_ref":"wx1234"})).unwrap();
    assert!(forged.observed_transaction_ref.is_none());
    forged.observed_transaction_ref = Some(value);
    assert!(serde_json::to_value(forged)
        .unwrap()
        .get("observed_transaction_ref")
        .is_none());
}

#[test]
fn distinct_wechat_receipts_survive_all_destructive_passes() {
    let first = scoped(
        bill("wechat", "2026-01-02 08:00:00", "-30.00"),
        OBSERVED_ORDER_A,
    );
    let second = scoped(first.clone(), OBSERVED_ORDER_B);
    let reimport = SmartDeduplicationEngine.process(vec![first.clone(), first.clone()]);
    assert_eq!(
        reimport.duplicate_groups[0].dedup_type,
        DeduplicationType::Exact
    );
    assert!(reimport.kept_bills[0].observed_transaction_ref.is_none());
    let bank = scoped(
        bill("icbc", "2026-01-02 08:00:03", "-30.00"),
        OBSERVED_ORDER_B,
    );
    let wallet_bank = SmartDeduplicationEngine.process(vec![first.clone(), bank.clone()]);
    assert_eq!(
        wallet_bank.duplicate_groups[0].dedup_type,
        DeduplicationType::PlatformBank
    );
    for extra in [
        vec![],
        vec![bank],
        vec![
            bill("cash", "2026-01-02 08:00:03", "-10.00"),
            bill("cash", "2026-01-02 08:00:04", "-20.00"),
        ],
    ] {
        let mut input = vec![first.clone(), second.clone()];
        input.extend(extra);
        let result = SmartDeduplicationEngine.process(input);
        assert_eq!(result.removed_count, 0);
        assert!(result.split_groups.is_empty());
    }
    let mut later = second.clone();
    later.date = "2026-01-02 08:00:06".into();
    assert!(find_import_reconciliation_candidates(
        std::slice::from_ref(&first),
        std::slice::from_ref(&later)
    )
    .is_empty());
    let bridge = bill("cash", "2026-01-02 08:00:04", "-30.00");
    assert_eq!(
        SmartDeduplicationEngine
            .process(vec![first.clone(), bridge, later.clone()])
            .removed_count,
        0
    );
    // An unreferenced exact winner must inherit the reference before a weaker match.
    let mut winner = first.clone();
    winner.observed_transaction_ref = None;
    later.amount = money("-30.01");
    later.parser_id = "cash".into();
    later.source = "cash".into();
    let result = SmartDeduplicationEngine.process(vec![winner, first.clone(), later]);
    assert_eq!(result.removed_count, 1);
    assert_eq!(
        result.duplicate_groups[0].dedup_type,
        DeduplicationType::Exact
    );
    let mut part = second;
    part.amount = money("-10.00");
    part.source_account_id = bill("cash", &part.date, "-10.00").source_account_id;
    let result = SmartDeduplicationEngine.process(vec![
        first,
        part,
        bill("cash", "2026-01-02 08:00:04", "-20.00"),
    ]);
    assert_eq!(result.removed_count, 0);
}

#[test]
fn registered_platforms_outrank_banks_which_outrank_unknown_sources() {
    for platform in ["wechat", "jd_finance", "meituan"] {
        for bank in [
            "ccb_credit",
            "psbc_credit",
            "spdb_credit",
            "boc_credit",
            "bocom_credit",
            "cmb_debit",
            "boc",
        ] {
            let wallet = bill(platform, "2026-01-02 08:00:00", "-30.00");
            let mut card = bill(bank, &wallet.date, "-30.00");
            let other = bill("unknown", &wallet.date, "-30.00");
            for (low, high) in [(other, card.clone()), (card.clone(), wallet.clone())] {
                let result = SmartDeduplicationEngine.process(vec![low, high]);
                assert_eq!(
                    result.duplicate_groups[0].keep_index, 1,
                    "{platform}/{bank}"
                );
            }
            card.date = "2026-01-02 08:00:05".into();
            let result = SmartDeduplicationEngine.process(vec![card, wallet]);
            assert_eq!(
                result.duplicate_groups[0].dedup_type,
                DeduplicationType::PlatformBank
            );
            assert_eq!(result.kept_bills[0].parser_id, platform);
        }
    }
}

#[test]
fn merchant_conflict_requires_more_than_a_channel_or_payment_method() {
    let mut wallet = merchant_bill("wechat", "2026-01-02 08:00:00", "-30.00", "星巴克");
    wallet.payment_method = "零钱".into();
    for source in ["wechat", "cash", "icbc"] {
        for merchant in ["麦当劳", "财付通-麦当劳"] {
            let mut other = merchant_bill(source, "2026-01-02 08:00:20", "-30.00", merchant);
            other.payment_method = "零钱".into();
            assert!(find_import_reconciliation_candidates(
                std::slice::from_ref(&wallet),
                std::slice::from_ref(&other)
            )
            .is_empty());
            assert_eq!(
                SmartDeduplicationEngine
                    .process(vec![wallet.clone(), other])
                    .removed_count,
                0,
                "{source}/{merchant}"
            );
        }
    }
    for (merchant, description) in [
        ("财付通", ""),
        ("银行消费", ""),
        ("财付通-星巴克", ""),
        ("独立结算公司", "星巴克"),
    ] {
        let mut bank = merchant_bill("icbc", "2026-01-02 08:00:20", "-30.00", merchant);
        bank.description = description.into();
        let result = SmartDeduplicationEngine.process(vec![wallet.clone(), bank]);
        assert_eq!(
            result.duplicate_groups[0].dedup_type,
            DeduplicationType::PlatformBank
        );
    }
    let a = merchant_bill("wechat", "2026-01-02 08:00:00", "-30.00", "");
    for source in ["wechat", "cash"] {
        let mut b = merchant_bill(source, "2026-01-02 08:00:20", "-30.00", "");
        b.payment_method = "wechat".into();
        assert!(find_import_reconciliation_candidates(
            std::slice::from_ref(&a),
            std::slice::from_ref(&b)
        )
        .is_empty());
        assert_eq!(
            SmartDeduplicationEngine
                .process(vec![a.clone(), b])
                .removed_count,
            0,
            "generic method: {source}"
        );
    }
}

#[test]
fn generic_text_matches_do_not_override_specific_conflicts() {
    for (merchant_a, merchant_b, description_a, description_b) in [
        ("星巴克", "瑞幸咖啡", "银行卡消费", "银行卡消费"),
        ("财付通", "财付通", "早餐豆浆", "地铁车票"),
    ] {
        let mut a = merchant_bill("wechat", "2026-01-02 08:00:00", "-30.00", merchant_a);
        let mut b = merchant_bill("wechat", "2026-01-02 08:00:20", "-30.00", merchant_b);
        a.description = description_a.into();
        b.description = description_b.into();
        assert!(find_import_reconciliation_candidates(
            std::slice::from_ref(&a),
            std::slice::from_ref(&b)
        )
        .is_empty());
        assert_eq!(
            SmartDeduplicationEngine.process(vec![a, b]).removed_count,
            0
        );
    }
}

#[test]
fn reconciliation_hash_is_stable_and_ignores_runtime_only_evidence() {
    use bill_analyser_core::build_reconciliation_import_key as key;
    let mut row = merchant_bill("wechat", "2026-01-02 08:00:00", "-30.00", "store");
    row.source_account_id = "42".into();
    assert_eq!(key(&row), "hash:8fbbbd5dc5294efb");
    row = scoped(row, OBSERVED_ORDER_A);
    row.preview_id = Some(" ".into());
    row.session_id = Some(" details ".into());
    assert_eq!(key(&row), "hash:8fbbbd5dc5294efb");
    row.template_id = Some(" 7 ".into());
    assert_eq!(key(&row), "session:details:template:7");
    row.preview_id = Some(" 2 ".into());
    assert_eq!(key(&row), "preview:2");
}

#[test]
fn history_index_retains_input_order_cent_tolerance_and_calendar_day() {
    let current = bill("wechat", "2026-01-02 00:00:00", "-30.00");
    let mut history = [
        bill("abc", "invalid", "-30.00"),
        bill("abc", "2026-01-01 23:59:59", "-30.00"),
        bill("abc", "2026-01-02 00:05:01", "-30.00"),
        bill("abc", "2026-01-02 00:00:30", "-30.01"),
        bill("abc", "2026-01-02 00:00:00", "-30.00"),
        bill("abc", "2026-01-02 00:00:00", "-29.99"),
    ];
    for (i, row) in history.iter_mut().enumerate() {
        row.id = Some(i.to_string());
    }
    let candidates =
        find_import_reconciliation_candidates(std::slice::from_ref(&current), &history);
    assert_eq!(
        candidates
            .iter()
            .map(|c| c.existing_bill_id.as_deref())
            .collect::<Vec<_>>(),
        [Some("3"), Some("4"), Some("5")]
    );
    assert_eq!(
        find_database_duplicates(&mut [current], &history)[0].existing_index,
        3
    );
}

#[test]
fn indexed_history_matches_reversed_daily_rows_without_cross_day_competition() {
    const COUNT: usize = 1000;
    let start = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let mut imports = Vec::with_capacity(COUNT);
    let mut history = Vec::with_capacity(COUNT);
    for i in 0..COUNT {
        let day = start + chrono::Days::new(i as u64);
        imports.push(merchant_bill(
            "wechat",
            &format!("{day} 09:00:00"),
            "-12.50",
            "转账",
        ));
        let mut row = merchant_bill("icbc", &format!("{day} 09:00:01"), "12.51", "转账");
        row.id = Some(i.to_string());
        history.push(row);
    }
    history.reverse();
    let started = Instant::now();
    let candidates = find_import_reconciliation_candidates(&imports, &history);
    let duplicates = find_database_duplicates(&mut imports.clone(), &history);
    let transfers = find_cross_batch_transfer_pairs(&mut imports.clone(), &history);
    assert_eq!(
        (candidates.len(), duplicates.len(), transfers.len()),
        (COUNT, COUNT, COUNT)
    );
    for i in 0..COUNT {
        let expected = COUNT - 1 - i;
        assert_eq!(candidates[i].existing_bill_id, history[expected].id);
        assert_eq!(
            candidates[i].candidate_type,
            ReconciliationCandidateType::Transfer
        );
        assert_eq!(
            (duplicates[i].imported_index, duplicates[i].existing_index),
            (i, expected)
        );
        assert_eq!(
            (transfers[i].imported_index, transfers[i].existing_index),
            (i, expected)
        );
    }
    // One current counterpart competes with the last historical row only.
    imports.push(merchant_bill(
        "abc",
        &format!("{start} 09:00:02"),
        "12.50",
        "转账",
    ));
    let result = SmartDeduplicationEngine.process_with_history(imports, &history);
    assert!(result.transfer_pairs.is_empty());
    assert_eq!(result.kept_bills.len(), COUNT + 1);
    assert!(result.kept_bills[0].transfer_review_reason.is_some());
    assert!(result.kept_bills[1..COUNT]
        .iter()
        .all(|row| row.transfer_review_reason.is_none()));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "indexed history took {:?}",
        started.elapsed()
    );
}

#[test]
fn specific_payment_match_survives_without_merchant_but_generic_methods_do_not() {
    let mut left = merchant_bill("wechat", "2026-01-02 08:00:00", "-30.00", "");
    left.payment_method = "零钱".into();
    for (method, count) in [("wechat", 0), ("其他卡号", 0), ("零钱", 1)] {
        let mut right = merchant_bill("cash", "2026-01-02 08:00:05", "-30.01", "");
        right.payment_method = method.into();
        assert_eq!(
            find_import_reconciliation_candidates(
                std::slice::from_ref(&left),
                std::slice::from_ref(&right)
            )
            .len(),
            count
        );
        assert_eq!(
            SmartDeduplicationEngine
                .process(vec![left.clone(), right])
                .removed_count,
            count
        );
    }
}

#[test]
fn similar_payment_match_does_not_override_conflicting_descriptions() {
    let mut left = merchant_bill("wechat", "2026-01-02 08:00:00", "-30.00", "");
    let mut right = merchant_bill("cash", "2026-01-02 08:00:05", "-30.01", "");
    left.payment_method = "零钱".into();
    right.payment_method = "零钱".into();
    left.description = "早餐豆浆".into();
    right.description = "地铁车票".into();

    let result = SmartDeduplicationEngine.process(vec![left, right]);
    assert_eq!(result.removed_count, 0);
}

#[test]
fn observed_alipay_reference_is_bounded_private_runtime_evidence() {
    use bill_analyser_core::AlipayTransactionRef;
    for invalid in [
        "",
        "not-a-number",
        "202601022200100101014046949x",
        "00000000000000000000",
    ] {
        assert!(AlipayTransactionRef::from_observed_number(invalid).is_none());
    }
    let r = AlipayTransactionRef::from_observed_number(OBSERVED_ORDER_A).unwrap();
    assert_eq!(format!("{r:?}"), "AlipayTransactionRef([redacted])");
    let mut row: DedupBill =
        serde_json::from_value(json!({"observed_alipay_ref":OBSERVED_ORDER_A})).unwrap();
    assert!(row.observed_alipay_ref.is_none());
    row.observed_alipay_ref = Some(r);
    let wire = serde_json::to_value(row).unwrap();
    assert!(wire.get("observed_alipay_ref").is_none());
}

#[test]
fn exact_conflicting_receipts_survive_platform_bank_and_split_reconsideration() {
    let first = observed(
        bill("alipay", "2026-01-02 08:00:00", "-30.00"),
        OBSERVED_ORDER_A,
    );
    let second = observed(first.clone(), OBSERVED_ORDER_B);
    let bank = bill("abc", "2026-01-02 08:00:05", "-30.00");
    let result = SmartDeduplicationEngine.process(vec![first.clone(), second, bank]);
    assert_eq!(result.kept_bills.len(), 3);
    assert!(result.duplicate_groups.is_empty());
    let same_identity = SmartDeduplicationEngine.process(vec![first.clone(), first]);
    assert_eq!(
        same_identity.duplicate_groups[0].dedup_type,
        DeduplicationType::Exact
    );
    assert!(same_identity.kept_bills[0].observed_alipay_ref.is_none());

    let first = observed(
        bill("alipay", "2026-01-02 08:00:00", "-30.00"),
        OBSERVED_ORDER_A,
    );
    let second = observed(first.clone(), OBSERVED_ORDER_B);
    let part_a = bill("cash", "2026-01-02 08:00:03", "-10.00");
    let part_b = bill("cash", "2026-01-02 08:00:06", "-20.00");
    let result = SmartDeduplicationEngine.process(vec![first, second, part_a, part_b]);
    assert_eq!(result.kept_bills.len(), 4);
    assert!(result.split_groups.is_empty());
}

#[test]
fn same_batch_component_does_not_join_distinct_receipts_through_missing_evidence() {
    let first = observed(
        bill("alipay", "2026-01-02 08:00:00", "-30.00"),
        OBSERVED_ORDER_A,
    );
    let middle = bill("cash", "2026-01-02 08:00:05", "-30.00");
    let last = observed(
        bill("alipay", "2026-01-02 08:00:10", "-30.00"),
        OBSERVED_ORDER_B,
    );
    let result = SmartDeduplicationEngine.process(vec![first, middle, last]);
    assert_eq!(result.kept_bills.len(), 3);
    assert!(result.duplicate_groups.is_empty());
}

fn assert_generic_bridge_keeps_three_rows(texts: [(&str, &str); 3]) {
    let rows = ["08:00:00", "08:00:05", "08:00:10"]
        .into_iter()
        .zip(texts)
        .map(|(time, (merchant, description))| {
            let date = format!("2026-01-02 {time}");
            let mut row = merchant_bill("wechat", &date, "-30.00", merchant);
            row.description = description.into();
            row
        })
        .collect();
    let result = SmartDeduplicationEngine.process(rows);
    assert_eq!(result.kept_bills.len(), 3);
    assert!(result.duplicate_groups.is_empty());
}

#[test]
fn same_batch_generic_merchant_bridge_does_not_join_distinct_merchants() {
    assert_generic_bridge_keeps_three_rows([
        ("星巴克", "银行卡消费"),
        ("财付通", "银行卡消费"),
        ("瑞幸咖啡", "银行卡消费"),
    ]);
}

#[test]
fn same_batch_generic_description_bridge_does_not_join_distinct_descriptions() {
    assert_generic_bridge_keeps_three_rows([
        ("财付通", "拿铁"),
        ("财付通", "银行卡消费"),
        ("财付通", "汉堡"),
    ]);
}

#[test]
fn reference_survives_compatible_merges_and_vetoes_later_weak_candidates() {
    // Exact dedup keeps WeChat over Alipay. The kept representative must inherit the proof.
    let first = observed(
        bill("alipay", "2026-01-02 08:00:00", "-30.00"),
        OBSERVED_ORDER_A,
    );
    let wallet = bill("wechat", "2026-01-02 08:00:00", "-30.00");
    let third = observed(
        bill("alipay", "2026-01-02 08:00:04", "-30.01"),
        OBSERVED_ORDER_B,
    );
    let result = SmartDeduplicationEngine.process(vec![first, wallet, third]);
    assert_eq!(result.duplicate_groups.len(), 1);
    assert_eq!(
        result.duplicate_groups[0].dedup_type,
        DeduplicationType::Exact
    );
    assert_eq!(result.kept_bills.len(), 2);

    let bank = observed(
        bill("abc", "2026-01-02 08:01:00", "-30.00"),
        OBSERVED_ORDER_A,
    );
    let wallet = observed(
        bill("alipay", "2026-01-02 08:01:03", "-30.00"),
        OBSERVED_ORDER_B,
    );
    assert_eq!(
        SmartDeduplicationEngine
            .process(vec![bank, wallet])
            .kept_bills
            .len(),
        2
    );

    let total = observed(
        bill("cash", "2026-01-02 08:02:00", "-30.00"),
        OBSERVED_ORDER_A,
    );
    let part_a = observed(
        bill("alipay", "2026-01-02 08:02:03", "-10.00"),
        OBSERVED_ORDER_B,
    );
    let part_b = bill("alipay", "2026-01-02 08:02:06", "-20.00");
    assert_eq!(
        SmartDeduplicationEngine
            .process(vec![total, part_a, part_b])
            .kept_bills
            .len(),
        3
    );
}

#[test]
fn a_contradicting_split_part_is_not_reconsidered_as_a_total() {
    let first = observed(
        bill("alipay", "2026-01-02 08:00:00", "-30.00"),
        OBSERVED_ORDER_A,
    );
    let earlier = observed(
        bill("alipay", "2026-01-02 08:00:01", "-20.00"),
        OBSERVED_ORDER_B,
    );
    let inherited = bill("wechat", "2026-01-02 08:00:01", "-20.00");
    let part = bill("wechat", "2026-01-02 08:00:02", "-10.00");
    let cash_a = bill("cash", "2026-01-02 08:00:03", "-12.00");
    let cash_b = bill("cash", "2026-01-02 08:00:04", "-8.00");
    let result =
        SmartDeduplicationEngine.process(vec![first, earlier, inherited, part, cash_a, cash_b]);
    assert_eq!(result.duplicate_groups.len(), 1); // Only the compatible exact pair.
    assert!(result.split_groups.is_empty());
    assert_eq!(result.kept_bills.len(), 5);
}

#[test]
fn date_only_observations_never_fold_in_same_batch_but_real_midnight_does() {
    let explicit_midnight = bill("alipay", "2026-01-02 00:00:00", "-18.60");
    let real_bank = bill("icbc", "2026-01-02 00:00:00", "-18.60");
    let mut statement_day = real_bank.clone();
    statement_day.observed_date_only = true;
    let mut raw_day = real_bank.clone();
    raw_day.date = "2026-01-02".to_string();
    let result = SmartDeduplicationEngine.process(vec![
        explicit_midnight.clone(),
        real_bank,
        statement_day.clone(),
        raw_day,
    ]);
    assert_eq!(result.kept_bills.len(), 3);
    assert_eq!(result.duplicate_groups.len(), 1);
    assert_eq!(result.duplicate_groups[0].remove_indices, [1]);
    assert_eq!(
        result
            .kept_bills
            .iter()
            .filter(|row| row.observed_date_only)
            .count(),
        1
    );

    // History matching is a separate policy and retains its existing contract.
    let mut for_db = vec![statement_day];
    assert_eq!(
        find_database_duplicates(&mut for_db, std::slice::from_ref(&explicit_midnight)).len(),
        1
    );
}

#[test]
fn date_only_rows_do_not_create_alternative_split_or_platform_merges() {
    let mut total = bill("wechat", "2026-01-02 00:00:00", "-30.00");
    total.observed_date_only = true;
    let first = bill("alipay", "2026-01-02 00:00:06", "-10.00");
    let second = bill("alipay", "2026-01-02 00:00:09", "-20.00");
    let result = SmartDeduplicationEngine.process(vec![total.clone(), first, second]);
    assert!(result.split_groups.is_empty());
    assert_eq!(result.kept_bills.len(), 3);

    let mut bank_without_clock = bill("icbc", "2026-01-02 00:00:00", "-20.00");
    bank_without_clock.observed_date_only = true;
    let timed_bank = bill("abc", "2026-01-02 00:00:10", "-20.00");
    let timed_wallet = bill("alipay", "2026-01-02 00:00:20", "-20.00");
    let result =
        SmartDeduplicationEngine.process(vec![bank_without_clock, timed_bank, timed_wallet]);
    assert_eq!(result.kept_bills.len(), 3);
}

fn exact_identity_bill(
    parser: &str,
    date: &str,
    amount: &str,
    counterparty: &str,
    description: &str,
) -> DedupBill {
    let mut row = bill(parser, date, amount);
    row.counterparty = counterparty.into();
    row.description = description.into();
    row
}

#[test]
fn exact_identity_does_not_cross_text_field_boundaries() {
    for ((counterparty, description), (other_counterparty, other_description)) in [
        (("甲|乙", "丙"), ("甲", "乙|丙")),
        (("", "|甲"), ("|", "甲")),
    ] {
        let first = exact_identity_bill(
            "wechat",
            "2026-01-02 08:00:00",
            "-18.60",
            counterparty,
            description,
        );
        let second = exact_identity_bill(
            "alipay",
            "2026-01-02 08:00:00",
            "-18.60",
            other_counterparty,
            other_description,
        );
        for rows in [vec![first.clone(), second.clone()], vec![second, first]] {
            let result = SmartDeduplicationEngine.process(rows);
            // These texts are still compatible under the weaker same-batch rule.
            // This contract is about exact identity, not a blanket merge veto.
            assert_eq!(result.duplicate_groups.len(), 1);
            assert_eq!(
                result.duplicate_groups[0].dedup_type,
                DeduplicationType::SameBatch
            );
        }
    }
}

#[test]
fn exact_identity_keeps_only_the_identical_pipe_rows_in_the_exact_group() {
    let rows = [
        exact_identity_bill("wechat", "2026-01-02 08:00:00", "-18.60", "甲|乙", "丙"),
        exact_identity_bill("alipay", "2026-01-02 08:00:00", "-18.60", "甲|乙", "丙"),
        exact_identity_bill("qq", "2026-01-02 08:00:00", "-18.60", "甲", "乙|丙"),
    ];
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let group_result =
            SmartDeduplicationEngine.process(order.map(|index| rows[index].clone()).to_vec());
        let exact = group_result
            .duplicate_groups
            .iter()
            .filter(|group| group.dedup_type == DeduplicationType::Exact)
            .collect::<Vec<_>>();
        assert_eq!(exact.len(), 1, "input order {order:?}");
        let kept = order.iter().position(|&index| index == 0).unwrap();
        let removed = order.iter().position(|&index| index == 1).unwrap();
        assert_eq!(exact[0].keep_index, kept);
        assert_eq!(exact[0].remove_indices, [removed]);
        let mut members = exact[0].bill_indices.clone();
        members.sort_unstable();
        let mut expected = [kept, removed];
        expected.sort_unstable();
        assert_eq!(members, expected);
    }
}

#[test]
fn exact_identity_preserves_raw_date_text_and_signed_minor_units() {
    let first = exact_identity_bill("wechat", "2026-01-02 08:00:00", "-18.60", "甲|乙", "丙|丁");
    let same = exact_identity_bill("alipay", "2026-01-02 08:00:00", "-18.6", "甲|乙", "丙|丁");
    let result = SmartDeduplicationEngine.process(vec![first.clone(), same]);
    assert_eq!(result.duplicate_groups.len(), 1);
    assert_eq!(
        result.duplicate_groups[0].dedup_type,
        DeduplicationType::Exact
    );
    assert_eq!(result.kept_bills[0].amount.to_cents(), -1860);

    for (date, amount) in [
        ("2026-01-02T08:00:00", "-18.60"),
        ("2026-01-02 08:00:00", "-18.61"),
        ("2026-01-02 08:00:00", "18.60"),
    ] {
        let different = exact_identity_bill("alipay", date, amount, "甲|乙", "丙|丁");
        let result = SmartDeduplicationEngine.process(vec![first.clone(), different]);
        assert!(
            result
                .duplicate_groups
                .iter()
                .all(|group| group.dedup_type != DeduplicationType::Exact),
            "{date} {amount}"
        );
    }
}

#[test]
fn exact_duplicates_keep_highest_source_priority() {
    let mut wechat = bill("wechat", "2026-01-02 08:00:00", "-18.60");
    let mut icbc = bill("icbc", "2026-01-02 08:00:00", "-18.60");
    wechat.counterparty = "早餐店".to_string();
    icbc.counterparty = "早餐店".to_string();
    wechat.description = "早餐".to_string();
    icbc.description = "早餐".to_string();
    wechat.parser_tags = vec!["parser:wechat".into(), "account:shared".into()];
    icbc.parser_tags = vec!["parser:icbc".into(), "account:shared".into()];

    let result = SmartDeduplicationEngine.process(vec![icbc, wechat]);

    assert_eq!(result.original_count, 2);
    assert_eq!(result.removed_count, 1);
    assert_eq!(
        result.duplicate_groups[0].dedup_type,
        DeduplicationType::Exact
    );
    assert_eq!(result.duplicate_groups[0].keep_index, 1);
    assert_eq!(result.kept_bills[0].parser_id, "wechat");
    assert_eq!(
        result.kept_bills[0].parser_tags,
        vec!["parser:wechat", "account:shared", "parser:icbc"]
    );
}

#[test]
fn platform_bank_duplicate_keeps_platform_but_transfer_intent_pairs_transfer() {
    let mut platform = bill("alipay", "2026-01-02 08:00:00", "-20.00");
    let mut bank = bill("abc", "2026-01-02 08:00:20", "-20.00");
    platform.counterparty = "便利店".to_string();
    bank.counterparty = "便利店".to_string();
    platform.parser_tags = vec!["parser:alipay".into(), "account:shared".into()];
    bank.parser_tags = vec!["parser:abc".into(), "account:shared".into()];

    let result = SmartDeduplicationEngine.process(vec![platform, bank]);

    assert_eq!(result.removed_count, 1);
    assert_eq!(
        result.duplicate_groups[0].dedup_type,
        DeduplicationType::PlatformBank
    );
    assert_eq!(result.kept_bills[0].parser_id, "alipay");
    assert_eq!(
        result.kept_bills[0].dedup_type.as_deref(),
        Some("platform_bank")
    );

    assert_eq!(result.duplicate_groups[0].keep_index, 0);
    assert_eq!(result.duplicate_groups[0].remove_indices, vec![1]);
    assert_eq!(
        result.kept_bills[0].parser_tags,
        vec!["parser:alipay", "account:shared", "parser:abc"]
    );

    let mut outgoing = bill("wechat", "2026-01-02 09:00:00", "-100.00");
    let mut incoming = bill("icbc", "2026-01-02 09:00:10", "100.00");
    outgoing.description = "转账到银行卡".to_string();
    incoming.description = "银行卡转入".to_string();

    let transfer_result = SmartDeduplicationEngine.process(vec![outgoing, incoming]);

    assert!(transfer_result.duplicate_groups.is_empty());
    assert_eq!(transfer_result.transfer_pairs.len(), 1);
    assert_eq!(transfer_result.kept_bills[0].transaction_type, "转账");
    assert_eq!(
        transfer_result.kept_bills[0].dedup_type.as_deref(),
        Some("transfer")
    );
    assert_eq!(
        transfer_result.kept_bills[0].transfer_pair_order.as_deref(),
        Some("outgoing_first")
    );
    assert_eq!(transfer_result.kept_bills[0].destination_parser_id, "icbc");
    assert_eq!(transfer_result.kept_bills[0].transfer_pair_sources.len(), 2);
    assert_eq!(
        transfer_result.kept_bills[0].transfer_pair_sources[0].description,
        "转账到银行卡"
    );
    assert_eq!(
        transfer_result.kept_bills[0].transfer_pair_sources[1].description,
        "银行卡转入"
    );
    assert!(transfer_result.kept_bills[0]
        .counterparty
        .contains("测试商户"));
    assert!(transfer_result.kept_bills[0]
        .payment_method
        .contains("wechat"));
    assert!(transfer_result.kept_bills[0]
        .payment_method
        .contains("icbc"));
}

fn merchant_bill(parser_id: &str, date: &str, amount: &str, merchant: &str) -> DedupBill {
    let mut row = bill(parser_id, date, amount);
    row.counterparty = merchant.to_string();
    row.description.clear();
    row
}

fn assert_platform_bank_ambiguity_keeps_rows_in_any_order(ambiguous: [DedupBill; 3]) {
    let unique_wallet = merchant_bill("qq", "2026-01-02 11:00:00", "-8.80", "远山书店");
    let unique_bank = merchant_bill("cib", "2026-01-02 11:00:30", "-8.81", "银行消费");

    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut rows = order.map(|index| ambiguous[index].clone()).to_vec();
        let unique_bank_index = 1;
        rows.insert(unique_bank_index, unique_bank.clone());
        let unique_wallet_index = rows.len();
        rows.push(unique_wallet.clone());
        let result = SmartDeduplicationEngine.process(rows);

        assert_eq!(result.removed_count, 1, "ambiguous row order: {order:?}");
        assert_eq!(result.duplicate_groups.len(), 1);
        let group = &result.duplicate_groups[0];
        assert_eq!(group.dedup_type, DeduplicationType::PlatformBank);
        assert_eq!(group.keep_index, unique_wallet_index);
        assert_eq!(group.remove_indices, vec![unique_bank_index]);
        let expected: Vec<_> = order
            .iter()
            .map(|&index| ambiguous[index].parser_id.as_str())
            .chain(["qq"])
            .collect();
        let actual: Vec<_> = result
            .kept_bills
            .iter()
            .map(|row| row.parser_id.as_str())
            .collect();
        assert_eq!(actual, expected);
    }
}

#[test]
fn one_wallet_and_two_banks_keep_both_bank_candidates_from_same_batch_fallback() {
    let wallet = merchant_bill("wechat", "2026-01-02 08:00:00", "-18.60", "云桥咖啡");
    let bank_a = merchant_bill("icbc", "2026-01-02 08:00:10", "-18.60", "云桥咖啡南店");
    let bank_b = merchant_bill("abc", "2026-01-02 08:00:20", "-18.60", "云桥咖啡北店");

    // The two bank leaves would fold via same_batch without the competing wallet.
    let banks_only = SmartDeduplicationEngine.process(vec![bank_a.clone(), bank_b.clone()]);
    assert_eq!(
        banks_only.duplicate_groups[0].dedup_type,
        DeduplicationType::SameBatch
    );

    assert_platform_bank_ambiguity_keeps_rows_in_any_order([wallet, bank_a, bank_b]);
}

#[test]
fn two_wallets_and_one_bank_keep_both_wallet_candidates_from_similar_fallback() {
    let wallet_a = merchant_bill("wechat", "2026-01-02 08:00:00", "-22.00", "星湾咖啡南店");
    let wallet_b = merchant_bill("alipay", "2026-01-02 08:00:10", "-22.01", "星湾咖啡北店");
    let bank = merchant_bill("icbc", "2026-01-02 08:00:20", "-22.00", "青松书局");

    // The wallet leaves differ by one cent, so they bypass same_batch but match via similar.
    let wallets_only = SmartDeduplicationEngine.process(vec![wallet_a.clone(), wallet_b.clone()]);
    assert_eq!(
        wallets_only.duplicate_groups[0].dedup_type,
        DeduplicationType::Similar
    );

    assert_platform_bank_ambiguity_keeps_rows_in_any_order([wallet_a, wallet_b, bank]);
}

#[test]
fn platform_bank_ambiguity_excludes_both_split_roles() {
    let total = bill("wechat", "2026-01-03 18:00:00", "-30.00");
    let part_a = bill("alipay", "2026-01-03 18:00:05", "-10.00");
    let part_b = bill("alipay", "2026-01-03 18:00:10", "-20.00");
    let split_rows = vec![total, part_a, part_b];
    let before = SmartDeduplicationEngine.process(split_rows.clone());
    assert_eq!(before.split_groups.len(), 1);

    // Competing banks protect either the total or one part, so neither split is allowed.
    for ambiguous_amount in ["-30.00", "-10.00"] {
        let mut rows = split_rows.clone();
        rows.push(bill("icbc", "2026-01-03 18:00:15", ambiguous_amount));
        rows.push(bill("abc", "2026-01-03 18:00:20", ambiguous_amount));
        let result = SmartDeduplicationEngine.process(rows);

        assert!(result.duplicate_groups.is_empty(), "{ambiguous_amount}");
        assert!(result.split_groups.is_empty(), "{ambiguous_amount}");
        assert_eq!(result.kept_bills.len(), 5, "{ambiguous_amount}");
    }
}

#[test]
fn exact_pass_collapses_duplicate_bank_observations_before_platform_degree_is_counted() {
    let wallet = bill("alipay", "2026-01-03 16:00:00", "-18.60");
    let bank = bill("abc", "2026-01-03 16:00:04", "-18.60");
    let result = SmartDeduplicationEngine.process(vec![bank.clone(), wallet, bank]);
    let kinds = result
        .duplicate_groups
        .iter()
        .map(|group| group.dedup_type)
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [DeduplicationType::Exact, DeduplicationType::PlatformBank]
    );
    assert_eq!(result.kept_bills.len(), 1);
    assert_eq!(result.kept_bills[0].parser_id, "alipay");
}

#[test]
fn losing_weak_platform_candidates_does_not_cancel_a_separate_trusted_transfer() {
    let wallet = bill("wechat", "2026-01-03 16:00:00", "-18.60");
    let mut bank_a = bill("icbc", "2026-01-03 16:00:04", "-18.60");
    let mut bank_b = bill("abc", "2026-01-03 16:00:05", "-18.60");
    bank_a.transfer_account_currency = None;
    bank_b.transfer_account_currency = None;
    let incoming = bill("ccb", "2026-01-03 16:00:07", "18.60");
    let result = SmartDeduplicationEngine.process(vec![wallet, bank_a, bank_b, incoming]);
    assert!(result.duplicate_groups.is_empty());
    assert_eq!(result.transfer_pairs.len(), 1);
    assert_eq!(result.kept_bills.len(), 3);
    assert_eq!(result.kept_bills[0].destination_parser_id, "ccb");
    assert_eq!(result.kept_bills[1].transaction_type, "支出");
    assert_eq!(result.kept_bills[2].transaction_type, "支出");
}

#[test]
fn same_batch_duplicate_group_merges_three_rows_with_bank_base() {
    let mut wallet = bill("cash", "2026-01-02 08:00:00", "-18.60");
    let mut bank = bill("icbc", "2026-01-02 08:00:15", "-18.60");
    let mut other_bank = bill("abc", "2026-01-02 08:00:25", "-18.60");
    wallet.counterparty = "早餐店".to_string();
    bank.counterparty = "早餐店收款".to_string();
    other_bank.counterparty = "早餐店".to_string();
    wallet.description = "豆浆".to_string();
    bank.description = "银行卡消费".to_string();
    other_bank.description = "豆浆".to_string();
    wallet.template_id = Some("tpl-wallet".to_string());
    bank.template_id = Some("tpl-bank".to_string());
    other_bank.template_id = Some("tpl-other-bank".to_string());
    wallet.parser_tags = vec!["parser:cash".into(), "account:shared".into()];
    bank.parser_tags = vec!["parser:icbc".into(), "account:shared".into()];
    other_bank.parser_tags = vec!["parser:abc".into(), "account:shared".into()];

    let result = SmartDeduplicationEngine.process(vec![wallet, bank, other_bank]);

    assert_eq!(result.original_count, 3);
    assert_eq!(result.removed_count, 2);
    assert_eq!(result.duplicate_groups.len(), 1);
    assert_eq!(
        result.duplicate_groups[0].dedup_type,
        DeduplicationType::SameBatch
    );
    assert_eq!(result.duplicate_groups[0].keep_index, 1);
    assert_eq!(result.duplicate_groups[0].bill_indices, vec![1, 2, 0]);
    assert_eq!(result.duplicate_groups[0].remove_indices, vec![2, 0]);
    assert_eq!(result.kept_bills.len(), 1);
    assert_eq!(result.kept_bills[0].parser_id, "icbc");
    assert_eq!(
        result.kept_bills[0].dedup_type.as_deref(),
        Some("same_batch")
    );
    assert_eq!(
        result.kept_bills[0].dedup_source_ids(),
        vec![
            "tpl-bank".to_string(),
            "tpl-other-bank".to_string(),
            "tpl-wallet".to_string()
        ]
    );
    let kept = &result.kept_bills[0];
    assert_eq!(kept.date, "2026-01-02 08:00:15");
    assert_eq!(kept.amount.to_cents(), -1860);
    assert_eq!(kept.template_id.as_deref(), Some("tpl-bank"));
    assert_eq!(kept.counterparty, "早餐店收款");
    assert_eq!(kept.description, "银行卡消费 | 豆浆");
    assert_eq!(kept.payment_method, "icbc | abc | cash");
    assert_eq!(
        kept.merged_template_ids,
        vec!["tpl-other-bank", "tpl-wallet"]
    );
    assert_eq!(
        kept.parser_tags,
        vec!["parser:icbc", "account:shared", "parser:abc", "parser:cash"]
    );
    assert_eq!(kept.merged_from.len(), 2);
    assert_eq!(kept.merged_from[0].source, "abc");
    assert_eq!(kept.merged_from[0].date, "2026-01-02 08:00:25");
    assert_eq!(kept.merged_from[0].amount.as_deref(), Some("-18.60"));
    assert_eq!(
        kept.merged_from[0].template_id.as_deref(),
        Some("tpl-other-bank")
    );
    assert_eq!(kept.merged_from[1].source, "cash");
    assert_eq!(kept.merged_from[1].date, "2026-01-02 08:00:00");
    assert_eq!(kept.merged_from[1].amount.as_deref(), Some("-18.60"));
    assert_eq!(
        kept.merged_from[1].template_id.as_deref(),
        Some("tpl-wallet")
    );
}

#[test]
fn same_batch_duplicate_requires_text_evidence_before_merging_amount_time_matches() {
    let mut alipay = bill("alipay", "2026-01-02 08:00:00", "-18.60");
    let mut wechat = bill("wechat", "2026-01-02 08:00:15", "-18.60");
    alipay.counterparty = "早餐店".to_string();
    alipay.description = "豆浆".to_string();
    wechat.counterparty = "书店".to_string();
    wechat.description = "杂志".to_string();
    alipay.template_id = Some("tpl-alipay".to_string());
    wechat.template_id = Some("tpl-wechat".to_string());

    let result = SmartDeduplicationEngine.process(vec![alipay, wechat]);

    assert_eq!(result.original_count, 2);
    assert_eq!(result.removed_count, 0);
    assert!(result
        .duplicate_groups
        .iter()
        .all(|group| group.dedup_type != DeduplicationType::SameBatch));
    assert_eq!(result.kept_bills.len(), 2);
}

#[test]
fn similar_duplicates_and_split_groups_preserve_current_contract_edges() {
    let mut wechat = bill("wechat", "2026-01-03 10:00:00", "-8.80");
    let mut alipay = bill("alipay", "2026-01-03 10:00:20", "-8.81");
    wechat.counterparty = "咖啡店".to_string();
    alipay.counterparty = "咖啡店".to_string();
    wechat.template_id = Some("tpl-wechat".to_string());
    alipay.template_id = Some("tpl-alipay".to_string());

    wechat.parser_tags = vec!["parser:wechat".into(), "account:wallet".into()];
    alipay.parser_tags = vec!["parser:alipay".into(), "account:other".into()];

    let similar_result = SmartDeduplicationEngine.process(vec![wechat, alipay]);

    assert_eq!(similar_result.removed_count, 1);
    assert_eq!(
        similar_result.duplicate_groups[0].dedup_type,
        DeduplicationType::Similar
    );
    assert_eq!(
        similar_result.kept_bills[0].dedup_type.as_deref(),
        Some("similar")
    );
    assert_eq!(
        similar_result.kept_bills[0].dedup_source_ids(),
        vec!["tpl-wechat".to_string(), "tpl-alipay".to_string()]
    );
    assert_eq!(similar_result.duplicate_groups[0].keep_index, 0);
    assert_eq!(similar_result.duplicate_groups[0].remove_indices, vec![1]);
    assert_eq!(similar_result.kept_bills[0].parser_id, "wechat");
    assert_eq!(
        similar_result.kept_bills[0].parser_tags,
        vec!["parser:wechat", "account:wallet"]
    );

    let total = DedupBill {
        source_account_id: "bank-total".to_string(),
        parser_id: "icbc".to_string(),
        source: "icbc".to_string(),
        counterparty: "合并商户".to_string(),
        description: "总账单".to_string(),
        ..bill("", "2026-01-03 18:00:00", "-30.00")
    };
    let split_a = DedupBill {
        source_account_id: "wallet-splits".to_string(),
        parser_id: "wechat".to_string(),
        source: "wechat".to_string(),
        description: "分账 A".to_string(),
        ..bill("", "2026-01-03 18:00:05", "-10.00")
    };
    let split_b = DedupBill {
        source_account_id: "wallet-splits".to_string(),
        parser_id: "wechat".to_string(),
        source: "wechat".to_string(),
        description: "分账 B".to_string(),
        ..bill("", "2026-01-03 18:00:10", "-20.00")
    };

    let split_result = SmartDeduplicationEngine.process(vec![total, split_a, split_b]);

    assert_eq!(split_result.split_groups.len(), 1);
    assert_eq!(split_result.split_groups[0].total_index, 0);
    assert_eq!(split_result.split_groups[0].split_indices, vec![1, 2]);
    assert_eq!(
        serde_json::to_value(&split_result.split_groups[0]).unwrap()["total_amount"],
        -30.0
    );
    assert_eq!(split_result.kept_bills.len(), 2);
    assert!(split_result
        .kept_bills
        .iter()
        .all(|item| item.dedup_type.as_deref() == Some("split")));
}

#[test]
fn split_groups_keep_input_priority_across_neighboring_time_buckets() {
    // 12:00:00 is the last second of a 31-second bucket. Both sources
    // qualify, but the first source in the file is in the later bucket.
    let row = |source: &str, time: &str, amount: &str| DedupBill {
        source_account_id: source.into(),
        ..bill("cash", &format!("2026-02-01 {time}"), amount)
    };
    let result = SmartDeduplicationEngine.process(vec![
        row("total", "12:00:00", "-30.00"),
        row(" Z ", "12:00:30", "-11.00"),
        row("a", "11:59:57", "-12.00"),
        row("z", "12:00:01", "-19.01"),
        row("a", "11:59:56", "-18.00"),
        row("z", "12:00:31", "-5.00"),
    ]);
    assert_eq!(result.split_groups.len(), 1);
    assert_eq!(result.split_groups[0].total_index, 0);
    assert_eq!(result.split_groups[0].source_splits, "z");
    assert_eq!(result.split_groups[0].split_indices, [1, 3]);
    assert_eq!(result.removed_count, 1);
}

#[test]
fn split_groups_do_not_join_singletons_from_different_buckets_or_sources() {
    let row = |source: &str, time: &str, amount: &str| DedupBill {
        source_account_id: source.into(),
        ..bill("cash", &format!("2026-02-01 {time}"), amount)
    };
    let result = SmartDeduplicationEngine.process(vec![
        row("total", "12:00:00", "-30.00"),
        row("wallet", "11:59:59", "-10.00"),
        row("wallet", "12:00:01", "-20.00"),
        row("other", "12:00:01", "-10.01"),
        row("total", "12:00:02", "-9.00"),
        row("total", "12:00:03", "-21.00"),
    ]);
    assert!(result.split_groups.is_empty());
    assert_eq!(result.kept_bills.len(), 6);
}

#[test]
fn income_split_groups_preserve_split_contract_edges() {
    let total = DedupBill {
        source_account_id: "bank-total".to_string(),
        parser_id: "icbc".to_string(),
        source: "icbc".to_string(),
        counterparty: "合并收入".to_string(),
        description: "收入总账单".to_string(),
        ..bill("", "2026-01-03 19:00:00", "30.00")
    };
    let split_a = DedupBill {
        source_account_id: "wallet-splits".to_string(),
        parser_id: "wechat".to_string(),
        source: "wechat".to_string(),
        description: "收入分账 A".to_string(),
        ..bill("", "2026-01-03 19:00:05", "10.00")
    };
    let split_b = DedupBill {
        source_account_id: "wallet-splits".to_string(),
        parser_id: "wechat".to_string(),
        source: "wechat".to_string(),
        description: "收入分账 B".to_string(),
        ..bill("", "2026-01-03 19:00:10", "20.00")
    };

    let split_result = SmartDeduplicationEngine.process(vec![total, split_a, split_b]);

    assert_eq!(split_result.split_groups.len(), 1);
    assert_eq!(split_result.split_groups[0].total_index, 0);
    assert_eq!(split_result.split_groups[0].split_indices, vec![1, 2]);
    assert_eq!(
        serde_json::to_value(&split_result.split_groups[0]).unwrap()["total_amount"],
        30.0
    );
    assert_eq!(split_result.kept_bills.len(), 2);
    assert!(split_result
        .kept_bills
        .iter()
        .all(|item| item.dedup_type.as_deref() == Some("split")));
}

#[test]
fn database_duplicate_and_cross_batch_transfer_helpers_match_existing_contract() {
    let mut imported = bill("wechat", "2026-01-04 08:00:00", "-12.50");
    let mut existing = bill("icbc", "2026-01-04 08:03:00", "12.50");
    imported.counterparty = "转账".to_string();
    existing.counterparty = "转账".to_string();
    existing.id = Some("db-1".to_string());

    let mut imported_for_cross_batch = vec![imported.clone()];
    let cross_batch =
        find_cross_batch_transfer_pairs(&mut imported_for_cross_batch, &[existing.clone()]);

    assert_eq!(cross_batch.len(), 1);
    assert_eq!(cross_batch[0].imported_index, 0);
    assert_eq!(cross_batch[0].existing_bill_id.as_deref(), Some("db-1"));
    assert_eq!(
        imported_for_cross_batch[0].dedup_type.as_deref(),
        Some("transfer_cross_batch")
    );
    assert_eq!(
        imported_for_cross_batch[0].cross_batch_db_id.as_deref(),
        Some("db-1")
    );
    assert_eq!(imported_for_cross_batch[0].destination_parser_id, "icbc");
    assert_eq!(
        imported_for_cross_batch[0]
            .destination_account_id
            .as_deref(),
        Some("402")
    );
    assert_eq!(
        imported_for_cross_batch[0].transfer_pair_sources[0].role,
        "outgoing"
    );
    assert_eq!(
        imported_for_cross_batch[0].transfer_pair_sources[1].role,
        "incoming"
    );

    let mut imported_duplicate = bill("alipay", "2026-01-04 09:00:00", "-66.00");
    let mut existing_duplicate = bill("abc", "2026-01-04 09:04:00", "66.00");
    imported_duplicate.counterparty = "商户订单".to_string();
    existing_duplicate.counterparty = "商户订单".to_string();
    existing_duplicate.id = Some("db-2".to_string());

    let mut imported_for_db = vec![imported_duplicate];
    let db_matches = find_database_duplicates(&mut imported_for_db, &[existing_duplicate]);

    assert_eq!(db_matches.len(), 1);
    assert!(db_matches[0].is_platform_bank_pair);
    assert_eq!(
        db_matches[0].dedup_type,
        DeduplicationType::DatabaseDuplicate
    );
    assert!(imported_for_db[0].removed);
    assert_eq!(
        imported_for_db[0].duplicate_of_db_id.as_deref(),
        Some("db-2")
    );
}

#[test]
fn current_hidden_fields_round_trip_and_match_dedup_source_ids() {
    let value = json!({
        "date": "2026-01-05 12:00:00",
        "amount": -20.50,
        "type": "支出",
        "source_account_id": 7,
        "_parser_id": "wechat",
        "_template_id": 101,
        "_parser_tags": ["parser:wechat", "account:wallet"],
        "_dedup_type": "similar",
        "_removed": false,
        "_merged_template_ids": [102, "103"],
        "counterparty": "商户",
        "description": "午餐"
    });

    let bill: DedupBill = serde_json::from_value(value).unwrap();

    assert_eq!(bill.amount, money("-20.50"));
    assert_eq!(bill.source_account_id, "7");
    assert_eq!(bill.parser_id, "wechat");
    assert_eq!(bill.template_id.as_deref(), Some("101"));
    assert_eq!(
        bill.dedup_source_ids(),
        vec!["101".to_string(), "102".to_string(), "103".to_string()]
    );

    let serialized = serde_json::to_value(&bill).unwrap();
    assert_eq!(serialized["_parser_id"], "wechat");
    assert_eq!(serialized["_template_id"], "101");
    assert_eq!(serialized["amount"], -20.5);
}

#[test]
fn same_source_large_import_skips_cross_source_quadratic_work() {
    let bills = (0..4_000)
        .map(|index| {
            let day = (index % 28) + 1;
            let hour = (index / 28) % 24;
            let minute = (index / (28 * 24)) % 60;
            let second = index % 60;
            let amount_cents = 100 + (index % 50_000);
            let amount = format!("-{}.{:02}", amount_cents / 100, amount_cents % 100);
            let mut item = bill(
                "alipay",
                &format!("2026-02-{day:02} {hour:02}:{minute:02}:{second:02}"),
                &amount,
            );
            item.counterparty = format!("商户{index}");
            item.payment_method = "支付宝".to_string();
            item.description = format!("批量导入交易{index}");
            item
        })
        .collect::<Vec<_>>();

    let started_at = Instant::now();
    let result = SmartDeduplicationEngine.process(bills);
    let elapsed = started_at.elapsed();

    assert_eq!(result.original_count, 4_000);
    assert_eq!(result.kept_bills.len(), 4_000);
    assert!(result.transfer_pairs.is_empty());
    assert!(result.duplicate_groups.is_empty());
    assert!(result.split_groups.is_empty());
    assert!(
        elapsed < Duration::from_secs(5),
        "same-source import dedup should skip cross-source quadratic passes, elapsed={elapsed:?}"
    );
}

#[test]
fn dense_multi_source_same_timestamp_import_uses_amount_narrowed_candidates() {
    let sources = ["alipay", "wechat", "icbc", "abc"];
    let bills = (0..4_000)
        .map(|index| {
            let source = sources[index % sources.len()];
            let amount_cents = 100_000 + index * 10;
            let amount = format!("-{}.{:02}", amount_cents / 100, amount_cents % 100);
            let mut item = bill(source, "2026-02-01 12:00:00", &amount);
            item.counterparty = format!("密集商户{index}");
            item.payment_method = source.to_string();
            item.description = format!("同一秒导入交易{index}");
            item
        })
        .collect::<Vec<_>>();

    let started_at = Instant::now();
    let result = SmartDeduplicationEngine.process(bills);
    let elapsed = started_at.elapsed();

    assert_eq!(result.original_count, 4_000);
    assert_eq!(result.kept_bills.len(), 4_000);
    assert!(result.transfer_pairs.is_empty());
    assert!(result.duplicate_groups.is_empty());
    assert!(result.split_groups.is_empty());
    assert!(
        elapsed < Duration::from_secs(5),
        "dense multi-source same-timestamp import should stay near-linear, elapsed={elapsed:?}"
    );
}

#[test]
fn db_and_cross_batch_helpers_skip_removed_and_in_batch_transfers() {
    let mut removed = bill("wechat", "2026-01-06 08:00:00", "-11.00");
    let mut already_transfer = bill("wechat", "2026-01-06 09:00:00", "-22.00");
    let mut existing = bill("icbc", "2026-01-06 08:01:00", "11.00");
    let mut transfer_existing = bill("abc", "2026-01-06 09:01:00", "22.00");
    removed.removed = true;
    already_transfer.dedup_type = Some("transfer".to_string());
    existing.id = Some("db-removed".to_string());
    transfer_existing.id = Some("db-transfer".to_string());

    let mut imported_for_db = vec![removed.clone()];
    assert!(find_database_duplicates(&mut imported_for_db, &[existing]).is_empty());

    let mut imported_for_cross_batch = vec![already_transfer];
    assert!(
        find_cross_batch_transfer_pairs(&mut imported_for_cross_batch, &[transfer_existing])
            .is_empty()
    );
}

#[test]
fn history_competition_keeps_current_rows_and_emits_the_eligible_second_duplicate() {
    // Same graph as the HTTP planner contract
    // failed_legacy_duplicate_claim_does_not_exclude_its_import_from_transfer.
    let imported = |id: &str, date| DedupBill {
        session_id: Some("fixture".into()),
        template_id: Some(id.into()),
        ..bill("alipay", date, "-100.00")
    };
    let historical = |id: &str, date, amount| DedupBill {
        id: Some(id.into()),
        ..bill("history_db", date, amount)
    };
    let imports = vec![
        imported("11", "2026-10-03 12:00:00"),
        imported("12", "2026-10-03 12:00:50"),
    ];
    let history = [
        historical("101", "2026-10-03 12:00:25", "-100.00"),
        historical("102", "2026-10-03 12:01:00", "-100.00"),
        historical("103", "2026-10-03 12:02:00", "100.00"),
    ];

    let result = SmartDeduplicationEngine.process_with_history(imports, &history);
    assert_eq!(result.removed_count, 0);
    assert!(result.transfer_pairs.is_empty());
    assert_eq!(result.kept_bills.len(), 2);
    for row in &result.kept_bills {
        assert_eq!(row.transaction_type, "支出");
        assert!(row.transfer_review_reason.is_some());
    }

    // Evidence for review, not the set of materialized plans: the closer
    // second duplicate is emitted *after* the shared historical endpoint.
    let candidates = find_import_reconciliation_candidates(&result.kept_bills, &history);
    let edges = candidates
        .iter()
        .map(|c| {
            (
                c.import_bill_key.as_str(),
                c.existing_bill_id.as_deref(),
                &c.candidate_type,
                c.time_diff_seconds,
            )
        })
        .collect::<Vec<_>>();
    let first = "session:fixture:template:11";
    let second = "session:fixture:template:12";
    use ReconciliationCandidateType::{Duplicate, Transfer};
    assert_eq!(
        edges,
        [
            (first, Some("101"), &Duplicate, 25),
            (first, Some("103"), &Transfer, 120),
            (second, Some("101"), &Duplicate, 25),
            (second, Some("102"), &Duplicate, 10),
            (second, Some("103"), &Transfer, 70),
        ]
    );
}

#[test]
fn reconciliation_candidate_contract_classifies_duplicates_and_transfers() {
    let mut imported_duplicate = bill("wechat", "2026-01-07 10:00:00", "-30.00");
    let mut existing_duplicate = bill("icbc", "2026-01-07 10:00:20", "-30.00");
    imported_duplicate.counterparty = "咖啡店".to_string();
    existing_duplicate.counterparty = "咖啡店".to_string();
    imported_duplicate.session_id = Some("session-1".to_string());
    imported_duplicate.template_id = Some("501".to_string());
    existing_duplicate.id = Some("db-dup".to_string());

    let candidates =
        find_import_reconciliation_candidates(&[imported_duplicate.clone()], &[existing_duplicate]);

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].candidate_type,
        ReconciliationCandidateType::Duplicate
    );
    assert_eq!(
        candidates[0].import_bill_key,
        "session:session-1:template:501"
    );
    assert_eq!(candidates[0].existing_bill_id.as_deref(), Some("db-dup"));
    assert_eq!(
        serde_json::to_value(&candidates[0]).unwrap()["amount_abs"],
        30.0
    );

    let mut imported_transfer = bill("alipay", "2026-01-07 11:00:00", "-30.00");
    let mut existing_transfer = bill("abc", "2026-01-07 11:00:20", "30.00");
    imported_transfer.description = "转账到银行卡".to_string();
    existing_transfer.id = Some("db-transfer".to_string());

    let transfer_candidates =
        find_import_reconciliation_candidates(&[imported_transfer], &[existing_transfer]);

    assert_eq!(transfer_candidates.len(), 1);
    assert_eq!(
        transfer_candidates[0].candidate_type,
        ReconciliationCandidateType::Transfer
    );

    let mut imported_delayed_transfer = bill("wechat", "2026-01-07 11:00:00", "-42.00");
    let mut existing_delayed_transfer = bill("history_db", "2026-01-07 11:04:00", "42.00");
    imported_delayed_transfer.source_account_id = "1001".to_string();
    imported_delayed_transfer.payment_method = "wechat balance".to_string();
    existing_delayed_transfer.source_account_id = "2002".to_string();
    existing_delayed_transfer.source = "icbc".to_string();
    existing_delayed_transfer.payment_method = "icbc".to_string();
    existing_delayed_transfer.id = Some("db-delayed-transfer".to_string());

    let delayed_transfer_candidates = find_import_reconciliation_candidates(
        &[imported_delayed_transfer],
        &[existing_delayed_transfer],
    );

    assert_eq!(delayed_transfer_candidates.len(), 1);
    assert_eq!(
        delayed_transfer_candidates[0].candidate_type,
        ReconciliationCandidateType::Transfer
    );
    assert_eq!(delayed_transfer_candidates[0].time_diff_seconds, 240);

    let mut imported_late_duplicate = bill("wechat", "2026-01-07 11:06:00", "-42.00");
    let mut existing_late_duplicate = bill("history_db", "2026-01-07 11:10:00", "-42.00");
    imported_late_duplicate.counterparty = "同一商户".to_string();
    existing_late_duplicate.counterparty = "同一商户".to_string();
    existing_late_duplicate.id = Some("db-late-duplicate".to_string());

    assert!(find_import_reconciliation_candidates(
        &[imported_late_duplicate],
        &[existing_late_duplicate],
    )
    .is_empty());

    let mut imported_same_source_transfer = bill("wechat", "2026-01-07 11:10:00", "-42.00");
    let mut existing_same_source_transfer = bill("history_db", "2026-01-07 11:10:20", "42.00");
    imported_same_source_transfer.source_account_id = "1001".to_string();
    imported_same_source_transfer.payment_method = "wechat balance".to_string();
    existing_same_source_transfer.source_account_id = "1001".to_string();
    existing_same_source_transfer.source = "wechat balance".to_string();
    existing_same_source_transfer.payment_method = "wechat balance".to_string();
    existing_same_source_transfer.id = Some("db-same-source-transfer".to_string());

    assert!(find_import_reconciliation_candidates(
        &[imported_same_source_transfer],
        &[existing_same_source_transfer],
    )
    .is_empty());

    let mut imported_payment_transfer = bill("wechat", "2026-01-07 11:20:00", "-42.00");
    let mut existing_payment_transfer = bill("history_db", "2026-01-07 11:20:20", "42.00");
    imported_payment_transfer.source_account_id.clear();
    imported_payment_transfer.payment_method = "wechat balance".to_string();
    imported_payment_transfer.source.clear();
    existing_payment_transfer.source_account_id.clear();
    existing_payment_transfer.payment_method = "icbc".to_string();
    existing_payment_transfer.source.clear();
    existing_payment_transfer.id = Some("db-payment-transfer".to_string());

    assert_eq!(
        find_import_reconciliation_candidates(
            &[imported_payment_transfer],
            &[existing_payment_transfer],
        )
        .len(),
        0
    );

    let mut imported_parser_transfer = bill("wechat", "2026-01-07 11:30:00", "-42.00");
    let mut existing_parser_transfer = bill("icbc", "2026-01-07 11:30:20", "42.00");
    imported_parser_transfer.source_account_id = "0".to_string();
    imported_parser_transfer.payment_method.clear();
    imported_parser_transfer.source.clear();
    existing_parser_transfer.source_account_id.clear();
    existing_parser_transfer.payment_method.clear();
    existing_parser_transfer.source.clear();
    existing_parser_transfer.id = Some("db-parser-transfer".to_string());

    assert_eq!(
        find_import_reconciliation_candidates(
            &[imported_parser_transfer],
            &[existing_parser_transfer],
        )
        .len(),
        0
    );

    let mut imported_history_parser_only = bill("wechat", "2026-01-07 11:40:00", "-42.00");
    let mut existing_history_parser_only = bill("history_db", "2026-01-07 11:40:20", "42.00");
    imported_history_parser_only.source_account_id.clear();
    imported_history_parser_only.payment_method.clear();
    imported_history_parser_only.source.clear();
    existing_history_parser_only.source_account_id.clear();
    existing_history_parser_only.payment_method.clear();
    existing_history_parser_only.source.clear();
    existing_history_parser_only.id = Some("db-history-parser-only".to_string());

    assert!(find_import_reconciliation_candidates(
        &[imported_history_parser_only],
        &[existing_history_parser_only],
    )
    .is_empty());

    let mut imported_distinct = bill("wechat", "2026-01-07 12:00:00", "-30.00");
    let mut existing_distinct = bill("icbc", "2026-01-07 12:00:20", "-30.00");
    imported_distinct.counterparty = "咖啡店".to_string();
    imported_distinct.description = "拿铁".to_string();
    existing_distinct.counterparty = "书店".to_string();
    existing_distinct.description = "杂志".to_string();
    existing_distinct.id = Some("db-distinct".to_string());

    assert!(
        find_import_reconciliation_candidates(&[imported_distinct], &[existing_distinct])
            .is_empty()
    );

    let mut imported_empty_text = bill("wechat", "2026-01-07 13:00:00", "-30.00");
    let mut existing_empty_text = bill("icbc", "2026-01-07 13:00:20", "-30.00");
    imported_empty_text.counterparty.clear();
    imported_empty_text.payment_method.clear();
    imported_empty_text.description.clear();
    existing_empty_text.counterparty.clear();
    existing_empty_text.payment_method.clear();
    existing_empty_text.description.clear();
    existing_empty_text.id = Some("db-empty-text".to_string());

    assert!(
        find_import_reconciliation_candidates(&[imported_empty_text], &[existing_empty_text])
            .is_empty()
    );
}
