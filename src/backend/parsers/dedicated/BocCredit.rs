use bill_analyser_core::Money;
use csv::{ReaderBuilder, StringRecord, Trim};

use crate::RawBill;

use super::{
    amount::StatementAmount,
    common::{has_fixed_ascii_digits, is_strict_iso_calendar_date},
    statement_csv::{has_strict_csv_syntax, strict_statement_csv},
    types::{DedicatedParseOutcome, DedicatedParserInput, RecognizedEmptySource},
};

pub(super) const PARSER_ID: &str = "boc_credit";
const CURRENCY: &str = "CNY";
const COLUMNS: [&str; 7] = [
    "交易日",
    "银行记账日",
    "卡号后四位",
    "交易描述",
    "存入",
    "支出",
    "币种",
];

#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> DedicatedParseOutcome {
    if input.suffix() != "csv" {
        return DedicatedParseOutcome::NoMatch;
    }
    parse_csv(input.bytes()).unwrap_or(DedicatedParseOutcome::NoMatch)
}

fn valid_statement_title(title: &str) -> bool {
    let period = title
        .trim_start_matches('\u{feff}')
        .trim()
        .strip_prefix("中国银行信用卡账单(")
        .and_then(|title| title.strip_suffix(')'));
    let Some((year, month)) = period
        .and_then(|period| period.strip_suffix('月'))
        .and_then(|period| period.split_once('年'))
    else {
        return false;
    };
    year.len() == 4
        && month.len() == 2
        && is_strict_iso_calendar_date(&format!("{year}-{month}-01"))
}

/// Currency codes and CSV punctuation are ASCII. Decode only the title and header
/// to recognize this schema, then inspect all data rows without trusting the UI's
/// chosen delimiter, encoding or sample limit.
pub(super) fn has_unsupported_currency(bytes: &[u8]) -> bool {
    let mut lines = bytes.splitn(2, |&byte| byte == b'\n');
    let (Some(title), Some(table)) = (lines.next(), lines.next()) else {
        return false;
    };
    if !match_statement_text(title, valid_statement_title) {
        return false;
    }
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(table);
    if !reader.byte_headers().is_ok_and(|header| {
        header.len() == COLUMNS.len()
            && header.iter().zip(COLUMNS).all(|(actual, expected)| {
                // Match StringRecord Unicode trimming; ByteRecord trims only ASCII.
                match_statement_text(actual, |label| label.trim() == expected)
            })
    }) {
        return false;
    }
    !has_strict_csv_syntax(table)
        || reader.byte_records().any(|row| {
            // After positive format recognition, malformed row width is not reliable currency evidence.
            row.map_or(true, |row| {
                row.get(COLUMNS.len() - 1) != Some(CURRENCY.as_bytes())
            })
        })
}

fn match_statement_text(bytes: &[u8], matches: impl FnOnce(&str) -> bool) -> bool {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return matches(text);
    }
    let (text, invalid) = encoding_rs::GB18030.decode_without_bom_handling(bytes);
    !invalid && matches(&text)
}

fn parse_csv(bytes: &[u8]) -> Option<DedicatedParseOutcome> {
    let (title, table) = std::str::from_utf8(bytes).ok()?.split_once('\n')?;
    if !valid_statement_title(title) {
        return None;
    }
    let mut reader = strict_statement_csv(table, &COLUMNS)?;
    let mut rows = Vec::new();
    let mut has_repayment = false;
    for record in reader.records() {
        match raw_bill(&record.ok()?)? {
            Some(row) => rows.push(row),
            None => has_repayment = true,
        }
    }
    DedicatedParseOutcome::from_strict_statement(
        PARSER_ID,
        &rows,
        has_repayment.then_some(RecognizedEmptySource::Boc),
    )
}

// Some(None) is an identified one-legged repayment, not a parsed income.
fn raw_bill(row: &StringRecord) -> Option<Option<RawBill>> {
    // The strict CSV reader checks the record length against the seven-column header.
    let [date, posted, tail, description, credit, debit, currency] =
        std::array::from_fn(|index| &row[index]);
    if !is_strict_iso_calendar_date(date)
        || !is_strict_iso_calendar_date(posted)
        || currency != CURRENCY
        || description.is_empty()
        || (!tail.is_empty() && !has_fixed_ascii_digits(tail, 4))
    {
        return None;
    }
    let (amount, is_credit) = match (credit.is_empty(), debit.is_empty()) {
        (false, true) => (positive_yuan(credit)?, true),
        (true, false) => (positive_yuan(debit)?, false),
        _ => return None,
    };
    if description.contains("还款") {
        // Keep the exception narrow; reversals, fees, or unverified variants are not silently skipped.
        return (is_credit
            && matches!(description, "还款" | "自动还款" | "信用卡还款" | "转账还款"))
        .then_some(None);
    }
    let transaction_type = match (
        is_credit,
        matches!(description, "退款" | "退货退款" | "消费退款"),
    ) {
        (true, true) => "退款",
        (true, false) => "收入",
        (false, false) => "支出",
        (false, true) => return None,
    };
    Some(Some(RawBill {
        trade_time: date.to_owned(),
        amount: amount.to_yuan_string(),
        transaction_type: transaction_type.to_owned(),
        description: description.to_owned(),
        payment_method: "中国银行信用卡".to_owned(),
        ..RawBill::default()
    }))
}

fn positive_yuan(text: &str) -> Option<Money> {
    if text.starts_with(['+', '-']) {
        return None;
    }
    let amount = StatementAmount::GroupedOptionalFraction.parse(text)?;
    (amount.is_positive() && amount.is_valid_transaction_amount()).then_some(amount)
}
