use bill_analyser_core::Money;
use csv::{ReaderBuilder, StringRecord, Trim};

use crate::{post_process::post_process_complete_statement, RawBill, StandardBill};

use super::{common::is_canonical_statement_datetime, types::DedicatedParserInput};

pub(super) const PARSER_ID: &str = "jd_finance";

const REQUIRED_COLUMNS: [&str; 7] = [
    "交易时间",
    "商户名称",
    "交易说明",
    "金额",
    "收/付款方式",
    "交易状态",
    "收/支",
];
const REFUND_SUCCEEDED: &str = "退款成功";

#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    if input.suffix() != "csv" {
        return Vec::new();
    }
    parse_csv(input.bytes()).unwrap_or_default()
}

fn parse_csv(bytes: &[u8]) -> Option<Vec<StandardBill>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let table = table_after_preamble(text)?;
    let mut csv = ReaderBuilder::new()
        .trim(Trim::All)
        .from_reader(table.as_bytes());
    let columns = Columns::from_header(csv.headers().ok()?)?;
    // A malformed or unsupported row must not leave a partial statement.
    let rows = csv
        .records()
        .map(|record| columns.raw_bill(&record.ok()?))
        .collect::<Option<Vec<_>>>()?;
    let mut bills = post_process_complete_statement(PARSER_ID, &rows)?;
    for bill in &mut bills {
        if bill.status == REFUND_SUCCEEDED {
            // Status, not the original 收/支 cell, identifies an actual refund.
            bill.transaction_type = "退款".to_string();
        }
    }
    Some(bills)
}

/// The export and JD account markers precede the CSV. The account value never enters a bill.
fn table_after_preamble(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (export, rest) = text.split_once('\n')?;
    if export.trim() != "导出信息：" {
        return None;
    }
    let (account, rest) = rest.split_once('\n')?;
    if account
        .trim()
        .strip_prefix("京东账号名：")?
        .trim()
        .is_empty()
    {
        return None;
    }
    let rest = rest.trim_start();
    if rest.starts_with("日期区间：") {
        return Some(rest.split_once('\n')?.1.trim_start());
    }
    Some(rest)
}

struct Columns {
    required: [usize; REQUIRED_COLUMNS.len()],
    category: Option<usize>,
    remark: Option<usize>,
}

impl Columns {
    fn from_header(header: &StringRecord) -> Option<Self> {
        let position = |name| header.iter().position(|field| field == name);
        let mut required = [0; REQUIRED_COLUMNS.len()];
        for (index, name) in REQUIRED_COLUMNS.into_iter().enumerate() {
            required[index] = position(name)?;
        }
        let category = position("交易分类");
        let remark = position("备注");
        // Each known column appears at most once; there are no other columns in this format.
        (header.len()
            == required.len() + usize::from(category.is_some()) + usize::from(remark.is_some()))
        .then_some(Self {
            required,
            category,
            remark,
        })
    }

    fn raw_bill(&self, row: &StringRecord) -> Option<RawBill> {
        // The CSV reader requires each record to have the same length as the header.
        let [date, merchant, memo, amount, payment_method, status, source_type] =
            self.required.map(|index| &row[index]);
        if !is_canonical_statement_datetime(date) {
            return None;
        }
        let amount = signed_amount(amount, status, source_type, memo)?;
        let optional = |index: Option<usize>| index.map_or("", |index| &row[index]).to_string();
        Some(RawBill {
            trade_time: date.to_string(),
            counterparty: merchant.to_string(),
            description: memo.to_string(),
            amount: amount.to_yuan_string(),
            payment_method: payment_method.to_string(),
            status: status.to_string(),
            transaction_type: source_type.to_string(),
            original_category: optional(self.category),
            remark: optional(self.remark),
            ..RawBill::default()
        })
    }
}

fn signed_amount(text: &str, status: &str, source_type: &str, memo: &str) -> Option<Money> {
    let (amount_text, suffix) = text.split_once('(').unwrap_or((text, ""));
    let amount = nonzero_yuan(amount_text)?;
    let magnitude = amount.checked_abs().ok()?;
    let has_refund_annotation = text != amount_text;
    if has_refund_annotation && suffix != "已全额退款)" {
        let partial = suffix.strip_prefix("已退款")?.strip_suffix(')')?;
        let refunded = nonzero_yuan(partial)?;
        if !refunded.is_positive() || refunded > magnitude {
            return None;
        }
    }
    match (status, source_type, has_refund_annotation) {
        (REFUND_SUCCEEDED, "收入" | "不计收支", false) | ("交易成功", "收入", false)
            if amount.is_positive() =>
        {
            Some(amount)
        }
        // The annotation describes the original debit. A refund, if present, is a separate row.
        ("交易成功", "支出", _) | ("交易成功", "不计收支", true) => {
            magnitude.checked_negated().ok()
        }
        ("交易成功", "不计收支", false) => match memo {
            // Direction is relative to the JD wallet; do not infer either account or a transfer.
            "京东钱包余额充值" => amount.is_positive().then_some(amount),
            "京东余额提现" => magnitude.checked_negated().ok(),
            _ => amount.is_negative().then_some(amount),
        },
        _ => None,
    }
}

/// The source amount is decimal yuan at cent precision; reject rounding or currency aliases.
fn nonzero_yuan(text: &str) -> Option<Money> {
    let decimal = text.strip_prefix(['-', '+']).unwrap_or(text);
    if !decimal.as_bytes().first()?.is_ascii_digit()
        || decimal
            .split_once('.')
            .is_some_and(|(_, fraction)| !(1..=2).contains(&fraction.len()))
    {
        return None;
    }
    let amount = Money::from_yuan_str(text).ok()?;
    (amount != Money::ZERO).then_some(amount)
}
