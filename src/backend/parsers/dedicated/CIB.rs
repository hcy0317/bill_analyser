// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use bill_analyser_core::Money;

use crate::{post_process_raw_bills, RawBill, StandardBill};

use super::common::{
    absolute_amount, get, is_header_text, legacy_probed_csv_records, normalize_compact_datetime,
    rows_to_maps_with_column_policy, HeaderText, RowMap,
};
use super::types::DedicatedParserInput;

/// 解析兴业银行借记卡交易明细，按扩展名分派 CSV/TXT 或 Excel/HTML 表格分支。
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

/// 解析兴业银行借记卡 CSV/TXT 内容，用银行标记或完整借记卡列签名确认来源。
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
        contains_cib_marker,
        &CIB_COLUMNS,
        &[],
    ) else {
        return Vec::new();
    };
    post_process_raw_bills("cib", &rows.iter().filter_map(raw_cib).collect::<Vec<_>>())
}

/// 粗略探测兴业银行借记卡表头；必需列的精确性和唯一性由读取器校验。
fn looks_like_header(header: HeaderText<'_>) -> bool {
    header.contains_all(&CIB_COLUMNS)
}

/// 解析兴业银行借记卡 Excel/HTML 表格，从具备完整借记卡列签名的单行定位表头。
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
        &CIB_COLUMNS,
        &[],
    );
    post_process_raw_bills("cib", &maps.iter().filter_map(raw_cib).collect::<Vec<_>>())
}

/// 借记卡明细的必需列签名。
///
/// 这些列必须整体成立：`记账日 + 交易时间 + 支出/收入 + 账户余额` 是多家银行手机银行导出
/// 的公共子集，只按子集判断会让建设银行等其他来源的文件被本 parser 抢走。
const CIB_COLUMNS: [&str; 7] = [
    "交易时间",
    "记账日",
    "支出",
    "收入",
    "账户余额",
    "摘要",
    "交易渠道",
];

/// 判断文本是否带有兴业银行自身的来源标记。
fn contains_cib_marker(text: &str) -> bool {
    text.contains("兴业银行") || text.contains("CIB")
}

/// 将兴业银行借记卡行映射为 RawBill，方向由收入/支出分列决定，两侧都为空的行跳过。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_cib(row: &RowMap) -> Option<RawBill> {
    let trade_time = normalize_compact_datetime(&get(row, &["交易时间"]));
    if trade_time.is_empty() || is_header_text(&trade_time) {
        return None;
    }
    let credit = absolute_amount(&get(row, &["收入"]));
    let debit = absolute_amount(&get(row, &["支出"]));
    let (transaction_type, amount) = if credit != Money::ZERO {
        ("收入", credit)
    } else if debit != Money::ZERO {
        ("支出", debit)
    } else {
        return None;
    };
    Some(RawBill {
        trade_time,
        transaction_type: transaction_type.to_string(),
        counterparty: get(row, &["对方户名", "对方名称"]),
        description: get(row, &["摘要"]),
        summary: get(row, &["用途"]),
        amount: amount.to_yuan_string(),
        payment_method: get(row, &["交易渠道"]),
        opponent_account: get(row, &["对方账号"]),
        remark: get(row, &["备注"]),
        channel: "兴业银行".to_string(),
        ..Default::default()
    })
}
