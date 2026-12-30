use super::cmb_debit_fixture::{
    continuation, first_page, row, synthetic_salary_statement, two_page_statement,
    CARDLESS_PURCHASE, HEADER, PAYMENT, REFUND, SALARY, TITLE,
};
use super::pdf_support::pdf;
use bill_analyser_parsers::parse_dedicated_import_bytes_with_decision as select;

const ID: &str = "cmb_debit";

fn no_match(case: &str, filename: &str, bytes: &[u8]) {
    for request in ["auto", ID] {
        let result = select(filename, bytes, request);
        assert_eq!(result.decision.status, "no_match", "{case}: {request}");
        assert!(result.decision.candidates.is_empty(), "{case}: {request}");
        assert!(result.parsed.is_none(), "{case}: {request}");
    }
}

#[test]
fn two_page_cny_payments_and_refunds_keep_gross_amounts_and_date_precision() {
    let bytes = two_page_statement(&[]);
    for request in ["auto", ID] {
        let result = select("statement.pdf", &bytes, request);
        assert_eq!(result.decision.status, "matched");
        assert_eq!(result.decision.selected_parser_id.as_deref(), Some(ID));
        let [candidate] = result.decision.candidates.as_slice() else {
            panic!("expected exactly one parser for {request}");
        };
        assert_eq!(candidate.parser_id, ID);
        assert_eq!(candidate.parser_label, "招商银行");
        assert_eq!(candidate.parsed_count, 2);
        let parsed = result.parsed.unwrap();
        assert_eq!(parsed.parser_id, ID);
        let expected = [
            ("2044-02-28 00:00:00", -246_817, "支出", "银联快捷支付"),
            ("2044-02-29 00:00:00", 12_309, "退款", "快捷退款"),
        ];
        assert_eq!(parsed.bills.len(), expected.len());
        for (bill, (date, cents, kind, summary)) in parsed.bills.iter().zip(expected) {
            assert_eq!(bill.date, date);
            assert!(bill.observed_date_only);
            assert_eq!(bill.amount.to_cents(), cents);
            assert_eq!(bill.transaction_type, kind);
            assert!(bill.description.contains(summary));
            assert_eq!(bill.source_account_id, ID);
            assert_eq!(bill.parser_tags, ["parser:cmb_debit", "channel:bank"]);
            assert!(bill.transaction_id.is_empty() && bill.merchant_id.is_empty());
        }
        for output in [
            serde_json::to_string(&parsed.bills).unwrap(),
            serde_json::to_string(&result.decision).unwrap(),
        ] {
            assert!(!output.contains("虚构对手") && !output.contains("虚构附言"));
        }
    }
    assert!(select("民生银行.pdf", &bytes, "cmbc").parsed.is_none());
}

#[test]
fn synthetic_salary_upload_preserves_positive_income_and_original_summary() {
    let bytes = synthetic_salary_statement();
    for request in ["auto", ID] {
        let result = select("statement.pdf", &bytes, request);
        assert_eq!(result.decision.selected_parser_id.as_deref(), Some(ID));
        let parsed = result.parsed.unwrap();
        let [payment, refund, salary, purchase] = parsed.bills.as_slice() else {
            panic!("expected four synthetic postings for {request}");
        };
        for (bill, summary, kind, cents) in [
            (payment, "银联快捷支付", "支出", -246_817),
            (refund, "快捷退款", "退款", 12_309),
            (salary, "代发工资", "收入", 321_045),
            (purchase, "银联无卡自助消费", "支出", -8_736),
        ] {
            assert_eq!(bill.original_type, summary);
            assert_eq!(bill.transaction_type, kind);
            assert_eq!(bill.amount.to_cents(), cents);
        }
        assert_eq!(purchase.date, "2044-03-02 00:00:00");
        assert!(purchase.observed_date_only);
        assert!(purchase.description.contains("银联无卡自助消费"));
        assert_eq!(purchase.source_account_id, ID);
        assert!(purchase.original_category.is_empty());
        assert!(purchase.main_category.is_empty() && purchase.sub_category.is_empty());
        assert_eq!(salary.date, "2044-03-01 00:00:00");
        assert!(salary.observed_date_only);
        assert!(salary.description.contains("代发工资"));
        assert_eq!(salary.source_account_id, ID);
        assert!(salary.original_category.is_empty());
        assert!(salary.main_category.is_empty() && salary.sub_category.is_empty());
        assert!(salary.transaction_id.is_empty() && salary.merchant_id.is_empty());
        for output in [
            serde_json::to_string(&parsed.bills).unwrap(),
            serde_json::to_string(&result.decision).unwrap(),
        ] {
            assert!(!output.contains("0000000000000099") && !output.contains("虚构"));
        }
    }
}

#[test]
fn invalid_salary_or_neighbor_on_late_page_rejects_whole_statement() {
    for (case, column, invalid) in [
        ("negative salary", 2, "-3,210.45"),
        ("zero salary", 2, "0.00"),
        ("USD salary", 1, "USD"),
        ("missing currency", 1, ""),
        ("salary only in note", 4, "虚构未知摘要"),
        ("similar wording", 4, "工资收入"),
        ("partial match", 4, "代发工资补发"),
        ("incoming remittance", 4, "汇入汇款"),
        ("transfer remittance", 4, "转账汇款"),
        ("other payout", 4, "银联代付"),
    ] {
        let mut cells = SALARY;
        cells[column] = invalid;
        cells[6] = "代发工资";
        no_match(
            case,
            "statement.pdf",
            &two_page_statement(&row(645., cells)),
        );
    }
}

#[test]
fn invalid_cardless_purchase_on_late_page_rejects_whole_statement() {
    for (case, column, invalid) in [
        ("positive purchase", 2, "87.36"),
        ("zero purchase", 2, "0.00"),
        ("USD purchase", 1, "USD"),
        ("missing currency", 1, ""),
        ("similar purchase", 4, "银联无卡消费"),
        ("purchase substring", 4, "其他银联无卡自助消费"),
        ("unverified payment", 4, "一网通支付"),
    ] {
        let mut cells = CARDLESS_PURCHASE;
        cells[column] = invalid;
        no_match(
            case,
            "statement.pdf",
            &two_page_statement(&row(600., cells)),
        );
    }
}

#[test]
fn bilingual_headers_and_wrapped_notes_do_not_create_extra_transactions() {
    let mut page = first_page(TITLE);
    page.iter_mut().find(|r| r.2 == TITLE).unwrap().1 = 810.;
    page.extend([
        (180., 796., "Transaction Statement of China Merchants Bank"),
        (180., 782., "2044-02-01--2044-02-29"),
        (36., 768., "户名："),
        (61., 768., "虚构页眉户名"),
        (261., 768., "账号：虚构页眉账号"),
        (36., 754., "Name"),
        (261., 754., "Account No"),
        (36., 740., "账户类型：虚构页眉类型"),
        (261., 740., "开户行：虚构页眉网点"),
        (36., 726., "Account Type"),
        (261., 726., "Sub Branch"),
        (36., 712., "申请时间：2044-03-01"),
        (261., 712., "验证码：虚构页眉验证码"),
        (36., 698., "Date"),
        (261., 698., "Verification Code"),
        (135., 650., "Transaction"),
        (36., 640., "Date"),
        (88., 640., "Currency"),
        (214., 640., "Balance"),
        (292., 640., "Transaction Type"),
        (376., 640., "Counter Party"),
        (480., 640., "Customer Type"),
        (135., 630., "Amount"),
        (376., 584., "虚构续行"),
        (540., 30., "1/1"),
    ]);
    page.iter_mut().find(|r| r.2 == PAYMENT[4]).unwrap().2 = "快捷支付";
    let result = select("statement.pdf", &pdf(&[page], false, None), "auto");
    assert_eq!(result.decision.selected_parser_id.as_deref(), Some(ID));
    let bills = result.parsed.unwrap().bills;
    assert_eq!(bills.len(), 1);
    assert_eq!(bills[0].amount.to_cents(), -246_817);
    assert_eq!(bills[0].original_type, "快捷支付");
    assert_eq!(bills[0].transaction_type, "支出");
    assert!(bills[0].description.contains("快捷支付"));
    assert_eq!(bills[0].source_account_id, ID);
    assert!(bills[0].transaction_id.is_empty() && bills[0].merchant_id.is_empty());
    for output in [
        serde_json::to_string(&bills).unwrap(),
        serde_json::to_string(&result.decision).unwrap(),
    ] {
        assert!(!output.contains("虚构续行") && !output.contains("虚构页眉"));
    }
}

#[test]
fn different_titles_converted_csv_and_unproven_columns_are_not_native_statements() {
    let filename = "招商银行交易流水.pdf";
    for title in ["民生银行交易流水", "招商银行信用卡交易明细"] {
        no_match(title, filename, &pdf(&[first_page(title)], false, None));
    }
    let mut page = first_page(TITLE);
    page.retain(|&(_, _, text)| text != "联机余额");
    no_match("missing column", filename, &pdf(&[page], false, None));

    let csv = format!(
        "{TITLE}\n{}\n{}",
        HEADER.join(","),
        REFUND.map(|s| format!("\"{s}\"")).join(",")
    );
    no_match("converted table", "招商银行交易流水.csv", csv.as_bytes());
}

#[test]
fn invalid_late_cells_reject_the_whole_statement() {
    for (case, column, bad) in [
        ("USD", 1, "USD"),
        ("blank currency", 1, ""),
        ("broken thousands group", 2, "1,23.09"),
        ("broken balance", 3, "7,033.57.00"),
        ("impossible date", 0, "2044-02-30"),
        ("negative refund", 2, "-123.09"),
        ("positive payment", 4, "快捷支付"),
        ("unknown summary", 4, "虚构待定摘要"),
        ("unverified transfer", 4, "转账"),
    ] {
        let mut cells = REFUND;
        cells[column] = bad;
        let bytes = pdf(&[first_page(TITLE), continuation(cells)], false, None);
        no_match(case, "statement.pdf", &bytes);
    }
}

#[test]
fn continuation_requires_its_own_header_and_intact_financial_row() {
    let mut split = continuation(REFUND);
    split.iter_mut().find(|r| r.2 == REFUND[2]).unwrap().1 -= 16.;
    let mut shifted = continuation(REFUND);
    shifted.iter_mut().find(|r| r.2 == REFUND[2]).unwrap().0 += 14.;
    let mut orphan = continuation(REFUND);
    orphan.extend([(376., 630., "虚构孤立对手"), (480., 630., "虚构孤立附言")]);
    for (case, page) in [
        ("orphan notes", orphan),
        ("textless continuation", vec![]),
        ("no repeated header", row(690., REFUND)),
        ("amount on another line", split),
        ("amount outside its column", shifted),
    ] {
        no_match(
            case,
            "statement.pdf",
            &pdf(&[first_page(TITLE), page], false, None),
        );
    }
}
