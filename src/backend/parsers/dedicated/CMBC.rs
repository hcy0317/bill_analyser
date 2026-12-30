// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use bill_analyser_core::Money;

use crate::{
    pdf::PdfTextRun, post_process::post_process_complete_statement, post_process_raw_bills,
    RawBill, StandardBill,
};

use super::amount::{legacy_signed_table_amount, StatementAmount};
use super::bank_text::{BankTextSource, CMBC_CREDIT_COLUMN, CMBC_DEBIT_COLUMN};
use super::common::{
    self, contains_all_text, get, is_canonical_statement_datetime, rows_to_maps, HeaderText, RowMap,
};
use super::types::DedicatedParserInput;

/// 解析民生银行导出文件，按扩展名分派 CSV/TXT 或 Excel/HTML 表格分支。
#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse",
        "business operation entered"
    );
    let suffix = input.suffix();
    match suffix {
        "csv" | "txt" => parse_csv(input.legacy_text()),
        "xlsx" | "xls" => parse_sheet_or_html(input),
        "pdf" => parse_pdf(input).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// 解析民生银行 CSV/TXT 内容，使用银行标记或交易列组合确认来源。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_csv(text: &str) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_csv",
        "business operation entered"
    );
    // A bank name in the counterparty fields cannot override a BOC statement title.
    if super::boc::debit_table(text).is_some() {
        return Vec::new();
    }
    let Some(rows) = BankTextSource::Cmbc.csv_records(
        text,
        |text| {
            let probe = text.lines().take(15).collect::<Vec<_>>().join("\n");
            probe.contains("民生银行")
                || probe.contains("CMBC")
                || contains_all_text(&probe, &["交易时间", "交易金额", "交易对手"])
        },
        |line| BankTextSource::Cmbc.has_date_header_fragment(HeaderText::Text(line)),
    ) else {
        return Vec::new();
    };
    post_process_raw_bills(
        "cmbc",
        &rows.iter().filter_map(raw_cmbc).collect::<Vec<_>>(),
    )
}

/// 解析民生银行 Excel/HTML 表格，兼容个人账户对账单导出字段。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_sheet_or_html(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_sheet_or_html",
        "business operation entered"
    );
    let Some(spreadsheet) = input.spreadsheet() else {
        return Vec::new();
    };
    if !spreadsheet.contains("民生银行")
        && !spreadsheet.contains("个人账户对账单")
        && !spreadsheet.contains_all(&["交易时间", "支出金额", "存入金额", "账户余额"])
    {
        return Vec::new();
    }
    let maps = rows_to_maps(spreadsheet.rows(), |row| {
        BankTextSource::Cmbc.has_date_header_fragment(HeaderText::Cells(row))
    });
    post_process_raw_bills(
        "cmbc",
        &maps.iter().filter_map(raw_cmbc).collect::<Vec<_>>(),
    )
}

const PDF_COLUMNS: [&str; 11] = [
    "凭证类型",
    "凭证号码",
    "交易时间",
    "摘要",
    "交易金额",
    "账户余额",
    "现转标志",
    "交易渠道",
    "交易机构",
    "对方户名/账号",
    "对方行名",
];

const PDF_HEADER_MERGE: common::PdfHeaderMerge<'static> = common::PdfHeaderMerge {
    first: "账户余额",
    next: "现转标志",
    label: "账户余额现转标志",
};

fn pdf_cells(row: &[PdfTextRun], anchors: &[f64]) -> Option<[String; 11]> {
    let mut cells: [String; 11] = Default::default();
    for run in row {
        let (index, anchor) = common::nearest_pdf_column(run.x, anchors)?;
        // The signed amount and balance are right-aligned, unlike their headers.
        if !matches!(index, 4..=6) && (run.x - anchor).abs() > 4.0 {
            return None;
        }
        let starts_number = run.text.starts_with(['+', '-'])
            || run.text.as_bytes().first().is_some_and(u8::is_ascii_digit);
        let index = if index == 6 && starts_number {
            5
        } else {
            index
        };
        cells[index].push_str(&run.text);
    }
    Some(cells)
}

fn parse_pdf(input: &DedicatedParserInput<'_>) -> Option<Vec<StandardBill>> {
    let mut raws = Vec::new();
    for page in input.pdf_document()?.positioned_pages() {
        if page.is_empty() {
            continue;
        }
        let (header, anchors) =
            common::unique_pdf_header(page, &PDF_COLUMNS, Some(PDF_HEADER_MERGE))?;
        let preamble = page[..header]
            .iter()
            .map(|row| common::compact_pdf_metadata(row))
            .collect::<Vec<_>>();
        if !preamble.iter().any(|row| row == "个人账户对账单")
            || !preamble
                .iter()
                .any(|row| row.contains("开户机构:中国民生银行"))
            || !preamble.iter().any(|row| row.contains("币种:人民币"))
        {
            return None;
        }
        let mut pending: Option<(f64, [String; 11])> = None;
        let mut footer_seen = false;
        for row in &page[header + 1..] {
            let y = row.first()?.y;
            let compact = row
                .iter()
                .flat_map(|run| common::statement_chars_without_whitespace(&run.text))
                .collect::<String>();
            if footer_seen {
                // Explanatory notes and the page number follow the totals. Never
                // treat a subsequent apparent date in the transaction band as a note.
                if row.iter().any(|run| {
                    (run.x - anchors[2]).abs() <= 4.0
                        && run.text.as_bytes().first().is_some_and(u8::is_ascii_digit)
                }) {
                    return None;
                }
                continue;
            }
            // A run in the date column is transaction evidence even if its
            // text is malformed or the summary contains all three footer labels.
            if !row.iter().any(|run| {
                common::nearest_pdf_column(run.x, &anchors)
                    .is_some_and(|(index, anchor)| index == 2 && (run.x - anchor).abs() <= 4.0)
            }) && ["合计", "收入", "支出"]
                .iter()
                .all(|label| compact.contains(label))
            {
                pending.as_ref()?;
                footer_seen = true;
                continue;
            }
            let cells = pdf_cells(row, &anchors)?;
            if !cells[2].is_empty() {
                if let Some((_, previous)) = pending.replace((y, cells)) {
                    raws.push(pdf_raw(previous)?);
                }
            } else {
                let (start, previous) = pending.as_mut()?;
                if !(2.0..=10.0).contains(&(*start - y))
                    || cells
                        .iter()
                        .enumerate()
                        .any(|(i, cell)| !matches!(i, 1 | 3 | 9 | 10) && !cell.is_empty())
                {
                    return None;
                }
                if !cells[3].is_empty() {
                    if !previous[3].is_empty() {
                        previous[3].push(' ');
                    }
                    previous[3].push_str(&cells[3]);
                }
            }
        }
        let (_, cells) = pending?;
        raws.push(pdf_raw(cells)?);
    }
    post_process_complete_statement("cmbc", &raws)
}

fn pdf_raw(cells: [String; 11]) -> Option<RawBill> {
    let [_, _, date, summary, amount, balance, flag, channel, _, _, _] = cells;
    let date = common::statement_chars_without_whitespace(&date).collect::<String>();
    if !date.is_ascii() || date.len() != 18 || &date[4..5] != "/" || &date[7..8] != "/" {
        return None;
    }
    let trade_time = format!("{} {}", date[..10].replace('/', "-"), &date[10..]);
    if !is_canonical_statement_datetime(&trade_time) {
        return None;
    }
    let amount = StatementAmount::GroupedCents.parse(&amount)?;
    let balance = balance.trim();
    let balance_number = balance
        .trim_end_matches(|ch: char| ch.is_ascii_alphabetic())
        .trim_end();
    let embedded_flag = balance[balance_number.len()..].trim();
    // The cash/transfer flag is not an amount or account identity. A
    // separate flag is opaque; a combined run can end in a two-letter flag.
    if !embedded_flag.is_empty() && (!flag.is_empty() || embedded_flag.len() != 2) {
        return None;
    }
    StatementAmount::GroupedCents.parse(balance_number)?; // Validate, but discard the running balance.
    if amount == Money::ZERO {
        return None;
    }
    Some(RawBill {
        trade_time,
        summary,
        payment_method: channel,
        channel: "民生银行".to_string(),
        transaction_type: if amount.is_positive() {
            "收入"
        } else {
            "支出"
        }
        .to_string(),
        amount: amount.to_yuan_string(),
        // Voucher and the combined counterparty/account field are not stable IDs.
        ..Default::default()
    })
}

/// 将民生银行表格行映射为 RawBill，兼容单金额列和存入/支出拆分列。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_cmbc(row: &RowMap) -> Option<RawBill> {
    let raw_date = get(row, BankTextSource::Cmbc.date_columns());
    if raw_date.is_empty() {
        return None;
    }
    let mut transaction_type = get(row, &["收/支"]);
    let mut amount_text = get(row, BankTextSource::Cmbc.amount_columns());
    if amount_text.is_empty() {
        let credit = get(row, &[CMBC_CREDIT_COLUMN]);
        let debit = get(row, &[CMBC_DEBIT_COLUMN]);
        if !credit.is_empty() {
            transaction_type = "收入".to_string();
            amount_text = credit;
        } else if !debit.is_empty() {
            transaction_type = "支出".to_string();
            amount_text = debit;
        }
    }
    let amount = legacy_signed_table_amount(&amount_text)?;
    if transaction_type.is_empty() {
        transaction_type = if amount.negative { "支出" } else { "收入" }.to_string();
    }
    Some(RawBill {
        trade_time: build_trade_time(&raw_date),
        transaction_type,
        counterparty: get(row, &["交易对手", "对方户名", "对方名称"]),
        description: get(row, &["交易说明", "摘要", "交易方式"]),
        summary: get(row, &["摘要"]),
        amount: amount.magnitude,
        channel: "民生银行".to_string(),
        opponent_account: get(row, &["对方账号"]),
        payment_method: get(row, &["交易方式"]),
        ..Default::default()
    })
}

/// 归一民生银行压缩日期时间文本，保留非压缩来源原文。
fn build_trade_time(value: &str) -> String {
    let text = value.replace('\t', " ");
    let compact = text.trim();
    if compact.len() >= 8 && compact.chars().take(8).all(|ch| ch.is_ascii_digit()) {
        let date = super::common::compact_date(&compact[..8]);
        let time = compact[8..].trim();
        if time.is_empty() {
            date
        } else {
            format!("{date} {time}")
        }
    } else {
        compact.to_string()
    }
}

#[cfg(test)]
mod pdf_tests {
    use super::*;
    use crate::pdf::test_positioned_document;

    type Line = Vec<(f64, f64, &'static str)>;
    const X: [f64; 11] = [
        20.0, 55.0, 95.0, 175.0, 345.0, 417.0, 450.0, 483.0, 535.0, 568.0, 697.0,
    ];

    fn page(combined_balance: bool) -> Vec<Line> {
        let line = |y, cells: [&'static str; 11]| {
            X.iter()
                .zip(cells)
                .filter(|(_, text)| !text.is_empty())
                .map(|(x, text)| (*x, y, text))
                .collect()
        };
        let mut header = PDF_COLUMNS;
        let (balance, flag) = if combined_balance {
            header[5] = "账户余额现转标志";
            header[6] = "";
            ("151.23TR", "")
        } else {
            ("151.23", "TR")
        };
        vec![
            vec![(360.0, 550.0, "个人账户对账单")],
            vec![
                (20.0, 525.0, "开户机构：中国民生银行合成网点"),
                (625.0, 525.0, "币种：人民币"),
            ],
            line(496.0, header),
            line(
                483.0,
                [
                    "凭证示例",
                    "0000000000",
                    "2028/01/09 12:20:33",
                    "合成摘要",
                    "-1,220.01",
                    balance,
                    flag,
                    "渠道示例",
                    "",
                    "不导出的对手字段",
                    "",
                ],
            ),
            line(
                476.0,
                ["", "000000", "", "合成续行", "", "", "", "", "", "", ""],
            ),
            line(
                463.0,
                [
                    "",
                    "",
                    "2028/01/10 07:45:00",
                    "合成稀疏行",
                    "9.50",
                    balance,
                    flag,
                    "",
                    "",
                    "",
                    "",
                ],
            ),
            vec![(450.0, 27.0, "收入合计 9.50 支出合计 1220.01")],
            vec![(20.0, 15.0, "示例说明")],
        ]
    }

    #[test]
    fn cmbc_pdf_accepts_split_or_combined_flag_and_sparse_rows() {
        for combined_balance in [false, true] {
            let source = page(combined_balance);
            let document = test_positioned_document(vec![source, vec![]]);
            let input = DedicatedParserInput::new("synthetic.pdf", &[], None, Some(&document));
            let bills = parse(&input);
            assert!(super::super::abc::parse(&input).is_empty());
            assert_eq!(bills.len(), 2);
            assert_eq!(
                (bills[0].amount.to_cents(), bills[1].amount.to_cents()),
                (-122001, 950)
            );
            assert_eq!(bills[0].date, "2028-01-09 12:20:33");
            assert!(bills[0].description.contains("合成摘要 合成续行"));
            assert!(!bills[0].description.contains("不导出的对手字段"));
            assert!(bills[0].transaction_id.is_empty());
            assert!(bills.iter().all(|bill| bill.source_account_id == "cmbc"));
        }
    }

    #[test]
    fn cmbc_pdf_dated_row_summary_is_not_footer() {
        let mut source = page(false);
        source[5][1].2 = "收入支出合计";
        let document = test_positioned_document(vec![source.clone()]);
        let bills = parse(&DedicatedParserInput::new(
            "synthetic.pdf",
            &[],
            None,
            Some(&document),
        ));
        assert_eq!(bills.len(), 2);
        assert_eq!(bills[1].date, "2028-01-10 07:45:00");
        assert_eq!(bills[1].amount.to_cents(), 950);
        assert!(bills[1].description.contains("收入支出合计"));

        source[5][0].2 = "非法日期";
        let document = test_positioned_document(vec![source]);
        assert!(parse(&DedicatedParserInput::new(
            "synthetic.pdf",
            &[],
            None,
            Some(&document)
        ))
        .is_empty());
    }

    #[test]
    fn cmbc_pdf_rejects_unknown_issuer_currency_or_bad_later_row() {
        let mut bad_bank = page(false);
        bad_bank[1][0].2 = "开户机构：其他银行";
        let mut bad_currency = page(false);
        bad_currency[1][1].2 = "币种：外币";
        let mut bad_amount = page(false);
        bad_amount[3][4].2 = "12,20.01";
        let mut bad_date = page(false);
        bad_date[3][2].2 = "2028/02/30 12:20:33";
        let mut bad_header = page(false);
        bad_header[2][5].2 = "非标准余额";
        for bad in [bad_bank, bad_currency, bad_amount, bad_date, bad_header] {
            let document = test_positioned_document(vec![page(true), bad]);
            assert!(parse(&DedicatedParserInput::new(
                "synthetic.pdf",
                &[],
                None,
                Some(&document)
            ))
            .is_empty());
        }
    }
}
