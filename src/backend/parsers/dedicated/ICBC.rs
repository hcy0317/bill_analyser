// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use crate::{post_process_raw_bills, RawBill, StandardBill};

use super::amount::legacy_signed_table_amount;
use super::bank_text::{BankTextSource, ICBC_TRANSACTION_REF_COLUMN};
use super::common::{get, rows_to_maps_with_column_policy, HeaderText, RowMap};
use super::types::DedicatedParserInput;

/// 解析工商银行导出文件，按扩展名分派 CSV/TXT 或 Excel/HTML 表格分支。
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
        "pdf" => parse_pdf(input),
        _ => Vec::new(),
    }
}

/// 解析工商银行 PDF 电子明细：PDF 每页自带表头，按页取行后复用同一套列名映射。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_pdf(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_pdf",
        "business operation entered"
    );
    let Some(document) = input.pdf_document() else {
        return Vec::new();
    };
    let mut raws = Vec::new();
    for page in document.pages() {
        let rows = page
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| pdf_cell_text(cell))
                    .collect::<Vec<String>>()
            })
            .collect::<Vec<Vec<String>>>();
        let maps = rows_to_maps_with_column_policy(
            &rows,
            |row| row_text_like_header(HeaderText::Cells(row)),
            &[],
            &[ICBC_TRANSACTION_REF_COLUMN],
        );
        raws.extend(maps.iter().filter_map(raw_icbc));
    }
    post_process_raw_bills("icbc", &raws)
}

/// 工商银行 PDF 用「（空）」占位空单元格，进入列名映射前必须还原成空串。
fn pdf_cell_text(cell: &str) -> String {
    let text = cell.trim();
    if matches!(text, "（空）" | "(空)") {
        return String::new();
    }
    text.to_string()
}

/// 解析工商银行 CSV/TXT 内容，优先按表前确证抬头和工行表头认领。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_csv(text: &str) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_csv",
        "business operation entered"
    );
    let Some(rows) = BankTextSource::Icbc.csv_records(
        text,
        |text| {
            let probe = text.lines().take(10).collect::<Vec<_>>().join("\n");
            !["民生银行", "农业银行", "建设银行"]
                .iter()
                .any(|bank| probe.contains(bank))
                && (probe.contains("工商银行")
                    || probe.contains("ICBC")
                    || row_text_like_header(HeaderText::Text(&probe)))
        },
        |line| row_text_like_header(HeaderText::Text(line)),
    ) else {
        return Vec::new();
    };
    post_process_raw_bills(
        "icbc",
        &rows.iter().filter_map(raw_icbc).collect::<Vec<_>>(),
    )
}

/// 判断文本是否符合工商银行交易明细表头，兼容多种金额列命名。
fn row_text_like_header(header: HeaderText<'_>) -> bool {
    header.contains_all(&["交易日期", "交易金额", "对方户名", "对方账号"])
        || header.contains_all(&["记账日期", "金额", "对方户名", "对方账号"])
        || header.contains_all(&["交易日期", "收入/支出金额", "对方户名"])
}

pub(super) fn pdf_header(row: &[String]) -> bool {
    row_text_like_header(HeaderText::Cells(row))
}

/// 解析工商银行 Excel/HTML 表格导出，使用银行名称或交易附言列确认来源。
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
    if !spreadsheet.contains("中国工商银行")
        && !spreadsheet.contains("工商银行")
        && !spreadsheet.contains("ICBC")
        && !spreadsheet.contains("收入/支出金额")
        && !spreadsheet.contains("交易附言")
    {
        return Vec::new();
    }
    let maps = rows_to_maps_with_column_policy(
        spreadsheet.rows(),
        |row| row_text_like_header(HeaderText::Cells(row)),
        &[],
        &[ICBC_TRANSACTION_REF_COLUMN],
    );
    post_process_raw_bills(
        "icbc",
        &maps.iter().filter_map(raw_icbc).collect::<Vec<_>>(),
    )
}

/// 将工商银行表格行映射为 RawBill，并用借贷标志或金额符号推断收支。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_icbc(row: &RowMap) -> Option<RawBill> {
    let date = get(row, BankTextSource::Icbc.date_columns());
    if date.is_empty() {
        return None;
    }
    let amount_text = get(row, BankTextSource::Icbc.amount_columns());
    let amount = legacy_signed_table_amount(&amount_text)?;
    let explicit_type = get(row, &["收/支"]);
    let transaction_type = if !explicit_type.is_empty() {
        explicit_type
    } else if get(row, &["借贷标志"]) == "贷" || !amount.negative {
        "收入".to_string()
    } else {
        "支出".to_string()
    };
    let summary = get(row, &["摘要"]);
    // 仅按 get 的空值语义启用回退；其余占位符仍由描述聚合层过滤。
    let (description, abstract_text) = if summary.is_empty() {
        (get(row, &["用途"]), get(row, &["交易摘要", "交易附言"]))
    } else {
        (summary, String::new())
    };
    Some(RawBill {
        trade_time: date.replace('\n', " "),
        transaction_type,
        counterparty: get(row, &["对方户名", "交易对方", "对方账号名称"]),
        opponent_account: get(row, &["对方账号"]),
        description,
        abstract_text,
        amount: amount.magnitude,
        transaction_id: get(row, &[ICBC_TRANSACTION_REF_COLUMN]),
        channel: "工商银行".to_string(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{test_document, PreparedPdfDocument};

    #[test]
    fn raw_icbc_maps_summary_once_or_uses_independent_fallbacks() {
        let assert_text =
            |summary: Option<&str>, detail: &str, description: &str, abstract_text: &str| {
                let mut header = vec!["交易日期", "交易金额", "用途", "交易摘要", "交易附言"];
                let mut row = vec![
                    "2026-01-02 03:04:05",
                    "-10.00",
                    "测试用途",
                    detail,
                    "测试附言",
                ];
                if let Some(summary) = summary {
                    header.push("摘要");
                    row.push(summary);
                }
                let rows =
                    [header, row].map(|fields| fields.into_iter().map(str::to_owned).collect());
                let maps = super::super::common::rows_to_maps(&rows, |_| true);
                let raw = raw_icbc(&maps[0]).expect("valid ICBC row");
                assert_eq!(raw.description.as_str(), description);
                assert_eq!(raw.abstract_text.as_str(), abstract_text);
            };

        for summary in ["测试摘要", "/", "-", "无", "空"] {
            assert_text(Some(summary), "测试交易摘要", summary, "");
        }
        for summary in ["", "nan", "NaN", "None", "null"] {
            assert_text(Some(summary), "测试交易摘要", "测试用途", "测试交易摘要");
        }
        assert_text(None, "null", "测试用途", "测试附言");
    }

    /// 还原真实工商银行 PDF 抽出的网格形状：每页自带表头，空单元格是「（空）」。
    fn icbc_pdf_document() -> PreparedPdfDocument {
        let header = vec![
            "交易日期".to_string(),
            "账号".to_string(),
            "摘要".to_string(),
            "收入/支出金额".to_string(),
            "对方户名".to_string(),
            "对方账号".to_string(),
        ];
        test_document(vec![
            vec![
                header.clone(),
                vec![
                    "2011-11-19 10:05:30".to_string(),
                    "4402085401104152143".to_string(),
                    "开户".to_string(),
                    "+100.00".to_string(),
                    "（空）".to_string(),
                    "（空）".to_string(),
                ],
                vec![
                    "2013-02-21 10:23:35".to_string(),
                    "4402085401104152143".to_string(),
                    "学费".to_string(),
                    "-1,390.00".to_string(),
                    "（空）".to_string(),
                    "4402****1687".to_string(),
                ],
                vec![
                    "中国工商银行 61617876 2026-10-09".to_string(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ],
            ],
            vec![
                header,
                vec![
                    "2013-03-21 01:53:07".to_string(),
                    "4402085401104152143".to_string(),
                    "小额费".to_string(),
                    "-3.00".to_string(),
                    "（空）".to_string(),
                    "（空）".to_string(),
                ],
            ],
        ])
    }

    #[test]
    fn parses_pdf_pages_with_repeated_headers_into_icbc_bills() {
        let document = icbc_pdf_document();
        let input = DedicatedParserInput::new("工商银行历史明细.pdf", &[], None, Some(&document));
        let bills = parse(&input);

        assert_eq!(
            bills.len(),
            3,
            "both pages must be parsed and the page footer row dropped"
        );

        let income = &bills[0];
        assert_eq!(income.date, "2011-11-19 10:05:30");
        assert_eq!(income.transaction_type, "收入");
        assert_eq!(income.amount.to_cents(), 10000);
        assert!(
            income.description.contains("开户"),
            "{}",
            income.description
        );
        assert_eq!(income.payment_method, "工商银行");

        let expense = &bills[1];
        assert_eq!(expense.date, "2013-02-21 10:23:35");
        assert_eq!(expense.transaction_type, "支出");
        assert_eq!(expense.amount.to_cents(), -139000);
        assert_eq!(expense.payment_method, "工商银行");
        assert_eq!(
            expense.counterparty, "",
            "（空） placeholder must not become a counterparty"
        );

        assert_eq!(bills[2].amount.to_cents(), -300);
    }

    #[test]
    fn ignores_pdf_documents_without_a_recognizable_icbc_header() {
        let document = test_document(vec![vec![vec!["交易日期".to_string(), "金额".to_string()]]]);
        let input = DedicatedParserInput::new("other.pdf", &[], None, Some(&document));

        assert!(parse(&input).is_empty());
    }
}
