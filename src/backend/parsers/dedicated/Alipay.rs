// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use crate::{post_process_raw_bills, NativeProductSource, RawBill, StandardBill};

use super::common::{get, RowMap};
use super::types::DedicatedParserInput;
use super::wallet_text::WalletSource;

/// 解析支付宝导出文件，只接受 CSV/TXT 来源并返回标准化后的账单。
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
        _ => Vec::new(),
    }
}

/// 解析支付宝 CSV/TXT 内容，先用文件前缀探测支付宝标记再读取业务表头。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_csv(text: &str) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_csv",
        "business operation entered"
    );
    let Some(rows) = WalletSource::Alipay.csv_records(text, false) else {
        return Vec::new();
    };
    post_process_raw_bills(
        "alipay",
        &rows.iter().filter_map(raw_alipay).collect::<Vec<_>>(),
    )
}

/// 将支付宝行映射为 RawBill，保留对方、订单号、状态和原始分类等来源字段。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_alipay(row: &RowMap) -> Option<RawBill> {
    let date = get(row, &["交易时间", "交易创建时间"]);
    if date.is_empty() || date.contains('共') {
        return None;
    }
    // 保留来源类型；中性流水仍交给既有标准化与后续匹配，不在来源边界丢行。
    let transaction_type = get(row, &["收/支"]);
    Some(RawBill {
        trade_time: date,
        transaction_type,
        counterparty: get(row, &["交易对方", "对方"]),
        opponent_account: get(row, &["对方账号"]),
        description: get(row, &["商品说明", "商品名称"]),
        native_product_source: Some(NativeProductSource::Description),
        amount: get(row, &["金额", "金额(元)", "金额（元）"]),
        payment_method: get(row, &["收/付款方式"]),
        status: get(row, &["交易状态"]),
        transaction_id: get(row, WalletSource::Alipay.transaction_ref_columns()),
        merchant_id: get(row, &["商家订单号"]),
        remark: get(row, &["备注"]),
        original_category: get(row, &["交易分类"]),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 老版归档导出：GBK 编码、抬头与分隔行、17 列表头（金额（元）用全角括号）、字段以 tab+逗号混排。
    fn legacy_export_bytes() -> Vec<u8> {
        let text = concat!(
            "支付宝交易记录明细查询\r\n",
            "账号:[synthetic-user@example.test]\r\n",
            "起始日期:[2013-01-01 00:00:00]    终止日期:[2014-01-01 00:00:00]\r\n",
            "---------------------------------交易记录明细列表------------------------------------\r\n",
            "交易号                  ,商家订单号               ,交易创建时间              ,付款时间                ,最近修改时间              ,交易来源地     ,类型              ,交易对方            ,商品名称                ,金额（元）   ,收/支     ,交易状态    ,服务费（元）   ,成功退款（元）  ,备注                  ,资金状态     ,\r\n",
            "2013090400000000000000000001\t,208800000000000020130904000001\t,2013-09-04 15:48:11 ,2013-09-04 15:48:20 ,2013-09-04 15:48:20 ,支付宝网站     ,即时到账交易          ,测试收款方             ,付款-synthetic           ,50.00   ,支出      ,交易成功    ,0.00     ,0.00     ,                    ,已支出      ,\r\n",
            "2013090400000000000000000002\t,                     \t,2013-09-04 13:22:46 ,2013-09-04 13:23:56 ,2013-09-04 13:23:56 ,支付宝网站     ,即时到账交易          ,测试账户             ,充值-普通充值             ,50.00   ,不计收支    ,交易成功    ,0.00     ,0.00     ,                    ,资金转移     ,\r\n",
            "待支出:0笔\r\n",
            "导出时间:[2026-10-09 12:07:11]    用户:测试用户\r\n",
        );
        encoding_rs::GBK.encode(text).0.into_owned()
    }

    #[test]
    fn parses_legacy_archive_export_with_full_width_amount_header() {
        let bytes = legacy_export_bytes();
        let input = DedicatedParserInput::new("legacy.csv", &bytes, None, None);
        let bills = parse(&input);
        assert_eq!(
            bills.len(),
            2,
            "summary lines are excluded but neutral transactions are preserved"
        );

        let expense = &bills[0];
        assert_eq!(expense.date, "2013-09-04 15:48:11");
        assert_eq!(expense.transaction_type, "支出");
        assert_eq!(expense.amount.to_cents(), -5000);
        assert_eq!(expense.counterparty, "测试收款方");
        assert_eq!(expense.transaction_id, "2013090400000000000000000001");
        assert_eq!(expense.merchant_id, "208800000000000020130904000001");
        assert!(
            expense.description.contains("付款-synthetic"),
            "{}",
            expense.description
        );
    }

    /// 新旧导出均保留中性交易，统一标准化并保留原始类型供后续匹配。
    #[test]
    fn preserves_neutral_rows_in_current_export_shape_too() {
        let csv = concat!(
            "支付宝交易记录明细查询\n",
            "交易时间,交易分类,交易对方,对方账号,商品说明,收/支,金额,收/付款方式,交易状态,交易订单号,商家订单号,备注\n",
            "2026-01-15 07:00:00,投资理财,支付宝（中国）网络技术有限公司,/,余额宝收益,收入,0.22,余额宝,交易成功,20260115390000000001,,pytest\n",
            "2026-02-09 11:52:47,信用借还,支付宝（中国）网络技术有限公司,/,自动还款-花呗,不计收支,813.22,跨行支付,交易成功,20260209220000000001,,pytest\n",
            "2026-01-15 08:30:00,商户消费,测试早餐店,test@example.com,早餐套餐,支出,15.00,余额,交易成功,20260115220000000001,ALI-PYTEST-0001,\n",
        );
        let bills = parse_csv(csv);
        assert_eq!(bills.len(), 3, "neutral row must survive before staging");
        assert_eq!(bills[0].transaction_type, "收入");
        assert_eq!(bills[1].original_type, "不计收支");
        assert_eq!(bills[1].amount.to_cents(), 81322);
        assert_eq!(bills[2].transaction_type, "支出");
        assert_eq!(bills[2].amount.to_cents(), -1500);
    }

    #[test]
    fn preserves_csv_text_origins_until_description_aggregation() {
        const ANCHOR: &str = "R110-SYNTHETIC-ANCHOR";
        const TX_ID: &str = "R110-SYNTHETIC-TXN";
        let variants = [(ANCHOR, "", ""), ("", ANCHOR, ""), ("", "", ANCHOR)];
        let [product_only, counterparty_only, remark_only] =
            variants.map(|(description, counterparty, remark)| {
                let csv = format!(
                    concat!(
                        "支付宝交易记录明细查询\n",
                        "交易时间,交易分类,交易对方,对方账号,商品说明,收/支,金额,收/付款方式,交易状态,交易订单号,商家订单号,备注\n",
                        "2026-01-02 03:04:05,商户消费,{},/,{},支出,12.34,余额,交易成功,{},,{}\n",
                    ),
                    counterparty, description, TX_ID, remark,
                );
                let rows = WalletSource::Alipay.csv_records(&csv, false)
                    .expect("recognized Alipay CSV");
                let [row] = rows.as_slice() else {
                    panic!("expected one CSV row");
                };
                let raw = raw_alipay(row).expect("valid Alipay row");
                assert_eq!(
                    (raw.description.as_str(), raw.counterparty.as_str(), raw.remark.as_str()),
                    (description, counterparty, remark),
                );

                let [bill]: [StandardBill; 1] = parse_csv(&csv).try_into().expect("one standard bill");
                assert_eq!(bill.amount.to_cents(), -1234);
                assert_eq!(bill.transaction_type, "支出");
                assert_eq!(bill.original_type, "支出");
                assert_eq!(bill.status, "交易成功");
                assert_eq!(bill.transaction_id, TX_ID);
                bill
            });

        assert_eq!(
            product_only.description,
            format!("{ANCHOR} | 余额 | 商户消费 | 支出")
        );
        assert_eq!(
            product_only.observed_native_product_remark,
            crate::NativeProductRemark::from_fields(ANCHOR, "")
        );
        assert_eq!(
            remark_only.observed_native_product_remark,
            crate::NativeProductRemark::from_fields("", ANCHOR)
        );
        assert_eq!(counterparty_only.observed_native_product_remark, None);
        assert_ne!(product_only, remark_only);
        assert_eq!(
            serde_json::to_vec(&product_only).unwrap(),
            serde_json::to_vec(&remark_only).unwrap()
        );
        assert_eq!(counterparty_only.description, product_only.description);
        assert_eq!(counterparty_only.counterparty, ANCHOR);
        assert!(product_only.counterparty.is_empty());
    }
}
