//! 招商银行 App 原生 PDF 流水：只接受已核验的人民币七栏版式及明确的交易摘要。
use super::{
    amount::StatementAmount,
    common::{self, is_strict_iso_calendar_date, statement_chars_without_whitespace},
    types::DedicatedParserInput,
};
use crate::{pdf::PdfTextRun, post_process_raw_bills, RawBill, StandardBill};

pub(super) const PARSER_ID: &str = "cmb_debit";
const TITLE: &str = "招商银行交易流水";
const HEADER: [&str; 7] = [
    "记账日期",
    "货币",
    "交易金额",
    "联机余额",
    "交易摘要",
    "对手信息",
    "客户摘要",
];
// Both captions and records are left-aligned in this particular export.
const X: [f64; 7] = [36., 88., 135., 214., 292., 376., 480.];

type Line = Vec<PdfTextRun>;

pub(super) fn parse(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    let Some(pages) = input.pdf_document().map(|pdf| pdf.positioned_pages()) else {
        return Vec::new();
    };
    let mut bills = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        // An empty text grid can also be a scanned page; never skip it.
        if parse_page(page, i, pages.len(), &mut bills).is_none() {
            return Vec::new();
        }
    }
    bills
}

fn near(x: f64, anchor: f64) -> bool {
    (x - anchor).abs() <= 4.
}

fn compact(row: &[PdfTextRun]) -> String {
    row.iter()
        .flat_map(|run| statement_chars_without_whitespace(&run.text))
        .collect()
}

// A caption may consist of several glyph runs; the next caption still has
// to start at its own anchor, not merely somewhere later in the text stream.
fn header(row: &[PdfTextRun]) -> bool {
    let mut runs = row.iter().peekable();
    for (i, caption) in HEADER.iter().enumerate() {
        if !runs.peek().is_some_and(|r| near(r.x, X[i])) {
            return false;
        }
        let mut remaining = *caption;
        while !remaining.is_empty() {
            let Some(run) = runs.next() else { return false };
            if X.get(i + 1).is_some_and(|next| run.x >= next - 4.) {
                return false;
            }
            let fragment = run.text.trim();
            let Some(rest) = remaining.strip_prefix(fragment) else {
                return false;
            };
            remaining = rest;
        }
    }
    runs.next().is_none()
}

// Metadata is optional and contributes no identity. Only recognize the
// printed bilingual labels, so a pre-header financial line cannot disappear.
fn metadata(row: &[PdfTextRun]) -> bool {
    if let [r] = row {
        if r.text.trim() == "Transaction Statement of China Merchants Bank" {
            return true;
        }
        return compact(row).split_once("--").is_some_and(|(a, b)| {
            is_strict_iso_calendar_date(a) && is_strict_iso_calendar_date(b)
        });
    }
    let Some((right, left)) = row.split_last() else {
        return false;
    };
    if !near(left[0].x, 36.)
        || !near(right.x, 261.)
        || left.len() > 2
        || (left.len() == 2 && !near(left[1].x, 61.))
    {
        return false;
    }
    let left = common::compact_pdf_metadata(left);
    let right = common::compact_pdf_metadata(std::slice::from_ref(right));
    [
        ("户名:", "账号:"),
        ("账户类型:", "开户行:"),
        ("申请时间:", "验证码:"),
    ]
    .iter()
    .any(|(a, b)| left.starts_with(a) && right.starts_with(b))
        || [
            ("Name", "AccountNo"),
            ("AccountType", "SubBranch"),
            ("Date", "VerificationCode"),
        ]
        .iter()
        .any(|(a, b)| left.trim_end_matches(':') == *a && right.trim_end_matches(':') == *b)
}

fn cells(row: &[PdfTextRun]) -> Option<[&str; 7]> {
    let mut result = [""; 7];
    for run in row {
        let i = X.iter().position(|&x| near(run.x, x))?;
        if !result[i].is_empty() {
            return None;
        }
        result[i] = run.text.trim();
    }
    Some(result)
}

fn parse_page(
    page: &[Line],
    index: usize,
    total: usize,
    bills: &mut Vec<StandardBill>,
) -> Option<()> {
    // No search/restart after an unexpected line or a competing title.
    let mut body = page;
    if compact(body.first()?) == TITLE {
        body = &body[1..];
        while body.first().is_some_and(|row| metadata(row)) {
            body = &body[1..];
        }
    } else if index == 0 {
        return None;
    }
    if !header(body.first()?) {
        return None;
    }
    body = &body[1..];
    if let [one, two, three, rest @ ..] = body {
        if cells(one)? == ["", "", "Transaction", "", "", "", ""] {
            if cells(two)?
                != [
                    "Date",
                    "Currency",
                    "",
                    "Balance",
                    "Transaction Type",
                    "Counter Party",
                    "Customer Type",
                ]
                || cells(three)? != ["", "", "Amount", "", "", "", ""]
            {
                return None;
            }
            body = rest;
        }
    }
    if let [rest @ .., last] = body {
        if let [r] = last.as_slice() {
            if near(r.x, 540.)
                && near(r.y, 30.)
                && compact(last) == format!("{}/{total}", index + 1)
            {
                body = rest;
            }
        }
    }
    let mut baselines = Vec::new();
    let mut wraps = Vec::new();
    for row in body {
        let y = row.first()?.y;
        let fields = cells(row)?;
        if fields[..5].iter().all(|v| v.is_empty()) {
            // The two opaque right columns wrap independently, above or below
            // the transaction. Never attach an orphan or concatenate a number.
            wraps.push(y);
        } else {
            bills.push(transaction(fields)?);
            baselines.push(y);
        }
    }
    if baselines.is_empty() {
        return None;
    }
    for y in wraps {
        // Positioned rows arrive in descending baseline order. Exactly one
        // transaction may own this continuation; reject overlapping bands.
        let i = baselines.partition_point(|&v| v > y + 7.);
        let dy = (*baselines.get(i)? - y).abs();
        if !(5. ..=7.).contains(&dy) || baselines.get(i + 1).is_some_and(|&v| v >= y - 7.) {
            return None;
        }
    }
    Some(())
}

fn transaction([day, currency, amount, balance, summary, _, _]: [&str; 7]) -> Option<StandardBill> {
    if !is_strict_iso_calendar_date(day) || currency != "CNY" {
        return None;
    }
    let amount = StatementAmount::GroupedCents.parse(amount)?;
    StatementAmount::GroupedCents.parse(balance)?;
    let transaction_type = match summary {
        "快捷支付" | "银联快捷支付" | "银联无卡自助消费" if amount.is_negative() => {
            "支出"
        }
        "快捷退款" if amount.is_positive() => "退款",
        "代发工资" if amount.is_positive() => "收入",
        _ => return None,
    };
    let raw = RawBill {
        trade_time: day.into(),
        transaction_type: summary.into(),
        amount: amount.to_yuan_string(),
        channel: "招商银行".into(),
        ..Default::default()
    };
    // Keep the printed summary for provenance and display. Only this layout
    // establishes its posting direction; the shared text heuristic does not.
    let [mut bill]: [_; 1] = post_process_raw_bills(PARSER_ID, &[raw]).try_into().ok()?;
    bill.amount = amount;
    bill.transaction_type = transaction_type.into();
    Some(bill)
}
