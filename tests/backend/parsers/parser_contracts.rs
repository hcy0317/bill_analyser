use bill_analyser_parsers::{
    aggregate_description, build_parser_tags, detect_dedicated_import_bytes, normalize_amount_text,
    normalize_parser_tags, normalize_transaction_type, parse_dedicated_import_bytes,
    parse_dedicated_import_bytes_with_decision, parse_html_spreadsheet_preview_rows,
    parse_spreadsheet_preview_rows, parse_spreadsheet_rows, parser_registry, parser_source_label,
    post_process_raw_bills, resolve_parser_tags, serialize_parser_tags,
    validate_dedicated_spreadsheet_payload, RawBill, SpreadsheetValidationErrorKind, StandardBill,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    io::{Cursor, Write},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipWriter};

mod bocom_credit_fixture;
mod bocom_credit_html;
mod cmb_debit_fixture;
mod cmb_debit_pdf;
mod pdf_support;
mod psbc_zero_pdf;
mod registry_extension_contracts;

#[test]
fn psbc_repayment_only_is_a_proven_match_even_with_a_neutral_pdf_name() {
    let bytes = psbc_zero_pdf::statement(psbc_zero_pdf::Case::RepaymentOnly);
    for filename in ["postal-credit.pdf", "statement.pdf"] {
        let result = parse_dedicated_import_bytes_with_decision(filename, &bytes, "auto");
        assert_eq!(result.decision.status, "matched");
        assert_eq!(
            result.decision.selected_parser_id.as_deref(),
            Some("psbc_credit")
        );
        assert_eq!(result.decision.candidates.len(), 1);
        assert_eq!(result.decision.candidates[0].parsed_count, 0);
        assert!(result.decision.error_code().is_none());
        let parsed = result.parsed.expect("identified statement, not no-match");
        assert_eq!(parsed.parser_id, "psbc_credit");
        assert!(parsed.bills.is_empty());
    }
}

#[test]
fn psbc_zero_match_never_overrides_bad_pages_empty_headers_or_another_bank() {
    for case in [
        psbc_zero_pdf::Case::BadLateRow,
        psbc_zero_pdf::Case::HeaderOnly,
        psbc_zero_pdf::Case::NoActivity,
        psbc_zero_pdf::Case::Neighbor,
        psbc_zero_pdf::Case::LegacyDash,
        psbc_zero_pdf::Case::ContradictorySlash,
    ] {
        let parsed = parse_dedicated_import_bytes_with_decision(
            "statement.pdf",
            &psbc_zero_pdf::statement(case),
            "auto",
        );
        assert_eq!(parsed.decision.status, "no_match");
        assert!(parsed.parsed.is_none());
    }
    assert!(
        parse_dedicated_import_bytes("statement.pdf", &psbc_zero_pdf::unknown(), "auto").is_none()
    );
}

#[test]
fn psbc_purchase_and_repayment_still_emit_only_the_original_purchase() {
    let bytes = psbc_zero_pdf::statement(psbc_zero_pdf::Case::WithPurchase);
    let parsed = parse_dedicated_import_bytes("statement.pdf", &bytes, "auto").unwrap();
    assert_eq!(parsed.parser_id, "psbc_credit");
    assert_eq!(parsed.bills.len(), 1);
    assert_eq!(parsed.bills[0].amount.to_cents(), -12_345);
    assert_eq!(parsed.bills[0].transaction_type, "支出");
    assert_eq!(parsed.bills[0].date, "2040-02-27 00:00:00");
    assert!(parsed.bills[0].description.contains("合成独立消费"));
}

const SPDB_PDF_ISSUER: &str = "上海浦东发展银行信用卡";

fn spdb_credit_pdf_page(
    issuer: &'static str,
    rows: &[pdf_support::PdfRun<'static>],
) -> Vec<pdf_support::PdfRun<'static>> {
    let mut page = vec![
        (40., 700., "204204信用卡账单"),
        (40., 650., "交易日期"),
        (120., 650., "记账日期"),
        (200., 650., "交易摘要"),
        (360., 650., "卡号末四位"),
        (440., 650., "交易金额"),
        (600., 650., "原始交易金额&币种"),
    ];
    page.extend_from_slice(rows);
    page.extend([(40., 480., "本期积分情况"), (40., 450., issuer)]);
    page
}

fn spdb_credit_pdf_row(
    y: f32,
    date: &'static str,
    description: &'static str,
    billed: &'static str,
    original: &'static str,
) -> [pdf_support::PdfRun<'static>; 7] {
    [
        (40., y, date),
        (120., y, "20420320"),
        (200., y, description),
        (360., y, "0000"),
        (440., y, "￥"),
        (460., y, billed),
        (600., y, original),
    ]
}

#[test]
fn spdb_credit_repayment_only_matches_a_neutral_pdf_in_auto_and_explicit_modes() {
    let unionpay = spdb_credit_pdf_row(610., "20420319", "云闪付还款", "-100.00", "-100.00(CNY)");
    let card = spdb_credit_pdf_row(580., "20420320", "信用卡还款", "-65.00", "-65.00(CNY)");
    for (case, rows) in [
        ("云闪付还款", unionpay.to_vec()),
        ("信用卡还款", card.to_vec()),
        ("both labels", [unionpay, card].concat()),
    ] {
        let bytes = pdf_support::pdf(&[spdb_credit_pdf_page(SPDB_PDF_ISSUER, &rows)], false, None);
        for requested in ["auto", "spdb_credit"] {
            let result =
                parse_dedicated_import_bytes_with_decision("statement.pdf", &bytes, requested);
            assert_eq!(result.decision.status, "matched", "{case}: {requested}");
            assert_eq!(
                result.decision.selected_parser_id.as_deref(),
                Some("spdb_credit")
            );
            assert_eq!(result.decision.error_code(), None);
            assert_eq!(result.decision.candidates.len(), 1);
            let candidate = &result.decision.candidates[0];
            assert_eq!(candidate.parser_id, "spdb_credit");
            assert_eq!(candidate.parsed_count, 0);
            assert!(candidate
                .evidence
                .iter()
                .any(|item| item == "spdb_repayment_only"));
            let parsed = result
                .parsed
                .expect("verified SPDB repayments should match");
            assert_eq!(parsed.parser_id, "spdb_credit");
            assert!(parsed.bills.is_empty());
        }
    }
}

#[test]
fn spdb_credit_zero_row_match_requires_a_complete_statement_and_valid_repayments() {
    let repayment = spdb_credit_pdf_row(610., "20420319", "云闪付还款", "-100.00", "-100.00(CNY)");
    let mut missing_end = spdb_credit_pdf_page(SPDB_PDF_ISSUER, &repayment);
    missing_end.retain(|(_, _, text)| *text != "本期积分情况" && *text != SPDB_PDF_ISSUER);
    missing_end.push((40., 680., SPDB_PDF_ISSUER));
    // The legacy broad NetUnion skip does not prove the statement is repayment-only.
    let legacy_skip = spdb_credit_pdf_row(
        610.,
        "20420319",
        "网联(合成条目)-已撤销还款",
        "-100.00",
        "-100.00(CNY)",
    );
    let mut cases = vec![
        ("no data rows", spdb_credit_pdf_page(SPDB_PDF_ISSUER, &[])),
        (
            "no activity message",
            spdb_credit_pdf_page(SPDB_PDF_ISSUER, &[(200., 610., "本期无交易")]),
        ),
        (
            "wrong issuer",
            spdb_credit_pdf_page("中国建设银行信用卡", &repayment),
        ),
        ("missing table end", missing_end),
        (
            "legacy repayment skip is not exact evidence",
            spdb_credit_pdf_page(SPDB_PDF_ISSUER, &legacy_skip),
        ),
        (
            "foreign original is not CNY repayment evidence",
            spdb_credit_pdf_page(
                SPDB_PDF_ISSUER,
                &spdb_credit_pdf_row(610., "20420319", "信用卡还款", "-65.00", "-10.00(USD)"),
            ),
        ),
    ];
    for (case, date, billed, original) in [
        (
            "malformed trailing date",
            "20420230",
            "-65.00",
            "-65.00(CNY)",
        ),
        ("positive repayment", "20420320", "65.00", "65.00(CNY)"),
        ("original sign mismatch", "20420320", "-65.00", "10.00(USD)"),
        ("CNY amount mismatch", "20420320", "-65.00", "-64.99(CNY)"),
    ] {
        let tail = spdb_credit_pdf_row(580., date, "信用卡还款", billed, original);
        cases.push((
            case,
            spdb_credit_pdf_page(SPDB_PDF_ISSUER, &[repayment, tail].concat()),
        ));
    }
    for (case, page) in cases {
        let bytes = pdf_support::pdf(&[page], false, None);
        for requested in ["auto", "spdb_credit"] {
            let result =
                parse_dedicated_import_bytes_with_decision("statement.pdf", &bytes, requested);
            assert_eq!(result.decision.status, "no_match", "{case}: {requested}");
            assert!(result.decision.candidates.is_empty(), "{case}: {requested}");
            assert!(result.parsed.is_none(), "{case}: {requested}");
        }
    }
}

#[test]
fn spdb_credit_mixed_pdf_preserves_purchase_and_refund_without_importing_repayment() {
    let rows = [
        spdb_credit_pdf_row(610., "20420318", "合成原币消费", "123.45", "20.50(USD)"),
        spdb_credit_pdf_row(580., "20420319", "信用卡还款", "-100.00", "-100.00(CNY)"),
        spdb_credit_pdf_row(550., "20420320", "合成独立退款", "-12.34", "-12.34(CNY)"),
    ]
    .concat();
    let bytes = pdf_support::pdf(&[spdb_credit_pdf_page(SPDB_PDF_ISSUER, &rows)], false, None);
    for requested in ["auto", "spdb_credit"] {
        let result = parse_dedicated_import_bytes_with_decision("statement.pdf", &bytes, requested);
        assert_eq!(result.decision.status, "matched", "{requested}");
        assert_eq!(result.decision.candidates.len(), 1);
        let candidate = &result.decision.candidates[0];
        assert_eq!(candidate.parsed_count, 2);
        assert!(!candidate
            .evidence
            .iter()
            .any(|item| item == "spdb_repayment_only"));
        let parsed = result.parsed.expect("mixed SPDB statements should match");
        assert_eq!(parsed.parser_id, "spdb_credit");
        assert_eq!(parsed.bills.len(), 2);
        let purchase = &parsed.bills[0];
        assert_eq!(purchase.amount.to_cents(), -12_345);
        assert_eq!(purchase.transaction_type, "支出");
        assert_eq!(purchase.date, "2042-03-18 00:00:00");
        assert!(purchase.description.contains("合成原币消费"));
        let refund = &parsed.bills[1];
        assert_eq!(refund.amount.to_cents(), 1_234);
        assert_eq!(refund.transaction_type, "退款");
        assert_eq!(refund.date, "2042-03-20 00:00:00");
        assert!(refund.description.contains("合成独立退款"));
    }
}

const CCB_PDF_ISSUER: &str = "中国建设银行信用卡电子账单";
type CcbCreditPdfRow = (&'static str, &'static str, &'static str);
const CCB_PDF_TRANSFER_REPAYMENT: CcbCreditPdfRow = ("转账还款", "CNY -1,234.56", "CNY -1,234.56");
const CCB_PDF_MOBILE_REPAYMENT: CcbCreditPdfRow =
    ("手机银行按卡转账还款 合成甲", "CNY -10.00", "CNY -10.00");

fn ccb_credit_pdf(issuer: &'static str, rows: &[CcbCreditPdfRow]) -> Vec<u8> {
    ccb_credit_pdf_with_schema(issuer, rows, &[], &[])
}

fn ccb_credit_pdf_with_schema(
    issuer: &'static str,
    rows: &[CcbCreditPdfRow],
    before_transactions: &[&'static str],
    after_end: &[&'static str],
) -> Vec<u8> {
    // Model only the existing CCB PDF layout, with a synthetic card tail and transactions.
    let mut table = vec![
        (40., 700., "【交易明细】"),
        (40., 670., "交易日"),
        (125., 670., "银行记账日"),
        (215., 670., "卡号后四位"),
        (300., 670., "交易描述"),
        (515., 670., "交易币/金额"),
        (625., 670., "结算币/金额"),
    ];
    for (index, &text) in before_transactions.iter().enumerate() {
        table.push((40., 660. - 10. * index as f32, text));
    }
    let mut y = 630.;
    for &(detail, original, settlement) in rows {
        table.extend([
            (40., y, "2041-04-02"),
            (125., y, "2041-04-03"),
            (215., y, "0000"),
            (300., y, detail),
            (515., y, original),
            (625., y, settlement),
        ]);
        y -= 25.;
    }
    table.push((40., y, "***结束TheEnd***"));
    let mut pages = vec![vec![(40., 750., issuer)], table];
    if !after_end.is_empty() {
        let mut y = 700.;
        let footer = after_end
            .iter()
            .map(|&text| {
                let run = (40., y, text);
                y -= 25.;
                run
            })
            .collect();
        pages.push(footer);
    }
    pdf_support::pdf(&pages, false, None)
}

#[test]
fn ccb_credit_repayment_only_matches_a_neutral_pdf_with_no_posted_rows() {
    let bytes = ccb_credit_pdf(CCB_PDF_ISSUER, &[CCB_PDF_TRANSFER_REPAYMENT]);
    for requested in ["auto", "ccb_credit"] {
        let result = parse_dedicated_import_bytes_with_decision("statement.pdf", &bytes, requested);
        let decision = result.decision;
        assert_eq!(decision.status, "matched", "{requested}");
        assert_eq!(decision.selected_parser_id.as_deref(), Some("ccb_credit"));
        assert_eq!(decision.error_code(), None);
        assert_eq!(decision.candidates.len(), 1);
        let candidate = &decision.candidates[0];
        assert_eq!(candidate.parser_id, "ccb_credit");
        assert_eq!(candidate.parsed_count, 0);
        assert!(candidate
            .evidence
            .iter()
            .any(|item| item == "parsed_count=0"));
        assert!(candidate
            .evidence
            .iter()
            .any(|item| item == "ccb_repayment_only"));
        let parsed = result.parsed.expect("verified CCB repayment should match");
        assert_eq!(parsed.parser_id, "ccb_credit");
        assert!(parsed.bills.is_empty());
    }
}

#[test]
fn ccb_credit_zero_row_match_requires_a_complete_statement_and_exact_cny_repayments() {
    let exact = CCB_PDF_TRANSFER_REPAYMENT;
    let mobile = CCB_PDF_MOBILE_REPAYMENT;
    let mut cases = vec![
        ("empty table", CCB_PDF_ISSUER, vec![]),
        ("wrong issuer", "合成其他发卡行信用卡电子账单", vec![exact]),
        ("legacy mobile skip alone", CCB_PDF_ISSUER, vec![mobile]),
        (
            "legacy mobile skip after exact",
            CCB_PDF_ISSUER,
            vec![exact, mobile],
        ),
        (
            "legacy mobile skip before exact",
            CCB_PDF_ISSUER,
            vec![mobile, exact],
        ),
    ];
    // A qualified first row must not mask a bad or unproven repayment at the end.
    for (case, original, settlement) in [
        ("malformed trailing row", "CNY -20.00", "CNY -20.0X"),
        ("foreign original", "USD -20.00", "CNY -20.00"),
        ("foreign settlement", "CNY -20.00", "USD -20.00"),
        ("positive repayment", "CNY 20.00", "CNY 20.00"),
        ("sign mismatch", "CNY 20.00", "CNY -20.00"),
        ("unequal CNY amounts", "CNY -19.99", "CNY -20.00"),
    ] {
        cases.push((
            case,
            CCB_PDF_ISSUER,
            vec![exact, ("转账还款", original, settlement)],
        ));
    }
    for (case, issuer, rows) in cases {
        let bytes = ccb_credit_pdf(issuer, &rows);
        for requested in ["auto", "ccb_credit"] {
            let result =
                parse_dedicated_import_bytes_with_decision("statement.pdf", &bytes, requested);
            assert_eq!(result.decision.status, "no_match", "{case}: {requested}");
            assert!(
                result.decision.selected_parser_id.is_none(),
                "{case}: {requested}"
            );
            assert!(result.decision.candidates.is_empty(), "{case}: {requested}");
            assert!(result.parsed.is_none(), "{case}: {requested}");
        }
    }
}

#[test]
fn ccb_credit_pdf_schema_keeps_the_opening_balance_out_of_transactions() {
    let english = "T-Date P-Date Card Number Description Trans.Curr/Amt Sett.Curr/Amt";
    let opening = "[人民币账户] RMB Account 上期账单余额 2,345.67";
    let disclaimer = "合成免责声明：本页不属于交易明细。";
    let rows = [("合成文具消费", "CNY 6.78", "CNY 6.78")];
    let cases: [(_, &[_], &[_], _); 5] = [
        ("complete layout", &[english, opening], &[disclaimer], true),
        (
            "opening account without balance label",
            &[english, "[人民币账户] RMB Account 合成占位 2,345.67"],
            &[disclaimer],
            false,
        ),
        (
            "malformed opening balance",
            &[english, "[人民币账户] RMB Account 上期账单余额 23,45.67"],
            &[disclaimer],
            false,
        ),
        (
            "date shapes after END despite invalid calendar date and no transaction payload",
            &[english, opening],
            &[disclaimer, "2043-02-30 2043-03-01"],
            false,
        ),
        (
            "opening account before English header",
            &[opening, english],
            &[disclaimer],
            false,
        ),
    ];
    for (case, before_transactions, after_end, matches) in cases {
        let bytes =
            ccb_credit_pdf_with_schema(CCB_PDF_ISSUER, &rows, before_transactions, after_end);
        for requested in ["auto", "ccb_credit"] {
            let result =
                parse_dedicated_import_bytes_with_decision("statement.pdf", &bytes, requested);
            if matches {
                assert_eq!(result.decision.status, "matched", "{case}: {requested}");
                assert_eq!(
                    result.decision.selected_parser_id.as_deref(),
                    Some("ccb_credit"),
                    "{case}: {requested}"
                );
                assert_eq!(result.decision.candidates.len(), 1, "{case}: {requested}");
                assert_eq!(
                    result.decision.candidates[0].parsed_count, 1,
                    "{case}: {requested}"
                );
                let parsed = result.parsed.expect("verified CCB layout should match");
                assert_eq!(parsed.bills.len(), 1, "{case}: {requested}");
                let bill = &parsed.bills[0];
                assert_eq!(bill.amount.to_cents(), -678, "{case}: {requested}");
                assert_eq!(bill.transaction_type, "支出", "{case}: {requested}");
                assert!(
                    bill.description.contains("合成文具消费"),
                    "{case}: {requested}"
                );
            } else {
                assert_eq!(result.decision.status, "no_match", "{case}: {requested}");
                assert!(
                    result.decision.selected_parser_id.is_none(),
                    "{case}: {requested}"
                );
                assert!(result.decision.candidates.is_empty(), "{case}: {requested}");
                assert!(result.parsed.is_none(), "{case}: {requested}");
            }
        }
    }
}

#[test]
fn ccb_credit_mixed_pdf_keeps_posted_rows_and_skips_both_repayment_labels() {
    let bytes = ccb_credit_pdf(
        CCB_PDF_ISSUER,
        &[
            ("合成独立消费", "CNY 123.45", "CNY 123.45"),
            CCB_PDF_TRANSFER_REPAYMENT,
            CCB_PDF_MOBILE_REPAYMENT,
            ("合成独立退款", "CNY -12.34", "CNY -12.34"),
        ],
    );
    for requested in ["auto", "ccb_credit"] {
        let result = parse_dedicated_import_bytes_with_decision("statement.pdf", &bytes, requested);
        assert_eq!(result.decision.status, "matched", "{requested}");
        assert_eq!(result.decision.candidates.len(), 1);
        let candidate = &result.decision.candidates[0];
        assert_eq!(candidate.parsed_count, 2);
        assert!(!candidate
            .evidence
            .iter()
            .any(|item| item == "ccb_repayment_only"));
        let parsed = result.parsed.expect("mixed CCB statements should match");
        assert_eq!(parsed.parser_id, "ccb_credit");
        assert_eq!(
            parsed
                .bills
                .iter()
                .map(|bill| (bill.transaction_type.as_str(), bill.amount.to_cents()))
                .collect::<Vec<_>>(),
            [("支出", -12_345), ("退款", 1_234)],
            "{requested}"
        );
        assert!(parsed.bills[0].description.contains("合成独立消费"));
        assert!(parsed.bills[1].description.contains("合成独立退款"));
    }
}

#[test]
fn icbc_pdf_undecodable_text_rejects_the_entire_statement() {
    let page = pdf_support::sparse_statement();
    let cases = [
        pdf_support::with_undecodable_text(
            &pdf_support::pdf(&[page.clone(), page.clone()], false, None),
            1,
            false,
        ),
        pdf_support::with_undecodable_text(&pdf_support::pdf(&[page], false, None), 0, true),
    ];
    for bytes in cases {
        assert!(
            !bill_analyser_parsers::prepare_pdf_document(&bytes, None)
                .unwrap()
                .is_empty(),
            "the source-neutral text-grid API retains its best-effort compatibility"
        );
        let result = parse_dedicated_import_bytes_with_decision("synthetic.pdf", &bytes, "auto");
        assert!(
            result.parsed.is_none(),
            "undecodable text must not leave partial bills"
        );
        assert_eq!(result.decision.status, "no_match");
        assert_eq!(result.decision.error_code(), None);
    }
    let bytes = pdf_support::pdf(&[pdf_support::sparse_statement(), vec![]], false, None);
    assert_eq!(
        parse_dedicated_import_bytes("synthetic.pdf", &bytes, "auto")
            .unwrap()
            .bills
            .len(),
        4,
        "a genuinely blank page must not be confused with lost text"
    );
}

#[test]
fn icbc_pdf_sparse_columns_preserve_header_and_counterparty_evidence() {
    for rotated in [false, true] {
        let page = pdf_support::sparse_statement();
        let bytes = pdf_support::pdf(&[page.clone(), page], rotated, None);
        let selected = parse_dedicated_import_bytes_with_decision("icbc.pdf", &bytes, "auto");
        let parsed = selected.parsed.expect("synthetic ICBC PDF should match");
        assert_eq!(parsed.parser_id, "icbc");
        assert_eq!(parsed.bills.len(), 8);
        for chunk in parsed.bills.as_chunks::<4>().0 {
            assert_eq!(chunk[0].amount.to_cents(), -1000);
            assert_eq!(chunk[1].amount.to_cents(), 2000);
            assert_eq!(chunk[2].amount.to_cents(), -3000);
            assert_eq!(chunk[3].amount.to_cents(), -4000);
            assert_eq!(chunk[0].counterparty, "");
            assert!(chunk[0].description.contains("SYNTHETIC-A"));
            assert_eq!(chunk[3].counterparty, "测试商户");
            assert!(chunk[3].description.contains("SYNTHETIC-D"));
        }
    }
}

#[test]
fn icbc_pdf_native_reference_columns_are_page_local_and_preserve_following_fields() {
    let page = |reference_headers: [&'static str; 2], row: [&'static str; 7]| {
        let [first_reference, second_reference] = reference_headers;
        let header = [
            "交易日期",
            "对方户名",
            first_reference,
            second_reference,
            "收入/支出金额",
            "摘要",
            "对方账号",
        ];
        let columns = [40., 150., 260., 370., 480., 590., 700.];
        columns
            .into_iter()
            .zip(header)
            .map(|(x, text)| (x, 700., text))
            .chain(
                columns
                    .into_iter()
                    .zip(row)
                    .map(|(x, text)| (x, 680., text)),
            )
            .collect::<Vec<pdf_support::PdfRun<'static>>>()
    };
    let duplicate = page(
        ["交易流水号", "交易流水号"],
        [
            "2026-02-01",
            "合成商户",
            "REF-DUPLICATE",
            "REF-DUPLICATE",
            "-12.34",
            "合成支出摘要",
            "SYNTHETIC-ACCOUNT-A",
        ],
    );
    let unique = page(
        ["参考交易流水号", "交易流水号"],
        [
            "2026-02-02",
            "合成付款方",
            "REF-NEAR-NAME",
            "REF-UNIQUE",
            "+56.78",
            "合成收入摘要",
            "SYNTHETIC-ACCOUNT-B",
        ],
    );
    // Put the ambiguous page first so its header cannot govern the next page.
    let bytes = pdf_support::pdf(&[duplicate, unique], false, None);

    for requested in ["auto", "icbc"] {
        let parsed = parse_dedicated_import_bytes("icbc.pdf", &bytes, requested)
            .expect("both ICBC pages must match");
        assert_eq!(parsed.parser_id, "icbc", "{requested}");
        assert_eq!(parsed.bills.len(), 2, "{requested}");
        let actual = parsed
            .bills
            .iter()
            .map(|bill| {
                (
                    bill.date.as_str(),
                    bill.counterparty.as_str(),
                    bill.transaction_id.as_str(),
                    bill.amount.to_cents(),
                    bill.description.as_str(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            [
                (
                    "2026-02-01 00:00:00",
                    "合成商户",
                    "",
                    -1234,
                    "合成支出摘要 | 合成商户 | 支出 | SYNTHETIC-ACCOUNT-A",
                ),
                (
                    "2026-02-02 00:00:00",
                    "合成付款方",
                    "REF-UNIQUE",
                    5678,
                    "合成收入摘要 | 合成付款方 | 收入 | SYNTHETIC-ACCOUNT-B",
                ),
            ],
            "{requested}"
        );
    }
}

#[test]
fn icbc_pdf_rejects_unrecognized_pages_and_conflicting_headers_without_partial_bills() {
    let good = pdf_support::sparse_statement();
    let other = vec![(100., 700., "非账单文档"), (200., 680., "测试")];
    for pages in [vec![other.clone()], vec![good.clone(), other]] {
        let selected = parse_dedicated_import_bytes_with_decision(
            "icbc.pdf",
            &pdf_support::pdf(&pages, false, None),
            "auto",
        );
        assert!(selected.parsed.is_none());
        assert_eq!(selected.decision.error_code(), None);
    }
    let mut conflict = good.clone();
    conflict.extend([
        (100., 600., "交易日期"),
        (240., 600., "收入/支出金额"),
        (380., 600., "对方户名"),
    ]);
    assert!(parse_dedicated_import_bytes(
        "icbc.pdf",
        &pdf_support::pdf(&[conflict], false, None),
        "auto"
    )
    .is_none());
    let mut with_footer = good;
    with_footer.extend([
        (10., 500., "页脚"),
        (150., 500., "甲"),
        (290., 500., "乙"),
        (430., 500., "丙"),
        (570., 500., "丁"),
    ]);
    assert_eq!(
        parse_dedicated_import_bytes(
            "icbc.pdf",
            &pdf_support::pdf(&[with_footer], false, None),
            "auto"
        )
        .unwrap()
        .bills
        .len(),
        4
    );
    assert_eq!(
        detect_dedicated_import_bytes("broken.pdf", b"%PDF-broken", "auto").error_code(),
        Some("invalid_pdf")
    );
}

#[test]
fn pdf_password_is_an_opaque_string_at_the_parser_boundary() {
    for password in [" fixture-pass ", "   ", ""] {
        let bytes = pdf_support::pdf(&[pdf_support::sparse_statement()], false, Some(password));
        let selected =
            bill_analyser_parsers::parse_dedicated_import_bytes_with_decision_and_pdf_password(
                "icbc.pdf",
                &bytes,
                "auto",
                Some(password),
            );
        assert_eq!(selected.parsed.unwrap().bills.len(), 4);
        let wrong =
            bill_analyser_parsers::parse_dedicated_import_bytes_with_decision_and_pdf_password(
                "icbc.pdf",
                &bytes,
                "auto",
                Some("wrong"),
            );
        if password.is_empty() {
            // An empty user password permits opening without authentication.
            assert_eq!(wrong.parsed.unwrap().bills.len(), 4);
        } else {
            assert_eq!(wrong.decision.error_code(), Some("pdf_password_required"));
        }
    }
}

#[derive(Debug, Deserialize)]
struct ParserGoldenCase {
    sample_family: String,
    parser_id: String,
    class_name: String,
    source_label: String,
    date: String,
    expected_date: String,
    amount: String,
    expected_amount: String,
    transaction_type: String,
    expected_type: String,
    description: String,
    counterparty: String,
    payment_method: String,
    original_category: String,
    expected_tags: Vec<String>,
}

#[test]
fn parser_registry_preserves_current_detection_order_and_metadata() {
    let registry = parser_registry();
    let ids: Vec<&str> = registry.iter().map(|item| item.id).collect();

    assert_eq!(
        ids,
        [
            "wechat",
            "alipay",
            "icbc",
            "cmbc",
            "abc",
            "ccb",
            "qq",
            "cib",
            "cib_credit",
            "jd_finance",
            "boc",
            "ccb_credit",
            "psbc_credit",
            "spdb_credit",
            "boc_credit",
            "bocom_credit",
            "cmb_debit",
            "meituan"
        ]
    );
    assert_eq!(registry[0].name, "微信支付");
    assert_eq!(registry[0].source_label, "微信");
    assert_eq!(registry[0].class_name, "WeChatParser");
    assert_eq!(registry[5].channel_tag, "bank");
    assert_eq!(registry[5].source_label, "建设银行");
    assert_eq!(registry[5].supported_extensions, [".xlsx", ".xls"]);
    assert_eq!(registry[6].name, "QQ钱包");
    assert_eq!(registry[6].class_name, "QQParser");
    assert_eq!(registry[6].channel_tag, "wallet");
    assert_eq!(registry[7].name, "兴业银行");
    assert_eq!(registry[7].class_name, "CIBParser");
    assert_eq!(registry[7].channel_tag, "bank");
    assert_eq!(registry[8].name, "兴业银行信用卡");
    assert_eq!(registry[8].class_name, "CIBCreditParser");
    assert_eq!(registry[8].channel_tag, "credit_card");
    assert_eq!(registry[9].name, "京东金融");
    assert_eq!(registry[9].source_label, "京东金融");
    assert_eq!(registry[9].class_name, "JdFinanceParser");
    assert_eq!(registry[9].channel_tag, "wallet");
    assert_eq!(registry[9].supported_extensions, [".csv"]);
    assert_eq!(registry[10].name, "中国银行");
    assert_eq!(registry[10].source_label, "中国银行");
    assert_eq!(registry[10].class_name, "BocParser");
    assert_eq!(registry[10].channel_tag, "bank");
    assert_eq!(registry[10].supported_extensions, [".csv"]);

    assert_eq!(registry[16].name, "招商银行");
    assert_eq!(registry[16].source_label, "招商银行");
    assert_eq!(registry[16].class_name, "CmbDebitParser");
    assert_eq!(registry[16].channel_tag, "bank");
    assert_eq!(registry[16].supported_extensions, [".pdf"]);
    assert_eq!(registry[17].name, "美团");
    assert_eq!(registry[17].source_label, "美团");
    assert_eq!(registry[17].class_name, "MeituanParser");
    assert_eq!(registry[17].channel_tag, "wallet");
    assert_eq!(registry[17].supported_extensions, [".csv"]);

    for info in registry {
        let aliased_id = format!(" {} ", info.id.to_ascii_uppercase());
        assert_eq!(parser_source_label(&aliased_id), info.source_label);
        // The registered source wins over a misleading payment description.
        assert_eq!(
            build_parser_tags(&aliased_id, "信用卡 微信钱包 银行", ""),
            [
                format!("parser:{}", info.id),
                format!("channel:{}", info.channel_tag)
            ]
        );
        let result = detect_dedicated_import_bytes("statement.csv", b"invalid", info.id);
        assert_eq!(result.status, "no_match");
        assert_eq!(
            result.reason,
            "No dedicated Rust parser matched the uploaded file"
        );
    }
    assert_eq!(parser_source_label("  GENERIC "), "通用来源");
    assert_eq!(parser_source_label(" Unregistered "), "unregistered");
    assert_eq!(parser_source_label("  "), "");
}

#[test]
fn renamed_wallet_files_require_source_evidence_beyond_generic_headers() {
    let alipay = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n",
        "2026-01-02 03:04:05,测试商户,测试商品,支出,12.34,MOCK-A1,MOCK-M1\n",
    );
    for filename in ["wechat.csv", "支付宝.csv", "statement.csv"] {
        let result =
            parse_dedicated_import_bytes_with_decision(filename, alipay.as_bytes(), "auto");
        assert_eq!(result.decision.conflict_group, Vec::<String>::new());
        assert_eq!(result.parsed.unwrap().parser_id, "alipay");
        assert!(parse_dedicated_import_bytes(filename, alipay.as_bytes(), "wechat").is_none());
    }

    let generic =
        "交易时间,交易对方,商品,收/支,金额(元)\n2026-01-02 03:04:05,测试商户,测试商品,支出,12.34\n";
    assert_eq!(
        detect_dedicated_import_bytes("wechat.csv", generic.as_bytes(), "auto").status,
        "no_match"
    );

    let header_only = concat!(
        "交易时间,交易类型,交易对方,商品,收/支,金额(元),支付方式,当前状态,交易单号,商户单号,备注\n",
        "2026-01-02 03:04:05,商户消费,QQ钱包,测试商品,支出,12.34,零钱,支付成功,MOCK-W1,MOCK-M1,/\n",
    );
    let parsed =
        parse_dedicated_import_bytes("支付宝.csv", header_only.as_bytes(), "auto").unwrap();
    assert_eq!(parsed.parser_id, "wechat");
    assert_eq!(parsed.bills[0].amount.to_cents(), -1234);

    for signature in ["交易单号", "商户单号"] {
        let near_match = header_only.replace(signature, &format!("原{signature}"));
        assert!(
            parse_dedicated_import_bytes("wechat.csv", near_match.as_bytes(), "auto").is_none()
        );
    }
    let qq_rows = header_only.replace("金额(元)", "金额（元）");
    for title in ["　QQ钱包账单明细", ",QQ钱包账单明细"] {
        let qq_csv = format!("{title}\n{qq_rows}");
        let parsed =
            parse_dedicated_import_bytes("statement.csv", qq_csv.as_bytes(), "auto").unwrap();
        assert_eq!(parsed.parser_id, "qq");
    }
    let with_banner = format!(
        "微信支付账单明细\n{}",
        header_only.replace("金额(元)", "金额（元）")
    );
    let parsed =
        parse_dedicated_import_bytes("qq-wallet.csv", with_banner.as_bytes(), "auto").unwrap();
    assert_eq!(parsed.parser_id, "wechat");
    assert_eq!(parsed.bills[0].amount.to_cents(), -1234);
    assert!(parse_dedicated_import_bytes("qq-wallet.csv", with_banner.as_bytes(), "qq").is_none());

    let conflicting_banners = format!(
        "QQ钱包账单明细\n{}",
        with_banner.replace(",QQ钱包,", ",支付宝,")
    );
    assert_eq!(
        detect_dedicated_import_bytes("statement.csv", conflicting_banners.as_bytes(), "auto")
            .status,
        "no_match"
    );
}

const ALIPAY_TITLE: &str = "支付宝交易记录明细查询";
const WECHAT_TITLE: &str = "微信支付账单明细";
const QQ_TITLE: &str = "QQ钱包账单明细";
const WALLET_HEADER: &str =
    "交易时间,交易类型,交易对方,商品,收/支,金额（元）,支付方式,当前状态,交易单号,商户单号,备注";
const WALLET_ROW: &str = "2026-01-02 03:04:05,商户消费,合成商户,合成商品,支出,12.34,零钱,支付成功,SYNTHETIC-1,SYNTHETIC-M1,/";

fn assert_wallet_no_match(csv: &str, filename: &str, requested: &str) {
    let result = parse_dedicated_import_bytes_with_decision(filename, csv.as_bytes(), requested);
    assert_eq!(
        result.decision.status, "no_match",
        "{requested} {filename}: {csv}"
    );
    assert!(result.decision.candidates.is_empty());
    assert!(
        result.parsed.is_none(),
        "no StandardBill from rejected source evidence"
    );
}

#[test]
fn conflicting_wallet_titles_produce_no_dedicated_candidate_in_either_order() {
    for titles in [
        vec![ALIPAY_TITLE, WECHAT_TITLE],
        vec![WECHAT_TITLE, ALIPAY_TITLE],
        vec![ALIPAY_TITLE, QQ_TITLE],
        vec![QQ_TITLE, ALIPAY_TITLE],
        vec![WECHAT_TITLE, QQ_TITLE],
        vec![QQ_TITLE, WECHAT_TITLE],
        vec![WECHAT_TITLE, QQ_TITLE, ALIPAY_TITLE, WECHAT_TITLE],
    ] {
        let csv = format!("{}\n{WALLET_HEADER}\n{WALLET_ROW}", titles.join("\n"));
        for filename in ["statement.csv", "qq-wallet.csv", "wechat.txt", "alipay.csv"] {
            for requested in ["auto", "wechat", "qq", "alipay"] {
                assert_wallet_no_match(&csv, filename, requested);
            }
        }
    }
}

#[test]
fn alipay_title_excludes_wechat_columns_and_qq_filename_as_wallet_owners() {
    for header in [
        WALLET_HEADER.to_string(),
        WALLET_HEADER.replace("金额（元）", "金额(元)"),
    ] {
        let csv = format!("{ALIPAY_TITLE}\n{header}\n{WALLET_ROW}");
        for neighbor in ["wechat", "qq"] {
            assert_wallet_no_match(&csv, "qq-wallet.csv", neighbor);
        }
        // This is also a valid Alipay query header; rejecting *all* adapters is not required.
        let decision = detect_dedicated_import_bytes("qq-wallet.csv", csv.as_bytes(), "auto");
        assert_eq!(decision.selected_parser_id.as_deref(), Some("alipay"));
    }
}

#[test]
fn wallet_text_preserves_titled_source_across_supported_delimiters() {
    // These synthetic fixtures have no quoted fields; replacing commas changes only separators.
    assert!(!WALLET_HEADER.contains('"'));
    assert!(!WALLET_ROW.contains('"'));
    let alipay_header = WALLET_HEADER.replace("交易单号", "交易订单号");
    for (id, title, header) in [
        ("wechat", WECHAT_TITLE, WALLET_HEADER),
        ("qq", QQ_TITLE, WALLET_HEADER),
        ("alipay", ALIPAY_TITLE, alipay_header.as_str()),
    ] {
        for (delimiter, extension) in [(",", "csv"), ("\t", "txt"), (";", "csv")] {
            let text = format!("{title}\n{header}\n{WALLET_ROW}").replace(',', delimiter);
            for foreign in ["wechat", "qq", "alipay"]
                .into_iter()
                .filter(|&other| other != id)
            {
                let filename = format!("{foreign}.{extension}");
                for requested in ["auto", id] {
                    let result = parse_dedicated_import_bytes_with_decision(
                        &filename,
                        text.as_bytes(),
                        requested,
                    );
                    assert_eq!(result.decision.status, "matched");
                    assert_eq!(result.decision.selected_parser_id.as_deref(), Some(id));
                    let [candidate] = result.decision.candidates.as_slice() else {
                        panic!("unique {id} owner for {delimiter:?} in {filename}");
                    };
                    assert_eq!(candidate.parser_id, id);
                    assert_eq!(candidate.parsed_count, 1);
                    let parsed = result.parsed.expect("titled wallet");
                    assert_eq!(parsed.parser_id, id);
                    let [bill] = parsed.bills.as_slice() else {
                        panic!("one transaction for {id} in {filename}");
                    };
                    assert_eq!(bill.source_account_id, id);
                    assert_eq!(bill.amount.to_cents(), -1234);
                    assert_eq!(bill.transaction_id, "SYNTHETIC-1");
                }
                assert_wallet_no_match(&text, &filename, foreign);
            }
        }
    }
}

#[test]
fn wallet_native_product_and_remark_remain_distinct_without_changing_standard_wire() {
    let alipay_header = "交易时间,交易分类,交易对方,商品名称,收/支,金额(元),收/付款方式,交易状态,交易订单号,商家订单号,备注";
    let row = "2040-01-02 03:04:05,合成分类,合成商户,合成商品,支出,12.34,合成付款方式,支付成功,SYNTHETIC-1,SYNTHETIC-M1,合成尾注";
    for (id, title, header, description) in [
        (
            "alipay",
            ALIPAY_TITLE,
            alipay_header,
            "合成商品 | 合成商户 | 合成尾注 | 合成付款方式 | 合成分类 | 支出",
        ),
        (
            "wechat",
            WECHAT_TITLE,
            WALLET_HEADER,
            "合成商户 | 合成商品 | 合成尾注 | 合成付款方式 | 合成分类 | 支出",
        ),
    ] {
        let csv = format!("{title}\n{header}\n{row}");
        let parsed = parse_dedicated_import_bytes("statement.csv", csv.as_bytes(), "auto").unwrap();
        assert_eq!(parsed.parser_id, id);
        let [bill] = parsed.bills.as_slice() else {
            panic!("one native {id} transaction");
        };
        let observation = bill.observed_native_product_remark.as_ref().unwrap();
        assert_eq!(observation.product.as_deref(), Some("合成商品"));
        assert_eq!(observation.remark.as_deref(), Some("合成尾注"));
        assert_eq!(bill.amount.to_cents(), -1234);
        let wire = serde_json::to_value(bill).unwrap();
        assert_eq!(
            wire,
            json!({
                "date": "2040-01-02 03:04:05",
                "amount": -12.34,
                "type": "支出",
                "description": description,
                "source_account_id": id,
                "counterparty": "合成商户",
                "payment_method": "合成付款方式",
                "parser_tags": [format!("parser:{id}"), "channel:wallet".to_owned()],
                "original_type": "支出",
                "original_category": "合成分类",
                "transaction_id": "SYNTHETIC-1",
                "merchant_id": "SYNTHETIC-M1",
                "status": "支付成功",
                "main_category": "",
                "sub_category": "",
            })
        );
        let mut injected = wire.clone();
        injected["observed_native_product_remark"] =
            json!({"product": "伪造商品", "remark": "伪造备注"});
        let serde_bill: StandardBill = serde_json::from_value(injected.clone()).unwrap();
        for restored in [serde_bill, StandardBill::from_json_value(&injected)] {
            assert!(restored.observed_native_product_remark.is_none());
            assert_eq!(serde_json::to_value(restored).unwrap(), wire);
        }

        let native_product_header = if id == "alipay" {
            "商品名称"
        } else {
            "商品"
        };
        for (header, row, product, remark) in [
            (
                header.replace(native_product_header, "原商品"),
                row.to_owned(),
                None,
                Some("合成尾注"),
            ),
            (
                header.replace("备注", "原备注"),
                row.to_owned(),
                Some("合成商品"),
                None,
            ),
            (
                header.to_owned(),
                row.replace("合成商品", " ").replace("合成尾注", " "),
                None,
                None,
            ),
        ] {
            let csv = format!("{title}\n{header}\n{row}");
            let parsed =
                parse_dedicated_import_bytes("statement.csv", csv.as_bytes(), "auto").unwrap();
            assert_eq!(parsed.parser_id, id);
            let [bill] = parsed.bills.as_slice() else {
                panic!("one native {id} transaction with missing metadata");
            };
            let observation = bill.observed_native_product_remark.as_ref();
            assert_eq!(observation.is_some(), product.is_some() || remark.is_some());
            assert_eq!(
                observation.and_then(|value| value.product.as_deref()),
                product
            );
            assert_eq!(
                observation.and_then(|value| value.remark.as_deref()),
                remark
            );
        }
    }

    let bank = post_process_raw_bills(
        "icbc",
        &[RawBill {
            date: "2040-01-02 03:04:05".to_owned(),
            amount: "12.34".to_owned(),
            description: "合成摘要".to_owned(),
            goods: "合成商品".to_owned(),
            remark: "合成尾注".to_owned(),
            ..Default::default()
        }],
    );
    assert_eq!(bank.len(), 1);
    assert!(bank[0].observed_native_product_remark.is_none());
    assert_eq!(bank[0].description, "合成摘要 | 合成商品 | 合成尾注");
}

#[test]
fn wallet_native_reference_aliases_abstain_on_duplicate_columns() {
    for (id, title, native, merchant, category, goods, payment, status) in [
        (
            "wechat",
            WECHAT_TITLE,
            "交易单号",
            "商户单号",
            "交易类型",
            "商品",
            "支付方式",
            "当前状态",
        ),
        (
            "qq",
            QQ_TITLE,
            "交易单号",
            "商户单号",
            "交易类型",
            "商品",
            "支付方式",
            "当前状态",
        ),
        (
            "alipay",
            ALIPAY_TITLE,
            "交易订单号",
            "商家订单号",
            "交易分类",
            "商品说明",
            "收/付款方式",
            "交易状态",
        ),
    ] {
        let cleaned_duplicate = format!(" {native} ");
        let near_name = format!("原{native}");
        let mut cases = vec![
            ("unique", vec![native], vec!["REF-1"], Some("REF-1")),
            (
                "equal duplicates",
                vec![native, native],
                vec!["REF-1", "REF-1"],
                Some(""),
            ),
            (
                "different duplicates after cleaning",
                vec![native, cleaned_duplicate.as_str()],
                vec!["REF-1", "REF-2"],
                Some(""),
            ),
            ("missing", vec![], vec![], (id != "qq").then_some("")),
            (
                "near name only",
                vec![near_name.as_str()],
                vec!["NEAR-1"],
                (id != "qq").then_some(""),
            ),
        ];
        if id == "alipay" {
            cases.extend([
                (
                    "unique alternate",
                    vec!["交易号"],
                    vec!["ALT-1"],
                    Some("ALT-1"),
                ),
                (
                    "distinct aliases in reverse order",
                    vec!["交易号", native],
                    vec!["ALT-1", "REF-1"],
                    Some("REF-1"),
                ),
                (
                    "duplicate preferred with alternate",
                    vec![native, "交易号", cleaned_duplicate.as_str()],
                    vec!["REF-1", "ALT-1", "REF-2"],
                    Some(""),
                ),
                (
                    "duplicate alternate with preferred",
                    vec!["交易号", native, " 交易号 "],
                    vec!["ALT-1", "REF-1", "ALT-2"],
                    Some(""),
                ),
                (
                    "equal alternate duplicates",
                    vec!["交易号", "交易号"],
                    vec!["ALT-1", "ALT-1"],
                    Some(""),
                ),
            ]);
        }
        for (case, reference_headers, reference_values, expected_reference) in cases {
            // All transaction fields except the date follow the reference columns: suppressing
            // a duplicate must not shift the remaining physical column indexes.
            let rows = [
                vec![title],
                [
                    &["交易时间"][..],
                    &reference_headers,
                    &[
                        merchant,
                        category,
                        "交易对方",
                        goods,
                        "收/支",
                        "金额（元）",
                        payment,
                        status,
                        "备注",
                    ],
                ]
                .concat(),
                [
                    &["2026-02-01 08:15:00"][..],
                    &reference_values,
                    &[
                        "MERCHANT-1",
                        "合成分类",
                        "合成商户",
                        "合成商品",
                        "支出",
                        "12.34",
                        "合成付款方式",
                        "支付成功",
                        "合成尾注",
                    ],
                ]
                .concat(),
            ];
            let csv = rows
                .iter()
                .map(|row| row.join(","))
                .collect::<Vec<_>>()
                .join("\n");
            let mut formats = vec![("CSV", "statement.csv", csv.into_bytes())];
            if id == "wechat" {
                formats.extend([
                    ("XLSX", "statement.xlsx", statement_xlsx(&rows)),
                    ("HTML as XLS", "statement.xls", statement_html_as_xls(&rows)),
                ]);
            }
            for (format, filename, bytes) in formats {
                for requested in ["auto", id] {
                    let context = format!("{id}/{format}/{case}/{requested}");
                    let result =
                        parse_dedicated_import_bytes_with_decision(filename, &bytes, requested);
                    let Some(reference) = expected_reference else {
                        // QQ's source-specific header requires an exact native reference column.
                        assert_eq!(result.decision.status, "no_match", "{context}");
                        assert!(result.parsed.is_none(), "{context}");
                        continue;
                    };
                    assert_eq!(result.decision.status, "matched", "{context}");
                    assert_eq!(
                        result.decision.selected_parser_id.as_deref(),
                        Some(id),
                        "{context}"
                    );
                    let parsed = result
                        .parsed
                        .unwrap_or_else(|| panic!("{context}: must match wallet"));
                    assert_eq!(parsed.parser_id, id, "{context}");
                    let [bill] = parsed.bills.as_slice() else {
                        panic!("{context}: expected one transaction");
                    };
                    assert_eq!(bill.date, "2026-02-01 08:15:00", "{context}");
                    assert_eq!(bill.transaction_id, reference, "{context}");
                    assert_eq!(bill.merchant_id, "MERCHANT-1", "{context}");
                    assert_eq!(bill.amount.to_cents(), -1234, "{context}");
                    assert_eq!(bill.transaction_type, "支出", "{context}");
                    assert_eq!(bill.original_type, "支出", "{context}");
                    assert_eq!(bill.source_account_id, id, "{context}");
                    assert_eq!(bill.counterparty, "合成商户", "{context}");
                    assert_eq!(bill.payment_method, "合成付款方式", "{context}");
                    assert_eq!(bill.status, "支付成功", "{context}");
                    assert_eq!(bill.original_category, "合成分类", "{context}");
                    assert!(bill.description.contains("合成商品"), "{context}");
                    assert!(bill.description.contains("合成尾注"), "{context}");
                }
            }
        }
    }
}

#[test]
fn rejected_wallet_table_cannot_restart_source_detection_in_its_body() {
    // Shared header is sufficient for none of the three without a banner or filename hint.
    for title in [WECHAT_TITLE, QQ_TITLE, ALIPAY_TITLE] {
        let csv = format!("{WALLET_HEADER}\n{WALLET_ROW}\n{title}\n{WALLET_HEADER}\n{WALLET_ROW}");
        for requested in ["auto", "wechat", "qq", "alipay"] {
            assert_wallet_no_match(&csv, "statement.csv", requested);
        }
    }
}

#[test]
fn wallet_brands_in_accounts_and_titles_after_another_wallet_header_do_not_grant_identity() {
    for detail in ["支付宝账户：合成测试账户", "支付宝（中国）网络技术有限公司"]
    {
        let csv = format!("{WECHAT_TITLE}\n{detail}\n说明：请按交易时间和收/支核对\n{WALLET_HEADER}\n{WALLET_ROW}");
        for requested in ["auto", "wechat"] {
            let parsed =
                parse_dedicated_import_bytes_with_decision("alipay.csv", csv.as_bytes(), requested)
                    .parsed
                    .expect("account metadata must not contradict a WeChat export title");
            assert_eq!(parsed.parser_id, "wechat");
        }
        assert_wallet_no_match(&csv, "alipay.csv", "alipay");

        let without_title = format!("{detail}\n{WALLET_HEADER}\n{WALLET_ROW}");
        for requested in ["auto", "alipay"] {
            assert_wallet_no_match(&without_title, "alipay.csv", requested);
        }
    }

    // A genuine titleless WeChat header uses 收支类型 and ASCII parentheses.
    // Neither Alipay nor QQ accepts those columns as its own query header.
    let wechat_header = WALLET_HEADER
        .replace("收/支", "收支类型")
        .replace("金额（元）", "金额(元)");
    for (neighbor, late_title) in [("alipay", ALIPAY_TITLE), ("qq", QQ_TITLE)] {
        let csv =
            format!("{wechat_header}\n{WALLET_ROW}\n{late_title}\n{WALLET_HEADER}\n{WALLET_ROW}");
        assert_wallet_no_match(&csv, "statement.csv", neighbor);
        for requested in ["auto", "wechat"] {
            let result = parse_dedicated_import_bytes_with_decision(
                "statement.csv",
                csv.as_bytes(),
                requested,
            );
            let parsed = result
                .parsed
                .expect("the original WeChat table still matches");
            assert_eq!(parsed.parser_id, "wechat");
            assert_eq!(parsed.bills[0].transaction_id, "SYNTHETIC-1");
        }
    }
}

#[test]
fn quoted_wallet_preamble_continuations_are_not_titles_or_table_headers() {
    let header = WALLET_HEADER.replace("金额（元）", "金额(元)");
    for quoted_note in [
        format!("\"说明\n{ALIPAY_TITLE}\n结束\""),
        format!("\"说明\n{ALIPAY_TITLE}\n{header}\n结束\""),
    ] {
        let csv = format!("{quoted_note}\n{header}\n{WALLET_ROW}");
        assert_wallet_no_match(&csv, "alipay.csv", "alipay");
        let result =
            parse_dedicated_import_bytes_with_decision("alipay.csv", csv.as_bytes(), "auto");
        match result.decision.status.as_str() {
            "matched" => assert_eq!(result.parsed.unwrap().parser_id, "wechat"),
            "no_match" => assert!(result.parsed.is_none()),
            other => panic!("quoted metadata cannot create a new candidate: {other}"),
        }
    }

    // Without a real header after the note, its internal column list cannot start a table.
    let false_table = format!("\"说明\n{header}\n结束\"\n{WALLET_ROW}");
    for requested in ["auto", "wechat"] {
        assert_wallet_no_match(&false_table, "statement.csv", requested);
    }

    // Once the real table starts, multiline goods are still one CSV field of one bill.
    let row = WALLET_ROW.replace(
        "合成商品",
        &format!("\"合成商品\n{ALIPAY_TITLE}\n合成尾注\""),
    );
    let csv = format!("{WECHAT_TITLE}\n{header}\n{row}");
    let parsed = parse_dedicated_import_bytes_with_decision("alipay.csv", csv.as_bytes(), "auto")
        .parsed
        .expect("real WeChat export with multiline goods");
    assert_eq!(parsed.parser_id, "wechat");
    let [bill] = parsed.bills.as_slice() else {
        panic!("one logical transaction")
    };
    assert_eq!(bill.amount.to_cents(), -1234);
    assert_eq!(bill.transaction_id, "SYNTHETIC-1");
    assert!(bill.description.contains("合成尾注"));
}

#[test]
fn wechat_csv_preserves_exact_embedded_lf_and_crlf_goods() {
    let header = WALLET_HEADER.replace("金额（元）", "金额(元)");
    for newline in ["\n", "\r\n"] {
        let goods = format!("合成商品{newline}{ALIPAY_TITLE}{newline}合成尾注");
        let row = WALLET_ROW.replace("合成商品", &format!("\"{goods}\""));
        let csv = format!("{WECHAT_TITLE}{newline}{header}{newline}{row}{newline}");
        for requested in ["auto", "wechat"] {
            let parsed = parse_dedicated_import_bytes("alipay.csv", csv.as_bytes(), requested)
                .expect("known WeChat export with multiline goods");
            assert_eq!(parsed.parser_id, "wechat");
            let [bill] = parsed.bills.as_slice() else {
                panic!("one logical WeChat transaction for {newline:?}/{requested}");
            };
            let observation = bill.observed_native_product_remark.as_ref().unwrap();
            assert_eq!(observation.product.as_deref(), Some(goods.as_str()));
            assert_eq!(bill.amount.to_cents(), -1234);
            assert_eq!(bill.transaction_id, "SYNTHETIC-1");
            assert_eq!(bill.merchant_id, "SYNTHETIC-M1");
        }
    }
}

#[test]
fn consistent_wallet_banners_and_titleless_signatures_preserve_trade_evidence() {
    let wechat_header = WALLET_HEADER.replace("金额（元）", "金额(元)");
    let qq_neutral = WALLET_ROW.replace(",支出,", ",不计收支,");
    for (id, title, filename, header) in [
        ("wechat", WECHAT_TITLE, "qq-wallet.csv", WALLET_HEADER),
        ("qq", QQ_TITLE, "wechat.csv", WALLET_HEADER),
        ("wechat", "", "statement.csv", wechat_header.as_str()),
        ("qq", "", "qq-wallet.csv", WALLET_HEADER),
    ] {
        let mut csv = format!("\u{feff},\"{title}\"\r\n{title}\r\n说明：支付宝只是这里的支付渠道\r\n{header}\r\n{WALLET_ROW}\r\n");
        if id == "qq" {
            csv.push_str(&qq_neutral);
        }
        let parsed = parse_dedicated_import_bytes_with_decision(filename, csv.as_bytes(), "auto")
            .parsed
            .expect("unique wallet");
        assert_eq!(parsed.parser_id, id);
        let [bill] = parsed.bills.as_slice() else {
            panic!("one surviving expense for {id}")
        };
        assert_eq!(bill.amount.to_cents(), -1234);
        assert_eq!(bill.transaction_id, "SYNTHETIC-1");
        assert_eq!(bill.merchant_id, "SYNTHETIC-M1");
        assert_eq!(bill.status, "支付成功");
        assert_eq!(bill.source_account_id, id);
    }
    for (header, title) in [
        ("交易时间", ALIPAY_TITLE),
        ("交易创建时间", "----Alipay交易明细"),
    ] {
        let csv = format!("\u{feff},\"{title}\"\r\n{title}\r\n{header},交易对方,商品名称,收/支,金额（元）,交易号\r\n2026-01-02 03:04:05,测试商户,充值,不计收支,12.34,SYNTHETIC-IN");
        let parsed =
            parse_dedicated_import_bytes_with_decision("wechat.csv", csv.as_bytes(), "auto")
                .parsed
                .expect("unique Alipay");
        assert_eq!(parsed.parser_id, "alipay");
        assert_eq!(parsed.bills.len(), 1);
        assert_eq!(parsed.bills[0].original_type, "不计收支");
        assert_eq!(parsed.bills[0].amount.to_cents(), 1234);
    }
}

#[test]
fn alipay_gbk_export_info_and_account_require_complete_wallet_evidence() {
    let parse = |preamble: &str| {
        let csv = format!(
            "{preamble}\r\n交易时间,交易分类,交易对方,对方账号,商品说明,收/支,金额,收/付款方式,交易状态,交易订单号,商家订单号,备注,\r\n\
             2031-04-19 07:21:36,测试分类,合成商户,TEST-PEER,测试商品,支出,8.73,余额,交易成功,TEST-ORDER,TEST-SHOP,测试备注,"
        );
        let (bytes, _, had_errors) = encoding_rs::GBK.encode(&csv);
        assert!(!had_errors);
        parse_dedicated_import_bytes_with_decision("statement.csv", &bytes, "auto")
    };
    let export = "导出信息：";
    let account = "支付宝账户：TEST-ACCOUNT";
    let preamble = format!("{export}\r\n{account}");
    let selected = parse(&preamble);
    assert_eq!(selected.decision.status, "matched");
    let parsed = selected.parsed.expect("complete Alipay export evidence");
    assert_eq!(parsed.parser_id, "alipay");
    assert_eq!(parsed.bills.len(), 1);
    let bill = &parsed.bills[0];
    assert_eq!(bill.date, "2031-04-19 07:21:36");
    assert_eq!(bill.amount.to_cents(), -873);
    assert_eq!(bill.transaction_id, "TEST-ORDER");

    for rejected in [
        export.to_owned(),
        account.to_owned(),
        format!("{export}\r\n银行账户：TEST-ACCOUNT"),
        format!("{preamble}\r\n{WECHAT_TITLE}"),
        format!("{preamble}\r\n{QQ_TITLE}"),
    ] {
        let result = parse(&rejected);
        assert_eq!(result.decision.status, "no_match", "{rejected}");
        assert!(result.decision.candidates.is_empty());
        assert!(result.parsed.is_none());
    }
}

#[test]
fn alipay_query_descriptions_prefer_product_details_and_keep_legacy_names() {
    let current = format!(
        "{ALIPAY_TITLE}\n交易时间,交易对方,商品名称,商品说明,收/支,金额,交易状态,交易订单号,备注\n\
         2026-01-02 03:04:05,合成书店,不应采用的商品名,合成商品说明,支出,8.73,交易成功,TEST-DETAIL,合成商品说明\n\
         2026-01-03 03:04:05,合成商户,兼容商品名,,收入,12.34,交易成功,TEST-FALLBACK,合成商户\n"
    );
    let legacy = format!(
        "{ALIPAY_TITLE}\n交易号,交易创建时间,交易对方,商品名称,金额（元）,收/支,交易状态,备注\n\
         TEST-LEGACY,2026-01-04 03:04:05,旧版合成商户,旧版商品名,5.67,支出,交易成功,合成备注\n"
    );
    for (csv, expected) in [
        (
            current,
            &[
                (
                    "TEST-DETAIL",
                    -873,
                    "支出",
                    "合成商品说明 | 合成书店 | 支出",
                ),
                (
                    "TEST-FALLBACK",
                    1234,
                    "收入",
                    "兼容商品名 | 合成商户 | 收入",
                ),
            ][..],
        ),
        (
            legacy,
            &[(
                "TEST-LEGACY",
                -567,
                "支出",
                "旧版商品名 | 旧版合成商户 | 合成备注 | 支出",
            )][..],
        ),
    ] {
        let parsed = parse_dedicated_import_bytes("statement.csv", csv.as_bytes(), "auto")
            .expect("Alipay query export");
        assert_eq!(parsed.parser_id, "alipay");
        assert_eq!(parsed.bills.len(), expected.len());
        for (bill, &(transaction_id, cents, direction, description)) in
            parsed.bills.iter().zip(expected)
        {
            assert_eq!(bill.transaction_id, transaction_id);
            assert_eq!(bill.amount.to_cents(), cents, "{transaction_id}");
            assert_eq!(bill.transaction_type, direction, "{transaction_id}");
            assert_eq!(bill.status, "交易成功", "{transaction_id}");
            assert_eq!(bill.description, description, "{transaction_id}");
        }
    }
}

#[test]
fn alipay_neutral_exports_preserve_rows_and_provenance() {
    for (date_header, amount_header) in [("交易时间", "金额"), ("交易创建时间", "金额（元）")]
    {
        let csv = format!(
            "支付宝交易记录明细查询\n{date_header},交易对方,商品名称,收/支,{amount_header},交易号\n\
             2026-01-02 03:04:05,测试用户甲,充值测试,不计收支,12.34,SYNTHETIC-IN\n\
             2026-01-03 03:04:05,测试用户乙,提现测试,不计收支,-5.67,SYNTHETIC-OUT\n\
             2026-01-04 03:04:05,测试商户,消费测试,支出,2.00,SYNTHETIC-EXPENSE\n\
             2026-01-05 03:04:05,测试用户丙,零额,不计收支,0,ZERO\n\
             ,测试用户丁,无日期,不计收支,1,NO-DATE\n"
        );
        let bytes = if date_header == "交易创建时间" {
            encoding_rs::GBK.encode(&csv).0.into_owned()
        } else {
            csv.into_bytes()
        };
        let selection = parse_dedicated_import_bytes_with_decision("alipay.csv", &bytes, "auto");
        assert_eq!(selection.decision.status, "matched");
        let parsed = selection.parsed.expect("unique alipay parser");
        assert_eq!(parsed.parser_id, "alipay");
        assert_eq!(parsed.bills.len(), 3, "valid neutral rows must survive");
        let incoming = &parsed.bills[0];
        assert_eq!(incoming.original_type, "不计收支");
        assert_eq!(incoming.transaction_type, "收入");
        assert_eq!(incoming.amount.to_cents(), 1234);
        assert_eq!(incoming.date, "2026-01-02 03:04:05");
        assert_eq!(incoming.transaction_id, "SYNTHETIC-IN");
        assert!(incoming.description.contains("充值测试"));
        assert_eq!(incoming.source_account_id, "alipay");
        assert!(!incoming.parser_tags.is_empty());
        assert_eq!(parsed.bills[1].original_type, "不计收支");
        assert_eq!(parsed.bills[1].transaction_type, "支出");
        assert_eq!(parsed.bills[1].amount.to_cents(), -567);
        assert_eq!(parsed.bills[2].amount.to_cents(), -200);
        assert!(parse_dedicated_import_bytes("alipay.csv", &bytes, "wechat").is_none());
    }
}

const JD_PREAMBLE: &str = "导出信息：\n京东账号名：SYNTHETIC-JD-ACCOUNT\n";
const JD_HEADER: &str = "交易时间,商户名称,交易说明,金额,收/付款方式,交易状态,收/支";
const JD_EXPENSE: &str = "2026-01-02 03:04:05,测试商户,测试商品,12.34,银行卡,交易成功,支出";

#[test]
fn jd_finance_csv_preserves_gross_debits_refunds_and_source_provenance() {
    let csv = concat!(
        "\u{feff}导出信息：\r\n京东账号名：SYNTHETIC-JD-ACCOUNT\r\n",
        "日期区间：2026-01-01 至 2026-01-03\r\n\r\n",
        "交易时间,商户名称,交易说明,金额,收/付款方式,交易状态,收/支,备注,交易分类\r\n",
        "2026-01-02 00:01:02,测试商户,\"测试,商品\",123.45(已退款3.45),银行卡,交易成功,支出,\"合成,备注\n下一行\",网购\r\n",
        "2026-01-02 00:02:03,测试商户,部分退款,3.45,银行卡,退款成功,不计收支,,网购\r\n",
        "2026-01-02 00:03:04,测试商户,原消费,0.12(已全额退款),余额,交易成功,不计收支,,\r\n",
        "2026-01-02 00:04:05,测试商户,全额退款,0.12,余额,退款成功,不计收支,,\r\n",
        "2026-01-02 00:05:06,测试商户,入账,0.01,余额,交易成功,收入,,\r\n",
        "2026-01-02 00:06:07,测试商户,京东钱包余额充值,0.05,银行卡,交易成功,不计收支,,余额\r\n",
        "2026-01-02 00:07:08,测试商户,京东余额提现,0.03,银行卡,交易成功,不计收支,,余额\r\n",
        "2026-01-02 00:08:09,测试商户,带符号的中性明细,-0.02,银行卡,交易成功,不计收支,,\r\n",
        "2026-01-02 00:09:10,测试商户,带符号的原交易,-0.70(已全额退款),银行卡,交易成功,支出,,\r\n",
    );
    let selected =
        parse_dedicated_import_bytes_with_decision("statement.CSV", csv.as_bytes(), "auto");
    assert_eq!(selected.decision.status, "matched");
    assert_eq!(
        selected.decision.selected_parser_id.as_deref(),
        Some("jd_finance")
    );
    let [candidate] = selected.decision.candidates.as_slice() else {
        panic!("JD Finance must be the only candidate");
    };
    assert_eq!(candidate.parser_label, "京东金融");
    assert!(candidate
        .evidence
        .contains(&"parser_tag=parser:jd_finance".into()));
    let parsed = selected.parsed.unwrap();
    assert_eq!(parsed.parser_id, "jd_finance");
    let expected = [
        ("00:01:02", -12345, "支出", "支出", "交易成功"),
        ("00:02:03", 345, "退款", "不计收支", "退款成功"),
        ("00:03:04", -12, "支出", "不计收支", "交易成功"),
        ("00:04:05", 12, "退款", "不计收支", "退款成功"),
        ("00:05:06", 1, "收入", "收入", "交易成功"),
        ("00:06:07", 5, "收入", "不计收支", "交易成功"),
        ("00:07:08", -3, "支出", "不计收支", "交易成功"),
        ("00:08:09", -2, "支出", "不计收支", "交易成功"),
        ("00:09:10", -70, "支出", "支出", "交易成功"),
    ];
    assert_eq!(parsed.bills.len(), expected.len());
    assert_eq!(candidate.parsed_count, expected.len());
    for (bill, (time, cents, kind, original_kind, status)) in parsed.bills.iter().zip(expected) {
        assert_eq!(bill.date, format!("2026-01-02 {time}"));
        assert_eq!(bill.amount.to_cents(), cents);
        assert_eq!(bill.transaction_type, kind);
        assert_eq!(bill.original_type, original_kind);
        assert_eq!(bill.status, status);
        assert_eq!(bill.counterparty, "测试商户");
        assert_eq!(bill.source_account_id, "jd_finance");
        assert_eq!(bill.parser_tags, ["parser:jd_finance", "channel:wallet"]);
        assert!(bill.transaction_id.is_empty() && bill.merchant_id.is_empty());
        assert!(bill.main_category.is_empty() && bill.sub_category.is_empty());
    }
    let expense = &parsed.bills[0];
    assert_eq!(expense.payment_method, "银行卡");
    assert_eq!(expense.original_category, "网购");
    assert!(expense.description.contains("测试,商品"));
    assert!(expense.description.contains("合成,备注\n下一行"));
    assert!(!serde_json::to_string(&parsed.bills)
        .unwrap()
        .contains("SYNTHETIC-JD-ACCOUNT"));
    assert!(!serde_json::to_string(&selected.decision)
        .unwrap()
        .contains("SYNTHETIC-JD-ACCOUNT"));
}

fn assert_no_jd_finance_match(bytes: &[u8]) {
    for requested in ["auto", "jd_finance"] {
        let selected = parse_dedicated_import_bytes_with_decision("京东金融.csv", bytes, requested);
        assert_eq!(selected.decision.status, "no_match");
        assert!(selected.parsed.is_none());
    }
}

#[test]
fn jd_finance_requires_jd_preamble_utf8_and_exact_columns() {
    for preamble in [
        "",
        "导出信息：\n账号名：SYNTHETIC\n",
        "导出信息：\n京东账号名： \n",
        "账单抬头\n京东账号名：SYNTHETIC\n",
    ] {
        assert_no_jd_finance_match(format!("{preamble}{JD_HEADER}\n{JD_EXPENSE}\n").as_bytes());
    }
    for column in JD_HEADER.split(',') {
        let renamed = JD_HEADER.replace(column, &format!("原{column}"));
        assert_no_jd_finance_match(format!("{JD_PREAMBLE}{renamed}\n{JD_EXPENSE}\n").as_bytes());
    }
    for extra_column in ["交易时间", "交易订单号"] {
        assert_no_jd_finance_match(
            format!("{JD_PREAMBLE}{JD_HEADER},{extra_column}\n{JD_EXPENSE},ignored\n").as_bytes(),
        );
    }
    assert_no_jd_finance_match(format!("{JD_PREAMBLE}{JD_HEADER}\n").as_bytes());
    assert_no_jd_finance_match(
        b"{\"orderId\":\"TEST-1\",\"orderPrice\":12.34,\"orderTime\":\"2026-01-02 03:04:05\"}",
    );
    let csv = format!("{JD_PREAMBLE}{JD_HEADER}\n{JD_EXPENSE}\n");
    assert!(parse_dedicated_import_bytes("statement.txt", csv.as_bytes(), "jd_finance").is_none());
    let gbk = encoding_rs::GBK.encode(&csv).0;
    assert_no_jd_finance_match(&gbk);
}

#[test]
fn jd_finance_rejects_unverified_or_invalid_rows_without_a_partial_import() {
    for row in [
        "2026-01-02 03:04:06,测试商户,测试商品,1.00,余额,交易关闭,支出",
        "2026-01-02 03:04:06,测试商户,测试商品,1.00,余额,,支出",
        "2026-01-02 03:04:06,测试商户,测试商品,1.00,余额,交易成功,转账",
        "2026-01-02 03:04:06,测试商户,余额充值,1.00,余额,交易成功,不计收支",
        "2026-01-02 03:04:06,测试商户,非京东余额提现,1.00,余额,交易成功,不计收支",
        "2026-01-02 03:04:06,测试商户,京东钱包余额充值,-1.00,余额,交易成功,不计收支",
        "2026-01-02 03:04:06,测试商户,退款,-1.00,余额,退款成功,不计收支",
        "2026-01-02 03:04:06,测试商户,退款,1.00(已全额退款),余额,退款成功,不计收支",
        "2026-01-02 03:04:06,测试商户,测试商品,1.00(已退款2.00),余额,交易成功,支出",
        "2026-01-02 03:04:06,测试商户,测试商品,1.00(已退款-0.10),余额,交易成功,支出",
        "2026-01-02 03:04:06,测试商户,测试商品,1.00(退款),余额,交易成功,支出",
        "2026-01-02 03:04:06,测试商户,测试商品,￥1.00,余额,交易成功,支出",
        "2026-01-02 03:04:06,测试商户,测试商品,1.001,余额,交易成功,支出",
        "2026-01-02 03:04:06,测试商户,测试商品,0.00,余额,交易成功,收入",
        "2026-01-02 03:04:06,测试商户,测试商品,-92233720368547758.08,余额,交易成功,支出",
        "2026-01-02 03:04:06,测试商户,测试商品,1.00,余额,交易成功",
        "2026-01-02 03:04:06+08:00,测试商户,测试商品,1.00,余额,交易成功,支出",
        "2026-02-30 03:04:06,测试商户,测试商品,1.00,余额,交易成功,支出",
    ] {
        let csv = format!("{JD_PREAMBLE}{JD_HEADER}\n{JD_EXPENSE}\n{row}\n");
        assert_no_jd_finance_match(csv.as_bytes());
    }
}

#[test]
fn jd_finance_and_alipay_require_own_header_evidence_under_misleading_names() {
    let jd =
        format!("导出信息：\n京东账号名：SYNTHETIC-支付宝-Alipay\n{JD_HEADER}\n{JD_EXPENSE}\n");
    let alipay = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额,交易订单号,商家订单号\n",
        "2026-01-02 03:04:05,测试商户,测试商品,支出,12.34,SYNTHETIC-A,SYNTHETIC-M\n",
    );
    for (filename, bytes, expected, neighbor) in [
        ("支付宝.csv", jd.as_bytes(), "jd_finance", "alipay"),
        ("京东金融.csv", alipay.as_bytes(), "alipay", "jd_finance"),
    ] {
        let result = parse_dedicated_import_bytes_with_decision(filename, bytes, "auto");
        assert_eq!(result.decision.status, "matched");
        assert_eq!(result.decision.candidates.len(), 1);
        assert!(result.decision.conflict_group.is_empty());
        assert_eq!(result.parsed.unwrap().parser_id, expected);
        assert!(parse_dedicated_import_bytes(filename, bytes, neighbor).is_none());
    }
}

const MEITUAN_HEADER: &str = "交易创建时间,交易成功时间,交易类型,订单标题,收/支,支付方式,订单金额,实付金额,交易单号,商家单号,备注";
const MEITUAN_PAYMENT: &str = "2026-01-02 03:04:05,2026-01-02 03:04:06,支付,合成商品,支出,示例银行储蓄卡,¥15.00,¥12.34,SYNTHETIC-MT-0001,SYNTHETIC-MERCHANT-0001,合成备注";
const MEITUAN_REFUND: &str = "2026-01-03 03:04:05,2026-01-03 03:04:06,退款,合成商品退款,收入,示例银行储蓄卡,¥4.00,¥3.00,SYNTHETIC-MT-0002,SYNTHETIC-MERCHANT-0001,";
const MEITUAN_REPAYMENT: &str = "2026-02-01 03:04:05,2026-02-01 03:04:06,还款,【美团月付】主动还款2026年1月账单,支出,示例银行储蓄卡,¥7.66,¥7.66,SYNTHETIC-MT-0003,SYNTHETIC-MERCHANT-0003,";

fn meituan_statement(rows: &[&str]) -> String {
    let (stats, income, expense) = match rows.len() {
        0 => (0, "0笔 0.00", "0笔 0.00"),
        1 if rows[0].contains(",还款,") => (1, "0笔 0.00", "1笔 7.66"),
        1 => (1, "0笔 0.00", "1笔 12.34"),
        2 => (2, "1笔 3.00", "1笔 12.34"),
        _ => (3, "1笔 3.00", "2笔 20.00"),
    };
    format!(
        concat!(
            "美团交易账单明细\n美团用户名：[SYNTHETIC-MT-USERNAME]\n",
            "起始时间：[2026-01-01] 终止时间：[2026-12-31]\n导出交易类型：[全部]\n",
            "导出时间：[2026-12-31 23:59:59]\n\n",
            "共：{}笔记录\n支出：{}元\n收入：{}元\n不计收支：0笔 0.00元\n\n",
            "特别提示：\n1.示例提示\n\n【美团交易账单明细列表】\n{}\n{}\n"
        ),
        stats,
        expense,
        income,
        MEITUAN_HEADER,
        rows.join("\n")
    )
}

#[test]
fn meituan_csv_preserves_paid_amount_refunds_and_native_ids() {
    let statement = meituan_statement(&[MEITUAN_PAYMENT, MEITUAN_REFUND, MEITUAN_REPAYMENT]);
    for requested in ["auto", "meituan"] {
        let selected = parse_dedicated_import_bytes_with_decision(
            "支付宝.CSV",
            statement.as_bytes(),
            requested,
        );
        assert_eq!(selected.decision.status, "matched");
        assert_eq!(
            selected.decision.selected_parser_id.as_deref(),
            Some("meituan")
        );
        let [candidate] = selected.decision.candidates.as_slice() else {
            panic!("expected only Meituan");
        };
        assert_eq!(candidate.parser_label, "美团");
        assert_eq!(candidate.parsed_count, 2);
        assert!(candidate
            .evidence
            .contains(&"parser_tag=parser:meituan".into()));
        let parsed = selected.parsed.unwrap();
        assert_eq!(parsed.parser_id, "meituan");
        let [payment, refund] = parsed.bills.as_slice() else {
            panic!("expected payment and independent refund");
        };
        assert_eq!(payment.amount.to_cents(), -1234);
        assert_eq!(payment.date, "2026-01-02 03:04:05");
        assert_eq!(payment.transaction_type, "支出");
        assert_eq!(payment.transaction_id, "SYNTHETIC-MT-0001");
        assert_eq!(payment.merchant_id, "SYNTHETIC-MERCHANT-0001");
        assert!(payment.description.contains("合成商品"));
        assert!(payment.description.contains("合成备注"));
        assert_eq!(refund.amount.to_cents(), 300);
        assert_eq!(refund.transaction_type, "退款");
        assert_eq!(refund.date, "2026-01-03 03:04:05");
        assert_eq!(refund.transaction_id, "SYNTHETIC-MT-0002");
        assert_eq!(refund.merchant_id, "SYNTHETIC-MERCHANT-0001");
        for bill in [payment, refund] {
            assert_eq!(bill.payment_method, "示例银行储蓄卡");
            assert_eq!(bill.source_account_id, "meituan");
            assert_eq!(bill.parser_tags, ["parser:meituan", "channel:wallet"]);
            assert!(bill.status.is_empty() && bill.counterparty.is_empty());
            assert!(bill.main_category.is_empty() && bill.sub_category.is_empty());
        }
        assert!(!serde_json::to_string(&parsed.bills)
            .unwrap()
            .contains("SYNTHETIC-MT-USERNAME"));
        assert!(!serde_json::to_string(&selected.decision)
            .unwrap()
            .contains("SYNTHETIC-MT-USERNAME"));
    }
    for neighbor in ["wechat", "alipay", "qq", "jd_finance"] {
        assert!(
            parse_dedicated_import_bytes("支付宝.csv", statement.as_bytes(), neighbor).is_none()
        );
    }
    let alipay = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额,交易订单号,商家订单号\n",
        "2026-01-02 03:04:05,合成商户,合成商品,支出,12.34,SYNTHETIC-A,SYNTHETIC-M\n"
    );
    let result = parse_dedicated_import_bytes_with_decision("美团.csv", alipay.as_bytes(), "auto");
    assert_eq!(result.parsed.unwrap().parser_id, "alipay");
    assert_eq!(result.decision.candidates.len(), 1);
    assert!(parse_dedicated_import_bytes("美团.csv", alipay.as_bytes(), "meituan").is_none());
}

fn assert_no_meituan_match(statement: &str) {
    for requested in ["auto", "meituan"] {
        let selected =
            parse_dedicated_import_bytes_with_decision("美团.csv", statement.as_bytes(), requested);
        assert_eq!(selected.decision.status, "no_match");
        assert!(selected.decision.error_code().is_none());
        assert!(selected.parsed.is_none());
    }
}

#[test]
fn meituan_csv_rejects_unverified_shape_and_rows() {
    let valid = meituan_statement(&[MEITUAN_PAYMENT, MEITUAN_REFUND]);
    for (from, to) in [
        ("美团交易账单明细", "合成账单"),
        ("美团用户名：", "用户名："),
        ("【美团交易账单明细列表】", "交易明细"),
        ("交易成功时间", "交易完成时间"),
        (",退款,", ",未知交易,"),
        (",收入,", ",未知方向,"),
        ("2026-01-03 03:04:06,", ","),
        ("2026-01-03 03:04:06", "2026-01-03 03:04:04"),
        ("¥3.00", "¥3.001"),
        ("¥3.00", "0.00"),
        ("SYNTHETIC-MERCHANT-0001,\n", "SYNTHETIC-MERCHANT-0001\n"),
    ] {
        assert_no_meituan_match(&valid.replace(from, to));
    }
    assert_no_meituan_match(&meituan_statement(&[]));
    let foreign = valid.replace("¥3.00", "USD3.00");
    for requested in ["auto", "meituan", "generic"] {
        let result = parse_dedicated_import_bytes_with_decision(
            "statement.csv",
            foreign.as_bytes(),
            requested,
        );
        assert_eq!(
            result.decision.error_code(),
            Some("statement_unsupported_currency")
        );
        assert!(result.parsed.is_none());
    }
    assert_no_meituan_match(&foreign.replace("交易成功时间", "交易完成时间"));
}

#[test]
fn meituan_repayment_only_recognized_empty() {
    let statement = meituan_statement(&[MEITUAN_REPAYMENT]);
    for requested in ["auto", "meituan"] {
        let result = parse_dedicated_import_bytes_with_decision(
            "statement.csv",
            statement.as_bytes(),
            requested,
        );
        assert_eq!(result.decision.status, "matched");
        assert_eq!(result.decision.error_code(), None);
        let [candidate] = result.decision.candidates.as_slice() else {
            panic!("only Meituan");
        };
        assert_eq!(candidate.parsed_count, 0);
        assert!(candidate
            .evidence
            .iter()
            .any(|e| e.contains("meituan_repayment_only")));
        let parsed = result.parsed.unwrap();
        assert_eq!(parsed.parser_id, "meituan");
        assert!(parsed.bills.is_empty());
    }
    for (from, to) in [
        (
            "【美团月付】主动还款2026年1月账单",
            "【美团月付】主动还款其他账单",
        ),
        (",支出,", ",收入,"),
        ("2026-02-01 03:04:06,", ","),
    ] {
        assert_no_meituan_match(&statement.replace(from, to));
    }
}

const BOC_TITLE: &str = "中国银行交易流水明细单";
const BOC_HEADER: &str =
    "记账日期,记账时间,币别,金额,余额,交易名称,渠道,网点名称,附言,对方账户名,对方卡号/账号,对方开户行,借记卡号";
const BOC_ROW: &str = concat!(
    "2024-02-29,00:01:02,人民币,-80.02,10.00,网上快捷支付,手机银行,合成网点,",
    "合成消费,合成商户中国银行,PRIVATE-PEER,中国农业银行与民生银行CMBC,PRIVATE-OWN"
);

const BOC_CREDIT_TITLE: &str = "中国银行信用卡账单(2026年01月)";
const BOC_CREDIT_HEADER: &str = "交易日,银行记账日,卡号后四位,交易描述,存入,支出,币种";
const BOC_CREDIT_DEBIT: &str = "2026-01-02,2026-01-03,0189,合成财付通商户,,18.75,CNY";
const BOC_CREDIT_REPAYMENT: &str = "2026-01-06,2026-01-06,0189,信用卡还款,50.25,,CNY";

fn boc_credit_statement(rows: &[&str]) -> String {
    format!(
        "{BOC_CREDIT_TITLE}\n{BOC_CREDIT_HEADER}\n{}",
        rows.join("\n")
    )
}

#[test]
fn boc_credit_preserves_gross_cny_and_date_without_leaking_card_suffix() {
    let data = boc_credit_statement(&[
        BOC_CREDIT_DEBIT,
        "2026-01-04,2026-01-04,0189,退款,18.75,,CNY",
        "2026-01-05,2026-01-05,,存款利息,2.50,,CNY",
        "2026-01-06,2026-01-06,0189,自动还款,50.25,,CNY",
        "2026-01-07,2026-01-08,0189,合成农业银行商户,,\"1,234.56\",CNY",
    ]);
    for filename in ["neutral.csv", "微信支付账单.csv", "中国银行借记卡.csv"] {
        let result = parse_dedicated_import_bytes_with_decision(filename, data.as_bytes(), "auto");
        assert_eq!(
            result.decision.selected_parser_id.as_deref(),
            Some("boc_credit")
        );
        assert_eq!(result.decision.candidates.len(), 1);
        let bills = result.parsed.unwrap().bills;
        assert_eq!(
            bills
                .iter()
                .map(|bill| bill.amount.to_cents())
                .collect::<Vec<_>>(),
            [-1875, 1875, 250, -123456]
        );
        assert_eq!(
            bills
                .iter()
                .map(|bill| bill.transaction_type.as_str())
                .collect::<Vec<_>>(),
            ["支出", "退款", "收入", "支出"]
        );
        assert_eq!(bills[0].date, "2026-01-02 00:00:00");
        assert!(bills
            .iter()
            .all(|bill| bill.observed_date_only && bill.transaction_id.is_empty()));
        assert!(bills
            .iter()
            .all(|bill| bill.parser_tags == ["parser:boc_credit", "channel:credit_card"]));
        assert!(!serde_json::to_string(&bills).unwrap().contains("0189"));
        assert!(parse_dedicated_import_bytes(filename, data.as_bytes(), "boc").is_none());
    }
    let bom = format!(
        "{}{}",
        char::from_u32(0xfeff).unwrap(),
        data.replace('\n', "\r\n")
    );
    assert_eq!(
        parse_dedicated_import_bytes("statement.CSV", bom.as_bytes(), "boc_credit")
            .unwrap()
            .bills
            .len(),
        4
    );
}

#[test]
fn boc_credit_repayment_only_is_a_proven_zero_row_match() {
    let rows = [
        BOC_CREDIT_REPAYMENT,
        "2026-01-09,2026-01-10,0189,自动还款,125.00,,CNY",
    ];
    for count in 1..=rows.len() {
        let data = boc_credit_statement(&rows[..count]);
        for requested in ["auto", "boc_credit"] {
            let result = parse_dedicated_import_bytes_with_decision(
                "statement.csv",
                data.as_bytes(),
                requested,
            );
            assert_eq!(
                result.decision.status, "matched",
                "{requested}: {count} repayments"
            );
            assert_eq!(
                result.decision.selected_parser_id.as_deref(),
                Some("boc_credit")
            );
            assert_eq!(result.decision.candidates.len(), 1);
            let candidate = &result.decision.candidates[0];
            assert_eq!(candidate.parser_id, "boc_credit");
            assert_eq!(candidate.parsed_count, 0);
            assert!(candidate
                .evidence
                .iter()
                .any(|item| item == "boc_repayment_only"));
            assert_eq!(result.decision.error_code(), None);
            let parsed = result.parsed.expect("verified repayments should match");
            assert_eq!(parsed.parser_id, "boc_credit");
            assert!(parsed.bills.is_empty());
        }
    }
}

#[test]
fn boc_credit_zero_row_match_requires_the_exact_format_and_valid_repayments() {
    let repayment_only = boc_credit_statement(&[BOC_CREDIT_REPAYMENT]);
    for (case, data, error_code) in [
        ("header only", boc_credit_statement(&[]), None),
        (
            "similar title",
            repayment_only.replace(BOC_CREDIT_TITLE, &format!("{BOC_CREDIT_TITLE} 合成附注")),
            None,
        ),
        (
            "repayment on the spending side",
            boc_credit_statement(&[
                BOC_CREDIT_REPAYMENT,
                "2026-01-09,2026-01-10,0189,信用卡还款,,125.00,CNY",
            ]),
            None,
        ),
        (
            "invalid posting date",
            boc_credit_statement(&[
                BOC_CREDIT_REPAYMENT,
                "2026-01-09,2026-02-31,0189,信用卡还款,125.00,,CNY",
            ]),
            None,
        ),
        (
            "unsupported currency",
            boc_credit_statement(&[
                BOC_CREDIT_REPAYMENT,
                "2026-01-09,2026-01-10,0189,信用卡还款,125.00,,USD",
            ]),
            Some("statement_unsupported_currency"),
        ),
    ] {
        for requested in ["auto", "boc_credit"] {
            let result = parse_dedicated_import_bytes_with_decision(
                "statement.csv",
                data.as_bytes(),
                requested,
            );
            assert_eq!(result.decision.status, "no_match", "{case}: {requested}");
            assert_eq!(
                result.decision.error_code(),
                error_code,
                "{case}: {requested}"
            );
            assert!(result.parsed.is_none(), "{case}: {requested}");
        }
    }
}

#[test]
fn boc_credit_rejects_unsupported_whole_statement_and_similar_titles() {
    for (bad, blocks_mapping) in [
        ("2026-01-08,2026-01-08,0189,没有币种,,5.01,", true),
        ("2026-01-08,2026-01-08,0189,额外一列,,5.01,CNY,USD", true),
        ("2026-01-08,2026-01-08,0189,海外商户,,5.01,USD", true),
        ("2026-01-08,2026-01-08,0189,重复腿,1.01,5.01,CNY", false),
        ("2026-01-08,2026-01-08,0189,空腿,,,CNY", false),
        ("2026-01-08,2026-01-08,0189,还款手续费冲正,1.01,,CNY", false),
        ("2026-01-08,2026-01-08,0189,转账还款,,1.01,CNY", false),
        ("2026-01-08,2026-01-08,0189,充值冲正,,0.00,CNY", false),
        ("2026-01-08,2026-01-08,0189,消费退款,,1.01,CNY", false),
        ("2026-01-08,2026-02-31,0189,坏日期,,1.01,CNY", false),
        ("2026-01-08,2026-01-08,1x99,坏尾号,,1.01,CNY", false),
        ("2026-01-08,2026-01-08,0189,未闭合引号\",,1.01,CNY", true),
        ("2026-01-08,2026-01-08,,负的毛额,,-1.01,CNY", false),
        ("2026-01-08,2026-01-08,,支出毛额有加号,,+1.01,CNY", false),
        ("2026-01-08,2026-01-08,,存入毛额有加号,+1.01,,CNY", false),
    ] {
        let data = boc_credit_statement(&[BOC_CREDIT_DEBIT, bad]);
        let automatic =
            parse_dedicated_import_bytes_with_decision("statement.csv", data.as_bytes(), "auto");
        assert_eq!(automatic.decision.status, "no_match");
        assert_eq!(
            automatic.decision.error_code(),
            blocks_mapping.then_some("statement_unsupported_currency")
        );
        assert!(automatic.parsed.is_none());
        assert!(
            parse_dedicated_import_bytes("statement.csv", data.as_bytes(), "boc_credit").is_none()
        );
    }
    let data = boc_credit_statement(&[BOC_CREDIT_DEBIT]);
    let wrong_period = data.replace("01月", "13月");
    let wrong_header = data.replace("存入,支出", "支出,存入");
    let no_title = data.replace(BOC_CREDIT_TITLE, "信用卡账单");
    for invalid in [wrong_period, wrong_header, no_title] {
        assert!(
            parse_dedicated_import_bytes("中国银行信用卡.csv", invalid.as_bytes(), "auto")
                .is_none()
        );
    }
    assert!(
        parse_dedicated_import_bytes("中国银行信用卡.xlsx", data.as_bytes(), "boc_credit")
            .is_none()
    );
    let debit = format!("{BOC_TITLE}\n{BOC_HEADER}\n{BOC_ROW}");
    assert!(
        parse_dedicated_import_bytes("中国银行信用卡.csv", debit.as_bytes(), "boc_credit")
            .is_none()
    );
    assert_eq!(
        parse_dedicated_import_bytes("中国银行信用卡.csv", debit.as_bytes(), "auto")
            .unwrap()
            .parser_id,
        "boc"
    );
}

#[test]
fn boc_credit_currency_guard_trims_unicode_header_edges_without_widening_the_format() {
    use bill_analyser_parsers::{blocked_statement_import, StatementImportBlock};
    use encoding_rs::GBK;

    let filename = "statement.csv";
    let baseline = boc_credit_statement(&[BOC_CREDIT_DEBIT]);
    let padded_cny = baseline
        .replacen("银行记账日", "\u{3000}银行记账日\u{3000}", 1)
        .replacen("币种", "\u{3000}币种\u{3000}", 1);
    assert_eq!(blocked_statement_import(padded_cny.as_bytes()), None);
    for requested in ["auto", "boc_credit"] {
        let plain = parse_dedicated_import_bytes(filename, baseline.as_bytes(), requested)
            .expect("baseline BOC credit statement should match");
        let padded =
            parse_dedicated_import_bytes_with_decision(filename, padded_cny.as_bytes(), requested);
        assert_eq!(padded.decision.status, "matched", "{requested}");
        let parsed = padded.parsed.expect("Unicode header padding should match");
        assert_eq!(parsed.parser_id, "boc_credit", "{requested}");
        assert_eq!(parsed.bills, plain.bills, "{requested}");
    }

    let padded_usd = padded_cny.replace(",CNY", ",USD");
    let (gbk_cny, _, cny_encoding_errors) = GBK.encode(&padded_cny);
    let (gbk_usd, _, usd_encoding_errors) = GBK.encode(&padded_usd);
    assert!(!cny_encoding_errors && !usd_encoding_errors);
    let internal_space = padded_usd.replacen("币种", "币\u{3000}种", 1);
    let wrong_order = padded_usd.replacen("存入,支出", "支出,存入", 1);
    let unsupported = Some(StatementImportBlock::UnsupportedCurrency);
    for (case, bytes, expected_block) in [
        ("UTF-8 USD", padded_usd.as_bytes(), unsupported),
        ("GBK USD", gbk_usd.as_ref(), unsupported),
        ("GBK CNY", gbk_cny.as_ref(), None),
        ("internal header space", internal_space.as_bytes(), None),
        ("reordered columns", wrong_order.as_bytes(), None),
    ] {
        assert_eq!(blocked_statement_import(bytes), expected_block, "{case}");
        for requested in ["auto", "boc_credit", "generic"] {
            let result = parse_dedicated_import_bytes_with_decision(filename, bytes, requested);
            assert_eq!(result.decision.status, "no_match", "{case}: {requested}");
            assert_eq!(
                result.decision.error_code(),
                expected_block.map(|_| "statement_unsupported_currency"),
                "{case}: {requested}"
            );
            assert!(result.parsed.is_none(), "{case}: {requested}");
        }
    }
}

#[test]
fn boc_statement_is_not_claimed_by_abc_or_cmbc_when_the_counterparty_mentions_them() {
    let csv = format!("{BOC_TITLE}\n{BOC_HEADER}\n{BOC_ROW}\n");
    let claimed: Vec<_> = ["abc", "cmbc"]
        .into_iter()
        .filter(|parser| {
            parse_dedicated_import_bytes("renamed.csv", csv.as_bytes(), parser).is_some()
        })
        .collect();
    assert!(
        claimed.is_empty(),
        "foreign parsers claimed BOC: {claimed:?}"
    );
}

#[test]
fn boc_debit_csv_preserves_integer_cents_gross_debits_refunds_and_bank_evidence() {
    let header = BOC_HEADER.replace(',', " , ");
    let csv = format!(
        "\u{feff} {BOC_TITLE} \r\n{header}\r\n{}",
        concat!(
            " 2024-02-29 , 00:01:02 , 人民币 ,\" -1,234.56 \",\"2,345.67\", 网上快捷支付 , 手机银行 ,PRIVATE-BRANCH,",
            "\"合成,附言\"\"甲\"\"\n次行\", 测试商户 ,PRIVATE-PEER,PRIVATE-BANK,PRIVATE-OWN\r\n",
            "2024-02-29,00:02:03,人民币,34.56,123.45,网上快捷退款,手机银行,,合成部分退款,测试商户,,,PRIVATE-OWN\r\n",
            "2024-03-01,01:02:03,人民币,\"1,234,567.89\",0.00,工资,,,合成入账,,,,PRIVATE-OWN\r\n",
            "2024-03-01,01:03:04,人民币,-0.01,0,跨行转账,,,附言提到退款,,,,PRIVATE-OWN\r\n",
            "2024-03-01,01:04:05,人民币,+0.2,-0.01,网上快捷提现,,,,,,,PRIVATE-OWN"
        )
    );
    let selected =
        parse_dedicated_import_bytes_with_decision("statement.CSV", csv.as_bytes(), "auto");
    assert_eq!(selected.decision.status, "matched");
    assert_eq!(selected.decision.selected_parser_id.as_deref(), Some("boc"));
    let [candidate] = selected.decision.candidates.as_slice() else {
        panic!("BOC must be the only parser candidate");
    };
    assert_eq!(candidate.parser_label, "中国银行");
    assert_eq!(candidate.parsed_count, 5);
    let parsed = selected.parsed.unwrap();
    assert_eq!(parsed.parser_id, "boc");
    let expected = [
        ("2024-02-29 00:01:02", -123456, "支出", "网上快捷支付"),
        ("2024-02-29 00:02:03", 3456, "退款", "网上快捷退款"),
        ("2024-03-01 01:02:03", 123456789, "收入", "工资"),
        ("2024-03-01 01:03:04", -1, "支出", "跨行转账"),
        ("2024-03-01 01:04:05", 20, "收入", "网上快捷提现"),
    ];
    assert_eq!(parsed.bills.len(), expected.len());
    for (bill, (date, cents, kind, original_kind)) in parsed.bills.iter().zip(expected) {
        assert_eq!(bill.date, date);
        assert_eq!(bill.amount.to_cents(), cents);
        assert_eq!(bill.transaction_type, kind);
        assert_eq!(bill.original_type, original_kind);
        assert_eq!(bill.source_account_id, "boc");
        assert_eq!(bill.parser_tags, ["parser:boc", "channel:bank"]);
        assert!(bill.transaction_id.is_empty() && bill.merchant_id.is_empty());
        assert!(bill.main_category.is_empty() && bill.sub_category.is_empty());
    }
    assert_eq!(parsed.bills[0].counterparty, "测试商户");
    assert_eq!(parsed.bills[0].payment_method, "手机银行");
    assert!(parsed.bills[0]
        .description
        .contains("合成,附言\"甲\"\n次行"));
    assert!(!serde_json::to_string(&parsed.bills)
        .unwrap()
        .contains("PRIVATE-"));
    assert!(!serde_json::to_string(&selected.decision)
        .unwrap()
        .contains("PRIVATE-"));
}

fn assert_no_boc_match(filename: &str, bytes: &[u8]) {
    for requested in ["auto", "boc"] {
        let selected = parse_dedicated_import_bytes_with_decision(filename, bytes, requested);
        assert_eq!(
            selected.decision.status, "no_match",
            "{filename} / {requested}"
        );
        assert!(selected.parsed.is_none());
        assert!(selected.decision.candidates.is_empty());
    }
}

#[test]
fn boc_debit_requires_its_title_exact_ordered_header_utf8_and_csv_extension() {
    let plain = BOC_ROW.replace("中国农业银行与民生银行CMBC", "合成开户行");
    for title in [
        "",
        "中国银行信用卡账单",
        "抬头：中国银行交易流水明细单",
        "中国银行交易流水明细单,",
    ] {
        assert_no_boc_match(
            "boc.csv",
            format!("{title}\n{BOC_HEADER}\n{plain}\n").as_bytes(),
        );
    }
    for header in [
        format!("\n{BOC_HEADER}"),
        BOC_HEADER.replace("币别", "币种"),
        BOC_HEADER.replace("记账日期,记账时间", "记账时间,记账日期"),
        BOC_HEADER.replace(",借记卡号", ""),
        format!("{BOC_HEADER},合成列"),
        BOC_HEADER.replace(',', "\t"),
    ] {
        assert_no_boc_match(
            "boc.csv",
            format!("{BOC_TITLE}\n{header}\n{BOC_ROW}\n").as_bytes(),
        );
    }
    assert_no_boc_match("boc.csv", format!("{BOC_TITLE}\n{BOC_HEADER}\n").as_bytes());
    let csv = format!("{BOC_TITLE}\n{BOC_HEADER}\n{BOC_ROW}\n");
    assert_no_boc_match("中国银行.txt", csv.as_bytes());
    assert_no_boc_match("中国银行.csv", &encoding_rs::GBK.encode(&csv).0);
    let mut bad_utf8 = csv.into_bytes();
    bad_utf8.push(0xff);
    assert_no_boc_match("中国银行.csv", &bad_utf8);
}

#[test]
fn boc_debit_rejects_the_whole_statement_on_bad_rows() {
    for (field, replacement) in [
        ("人民币", "美元"),
        ("人民币", "CNY"),
        ("-80.02", "--80.02"),
        ("-80.02", "+-80.02"),
        ("-80.02", "−80.02"),
        ("-80.02", "-80.02-"),
        ("-80.02", "￥80.02"),
        ("-80.02", "-0.00"),
        ("-80.02", "1.000"),
        ("-80.02", "1.0.0"),
        ("-80.02", ".12"),
        ("-80.02", "80."),
        ("-80.02", "1e1"),
        ("-80.02", "\"1,23.45\""),
        ("-80.02", "\"1234,567.89\""),
        ("-80.02", "\"00,0a0.01\""),
        ("-80.02", "\"1,,234.56\""),
        ("-80.02", "-1,234.56"),
        ("-80.02", "92233720368547758.08"),
        ("-80.02", "-92233720368547758.08"),
        ("10.00", "n/a"),
        ("网上快捷支付", "网上快捷退款"),
        ("网上快捷支付", " "),
        ("2024-02-29", "2025-02-29"),
        ("2024-02-29", "2024/02/29"),
        ("00:01:02", "0:01:02"),
        ("00:01:02", "00:01:02+08:00"),
        ("00:01:02", "24:01:02"),
        ("00:01:02", ""),
        (",PRIVATE-OWN", ""),
        ("PRIVATE-OWN", "PRIVATE-OWN,EXTRA"),
        ("PRIVATE-OWN", "\"PRIVATE-OWN"),
        ("PRIVATE-OWN", "\"PRIVATE-OWN\"trailing"),
        ("PRIVATE-OWN", "PRIVATE\"OWN"),
        ("PRIVATE-OWN", "PRIVATE\0OWN"),
    ] {
        let bad_row = BOC_ROW.replace(field, replacement);
        let csv = format!("{BOC_TITLE}\n{BOC_HEADER}\n{BOC_ROW}\n{bad_row}\n");
        let case = format!("invalid {field} to {replacement}.csv");
        assert_no_boc_match(&case, csv.as_bytes());
    }
}

#[test]
fn boc_and_neighbor_banks_use_statement_content_not_filename_or_counterparty() {
    let boc = format!("{BOC_TITLE}\n{BOC_HEADER}\n{BOC_ROW}\n");
    let abc = format!(
        "中国农业银行\n交易日期,交易时间,收入金额,支出金额,对方名称\n2024-02-29,12:34:56,12.34,,合成\u{ff1a}{BOC_TITLE}\n"
    );
    let cmbc = format!(
        "中国民生银行\n记账日期,交易金额,交易对手\n2024-02-29,12.34,合成\u{ff1a}{BOC_TITLE}\n"
    );
    for (filename, csv, expected) in [
        ("statement.csv", &boc, "boc"),
        ("abc.csv", &boc, "boc"),
        ("民生银行.csv", &boc, "boc"),
        ("中国银行.csv", &abc, "abc"),
        ("boc.csv", &cmbc, "cmbc"),
    ] {
        let selected = parse_dedicated_import_bytes_with_decision(filename, csv.as_bytes(), "auto");
        assert_eq!(selected.decision.status, "matched", "{filename}");
        assert!(selected.decision.conflict_group.is_empty());
        assert_eq!(selected.decision.candidates.len(), 1);
        assert_eq!(selected.parsed.unwrap().parser_id, expected);
        if expected != "boc" {
            assert!(parse_dedicated_import_bytes(filename, csv.as_bytes(), "boc").is_none());
        }
    }
}

#[test]
fn dedicated_parser_sources_are_split_by_source_family() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dedicated_dir = manifest_dir.join("dedicated");

    for filename in [
        "WeChat.rs",
        "Alipay.rs",
        "ICBC.rs",
        "CMBC.rs",
        "ABC.rs",
        "CCB.rs",
        "QQ.rs",
        "CIB.rs",
        "CIBCredit.rs",
        "JdFinance.rs",
        "Boc.rs",
        "common.rs",
        "mod.rs",
    ] {
        assert!(
            dedicated_dir.join(filename).exists(),
            "{filename} should live in dedicated parser modules"
        );
    }
    assert!(
        !manifest_dir.join("dedicated.rs").exists(),
        "dedicated parser runtime should not fall back to a monolithic source file"
    );
}

#[test]
fn parser_tags_match_current_contract_defaults_and_dedupe() {
    assert_eq!(
        normalize_parser_tags(["parser:WeChat", "channel:wallet", "parser:wechat"]),
        ["parser:wechat", "channel:wallet"]
    );
    assert_eq!(
        build_parser_tags("cmbc", "", ""),
        ["parser:cmbc", "channel:bank"]
    );
    assert_eq!(
        build_parser_tags("qq", "", ""),
        ["parser:qq", "channel:wallet"]
    );
    assert_eq!(
        build_parser_tags("cib", "", ""),
        ["parser:cib", "channel:bank"]
    );
    assert_eq!(
        build_parser_tags("cib_credit", "", ""),
        ["parser:cib_credit", "channel:credit_card"]
    );
    assert_eq!(build_parser_tags("", "微信零钱", ""), ["channel:wallet"]);
    assert_eq!(
        resolve_parser_tags(Some(&json!("parser:alipay, channel:wallet")), "", "", "",),
        ["parser:alipay", "channel:wallet"]
    );
    assert_eq!(
        resolve_parser_tags(
            Some(&json!(["parser:WeChat", 123, 0, true, false, null])),
            "",
            "",
            "",
        ),
        ["parser:wechat", "123", "true"]
    );
    assert_eq!(
        serialize_parser_tags(
            Some(&json!(["parser:WeChat", "channel:wallet"])),
            "",
            "",
            "",
        ),
        "[\"parser:wechat\",\"channel:wallet\"]"
    );
}

#[test]
fn standard_bill_json_round_trip_matches_existing_keys() {
    let bill = StandardBill::from_json_value(&json!({
        "date": "2026-03-28 00:00:00",
        "amount": "12.34",
        "type": "支出",
        "description": "早餐",
        "source_account_id": "wechat",
        "payment_method": "零钱",
        "parser_tags": ["parser:wechat", "channel:wallet"]
    }));
    let serialized = serde_json::to_value(&bill).unwrap();

    assert_eq!(bill.amount.to_yuan_string(), "12.34");
    assert_eq!(serialized["amount"], json!(12.34));
    assert_eq!(serialized["type"], "支出");
    assert_eq!(serialized["description"], "早餐");
    assert_eq!(
        serialized["parser_tags"],
        json!(["parser:wechat", "channel:wallet"])
    );
}

#[test]
fn standard_bill_from_json_value_covers_compat_scalar_edges() {
    let bill = StandardBill::from_json_value(&json!({
        "date": true,
        "amount": 45.67,
        "description": 12345,
        "source_account_id": 123,
        "payment_method": "信用卡",
        "counterparty": false,
        "status": true
    }));

    assert_eq!(bill.date, "true");
    assert_eq!(bill.amount.to_yuan_string(), "45.67");
    assert_eq!(bill.transaction_type, "支出");
    assert_eq!(bill.description, "12345");
    assert_eq!(bill.source_account_id, "123");
    assert_eq!(bill.counterparty, "false");
    assert_eq!(bill.status, "true");
    assert_eq!(bill.parser_tags, ["parser:123", "channel:credit_card"]);
}

#[test]
fn standard_bill_serde_deserializes_current_amount_compat_shapes() {
    let bill: StandardBill = serde_json::from_value(json!({
        "date": "2026-03-28 00:00:00",
        "amount": "$1,234.50",
        "type": "收入",
        "description": "工资",
        "source_account_id": "icbc",
        "counterparty": "公司",
        "payment_method": "储蓄卡",
        "parser_tags": ["parser:icbc", "channel:bank"],
        "original_type": "收入",
        "original_category": "工资",
        "transaction_id": "txn-1",
        "merchant_id": "merchant-1",
        "status": "success",
        "main_category": "",
        "sub_category": ""
    }))
    .unwrap();
    assert_eq!(bill.amount.to_yuan_string(), "1234.50");

    let zero_amount: StandardBill = serde_json::from_value(json!({
        "date": "2026-03-28 00:00:00",
        "amount": null,
        "type": "支出",
        "description": "空金额兼容",
        "source_account_id": "wechat",
        "counterparty": "",
        "payment_method": "零钱",
        "parser_tags": [],
        "original_type": "",
        "original_category": "",
        "transaction_id": "",
        "merchant_id": "",
        "status": "",
        "main_category": "",
        "sub_category": ""
    }))
    .unwrap();
    assert_eq!(zero_amount.amount.to_cents(), 0);

    let invalid = serde_json::from_value::<StandardBill>(json!({
        "date": "2026-03-28 00:00:00",
        "amount": [],
        "type": "支出",
        "description": "非法金额",
        "source_account_id": "wechat",
        "counterparty": "",
        "payment_method": "零钱",
        "parser_tags": [],
        "original_type": "",
        "original_category": "",
        "transaction_id": "",
        "merchant_id": "",
        "status": "",
        "main_category": "",
        "sub_category": ""
    }));
    assert!(invalid.is_err());
}

#[test]
fn base_normalization_matches_current_parser_helpers() {
    let mut raw = RawBill {
        date: "2026/01/02".to_string(),
        amount: "¥1,234.50".to_string(),
        transaction_type: "支出".to_string(),
        description: "早餐".to_string(),
        counterparty: "测试早餐店".to_string(),
        remark: "早餐".to_string(),
        payment_method: "零钱".to_string(),
        ..Default::default()
    };

    assert_eq!(
        normalize_amount_text("¥1,234.50").to_yuan_string(),
        "1234.50"
    );
    assert_eq!(normalize_amount_text("not-a-number").to_cents(), 0);
    assert_eq!(normalize_transaction_type("投资理财"), "投资");
    assert_eq!(normalize_transaction_type("未知类型"), "支出");
    assert_eq!(
        aggregate_description(&raw),
        "早餐 | 测试早餐店 | 零钱 | 支出"
    );

    let processed = post_process_raw_bills("dummy", &[raw.clone()]);
    assert_eq!(processed.len(), 1);
    assert_eq!(processed[0].date, "2026-01-02 00:00:00");
    assert_eq!(processed[0].amount.to_yuan_string(), "-1234.50");
    assert_eq!(processed[0].source_account_id, "dummy");
    assert!(processed[0]
        .parser_tags
        .contains(&"parser:dummy".to_string()));

    raw.date = "2026-01-03 09:00:00".to_string();
    raw.amount = "88.00".to_string();
    raw.transaction_type = "投资理财".to_string();
    raw.original_category = "投资理财".to_string();
    let processed = post_process_raw_bills("dummy", &[raw]);
    assert_eq!(processed[0].transaction_type, "收入");
    assert_eq!(processed[0].amount.to_yuan_string(), "88.00");
}

#[test]
fn aggregate_description_preserves_source_order_and_first_clean_value() {
    let all_fields = RawBill {
        date: "2026-01-02".into(),
        amount: "1.00".into(),
        description: "  Original  Text  ".into(),
        counterparty: "counterparty".into(),
        goods: "goods".into(),
        product: "product".into(),
        remark: "remark".into(),
        note: "note".into(),
        memo: "memo".into(),
        abstract_text: "abstract".into(),
        summary: "summary".into(),
        payment_method: "payment_method".into(),
        original_category: "original_category".into(),
        merchant: "merchant".into(),
        shop: "shop".into(),
        transaction_type: "transaction_type".into(),
        opponent_account: "opponent_account".into(),
        ..Default::default()
    };
    let cleaned = RawBill {
        counterparty: "Original  Text".into(),
        goods: "  ".into(),
        product: " / ".into(),
        remark: "-".into(),
        note: "无".into(),
        memo: "空".into(),
        abstract_text: "nan".into(),
        summary: "None".into(),
        opponent_account: "  merchant  ".into(),
        ..all_fields.clone()
    };
    for (raw, expected) in [
        (all_fields, concat!(
            "Original  Text | counterparty | goods | product | remark | note | memo | ",
            "abstract | summary | payment_method | original_category | merchant | shop | ",
            "transaction_type | opponent_account"
        )),
        (cleaned, "Original  Text | payment_method | original_category | merchant | shop | transaction_type"),
    ] {
        assert_eq!(aggregate_description(&raw), expected);
        let bills = post_process_raw_bills("synthetic-source", &[raw]);
        let [bill] = bills.as_slice() else { panic!("expected one bill") };
        assert_eq!(bill.description, expected);
        assert_eq!(bill.source_account_id, "synthetic-source");
    }
}

#[test]
fn parser_golden_cases_cover_each_parser_source_label_and_tags() {
    let cases: Vec<ParserGoldenCase> =
        serde_json::from_str(include_str!("fixtures/parser_golden_contracts.json")).unwrap();
    let registry = parser_registry();

    assert_eq!(cases.len(), 9);

    for case in cases {
        let info = registry
            .iter()
            .find(|item| item.id == case.parser_id)
            .unwrap_or_else(|| panic!("missing parser info for {}", case.parser_id));
        let raw_bill = RawBill {
            date: case.date.clone(),
            amount: case.amount.clone(),
            transaction_type: case.transaction_type.clone(),
            description: case.description.clone(),
            counterparty: case.counterparty.clone(),
            payment_method: case.payment_method.clone(),
            original_category: case.original_category.clone(),
            transaction_id: format!("{}-golden-transaction", case.parser_id),
            ..Default::default()
        };

        let processed = post_process_raw_bills(&case.parser_id, &[raw_bill]);

        assert_eq!(info.class_name, case.class_name, "{}", case.sample_family);
        assert_eq!(
            info.source_label, case.source_label,
            "{}",
            case.sample_family
        );
        assert_eq!(
            parser_source_label(&case.parser_id).as_ref(),
            case.source_label,
            "{}",
            case.sample_family
        );
        assert_eq!(processed.len(), 1, "{}", case.sample_family);

        let bill = &processed[0];
        assert_eq!(bill.date, case.expected_date, "{}", case.sample_family);
        assert_eq!(
            bill.amount.to_yuan_string(),
            case.expected_amount,
            "{}",
            case.sample_family
        );
        assert_eq!(
            bill.transaction_type, case.expected_type,
            "{}",
            case.sample_family
        );
        assert_eq!(
            bill.source_account_id, case.parser_id,
            "{}",
            case.sample_family
        );
        assert_eq!(
            bill.parser_tags, case.expected_tags,
            "{}",
            case.sample_family
        );
        assert!(
            bill.description.contains(&case.description),
            "{}",
            case.sample_family
        );
    }

    assert_eq!(parser_source_label("generic").as_ref(), "通用来源");
    assert_eq!(
        parser_source_label(" CustomParser ").as_ref(),
        "customparser"
    );
    assert_eq!(parser_source_label("").as_ref(), "");
}

#[test]
fn post_process_skips_missing_dates_and_zero_amounts() {
    let processed = post_process_raw_bills(
        "wechat",
        &[
            RawBill {
                amount: "1".to_string(),
                transaction_type: "支出".to_string(),
                ..Default::default()
            },
            RawBill {
                date: "2026-01-05".to_string(),
                amount: "0".to_string(),
                transaction_type: "收入".to_string(),
                ..Default::default()
            },
        ],
    );

    assert!(processed.is_empty());
}

#[test]
fn post_process_demotes_no_income_expenditure_by_signed_amount_before_staging() {
    let outgoing = post_process_raw_bills(
        "alipay",
        &[RawBill {
            date: "2019-02-09 11:52:47".to_string(),
            amount: "813.22".to_string(),
            transaction_type: "不计收支".to_string(),
            description: "自动还款-花呗2019年02月账单".to_string(),
            counterparty: "支付宝（中国）网络技术有限公司".to_string(),
            payment_method: "跨行支付".to_string(),
            original_category: "信用借还".to_string(),
            ..Default::default()
        }],
    );

    assert_eq!(outgoing.len(), 1);
    assert_eq!(outgoing[0].original_type, "不计收支");
    assert_eq!(outgoing[0].transaction_type, "收入");
    assert_ne!(outgoing[0].transaction_type, "转账");

    let incoming = post_process_raw_bills(
        "alipay",
        &[RawBill {
            date: "2019-02-09 11:52:47".to_string(),
            amount: "-813.22".to_string(),
            transaction_type: "不计收支".to_string(),
            description: "自动还款-花呗2019年02月账单".to_string(),
            counterparty: "支付宝（中国）网络技术有限公司".to_string(),
            payment_method: "跨行支付".to_string(),
            original_category: "信用借还".to_string(),
            ..Default::default()
        }],
    );

    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0].original_type, "不计收支");
    assert_eq!(incoming[0].transaction_type, "支出");
    assert_ne!(incoming[0].transaction_type, "转账");
}

#[test]
fn post_process_normalizes_excel_serial_and_fractional_day_dates() {
    let processed = post_process_raw_bills(
        "icbc",
        &[
            RawBill {
                date: "45323.5".to_string(),
                amount: "10.00".to_string(),
                transaction_type: "收入".to_string(),
                description: "Excel serial datetime".to_string(),
                ..Default::default()
            },
            RawBill {
                date: "2024-02-02 0.25".to_string(),
                amount: "8.50".to_string(),
                transaction_type: "支出".to_string(),
                description: "date plus fractional day".to_string(),
                ..Default::default()
            },
        ],
    );

    assert_eq!(processed.len(), 2);
    assert_eq!(processed[0].date, "2024-02-01 12:00:00");
    assert_eq!(processed[0].amount.to_yuan_string(), "10.00");
    assert_eq!(processed[1].date, "2024-02-02 06:00:00");
    assert_eq!(processed[1].amount.to_yuan_string(), "-8.50");
}

#[test]
fn post_process_preserves_source_fields_while_normalizing_sign_and_tags() {
    let processed = post_process_raw_bills(
        "cmbc",
        &[RawBill {
            date: "2026-03-04".to_string(),
            amount: "-99.99".to_string(),
            transaction_type: "投资理财".to_string(),
            description: "基金申购".to_string(),
            counterparty: "基金公司".to_string(),
            channel: "民生银行手机银行".to_string(),
            original_category: "理财".to_string(),
            parser_tags: vec!["Parser:CMBC".to_string(), "channel:bank".to_string()],
            order_id: "order-123".to_string(),
            merchant_id: "merchant-456".to_string(),
            status: "success".to_string(),
            ..Default::default()
        }],
    );

    assert_eq!(processed.len(), 1);
    let bill = &processed[0];
    assert_eq!(bill.transaction_type, "支出");
    assert_eq!(bill.amount.to_yuan_string(), "-99.99");
    assert_eq!(bill.original_type, "投资理财");
    assert_eq!(bill.original_category, "理财");
    assert_eq!(bill.payment_method, "民生银行手机银行");
    assert_eq!(bill.transaction_id, "order-123");
    assert_eq!(bill.merchant_id, "merchant-456");
    assert_eq!(bill.status, "success");
    assert_eq!(bill.parser_tags, ["parser:cmbc", "channel:bank"]);
    assert!(bill.description.contains("基金申购"));
    assert!(bill.description.contains("基金公司"));
}

#[test]
fn date_only_precision_preserves_display_date_and_remains_internal() {
    let raw = |date: &str| RawBill {
        date: date.into(),
        amount: "-12.34".into(),
        transaction_type: "支出".into(),
        ..Default::default()
    };
    let ordinary = post_process_raw_bills(
        "abc",
        &[
            raw("2026-01-02 00:00:00"),
            raw("2026-01-02"),
            raw("2026/01/02"),
            raw("2026.01.02"),
            raw(" 2026年01月02日 "),
            raw("2026-01-02T00:00:00"),
            RawBill {
                trade_time: "2026-01-02".into(),
                ..raw(" ")
            },
            RawBill {
                trade_time: "2026-01-03".into(),
                ..raw("2026-01-02")
            },
        ],
    );
    assert_eq!(
        ordinary
            .iter()
            .map(|row| row.observed_date_only)
            .collect::<Vec<_>>(),
        [false, true, true, true, true, false, true, true]
    );
    assert!(ordinary.iter().all(|row| row.date == "2026-01-02 00:00:00"));

    let other_dates = post_process_raw_bills(
        "abc",
        &[
            raw("45323"),
            raw("45323.5"),
            raw("2024-02-02 0.25"),
            RawBill {
                trade_time: "2026-01-02".into(),
                ..raw(" 2026-02-30 ")
            },
            raw(" "),
        ],
    );
    assert_eq!(
        other_dates
            .iter()
            .map(|row| (row.date.as_str(), row.observed_date_only))
            .collect::<Vec<_>>(),
        [
            ("2024-02-01 00:00:00", false),
            ("2024-02-01 12:00:00", false),
            ("2024-02-02 06:00:00", false),
            ("2026-02-30", false),
        ]
    );

    let mut json = serde_json::to_value(&ordinary[1]).unwrap();
    assert!(json.get("observed_date_only").is_none());
    json["observed_date_only"] = json!(true);
    assert!(!StandardBill::from_json_value(&json).observed_date_only);
    assert!(
        !serde_json::from_value::<StandardBill>(json)
            .unwrap()
            .observed_date_only
    );
}

#[test]
fn dedicated_rust_parsers_detect_and_parse_repository_fixtures() {
    let cases = [
        ("wechat_statement_sample.csv", "wechat", 7),
        ("wechat_statement_sample.xlsx", "wechat", 2),
        ("alipay_statement_sample.csv", "alipay", 6),
        ("icbc_statement_sample.csv", "icbc", 2),
        ("icbc_statement_sample.xlsx", "icbc", 2),
        ("cmbc_statement_sample.csv", "cmbc", 2),
        ("cmbc_statement_sample.xls", "cmbc", 2),
        ("abc_statement_sample.csv", "abc", 2),
        ("abc_statement_sample.xlsx", "abc", 2),
        ("ccb_statement_sample.xlsx", "ccb", 2),
        ("qq_statement_sample.csv", "qq", 2),
        ("cib_statement_sample.csv", "cib", 2),
        ("cib_credit_statement_sample.csv", "cib_credit", 2),
    ];

    for (filename, parser_id, expected_count) in cases {
        let bytes = std::fs::read(import_sample_path(filename)).expect("fixture reads");
        let parsed = parse_dedicated_import_bytes(filename, &bytes, "auto")
            .unwrap_or_else(|| panic!("{filename} should match a dedicated Rust parser"));

        assert_eq!(parsed.parser_id, parser_id, "{filename}");
        assert_eq!(parsed.bills.len(), expected_count, "{filename}");
        assert!(
            parsed
                .bills
                .iter()
                .any(|bill| !bill.date.trim().is_empty() && bill.amount.to_cents() != 0),
            "{filename}"
        );
    }
}

#[test]
fn wechat_fixtures_preserve_transaction_ids_and_only_clear_the_merchant_slash_placeholder() {
    let csv_filename = "wechat_statement_sample.csv";
    let xlsx_filename = "wechat_statement_sample.xlsx";
    let csv = read_import_sample(csv_filename);
    let xlsx = read_import_sample(xlsx_filename);
    let csv_with_embedded_slash = std::str::from_utf8(&csv)
        .expect("tracked WeChat CSV is UTF-8")
        .replacen(",WX-PYTEST-0001,", ",ORDER/001,", 1);

    for (filename, bytes, expected_count, merchant_id) in [
        (csv_filename, csv.as_slice(), 7, "WX-PYTEST-0001"),
        (xlsx_filename, xlsx.as_slice(), 2, "WX-PYTEST-0001"),
        (
            csv_filename,
            csv_with_embedded_slash.as_bytes(),
            7,
            "ORDER/001",
        ),
    ] {
        for requested in ["auto", "wechat"] {
            let case = format!("{filename} with {merchant_id}, requested {requested}");
            let result = parse_dedicated_import_bytes_with_decision(filename, bytes, requested);
            assert_eq!(result.decision.requested_parser, requested, "{case}");
            assert_eq!(result.decision.status, "matched", "{case}");
            assert_eq!(result.decision.candidates.len(), 1, "{case}");
            let candidate = &result.decision.candidates[0];
            assert_eq!(candidate.parser_id, "wechat", "{case}");
            assert_eq!(candidate.parsed_count, expected_count, "{case}");
            let parsed = result.parsed.unwrap_or_else(|| panic!("no bills: {case}"));
            assert_eq!(parsed.parser_id, "wechat", "{case}");
            assert_eq!(parsed.bills.len(), expected_count, "{case}");

            for (date, transaction_id, merchant_id, cents, direction, status) in [
                (
                    "2026-01-15 08:01:00",
                    "4200000000000000000000000001",
                    merchant_id,
                    -500,
                    "支出",
                    "支付成功",
                ),
                (
                    "2026-01-16 09:31:00",
                    "100005000120260116000000000001",
                    "",
                    3_000,
                    "收入",
                    "已存入零钱",
                ),
            ] {
                let bill = parsed
                    .bills
                    .iter()
                    .find(|bill| bill.date == date)
                    .unwrap_or_else(|| panic!("missing transaction at {date}: {case}"));
                assert_eq!(bill.transaction_id, transaction_id, "{date}: {case}");
                assert_eq!(bill.merchant_id, merchant_id, "{date}: {case}");
                assert_eq!(bill.amount.to_cents(), cents, "{date}: {case}");
                assert_eq!(bill.transaction_type, direction, "{date}: {case}");
                assert_eq!(bill.status, status, "{date}: {case}");
            }
        }
    }
}

fn bank_csv_fixture(parser: &str) -> String {
    let filename = format!("{parser}_statement_sample.csv");
    std::fs::read_to_string(import_sample_path(&filename))
        .expect("tracked UTF-8 bank fixture reads")
}

#[test]
fn icbc_csv_preserves_summary_precedence_and_fallback_order() {
    let fixture = bank_csv_fixture("icbc");
    let table = concat!(
        "中国工商银行历史明细,,,,,,,,,\n",
        "交易日期,交易金额,对方户名,对方账号,摘要,交易流水号,收/支,用途,交易摘要,交易附言\n",
        "2026-01-12 08:00:00,-1.23,合成甲,,主摘要,ICBC-S1,支出,备用用途,备用交易摘要,备用附言\n",
        "2026-01-13 08:00:00,4.56,合成乙,,,ICBC-S2,收入,合成用途,合成交易摘要,备用附言\n",
        "2026-01-14 08:00:00,-7.89,合成丙,,,ICBC-S3,支出,合成用途,,合成附言\n",
        "2026-01-15 08:00:00,0.51,合成丁,,/,ICBC-S4,收入,备用用途,备用交易摘要,备用附言\n",
    );
    let fixture_rows = [
        (
            "ICBC-0001",
            -1550,
            "支出",
            "早餐消费 | 测试早餐店 | 支出 | 6222000000000001",
        ),
        (
            "ICBC-0002",
            120_000,
            "收入",
            "工资入账 | 测试工资账户 | 收入 | 6222000000000002",
        ),
    ];
    let table_rows = [
        ("ICBC-S1", -123, "支出", "主摘要 | 合成甲 | 支出"),
        (
            "ICBC-S2",
            456,
            "收入",
            "合成用途 | 合成乙 | 合成交易摘要 | 收入",
        ),
        (
            "ICBC-S3",
            -789,
            "支出",
            "合成用途 | 合成丙 | 合成附言 | 支出",
        ),
        // get selects "/"; only description aggregation ignores it.
        ("ICBC-S4", 51, "收入", "合成丁 | 收入"),
    ];

    for (filename, csv, expected) in [
        (
            "icbc_statement_sample.csv",
            fixture.as_str(),
            fixture_rows.as_slice(),
        ),
        ("statement.csv", table, table_rows.as_slice()),
    ] {
        for requested in ["auto", "icbc"] {
            let parsed = parse_dedicated_import_bytes(filename, csv.as_bytes(), requested)
                .unwrap_or_else(|| panic!("{filename}/{requested} must match ICBC"));
            assert_eq!(parsed.parser_id, "icbc", "{filename}/{requested}");
            let actual: Vec<_> = parsed
                .bills
                .iter()
                .map(|bill| {
                    (
                        bill.transaction_id.as_str(),
                        bill.amount.to_cents(),
                        bill.transaction_type.as_str(),
                        bill.description.as_str(),
                    )
                })
                .collect();
            assert_eq!(actual.as_slice(), expected, "{filename}/{requested}");
        }
    }
}

#[test]
fn icbc_keeps_rows_but_drops_ambiguous_native_reference_columns() {
    let title = vec!["中国工商银行历史明细"];
    let csv = |rows: &[Vec<&str>]| {
        rows.iter()
            .map(|row| row.join(","))
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    };

    for (case, reference_columns, second_values, keep_reference) in [
        (
            "unique",
            ["交易流水号", "参考交易流水号"],
            ["NEAR-1", "NEAR-2"],
            true,
        ),
        (
            "duplicate with equal values",
            ["交易流水号", "交易流水号"],
            ["REF-1", "REF-2"],
            false,
        ),
        (
            "duplicate after trimming",
            ["交易流水号", " 交易流水号 "],
            ["OTHER-1", "OTHER-2"],
            false,
        ),
        (
            "near names only",
            ["参考交易流水号", "交易流水号备注"],
            ["NEAR-1", "NEAR-2"],
            false,
        ),
    ] {
        let [second_expense, second_income] = second_values;
        let rows = [
            title.clone(),
            [
                &[
                    "交易日期",
                    "对方户名",
                    "对方账号",
                    "摘要",
                    "用途",
                    "交易附言",
                    "收/支",
                ][..],
                &reference_columns,
                &["交易金额"],
            ]
            .concat(),
            vec![
                "2026-02-01 08:15:00",
                "合成商户",
                "合成账号甲",
                "主摘要",
                "备用用途",
                "备用附言",
                "支出",
                "REF-1",
                second_expense,
                "12.34",
            ],
            vec![
                "2026-02-02 09:20:00",
                "合成付款方",
                "合成账号乙",
                "",
                "用途乙",
                "附言乙",
                "",
                "REF-2",
                second_income,
                "56.78",
            ],
        ];
        for (format, filename, bytes) in [
            ("titled CSV", "statement.csv", csv(&rows)),
            ("legacy CSV", "statement.csv", csv(&rows[1..])),
            ("XLSX", "statement.xlsx", statement_xlsx(&rows)),
            ("HTML as XLS", "statement.xls", statement_html_as_xls(&rows)),
        ] {
            for requested in ["auto", "icbc"] {
                let context = format!("{format}/{case}/{requested}");
                let parsed = parse_dedicated_import_bytes(filename, &bytes, requested)
                    .unwrap_or_else(|| panic!("{context}: must match ICBC"));
                assert_eq!(parsed.parser_id, "icbc", "{context}");
                assert_eq!(parsed.bills.len(), 2, "{context}");
                for (bill, (date, cents, kind, counterparty, description, reference)) in
                    parsed.bills.iter().zip([
                        (
                            "2026-02-01 08:15:00",
                            -1234,
                            "支出",
                            "合成商户",
                            "主摘要 | 合成商户 | 支出 | 合成账号甲",
                            "REF-1",
                        ),
                        (
                            "2026-02-02 09:20:00",
                            5678,
                            "收入",
                            "合成付款方",
                            "用途乙 | 合成付款方 | 附言乙 | 收入 | 合成账号乙",
                            "REF-2",
                        ),
                    ])
                {
                    assert_eq!(bill.date, date, "{context}");
                    assert_eq!(bill.amount.to_cents(), cents, "{context}");
                    assert_eq!(bill.transaction_type, kind, "{context}");
                    assert_eq!(bill.counterparty, counterparty, "{context}");
                    assert_eq!(bill.description, description, "{context}");
                    assert_eq!(bill.source_account_id, "icbc", "{context}");
                    assert_eq!(bill.payment_method, "工商银行", "{context}");
                    assert_eq!(
                        bill.transaction_id,
                        if keep_reference { reference } else { "" },
                        "{context}"
                    );
                }
            }
        }
    }
}

#[test]
fn bank_csv_preamble_preserves_source_over_counterparty_and_filename() {
    let icbc_peers = [("abc", "中国农业银行"), ("cmbc", "中国民生银行")];
    let neighbor_peers = [("icbc", "中国工商银行")];
    for (owner, first_counterparty, expected_cents, peers) in [
        ("icbc", "测试早餐店", [-1550, 120_000], &icbc_peers[..]),
        ("abc", "测试早餐店", [-1860, 20_000], &neighbor_peers[..]),
        ("cmbc", "测试午餐店", [-3280, 8800], &neighbor_peers[..]),
    ] {
        let fixture = bank_csv_fixture(owner);
        for &(foreign, counterparty) in peers {
            // Keep the complete fixture table; change only the first transaction's payee.
            let csv = fixture.replacen(first_counterparty, counterparty, 1);
            let (title, rest) = csv.split_once(',').expect("fixture title cell");
            let quoted = format!("\u{feff}\"{title}\",{rest}");
            let misleading_name = format!("{foreign}.csv");
            for (style, text) in [("plain", csv.as_str()), ("BOM+quoted", quoted.as_str())] {
                for filename in ["statement.csv", misleading_name.as_str()] {
                    for requested in ["auto", owner, foreign] {
                        let case = format!("{owner}/{foreign}, {style}, {filename}, {requested}");
                        let selected = parse_dedicated_import_bytes_with_decision(
                            filename,
                            text.as_bytes(),
                            requested,
                        );
                        if requested == foreign {
                            assert_eq!(selected.decision.status, "no_match", "{case}");
                            assert!(selected.decision.selected_parser_id.is_none(), "{case}");
                            assert!(selected.decision.candidates.is_empty(), "{case}");
                            assert!(selected.parsed.is_none(), "{case}");
                            continue;
                        }
                        assert_eq!(selected.decision.status, "matched", "{case}");
                        assert_eq!(
                            selected.decision.selected_parser_id.as_deref(),
                            Some(owner),
                            "{case}"
                        );
                        assert!(selected.decision.conflict_group.is_empty(), "{case}");
                        let [candidate] = selected.decision.candidates.as_slice() else {
                            panic!("{case}: expected exactly one candidate");
                        };
                        assert_eq!(candidate.parser_id, owner, "{case}");
                        assert_eq!(candidate.parsed_count, expected_cents.len(), "{case}");
                        let parsed = selected.parsed.expect("matched result has bills");
                        assert_eq!(parsed.parser_id, owner, "{case}");
                        assert_eq!(parsed.bills.len(), expected_cents.len(), "{case}");
                        assert_eq!(parsed.bills[0].counterparty, counterparty, "{case}");
                        for (bill, (cents, kind)) in parsed
                            .bills
                            .iter()
                            .zip(expected_cents.into_iter().zip(["支出", "收入"]))
                        {
                            assert_eq!(bill.source_account_id, owner, "{case}");
                            assert_eq!(bill.amount.to_cents(), cents, "{case}");
                            assert_eq!(bill.transaction_type, kind, "{case}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn bank_csv_ignores_fake_tsv_header_inside_a_quoted_preamble_note() {
    let fixture = bank_csv_fixture("icbc");
    let mut lines = fixture.lines();
    let title = lines.next().expect("ICBC title").trim_end_matches(',');
    let header = lines.next().expect("ICBC CSV header");
    let row = lines.next().expect("synthetic ICBC transaction");
    let csv = format!("{title}\n\"合成备注\n交易日期\t交易金额\n备注结束\"\n{header}\n{row}\n");

    for requested in ["auto", "icbc"] {
        let selected =
            parse_dedicated_import_bytes_with_decision("statement.csv", csv.as_bytes(), requested);
        assert_eq!(selected.decision.status, "matched", "{requested}");
        let parsed = selected.parsed.expect("the real ICBC table must match");
        assert_eq!(parsed.parser_id, "icbc", "{requested}");
        let [bill] = parsed.bills.as_slice() else {
            panic!("{requested}: expected exactly one bill");
        };
        assert_eq!(bill.amount.to_cents(), -1550, "{requested}");
    }
}

#[test]
fn abc_csv_recognizes_a_transaction_header_with_a_quoted_multiline_column() {
    let csv = concat!(
        "中国农业银行账户明细查询,,,,,,\n",
        "交易日期,交易时间,\"合成列\n",
        "备注\",收入金额,支出金额,对方户名,交易用途,交易摘要,本次余额\n",
        "2026-01-12,08:15:00,,,18.60,中国民生银行,早餐,门店消费,1000.00\n",
    );
    let selected =
        parse_dedicated_import_bytes_with_decision("statement.csv", csv.as_bytes(), "auto");
    assert_eq!(selected.decision.status, "matched");
    assert_eq!(selected.decision.selected_parser_id.as_deref(), Some("abc"));
    assert_eq!(selected.decision.candidates.len(), 1);
    let parsed = selected
        .parsed
        .expect("the complete logical ABC header must match");
    assert_eq!(parsed.parser_id, "abc");
    let [bill] = parsed.bills.as_slice() else {
        panic!("expected exactly one ABC bill");
    };
    assert_eq!(bill.amount.to_cents(), -1860);
    assert_eq!(bill.transaction_type, "支出");
    assert_eq!(bill.counterparty, "中国民生银行");
}

#[test]
fn bank_csv_preamble_does_not_match_without_unambiguous_title_and_transactions() {
    let icbc = bank_csv_fixture("icbc");
    let abc = bank_csv_fixture("abc");
    let cmbc = bank_csv_fixture("cmbc");
    let (icbc_preamble, icbc_table) = icbc.split_once('\n').expect("ICBC has a table");
    let abc_preamble = abc.lines().next().expect("ABC has a title");
    let cmbc_preamble = cmbc.lines().next().expect("CMBC has a title");
    for (case, csv) in [
        ("title only", format!("{icbc_preamble}\n")),
        (
            "title and header only",
            icbc.lines().take(2).collect::<Vec<_>>().join("\n"),
        ),
        ("ABC before ICBC", format!("{abc_preamble}\n{icbc}")),
        (
            "CMBC after ICBC title, before header",
            format!("{icbc_preamble}\n{cmbc_preamble}\n{icbc_table}"),
        ),
        (
            "TSV title and table hidden in one quoted CSV note",
            concat!(
                "说明,\"多行\n",
                "中国工商银行历史明细\n",
                "交易日期\t交易金额\t对方户名\t对方账号\n",
                "2026-01-02\t-1.00\t合成建设银行\t1\n",
                "结束\"\n",
            )
            .to_owned(),
        ),
    ] {
        for requested in ["auto", "icbc", "abc", "cmbc"] {
            let selected = parse_dedicated_import_bytes_with_decision(
                "statement.csv",
                csv.as_bytes(),
                requested,
            );
            assert_eq!(selected.decision.status, "no_match", "{case}/{requested}");
            assert!(
                selected.decision.selected_parser_id.is_none(),
                "{case}/{requested}"
            );
            assert!(
                selected.decision.candidates.is_empty(),
                "{case}/{requested}"
            );
            assert!(selected.parsed.is_none(), "{case}/{requested}");
        }
    }
}

#[test]
fn dedicated_rust_parser_rejects_generic_csv_fixture() {
    let filename = "generic_statement_sample.csv";
    let bytes = std::fs::read(import_sample_path(filename)).expect("fixture reads");

    assert!(parse_dedicated_import_bytes(filename, &bytes, "auto").is_none());
}

#[test]
fn dedicated_auto_rejects_xlsx_archive_budget_before_parser_materialization() {
    let bytes = xlsx_with_archive_entry_count(513);
    let result = parse_dedicated_import_bytes_with_decision("bounded-invalid.xlsx", &bytes, "auto");

    assert!(result.parsed.is_none());
    assert_eq!(result.decision.status, "no_match");
    assert!(
        result.decision.reason.contains("expansion limit"),
        "stage1 must expose the bounded rejection instead of entering calamine: {}",
        result.decision.reason
    );
}

#[test]
fn dedicated_auto_rejects_out_of_budget_xlsx_cell_and_expanded_strings() {
    let far_reference = bounded_invalid_xlsx(
        "A1:A1",
        r#"<row r="1"><c r="XFD1048576"><v>1</v></c></row>"#,
        None,
    );
    let far_result =
        parse_dedicated_import_bytes_with_decision("far-reference.xlsx", &far_reference, "auto");
    assert!(far_result.parsed.is_none());
    assert_eq!(
        far_result.decision.reason,
        "Import preview worksheet cell reference exceeds the row or column limit"
    );

    let shared_value = "x".repeat(16 * 1024);
    let mut repeated_cells = String::new();
    for index in 0..4_097usize {
        let row = index / 128 + 1;
        let column = index % 128 + 1;
        repeated_cells.push_str(&format!(
            "<c r=\"{}{}\" t=\"s\"><v>0</v></c>",
            xlsx_column_name(column),
            row
        ));
    }
    let repeated = bounded_invalid_xlsx(
        "A1:DX33",
        &repeated_cells,
        Some(&format!("<sst><si><t>{shared_value}</t></si></sst>")),
    );
    let repeated_result =
        parse_dedicated_import_bytes_with_decision("repeated-shared.xlsx", &repeated, "auto");
    assert!(repeated_result.parsed.is_none());
    assert_eq!(
        repeated_result.decision.reason,
        "Import preview worksheet exceeds the byte limit"
    );
}

#[test]
fn dedicated_validation_accepts_binary_xls_within_resource_limits() {
    let mut bytes = std::fs::read(import_sample_path("abc_statement_sample.xls"))
        .expect("binary XLS fixture reads");

    validate_dedicated_spreadsheet_payload(&bytes).expect("bounded binary XLS is supported");
    let parsed =
        parse_dedicated_import_bytes("交易明细_9316_20230827_20250827.xls", &bytes, "auto")
            .expect("ABC binary XLS should match its dedicated parser");
    assert_eq!(parsed.parser_id, "abc");
    assert_eq!(parsed.bills.len(), 2);

    let dimensions = bytes
        .windows(4)
        .position(|window| window == [0x00, 0x02, 0x0e, 0x00])
        .expect("BIFF8 Dimensions record");
    bytes[dimensions + 8..dimensions + 12].copy_from_slice(&65_536u32.to_le_bytes());
    bytes[dimensions + 14..dimensions + 16].copy_from_slice(&256u16.to_le_bytes());
    let error = validate_dedicated_spreadsheet_payload(&bytes)
        .expect_err("hostile XLS dimensions must fail before calamine allocation");
    assert_eq!(error.kind(), SpreadsheetValidationErrorKind::TooLarge);
}

#[test]
fn dedicated_parser_detector_records_exactly_one_no_match_and_conflict_evidence() {
    let wechat_bytes =
        std::fs::read(import_sample_path("wechat_statement_sample.csv")).expect("fixture reads");
    let matched =
        detect_dedicated_import_bytes("wechat_statement_sample.csv", &wechat_bytes, "auto");
    assert_eq!(matched.status, "matched");
    assert_eq!(matched.selected_parser_id.as_deref(), Some("wechat"));
    assert_eq!(matched.candidates.len(), 1);
    assert_eq!(matched.candidates[0].parser_id, "wechat");
    assert_eq!(matched.candidates[0].parser_label, "微信");
    assert_eq!(matched.candidates[0].parsed_count, 7);
    assert!(matched.candidates[0]
        .evidence
        .iter()
        .any(|item| item == "parsed_count=7"));

    let generic_bytes =
        std::fs::read(import_sample_path("generic_statement_sample.csv")).expect("fixture reads");
    let no_match =
        detect_dedicated_import_bytes("generic_statement_sample.csv", &generic_bytes, "auto");
    assert_eq!(no_match.status, "no_match");
    assert!(no_match.selected_parser_id.is_none());
    assert!(no_match.candidates.is_empty());

    let conflict_csv = "\
交易日期,交易金额,对手信息,对方户名,对方账号
2026-05-04,12.34,张三,张三,6222000000000000
";
    let neutral_name = "ambiguous-bank.csv";
    let icbc_name = "工商银行交易明细.csv";
    let abc_name = "农业银行交易明细.csv";
    let bytes = conflict_csv.as_bytes();
    // A physical line inside a quoted CSV note is not a standalone preamble record.
    let quoted_note = format!("\"合成备注\n中国工商银行历史明细\n备注结束\",,,,\n{conflict_csv}");

    for (filename, bytes, expected_ids) in [
        (neutral_name, bytes, ["icbc", "abc"]), // registry order
        (icbc_name, bytes, ["icbc", "abc"]),
        (abc_name, bytes, ["abc", "icbc"]),
        ("微信支付账单.csv", bytes, ["icbc", "abc"]), // unrelated registered hint
        (neutral_name, quoted_note.as_bytes(), ["icbc", "abc"]),
    ] {
        let conflict = detect_dedicated_import_bytes(filename, bytes, "auto");
        assert_eq!(conflict.status, "conflict", "{filename}");
        assert!(conflict.selected_parser_id.is_none(), "{filename}");
        assert_eq!(conflict.conflict_group, expected_ids, "{filename}");
        // Exact ordered pairs also rule out duplicate parser IDs after combining probe results.
        assert_eq!(
            conflict
                .candidates
                .iter()
                .map(|candidate| (candidate.parser_id.as_str(), candidate.parsed_count))
                .collect::<Vec<_>>(),
            expected_ids.map(|id| (id, 1)),
            "{filename}"
        );
        let result = parse_dedicated_import_bytes_with_decision(filename, bytes, "auto");
        assert_eq!(result.decision, conflict, "{filename}");
        assert!(result.parsed.is_none(), "{filename}");
    }
    assert!(parse_dedicated_import_bytes(neutral_name, bytes, "auto").is_none());

    for (filename, requested) in [(abc_name, "icbc"), (icbc_name, "abc")] {
        let result = parse_dedicated_import_bytes_with_decision(filename, bytes, requested);
        assert_eq!(result.decision.status, "matched", "{filename}");
        assert_eq!(
            result.decision.selected_parser_id.as_deref(),
            Some(requested)
        );
        assert!(result.decision.conflict_group.is_empty(), "{filename}");
        let parsed = result.parsed.expect("explicit parser should match");
        assert_eq!(parsed.parser_id, requested);
        assert_eq!(parsed.bills.len(), 1);
    }
}

#[test]
fn dedicated_dispatcher_respects_requested_parser_and_rejects_non_dedicated_ids() {
    let filename = "wechat_statement_sample.csv";
    let bytes = std::fs::read(import_sample_path(filename)).expect("fixture reads");

    let parsed = parse_dedicated_import_bytes(filename, &bytes, "wechat")
        .expect("requested parser should parse matching WeChat fixture");
    assert_eq!(parsed.parser_id, "wechat");

    assert!(parse_dedicated_import_bytes(filename, &bytes, "generic").is_none());
    assert!(parse_dedicated_import_bytes(filename, &bytes, "unknown-parser").is_none());
    assert!(parse_dedicated_import_bytes(filename, &bytes, "abc").is_none());
}

#[test]
fn dedicated_dispatcher_returns_decision_evidence_for_requested_parser() {
    let filename = "wechat_statement_sample.csv";
    let bytes = std::fs::read(import_sample_path(filename)).expect("fixture reads");
    let result = parse_dedicated_import_bytes_with_decision(filename, &bytes, " WeChat ");

    assert!(result.parsed.is_some());
    assert_eq!(result.decision.requested_parser, "wechat");
    assert_eq!(result.decision.status, "matched");
    assert_eq!(
        result.decision.selected_parser_id.as_deref(),
        Some("wechat")
    );
    assert!(result.decision.conflict_group.is_empty());
    assert_eq!(
        result.decision.reason,
        "Exactly one dedicated Rust parser matched the uploaded file"
    );
    assert_eq!(result.decision.candidates.len(), 1);
    let candidate = &result.decision.candidates[0];
    assert_eq!(candidate.parser_id, "wechat");
    assert_eq!(candidate.parser_label, "微信");
    assert_eq!(candidate.parsed_count, 7);
    assert!(candidate
        .evidence
        .iter()
        .any(|item| item == "parser_tag=parser:wechat"));
    assert!(candidate
        .evidence
        .iter()
        .any(|item| item == "has_transaction_time=true"));
    assert!(candidate
        .evidence
        .iter()
        .any(|item| item == "has_amount=true"));
}

#[test]
fn abc_parser_edges_are_source_local_before_standardization() {
    assert!(
        parse_dedicated_import_bytes("abc_statement_sample.json", b"{}", "abc").is_none(),
        "ABC should reject unsupported extensions before content probing"
    );
    assert!(
        parse_dedicated_import_bytes(
            "abc_missing_header.csv",
            "农业银行\n无表头".as_bytes(),
            "abc"
        )
        .is_none(),
        "ABC should require a recognizable header"
    );
    assert!(
        parse_dedicated_import_bytes("abc_bad.xlsx", b"not a workbook", "abc").is_none(),
        "ABC xlsx parser should reject unreadable workbooks"
    );

    let csv = "\
农业银行
交易日期,交易时间,交易金额,对手信息,交易用途
,09:00:00,1.00,缺少日期,跳过
2026-02-01,,12.50,收款方,单金额收入
2026-02-02,,-3.00,付款方,单金额支出
2026-02-03,,0,零金额,跳过
2026-02-04,,,缺少金额,跳过
";
    let parsed = parse_dedicated_import_bytes("abc_edge_statement.csv", csv.as_bytes(), "abc")
        .expect("ABC edge sample should parse valid rows");

    assert_eq!(parsed.parser_id, "abc");
    assert_eq!(parsed.bills.len(), 2);
    assert_eq!(parsed.bills[0].transaction_type, "收入");
    assert_eq!(parsed.bills[0].amount.to_yuan_string(), "12.50");
    assert_eq!(parsed.bills[1].transaction_type, "支出");
    assert_eq!(parsed.bills[1].amount.to_yuan_string(), "-3.00");
}

#[test]
fn ccb_parser_edges_are_source_local_before_standardization() {
    assert!(
        parse_dedicated_import_bytes(
            "ccb_bad.xls",
            b"<table><tr><td>not a statement</td></tr></table>",
            "ccb",
        )
        .is_none(),
        "CCB should reject content without bank markers or required columns"
    );

    let html = "\
<table>
  <tr><th>记账日</th><th>交易日期</th><th>交易时间</th><th>支出</th><th>收入</th><th>摘要</th><th>对方户名</th></tr>
  <tr><td></td><td></td><td></td><td></td><td>1.00</td><td>缺少日期</td><td>跳过</td></tr>
  <tr><td>20260201</td><td></td><td></td><td></td><td></td><td>缺少金额</td><td>跳过</td></tr>
  <tr><td>20260202</td><td></td><td></td><td></td><td>8.00</td><td>工资</td><td></td></tr>
  <tr><td></td><td>20260203</td><td>123456</td><td>3.00</td><td></td><td>消费</td><td>商户</td></tr>
</table>
";
    let parsed = parse_dedicated_import_bytes("ccb_edge_statement.xls", html.as_bytes(), "ccb")
        .expect("CCB edge html should parse valid rows");

    assert_eq!(parsed.parser_id, "ccb");
    assert_eq!(parsed.bills.len(), 2);
    assert_eq!(parsed.bills[0].date, "2026-02-02 00:00:00");
    assert_eq!(parsed.bills[0].counterparty, "工资");
    assert_eq!(parsed.bills[0].amount.to_yuan_string(), "8.00");
    assert_eq!(parsed.bills[1].date, "2026-02-03 12:34:56");
    assert_eq!(parsed.bills[1].counterparty, "商户");
    assert_eq!(parsed.bills[1].amount.to_yuan_string(), "-3.00");

    // 建行表头含「记账日 + 交易时间 + 支出 + 收入 + 账户余额」，是兴业借记列集的公共子集：
    // 两个兴业来源都必须按完整列签名拒绝建行导出，否则自动检测会直接判定冲突。
    let ccb_file = "ccb_statement_sample.xlsx";
    let ccb_bytes = read_import_sample(ccb_file);
    assert!(
        parse_dedicated_import_bytes(ccb_file, &ccb_bytes, "cib").is_none(),
        "CIB debit must not claim a CCB export"
    );
    assert!(
        parse_dedicated_import_bytes(ccb_file, &ccb_bytes, "cib_credit").is_none(),
        "CIB credit must not claim a CCB export"
    );
}

#[test]
fn ccb_auto_preserves_exact_cents_and_income_column_priority() {
    // Reuse the existing synthetic HTML-as-.xls shape so the decimal reaches the parser as text.
    let html = "\
<table>
  <tr><th>记账日</th><th>交易日期</th><th>交易时间</th><th>支出</th><th>收入</th><th>摘要</th><th>对方户名</th></tr>
  <tr><td>20260201</td><td></td><td></td><td></td><td>90071992547409.93</td><td>精确金额</td><td></td></tr>
  <tr><td>20260202</td><td></td><td></td><td></td><td>8.12</td><td>普通收入</td><td></td></tr>
  <tr><td>20260203</td><td></td><td></td><td>3.25</td><td></td><td>普通支出</td><td></td></tr>
  <tr><td>20260204</td><td></td><td></td><td></td><td></td><td>没有金额</td><td></td></tr>
  <tr><td>20260205</td><td></td><td></td><td>5.00</td><td>0.001</td><td>正收入不足一分</td><td></td></tr>
  <tr><td>20260206</td><td></td><td></td><td>7.00</td><td>92233720368547758.08</td><td>正收入越界</td><td></td></tr>
  <tr><td>20260207</td><td></td><td></td><td>15.00</td><td>2.47</td><td>双正收入优先</td><td></td></tr>
  <tr><td>20260208</td><td></td><td></td><td>6.00</td><td>1e-3</td><td>正科学计数</td><td></td></tr>
  <tr><td>20260209</td><td></td><td></td><td>9.00</td><td>+Inf</td><td>正无穷</td><td></td></tr>
</table>
";
    let parsed = parse_dedicated_import_bytes("synthetic-statement.xls", html.as_bytes(), "auto")
        .expect("CCB should be the unique match for the existing table shape");

    assert_eq!(parsed.parser_id, "ccb");
    assert!(parsed
        .bills
        .iter()
        .all(|bill| bill.source_account_id == "ccb"));
    // Invalid positive income must not create an expense from the other column.
    assert_eq!(
        parsed
            .bills
            .iter()
            .map(|bill| (
                bill.date.as_str(),
                bill.transaction_type.as_str(),
                bill.amount.to_cents(),
            ))
            .collect::<Vec<_>>(),
        [
            ("2026-02-01 00:00:00", "收入", 9_007_199_254_740_993),
            ("2026-02-02 00:00:00", "收入", 812),
            ("2026-02-03 00:00:00", "支出", -325),
            ("2026-02-07 00:00:00", "收入", 247),
        ]
    );
}

#[test]
fn ccb_xlsx_preserves_sheet_wide_gate_and_same_row_date_headers() {
    let header = ["记账日", "交易日期", "支出"];
    let expense = ["20260201", "20260202", "1.23"];
    // These synthetic preface cells exercise parser compatibility, not bank provenance.
    for (preface, split_date_header, expected_status) in [
        ("附注", false, "no_match"),
        ("收入", false, "matched"),
        ("建设银行", false, "matched"),
        ("China Construction Bank", false, "matched"),
        ("收入", true, "no_match"),
    ] {
        let mut rows = vec![vec![preface], header.to_vec()];
        if split_date_header {
            // Keep every keyword and the transaction's column positions unchanged.
            rows[1][1] = "";
            rows.push(vec!["", header[1], ""]);
        }
        rows.push(expense.to_vec());
        let sheet = statement_xlsx(&rows);

        for requested in ["auto", "ccb"] {
            let case = format!("{preface}, split={split_date_header}, parser={requested}");
            let result =
                parse_dedicated_import_bytes_with_decision("statement.xlsx", &sheet, requested);
            assert!(result.decision.error_code().is_none(), "{case}");
            assert_eq!(result.decision.status, expected_status, "{case}");
            if expected_status == "no_match" {
                assert!(result.parsed.is_none(), "{case}");
                continue;
            }

            let parsed = result
                .parsed
                .expect("matched sheet should contain the expense");
            assert_eq!(parsed.parser_id, "ccb", "{case}");
            assert_eq!(parsed.bills.len(), 1, "{case}");
            let bill = &parsed.bills[0];
            assert_eq!(bill.date, "2026-02-02 00:00:00", "{case}");
            assert_eq!(bill.transaction_type, "支出", "{case}");
            assert_eq!(bill.amount.to_cents(), -123, "{case}");
        }
    }
}

#[test]
fn abc_auto_preserves_exact_cents_and_positive_column_fallback() {
    // Positive income wins over expense, then positive expense wins over the signed amount.
    // A selected positive amount must not fall through if it cannot produce a bill.
    let html = "\
<table>
  <tr><th>交易日期</th><th>交易时间</th><th>收入金额</th><th>支出金额</th><th>交易金额</th></tr>
  <tr><td>2026-02-01</td><td></td><td>¥+90,071,992,547,409.93</td><td>15.00</td><td>-19.00</td></tr>
  <tr><td>2026-02-02</td><td></td><td>0</td><td>3.25</td><td>9.00</td></tr>
  <tr><td>2026-02-03</td><td></td><td>-8.00</td><td>bad</td><td>+8.12</td></tr>
  <tr><td>2026-02-04</td><td></td><td>bad</td><td>-2.25</td><td>-4.51</td></tr>
  <tr><td>2026-02-05</td><td></td><td>0.001</td><td>5.00</td><td>6.00</td></tr>
  <tr><td>2026-02-06</td><td></td><td></td><td>92233720368547758.08</td><td>6.00</td></tr>
  <tr><td>2026-02-07</td><td></td><td>1e-3</td><td>5.00</td><td>6.00</td></tr>
  <tr><td>2026-02-08</td><td></td><td></td><td>+Inf</td><td>6.00</td></tr>
</table>
";
    assert_legacy_table_amounts(
        html,
        "abc",
        &[
            ("2026-02-01 00:00:00", "收入", 9_007_199_254_740_993),
            ("2026-02-02 00:00:00", "支出", -325),
            ("2026-02-03 00:00:00", "收入", 812),
            ("2026-02-04 00:00:00", "支出", -451),
        ],
    );
}

#[test]
fn cmbc_auto_preserves_exact_cents_and_nonempty_column_priority() {
    // The first nonempty amount cell wins even if invalid. Split columns set the
    // direction independently of both the amount's sign and the explicit type.
    let html = "\
<table>
  <tr><th>交易时间</th><th>交易金额</th><th>存入金额</th><th>支出金额</th><th>账户余额</th><th>收/支</th></tr>
  <tr><td>2026-02-01 09:00:00</td><td>-90,071,992,547,409.93</td><td>8.00</td><td>9.00</td><td>99.00</td><td></td></tr>
  <tr><td>2026-02-02 09:00:00</td><td>+8.12</td><td></td><td></td><td>99.00</td><td></td></tr>
  <tr><td>2026-02-03 09:00:00</td><td></td><td>-2.47</td><td>15.00</td><td>99.00</td><td>支出</td></tr>
  <tr><td>2026-02-04 09:00:00</td><td></td><td></td><td>3.25</td><td>99.00</td><td>收入</td></tr>
  <tr><td>2026-02-05 09:00:00</td><td>bad</td><td>5.00</td><td></td><td>99.00</td><td></td></tr>
  <tr><td>2026-02-06 09:00:00</td><td></td><td>-0.00</td><td>7.00</td><td>99.00</td><td></td></tr>
  <tr><td>2026-02-07 09:00:00</td><td></td><td>bad</td><td>7.00</td><td>99.00</td><td></td></tr>
  <tr><td>2026-02-08 09:00:00</td><td>-92233720368547758.08</td><td>5.00</td><td></td><td>99.00</td><td></td></tr>
</table>
";
    assert_legacy_table_amounts(
        html,
        "cmbc",
        &[
            ("2026-02-01 09:00:00", "支出", -9_007_199_254_740_993),
            ("2026-02-02 09:00:00", "收入", 812),
            ("2026-02-03 09:00:00", "收入", 247),
            ("2026-02-04 09:00:00", "支出", -325),
        ],
    );
}

#[test]
fn icbc_auto_preserves_exact_cents_and_explicit_direction_priority() {
    // Explicit direction beats the debit/credit flag and the sign. A bad preferred
    // amount cannot be rescued by explicit direction or the alternate column.
    let html = "\
<table>
  <tr><th>交易日期</th><th>收入/支出金额</th><th>交易金额</th><th>收/支</th><th>借贷标志</th><th>对方户名</th></tr>
  <tr><td>2026-02-01</td><td>-90,071,992,547,409.93</td><td>5.00</td><td>收入</td><td>借</td><td></td></tr>
  <tr><td>2026-02-02</td><td>+3.25</td><td></td><td>支出</td><td>贷</td><td></td></tr>
  <tr><td>2026-02-03</td><td></td><td>-8.12</td><td></td><td>贷</td><td></td></tr>
  <tr><td>2026-02-04</td><td></td><td>-4.51</td><td></td><td>借</td><td></td></tr>
  <tr><td>2026-02-05</td><td></td><td>2.47</td><td></td><td>借</td><td></td></tr>
  <tr><td>2026-02-06</td><td>bad</td><td>5.00</td><td>收入</td><td></td><td></td></tr>
  <tr><td>2026-02-07</td><td>0</td><td>5.00</td><td>支出</td><td></td><td></td></tr>
  <tr><td>2026-02-08</td><td>-1e-3</td><td>5.00</td><td>支出</td><td></td><td></td></tr>
  <tr><td>2026-02-09</td><td>-Inf</td><td>5.00</td><td>收入</td><td></td><td></td></tr>
</table>
";
    assert_legacy_table_amounts(
        html,
        "icbc",
        &[
            ("2026-02-01 00:00:00", "收入", 9_007_199_254_740_993),
            ("2026-02-02 00:00:00", "支出", -325),
            ("2026-02-03 00:00:00", "收入", 812),
            ("2026-02-04 00:00:00", "支出", -451),
            ("2026-02-05 00:00:00", "收入", 247),
        ],
    );
}

fn assert_legacy_table_amounts(html: &str, parser_id: &str, expected: &[(&str, &str, i64)]) {
    // Keep the decimals as cell text and use automatic dedicated-parser selection.
    let parsed = parse_dedicated_import_bytes("synthetic-statement.xls", html.as_bytes(), "auto")
        .unwrap_or_else(|| panic!("{parser_id} should be the unique match for its table"));
    assert_eq!(parsed.parser_id, parser_id);
    let actual: Vec<_> = parsed
        .bills
        .iter()
        .map(|bill| {
            assert_eq!(bill.source_account_id, parser_id);
            (
                bill.date.as_str(),
                bill.transaction_type.as_str(),
                bill.amount.to_cents(),
            )
        })
        .collect();
    assert_eq!(actual.as_slice(), expected, "{parser_id}");
}

#[test]
fn qq_parser_edges_are_source_local_before_standardization() {
    assert!(
        parse_dedicated_import_bytes("qq_statement_sample.json", b"{}", "qq").is_none(),
        "QQ should reject unsupported extensions before content probing"
    );

    let without_marker = "\
交易时间,交易类型,交易对方,商品,收/支,金额（元）,支付方式,当前状态,交易单号,商户单号,备注
2026-02-01 09:00:00,转账,好友,QQ红包,支出,6.66,零钱,支付成功,QQ-E-0001,,
";
    assert!(
        parse_dedicated_import_bytes("unknown-statement.csv", without_marker.as_bytes(), "qq")
            .is_none(),
        "QQ should require its own bill marker or a QQ filename hint"
    );

    let csv = "\
QQ钱包账单明细,,,,,,,,,,
交易时间,交易类型,交易对方,商品,收/支,金额（元）,支付方式,当前状态,交易单号,商户单号,备注
2026-02-01 09:00:00,转账,好友,QQ红包,支出,6.66,零钱,支付成功,QQ-E-0001,,
2026-02-02 20:15:00,转账,好友,转账,收入,8.88,零钱,已收钱,QQ-E-0002,,
2026-02-03 11:00:00,充值,零钱,零钱充值,中性交易,100.00,零钱,充值成功,QQ-E-0003,,
2026-02-04 12:00:00,转账,好友,QQ红包,支出,0.00,零钱,支付成功,QQ-E-0004,,
2026-02-05 12:00:00,转账,好友,QQ红包,支出,-1.235,零钱,支付成功,QQ-E-0005,QQ-M-0005,
2026-02-06 12:00:00,转账,好友,转账,收入,-2.345,零钱,已收钱,QQ-E-0006,QQ-M-0006,
2026-02-07 12:00:00,转账,好友,转账,收入,+3.454,零钱,已收钱,QQ-E-0007,QQ-M-0007,
2026-02-08 12:00:00,转账,好友,QQ红包,支出,,零钱,支付成功,QQ-E-0008,,
2026-02-09 12:00:00,转账,好友,QQ红包,支出,invalid,零钱,支付成功,QQ-E-0009,,
2026-02-10 12:00:00,转账,好友,QQ红包,支出,-0.004,零钱,支付成功,QQ-E-0010,,
2026-02-11 12:00:00,转账,好友,转账,收入,-92233720368547758.08,零钱,已收钱,QQ-E-0011,,
2026-02-12 12:00:00,转账,好友,QQ红包,支出,92233720368547758.08,零钱,支付成功,QQ-E-0012,,
2026-02-13 12:00:00,充值,零钱,零钱充值,不计收支,100.00,零钱,充值成功,QQ-E-0013,,
交易时间,交易类型,交易对方,商品,收/支,金额（元）,支付方式,当前状态,交易单号,商户单号,备注
";
    let parsed = parse_dedicated_import_bytes("qq_edge_statement.csv", csv.as_bytes(), "qq")
        .expect("QQ edge sample should parse valid rows");

    assert_eq!(parsed.parser_id, "qq");
    assert_eq!(parsed.bills.len(), 5);
    assert_eq!(parsed.bills[0].date, "2026-02-01 09:00:00");
    assert_eq!(parsed.bills[0].transaction_type, "支出");
    assert_eq!(parsed.bills[0].amount.to_yuan_string(), "-6.66");
    assert_eq!(parsed.bills[0].parser_tags, ["parser:qq", "channel:wallet"]);
    assert_eq!(parsed.bills[1].transaction_type, "收入");
    assert_eq!(parsed.bills[1].amount.to_yuan_string(), "8.88");
    for (bill, (direction, cents, transaction_id, merchant_id)) in parsed.bills[2..].iter().zip([
        ("支出", -124, "QQ-E-0005", "QQ-M-0005"),
        ("收入", 235, "QQ-E-0006", "QQ-M-0006"),
        ("收入", 345, "QQ-E-0007", "QQ-M-0007"),
    ]) {
        assert_eq!(bill.transaction_type, direction);
        assert_eq!(bill.original_type, direction);
        assert_eq!(bill.amount.to_cents(), cents);
        assert_eq!(bill.source_account_id, "qq");
        assert_eq!(bill.parser_tags, ["parser:qq", "channel:wallet"]);
        assert_eq!(bill.transaction_id, transaction_id);
        assert_eq!(bill.merchant_id, merchant_id);
    }
}

#[test]
fn qq_and_wechat_wallet_exports_do_not_hijack_each_other() {
    let qq_file = "qq_statement_sample.csv";
    let wechat_file = "wechat_statement_sample.csv";
    let qq_bytes = read_import_sample(qq_file);
    let wechat_bytes = read_import_sample(wechat_file);

    assert!(
        parse_dedicated_import_bytes(qq_file, &qq_bytes, "wechat").is_none(),
        "WeChat must reject a QQ wallet export"
    );
    assert!(
        parse_dedicated_import_bytes(wechat_file, &wechat_bytes, "qq").is_none(),
        "QQ must reject a WeChat export"
    );

    let qq_auto = detect_dedicated_import_bytes(qq_file, &qq_bytes, "auto");
    assert_eq!(qq_auto.status, "matched");
    assert_eq!(qq_auto.selected_parser_id.as_deref(), Some("qq"));
    assert!(qq_auto.conflict_group.is_empty());

    let wechat_auto = detect_dedicated_import_bytes(wechat_file, &wechat_bytes, "auto");
    assert_eq!(wechat_auto.status, "matched");
    assert_eq!(wechat_auto.selected_parser_id.as_deref(), Some("wechat"));
}

#[test]
fn cib_debit_and_credit_exports_stay_separate() {
    let debit_file = "cib_statement_sample.csv";
    let credit_file = "cib_credit_statement_sample.csv";
    let debit_bytes = read_import_sample(debit_file);
    let credit_bytes = read_import_sample(credit_file);

    assert!(
        parse_dedicated_import_bytes(debit_file, &debit_bytes, "cib_credit").is_none(),
        "the credit parser must reject a CIB debit export"
    );
    assert!(
        parse_dedicated_import_bytes(credit_file, &credit_bytes, "cib").is_none(),
        "the debit parser must reject a CIB credit export"
    );

    let parsed_debit = parse_dedicated_import_bytes(debit_file, &debit_bytes, "auto")
        .expect("debit fixture should match the CIB debit parser");
    assert_eq!(parsed_debit.parser_id, "cib");
    assert_eq!(parsed_debit.bills.len(), 2);
    assert_eq!(parsed_debit.bills[0].date, "2026-01-14 12:00:00");
    assert_eq!(parsed_debit.bills[0].transaction_type, "收入");
    assert_eq!(parsed_debit.bills[0].amount.to_yuan_string(), "20.71");
    assert_eq!(
        parsed_debit.bills[0].parser_tags,
        ["parser:cib", "channel:bank"]
    );
    assert_eq!(parsed_debit.bills[1].date, "2026-01-15 08:20:00");
    assert_eq!(parsed_debit.bills[1].transaction_type, "支出");
    assert_eq!(parsed_debit.bills[1].amount.to_yuan_string(), "-58.00");

    let parsed_credit = parse_dedicated_import_bytes(credit_file, &credit_bytes, "auto")
        .expect("credit fixture should match the CIB credit parser");
    assert_eq!(parsed_credit.parser_id, "cib_credit");
    assert_eq!(parsed_credit.bills.len(), 2);
    assert_eq!(parsed_credit.bills[0].date, "2026-01-18 10:00:00");
    assert_eq!(parsed_credit.bills[0].transaction_type, "收入");
    assert_eq!(parsed_credit.bills[0].amount.to_yuan_string(), "34.62");
    assert_eq!(
        parsed_credit.bills[0].parser_tags,
        ["parser:cib_credit", "channel:credit_card"]
    );
    assert_eq!(parsed_credit.bills[1].transaction_type, "支出");
    assert_eq!(parsed_credit.bills[1].amount.to_yuan_string(), "-128.00");
}

#[test]
fn cib_credit_keeps_rows_but_drops_duplicate_native_reference_columns() {
    let csv = |rows: &[Vec<&str>]| {
        rows.iter()
            .map(|row| row.join(","))
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    };
    let formats: [(&str, CibSheetFixtureEncoder); 3] = [
        ("statement.csv", csv),
        ("statement.xlsx", statement_xlsx),
        ("statement.xls", statement_html_as_xls),
    ];
    for (case, columns, income_refs, expense_refs, keep_reference) in [
        (
            "unique",
            &["交易流水号", "参考交易流水号"][..],
            &["REF-1", "NEAR-1"][..],
            &["REF-2", "NEAR-2"][..],
            true,
        ),
        ("absent", &[][..], &[][..], &[][..], false),
        (
            "near only",
            &["参考交易流水号", "交易流水号备注"],
            &["NEAR-1", "OTHER-1"],
            &["NEAR-2", "OTHER-2"],
            false,
        ),
        (
            "duplicate equal",
            &["交易流水号", "交易流水号"],
            &["REF-1", "REF-1"],
            &["REF-2", "REF-2"],
            false,
        ),
        (
            "duplicate different after trim",
            &["交易流水号", " 交易流水号 "],
            &["REF-1", "OTHER-1"],
            &["REF-2", "OTHER-2"],
            false,
        ),
    ] {
        let rows = [
            vec!["兴业银行信用卡历史账单交易流水"],
            [
                &["交易日期", "记账日期", "交易金额"][..],
                columns,
                &["交易摘要", "尾号4位", "交易对方", "交易类型"],
            ]
            .concat(),
            [
                &["20260403 12:00:00", "20260403", "-6.39"][..],
                income_refs,
                &["测试退款", "0000", "合成商户甲", "退款类别"],
            ]
            .concat(),
            [
                &["20260404 13:00:00", "20260404", "21.48"][..],
                expense_refs,
                &["测试消费", "0000", "合成商户乙", "消费类别"],
            ]
            .concat(),
        ];
        for (filename, encode) in formats {
            let bytes = encode(&rows);
            for requested in ["auto", "cib_credit"] {
                let context = format!("{filename}/{case}/{requested}");
                let parsed = parse_dedicated_import_bytes(filename, &bytes, requested)
                    .unwrap_or_else(|| panic!("{context}: must match CIB credit"));
                assert_eq!(parsed.parser_id, "cib_credit", "{context}");
                assert_eq!(parsed.bills.len(), 2, "{context}");
                for (bill, (date, cents, kind, counterparty, category, description, reference)) in
                    parsed.bills.iter().zip([
                        (
                            "2026-04-03 12:00:00",
                            639,
                            "收入",
                            "合成商户甲",
                            "退款类别",
                            "测试退款 | 合成商户甲 | 尾号0000 | 退款类别 | 收入",
                            "REF-1",
                        ),
                        (
                            "2026-04-04 13:00:00",
                            -2148,
                            "支出",
                            "合成商户乙",
                            "消费类别",
                            "测试消费 | 合成商户乙 | 尾号0000 | 消费类别 | 支出",
                            "REF-2",
                        ),
                    ])
                {
                    assert_eq!(bill.date, date, "{context}");
                    assert_eq!(bill.amount.to_cents(), cents, "{context}");
                    assert_eq!(bill.transaction_type, kind, "{context}");
                    assert_eq!(bill.counterparty, counterparty, "{context}");
                    assert_eq!(bill.original_category, category, "{context}");
                    assert_eq!(bill.description, description, "{context}");
                    assert_eq!(bill.source_account_id, "cib_credit", "{context}");
                    assert_eq!(bill.payment_method, "兴业银行信用卡", "{context}");
                    assert_eq!(
                        bill.transaction_id,
                        if keep_reference { reference } else { "" },
                        "{context}"
                    );
                }
            }
        }
    }

    let malformed = [
        vec!["兴业银行信用卡历史账单交易流水"],
        vec![
            "交易日期",
            "记账日期",
            "交易金额",
            "交易流水号",
            " 交易流水号 ",
            "交易摘要",
            "尾号4位",
            " 记账日期 ",
        ],
        vec![
            "20260403 12:00:00",
            "20260403",
            "-6.39",
            "REF-1",
            "OTHER-1",
            "测试退款",
            "0000",
            "20260403",
        ],
    ];
    for (filename, encode) in formats {
        let bytes = encode(&malformed);
        for requested in ["auto", "cib_credit"] {
            let context = format!("{filename}/required and optional duplicate/{requested}");
            let result = parse_dedicated_import_bytes_with_decision(filename, &bytes, requested);
            assert_eq!(result.decision.status, "no_match", "{context}");
            assert!(result.parsed.is_none(), "{context}");
        }
    }
}

#[test]
fn cib_legacy_probed_csv_preserves_embedded_crlf_summary() {
    let csv = concat!(
        "兴业银行交易明细\r\n",
        "交易时间,记账日,支出,收入,账户余额,摘要,交易渠道\r\n",
        "2026-04-02 11:00:00,2026-04-02,8.51,,104.76,\"测试消费\r\n合成摘要\",手机银行\r\n",
    );
    for requested in ["auto", "cib"] {
        let parsed = parse_dedicated_import_bytes("statement.csv", csv.as_bytes(), requested)
            .expect("known legacy-probed CIB debit CSV");
        assert_eq!(parsed.parser_id, "cib");
        let [bill] = parsed.bills.as_slice() else {
            panic!("one logical CIB transaction for {requested}");
        };
        assert_eq!(bill.description, "测试消费\r\n合成摘要 | 手机银行 | 支出");
        assert_eq!(bill.amount.to_cents(), -851);
    }
}

#[test]
fn cib_csv_requires_a_probed_signature_and_a_complete_physical_header() {
    const FILENAME: &str = "statement.csv";
    for (parser, peer, marker, header, transactions, expected) in [
        (
            "cib",
            "cib_credit",
            "兴业银行交易明细",
            "交易时间,记账日,支出,收入,账户余额,摘要,交易渠道",
            [
                "2026-04-01 10:00:00,2026-04-01,,13.27,113.27,测试退款,手机银行",
                "2026-04-02 11:00:00,2026-04-02,8.51,,104.76,测试消费,手机银行",
            ],
            [(1_327, "收入"), (-851, "支出")],
        ),
        (
            "cib_credit",
            "cib",
            "兴业银行信用卡历史账单交易流水",
            "交易日期,记账日期,交易金额,交易摘要,尾号4位",
            [
                "20260403 12:00:00,20260403,-6.39,测试退款,0000",
                "20260404 13:00:00,20260404,21.48,测试消费,0000",
            ],
            [(639, "收入"), (-2_148, "支出")],
        ),
    ] {
        // Move the last required label onto a different physical line. The probe
        // can see every label, but no single line qualifies as the table header.
        let (partial_header, last_label) = header.rsplit_once(',').unwrap();
        let cases: [(&str, usize, &[&str], bool); 6] = [
            ("header on line 15, no marker", 14, &[header], true),
            (
                "marker on line 15, header on line 16",
                14,
                &[marker, header],
                true,
            ),
            ("header on line 16, no marker", 15, &[header], false),
            (
                "marker on line 16, header on line 17",
                15,
                &[marker, header],
                false,
            ),
            (
                "early marker and split header",
                12,
                &[marker, partial_header, last_label],
                false,
            ),
            ("early marker without any header", 0, &[marker], false),
        ];

        for (case, preamble_lines, headings, should_match) in cases {
            let mut lines = vec!["synthetic preamble"; preamble_lines];
            lines.extend_from_slice(headings);
            lines.extend(transactions);
            let csv = lines.join("\n");

            for requested in ["auto", parser, peer] {
                let result =
                    parse_dedicated_import_bytes_with_decision(FILENAME, csv.as_bytes(), requested);
                let context = format!("{parser}: {case} ({requested}): {:?}", result.decision);
                if should_match && requested != peer {
                    assert_eq!(result.decision.status, "matched", "{context}");
                    assert_eq!(
                        result.decision.selected_parser_id.as_deref(),
                        Some(parser),
                        "{context}"
                    );
                    let parsed = result.parsed.expect(&context);
                    assert_eq!(parsed.parser_id, parser, "{context}");
                    assert_eq!(parsed.bills.len(), expected.len(), "{context}");
                    for (bill, (cents, direction)) in parsed.bills.iter().zip(expected) {
                        assert_eq!(bill.amount.to_cents(), cents, "{context}");
                        assert_eq!(bill.transaction_type, direction, "{context}");
                    }
                } else if requested == "auto" {
                    // Auto can still consider unrelated sources; neither CIB variant may claim this file.
                    assert!(
                        result.decision.candidates.iter().all(|candidate| {
                            candidate.parser_id != parser && candidate.parser_id != peer
                        }),
                        "{context}"
                    );
                } else {
                    assert_eq!(result.decision.status, "no_match", "{context}");
                    assert!(result.decision.selected_parser_id.is_none(), "{context}");
                    assert!(result.parsed.is_none(), "{context}");
                }
            }
        }
    }
}

type CibCsvFieldCase = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    i64,
    &'static str,
);

// Synthetic transactions for checking field boundaries without reusing bank export data.
const CIB_CSV_FIELD_CASES: [CibCsvFieldCase; 2] = [
    (
        "cib",
        "交易时间,记账日,支出,收入,账户余额,摘要,交易渠道",
        "2026-06-01 10:00:00,2026-06-01,1.23,,98.77,测试消费,手机银行",
        "记账日",
        -123,
        "支出",
    ),
    (
        "cib_credit",
        "交易日期,记账日期,交易金额,交易摘要,尾号4位",
        "20260602 10:00:00,20260602,-4.56,测试退款,0000",
        "记账日期",
        456,
        "收入",
    ),
];

#[test]
fn cib_csv_accepts_cleaned_required_fields_with_extra_columns() {
    for (parser, header, row, _, cents, direction) in CIB_CSV_FIELD_CASES {
        let header = header.replace(',', " ; ");
        let row = row.replace(',', ";");
        let csv = format!("\u{feff} {header} ; 附注\r\n{row};测试\r\n");
        for requested in ["auto", parser] {
            let parsed = parse_dedicated_import_bytes("statement.csv", csv.as_bytes(), requested)
                .unwrap_or_else(|| panic!("{parser}: should match with {requested}"));
            assert_eq!(parsed.parser_id, parser);
            assert_eq!(parsed.bills.len(), 1);
            assert_eq!(parsed.bills[0].amount.to_cents(), cents);
            assert_eq!(parsed.bills[0].transaction_type, direction);
        }
    }
}

#[test]
fn cib_csv_rejects_substring_and_duplicate_required_fields() {
    for (parser, header, row, required, _, _) in CIB_CSV_FIELD_CASES {
        // Posting date is part of the signature but is not used to map the
        // transaction. Its substring used to satisfy the physical-line check.
        let misleading_header = header.replace(required, &format!("参考{required}"));
        for (case, csv) in [
            ("substring", format!("{misleading_header}\n{row}\n")),
            (
                "duplicate after cleaning",
                format!("{header}, {required} \n{row},测试\n"),
            ),
        ] {
            for requested in ["auto", "cib", "cib_credit"] {
                let selected = parse_dedicated_import_bytes_with_decision(
                    "statement.csv",
                    csv.as_bytes(),
                    requested,
                );
                let context = format!("{parser}/{case}/{requested}: {:?}", selected.decision);
                if requested == "auto" {
                    assert!(
                        selected.decision.candidates.iter().all(|candidate| {
                            !matches!(candidate.parser_id.as_str(), "cib" | "cib_credit")
                        }),
                        "{context}"
                    );
                } else {
                    assert_eq!(selected.decision.status, "no_match", "{context}");
                    assert!(selected.decision.selected_parser_id.is_none(), "{context}");
                    assert!(selected.parsed.is_none(), "{context}");
                }
            }
        }
    }
}

#[test]
fn cib_parsers_parse_bounded_xlsx_and_html_sheet_exports() {
    // Neither the filename nor the sheet contains a bank marker; the full header identifies it.
    for (parser, peer, rows, expected) in [
        (
            "cib",
            "cib_credit",
            cib_debit_sample_xlsx_rows(),
            [
                ("2026-03-01 10:00:00", 1_500, "收入"),
                ("2026-03-02 11:00:00", -750, "支出"),
            ],
        ),
        (
            "cib_credit",
            "cib",
            cib_credit_sample_xlsx_rows(),
            [
                ("2026-03-05 09:15:00", 1_200, "收入"),
                ("2026-03-06 20:00:00", -4_560, "支出"),
            ],
        ),
    ] {
        for (filename, encode) in CIB_SHEET_FORMATS {
            let sheet = encode(&rows);
            for requested in ["auto", parser] {
                let context = format!("{filename}/{parser}/{requested}");
                let result =
                    parse_dedicated_import_bytes_with_decision(filename, &sheet, requested);
                assert_eq!(result.decision.status, "matched", "{context}");
                assert_eq!(
                    result.decision.selected_parser_id.as_deref(),
                    Some(parser),
                    "{context}"
                );
                let parsed = result
                    .parsed
                    .expect("titleless CIB export contains transactions");
                assert_eq!(parsed.parser_id, parser, "{context}");
                assert_eq!(parsed.bills.len(), expected.len(), "{context}");
                for (bill, (date, cents, direction)) in parsed.bills.iter().zip(expected) {
                    assert_eq!(bill.date, date, "{context}");
                    assert_eq!(bill.amount.to_cents(), cents, "{context}");
                    assert_eq!(bill.transaction_type, direction, "{context}");
                }
            }
            let result = parse_dedicated_import_bytes_with_decision(filename, &sheet, peer);
            assert_eq!(
                result.decision.status, "no_match",
                "{filename}: {peer} must reject {parser}"
            );
            assert!(result.parsed.is_none());
        }
    }
}

#[test]
fn cib_sheet_rejects_malformed_required_fields_without_using_a_later_header() {
    for (parser, rows, required, substring, cleaned_duplicate) in [
        (
            "cib",
            cib_debit_sample_xlsx_rows(),
            "记账日",
            "参考记账日",
            "' 记账日 '",
        ),
        (
            "cib_credit",
            cib_credit_sample_xlsx_rows(),
            "记账日期",
            "参考记账日期",
            "' 记账日期 '",
        ),
    ] {
        // Posting date is required for identification, but is not mapped to a bill.
        // Both original dates and amounts still produce transactions under the legacy header.
        let [header, income, expense] = rows;
        let column = header.iter().position(|&name| name == required).unwrap();
        let mut substring_header = header.clone();
        substring_header[column] = substring;
        let mut duplicate_header = header.clone();
        duplicate_header.push(cleaned_duplicate);

        for (case, malformed) in [
            ("substring", substring_header),
            ("duplicate after cleaning", duplicate_header),
        ] {
            for later_header in [false, true] {
                let mut rows = vec![malformed.clone(), income.clone()];
                if later_header {
                    rows.push(header.clone());
                }
                rows.push(expense.clone());

                for (filename, encode) in CIB_SHEET_FORMATS {
                    let sheet = encode(&rows);
                    let context = format!("{filename}/{parser}/{case}/later_header={later_header}");
                    let automatic =
                        parse_dedicated_import_bytes_with_decision(filename, &sheet, "auto");
                    assert_eq!(automatic.decision.error_code(), None, "{context}");
                    assert!(
                        automatic.decision.candidates.iter().all(|candidate| {
                            !matches!(candidate.parser_id.as_str(), "cib" | "cib_credit")
                        }),
                        "{context}: {:?}",
                        automatic.decision
                    );

                    let explicit =
                        parse_dedicated_import_bytes_with_decision(filename, &sheet, parser);
                    assert_eq!(explicit.decision.error_code(), None, "{context}");
                    assert_eq!(explicit.decision.status, "no_match", "{context}");
                    assert!(explicit.decision.selected_parser_id.is_none(), "{context}");
                    assert!(explicit.parsed.is_none(), "{context}");
                }
            }
        }
    }
}

type CibSheetFixtureEncoder = fn(&[Vec<&str>]) -> Vec<u8>;

const CIB_SHEET_FORMATS: [(&str, CibSheetFixtureEncoder); 2] = [
    ("statement.xlsx", statement_xlsx),
    ("statement.xls", statement_html_as_xls),
];

fn statement_html_as_xls(rows: &[Vec<&str>]) -> Vec<u8> {
    // These synthetic rows contain only plain text; this is not an OLE/BIFF workbook.
    let mut html = String::from("<table>");
    for row in rows {
        html.push_str("<tr>");
        for cell in row {
            html.push_str("<td>");
            html.push_str(cell);
            html.push_str("</td>");
        }
        html.push_str("</tr>");
    }
    html.push_str("</table>");
    html.into_bytes()
}

#[test]
fn public_spreadsheet_entrypoints_agree_on_payload_formats() {
    let rows = [vec!["Header"], vec!["Example"]];
    let mut html = b"\xef\xbb\xbf \r\n\t<HtMl>".to_vec();
    html.extend(statement_html_as_xls(&rows));
    html.extend_from_slice(b"</HtMl>");

    let xlsx = statement_xlsx(&rows);
    let xls = read_import_sample("abc_statement_sample.xls");
    for (format, bytes, row_count, marker) in [
        ("XLSX", xlsx.as_slice(), 2, "Example"),
        ("OLE/BIFF XLS", xls.as_slice(), 4, "交易日期"),
        ("HTML table export", html.as_slice(), 2, "Example"),
    ] {
        validate_dedicated_spreadsheet_payload(bytes)
            .unwrap_or_else(|error| panic!("{format} validation: {error:?}"));
        let preview = parse_spreadsheet_preview_rows(bytes)
            .unwrap_or_else(|error| panic!("{format} preview: {error:?}"));
        let full = parse_spreadsheet_rows(bytes)
            .unwrap_or_else(|error| panic!("{format} full read: {error:?}"));
        assert_eq!(preview.total_rows, row_count, "{format}");
        assert_eq!(full.len(), row_count, "{format}");
        assert_eq!(preview.rows, full, "{format}");
        assert!(
            full.iter().flatten().any(|cell| cell.contains(marker)),
            "{format}"
        );
    }

    let padded_xlsx = [b" ".as_slice(), xlsx.as_slice()].concat();
    let bom_xls = [b"\xef\xbb\xbf".as_slice(), xls.as_slice()].concat();
    let non_workbook_zip = xlsx_with_archive_entry_count(1);
    for (format, bytes) in [
        ("raw text", b"Header,Example\n".as_slice()),
        (
            "XML with table markup",
            br#"<?xml version="1.0"?><table><tr><td>Example</td></tr></table>"#,
        ),
        ("wrong ZIP signature", b"PK\x03\x05"),
        ("ZIP without a workbook", non_workbook_zip.as_slice()),
        ("XLSX with leading space", padded_xlsx.as_slice()),
        ("OLE/BIFF XLS with BOM", bom_xls.as_slice()),
    ] {
        for (entrypoint, result) in [
            ("validation", validate_dedicated_spreadsheet_payload(bytes)),
            ("preview", parse_spreadsheet_preview_rows(bytes).map(|_| ())),
            ("full read", parse_spreadsheet_rows(bytes).map(|_| ())),
        ] {
            assert_eq!(
                result.map_err(|error| error.kind()),
                Err(SpreadsheetValidationErrorKind::Invalid),
                "{format} {entrypoint}",
            );
        }
    }
}

#[test]
fn html_preview_accepts_bare_rows_without_generic_format_detection() {
    const PREVIEW_ROWS: usize = 512;
    let mut fragment = "<tr><td>sample</td></tr>".repeat(PREVIEW_ROWS);
    fragment.push_str("<tr><td>after preview</td></tr>");

    let (rows, total) = parse_html_spreadsheet_preview_rows(fragment.as_bytes())
        .expect("the explicit HTML reader accepts bare rows");
    assert_eq!(rows, vec![vec!["sample".to_owned()]; PREVIEW_ROWS]);
    assert_eq!(total, PREVIEW_ROWS + 1);
    assert_eq!(
        parse_spreadsheet_preview_rows(fragment.as_bytes())
            .expect_err("generic format detection requires an HTML prefix")
            .kind(),
        SpreadsheetValidationErrorKind::Invalid
    );

    let table = format!("<table>{fragment}</table>");
    let generic = parse_spreadsheet_preview_rows(table.as_bytes()).expect("a full HTML table");
    assert_eq!(generic.rows, rows);
    assert_eq!(generic.total_rows, total);

    assert!(parse_html_spreadsheet_preview_rows(b"<tr><td>unclosed row</td>").is_none());
    assert!(parse_html_spreadsheet_preview_rows(b"<tr><td> </td></tr>").is_none());

    // Rows outside the sample must still pass the worksheet's 128-column limit.
    let cells = "<td>x</td>".repeat(129);
    fragment.push_str(&format!("<tr>{cells}</tr>"));
    assert!(parse_html_spreadsheet_preview_rows(fragment.as_bytes()).is_none());
}

#[test]
fn xlsx_preview_samples_but_generic_and_cib_full_reads_keep_the_last_row() {
    // The preview cap is not exported by the parser crate. Pin its public behavior here.
    const PREVIEW_ROWS: usize = 512;
    const LAST_TRADE_TIME: &str = "2026-03-02 11:00:01";
    let trade_times: Vec<_> = (0..PREVIEW_ROWS)
        .map(|i| format!("2026-03-01 10:{:02}:{:02}", i / 60, i % 60))
        .collect();
    let [header, ..] = cib_debit_sample_xlsx_rows();
    let mut rows = vec![header];
    rows.extend(trade_times.iter().map(|trade_time| {
        vec![
            trade_time.as_str(),
            "2026-03-01",
            "",
            "1.00",
            "201.00",
            "合成收入",
            "手机银行",
            "测试商户",
        ]
    }));
    rows.push(vec![
        LAST_TRADE_TIME,
        "2026-03-02",
        "12.34",
        "",
        "188.66",
        "合成支出",
        "手机银行",
        "测试商户",
    ]);
    let sheet = statement_xlsx(&rows);

    let preview = parse_spreadsheet_preview_rows(&sheet).expect("preview XLSX rows");
    assert_eq!(preview.rows.len(), PREVIEW_ROWS);
    assert_eq!(preview.total_rows, PREVIEW_ROWS + 2); // header + 513 transactions

    // Generic and dedicated XLSX readers need not interpret cell formatting alike.
    let full = parse_spreadsheet_rows(&sheet).expect("full generic XLSX rows");
    assert_eq!(full.len(), PREVIEW_ROWS + 2);
    assert_eq!(full.last().expect("last generic row")[0], LAST_TRADE_TIME);

    let parsed = parse_dedicated_import_bytes("statement.xlsx", &sheet, "cib")
        .expect("full CIB debit XLSX import");
    assert_eq!(parsed.parser_id, "cib");
    assert_eq!(parsed.bills.len(), PREVIEW_ROWS + 1);
    let last = parsed.bills.last().expect("last CIB debit transaction");
    assert_eq!(last.date, LAST_TRADE_TIME);
    assert_eq!(last.transaction_type, "支出");
    assert_eq!(last.amount.to_cents(), -1_234);
}

#[test]
fn bank_owned_csv_uses_exact_source_date_aliases_without_skipping_foreign_headers() {
    for (parser_id, title, counterparty, middle, last, fallback, foreign) in [
        (
            "abc",
            "中国农业银行账户明细查询",
            "对手信息",
            "交易⽇期",
            "记账日期",
            "交易⽇期",
            "交易时间",
        ),
        (
            "cmbc",
            "中国民生银行股份有限公司个人账户对账单",
            "交易对手",
            "记账日期",
            "交易时间",
            "交易时间",
            "交易⽇期",
        ),
    ] {
        let table = |date_header| {
            format!("{date_header},交易金额,{counterparty}\n2026-03-14 07:08:09,-12.34,合成商户\n")
        };
        let own_table = table(fallback);
        let exact = format!("{title}\n{own_table}");
        let near = "交易日期说明";
        // Put the lowest-priority exact alias first. The last row has only a near alias.
        let all_aliases = format!(
            "{title}\n{last},{middle},交易日期,交易金额,{counterparty},{near}\n\
             2026-03-11 01:02:03,2026-03-12 04:05:06,2026-03-13,-12.34,合成商户,\n\
             2026-03-15 01:02:03,2026-03-16 04:05:06,,5.67,合成商户,\n\
             2026-03-17 07:08:09,,,8.90,合成商户,\n\
             ,,,4.56,合成商户,2026-03-18 10:11:12\n"
        );
        let near_alias = format!("{title}\n{}", table(near));
        // The first header is plausible across banks, but its date column belongs only
        // to the other bank. A valid own table below it must not trigger a second scan.
        let foreign_first = format!("{title}\n{}{own_table}", table(foreign));

        for requested in [parser_id, "auto"] {
            for (csv, expected) in [
                (&exact, &[("2026-03-14 07:08:09", -1_234, false)][..]),
                (
                    &all_aliases,
                    &[
                        ("2026-03-13 00:00:00", -1_234, true),
                        ("2026-03-16 04:05:06", 567, false),
                        ("2026-03-17 07:08:09", 890, false),
                    ][..],
                ),
            ] {
                let parsed =
                    parse_dedicated_import_bytes("statement.csv", csv.as_bytes(), requested)
                        .unwrap_or_else(|| panic!("{parser_id}/{requested}: expected a match"));
                assert_eq!(parsed.parser_id, parser_id, "{parser_id}/{requested}");
                assert_eq!(
                    parsed.bills.len(),
                    expected.len(),
                    "{parser_id}/{requested}"
                );
                for (bill, &(date, cents, date_only)) in parsed.bills.iter().zip(expected) {
                    assert_eq!(bill.source_account_id, parser_id, "{parser_id}/{requested}");
                    assert_eq!(
                        (
                            bill.date.as_str(),
                            bill.amount.to_cents(),
                            bill.observed_date_only
                        ),
                        (date, cents, date_only),
                        "{parser_id}/{requested}",
                    );
                }
            }

            for (case, csv) in [
                ("near alias", &near_alias),
                ("foreign first", &foreign_first),
            ] {
                let selected = parse_dedicated_import_bytes_with_decision(
                    "statement.csv",
                    csv.as_bytes(),
                    requested,
                );
                assert_eq!(
                    selected.decision.status, "no_match",
                    "{parser_id}/{requested}/{case}"
                );
                assert!(selected.parsed.is_none(), "{parser_id}/{requested}/{case}");
            }
        }
    }
}

#[test]
fn bank_csv_owned_header_does_not_fall_back_to_legacy_fragments() {
    for (owner, title, date, companion) in [
        ("abc", "中国农业银行账户明细查询", "交易日期", "对手信息"),
        (
            "cmbc",
            "中国民生银行股份有限公司个人账户对账单",
            "交易时间",
            "交易对手",
        ),
    ] {
        for delimiter in [',', '\t'] {
            let header = format!("{date}{delimiter}交易金额{delimiter}{companion}");
            let near_header = format!("{header}说明");
            let row = format!("2026-03-14 07:08:09{delimiter}-12.34{delimiter}合成商户");
            let valid_table = format!("{header}\n{row}\n");
            let near_table = format!("{near_header}\n{row}\n");
            // The broad date+amount header ends the title scan even though its
            // companion is only a substring match. A later exact table cannot rescue it.
            let blocked = format!("{title}\n{near_table}{valid_table}");
            let control = format!("{title}\n{valid_table}");

            for requested in [owner, "auto"] {
                let case = format!("{owner}/{delimiter:?}/{requested}");
                let rejected = parse_dedicated_import_bytes_with_decision(
                    "statement.csv",
                    blocked.as_bytes(),
                    requested,
                );
                assert_eq!(rejected.decision.status, "no_match", "{case}");
                assert!(rejected.decision.selected_parser_id.is_none(), "{case}");
                assert!(rejected.decision.candidates.is_empty(), "{case}");
                assert!(rejected.parsed.is_none(), "{case}");

                let matched = parse_dedicated_import_bytes_with_decision(
                    "statement.csv",
                    control.as_bytes(),
                    requested,
                );
                assert_eq!(matched.decision.status, "matched", "{case}");
                assert_eq!(
                    matched.decision.selected_parser_id.as_deref(),
                    Some(owner),
                    "{case}"
                );
                let parsed = matched.parsed.expect("exact companion must match");
                assert_eq!(parsed.parser_id, owner, "{case}");
                let [bill] = parsed.bills.as_slice() else {
                    panic!("{case}: expected one synthetic bill");
                };
                assert_eq!(bill.amount.to_cents(), -1234, "{case}");
                assert_eq!(bill.transaction_type, "支出", "{case}");
            }

            // Without a recognized title, the legacy source probe still accepts
            // the companion fragment; only the owned-header branch is strict.
            let legacy =
                parse_dedicated_import_bytes("statement.csv", near_table.as_bytes(), owner)
                    .expect("untitled legacy fragment must remain compatible");
            assert_eq!(legacy.parser_id, owner);
            assert_eq!(legacy.bills.len(), 1);
            assert_eq!(legacy.bills[0].amount.to_cents(), -1234);
        }
    }
}

#[test]
fn bank_owned_csv_keeps_source_amount_columns_and_precedence() {
    fn check(owner: &str, title: &str, case: &str, table: &str, expected: &[(&str, i64)]) {
        let csv = format!("{title}\n{table}");
        for requested in [owner, "auto"] {
            let context = format!("{owner}/{requested}/{case}");
            let selected = parse_dedicated_import_bytes_with_decision(
                "statement.csv",
                csv.as_bytes(),
                requested,
            );
            if expected.is_empty() {
                assert_eq!(selected.decision.status, "no_match", "{context}");
                assert!(selected.parsed.is_none(), "{context}");
                continue;
            }
            assert_eq!(selected.decision.status, "matched", "{context}");
            let parsed = selected
                .parsed
                .unwrap_or_else(|| panic!("{context}: expected a matched statement"));
            assert_eq!(parsed.parser_id, owner, "{context}");
            assert_eq!(parsed.bills.len(), expected.len(), "{context}");
            for (bill, &(direction, cents)) in parsed.bills.iter().zip(expected) {
                assert_eq!(bill.source_account_id, owner, "{context}");
                assert_eq!(bill.transaction_type, direction, "{context}");
                assert_eq!(bill.amount.to_cents(), cents, "{context}");
            }
        }
    }

    const ABC: &str = "中国农业银行账户明细查询";
    for (case, date, credit, debit, signed, peer) in [
        (
            "ordinary",
            "交易日期",
            "收入金额",
            "支出金额",
            "交易金额",
            "对手信息",
        ),
        (
            "Kangxi",
            "交易⽇期",
            "收⼊⾦额",
            "⽀出⾦额",
            "交易⾦额",
            "对⼿信息",
        ),
    ] {
        // No counterparty header: the split columns must establish ownership on their own.
        let split = format!(
            "{date},交易时间,{credit},{debit},{signed}\n\
             2026-02-01,08:00:00,\"90,071,992,547,409.93\",15.00,-19.00\n\
             2026-02-02,08:00:00,0,3.25,9.00\n\
             2026-02-03,08:00:00,,,-4.51\n"
        );
        check(
            "abc",
            ABC,
            case,
            &split,
            &[
                ("收入", 9_007_199_254_740_993),
                ("支出", -325),
                ("支出", -451),
            ],
        );
        let single = format!("{date},{signed},{peer}\n2026-02-01,+8.12,合成商户\n");
        check("abc", ABC, case, &single, &[("收入", 812)]);
    }
    // When both aliases have values, the ordinary column wins; a blank lets the alias through.
    let abc_mixed = "\
交易日期,交易时间,收⼊⾦额,收入金额,支出金额
2026-02-01,08:00:00,12.34,5.67,3.25
2026-02-02,08:00:00,12.34,,3.25
";
    check(
        "abc",
        ABC,
        "coexisting aliases",
        abc_mixed,
        &[("收入", 567), ("收入", 1234)],
    );

    const CMBC: &str = "中国民生银行股份有限公司个人账户对账单";
    // A valid single-amount header does not need the exact balance column. Blank single
    // amounts fall back to split cells; an invalid nonempty single amount does not.
    let cmbc_single = "\
交易时间,交易金额,存入金额,支出金额,交易对手,账户余额说明,收/支
2026-02-01 08:00:00,-12.34,5.67,8.90,合成商户,100.00,
2026-02-02 08:00:00,,-2.47,8.90,合成商户,100.00,支出
2026-02-03 08:00:00,,,3.25,合成商户,100.00,收入
2026-02-04 08:00:00,bad,5.67,,合成商户,100.00,
";
    check(
        "cmbc",
        CMBC,
        "single and split",
        cmbc_single,
        &[("支出", -1234), ("收入", 247), ("支出", -325)],
    );
    for (balance, expected) in [
        (",账户余额", &[("收入", 567), ("支出", -890)][..]),
        (",账户余额说明", &[][..]),
        ("", &[][..]),
    ] {
        let value = if balance.is_empty() { "" } else { ",100.00" };
        let split = format!(
            "交易时间,存入金额,支出金额{balance}\n\
             2026-02-01 08:00:00,5.67,{value}\n\
             2026-02-02 08:00:00,,8.90{value}\n"
        );
        check("cmbc", CMBC, balance, &split, expected);
    }

    const ICBC: &str = "中国工商银行历史明细";
    for (date, amount, expected) in [
        ("交易日期", "交易金额", &[("支出", -1234)][..]),
        ("记账日期", "金额", &[("支出", -1234)][..]),
        ("交易日期", "收入/支出金额", &[("支出", -1234)][..]),
        ("交易日期", "金额", &[][..]),
        ("记账日期", "交易金额", &[][..]),
        ("记账日期", "收入/支出金额", &[][..]),
    ] {
        let table = format!("{date},{amount},对方户名,对方账号\n2026-02-01,-12.34,合成商户,\n");
        check("icbc", ICBC, &format!("{date}/{amount}"), &table, expected);
    }
}

#[test]
fn abc_and_cmbc_header_candidates_keep_date_alias_precedence() {
    for (parser_id, title, fallback) in [
        ("abc", "中国农业银行账户明细查询", "交易⽇期"),
        ("cmbc", "中国民生银行股份有限公司个人账户对账单", "记账日期"),
    ] {
        let sheet = statement_xlsx(&[
            vec![title],
            // Joining these cells without a separator would pick the decoy header.
            vec!["交易", "日期", "交易金额"],
            vec![fallback, "交易日期", "交易金额"],
            vec!["2026-01-09 18:00:01", "2026-01-02", "-12.34"],
            vec!["2026-01-03 07:08:09", "", "5.67"],
        ]);

        for requested in [parser_id, "auto"] {
            let parsed = parse_dedicated_import_bytes("statement.xlsx", &sheet, requested)
                .unwrap_or_else(|| panic!("{parser_id}/{requested}: expected a match"));
            assert_eq!(parsed.parser_id, parser_id, "{parser_id}/{requested}");
            assert_eq!(parsed.bills.len(), 2, "{parser_id}/{requested}");
            for (bill, (date, cents, date_only)) in parsed.bills.iter().zip([
                ("2026-01-02 00:00:00", -1_234, true),
                ("2026-01-03 07:08:09", 567, false),
            ]) {
                assert_eq!(bill.source_account_id, parser_id, "{parser_id}/{requested}");
                assert!(bill.transaction_id.is_empty(), "{parser_id}/{requested}");
                assert_eq!(
                    (
                        bill.date.as_str(),
                        bill.amount.to_cents(),
                        bill.observed_date_only
                    ),
                    (date, cents, date_only),
                    "{parser_id}/{requested}",
                );
            }
        }
    }
}

#[test]
fn icbc_header_markers_match_across_cells_but_not_split_literals() {
    let title = ["中国工商银行历史明细"];
    let decoy = ["交易", "日期", "收入/支出金额", "对方户名", "收/支"];
    let header = ["交易日期", "摘要", "收入/支出金额", "对方户名", "收/支"];
    let transaction = ["2026-03-01", "合成支出", "12.34", "测试商户", "支出"];
    let with_header = statement_xlsx(&[
        title.to_vec(),
        decoy.to_vec(),
        header.to_vec(),
        transaction.to_vec(),
    ]);
    let without_header = statement_xlsx(&[title.to_vec(), decoy.to_vec(), transaction.to_vec()]);

    for requested in ["auto", "icbc"] {
        let result =
            parse_dedicated_import_bytes_with_decision("statement.xlsx", &with_header, requested);
        assert_eq!(result.decision.status, "matched", "{requested}");
        let parsed = result.parsed.expect("complete ICBC header after decoy");
        assert_eq!(parsed.parser_id, "icbc", "{requested}");
        assert_eq!(parsed.bills.len(), 1, "{requested}");
        let bill = &parsed.bills[0];
        assert_eq!(bill.date, "2026-03-01 00:00:00", "{requested}");
        assert_eq!(bill.transaction_type, "支出", "{requested}");
        assert_eq!(bill.amount.to_cents(), -1_234, "{requested}");

        let result = parse_dedicated_import_bytes_with_decision(
            "statement.xlsx",
            &without_header,
            requested,
        );
        assert_eq!(result.decision.status, "no_match", "{requested}");
        assert!(result.parsed.is_none(), "{requested}");
    }
}

#[test]
fn cib_parsers_reject_split_xlsx_headers_even_with_a_bank_title() {
    for (title, rows, split_column) in [
        ("兴业银行", cib_debit_sample_xlsx_rows(), "交易渠道"),
        ("兴业银行信用卡", cib_credit_sample_xlsx_rows(), "尾号4位"),
    ] {
        // Leave the dates and amounts aligned with the first row, but move one required
        // column to a second row. The whole sheet has every column, no single row does.
        let [mut header, income, expense] = rows;
        let mut continuation = vec![""; header.len()];
        let column = header
            .iter()
            .position(|&name| name == split_column)
            .unwrap();
        std::mem::swap(&mut header[column], &mut continuation[column]);
        let sheet = statement_xlsx(&[vec![title], header, continuation, income, expense]);

        for requested in ["auto", "cib", "cib_credit"] {
            let result =
                parse_dedicated_import_bytes_with_decision("statement.xlsx", &sheet, requested);
            assert_eq!(result.decision.status, "no_match", "{title}: {requested}");
            assert!(
                result.decision.error_code().is_none(),
                "{title}: {requested}"
            );
            assert!(result.parsed.is_none(), "{title}: {requested}");
        }
    }
}

fn cib_debit_sample_xlsx_rows() -> [Vec<&'static str>; 3] {
    [
        vec![
            "交易时间",
            "记账日",
            "支出",
            "收入",
            "账户余额",
            "摘要",
            "交易渠道",
            "对方户名",
        ],
        vec![
            "2026-03-01 10:00:00",
            "2026-03-01",
            "",
            "15.00",
            "215.00",
            "退款",
            "网联渠道",
            "测试商户",
        ],
        vec![
            "20260302 11:00:00",
            "20260302",
            "7.50",
            "",
            "207.50",
            "消费",
            "手机银行",
            "测试超市",
        ],
    ]
}

fn cib_credit_sample_xlsx_rows() -> [Vec<&'static str>; 3] {
    [
        vec![
            "交易日期",
            "记账日期",
            "交易金额",
            "交易摘要",
            "尾号4位",
            "交易对方",
            "交易流水号",
        ],
        vec![
            "20260305 09:15:00",
            "20260305",
            "-12.00",
            "退款",
            "1234",
            "测试商户",
            "TEST-X-0001",
        ],
        vec![
            "20260306 20:00:00",
            "20260306",
            "45.60",
            "消费",
            "1234",
            "测试超市",
            "TEST-X-0002",
        ],
    ]
}

fn import_sample_path(filename: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures/import_samples")
        .join(filename)
}

fn read_import_sample(filename: &str) -> Vec<u8> {
    std::fs::read(import_sample_path(filename)).expect("fixture reads")
}

fn xlsx_with_archive_entry_count(entry_count: usize) -> Vec<u8> {
    let cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default();
    for index in 0..entry_count {
        writer
            .start_file(format!("entry-{index}.xml"), options)
            .expect("start bounded invalid XLSX entry");
        writer
            .write_all(b"<x/>")
            .expect("write bounded invalid XLSX entry");
    }
    writer
        .finish()
        .expect("finish bounded invalid XLSX")
        .into_inner()
}

fn bounded_invalid_xlsx(
    dimension: &str,
    sheet_data: &str,
    shared_strings: Option<&str>,
) -> Vec<u8> {
    let cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default();
    for (name, contents) in [
        ("[Content_Types].xml", "<Types/>"),
        (
            "xl/workbook.xml",
            r#"<workbook><sheets><sheet name="Sheet1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
    ] {
        writer.start_file(name, options).expect("start XLSX entry");
        writer
            .write_all(contents.as_bytes())
            .expect("write XLSX entry");
    }
    writer
        .start_file("xl/worksheets/sheet1.xml", options)
        .expect("start worksheet");
    writer
        .write_all(
            format!(
                r#"<worksheet><dimension ref="{dimension}"/><sheetData>{sheet_data}</sheetData></worksheet>"#
            )
            .as_bytes(),
        )
        .expect("write worksheet");
    if let Some(shared_strings) = shared_strings {
        writer
            .start_file("xl/sharedStrings.xml", options)
            .expect("start shared strings");
        writer
            .write_all(shared_strings.as_bytes())
            .expect("write shared strings");
    }
    writer.finish().expect("finish XLSX").into_inner()
}

/// 构造与既有 dedicated 表格回归样本同形状的最小 XLSX，用于覆盖 xls/xlsx 解析分支。
fn statement_xlsx(rows: &[Vec<&str>]) -> Vec<u8> {
    let cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default();
    let total_cells = rows.iter().map(Vec::len).sum::<usize>();
    let mut shared_strings = format!(
        r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{total_cells}" uniqueCount="{total_cells}">"#
    );
    let mut sheet_data = String::new();
    let mut index = 0usize;
    for (row_index, row) in rows.iter().enumerate() {
        sheet_data.push_str(&format!("<row r=\"{}\">", row_index + 1));
        for (column_index, value) in row.iter().enumerate() {
            shared_strings.push_str(&format!("<si><t>{value}</t></si>"));
            sheet_data.push_str(&format!(
                "<c r=\"{}{}\" t=\"s\"><v>{index}</v></c>",
                xlsx_column_name(column_index + 1),
                row_index + 1
            ));
            index += 1;
        }
        sheet_data.push_str("</row>");
    }
    shared_strings.push_str("</sst>");
    let last_column = xlsx_column_name(rows.iter().map(Vec::len).max().unwrap_or(1));
    let dimension = format!("A1:{last_column}{}", rows.len().max(1));
    for (name, contents) in [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#,
        ),
        ("xl/sharedStrings.xml", shared_strings.as_str()),
    ] {
        writer.start_file(name, options).expect("start XLSX entry");
        writer
            .write_all(contents.as_bytes())
            .expect("write XLSX entry");
    }
    writer
        .start_file("xl/worksheets/sheet1.xml", options)
        .expect("start worksheet");
    writer
        .write_all(
            format!(
                r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="{dimension}"/><sheetData>{sheet_data}</sheetData></worksheet>"#
            )
            .as_bytes(),
        )
        .expect("write worksheet");
    writer.finish().expect("finish XLSX").into_inner()
}

fn xlsx_column_name(mut column: usize) -> String {
    let mut output = String::new();
    while column > 0 {
        let remainder = (column - 1) % 26;
        output.insert(
            0,
            char::from(b'A' + u8::try_from(remainder).unwrap_or_default()),
        );
        column = (column - 1) / 26;
    }
    output
}
