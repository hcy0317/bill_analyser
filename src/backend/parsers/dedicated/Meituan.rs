use bill_analyser_core::Money;
use csv::StringRecord;

use crate::RawBill;

use super::{
    amount::StatementAmount,
    common::{is_canonical_statement_datetime, is_strict_iso_calendar_date},
    statement_csv::strict_statement_csv,
    types::{DedicatedParseOutcome, DedicatedParserInput, RecognizedEmptySource},
};

pub(super) const PARSER_ID: &str = "meituan";
const COLUMNS: [&str; 11] = [
    "交易创建时间",
    "交易成功时间",
    "交易类型",
    "订单标题",
    "收/支",
    "支付方式",
    "订单金额",
    "实付金额",
    "交易单号",
    "商家单号",
    "备注",
];

// Native export, pinned public example 97a4f653347dcacfc383580ab00d78d7e8eeda8f
// example/mt/example-mt-records.csv. No generic header-only detection.
#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> DedicatedParseOutcome {
    if input.suffix() != "csv" {
        return DedicatedParseOutcome::NoMatch;
    }
    parse_csv(input.bytes()).unwrap_or(DedicatedParseOutcome::NoMatch)
}

fn parse_csv(bytes: &[u8]) -> Option<DedicatedParseOutcome> {
    let mut reader = native_csv(bytes)?;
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
        has_repayment.then_some(RecognizedEmptySource::Meituan),
    )
}

fn native_csv(bytes: &[u8]) -> Option<csv::Reader<&[u8]>> {
    let text = std::str::from_utf8(bytes).ok()?;
    strict_statement_csv(table_after_preamble(text)?, &COLUMNS)
}

fn table_after_preamble(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let title = lines.next()?;
    let mut offset = title.len();
    if title.trim_end_matches(['\r', '\n']) != "美团交易账单明细" {
        return None;
    }
    let user = lines.next()?;
    offset += user.len();
    let user = user
        .trim()
        .strip_prefix("美团用户名：[")?
        .strip_suffix(']')?;
    if user.trim().is_empty() {
        return None;
    }
    let period = lines.next()?;
    offset += period.len();
    let (start, end) = period
        .trim()
        .strip_prefix("起始时间：[")?
        .strip_suffix(']')?
        .split_once("] 终止时间：[")?;
    if !is_strict_iso_calendar_date(start) || !is_strict_iso_calendar_date(end) || start > end {
        return None;
    }
    let export_type = lines.next()?;
    offset += export_type.len();
    if export_type.trim() != "导出交易类型：[全部]" {
        return None;
    }
    let exported = lines.next()?;
    offset += exported.len();
    let exported = exported
        .trim()
        .strip_prefix("导出时间：[")?
        .strip_suffix(']')?;
    if !is_canonical_statement_datetime(exported) {
        return None;
    }
    let mut stat_index = 0;
    let mut notice = false;
    // Bound recognition to the export metadata, never scan into arbitrary data rows.
    if offset > 16_384 {
        return None;
    }
    for line in lines.take(32) {
        offset += line.len();
        if offset > 16_384 {
            return None;
        }
        let line = line.trim();
        if line.is_empty()
            || line
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .is_some_and(|s| s.trim().is_empty())
        {
            continue;
        }
        if stat_index < 4 {
            if !valid_stat(stat_index, line) {
                return None;
            }
            stat_index += 1;
        } else if !notice {
            if !matches!(line, "特别提示" | "特别提示：") {
                return None;
            }
            notice = true;
        } else if line == "【美团交易账单明细列表】" {
            return Some(&text[offset..]);
        }
    }
    None
}

fn valid_stat(index: usize, line: &str) -> bool {
    if index == 0 {
        return line
            .strip_prefix("共：")
            .and_then(|s| s.strip_suffix("笔记录"))
            .is_some_and(ascii_digits);
    }
    let prefix = ["支出：", "收入：", "不计收支："][index - 1];
    let Some((count, amount)) = line
        .strip_prefix(prefix)
        .and_then(|s| s.strip_suffix('元'))
        .and_then(|s| s.split_once('笔'))
    else {
        return false;
    };
    ascii_digits(count) && unsigned_decimal(amount.trim_start()).is_some()
}

fn ascii_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn unsigned_decimal(text: &str) -> Option<Money> {
    if !text.as_bytes().first()?.is_ascii_digit() {
        return None;
    }
    StatementAmount::PlainCents.parse(text)
}

fn positive_yuan(text: &str) -> Option<Money> {
    let amount = unsigned_decimal(text.strip_prefix('¥')?)?;
    amount.is_positive().then_some(amount)
}

// A foreign prefix is considered only within the positively identified native table.
// Missing currency, malformed decimal, and wrong column structure are not proof of currency.
pub(super) fn has_unsupported_currency(bytes: &[u8]) -> bool {
    let Some(mut reader) = native_csv(bytes) else {
        return false;
    };
    reader.records().filter_map(Result::ok).any(|row| {
        [6, 7]
            .into_iter()
            .any(|index| explicit_foreign_amount(&row[index]))
    })
}

fn explicit_foreign_amount(text: &str) -> bool {
    [
        "USD", "EUR", "GBP", "HKD", "JPY", "AUD", "CAD", "SGD", "CHF", "NZD", "US$", "HK$", "€",
        "£", "₩", "₹",
    ]
    .into_iter()
    .any(|prefix| {
        text.strip_prefix(prefix)
            .is_some_and(|s| unsigned_decimal(s.trim_start()).is_some())
    })
}

fn raw_bill(row: &StringRecord) -> Option<Option<RawBill>> {
    let [created, succeeded, kind, title, direction, payment, order_amount, paid_amount, transaction_id, merchant_id, remark] =
        std::array::from_fn(|index| &row[index]);
    if !is_canonical_statement_datetime(created)
        || !is_canonical_statement_datetime(succeeded)
        || succeeded < created
        || title.is_empty()
        || payment.is_empty()
        || transaction_id.is_empty()
        || merchant_id.is_empty()
    {
        return None;
    }
    positive_yuan(order_amount)?;
    let paid = positive_yuan(paid_amount)?;
    match (kind, direction) {
        ("还款", "支出") if monthly_repayment(title) && payment.contains("储蓄卡") => {
            return Some(None)
        }
        ("支付", "支出") | ("退款", "收入") => {}
        _ => return None,
    }
    Some(Some(RawBill {
        trade_time: created.to_owned(),
        transaction_type: kind.to_owned(),
        description: title.to_owned(),
        payment_method: payment.to_owned(),
        amount: paid.to_yuan_string(),
        transaction_id: transaction_id.to_owned(),
        merchant_id: merchant_id.to_owned(),
        remark: remark.to_owned(),
        ..RawBill::default()
    }))
}

fn monthly_repayment(title: &str) -> bool {
    let Some((year, month)) = title
        .strip_prefix("【美团月付】主动还款")
        .and_then(|s| s.strip_suffix("月账单"))
        .and_then(|s| s.split_once('年'))
    else {
        return false;
    };
    year.len() == 4
        && ascii_digits(year)
        && year != "0000"
        && matches!(
            month,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "10" | "11" | "12"
        )
}

#[cfg(test)]
mod tests {
    use super::table_after_preamble;

    #[test]
    fn meituan_preamble_returns_exact_suffix_within_byte_budget() {
        let metadata = [
            "美团交易账单明细",
            "美团用户名：[测试用户]",
            "起始时间：[2025-01-01] 终止时间：[2025-01-31]",
            "导出交易类型：[全部]",
            "导出时间：[2025-02-01 12:00:00]",
            "共：1笔记录",
            "支出：1笔 1.00元",
            "收入：0笔 0.00元",
            "不计收支：0笔 0.00元",
            "特别提示：",
        ];
        let marker = "【美团交易账单明细列表】";
        let suffix = "  不透明,opaque\r\n\n".repeat(65_536) + "末尾";

        for (bom, newline) in [("", "\n"), ("\u{feff}", "\r\n")] {
            let prefix = metadata.join(newline) + newline;
            let text = format!("{bom}{prefix}{marker}{newline}{suffix}");
            assert_eq!(table_after_preamble(&text), Some(suffix.as_str()));

            // Padding is trimmed for recognition but counts toward the original byte budget.
            let pad = " ".repeat(16_384 - prefix.len() - marker.len() - newline.len());
            let exact = format!("{bom}{prefix}{pad}{marker}{newline}{suffix}");
            assert_eq!(exact.len() - bom.len() - suffix.len(), 16_384);
            assert_eq!(table_after_preamble(&exact), Some(suffix.as_str()));
            let over = format!("{bom}{prefix}{pad} {marker}{newline}{suffix}");
            assert_eq!(table_after_preamble(&over), None);

            // Four stats, the notice, 26 blanks, and the marker consume 32 lines.
            let last_line = format!(
                "{bom}{prefix}{}{marker}{newline}{suffix}",
                newline.repeat(26)
            );
            assert_eq!(table_after_preamble(&last_line), Some(suffix.as_str()));
            let too_late = format!(
                "{bom}{prefix}{}{marker}{newline}{suffix}",
                newline.repeat(27)
            );
            assert_eq!(table_after_preamble(&too_late), None);
        }
    }
}
