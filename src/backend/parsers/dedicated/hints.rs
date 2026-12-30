use crate::spreadsheet::looks_like_html_spreadsheet;

use super::{common, types::DedicatedFilename};

/// 优先根据文件名、其次根据轻量内容探针返回优先尝试的 parser ID，不缩小候选范围。
pub(super) fn auto_parser_hint(
    filename: &DedicatedFilename<'_>,
    bytes: &[u8],
) -> Option<&'static str> {
    let normalized = filename.raw().trim().to_ascii_lowercase();
    if normalized.contains("微信") || normalized.contains("wechat") {
        Some("wechat")
    } else if normalized.contains("qq钱包") || normalized.contains("qq") {
        Some("qq")
    } else if normalized.contains("支付宝") || normalized.contains("alipay") {
        Some("alipay")
    } else if normalized.contains("工商银行") || normalized.contains("icbc") {
        Some("icbc")
    } else if normalized.contains("民生银行") || normalized.contains("cmbc") {
        Some("cmbc")
    } else if normalized.contains("农业银行") || normalized.contains("abc") {
        Some("abc")
    } else if normalized.contains("建设银行") || normalized.contains("ccb") {
        Some("ccb")
    } else if (normalized.contains("兴业银行") || normalized.contains("cib"))
        && normalized.contains("信用卡")
    {
        Some("cib_credit")
    } else if normalized.contains("兴业银行") || normalized.contains("cib") {
        Some("cib")
    } else if normalized.starts_with("detail") && normalized.ends_with(".xlsx") {
        Some("abc")
    } else if normalized.starts_with("交易明细_") && normalized.ends_with(".xls") {
        Some("ccb")
    } else {
        auto_parser_id_from_content(filename.suffix(), bytes)
    }
}

/// 从文件内容前缀中提取来源 hint，只读取有限字节以保持自动检测的轻量性。
fn auto_parser_id_from_content(suffix: &str, bytes: &[u8]) -> Option<&'static str> {
    if !matches!(suffix, "csv" | "txt" | "xls") && !looks_like_html_spreadsheet(bytes) {
        return None;
    }
    let probe_len = bytes.len().min(128 * 1024);
    let probe = common::decode_text(&bytes[..probe_len]);
    if probe.contains("微信支付") || probe.contains("微信零钱") {
        Some("wechat")
    } else if probe.contains("QQ钱包") {
        Some("qq")
    } else if probe.contains("支付宝") || probe.contains("Alipay") {
        Some("alipay")
    } else if probe.contains("中国民生银行") || probe.contains("民生银行") || probe.contains("CMBC")
    {
        Some("cmbc")
    } else if probe.contains("中国工商银行") || probe.contains("工商银行") || probe.contains("ICBC")
    {
        Some("icbc")
    } else if probe.contains("农业银行") || probe.contains("农业银⾏") {
        Some("abc")
    } else if probe.contains("建设银行") || probe.contains("China Construction Bank") {
        Some("ccb")
    } else if probe.contains("兴业银行信用卡") || probe.contains("信用卡历史账单") {
        Some("cib_credit")
    } else if probe.contains("兴业银行") || probe.contains("CIB") {
        Some("cib")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    fn auto_parser_hint(filename: &str, bytes: &[u8]) -> Option<&'static str> {
        super::auto_parser_hint(&filename.into(), bytes)
    }

    #[test]
    fn auto_parser_hint_uses_lightweight_content_hints() {
        assert_eq!(
            auto_parser_hint(
                "账号6226192003866332交易明细.xls",
                b"<html>\xd6\xd0\xb9\xfa\xc3\xf1\xc9\xfa\xd2\xf8\xd0\xd0</html>"
            ),
            Some("cmbc")
        );
        assert_eq!(
            auto_parser_hint("unknown.csv", "交易时间,交易金额\n微信支付,1.00".as_bytes()),
            Some("wechat")
        );
        assert_eq!(
            auto_parser_hint(
                "unknown.csv",
                "QQ钱包账单明细\n交易时间,金额（元）".as_bytes()
            ),
            Some("qq")
        );
        assert_eq!(
            auto_parser_hint(
                "unknown.csv",
                "兴业银行交易明细\n交易时间,记账日,支出,收入".as_bytes()
            ),
            Some("cib")
        );
        assert_eq!(
            auto_parser_hint("unknown.csv", "兴业银行信用卡历史账单交易流水".as_bytes()),
            Some("cib_credit")
        );
    }

    #[test]
    fn auto_parser_hint_requires_an_html_prefix_for_other_suffixes() {
        let filename = "unknown.bin";
        assert_eq!(
            auto_parser_hint(filename, b"\xef\xbb\xbf \r\n\t<HtMl>ICBC</HtMl>"),
            Some("icbc")
        );
        assert_eq!(
            auto_parser_hint(filename, b"plain text <HtMl>ICBC</HtMl>"),
            None
        );
    }

    #[test]
    fn auto_parser_hint_uses_known_bank_export_filename_hints() {
        assert_eq!(auto_parser_hint("detail20250825.xlsx", b""), Some("abc"));
        assert_eq!(
            auto_parser_hint("交易明细_9316_20230827_20250827.xls", b""),
            Some("ccb")
        );
        assert_eq!(auto_parser_hint("QQ钱包账单.csv", b""), Some("qq"));
        assert_eq!(
            auto_parser_hint("兴业银行交易明细202601.csv", b""),
            Some("cib")
        );
        assert_eq!(
            auto_parser_hint("兴业银行信用卡账单202601.xls", b""),
            Some("cib_credit")
        );
    }

    #[test]
    fn auto_parser_hint_prefers_filename_and_can_be_absent() {
        let wechat = "交易时间,交易金额\n微信支付,1.00".as_bytes();
        assert_eq!(auto_parser_hint(" ABC.csv ", wechat), Some("abc"));
        assert_eq!(auto_parser_hint("unknown.csv", b""), None);
    }
}
