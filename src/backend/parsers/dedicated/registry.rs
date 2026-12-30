use std::borrow::Cow;

use crate::ParserInfo;

use super::{
    abc, alipay, boc, boc_credit, bocom_credit, ccb, ccb_credit, cib, cib_credit, cmb_debit, cmbc,
    icbc, jd_finance, meituan, psbc_credit, qq, spdb_credit,
    types::{DedicatedParseOutcome, DedicatedParser},
    wechat,
};

// One declaration produces the existing public metadata slice and the private dispatch table.
// Both views retain registry order; the handler points at its exact public metadata row.
macro_rules! parser_catalog {
    ($(($source:ident, $info:expr $(, $observed:ident)?)),+ $(,)?) => {
        #[allow(non_camel_case_types)]
        enum CatalogIndex { $($source),+ }

        static METADATA: &[ParserInfo] = &[$($info),+];
        pub(super) const AUTO_PARSERS: &[DedicatedParser] = &[$(
            DedicatedParser {
                info: &METADATA[CatalogIndex::$source as usize],
                parse: parser_catalog!(@callback $source $(, $observed)?),
            },
        )+];
    };
    (@callback $source:ident) => {
        |input| DedicatedParseOutcome::from_bills($source::parse(input))
    };
    (@callback $source:ident, observed) => { $source::parse };
}

parser_catalog! {
    (wechat, ParserInfo {
        id: "wechat",
        name: "微信支付",
        source_label: "微信",
        class_name: "WeChatParser",
        channel_tag: "wallet",
        supported_extensions: &[".csv", ".xlsx", ".txt", ".xls"],
    }),
    (alipay, ParserInfo {
        id: "alipay",
        name: "支付宝",
        source_label: "支付宝",
        class_name: "AlipayParser",
        channel_tag: "wallet",
        supported_extensions: &[".csv", ".txt"],
    }),
    (icbc, ParserInfo {
        id: "icbc",
        name: "工商银行",
        source_label: "工商银行",
        class_name: "ICBCParser",
        channel_tag: "bank",
        supported_extensions: &[".csv", ".xlsx", ".xls", ".pdf", ".txt"],
    }),
    (cmbc, ParserInfo {
        id: "cmbc",
        name: "民生银行",
        source_label: "民生银行",
        class_name: "CMBCParser",
        channel_tag: "bank",
        supported_extensions: &[".csv", ".xlsx", ".xls", ".pdf", ".txt"],
    }),
    (abc, ParserInfo {
        id: "abc",
        name: "农业银行",
        source_label: "农业银行",
        class_name: "ABCParser",
        channel_tag: "bank",
        supported_extensions: &[".csv", ".xlsx", ".xls", ".pdf", ".txt"],
    }),
    (ccb, ParserInfo {
        id: "ccb",
        name: "建设银行",
        source_label: "建设银行",
        class_name: "CCBParser",
        channel_tag: "bank",
        supported_extensions: &[".xlsx", ".xls"],
    }),
    (qq, ParserInfo {
        id: "qq",
        name: "QQ钱包",
        source_label: "QQ钱包",
        class_name: "QQParser",
        channel_tag: "wallet",
        supported_extensions: &[".csv", ".txt"],
    }),
    (cib, ParserInfo {
        id: "cib",
        name: "兴业银行",
        source_label: "兴业银行",
        class_name: "CIBParser",
        channel_tag: "bank",
        supported_extensions: &[".csv", ".xlsx", ".xls", ".txt"],
    }),
    (cib_credit, ParserInfo {
        id: "cib_credit",
        name: "兴业银行信用卡",
        source_label: "兴业银行信用卡",
        class_name: "CIBCreditParser",
        channel_tag: "credit_card",
        supported_extensions: &[".csv", ".xlsx", ".xls", ".txt"],
    }),
    (jd_finance, ParserInfo {
        id: jd_finance::PARSER_ID,
        name: "京东金融",
        source_label: "京东金融",
        class_name: "JdFinanceParser",
        channel_tag: "wallet",
        supported_extensions: &[".csv"],
    }),
    (boc, ParserInfo {
        id: boc::PARSER_ID,
        name: "中国银行",
        source_label: "中国银行",
        class_name: "BocParser",
        channel_tag: "bank",
        supported_extensions: &[".csv"],
    }),
    (ccb_credit, ParserInfo {
        id: ccb_credit::PARSER_ID,
        name: "建设银行信用卡",
        source_label: "建设银行信用卡",
        class_name: "CcbCreditParser",
        channel_tag: "credit_card",
        supported_extensions: &[".pdf"],
    }, observed),
    (psbc_credit, ParserInfo {
        id: psbc_credit::PARSER_ID,
        name: "邮储银行信用卡",
        source_label: "邮储银行信用卡",
        class_name: "PsbcCreditParser",
        channel_tag: "credit_card",
        supported_extensions: &[".pdf"],
    }, observed),
    (spdb_credit, ParserInfo {
        id: spdb_credit::PARSER_ID,
        name: "浦发银行信用卡",
        source_label: "浦发银行信用卡",
        class_name: "SpdbCreditParser",
        channel_tag: "credit_card",
        supported_extensions: &[".pdf"],
    }, observed),
    (boc_credit, ParserInfo {
        id: boc_credit::PARSER_ID,
        name: "中国银行信用卡",
        source_label: "中国银行信用卡",
        class_name: "BocCreditParser",
        channel_tag: "credit_card",
        supported_extensions: &[".csv"],
    }, observed),
    (bocom_credit, ParserInfo {
        id: bocom_credit::PARSER_ID,
        name: "交通银行信用卡",
        source_label: "交通银行信用卡",
        class_name: "BocomCreditParser",
        channel_tag: "credit_card",
        supported_extensions: &[".html", ".eml"],
    }, observed),
    (cmb_debit, ParserInfo {
        id: cmb_debit::PARSER_ID,
        name: "招商银行",
        source_label: "招商银行",
        class_name: "CmbDebitParser",
        channel_tag: "bank",
        supported_extensions: &[".pdf"],
    }),
    (meituan, ParserInfo {
        id: meituan::PARSER_ID,
        name: "美团",
        source_label: "美团",
        class_name: "MeituanParser",
        channel_tag: "wallet",
        supported_extensions: &[".csv"],
    }, observed),
}

/// Metadata for the registered dedicated parsers, in dispatch order.
#[tracing::instrument(level = "debug", skip_all)]
pub fn parser_registry() -> &'static [ParserInfo] {
    METADATA
}

/// Return registry metadata for an exact dedicated parser ID.
///
/// This does not trim, fold case, or accept display names. A match establishes
/// registry membership, not that a file was matched by this parser.
pub fn find_dedicated_parser_info(parser_id: &str) -> Option<&'static ParserInfo> {
    find_dedicated_parser(parser_id).map(|parser| parser.info)
}

pub(crate) fn source_channel_tag(parser_id: &str) -> Option<&'static str> {
    find_dedicated_parser_info(parser_id).map(|info| info.channel_tag)
}

/// Preserve labels for generic and unknown import sources as well as dedicated ones.
#[tracing::instrument(level = "debug", skip_all)]
pub fn parser_source_label(parser_id: &str) -> Cow<'static, str> {
    let normalized = parser_id.trim().to_lowercase();
    match normalized.as_str() {
        "" => Cow::Borrowed(""),
        "generic" => Cow::Borrowed("通用来源"),
        id => find_dedicated_parser_info(id).map_or_else(
            || Cow::Owned(id.to_owned()),
            |info| Cow::Borrowed(info.source_label),
        ),
    }
}

/// Return the registered dispatch entry for an exact dedicated parser ID.
pub(super) fn find_dedicated_parser(parser_id: &str) -> Option<&'static DedicatedParser> {
    AUTO_PARSERS
        .iter()
        .find(|parser| parser.info.id == parser_id)
}

#[cfg(test)]
mod tests {
    use super::source_channel_tag;
    use crate::{find_dedicated_parser_info, parser_registry, parser_source_label};

    #[test]
    fn dedicated_parser_metadata_requires_exact_ids_but_display_keeps_normalization() {
        for info in parser_registry() {
            let found = find_dedicated_parser_info(info.id).expect("registered parser ID");
            assert!(
                std::ptr::eq(found, info),
                "wrong metadata row for {}",
                info.id
            );
            assert_eq!(source_channel_tag(info.id), Some(info.channel_tag));
            assert_eq!(parser_source_label(info.id), info.source_label);

            let uppercase = info.id.to_ascii_uppercase();
            let padded = format!(" \t{}\n", info.id);
            for non_id in [
                uppercase.as_str(),
                padded.as_str(),
                info.name,
                info.source_label,
            ] {
                assert!(find_dedicated_parser_info(non_id).is_none(), "{non_id:?}");
                assert_eq!(source_channel_tag(non_id), None, "{non_id:?}");
            }
            assert_eq!(parser_source_label(&uppercase), info.source_label);
            assert_eq!(parser_source_label(&padded), info.source_label);
        }

        for (input, label) in [
            ("", ""),
            (" \t\n", ""),
            ("auto", "auto"),
            ("generic", "通用来源"),
            (" \tGeNeRiC\n", "通用来源"),
            (" \tWeChAt\n", "微信"),
            (" QQ钱包 ", "qq钱包"),
            (" Unregistered ", "unregistered"),
        ] {
            assert!(find_dedicated_parser_info(input).is_none(), "{input:?}");
            assert_eq!(parser_source_label(input), label, "{input:?}");
        }
    }
}
