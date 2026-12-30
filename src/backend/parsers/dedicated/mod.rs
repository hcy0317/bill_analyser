// 中文导读：dedicated parser 门面，负责聚合来源解析器、自动检测和选择结果类型。
// 维护重点：本文件只保留模块边界和公开导出，具体检测、证据和选择逻辑下沉到功能子文件。
// 不变式：每个上传文件仍必须且只能命中一个 dedicated parser，冲突和未命中只返回决策证据。

mod amount;
mod bank_text;
mod common;
mod evidence;
mod hints;
mod registry;
mod selection;
mod statement_csv;
mod types;
mod wallet_text;

#[path = "ABC.rs"]
mod abc;
#[path = "Alipay.rs"]
mod alipay;
#[path = "Boc.rs"]
mod boc;
#[path = "BocCredit.rs"]
mod boc_credit;
#[path = "BocomCredit.rs"]
mod bocom_credit;
#[path = "CCB.rs"]
mod ccb;
#[path = "CcbCredit.rs"]
mod ccb_credit;
#[path = "CIB.rs"]
mod cib;
#[path = "CIBCredit.rs"]
mod cib_credit;
#[path = "CmbDebit.rs"]
mod cmb_debit;
#[path = "CMBC.rs"]
mod cmbc;
#[path = "ICBC.rs"]
mod icbc;
#[path = "JdFinance.rs"]
mod jd_finance;
#[path = "Meituan.rs"]
mod meituan;
#[path = "PsbcCredit.rs"]
mod psbc_credit;
#[path = "QQ.rs"]
mod qq;
#[path = "SpdbCredit.rs"]
mod spdb_credit;
#[path = "WeChat.rs"]
mod wechat;

pub(crate) use registry::source_channel_tag;
pub use registry::{find_dedicated_parser_info, parser_registry, parser_source_label};
pub use selection::{
    detect_dedicated_import_bytes, parse_dedicated_import_bytes,
    parse_dedicated_import_bytes_with_decision,
    parse_dedicated_import_bytes_with_decision_and_pdf_password,
};
pub use types::{
    DedicatedParseResult, DedicatedParseSelectionResult, DedicatedParserCandidate,
    DedicatedParserDecision,
};

/// Known statement formats must never fall through to a lossy generic mapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementImportBlock {
    UnsupportedCurrency,
}

impl StatementImportBlock {
    pub const fn code(self) -> &'static str {
        match self {
            Self::UnsupportedCurrency => "statement_unsupported_currency",
        }
    }

    pub const fn message(self) -> &'static str {
        match self {
            Self::UnsupportedCurrency => {
                "账单含不支持或未标明的结算币种，无法导入。请提供已明确人民币结算额的账单。"
            }
        }
    }
}

pub fn blocked_statement_import(bytes: &[u8]) -> Option<StatementImportBlock> {
    (boc_credit::has_unsupported_currency(bytes) || meituan::has_unsupported_currency(bytes))
        .then_some(StatementImportBlock::UnsupportedCurrency)
}
