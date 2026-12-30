// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use crate::{post_process_raw_bills, RawBill, StandardBill};

use super::amount::legacy_positive_table_amount;
use super::common::{compact_date, compact_time, get, rows_to_maps, HeaderText, RowMap};
use super::types::DedicatedParserInput;

/// 解析建设银行导出文件，目前只接受 Excel/HTML 表格来源。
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
        "xlsx" | "xls" => parse_sheet_or_html(input),
        _ => Vec::new(),
    }
}

/// 解析建设银行 Excel/HTML 表格：先检查机构名或全表收支词，再定位同一行包含两个日期词的表头。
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
    if !spreadsheet.contains("建设银行")
        && !spreadsheet.contains("China Construction Bank")
        && !spreadsheet.contains_all(&["支出", "收入"])
    {
        return Vec::new();
    }
    let maps = rows_to_maps(spreadsheet.rows(), |row| {
        HeaderText::Cells(row).contains_all(&["记账日", "交易日期"])
    });
    post_process_raw_bills("ccb", &maps.iter().filter_map(raw_ccb).collect::<Vec<_>>())
}

/// 将建设银行表格行映射为 RawBill，分别从收入/支出列确定金额方向。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_ccb(row: &RowMap) -> Option<RawBill> {
    let trade_time = build_trade_time(row);
    if trade_time.is_empty() {
        return None;
    }
    // 在转成整数分之前按元文本确定方向；正收入归零或越界时不回退到支出。
    let mut selected = None;
    for column in ["收入", "支出"] {
        // 未证实的正金额也不改采对列。
        if let Some(amount) = legacy_positive_table_amount(&get(row, &[column])).ok()? {
            selected = Some((column, amount));
            break;
        }
    }
    let (transaction_type, amount) = selected?;
    let description = get(row, &["摘要"]);
    Some(RawBill {
        trade_time,
        transaction_type: transaction_type.to_string(),
        counterparty: {
            let counterparty = get(row, &["对方户名"]);
            if counterparty.is_empty() {
                description.clone()
            } else {
                counterparty
            }
        },
        description,
        amount,
        channel: "建设银行".to_string(),
        ..Default::default()
    })
}

/// 组合建设银行交易日期和压缩时间，生成 parser 层标准时间文本。
fn build_trade_time(row: &RowMap) -> String {
    let date = compact_date(&get(row, &["交易日期", "记账日"]));
    if date.is_empty() {
        return String::new();
    }
    let time = compact_time(&get(row, &["交易时间"]));
    if time.is_empty() {
        date
    } else {
        format!("{date} {time}")
    }
}

#[cfg(test)]
mod tests {
    use crate::spreadsheet::xls_test_support::SyntheticWorkbook;

    /// 储蓄卡导出形态：中英双语抬头 + 11 列带尾随空格的表头 + “以上数据仅供参考”尾行。
    fn debit_card_export() -> Vec<u8> {
        let mut workbook = SyntheticWorkbook::new();
        workbook.row(&["China Construction Bank"]);
        workbook.row(&["开户机构：", "四川省"]);
        workbook.row(&["币　　种：", "人民币"]);
        workbook.row(&["账　　号：", "621700*********6730"]);
        workbook.row(&[""]);
        workbook.row(&[
            "记账日          ",
            "交易日期          ",
            "交易时间                ",
            "支出                ",
            "收入                ",
            "账户余额          ",
            "币种          ",
            "摘要            ",
            "对方账号          ",
            "对方户名          ",
            "交易地点                ",
        ]);
        for (date, time, debit, credit, summary, counterparty) in [
            ("20260301", "08:22:52", "50.00", "", "缴费", "国***供电公司"),
            (
                "20260310",
                "10:42:24",
                "",
                "240.00",
                "普通汇兑",
                "待***算收入",
            ),
            ("20260321", "02:40:16", "", "1.29", "利息存入", ""),
        ] {
            workbook.row(&[
                date,
                date,
                time,
                debit,
                credit,
                "9829.59",
                "人民币",
                summary,
                "4******9202",
                counterparty,
                "支付宝-支付宝 - 公用事业缴费-国网成都供电公司",
            ]);
        }
        workbook.row(&["以上数据仅供参考|具体内容请以柜台为准"]);
        workbook.mini_bytes(1200)
    }

    #[test]
    fn parses_debit_card_export_by_income_and_expense_columns() {
        let bytes = debit_card_export();
        let parsed = crate::dedicated::parse_dedicated_import_bytes(
            "交易明细_6730_20260301_20260331.xls",
            &bytes,
            "auto",
        )
        .expect("debit card export matches the construction bank parser");

        assert_eq!(parsed.parser_id, "ccb");
        assert_eq!(parsed.bills.len(), 3, "trailing footer row must be dropped");

        let expense = &parsed.bills[0];
        assert_eq!(expense.date, "2026-03-01 08:22:52");
        assert_eq!(expense.transaction_type, "支出");
        assert_eq!(expense.amount.to_cents(), -5000);
        assert_eq!(expense.counterparty, "国***供电公司");
        assert!(
            expense.description.contains("缴费"),
            "{}",
            expense.description
        );

        let income = &parsed.bills[1];
        assert_eq!(income.date, "2026-03-10 10:42:24");
        assert_eq!(income.transaction_type, "收入");
        assert_eq!(income.amount.to_cents(), 24000);
        assert_eq!(income.counterparty, "待***算收入");

        let interest = &parsed.bills[2];
        assert_eq!(interest.transaction_type, "收入");
        assert_eq!(interest.amount.to_cents(), 129);
        assert_eq!(
            interest.counterparty, "利息存入",
            "missing counterparty falls back to the summary"
        );
    }
}
