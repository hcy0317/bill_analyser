// 浦发信用卡月结单：只读取有明确人民币入账金额的交易，不重算原币金额。
use bill_analyser_core::Money;

use crate::RawBill;

use super::{
    amount::StatementAmount,
    common::{
        has_fixed_ascii_digits, parse_compact_calendar_date, statement_chars_without_whitespace,
    },
    types::{
        DedicatedParseOutcome, DedicatedParserInput, RecognizedEmptySource, RepaymentEvidence,
    },
};

pub(super) const PARSER_ID: &str = "spdb_credit";
const CHANNEL: &str = "浦发银行信用卡";
const ISSUER: &str = "上海浦东发展银行信用卡";
const HEADER: [&str; 6] = [
    "交易日期",
    "记账日期",
    "交易摘要",
    "卡号末四位",
    "交易金额",
    "原始交易金额&币种",
];
const ENGLISH_HEADER: [&str; 6] = [
    "Transaction",
    "PostingDate",
    "Description",
    "CardNo.",
    "Amount",
    "OriginalTransAmount&",
];
const ENGLISH_CONTINUATION: [&str; 2] = ["Date", "Currency"];
const TABLE_END: &str = "本期积分情况";

pub(super) fn pdf_header(row: &[String]) -> bool {
    exact_labels(row, &HEADER)
}

pub(super) fn parse(input: &DedicatedParserInput<'_>) -> DedicatedParseOutcome {
    let Some(statement) = input
        .pdf_document()
        .and_then(|document| parse_statement(document.unaligned_pages()))
    else {
        return DedicatedParseOutcome::NoMatch;
    };
    let verified_empty = statement
        .repayment_evidence
        .is_verified()
        .then_some(RecognizedEmptySource::Spdb);
    DedicatedParseOutcome::from_strict_statement(PARSER_ID, &statement.raws, verified_empty)
        .unwrap_or(DedicatedParseOutcome::NoMatch)
}

#[derive(Default)]
struct StatementRows {
    raws: Vec<RawBill>,
    repayment_evidence: RepaymentEvidence,
}

#[derive(PartialEq, Eq)]
enum TableState {
    Before,
    Caption,
    CaptionContinuation,
    Transactions,
    After,
}

fn parse_statement(pages: &[Vec<Vec<String>>]) -> Option<StatementRows> {
    use TableState::{After, Before, Caption, CaptionContinuation, Transactions};

    let mut title = false;
    let mut issuer = false;
    let mut state = Before;
    let mut pending = None;
    let mut statement = StatementRows::default();
    let mut numbered_pages = 0;
    let mut nonempty_pages = 0;
    for (page_index, page) in pages.iter().enumerate() {
        let mut observed_footer = false;
        let mut nonempty = false;
        for row in page {
            if row.iter().all(|cell| cell.trim().is_empty()) {
                continue;
            }
            nonempty = true;
            if observed_footer {
                // A numbered footer must be the final nonempty row on its page.
                return None;
            }
            let single = match row.as_slice() {
                [cell] => Some(cell.trim()),
                _ => None,
            };
            if let Some(footer) = single.and_then(page_number) {
                if footer != (page_index + 1, pages.len()) || state == CaptionContinuation {
                    return None;
                }
                observed_footer = true;
                numbered_pages += 1;
                continue;
            }
            if state == Before || state == After {
                if let Some(text) = single {
                    let clean = statement_chars_without_whitespace(text).collect::<String>();
                    title |= statement_title(&clean);
                    issuer |= clean.contains(ISSUER);
                }
            }
            if pdf_header(row) {
                if state != Before {
                    return None;
                }
                state = Caption;
                continue;
            }
            match state {
                Before | After => {
                    if resembles_transaction(row) {
                        return None;
                    }
                }
                Caption if exact_labels(row, &ENGLISH_HEADER) => {
                    state = CaptionContinuation;
                }
                CaptionContinuation => {
                    if !exact_labels(row, &ENGLISH_CONTINUATION) {
                        return None;
                    }
                    state = Transactions;
                }
                Caption | Transactions => {
                    state = Transactions;
                    if single.is_some_and(|text| {
                        statement_chars_without_whitespace(text).collect::<String>() == TABLE_END
                    }) {
                        finish_pending(&mut pending, &mut statement)?;
                        state = After;
                    } else if resembles_transaction(row) {
                        finish_pending(&mut pending, &mut statement)?;
                        pending = Some(parse_transaction(row)?);
                    } else {
                        // The only non-transaction rows inside the table are one-line wraps.
                        pending.as_mut()?.continue_description(single?)?;
                    }
                }
            }
        }
        nonempty_pages += usize::from(nonempty);
    }
    (title && issuer && state == After && (numbered_pages == 0 || numbered_pages == nonempty_pages))
        .then_some(statement)
}

fn exact_labels(row: &[String], labels: &[&str]) -> bool {
    row.len() == labels.len()
        && row.iter().zip(labels).all(|(cell, label)| {
            statement_chars_without_whitespace(cell).collect::<String>() == *label
        })
}

fn statement_title(clean: &str) -> bool {
    let Some(month) = clean.strip_suffix("信用卡账单") else {
        return false;
    };
    month.len() == 6 && parse_compact_calendar_date(&format!("{month}01")).is_some()
}

fn page_number(text: &str) -> Option<(usize, usize)> {
    let text = statement_chars_without_whitespace(text).collect::<String>();
    let (page, total) = text
        .strip_prefix('第')?
        .strip_suffix('页')?
        .split_once("页共")?;
    Some((page.parse().ok()?, total.parse().ok()?))
}

fn resembles_transaction(row: &[String]) -> bool {
    // On ordinary pages the first two columns are the transaction and posting dates.
    // Either one and the data-row width are enough to route a corrupt row to validation.
    row.len() >= 6
        && row
            .iter()
            .take(2)
            .any(|cell| has_fixed_ascii_digits(cell.trim(), 8))
        || row.len() >= 2
            && row
                .iter()
                .take(2)
                .all(|cell| has_fixed_ascii_digits(cell.trim(), 8))
}

fn strict_money(text: &str) -> Option<Money> {
    let amount = StatementAmount::GroupedCents.parse(text.trim())?;
    (amount != Money::ZERO && amount.checked_abs().is_ok()).then_some(amount)
}

struct Transaction {
    date: String,
    description: String,
    billed: Money,
    original: Money,
    original_currency: String,
    continued: bool,
}

fn parse_transaction(row: &[String]) -> Option<Transaction> {
    let [date, posting, description, tail, billed @ .., original] = row else {
        return None;
    };
    let date = parse_compact_calendar_date(date.trim())?;
    parse_compact_calendar_date(posting.trim())?;
    let description = description.trim();
    if description.is_empty() || !has_fixed_ascii_digits(tail.trim(), 4) {
        return None;
    }
    let billed = match billed {
        [symbol, amount] if symbol.trim() == "￥" => strict_money(amount)?,
        [amount] => strict_money(amount.trim().strip_prefix('￥')?)?,
        _ => return None,
    };
    let (original, currency) = original.trim().strip_suffix(')')?.rsplit_once('(')?;
    let currency = currency.trim();
    if !matches!(currency, "CNY" | "USD" | "HKD" | "TWD") {
        return None;
    }
    // Only the printed RMB billing column is imported. Never convert or relabel the original.
    let original = strict_money(original)?;
    if billed.is_negative() != original.is_negative() || (currency == "CNY" && billed != original) {
        return None;
    }
    Some(Transaction {
        date,
        description: description.to_string(),
        billed,
        original,
        original_currency: currency.to_string(),
        continued: false,
    })
}

impl Transaction {
    fn continue_description(&mut self, text: &str) -> Option<()> {
        if self.continued {
            return None;
        }
        let text = text.trim();
        let clean = statement_chars_without_whitespace(text).collect::<String>();
        if statement_title(&clean) || clean.contains(ISSUER) {
            return None;
        }
        if clean
            .starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '￥' | '$' | '¥'))
        {
            let (amount, currency) = clean.split_at_checked(clean.len().checked_sub(3)?)?;
            if currency != self.original_currency
                || currency == "CNY"
                || strict_money(amount)? != self.original
            {
                return None;
            }
        } else {
            if !text.chars().any(char::is_alphabetic) {
                return None;
            }
            self.description.push(' ');
            self.description.push_str(text);
        }
        self.continued = true;
        Some(())
    }
}

fn finish_pending(pending: &mut Option<Transaction>, statement: &mut StatementRows) -> Option<()> {
    let Some(transaction) = pending.take() else {
        return Some(());
    };
    let description =
        statement_chars_without_whitespace(&transaction.description).collect::<String>();
    let exact_repayment = matches!(description.as_str(), "云闪付还款" | "信用卡还款");
    if exact_repayment || is_historical_repayment(&description) {
        // A payment to one's own card is not income. The source account leg is absent,
        // so leave reconciliation to the funding account rather than inventing a transfer.
        if !transaction.billed.is_negative() {
            return None;
        }
        // Historical labels and non-CNY originals still skip rows, but neither
        // can prove a zero-row match, even alongside an exact CNY repayment.
        statement
            .repayment_evidence
            .observe(exact_repayment && transaction.original_currency == "CNY");
        return Some(());
    }
    let transaction_type = if transaction.billed.is_negative() {
        if description.contains("退款") || description.contains("退货") {
            "退款"
        } else {
            "收入"
        }
    } else {
        "支出"
    };
    statement.raws.push(RawBill {
        trade_time: transaction.date,
        amount: transaction.billed.to_yuan_string(),
        transaction_type: transaction_type.to_string(),
        description: transaction.description,
        channel: CHANNEL.to_string(),
        ..RawBill::default()
    });
    Some(())
}

fn is_historical_repayment(description: &str) -> bool {
    description.starts_with("网联")
        && description
            .rsplit_once(")-")
            .is_some_and(|(_, label)| label.ends_with("还款"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::test_document;

    fn row(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|cell| (*cell).to_string()).collect()
    }

    fn title() -> Vec<String> {
        row(&["204204信用卡账单"])
    }

    fn issuer() -> Vec<String> {
        row(&["合成说明：上海浦东发展银行信用卡"])
    }

    fn txn(description: &str, billed: &str, original: &str) -> Vec<String> {
        row(&[
            "20420319",
            "20420320",
            description,
            "0000",
            "￥",
            billed,
            original,
        ])
    }

    fn statement(transactions: Vec<Vec<String>>) -> Vec<Vec<Vec<String>>> {
        let mut page = vec![title(), row(&HEADER)];
        page.extend(transactions);
        page.extend([row(&[TABLE_END]), issuer()]);
        vec![page]
    }

    fn parse_grid(pages: Vec<Vec<Vec<String>>>) -> DedicatedParseOutcome {
        let document = test_document(pages);
        parse(&DedicatedParserInput::new(
            "synthetic.pdf",
            &[],
            None,
            Some(&document),
        ))
    }

    fn assert_no_match(pages: Vec<Vec<Vec<String>>>) {
        assert_eq!(parse_grid(pages), DedicatedParseOutcome::NoMatch);
    }

    #[test]
    fn parses_exact_caption_and_continuation_across_page_break() {
        let pages = vec![
            vec![title(), row(&["第1页共3页"])],
            vec![
                row(&HEADER),
                row(&[
                    "Transaction",
                    "Posting Date",
                    "Description",
                    "Card No.",
                    "Amount",
                    "Original Trans Amount &",
                ]),
                row(&ENGLISH_CONTINUATION),
                txn("合成原币交易", "1,024.75", "200.00 (HKD)"),
                row(&["第 2 页共 3 页"]),
            ],
            vec![
                row(&["+200.00 HKD"]),
                txn("合成退款", "-124.20", "-124.20(CNY)"),
                txn("合成其他贷记", "-5.01", "-1.11(USD)"),
                row(&[TABLE_END]),
                issuer(),
                row(&["第3页共3页"]),
            ],
        ];
        let DedicatedParseOutcome::Bills(output) = parse_grid(pages) else {
            panic!("expected standard bills from the complete statement");
        };
        assert_eq!(output.len(), 3);
        assert_eq!(output[0].date, "2042-03-19 00:00:00");
        assert_eq!(output[0].source_account_id, PARSER_ID);
        assert_eq!(output[0].payment_method, CHANNEL);
        assert_eq!(output[0].transaction_type, "支出");
        assert_eq!(output[0].amount.to_cents(), -102_475);
        assert!(!output[0].description.contains("0000"));
        assert!(output[0].transaction_id.is_empty());
        assert_eq!(output[1].transaction_type, "退款");
        assert_eq!(output[1].amount.to_cents(), 12_420);
        assert_eq!(output[2].transaction_type, "收入");
        assert_eq!(output[2].amount.to_cents(), 501);
    }

    #[test]
    fn excludes_evidenced_repayment_without_turning_it_into_income_or_transfer() {
        let exact = [
            txn("云闪付还款", "-100.00", "-100.00(CNY)"),
            txn("信用卡还款", "-5.00", "-5.00(CNY)"),
        ];
        assert_eq!(
            parse_grid(statement(exact.to_vec())),
            DedicatedParseOutcome::RecognizedEmpty(RecognizedEmptySource::Spdb)
        );

        let foreign = txn("信用卡还款", "-12.00", "-2.00(USD)");
        assert_no_match(statement(vec![exact[0].clone(), foreign.clone()]));

        let historical = vec![
            txn("网联服务付款(合成条目)-", "-65.00", "-65.00(CNY)"),
            row(&["合成还款"]),
            txn("网联网络付款(合成条目", "-32.00", "-32.00(CNY)"),
            row(&[")-信用卡还款"]),
        ];
        assert_no_match(statement(historical.clone()));
        let [first, last] = exact;
        let mut transactions = vec![first];
        transactions.extend(historical);
        transactions.push(last);
        assert_no_match(statement(transactions.clone()));

        transactions.extend([
            foreign,
            txn("合成商铺", "9.10", "9.10(CNY)"),
            row(&["门店分行"]),
        ]);
        let DedicatedParseOutcome::Bills(output) = parse_grid(statement(transactions)) else {
            panic!("expected only the importable purchase");
        };
        assert_eq!(output.len(), 1);
        assert!(output[0].description.contains("门店分行"));
        assert_eq!(output[0].amount.to_cents(), -910);
        assert_no_match(statement(vec![
            txn("云闪付还款", "-100.00", "-100.00(CNY)"),
            txn("云闪付还款", "5.00", "5.00(CNY)"),
        ]));
    }

    #[test]
    fn rejects_incomplete_identity_and_partial_documents() {
        let transaction = txn("合成交易", "10.00", "10.00(CNY)");
        let mut other_issuer = statement(vec![transaction.clone()]);
        other_issuer[0].pop();
        other_issuer[0][2][2] = ISSUER.to_string(); // A merchant cannot supply provenance.
        assert_no_match(other_issuer);
        let mut other_header = statement(vec![transaction.clone()]);
        other_header[0][1][5] = "币种".to_string();
        assert!(!pdf_header(&other_header[0][1]));
        assert_no_match(other_header);
        let mut other_title = statement(vec![transaction.clone()]);
        other_title[0][0] = row(&["204299信用卡账单"]);
        assert_no_match(other_title);

        for mutation in [
            row(&HEADER),
            row(&["无关页面", "部分内容"]),
            row(&["第1页共2页"]),
            row(&["第1页共1页"]), // Footer cannot occur before the closing section.
            row(&["20420401"]),
        ] {
            assert_no_match(statement(vec![transaction.clone(), mutation]));
        }
        let mut after_end = statement(vec![transaction.clone()]);
        after_end[0].push(transaction.clone());
        assert_no_match(after_end);
        let mut missing_end = statement(vec![transaction]);
        missing_end[0].remove(3);
        assert_no_match(missing_end);

        let mut incomplete_numbering = statement(vec![txn("信用卡还款", "-5.00", "-5.00(CNY)")]);
        incomplete_numbering.push(vec![row(&["第2页共2页"])]);
        assert_no_match(incomplete_numbering);
    }

    #[test]
    fn rejects_any_inconsistent_or_unsupported_transaction_atomically() {
        let good = txn("合成交易", "10.00", "10.00(CNY)");
        for (column, bad_value) in [
            (0, "20420230"),
            (1, "not-a-date"),
            (2, " "),
            (3, "XX00"),
            (4, "$"),
            (5, "5.0"),
            (5, "0.00"),
            (5, "-92233720368547758.08"),
            (5, "1,00.00"),
            (5, "1000,000.00"),
            (5, "a.00"),
            (5, ".00"),
            (6, "10.00(EUR)"),
            (6, "10.00"),
            (6, "11.00(CNY)"),
            (6, "-1.00(TWD)"),
        ] {
            let mut malformed = good.clone();
            malformed[column] = bad_value.to_string();
            assert_no_match(statement(vec![good.clone(), malformed]));
        }
        assert_no_match(statement(vec![
            good.clone(),
            txn("合成原币交易", "10.00", "1.00(HKD)"),
            row(&["1.00 USD"]),
        ]));
        assert_no_match(statement(vec![good, row(&["1.00 CNY"])]));
    }

    #[test]
    fn does_not_recognize_empty_statements_without_repayment_evidence() {
        let empty = statement(vec![Vec::new()]);
        assert!(parse_statement(&empty).unwrap().raws.is_empty());
        assert_no_match(empty);
        assert_no_match(vec![vec![row(&HEADER)]]);
        assert_eq!(
            parse(&DedicatedParserInput::new("synthetic.pdf", &[], None, None)),
            DedicatedParseOutcome::NoMatch
        );
    }
}
