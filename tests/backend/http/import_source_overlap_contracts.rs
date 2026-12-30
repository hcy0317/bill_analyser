use super::{replay_corpus, AlipaySourceOverlapAudit, CatalogSnapshot, ReviewBreakdown};
use bill_analyser_core::{
    DedupBill, DeduplicationType, DuplicateGroup, Money, SmartDeduplicationEngine,
};
use bill_analyser_db::ImportStage2ContextRows;
use bill_analyser_parsers::{parse_dedicated_import_bytes, StandardBill};
use serde_json::{json, Value};

// Synthetic identifiers intentionally exercise the core's admitted lengths.
const REPEATED: &str = "2040022822001001010000000001";
const STATUS_CHANGED: &str = "2040022822001001010000000002";
const DIFFERENT_WITH_MISSING: &str = "2040022822001001010000000003";
const DATE_WITHOUT_CLOCK: &str = "2040022822001001010000000004";
const SINGLE_FILE: &str = "2040022822001001010000000005";
const MERCHANT_ONLY: &str = "2040022822001001010000000006";
const ALL_DIGITS_SAME: &str = "11111111111111111111";

fn context_rows() -> ImportStage2ContextRows {
    serde_json::from_value::<CatalogSnapshot>(json!({
        "user_id": 1, "categories": [], "accounts": [], "category_rules": [], "account_rules": [],
    }))
    .unwrap()
    .into_stage2_rows()
}

fn alipay_statement(name: &str, lines: &[&str]) -> (String, Vec<u8>) {
    let input = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易状态,交易订单号,商家订单号\n",
    );
    (
        name.to_owned(),
        format!("{input}{}\n", lines.join("\n")).into_bytes(),
    )
}

fn files(reversed: bool) -> Vec<(String, Vec<u8>)> {
    let mut one = vec![
        format!("2040-02-01 12:00:00,合成商店,样本一,支出,18.00,交易成功,{REPEATED},"),
        format!("2040-02-02 12:00:00,合成商店,样本二,支出,30.00,交易成功,{STATUS_CHANGED},"),
        format!(
            "2040-02-03 12:00:00,合成商店,样本三,支出,40.00,交易成功,{DIFFERENT_WITH_MISSING},"
        ),
        format!(
            "2040-02-03 12:01:00,合成商店,样本三,支出,41.00,交易成功,{DIFFERENT_WITH_MISSING},"
        ),
        format!("2040-02-04,合成商店,样本四,支出,50.00,交易成功,{DATE_WITHOUT_CLOCK},"),
        format!("2040-02-05 12:00:00,合成商店,样本五,支出,55.00,交易成功,{SINGLE_FILE},"),
        format!("2040-02-05 12:00:02,合成商店,样本五,支出,55.00,交易成功,{SINGLE_FILE},"),
        format!("2040-02-07 12:00:00,合成商店,样本六,支出,73.00,交易成功,,{MERCHANT_ONLY}"),
        format!("2040-02-08 12:00:00,合成商店,样本七,支出,83.00,交易成功,{ALL_DIGITS_SAME},"),
    ];
    let mut two = [
        format!("2040-02-01 12:00:00,合成商店,样本一,支出,18.00,交易成功,{REPEATED},"),
        format!("2040-02-02 12:00:00,合成商店,样本二,支出,30.00,交易关闭,{STATUS_CHANGED},"),
        format!("2040-02-03 12:03:00,合成商店,样本三,支出,42.00,,{DIFFERENT_WITH_MISSING},"),
        format!("2040-02-04 12:00:00,合成商店,样本四,支出,50.00,交易成功,{DATE_WITHOUT_CLOCK},"),
        format!("2040-02-07 12:00:00,合成商店,样本六,支出,73.00,交易成功,,{MERCHANT_ONLY}"),
        format!("2040-02-08 12:00:00,合成商店,样本七,支出,83.00,交易成功,{ALL_DIGITS_SAME},"),
    ];
    if reversed {
        one.reverse();
        two.reverse();
    }
    let mut inputs = vec![
        alipay_statement(
            "neutral-a.csv",
            &one.iter().map(String::as_str).collect::<Vec<_>>(),
        ),
        alipay_statement(
            "neutral-b.csv",
            &two.iter().map(String::as_str).collect::<Vec<_>>(),
        ),
    ];
    if reversed {
        inputs.reverse();
    }
    inputs
}

fn assert_overlap_denominators(summary: &Value) {
    let matrix = summary["matrix"].as_object().unwrap();
    assert_eq!(matrix.len(), 3);
    let mut groups = 0;
    for signature in ["consistent", "different", "incomplete"] {
        let row = matrix[signature].as_object().unwrap();
        assert_eq!(row.len(), 3);
        for connectivity in ["full", "partial", "none"] {
            groups += row[connectivity].as_u64().unwrap();
        }
    }
    assert_eq!(summary["cross_file_groups"].as_u64().unwrap(), groups);
    assert!(summary["cross_file_observation_rows"].as_u64().unwrap() >= 2 * groups);
    assert!(
        summary["valid_observation_rows"].as_u64().unwrap()
            >= summary["cross_file_observation_rows"].as_u64().unwrap()
    );
}

#[test]
fn real_alipay_replay_counts_overlap_without_exposing_transaction_numbers() {
    let expected = json!({
        "valid_observation_rows": 11, "cross_file_groups": 4, "cross_file_observation_rows": 9,
        "matrix": {
            "consistent": {"full": 1, "partial": 0, "none": 0},
            "different": {"full": 1, "partial": 0, "none": 1},
            "incomplete": {"full": 0, "partial": 0, "none": 1},
        },
    });
    for reversed in [false, true] {
        let baseline = replay_corpus(context_rows(), None, files(reversed), None, false, false);
        let mut review = ReviewBreakdown::default();
        let opted_in = replay_corpus(
            context_rows(),
            None,
            files(reversed),
            Some(&mut review),
            false,
            false,
        );
        let default = serde_json::to_string(&baseline).unwrap();
        assert_eq!(default, serde_json::to_string(&opted_in).unwrap());
        assert!(!default.contains("alipay_source_overlap"));
        let private = review.into_json();
        assert_eq!(private["alipay_source_overlap"], expected);
        assert_overlap_denominators(&private["alipay_source_overlap"]);
        let private = private.to_string();
        for identifier in [
            REPEATED,
            STATUS_CHANGED,
            DIFFERENT_WITH_MISSING,
            DATE_WITHOUT_CLOCK,
            SINGLE_FILE,
            MERCHANT_ONLY,
            ALL_DIGITS_SAME,
        ] {
            assert!(!private.contains(identifier));
            assert!(!default.contains(identifier));
        }
    }
}

#[test]
fn alipay_status_only_pairs_require_complete_cross_file_doubletons() {
    const CLOCK: &str = "2040-02-02 00:00:00";
    let rows = [
        (CLOCK, "支出", "30.00", "交易成功"),
        (CLOCK, "支出", "30.00", "交易关闭"),
        (CLOCK, "支出", "30.00", ""),
        (CLOCK, "支出", "30.01", "交易关闭"),
        ("2040-02-02 00:00:01", "支出", "30.00", "交易关闭"),
        ("2040-02-02", "支出", "30.00", "交易关闭"),
        (CLOCK, "收入", "30.00", "交易关闭"),
        (CLOCK, "", "30.00", "交易关闭"),
    ]
    .map(|(time, kind, yuan, status)| {
        format!("{time},合成商店,样本二,{kind},{yuan},{status},{STATUS_CHANGED},")
    });
    let [paid, closed, missing, other_amount, other_time, date_only, income, no_direction] =
        rows.each_ref().map(String::as_str);

    for (case, first, second, eligible) in [
        ("status only", &[paid][..], &[closed][..], true),
        ("missing status", &[paid], &[missing], false),
        ("same status", &[paid], &[paid], false),
        ("different signed cents", &[paid], &[other_amount], false),
        ("different clock", &[paid], &[other_time], false),
        (
            "calendar date is not a midnight clock",
            &[paid],
            &[date_only],
            false,
        ),
        // Explicit income and expense have opposite signs at the same magnitude.
        ("different type and sign", &[paid], &[income], false),
        // The parser projects a missing raw direction to 支出; that is not evidence.
        ("missing native direction", &[paid], &[no_direction], false),
        ("same file", &[paid, closed], &[], false),
        (
            "third observation is not ignored",
            &[paid],
            &[closed, missing],
            false,
        ),
    ] {
        let mut audit = AlipaySourceOverlapAudit::default();
        let mut template_index = 0;
        for (file, (name, lines)) in [("neutral-a.csv", first), ("neutral-b.csv", second)]
            .into_iter()
            .enumerate()
        {
            if lines.is_empty() {
                continue;
            }
            let (name, bytes) = alipay_statement(name, lines);
            let parsed = parse_dedicated_import_bytes(&name, &bytes, "auto")
                .unwrap_or_else(|| panic!("synthetic Alipay file should parse: {case}"));
            assert_eq!(parsed.parser_id, "alipay", "{case}");
            assert_eq!(parsed.bills.len(), lines.len(), "{case}");
            for bill in &parsed.bills {
                assert_eq!(bill.transaction_id, STATUS_CHANGED, "{case}");
                audit.observe(file + 1, template_index, &parsed.parser_id, bill);
                template_index += 1;
            }
        }

        let expected: &[[usize; 2]] = if eligible { &[[0, 1]] } else { &[] };
        assert_eq!(
            audit.status_only_disagreement_pairs().as_slice(),
            expected,
            "{case}"
        );
    }
}

fn standard(id: &str, time: &str, cents: i64, kind: &str, status: &str) -> StandardBill {
    let mut bill = StandardBill::from_json_value(&json!({
        "source_account_id": "alipay", "transaction_id": id,
        "type": kind, "date": time, "status": status,
    }));
    bill.amount = Money::from_cents(cents);
    bill
}

fn input(parser: &str, account: &str, time: &str, cents: i64) -> DedupBill {
    DedupBill {
        parser_id: parser.into(),
        source: parser.into(),
        source_account_id: account.into(),
        date: time.into(),
        amount: Money::from_cents(cents),
        transaction_type: if cents < 0 { "支出" } else { "收入" }.into(),
        counterparty: "合成测试商家".into(),
        description: "合成项目".into(),
        ..Default::default()
    }
}

#[test]
fn duplicate_connectivity_can_cross_a_non_alipay_intermediate_and_still_be_partial() {
    const FIRST: &str = "2040-03-01 12:00:00";
    const SECOND: &str = "2040-03-01 12:00:02";
    let mut audit = AlipaySourceOverlapAudit::default();
    audit.observe(
        0,
        0,
        "alipay",
        &standard(REPEATED, FIRST, -1200, "支出", "交易成功"),
    );
    audit.observe(
        1,
        1,
        "wechat",
        &standard(REPEATED, FIRST, -1200, "支出", "交易成功"),
    );
    audit.observe(
        2,
        2,
        "alipay",
        &standard(REPEATED, SECOND, -1200, "支出", "交易成功"),
    );
    for (file, position) in [(0, 3), (0, 4), (2, 5)] {
        audit.observe(
            file,
            position,
            "alipay",
            &standard(STATUS_CHANGED, FIRST, -1300, "支出", "交易成功"),
        );
    }
    let production = SmartDeduplicationEngine.process(vec![
        input("alipay", "alipay", FIRST, -1200),
        input("wechat", "wechat", FIRST, -1200),
        input("alipay", "alipay", SECOND, -1200),
    ]);
    assert_eq!(production.duplicate_groups.len(), 2);
    assert_eq!(
        production.duplicate_groups[0].dedup_type,
        DeduplicationType::Exact
    );
    assert_eq!(production.duplicate_groups[0].keep_index, 1);
    assert_eq!(production.duplicate_groups[0].remove_indices, [0]);
    assert_eq!(
        production.duplicate_groups[1].dedup_type,
        DeduplicationType::SameBatch
    );
    assert_eq!(production.duplicate_groups[1].keep_index, 1);
    assert_eq!(production.duplicate_groups[1].remove_indices, [2]);
    let mut existing = production.duplicate_groups;
    // Two of the three observations are connected, but only within the same file.
    existing.push(DuplicateGroup {
        dedup_type: DeduplicationType::Exact,
        bill_indices: vec![3, 4],
        keep_index: 3,
        remove_indices: vec![4],
        reason: String::new(),
    });
    let summary = serde_json::to_value(audit.summarize(6, &existing)).unwrap();
    assert_overlap_denominators(&summary);
    assert_eq!(summary["valid_observation_rows"], 5);
    assert_eq!(summary["cross_file_groups"], 2);
    assert_eq!(summary["cross_file_observation_rows"], 5);
    assert_eq!(summary["matrix"]["different"]["full"], 1);
    assert_eq!(summary["matrix"]["consistent"]["partial"], 1);
}

#[test]
fn production_transfer_and_split_edges_are_not_duplicate_connectivity() {
    const SPLIT_TIME: &str = "2040-03-01 12:00:00";
    const TRANSFER_TIME: &str = "2040-03-01 13:00:00";
    let mut outgoing = input("alipay", "11", TRANSFER_TIME, -4_000);
    let mut incoming = input("alipay", "12", TRANSFER_TIME, 4_000);
    outgoing.transfer_account_currency = Some("CNY".into());
    incoming.transfer_account_currency = Some("CNY".into());
    let production = SmartDeduplicationEngine.process(vec![
        input("alipay", "total", SPLIT_TIME, -3_000),
        input("alipay", "parts", SPLIT_TIME, -1_000),
        input("alipay", "parts", SPLIT_TIME, -2_000),
        outgoing,
        incoming,
    ]);
    assert!(production.duplicate_groups.is_empty());
    assert_eq!(production.transfer_pairs.len(), 1);
    assert_eq!(production.split_groups.len(), 1);
    let mut audit = AlipaySourceOverlapAudit::default();
    for (index, file, id, time, cents, kind) in [
        (0, 0, REPEATED, SPLIT_TIME, -3_000, "支出"),
        (1, 1, REPEATED, SPLIT_TIME, -1_000, "支出"),
        (3, 0, STATUS_CHANGED, TRANSFER_TIME, -4_000, "支出"),
        (4, 1, STATUS_CHANGED, TRANSFER_TIME, 4_000, "收入"),
    ] {
        audit.observe(
            file,
            index,
            "alipay",
            &standard(id, time, cents, kind, "交易成功"),
        );
    }
    let summary = serde_json::to_value(audit.summarize(5, &production.duplicate_groups)).unwrap();
    assert_overlap_denominators(&summary);
    assert_eq!(summary["cross_file_groups"], 2);
    assert_eq!(summary["matrix"]["different"]["none"], 2);
}

#[test]
fn signature_does_not_infer_a_clock_case_fold_status_or_demote_refunds() {
    const CLOCK: &str = "2040-04-02 11:00:00";
    let mut audit = AlipaySourceOverlapAudit::default();
    let mut date_only = standard(
        DATE_WITHOUT_CLOCK,
        "2040-04-02 00:00:00",
        -100,
        "支出",
        "OK",
    );
    date_only.observed_date_only = true;
    audit.observe(0, 0, "alipay", &date_only);
    audit.observe(
        1,
        1,
        "alipay",
        &standard(DATE_WITHOUT_CLOCK, CLOCK, -100, "支出", "OK"),
    );
    audit.observe(
        0,
        2,
        "alipay",
        &standard(STATUS_CHANGED, CLOCK, 100, "退款", "ok"),
    );
    audit.observe(
        1,
        3,
        "alipay",
        &standard(STATUS_CHANGED, CLOCK, 100, "退款", " OK "),
    );
    audit.observe(
        0,
        4,
        "alipay",
        &standard(REPEATED, CLOCK, 100, "退款", "OK"),
    );
    audit.observe(
        1,
        5,
        "alipay",
        &standard(REPEATED, CLOCK, 100, "收入", "OK"),
    );
    audit.observe(
        0,
        6,
        "alipay",
        &standard(DIFFERENT_WITH_MISSING, CLOCK, -100, "支出", ""),
    );
    audit.observe(
        1,
        7,
        "alipay",
        &standard(DIFFERENT_WITH_MISSING, CLOCK, -100, "支出", "OK"),
    );
    let summary = serde_json::to_value(audit.summarize(8, &[])).unwrap();
    assert_overlap_denominators(&summary);
    assert_eq!(summary["cross_file_groups"], 4);
    assert_eq!(summary["matrix"]["incomplete"]["none"], 2);
    assert_eq!(summary["matrix"]["different"]["none"], 2);
}
