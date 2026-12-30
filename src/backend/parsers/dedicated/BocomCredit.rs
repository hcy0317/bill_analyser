//! Native saved BOCOM statement. Only the two titled, sibling ledgers own postings.
use bill_analyser_core::Money;
use scraper::{ElementRef, Html};

use super::{
    amount::StatementAmount,
    common::{has_fixed_ascii_digits, is_strict_iso_calendar_date},
    types::{DedicatedParseOutcome, DedicatedParserInput, RecognizedEmptySource},
};
use crate::RawBill;

#[path = "BocomCreditEml.rs"]
mod eml;

pub(super) const PARSER_ID: &str = "bocom_credit";
const SECTIONS: [&str; 2] = [
    "以下是您的还款、退货及费用返还明细",
    "以下是您的消费、取现及其他费用明细",
];
const HEADER: [&str; 5] = [
    "交易日期",
    "记账日期",
    "交易说明",
    "交易币种/金额",
    "入账币种/金额",
];
const MAX_BYTES: usize = 1024 * 1024;
const MAX_NODES: usize = 24_000;
const MAX_ROWS: usize = 2_000;
const MAX_CELL: usize = 4096;

type El<'a> = ElementRef<'a>;

#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> DedicatedParseOutcome {
    let result = match input.suffix() {
        "html" if input.bytes().len() <= MAX_BYTES => {
            std::str::from_utf8(input.bytes()).ok().and_then(parse_html)
        }
        "eml" => eml::body(input.bytes()).and_then(|html| parse_html(&html)),
        _ => None,
    };
    result.unwrap_or(DedicatedParseOutcome::NoMatch)
}

fn parse_html(text: &str) -> Option<DedicatedParseOutcome> {
    let text = text.trim_start_matches('﻿').trim_start();
    // Reject MIME envelopes and non-HTML inputs before invoking the inert HTML5 tree builder.
    // Delimiter count is only a conservative pre-allocation budget, never structural evidence.
    if !text.starts_with('<') || text.as_bytes().iter().filter(|&&b| b == b'<').count() > 16_000 {
        return None;
    }
    let doc = Html::parse_document(text);
    if doc.tree.nodes().count() > MAX_NODES {
        return None;
    }
    let mut issuer_table = None;
    let mut headings = Vec::new();
    let mut rows = 0;
    for el in doc.root_element().descendent_elements() {
        if el.ancestors().nth(64).is_some() {
            return None;
        }
        let name = el.value().name();
        if name == "tr" {
            rows += 1;
            if rows > MAX_ROWS {
                return None;
            }
        }
        if !matches!(name, "td" | "font")
            || el.child_elements().next().is_some()
            || el.ancestors().filter_map(ElementRef::wrap).any(|e| {
                matches!(
                    e.value().name(),
                    "template" | "script" | "style" | "noscript" | "svg" | "math"
                )
            })
        {
            continue;
        }
        let Some(label) = plain(el) else { continue };
        if name == "td" && is_title(&label) {
            if issuer_table.is_some() || !headings.is_empty() {
                return None;
            }
            issuer_table = Some(statement_table(el)?);
        } else if name == "font" && SECTIONS.contains(&label.as_str()) {
            if issuer_table != Some(statement_table(el)?)
                || SECTIONS.get(headings.len()) != Some(&label.as_str())
            {
                return None;
            }
            headings.push(heading_table(el)?);
        }
    }
    let [credit, debit] = headings.as_slice() else {
        return None;
    };
    let credit_wrap = next(*credit, "div")?;
    if next(credit_wrap, "table")? != *debit {
        return None;
    }
    let mut raws = Vec::new();
    let mut repayments = 0;
    for (index, wrapper) in [credit_wrap, next(*debit, "div")?].into_iter().enumerate() {
        let [table] = children(wrapper, ["table"])?;
        let [head, body] = children(table, ["thead", "tbody"])?;
        let [hr] = children(head, ["tr"])?;
        if cells(hr, "th")?.iter().map(String::as_str).ne(HEADER) {
            return None;
        }
        let mut rows = body.child_elements();
        if group(rows.next()?)? != "人民币账户明细" {
            return None;
        }
        if index == 0 {
            let card = group(rows.next()?)?;
            let tail = card.strip_prefix("主卡 卡号末四位 ")?;
            if !has_fixed_ascii_digits(tail, 4) {
                return None;
            }
        }
        for row in rows {
            let [date, posted, description, original, booked] = cells(row, "td")?;
            if !is_strict_iso_calendar_date(&date) || !is_strict_iso_calendar_date(&posted) {
                return None;
            }
            amount(&original)?;
            let booked = amount(&booked)?;
            let (op, details) = description.split_once(' ')?;
            if details.trim().is_empty() {
                return None;
            }
            let kind = match (index, op) {
                (0, "信用卡还款") => {
                    repayments += 1;
                    continue;
                }
                (0, "退货") => "退款",
                (1, "消费") => "支出",
                _ => return None,
            };
            raws.push(RawBill {
                trade_time: date,
                transaction_type: kind.to_owned(),
                description,
                amount: booked.to_yuan_string(),
                channel: "交通银行信用卡".to_owned(),
                ..Default::default()
            });
        }
    }
    DedicatedParseOutcome::from_strict_statement(
        PARSER_ID,
        &raws,
        (repayments > 0).then_some(RecognizedEmptySource::Bocom),
    )
}

// The greeting and both ledgers belong to the same body-level statement table.
fn statement_table(el: El<'_>) -> Option<El<'_>> {
    el.ancestors()
        .filter_map(ElementRef::wrap)
        .find(|t| t.value().name() == "table" && parent(*t, "body").is_some())
}

fn is_title(text: &str) -> bool {
    let Some(period) = text
        .strip_prefix("感谢您使用交通银行信用卡，以下是您")
        .and_then(|s| s.strip_suffix("月份的信用卡电子账单。"))
    else {
        return false;
    };
    let Some((year, month)) = period.split_once('年') else {
        return false;
    };
    is_strict_iso_calendar_date(&format!("{year}-{month}-01"))
}

fn parent<'a>(e: El<'a>, tag: &str) -> Option<El<'a>> {
    e.parent()
        .and_then(ElementRef::wrap)
        .filter(|p| p.value().name() == tag)
}
fn next<'a>(e: El<'a>, tag: &str) -> Option<El<'a>> {
    e.next_siblings()
        .find_map(ElementRef::wrap)
        .filter(|n| n.value().name() == tag)
}
fn children<'a, const N: usize>(e: El<'a>, tags: [&str; N]) -> Option<[El<'a>; N]> {
    if e.children()
        .filter_map(|n| n.value().as_text())
        .any(|s| !s.trim().is_empty())
    {
        return None;
    }
    let mut it = e.child_elements();
    let mut result = [e; N];
    for (slot, tag) in result.iter_mut().zip(tags) {
        *slot = it.next().filter(|n| n.value().name() == tag)?;
    }
    it.next().is_none().then_some(result)
}
fn heading_table(font: El<'_>) -> Option<El<'_>> {
    let cell = parent(font, "td")?;
    let row = parent(cell, "tr")?;
    let [empty, label] = children(row, ["td", "td"])?;
    if label != cell || !plain(empty)?.is_empty() || children(label, ["font"])? != [font] {
        return None;
    }
    let body = parent(row, "tbody")?;
    let table = parent(body, "table")?;
    parent(table, "td")?;
    (children(table, ["tbody"])? == [body] && children(body, ["tr"])? == [row]).then_some(table)
}
fn plain(e: El<'_>) -> Option<String> {
    if e.child_elements().next().is_some() {
        return None;
    }
    let mut text = String::new();
    for t in e.text() {
        if text.len() + t.len() > MAX_CELL {
            return None;
        }
        text.push_str(t);
    }
    Some(text.trim().to_owned())
}
fn group(row: El<'_>) -> Option<String> {
    if row.value().name() != "tr" {
        return None;
    }
    let [cell] = children(row, ["td"])?;
    if cell.attr("colspan") != Some("5") || cell.attr("rowspan").is_some() {
        return None;
    }
    let [span] = children(cell, ["span"])?;
    plain(span)
}
fn cells(row: El<'_>, tag: &str) -> Option<[String; 5]> {
    if row.value().name() != "tr" {
        return None;
    }
    let mut result: [String; 5] = Default::default();
    for (out, cell) in result.iter_mut().zip(children(row, [tag; 5])?) {
        if cell.attr("colspan").is_some() || cell.attr("rowspan").is_some() {
            return None;
        }
        *out = plain(cell)?;
    }
    Some(result)
}
fn amount(s: &str) -> Option<Money> {
    let n = s.strip_prefix("CNY ")?;
    if n.starts_with(['+', '-']) {
        return None;
    }
    StatementAmount::PlainCents
        .parse(n)
        .filter(|a| a.is_positive())
}
