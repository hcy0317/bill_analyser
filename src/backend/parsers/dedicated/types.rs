use std::{borrow::Cow, path::Path, sync::OnceLock};

use serde::Serialize;

use crate::{
    pdf::PreparedPdfDocument, post_process::post_process_complete_statement,
    spreadsheet::PreparedSpreadsheet, ParserInfo, RawBill, StandardBill,
};

/// dedicated parser 成功解析后的结果，保留 parser id、标准账单和选择决策证据。
#[derive(Debug, Clone, PartialEq)]
pub struct DedicatedParseResult {
    pub parser_id: String,
    pub bills: Vec<StandardBill>,
    pub delimiter: Option<char>,
    pub decision: DedicatedParserDecision,
}

/// dedicated parser 的完整选择输出，API 可同时读取三态决策和命中的解析结果。
#[derive(Debug, Clone, PartialEq)]
pub struct DedicatedParseSelectionResult {
    pub decision: DedicatedParserDecision,
    pub parsed: Option<DedicatedParseResult>,
}

/// dedicated parser 选择决策，描述 requested/auto 场景下的 matched、no_match 或 conflict 状态。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DedicatedParserDecision {
    pub requested_parser: String,
    pub status: String,
    pub selected_parser_id: Option<String>,
    pub candidates: Vec<DedicatedParserCandidate>,
    pub conflict_group: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub reason: String,
}

impl DedicatedParserDecision {
    /// 返回面向 API 消费方的稳定错误码，展示文案不得作为分支条件。
    pub fn error_code(&self) -> Option<&str> {
        self.error_code.as_deref()
    }
}

/// dedicated parser 候选证据，供冲突解释和导入预览定位来源识别依据。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DedicatedParserCandidate {
    pub parser_id: String,
    pub parser_label: String,
    pub confidence: f64,
    pub parsed_count: usize,
    pub evidence: Vec<String>,
}

/// 单个来源 parser 的内部注册项，保持 parser id 与解析函数绑定。
pub(super) struct DedicatedParser {
    pub(super) info: &'static ParserInfo,
    pub(super) parse: for<'a> fn(&DedicatedParserInput<'a>) -> DedicatedParseOutcome,
}

/// A provider may recognize a statement without inventing a transaction.
#[derive(Debug, PartialEq)]
pub(super) enum DedicatedParseOutcome {
    NoMatch,
    Bills(Vec<StandardBill>),
    RecognizedEmpty(RecognizedEmptySource),
}

impl DedicatedParseOutcome {
    pub(super) fn from_bills(bills: Vec<StandardBill>) -> Self {
        if bills.is_empty() {
            Self::NoMatch
        } else {
            Self::Bills(bills)
        }
    }

    /// Finalizes a fully validated statement. Returns `None` if normalization drops any raw row.
    pub(super) fn from_strict_statement(
        parser_id: &str,
        raws: &[RawBill],
        verified_empty: Option<RecognizedEmptySource>,
    ) -> Option<Self> {
        if raws.is_empty() {
            return Some(verified_empty.map_or(Self::NoMatch, Self::RecognizedEmpty));
        }

        post_process_complete_statement(parser_id, raws).map(Self::from_bills)
    }
}

/// Tracks whether all observed one-sided repayments were verified.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum RepaymentEvidence {
    #[default]
    None,
    Verified,
    Insufficient,
}

impl RepaymentEvidence {
    pub(super) fn observe(&mut self, verified: bool) {
        if !verified {
            *self = Self::Insufficient;
        } else if matches!(self, Self::None) {
            *self = Self::Verified;
        }
    }

    pub(super) fn is_verified(&self) -> bool {
        matches!(self, Self::Verified)
    }
}

/// Credit-statement sources with verified one-sided repayments but no importable rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RecognizedEmptySource {
    Psbc,
    Bocom,
    Boc,
    Spdb,
    Ccb,
    Meituan,
}

impl RecognizedEmptySource {
    pub(super) fn evidence(self) -> &'static str {
        match self {
            Self::Psbc => "psbc_repayment_only",
            Self::Bocom => "bocom_repayment_only",
            Self::Boc => "boc_repayment_only",
            Self::Spdb => "spdb_repayment_only",
            Self::Ccb => "ccb_repayment_only",
            Self::Meituan => "meituan_repayment_only",
        }
    }

    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Bocom => "交通银行信用卡账单仅含已核验还款，没有可导入的交易",
            Self::Psbc => "邮储信用卡对账单仅含已核验还款，没有可导入的交易",
            Self::Boc => "中国银行信用卡账单仅含已核验还款，没有可导入的交易",
            Self::Spdb => "浦发银行信用卡账单仅含已核验还款，没有可导入的交易",
            Self::Ccb => "建设银行信用卡账单仅含已核验还款，没有可导入的交易",
            Self::Meituan => "美团账单仅含已核验月付还款，没有可导入的交易",
        }
    }
}

/// 原始上传文件名及专用解析派发使用的后缀。
pub(super) struct DedicatedFilename<'a> {
    raw: &'a str,
    suffix: String,
}

impl<'a> From<&'a str> for DedicatedFilename<'a> {
    fn from(raw: &'a str) -> Self {
        let suffix = Path::new(raw)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        Self { raw, suffix }
    }
}

impl DedicatedFilename<'_> {
    pub(super) fn raw(&self) -> &str {
        self.raw
    }

    pub(super) fn suffix(&self) -> &str {
        &self.suffix
    }
}

/// 单次 dedicated 选择流程共享的只读 parser 输入。
pub(super) struct DedicatedParserInput<'a> {
    filename: DedicatedFilename<'a>,
    bytes: &'a [u8],
    legacy_text: OnceLock<Cow<'a, str>>,
    spreadsheet: Option<&'a PreparedSpreadsheet>,
    pdf: Option<&'a PreparedPdfDocument>,
}

impl<'a> DedicatedParserInput<'a> {
    pub(super) fn new(
        filename: impl Into<DedicatedFilename<'a>>,
        bytes: &'a [u8],
        spreadsheet: Option<&'a PreparedSpreadsheet>,
        pdf: Option<&'a PreparedPdfDocument>,
    ) -> Self {
        Self {
            filename: filename.into(),
            bytes,
            legacy_text: OnceLock::new(),
            spreadsheet,
            pdf,
        }
    }

    pub(super) fn filename(&self) -> &str {
        self.filename.raw()
    }

    pub(super) fn suffix(&self) -> &str {
        self.filename.suffix()
    }

    pub(super) fn bytes(&self) -> &[u8] {
        self.bytes
    }

    pub(super) fn legacy_text(&self) -> &str {
        self.legacy_text
            .get_or_init(|| super::common::decode_text(self.bytes))
    }

    pub(super) fn spreadsheet(&self) -> Option<&PreparedSpreadsheet> {
        self.spreadsheet
    }

    pub(super) fn pdf_document(&self) -> Option<&PreparedPdfDocument> {
        self.pdf
    }
}

/// 已命中的 dedicated parser 结果，选择阶段用它同时携带候选证据和账单。
pub(super) struct DedicatedParserMatch {
    pub(super) candidate: DedicatedParserCandidate,
    pub(super) bills: Vec<StandardBill>,
    pub(super) empty_source: Option<RecognizedEmptySource>,
}

/// dedicated parser 选择流程的内部聚合结果，保留最终决策和 exactly-one 命中的账单。
pub(super) struct DedicatedParserSelection {
    pub(super) decision: DedicatedParserDecision,
    pub(super) selected: Option<DedicatedParserMatch>,
}

#[cfg(test)]
mod tests {
    use super::{
        DedicatedParseOutcome, DedicatedParserInput, RecognizedEmptySource, RepaymentEvidence,
    };
    use crate::RawBill;
    use std::borrow::Cow;

    #[test]
    fn legacy_text_is_lazy_and_cached_per_input() {
        let utf8 = DedicatedParserInput::new("sample.csv", b"\xef\xbb\xbfhello\r\n", None, None);
        // GB18030 four-byte sequence for U+10000.
        let gb18030 = DedicatedParserInput::new("sample.csv", b"\x90\x30\x81\x30\r\n", None, None);
        assert!(utf8.legacy_text.get().is_none());
        assert!(gb18030.legacy_text.get().is_none());

        let first = utf8.legacy_text();
        assert_eq!(first, "hello\r\n");
        assert!(std::ptr::eq(first, utf8.legacy_text()));
        assert!(matches!(utf8.legacy_text.get(), Some(Cow::Borrowed(_))));
        assert_eq!(first.as_ptr(), utf8.bytes()[3..].as_ptr());
        assert!(gb18030.legacy_text.get().is_none());

        let second = gb18030.legacy_text();
        assert_eq!(second, "\u{10000}\r\n");
        assert!(std::ptr::eq(second, gb18030.legacy_text()));
        assert!(matches!(gb18030.legacy_text.get(), Some(Cow::Owned(_))));
        assert!(!std::ptr::eq(first, second));
        assert_eq!(utf8.legacy_text(), "hello\r\n");
    }

    #[test]
    fn strict_statement_outcome_requires_every_raw_row_to_survive() {
        let parser_id = "boc_credit";
        let source = RecognizedEmptySource::Boc;
        let evidence = Some(source);
        assert_eq!(
            DedicatedParseOutcome::from_strict_statement(parser_id, &[], evidence),
            Some(DedicatedParseOutcome::RecognizedEmpty(source))
        );
        assert_eq!(
            DedicatedParseOutcome::from_strict_statement(parser_id, &[], None),
            Some(DedicatedParseOutcome::NoMatch)
        );

        let valid = RawBill {
            date: "2042-03-20".to_owned(),
            amount: "12.34".to_owned(),
            transaction_type: "支出".to_owned(),
            ..Default::default()
        };
        let Some(DedicatedParseOutcome::Bills(bills)) =
            DedicatedParseOutcome::from_strict_statement(
                parser_id,
                std::slice::from_ref(&valid),
                evidence,
            )
        else {
            panic!("standardized bills must take precedence over empty evidence");
        };
        assert_eq!(bills.len(), 1);
        assert_eq!(bills[0].amount.to_cents(), -1234);
        assert_eq!(bills[0].source_account_id, parser_id);

        let zero_amount = RawBill {
            amount: "0.00".to_owned(),
            ..valid.clone()
        };
        let partial = [valid, zero_amount];
        assert_eq!(
            DedicatedParseOutcome::from_strict_statement(parser_id, &partial, evidence),
            None
        );
    }

    #[test]
    fn repayment_evidence_state_table() {
        let cases: [(&[bool], RepaymentEvidence); 6] = [
            (&[], RepaymentEvidence::None),
            (&[true], RepaymentEvidence::Verified),
            (&[true, true], RepaymentEvidence::Verified),
            (&[true, false], RepaymentEvidence::Insufficient),
            (&[false, true], RepaymentEvidence::Insufficient),
            (&[false, true, true], RepaymentEvidence::Insufficient),
        ];

        for (observations, expected) in cases {
            let mut evidence = RepaymentEvidence::default();
            for &verified in observations {
                evidence.observe(verified);
            }
            assert_eq!(evidence, expected, "observations: {observations:?}");
            assert_eq!(
                evidence.is_verified(),
                matches!(expected, RepaymentEvidence::Verified),
                "observations: {observations:?}"
            );
        }
    }
}
