// 中文导读：建设银行龙卡电子账单 PDF 只从受验证的交易区读取结算流水。
// 不变式：原币不作为人民币入账，卡号尾号与期初余额不输出，坏行拒绝整份账单。

use bill_analyser_core::{parse_bill_datetime, Money};

use crate::RawBill;

use super::{
    amount::StatementAmount,
    common::{has_fixed_ascii_digits, has_iso_date_shape, statement_chars_without_whitespace},
    types::{
        DedicatedParseOutcome, DedicatedParserInput, RecognizedEmptySource, RepaymentEvidence,
    },
};

pub(super) const PARSER_ID: &str = "ccb_credit";
const TITLE: &str = "中国建设银行信用卡电子账单";
const SECTION: &str = "【交易明细】";
const HEADER: &str = "交易日银行记账日卡号后四位交易描述交易币/金额结算币/金额";
const ENGLISH_HEADER: &str = "T-DateP-DateCardNumberDescriptionTrans.Curr/AmtSett.Curr/Amt";
const END: &str = "***结束TheEnd***";
const OPENING_ACCOUNT: &str = "[人民币账户]RMBAccount";

#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> DedicatedParseOutcome {
    let Some(statement) = input
        .pdf_document()
        .and_then(|document| statement_rows(document.unaligned_pages()))
    else {
        return DedicatedParseOutcome::NoMatch;
    };
    let verified_empty = statement
        .repayment_evidence
        .is_verified()
        .then_some(RecognizedEmptySource::Ccb);
    DedicatedParseOutcome::from_strict_statement(PARSER_ID, &statement.raws, verified_empty)
        .unwrap_or(DedicatedParseOutcome::NoMatch)
}

fn compact(row: &[String]) -> String {
    row.iter()
        .flat_map(|cell| statement_chars_without_whitespace(cell))
        .collect()
}

fn words(row: &[String]) -> impl Iterator<Item = &str> {
    row.iter().flat_map(|cell| cell.split_whitespace())
}

/// Some PDF generators split both date cells in the middle of the month.
/// Rejoin only the observed six-/four-character fragments with an ISO shape.
fn take_date<'a>(tokens: &mut impl Iterator<Item = &'a str>) -> Option<String> {
    let first = tokens.next()?;
    if has_iso_date_shape(first) {
        return Some(first.to_string());
    }
    if first.len() != 6 {
        return None;
    }
    let second = tokens.next()?;
    let date = [first, second].concat();
    has_iso_date_shape(&date).then_some(date)
}

fn structural_row(row: &[String], marker: &str) -> bool {
    let mut tokens = words(row);
    matches!(marker, TITLE | SECTION | HEADER | END)
        || (take_date(&mut tokens).is_some() && take_date(&mut tokens).is_some())
}

#[derive(Default)]
struct StatementRows {
    raws: Vec<RawBill>,
    repayment_evidence: RepaymentEvidence,
}

/// The cover and disclosures may be on separate pages. Once the complete table
/// starts, every nonempty row must be understood until the explicit terminator.
/// Continued pages lack headings in this format; the open table carries across
/// page boundaries instead of discarding those rows or inventing a new table.
fn statement_rows(pages: &[Vec<Vec<String>>]) -> Option<StatementRows> {
    let mut rows = pages
        .iter()
        .flatten()
        .map(|row| (row.as_slice(), compact(row)))
        .filter(|(_, marker)| !marker.is_empty())
        .peekable();
    if rows.find(|(row, marker)| structural_row(row, marker))?.1 != TITLE
        || rows.find(|(row, marker)| structural_row(row, marker))?.1 != SECTION
        || rows.next()?.1 != HEADER
    {
        return None;
    }

    rows.next_if(|(_, marker)| marker == ENGLISH_HEADER);
    if let Some((row, marker)) = rows.next_if(|(_, marker)| marker.starts_with(OPENING_ACCOUNT)) {
        if !marker.contains("上期账单余额") {
            return None;
        }
        decimal(words(row).last()?)?;
    }

    let mut statement = StatementRows::default();
    loop {
        let (row, marker) = rows.next()?;
        if marker == END {
            break;
        }
        if let Some(bill) = transaction(row, &mut statement.repayment_evidence)? {
            statement.raws.push(bill);
        }
    }
    // Reject any structural row following END before returning the evidence.
    (!rows.any(|(row, marker)| structural_row(row, &marker))).then_some(statement)
}

fn transaction(
    row: &[String],
    repayment_evidence: &mut RepaymentEvidence,
) -> Option<Option<RawBill>> {
    let mut tokens = words(row);
    let trade_date = take_date(&mut tokens)?;
    let posting_date = take_date(&mut tokens)?;
    let tokens = tokens.collect::<Vec<_>>();
    let [card_tail, detail @ .., trade_currency, trade_amount, "CNY", billed_amount] =
        tokens.as_slice()
    else {
        return None;
    };
    if !has_fixed_ascii_digits(card_tail, 4)
        || detail.is_empty()
        || !matches!(*trade_currency, "CNY" | "USD")
    {
        return None;
    }
    parse_bill_datetime(&posting_date)?;
    parse_bill_datetime(&trade_date)?;
    let trade_time = trade_date;
    let trade_amount = decimal(trade_amount)?;
    let billed_amount = decimal(billed_amount)?;
    let amount = billed_amount.checked_abs().ok()?;
    if !amount.is_valid_transaction_amount()
        || trade_amount == Money::ZERO
        || trade_amount.is_negative() != billed_amount.is_negative()
        || (*trade_currency == "CNY" && trade_amount != billed_amount)
    {
        return None;
    }

    let description = detail.join(" ");
    let compact_description = detail.concat();
    let is_refund = ["退款", "退货"]
        .iter()
        .any(|marker| compact_description.contains(marker));
    if compact_description.contains("还款") {
        // Exclude the observed one-legged repayment, not a purchase or income.
        // Other repayment labels or reversals need separate accounting evidence.
        let exact_repayment = compact_description == "转账还款";
        let repayment = exact_repayment
            || compact_description
                .strip_prefix("手机银行按卡转账还款")
                .is_some_and(|holder| {
                    (2..=4).contains(&holder.chars().count())
                        && holder
                            .chars()
                            .all(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
                        && !["撤销", "冲正", "手续费", "退回", "退款", "失败", "退货"]
                            .iter()
                            .any(|word| holder.contains(word))
                });
        if !repayment || !billed_amount.is_negative() {
            return None;
        }
        // Legacy mobile and non-CNY repayments still skip, but cannot prove
        // a repayment-only statement. CNY equality was validated above.
        repayment_evidence.observe(exact_repayment && *trade_currency == "CNY");
        return Some(None);
    }
    let transaction_type = match (billed_amount.is_negative(), is_refund) {
        (false, false) => "支出",
        (true, false) => "收入", // Unlabeled statement credit, not an inferred refund.
        (true, true) => "退款",
        (false, true) => return None,
    };
    Some(Some(RawBill {
        trade_time,
        amount: amount.to_yuan_string(),
        transaction_type: transaction_type.to_string(),
        description,
        remark: if *trade_currency == "USD" {
            format!("原交易 USD {}", trade_amount.to_yuan_string())
        } else {
            String::new()
        },
        memo: if billed_amount.is_negative() && !is_refund {
            "原账单贷记".to_string()
        } else {
            String::new()
        },
        channel: "建设银行信用卡".to_string(),
        ..RawBill::default()
    }))
}
// Only this verified layout uses Unicode minus as a sign glyph.
fn decimal(text: &str) -> Option<Money> {
    if let Some(magnitude) = text.strip_prefix('−') {
        StatementAmount::GroupedCents.parse(&format!("-{magnitude}"))
    } else {
        StatementAmount::GroupedCents.parse(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::test_document;

    fn row(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|cell| (*cell).to_string()).collect()
    }

    fn header() -> Vec<String> {
        row(&[
            "交易日",
            "银行记账日",
            "卡号后四位",
            "交易描述",
            "交易币/金额",
            "结算币/金额",
        ])
    }

    fn txn(detail: &str, currency: &str, original: &str, billed: &str) -> Vec<String> {
        row(&[
            "2041-04-02",
            "2041-04-03",
            "0000",
            detail,
            currency,
            original,
            "CNY",
            billed,
        ])
    }

    fn cover_and_table() -> Vec<Vec<Vec<String>>> {
        vec![
            vec![row(&[TITLE]), row(&["合成封面"])],
            vec![row(&["合成账期", "2041-04-25"]), Vec::new()],
            vec![
                row(&[SECTION]),
                header(),
                row(&[
                    "T",
                    "-Date",
                    "P-Date",
                    "Card Number",
                    "Description",
                    "Trans.Curr/Amt",
                    "Sett.Curr/Amt",
                ]),
                row(&["[人民币账户] RMB Account", "上期账单余额", "31.33"]),
            ],
        ]
    }

    fn parse_pages(pages: Vec<Vec<Vec<String>>>) -> DedicatedParseOutcome {
        let document = test_document(pages);
        parse(&DedicatedParserInput::new(
            "synthetic.pdf",
            &[],
            None,
            Some(&document),
        ))
    }

    #[test]
    fn cross_page_details_preserve_gross_settlement_and_credits() {
        let mut pages = cover_and_table();
        pages[2].push(txn("合成商户 A", "CNY", "1,321.43", "1,321.43"));
        pages[2].extend([
            txn("转账还款", "CNY", "-77.55", "-77.55"),
            txn("手机银行按卡转账还款合成", "CNY", "-4.56", "-4.56"),
            txn("转账还款", "USD", "-1.23", "-8.76"),
        ]);
        let mut foreign = txn("合成境外 B", "USD", "12.34", "89.01");
        foreign.splice(..2, row(&["2041-0", "4-02", "2041-0", "4-03"]));
        pages.push(vec![
            row(&[" \t", "\u{3000}"]),
            foreign,
            txn("合成商户 A 退款", "CNY", "−22.33", "−22.33"),
            txn("合成未注明贷记", "CNY", "-4.56", "-4.56"),
            row(&["***", "结束", "The End", "***"]),
            row(&["合成尾页说明"]),
        ]);
        let DedicatedParseOutcome::Bills(bills) = parse_pages(pages) else {
            panic!("a mixed statement must still return its ordinary bills");
        };
        assert_eq!(bills.len(), 4);
        assert_eq!(
            bills
                .iter()
                .map(|bill| (bill.transaction_type.as_str(), bill.amount.to_cents()))
                .collect::<Vec<_>>(),
            [
                ("支出", -132143),
                ("支出", -8901),
                ("退款", 2233),
                ("收入", 456)
            ]
        );
        assert!(bills.iter().all(|bill| bill.source_account_id == PARSER_ID
            && bill.date == "2041-04-02 00:00:00"
            && !bill.description.contains("0000")
            && bill.transaction_id.is_empty()));
        assert_eq!(bills[0].payment_method, "建设银行信用卡");
        assert!(bills[0].parser_tags.contains(&"channel:credit_card".into()));
        assert!(bills[1].description.contains("原交易 USD 12.34"));
        assert!(bills[3].description.contains("原账单贷记"));
    }

    #[test]
    fn zero_row_match_requires_only_verified_repayments_and_a_complete_statement() {
        let verified = txn("转 账还 款", "CNY", "−1.23", "-1.23");
        let mut complete = cover_and_table();
        complete.push(vec![verified.clone(), row(&[END])]);
        assert_eq!(
            parse_pages(complete),
            DedicatedParseOutcome::RecognizedEmpty(RecognizedEmptySource::Ccb)
        );

        let no_match = DedicatedParseOutcome::NoMatch;
        assert_eq!(
            parse(&DedicatedParserInput::new("not.pdf", &[], None, None)),
            no_match
        );
        let mut missing_end = cover_and_table();
        missing_end[2].push(verified.clone());
        assert_eq!(parse_pages(missing_end), no_match);

        let mut empty = cover_and_table();
        empty[2].push(row(&[END]));
        assert_eq!(parse_pages(empty), no_match);

        for legacy in [
            txn("手机银行按卡转账还款合成", "CNY", "-1.23", "-1.23"),
            txn("转账还款", "USD", "-1.23", "-8.76"),
        ] {
            for rows in [
                vec![legacy.clone()],
                vec![verified.clone(), legacy.clone()],
                vec![legacy, verified.clone()],
            ] {
                let mut pages = cover_and_table();
                pages.extend(rows.into_iter().map(|row| vec![row]));
                pages.push(vec![row(&[END])]);
                assert_eq!(parse_pages(pages), no_match);
            }
        }
    }

    #[test]
    fn rejects_incomplete_or_unsupported_lines_without_partial_import() {
        let valid = txn("合成样例", "CNY", "45.67", "45.67");
        let verified = txn("转账还款", "CNY", "-1.23", "-1.23");
        let mut invalid_amount = valid.clone();
        invalid_amount[7] = "9,9.99".to_string();
        let mut invalid_date = valid.clone();
        invalid_date[1] = "2041-02-30".to_string();
        let mut missing_currency = valid.clone();
        missing_currency.remove(6);
        let mut split_currency = valid.clone();
        split_currency[6] = "C NY".to_string();
        let mut foreign_settlement = valid.clone();
        foreign_settlement[6] = "USD".to_string();
        let mut missing_description = valid.clone();
        missing_description.remove(3);
        let mut not_tail_only = valid.clone();
        not_tail_only[2] = "00000000".to_string();
        let mut invalid_trade_date = valid.clone();
        invalid_trade_date[0] = "2041-02-30".to_string();

        for bad in [
            invalid_amount,
            invalid_date,
            missing_currency,
            split_currency,
            foreign_settlement,
            missing_description,
            not_tail_only,
            invalid_trade_date,
            txn("合成样例", "EUR", "45.67", "45.67"),
            txn("合成样例", "CNY", "0.00", "0.00"),
            txn("合成样例", "USD", "0.00", "1.23"),
            txn("合成样例", "USD", "1.23", "-4.56"),
            txn("合成样例", "CNY", "1.23", "4.56"),
            txn("合成退款", "CNY", "1.23", "1.23"),
            txn("转账还款", "CNY", "1.23", "1.23"),
            txn("手机银行按卡转账还款撤销", "CNY", "-1.23", "-1.23"),
            txn("手机银行按卡转账还款手续费", "CNY", "-1.23", "-1.23"),
            txn("合成未支持的还款标签", "CNY", "-1.23", "-1.23"),
            txn("合成样例", "CNY", "1,000,000,000.00", "1,000,000,000.00"),
            row(&["合成未知行"]),
        ] {
            for prior in [&valid, &verified] {
                let mut pages = cover_and_table();
                pages[2].push(prior.clone());
                pages.push(vec![bad.clone(), row(&[END])]);
                assert_eq!(parse_pages(pages), DedicatedParseOutcome::NoMatch);
            }
        }
    }

    #[test]
    fn requires_exact_provenance_and_complete_transaction_bounds() {
        let neighbor = row(&["交易日期", "收入/支出金额", "对方户名"]);
        let valid = txn("转账还款", "CNY", "-1.23", "-1.23");
        for (page, idx, bad) in [
            (0, 0, row(&["建设银行信用卡对账单"])),
            (1, 0, valid.clone()),
            (2, 0, row(&["合成明细"])),
            (2, 1, neighbor),
            (2, 3, row(&[OPENING_ACCOUNT, "合成未知余额", "32.11"])),
            (
                2,
                3,
                row(&[OPENING_ACCOUNT, "上期账单余额", "合成损坏金额"]),
            ),
            (2, 3, row(&[OPENING_ACCOUNT, "上期账单余额", "4.567"])),
        ] {
            let mut pages = cover_and_table();
            pages[page][idx] = bad;
            pages[2].extend([valid.clone(), row(&[END])]);
            assert_eq!(parse_pages(pages), DedicatedParseOutcome::NoMatch);
        }
        let mut extra = cover_and_table();
        extra[2].extend([valid.clone(), row(&[END])]);
        assert!(statement_rows(&extra).is_some());

        let mut impossible_tail = valid.clone();
        impossible_tail[0] = "2041-02-30".to_string();
        let mut with_impossible_tail = extra.clone();
        with_impossible_tail.push(vec![impossible_tail]);
        assert_eq!(
            parse_pages(with_impossible_tail),
            DedicatedParseOutcome::NoMatch
        );

        extra.push(vec![valid]);
        assert_eq!(parse_pages(extra), DedicatedParseOutcome::NoMatch);
    }
}
