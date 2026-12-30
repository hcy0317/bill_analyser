// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use crate::{post_process_raw_bills, RawBill, StandardBill};

use super::common::{get, is_header_text, RowMap};
use super::types::DedicatedParserInput;
use super::wallet_text::WalletSource;

/// 解析 QQ 钱包导出文件；QQ 钱包账单目前只提供 CSV/TXT 导出。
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
        "csv" | "txt" => parse_csv(input.filename(), input.legacy_text()),
        _ => Vec::new(),
    }
}

/// 解析 QQ 钱包 CSV/TXT 内容；QQ 账单表头与微信高度相似，因此只认 QQ 专有标记或 QQ 文件名。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_csv(filename: &str, text: &str) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_csv",
        "business operation entered"
    );
    let filename_hint = filename.to_ascii_lowercase().contains("qq");
    let Some(rows) = WalletSource::Qq.csv_records(text, filename_hint) else {
        return Vec::new();
    };
    post_process_raw_bills("qq", &rows.iter().filter_map(raw_qq).collect::<Vec<_>>())
}

/// 将 QQ 钱包表格行映射为 RawBill，保留商品、交易单号、商户单号和原始类型。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_qq(row: &RowMap) -> Option<RawBill> {
    let date = get(row, &["交易时间"]);
    if date.is_empty() || is_header_text(&date) || date.contains("总计") {
        return None;
    }
    // 「中性交易」「不计收支」不是家庭账簿的收支口径，直接跳过，不能默认成支出。
    let transaction_type = match get(row, &["收/支", "收支类型"]).trim() {
        "收入" => "收入".to_string(),
        "支出" => "支出".to_string(),
        _ => return None,
    };
    Some(RawBill {
        trade_time: date,
        transaction_type,
        counterparty: get(row, &["交易对方"]),
        goods: get(row, &["商品"]),
        amount: get(row, &["金额（元）", "金额(元)", "金额"]),
        payment_method: get(row, &["支付方式"]),
        status: get(row, &["当前状态"]),
        transaction_id: get(row, WalletSource::Qq.transaction_ref_columns()),
        merchant_id: get(row, &["商户单号"]),
        remark: get(row, &["备注"]),
        original_category: get(row, &["交易类型"]),
        ..Default::default()
    })
}
