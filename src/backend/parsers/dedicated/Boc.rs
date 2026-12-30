use bill_analyser_core::Money;
use csv::StringRecord;

use crate::{post_process::post_process_complete_statement, RawBill, StandardBill};

use super::{
    amount::StatementAmount, common::is_canonical_statement_datetime,
    statement_csv::strict_statement_csv, types::DedicatedParserInput,
};

pub(super) const PARSER_ID: &str = "boc";
const TITLE: &str = "中国银行交易流水明细单";
const COLUMNS: [&str; 13] = [
    "记账日期",
    "记账时间",
    "币别",
    "金额",
    "余额",
    "交易名称",
    "渠道",
    "网点名称",
    "附言",
    "对方账户名",
    "对方卡号/账号",
    "对方开户行",
    "借记卡号",
];
const REFUND: &str = "网上快捷退款";

#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    if input.suffix() != "csv" {
        return Vec::new();
    }
    parse_csv(input.bytes()).unwrap_or_default()
}

/// Exact first-line marker, not a substring in a transaction or a filename.
pub(super) fn debit_table(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (title, table) = text.split_once('\n')?;
    (title.trim() == TITLE).then_some(table)
}

fn parse_csv(bytes: &[u8]) -> Option<Vec<StandardBill>> {
    let table = debit_table(std::str::from_utf8(bytes).ok()?)?;
    let mut csv = strict_statement_csv(table, &COLUMNS)?;
    // Any invalid record rejects the entire statement before standardization.
    let mut rows = Vec::new();
    let mut amounts = Vec::new();
    for record in csv.records() {
        let (row, amount) = raw_bill(&record.ok()?)?;
        rows.push(row);
        amounts.push(amount);
    }
    let mut bills = post_process_complete_statement(PARSER_ID, &rows)?;
    for (bill, amount) in bills.iter_mut().zip(amounts) {
        // Bank transaction names are evidence, not directions. Use the signed amount
        // instead of the shared text heuristic, except for this explicit refund label.
        bill.amount = amount;
        bill.transaction_type = if bill.original_type == REFUND {
            "退款"
        } else if amount.is_negative() {
            "支出"
        } else {
            "收入"
        }
        .to_string();
    }
    Some(bills)
}

fn raw_bill(row: &StringRecord) -> Option<(RawBill, Money)> {
    // The CSV reader enforces the header's field count before records reach here.
    let trade_time = format!("{} {}", &row[0], &row[1]);
    if row[0].len() != 10
        || row[1].len() != 8
        || !is_canonical_statement_datetime(&trade_time)
        || &row[2] != "人民币"
    {
        return None;
    }
    let amount = StatementAmount::GroupedOptionalFraction.parse(&row[3])?;
    StatementAmount::GroupedOptionalFraction.parse(&row[4])?; // Validate the balance, but do not retain account metadata.
    let source_type = &row[5];
    if source_type.is_empty()
        || amount == Money::ZERO
        || (source_type == REFUND && !amount.is_positive())
    {
        return None;
    }
    Some((
        RawBill {
            trade_time,
            amount: amount.to_yuan_string(),
            transaction_type: source_type.to_string(),
            payment_method: row[6].to_string(),
            description: row[8].to_string(),
            counterparty: row[9].to_string(),
            ..RawBill::default()
        },
        amount,
    ))
}
