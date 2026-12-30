// 邮储银行信用卡对账单：封面确认来源，凭完整人民币交易表头读取逐笔账务。

use bill_analyser_core::Money;

use crate::{pdf::PdfTextRun, RawBill};

use super::{
    amount::StatementAmount,
    common::{has_fixed_ascii_digits, parse_compact_calendar_date},
    types::{
        DedicatedParseOutcome, DedicatedParserInput, RecognizedEmptySource, RepaymentEvidence,
    },
};

pub(super) const PARSER_ID: &str = "psbc_credit";
const TITLE: &str = "中国邮政储蓄银行信用卡对账单";
const HEADINGS: [&str; 7] = [
    "交易日",
    "记账日",
    "交易摘要",
    "人民币金额",
    "卡号末四位",
    "交易国别",
    "境内外交易标识",
];
const WRAP_DISTANCE: f64 = 14.0;

fn yuan_magnitude(text: &str) -> Option<&str> {
    text.strip_prefix(['￥', '¥'])
}

pub(super) fn pdf_header(row: &[String]) -> bool {
    row.iter().map(|cell| cell.trim()).eq(HEADINGS)
}

#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> DedicatedParseOutcome {
    let Some(statement) = input
        .pdf_document()
        .and_then(|document| parse_pages(document.positioned_pages()))
    else {
        return DedicatedParseOutcome::NoMatch;
    };
    let verified_empty = statement
        .repayment_evidence
        .is_verified()
        .then_some(RecognizedEmptySource::Psbc);
    DedicatedParseOutcome::from_strict_statement(PARSER_ID, &statement.raws, verified_empty)
        .unwrap_or(DedicatedParseOutcome::NoMatch)
}

#[derive(Default)]
struct StatementRows {
    raws: Vec<RawBill>,
    repayment_evidence: RepaymentEvidence,
}

fn parse_pages(pages: &[Vec<Vec<PdfTextRun>>]) -> Option<StatementRows> {
    let mut title_seen = false;
    let mut table_seen = false;
    let mut statement = StatementRows::default();
    for page in pages {
        let mut table = None;
        for (index, row) in page.iter().enumerate() {
            if !table_seen && row.iter().any(|run| run.text == TITLE) {
                title_seen = true;
            }
            if row.len() == HEADINGS.len()
                && pdf_header(&row.iter().map(|run| run.text.clone()).collect::<Vec<_>>())
            {
                if !title_seen || table.is_some() {
                    return None;
                }
                table = Some((index, column_boundaries(row)?));
                table_seen = true;
            } else if table.is_none()
                && (unheaded_transaction(row)
                    || row.iter().any(|run| run.text == HEADINGS[0])
                        && row.iter().any(|run| run.text == HEADINGS[1]))
            {
                return None;
            }
        }
        if let Some((index, bounds)) = table {
            parse_table(&page[index + 1..], &bounds, &mut statement)?;
        }
    }
    table_seen.then_some(statement)
}

fn unheaded_transaction(row: &[PdfTextRun]) -> bool {
    let mut dates = row
        .iter()
        .filter(|run| has_fixed_ascii_digits(&run.text, 8));
    dates.next().is_some()
        && (dates.next().is_some()
            || row.iter().any(|run| {
                yuan_magnitude(run.text.trim())
                    .is_some_and(|text| StatementAmount::GroupedCents.has_shape(text))
            }))
        || row.iter().any(|run| has_fixed_ascii_digits(&run.text, 4))
            && row
                .iter()
                .any(|run| matches!(run.text.as_str(), "境内" | "境外"))
}

fn column_boundaries(header: &[PdfTextRun]) -> Option<[f64; 6]> {
    // Centered labels and right-aligned amounts are not left column edges. The
    // summary's longer lines extend towards both neighboring label centers.
    let fractions = [0.5, 0.32, 0.8, 0.5, 0.5, 0.5];
    let mut bounds = [0.0; 6];
    for (index, pair) in header.windows(2).enumerate() {
        let width = pair[1].x - pair[0].x;
        if !width.is_finite() || width <= 0.0 {
            return None;
        }
        bounds[index] = pair[0].x + width * fractions[index];
    }
    Some(bounds)
}

struct Line {
    y: f64,
    cells: [String; 7],
}

fn parse_table(rows: &[Vec<PdfTextRun>], bounds: &[f64; 6], out: &mut StatementRows) -> Option<()> {
    let mut transactions = Vec::new();
    let mut summaries = Vec::new();
    let mut footer = false;
    let mut no_activity = false;
    for row in rows.iter().filter(|row| !row.is_empty()) {
        let mut cells: [String; 7] = Default::default();
        for run in row {
            cells[bounds.partition_point(|boundary| run.x >= *boundary)].push_str(&run.text);
        }
        if footer {
            if unheaded_transaction(row) {
                return None;
            }
            continue;
        }
        let text = cells.concat();
        if matches!(
            text.as_str(),
            "本期无交易" | "本期无交易记录" | "无交易记录"
        ) {
            if no_activity || !transactions.is_empty() || !summaries.is_empty() {
                return None;
            }
            no_activity = true;
        } else if cells[..5].iter().all(String::is_empty) && text.starts_with("积分") {
            footer = true; // The points panel is separate from the seven-column ledger.
        } else if no_activity {
            return None;
        } else if cells[0..2].iter().any(|cell| !cell.is_empty()) {
            transactions.push(Line { y: row[0].y, cells });
        } else if cells[3..].iter().all(String::is_empty) && !cells[2].is_empty() {
            summaries.push(Line { y: row[0].y, cells });
        } else {
            return None;
        }
    }
    // PDF rows are in reading order. Summary wraps above and below a transaction
    // baseline; attach by nearest baseline, not by the previous textual row.
    for line in &transactions {
        if !line.y.is_finite() {
            return None;
        }
    }
    if transactions.windows(2).any(|pair| pair[0].y <= pair[1].y) {
        return None;
    }
    // Neither a bare table header nor a no-transaction notice is repayment evidence.
    if transactions.is_empty() {
        out.repayment_evidence.observe(false);
    }
    let mut descriptions = vec![Vec::new(); transactions.len()];
    for line in &summaries {
        descriptions[nearest_baseline(&transactions, line.y)?]
            .push((line.y, line.cells[2].as_str()));
    }
    for (line, mut parts) in transactions.iter().zip(descriptions) {
        parts.push((line.y, &line.cells[2]));
        parts.sort_by(|left, right| right.0.total_cmp(&left.0));
        let description = parts.into_iter().map(|(_, text)| text).collect::<String>();
        record_transaction(&line.cells, description, out)?;
    }
    Some(())
}

fn nearest_baseline(transactions: &[Line], y: f64) -> Option<usize> {
    let after = transactions.partition_point(|line| line.y > y);
    let before = after.checked_sub(1);
    let distance = |index: usize| (transactions[index].y - y).abs();
    let index = match (before, transactions.get(after)) {
        (Some(before), Some(_)) if (distance(before) - distance(after)).abs() < 0.01 => {
            return None
        }
        (Some(before), Some(_)) if distance(before) < distance(after) => before,
        (_, Some(_)) => after,
        (Some(before), None) => before,
        (None, None) => return None,
    };
    (distance(index) <= WRAP_DISTANCE).then_some(index)
}

fn record_transaction(
    cells: &[String; 7],
    description: String,
    out: &mut StatementRows,
) -> Option<()> {
    let trade_time = parse_compact_calendar_date(&cells[0])?;
    parse_compact_calendar_date(&cells[1])?;
    if description.trim().is_empty()
        || !has_fixed_ascii_digits(&cells[4], 4)
        || cells[5] != "中国"
        || cells[6] != "境内"
    {
        return None;
    }
    let statement_amount = StatementAmount::GroupedCents.parse(yuan_magnitude(&cells[3])?)?;
    let amount = statement_amount.checked_abs().ok()?;
    if amount == Money::ZERO {
        return None;
    }
    // The originating account is absent. Explicit credit-card repayments are
    // transfers, not new income, so leave them to the funding-account workflow.
    let refund = ["退款", "退货", "消费冲正", "消费撤销"]
        .iter()
        .any(|label| description.contains(label));
    let repayment_prefix = description
        .strip_suffix("/银联入账")
        .and_then(|text| text.rsplit_once("付款尾号:"))
        .filter(|(prefix, tail)| !prefix.is_empty() && has_fixed_ascii_digits(tail, 4))
        .map(|(prefix, _)| prefix);
    if repayment_prefix.is_some()
        || matches!(description.as_str(), "信用卡还款" | "自动还款" | "还款")
    {
        if !statement_amount.is_negative() {
            return None;
        }
        // Require one non-empty Han label followed by a slash for a zero-row
        // match, without inferring an identity or changing the legacy skip.
        let verified_prefix = repayment_prefix
            .and_then(|prefix| prefix.strip_suffix('/'))
            .is_some_and(|prefix| {
                !prefix.is_empty()
                    && prefix
                        .chars()
                        .all(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
            });
        let contradictory = [
            "冲正",
            "冲销",
            "撤销",
            "退回",
            "失败",
            "手续费",
            "取消",
            "作废",
        ]
        .iter()
        .any(|label| description.contains(label));
        out.repayment_evidence
            .observe(verified_prefix && !refund && !contradictory);
        return Some(());
    }
    let transaction_type = if statement_amount.is_positive() {
        "支出"
    } else if refund {
        "退款"
    } else {
        "收入"
    };
    out.raws.push(RawBill {
        trade_time,
        transaction_type: transaction_type.to_string(),
        description,
        amount: amount.to_yuan_string(),
        channel: "邮储银行信用卡".to_string(),
        ..Default::default()
    });
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pdf::test_positioned_document, StandardBill};

    type TestLine<'a> = Vec<(f64, f64, &'a str)>;

    fn cover(title: &str) -> Vec<TestLine<'_>> {
        vec![vec![(300.0, 440.0, title), (510.0, 440.0, "合成账期")]]
    }

    fn header() -> TestLine<'static> {
        [170.0, 235.0, 330.0, 425.0, 510.0, 580.0, 630.0]
            .into_iter()
            .zip(HEADINGS)
            .map(|(x, text)| (x, 500.0, text))
            .collect()
    }

    fn transaction<'a>(y: f64, summary: &'a str, amount: &'a str) -> TestLine<'a> {
        let mut line = vec![(160.0, y, "20400228"), (226.0, y, "20400229")];
        if !summary.is_empty() {
            line.push((315.0, y, summary));
        }
        line.extend([
            (430.0, y, amount),
            (519.0, y, "9876"),
            (590.0, y, "中国"),
            (650.0, y, "境内"),
        ]);
        line
    }

    fn parse_grid(pages: Vec<Vec<TestLine<'_>>>) -> Vec<StandardBill> {
        match observe_grid(pages) {
            DedicatedParseOutcome::Bills(bills) => bills,
            _ => Vec::new(),
        }
    }

    fn observe_grid(pages: Vec<Vec<TestLine<'_>>>) -> DedicatedParseOutcome {
        let document = test_positioned_document(pages);
        // Deliberately not named after the issuer: content alone confirms provenance.
        parse(&DedicatedParserInput::new(
            "synthetic.pdf",
            &[],
            None,
            Some(&document),
        ))
    }

    #[test]
    fn split_cover_and_wrapped_summaries_preserve_gross_entries() {
        let bills = parse_grid(vec![
            cover(TITLE),
            vec![vec![(100.0, 350.0, "合成还款信息")]],
            vec![
                header(),
                vec![(275.0, 476.0, "合成"), (360.0, 476.0, "商店")],
                transaction(470.0, "", "￥1,234.56"),
                vec![(310.0, 464.0, "（其中一件已退款）")],
                vec![(310.0, 433.0, "合成部分")],
                transaction(420.0, "", "￥-12.34"),
                vec![(312.0, 407.0, "退款")],
                transaction(390.0, "合成转-付款尾号:", "￥-200.00"),
                vec![(315.0, 384.0, "9753/银联入账")],
                transaction(360.0, "合成商户付款后银联入账", "￥-0.20"),
                vec![(650.0, 300.0, "积分信息")],
                vec![(460.0, 280.0, "合成积分说明")],
            ],
            vec![],
            vec![header(), transaction(420.0, "合成跨页消费", "¥+0.07")],
        ]);
        assert_eq!(bills.len(), 4);
        assert_eq!(bills[0].date, "2040-02-28 00:00:00");
        assert_eq!(bills[0].amount.to_cents(), -123_456);
        assert_eq!(bills[0].transaction_type, "支出");
        assert!(bills[0]
            .description
            .starts_with("合成商店（其中一件已退款）"));
        assert!(!bills[0].description.contains("9876"));
        assert!(bills[0].transaction_id.is_empty());
        assert_eq!(bills[0].payment_method, "邮储银行信用卡");
        assert_eq!(bills[0].source_account_id, PARSER_ID);
        assert_eq!(bills[1].amount.to_cents(), 1234);
        assert_eq!(bills[1].transaction_type, "退款");
        assert!(bills[1].description.starts_with("合成部分退款"));
        assert_eq!(bills[2].amount.to_cents(), 20);
        assert_eq!(bills[2].transaction_type, "收入");
        assert_eq!(bills[3].amount.to_cents(), -7);
    }

    #[test]
    fn rejects_missing_title_adjacent_headers_and_orphan_transactions() {
        assert_eq!(
            parse(&DedicatedParserInput::new("synthetic.csv", &[], None, None)),
            DedicatedParseOutcome::NoMatch,
        );
        let good = transaction(460.0, "合成扣款", "￥11.00");
        let mut foreign_header = header();
        foreign_header[3].2 = "美元金额";
        let icbc_heading = vec![
            (170.0, 500.0, "交易日期"),
            (235.0, 500.0, "收入/支出金额"),
            (330.0, 500.0, "对方户名"),
            (420.0, 500.0, "对方账号"),
        ];
        for pages in [
            vec![
                cover("中国工商银行信用卡对账单"),
                vec![header(), good.clone()],
            ],
            vec![cover(TITLE), vec![foreign_header, good.clone()]],
            vec![cover(TITLE), vec![icbc_heading]],
            vec![
                cover(TITLE),
                vec![header(), good.clone()],
                vec![good.clone()],
            ],
            vec![cover(TITLE), vec![header(), header(), good.clone()]],
            vec![
                cover(TITLE),
                vec![
                    header(),
                    good.clone(),
                    vec![(650.0, 430.0, "积分信息")],
                    good,
                ],
            ],
        ] {
            assert!(parse_grid(pages).is_empty());
        }
    }

    #[test]
    fn unheaded_overflow_amount_is_still_evidence_of_a_transaction() {
        let good = transaction(460.0, "合成扣款", "￥5.00");
        // No posting date, card suffix, or region can identify this as a row.
        let unheaded = vec![
            (160.0, 460.0, "20400229"),
            (430.0, 460.0, "￥92233720368547758.08"),
        ];
        assert!(parse_grid(vec![cover(TITLE), vec![header(), good], vec![unheaded]]).is_empty());
    }

    #[test]
    fn bad_rows_reject_whole_document_instead_of_shifting_columns() {
        let good = transaction(460.0, "合成扣款", "￥5.00");
        for (index, malformed) in [
            (0, "20400230"),
            (1, "20400345"),
            (2, ""),
            (3, "USD1.23"),
            (3, "$6.00"),
            (3, "6.00"),
            (3, "￥1,23.45"),
            (3, "￥1.234"),
            (3, "￥92233720368547758.08"),
            (3, "￥0.00"),
            (4, "错误"),
            (5, "日本"),
            (6, "境外"),
        ] {
            let mut bad = transaction(420.0, "合成另一笔消费", "￥4.00");
            bad[index].2 = malformed;
            assert!(parse_grid(vec![cover(TITLE), vec![header(), good.clone(), bad]]).is_empty());
        }
        let mut missing_dates = transaction(420.0, "合成另一笔消费", "￥4.00");
        missing_dates.drain(..2);
        assert!(parse_grid(vec![cover(TITLE), vec![header(), good, missing_dates]]).is_empty());
    }

    #[test]
    fn no_activity_and_repayment_only_do_not_create_bills() {
        assert!(parse_grid(vec![cover(TITLE), vec![header()]]).is_empty());
        assert_eq!(
            observe_grid(vec![
                cover(TITLE),
                vec![header(), vec![(290.0, 460.0, "本期无交易")]]
            ]),
            DedicatedParseOutcome::NoMatch,
        );
        assert!(parse_grid(vec![
            cover(TITLE),
            vec![header(), transaction(460.0, "自动还款", "￥-9.00")],
        ])
        .is_empty());
        assert!(parse_grid(vec![
            cover(TITLE),
            vec![
                header(),
                transaction(460.0, "合成扣款", "￥9.00"),
                transaction(420.0, "信用卡还款", "￥9.00")
            ],
        ])
        .is_empty());
    }

    #[test]
    fn recognized_empty_requires_only_verified_repayment_rows() {
        let repayment = |y| transaction(y, "合成转/付款尾号:9753/银联入账", "￥-9.00");
        assert_eq!(
            observe_grid(vec![
                cover(TITLE),
                vec![
                    header(),
                    repayment(460.0),
                    transaction(420.0, "合成标签/付款尾号:9753/银联入账", "￥-9.00"),
                ]
            ]),
            DedicatedParseOutcome::RecognizedEmpty(RecognizedEmptySource::Psbc),
        );
        for pages in [
            vec![cover(TITLE), vec![header()]],
            vec![vec![header(), repayment(460.0)]],
            vec![
                cover(TITLE),
                vec![header(), transaction(460.0, "自动还款", "￥-9.00")],
            ],
            vec![
                cover(TITLE),
                vec![
                    header(),
                    transaction(460.0, "合成退款-付款尾号:9753/银联入账", "￥-9.00"),
                ],
            ],
            vec![
                cover(TITLE),
                vec![
                    header(),
                    repayment(460.0),
                    transaction(420.0, "自动还款", "￥-9.00"),
                ],
            ],
            vec![
                cover(TITLE),
                vec![header(), repayment(460.0)],
                vec![header()],
            ],
            vec![
                cover(TITLE),
                vec![header(), vec![(290.0, 460.0, "本期无交易")]],
                vec![header(), repayment(460.0)],
            ],
            vec![
                cover(TITLE),
                vec![header(), repayment(460.0)],
                vec![repayment(420.0)],
            ],
            vec![
                cover(TITLE),
                vec![
                    header(),
                    repayment(460.0),
                    transaction(420.0, "合成坏行", "￥0.00"),
                ],
            ],
            vec![
                cover(TITLE),
                vec![
                    header(),
                    transaction(460.0, "合成转/付款尾号:9753/银联入账", "￥9.00"),
                ],
            ],
        ] {
            assert_eq!(observe_grid(pages), DedicatedParseOutcome::NoMatch);
        }
        assert!(matches!(
            observe_grid(vec![cover(TITLE), vec![header(), transaction(460.0, "合成商家付款后银联入账", "￥-9.00")]]),
            DedicatedParseOutcome::Bills(bills) if bills.len() == 1 && bills[0].amount.to_cents() == 900,
        ));
    }

    #[test]
    fn contradictory_legacy_repayments_do_not_prove_zero_eligible() {
        for prefix in [
            "已冲正/",
            "已冲销/",
            "已撤销/",
            "已退回/",
            "已失败/",
            "手续费/",
            "已取消/",
            "已作废/",
            "已退款/",
            "合成转-",
            "/",
            "A成转/",
            "合成/转账/",
            "合 成/",
        ] {
            let summary = format!("{prefix}付款尾号:9753/银联入账");
            assert_eq!(
                observe_grid(vec![
                    cover(TITLE),
                    vec![header(), transaction(460.0, &summary, "￥-9.00")]
                ]),
                DedicatedParseOutcome::NoMatch,
                "legacy filter still skips the row without proving zero: {prefix}",
            );
        }
        let conflicting = transaction(420.0, "已冲正/付款尾号:9753/银联入账", "￥-9.00");
        let repayment = transaction(460.0, "合成转/付款尾号:9753/银联入账", "￥-9.00");
        assert_eq!(
            observe_grid(vec![
                cover(TITLE),
                vec![header(), repayment, conflicting.clone()]
            ]),
            DedicatedParseOutcome::NoMatch,
        );
        let purchase = transaction(460.0, "合成真实消费", "￥11.00");
        assert!(matches!(
            observe_grid(vec![cover(TITLE), vec![header(), purchase, conflicting]]),
            DedicatedParseOutcome::Bills(bills) if bills.len() == 1 && bills[0].amount.to_cents() == -1100,
        ));
    }

    #[test]
    fn ambiguous_or_unattached_wraps_do_not_create_partial_bills() {
        let good = transaction(460.0, "合成扣款", "￥5.00");
        for rows in [
            vec![header(), vec![(320.0, 470.0, "合成孤立行")]],
            vec![header(), good.clone(), vec![(310.0, 430.0, "合成孤立尾行")]],
            vec![
                header(),
                good.clone(),
                vec![(310.0, 450.0, "合成歧义行")],
                transaction(440.0, "合成压缩行", "￥2.00"),
            ],
            vec![
                header(),
                good.clone(),
                transaction(470.0, "合成逆序行", "￥2.00"),
            ],
            vec![
                header(),
                good,
                transaction(420.0, "合成扣款", "￥5.00"),
                vec![(300.0, 400.0, "本期无交易")],
            ],
        ] {
            assert!(parse_grid(vec![cover(TITLE), rows]).is_empty());
        }
    }
}
