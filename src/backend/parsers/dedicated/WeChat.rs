// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use crate::{post_process_raw_bills, NativeProductSource, RawBill, StandardBill};

use super::common::{get, rows_to_maps_with_column_policy, HeaderText, RowMap};
use super::types::DedicatedParserInput;
use super::wallet_text::WalletSource;

/// 解析微信支付导出文件，按扩展名分派 CSV/TXT 或 Excel/HTML 表格分支。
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
        _ => Vec::new(),
    }
}

/// 文件名不构成来源证据：只在正式抬头或微信导出专属字段成立时读取交易。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_csv(text: &str) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_csv",
        "business operation entered"
    );
    let Some(rows) = WalletSource::Wechat.csv_records(text, false) else {
        return Vec::new();
    };
    post_process_raw_bills(
        "wechat",
        &rows.iter().filter_map(raw_wechat).collect::<Vec<_>>(),
    )
}

/// 判断一行表格是否符合微信账单业务表头，兼容不同导出字段命名。
fn sheet_row_like_header(row: &[String]) -> bool {
    let header = HeaderText::Cells(row);
    header.contains_all(&["交易时间", "金额"])
        && (header.contains("收/支") || header.contains("收支类型") || header.contains("交易类型"))
        && (header.contains("商品") || header.contains("交易对方") || header.contains("支付方式"))
}

/// 将微信表格行映射为 RawBill，保留商品、交易单号、商户单号和原始类型。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_wechat(row: &RowMap) -> Option<RawBill> {
    let date = get(row, &["交易时间"]);
    if date.is_empty() || date.contains("总计") {
        return None;
    }
    Some(RawBill {
        trade_time: date,
        transaction_type: get(row, &["收/支", "收支类型", "交易类型"]),
        counterparty: get(row, &["交易对方"]),
        goods: get(row, &["商品"]),
        native_product_source: Some(NativeProductSource::Goods),
        amount: get(row, &["金额(元)", "金额（元）", "金额"]),
        payment_method: get(row, &["支付方式"]),
        status: get(row, &["当前状态"]),
        transaction_id: get(row, WalletSource::Wechat.transaction_ref_columns()),
        merchant_id: match get(row, &["商户单号"]) {
            value if value == "/" => String::new(),
            value => value,
        },
        remark: get(row, &["备注"]),
        original_category: get(row, &["交易类型"]),
        ..Default::default()
    })
}

/// 解析微信 Excel 或 HTML 表格导出，要求前几行包含微信账单标记。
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
    if !spreadsheet
        .rows()
        .iter()
        .take(5)
        .any(|row| HeaderText::Cells(row).contains("微信支付账单"))
    {
        return Vec::new();
    }
    let maps = rows_to_maps_with_column_policy(
        spreadsheet.rows(),
        sheet_row_like_header,
        &[],
        WalletSource::Wechat.transaction_ref_columns(),
    );
    post_process_raw_bills(
        "wechat",
        &maps.iter().filter_map(raw_wechat).collect::<Vec<_>>(),
    )
}
