// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use bill_analyser_core::Money;

use crate::{normalize_amount_text, post_process_raw_bills, RawBill, StandardBill};

use super::common::{
    get, is_header_text, legacy_probed_csv_records, normalize_compact_datetime,
    rows_to_maps_with_column_policy, HeaderText, RowMap,
};
use super::types::DedicatedParserInput;

/// 解析兴业银行信用卡账单，按扩展名分派 CSV/TXT 或 Excel/HTML 表格分支。
#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse",
        "business operation entered"
    );
    match input.suffix() {
        "csv" | "txt" => parse_csv(input.legacy_text()),
        "xlsx" | "xls" => parse_sheet_or_html(input),
        _ => Vec::new(),
    }
}

/// 解析兴业银行信用卡 CSV/TXT 内容，用信用卡标记或完整信用卡列签名确认来源。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_csv(text: &str) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_csv",
        "business operation entered"
    );
    let Some(rows) = legacy_probed_csv_records(
        text,
        |line| looks_like_header(HeaderText::Text(line)),
        contains_credit_marker,
        &CREDIT_COLUMNS,
        &TRANSACTION_REF_COLUMNS,
    ) else {
        return Vec::new();
    };
    post_process_raw_bills(
        "cib_credit",
        &rows.iter().filter_map(raw_cib_credit).collect::<Vec<_>>(),
    )
}

/// 解析兴业银行信用卡 Excel/HTML 表格，从具备完整信用卡列签名的单行定位表头。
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
    let maps = rows_to_maps_with_column_policy(
        spreadsheet.rows(),
        |row| looks_like_header(HeaderText::Cells(row)),
        &CREDIT_COLUMNS,
        &TRANSACTION_REF_COLUMNS,
    );
    post_process_raw_bills(
        "cib_credit",
        &maps.iter().filter_map(raw_cib_credit).collect::<Vec<_>>(),
    )
}

/// 信用卡表格的必需列签名，缺失任一列就不按本来源解析。
const CREDIT_COLUMNS: [&str; 5] = ["交易日期", "记账日期", "交易金额", "交易摘要", "尾号4位"];
const TRANSACTION_REF_COLUMNS: [&str; 1] = ["交易流水号"];

/// 信用卡账单专有标记：兴业信用卡历史账单流水导出会带这两句之一。
fn contains_credit_marker(text: &str) -> bool {
    text.contains("兴业银行信用卡") || text.contains("信用卡历史账单")
}

/// 粗略探测兴业银行信用卡表头；必需列的精确性和唯一性由读取器校验。
fn looks_like_header(header: HeaderText<'_>) -> bool {
    header.contains_all(&CREDIT_COLUMNS)
}

/// 将兴业银行信用卡行映射为 RawBill；信用卡账单只有交易金额一列，负数为退款收入。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_cib_credit(row: &RowMap) -> Option<RawBill> {
    let date = normalize_compact_datetime(&get(row, &["交易日期"]));
    if date.is_empty() || is_header_text(&date) {
        return None;
    }
    let signed_amount = normalize_amount_text(&get(row, &["交易金额"]));
    if signed_amount == Money::ZERO {
        return None;
    }
    let (transaction_type, amount) = if signed_amount.is_negative() {
        ("收入", signed_amount.checked_abs().unwrap_or(Money::ZERO))
    } else {
        ("支出", signed_amount)
    };
    let tail = get(row, &["尾号4位"]);
    Some(RawBill {
        trade_time: date,
        transaction_type: transaction_type.to_string(),
        counterparty: get(row, &["交易对方", "商户名称"]),
        description: get(row, &["交易摘要"]),
        amount: amount.to_yuan_string(),
        remark: if tail.is_empty() {
            String::new()
        } else {
            format!("尾号{tail}")
        },
        transaction_id: get(row, &TRANSACTION_REF_COLUMNS),
        original_category: get(row, &["交易类型"]),
        channel: "兴业银行信用卡".to_string(),
        ..Default::default()
    })
}
