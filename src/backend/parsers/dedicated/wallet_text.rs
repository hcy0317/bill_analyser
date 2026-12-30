use super::common::{
    clean_cell, csv_records_from_header, detect_delimiter, physical_lines_with_offsets, RowMap,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WalletSource {
    Alipay,
    Wechat,
    Qq,
}

impl WalletSource {
    pub(super) fn transaction_ref_columns(self) -> &'static [&'static str] {
        match self {
            Self::Alipay => &["交易订单号", "交易号"],
            Self::Wechat | Self::Qq => &["交易单号"],
        }
    }

    fn recognizes_header(self, fields: &[String]) -> bool {
        let has = |name: &str| fields.iter().any(|field| field == name);
        match self {
            Self::Alipay => has("收/支") && (has("交易时间") || has("交易创建时间")),
            Self::Wechat => {
                has("交易时间")
                    && ["金额", "金额(元)", "金额（元）"].into_iter().any(has)
                    && ["收/支", "收支类型", "交易类型"].into_iter().any(has)
                    && ["商品", "交易对方", "支付方式"].into_iter().any(has)
            }
            Self::Qq => [
                "交易时间",
                "交易类型",
                "交易对方",
                "收/支",
                "金额（元）",
                "交易单号",
            ]
            .into_iter()
            .all(has),
        }
    }

    fn accepts_without_title(self, fields: &[String], qq_filename_hint: bool) -> bool {
        match self {
            Self::Alipay => false,
            Self::Wechat => ["金额(元)", "交易单号", "商户单号"]
                .into_iter()
                .all(|name| fields.iter().any(|field| field == name)),
            Self::Qq => qq_filename_hint,
        }
    }

    fn from_title(line: &str) -> Option<Self> {
        let first = line.trim_start_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, ',' | ';' | '"' | '\u{feff}' | '-' | '=' | '—')
        });
        if !(first.starts_with("支付宝")
            || first.starts_with("微信支付账单")
            || first.starts_with("QQ钱包")
            || first
                .get(..6)
                .is_some_and(|word| word.eq_ignore_ascii_case("alipay")))
        {
            return None;
        }
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(detect_delimiter(line) as u8)
            .from_reader(line.as_bytes());
        let title = reader
            .headers()
            .ok()?
            .iter()
            .map(|cell| {
                cell.trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\u{feff}'))
            })
            .find(|cell| !cell.is_empty())?;
        let title =
            title.trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '-' | '=' | '—'));
        match title {
            "微信支付账单" | "微信支付账单明细" => Some(Self::Wechat),
            "QQ钱包账单" | "QQ钱包账单明细" => Some(Self::Qq),
            "支付宝交易记录明细查询" | "支付宝交易明细" | "支付宝账单" => {
                Some(Self::Alipay)
            }
            title if title.eq_ignore_ascii_case("alipay交易明细") => Some(Self::Alipay),
            _ => None,
        }
    }

    /// 第一个钱包业务表头结束前言。无钱包表头的文件无需逐行解析前言引号或标题。
    pub(super) fn csv_records(
        self,
        text: &str,
        qq_filename_hint: bool,
    ) -> Option<Vec<RowMap<'static>>> {
        let (header_offset, header_line, fields) =
            physical_lines_with_offsets(text).find_map(|(offset, line)| {
                wallet_header_fields(line).map(|fields| (offset, line, fields))
            })?;
        if !self.recognizes_header(&fields) || !complete_wallet_preamble_line(header_line) {
            return None;
        }
        let mut has_title = false;
        for line in text[..header_offset].lines() {
            if !complete_wallet_preamble_line(line) {
                return None;
            }
            if let Some(title) = WalletSource::from_title(line) {
                if title != self {
                    return None;
                }
                has_title = true;
            }
        }
        let mut preamble = text[..header_offset].lines();
        if preamble.any(|line| matches!(line, "导出信息：" | "\"导出信息：\""))
            && preamble
                .any(|line| line.starts_with("支付宝账户：") || line.starts_with("\"支付宝账户："))
            && csv::Reader::from_reader(header_line.as_bytes())
                .headers()
                .is_ok_and(|row| {
                    (row.len() == 12 || (row.len() == 13 && row.get(12) == Some("")))
                        && row.iter().take(12).eq([
                            "交易时间",
                            "交易分类",
                            "交易对方",
                            "对方账号",
                            "商品说明",
                            "收/支",
                            "金额",
                            "收/付款方式",
                            "交易状态",
                            "交易订单号",
                            "商家订单号",
                            "备注",
                        ])
                })
        {
            if self != WalletSource::Alipay {
                return None;
            }
            has_title = true;
        }
        if !has_title && !self.accepts_without_title(&fields, qq_filename_hint) {
            return None;
        }
        csv_records_from_header(&text[header_offset..], &[], self.transaction_ref_columns())
    }
}

/// 表头未定时分隔符也未定。若任一支持的 CSV 方言把行尾换行读进字段，
/// 这行便不是可靠的记录边界，不能从后续物理行提取钱包证据。
fn complete_wallet_preamble_line(line: &str) -> bool {
    if !line.contains('"') {
        return true;
    }
    let terminated = format!("{line}\n");
    b",\t;".iter().all(|&delimiter| {
        csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .from_reader(terminated.as_bytes())
            .headers()
            .is_ok_and(|fields| !fields.iter().any(|field| field.contains('\n')))
    })
}

fn wallet_header_fields(line: &str) -> Option<Vec<String>> {
    if !(line.contains("交易时间") || line.contains("交易创建时间")) {
        return None;
    }
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(detect_delimiter(line) as u8)
        .from_reader(line.as_bytes());
    let fields: Vec<_> = reader.headers().ok()?.iter().map(clean_cell).collect();
    [WalletSource::Alipay, WalletSource::Wechat, WalletSource::Qq]
        .into_iter()
        .any(|wallet| wallet.recognizes_header(&fields))
        .then_some(fields)
}
