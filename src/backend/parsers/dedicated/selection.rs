use crate::{
    pdf::prepare_pdf_document_with_header, spreadsheet::prepare_dedicated_spreadsheet_payload,
    PdfValidationErrorKind, SpreadsheetValidationErrorKind,
};

use super::{
    evidence::parser_evidence,
    hints::auto_parser_hint,
    registry::{find_dedicated_parser, AUTO_PARSERS},
    types::{
        DedicatedFilename, DedicatedParseOutcome, DedicatedParseResult,
        DedicatedParseSelectionResult, DedicatedParser, DedicatedParserCandidate,
        DedicatedParserDecision, DedicatedParserInput, DedicatedParserMatch,
        DedicatedParserSelection,
    },
};

/// 只返回 dedicated parser 选择决策，用于上传前的来源识别和冲突解释。
#[tracing::instrument(level = "debug", skip_all)]
pub fn detect_dedicated_import_bytes(
    filename: &str,
    bytes: &[u8],
    requested_parser: &str,
) -> DedicatedParserDecision {
    select_dedicated_import_bytes(filename, bytes, requested_parser, None).decision
}

/// 解析指定上传文件并在 exactly-one dedicated parser 命中时返回标准账单。
#[tracing::instrument(level = "debug", skip_all)]
pub fn parse_dedicated_import_bytes(
    filename: &str,
    bytes: &[u8],
    requested_parser: &str,
) -> Option<DedicatedParseResult> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_dedicated_import_bytes",
        "business operation entered"
    );
    parse_dedicated_import_bytes_with_decision(filename, bytes, requested_parser).parsed
}

/// 解析 dedicated parser 并同时返回选择决策，供 API 暴露 matched/no_match/conflict 证据。
#[tracing::instrument(level = "debug", skip_all)]
pub fn parse_dedicated_import_bytes_with_decision(
    filename: &str,
    bytes: &[u8],
    requested_parser: &str,
) -> DedicatedParseSelectionResult {
    parse_dedicated_import_bytes_with_decision_and_pdf_password(
        filename,
        bytes,
        requested_parser,
        None,
    )
}

/// 解析 dedicated parser 并同时返回选择决策；PDF 支持传入打开口令。
#[tracing::instrument(level = "debug", skip_all)]
pub fn parse_dedicated_import_bytes_with_decision_and_pdf_password(
    filename: &str,
    bytes: &[u8],
    requested_parser: &str,
    pdf_password: Option<&str>,
) -> DedicatedParseSelectionResult {
    let selection = select_dedicated_import_bytes(filename, bytes, requested_parser, pdf_password);
    let decision = selection.decision;
    let parsed = selection.selected.map(|selected| DedicatedParseResult {
        parser_id: selected.candidate.parser_id,
        bills: selected.bills,
        delimiter: None,
        decision: decision.clone(),
    });
    DedicatedParseSelectionResult { decision, parsed }
}

/// 执行 requested/auto dedicated parser 选择流程，并保留未命中或冲突的结构化证据。
#[tracing::instrument(level = "debug", skip_all)]
fn select_dedicated_import_bytes(
    filename: &str,
    bytes: &[u8],
    requested_parser: &str,
    pdf_password: Option<&str>,
) -> DedicatedParserSelection {
    let requested = requested_parser.trim().to_ascii_lowercase();
    if let Some(block) = super::blocked_statement_import(bytes) {
        return DedicatedParserSelection {
            decision: no_match_decision_with_code(requested, block.message(), Some(block.code())),
            selected: None,
        };
    }
    if matches!(
        requested.as_str(),
        "generic" | "csv" | "xlsx" | "xls" | "txt"
    ) {
        return DedicatedParserSelection {
            decision: no_match_decision(
                requested,
                "Requested parser is generic or column-mapped and is not a dedicated parser",
            ),
            selected: None,
        };
    }

    let filename = DedicatedFilename::from(filename);
    let prepared_spreadsheet = if matches!(filename.suffix(), "xls" | "xlsx") {
        match prepare_dedicated_spreadsheet_payload(bytes) {
            Ok(prepared) => Some(prepared),
            Err(error) => {
                return DedicatedParserSelection {
                    decision: no_match_decision_with_code(
                        requested,
                        error.message(),
                        Some(spreadsheet_error_code(error.kind())),
                    ),
                    selected: None,
                };
            }
        }
    } else {
        None
    };
    let prepared_pdf = if filename.suffix() == "pdf" {
        match prepare_pdf_document_with_header(bytes, pdf_password, Some(super::icbc::pdf_header)) {
            Ok(prepared) => Some(prepared),
            Err(error) => {
                return DedicatedParserSelection {
                    decision: no_match_decision_with_code(
                        requested,
                        error.message(),
                        Some(pdf_error_code(error.kind())),
                    ),
                    selected: None,
                };
            }
        }
    } else {
        None
    };
    let auto = requested.is_empty() || requested == "auto";
    let hint = if auto {
        auto_parser_hint(&filename, bytes).and_then(find_dedicated_parser)
    } else {
        None
    };
    let input = DedicatedParserInput::new(
        filename,
        bytes,
        prepared_spreadsheet.as_ref(),
        prepared_pdf.as_ref(),
    );

    let matches = if auto {
        // Try the hint first, but still check the rest of the registry for conflicts.
        hint.into_iter()
            .chain(
                AUTO_PARSERS
                    .iter()
                    .filter(|parser| hint.is_none_or(|hint| hint.info.id != parser.info.id)),
            )
            .filter_map(|parser| parse_with_parser(parser, &input))
            .collect()
    } else if let Some(parser) = find_dedicated_parser(&requested) {
        parse_with_parser(parser, &input)
            .into_iter()
            .collect::<Vec<_>>()
    } else {
        return DedicatedParserSelection {
            decision: no_match_decision(requested, "Requested parser is not registered"),
            selected: None,
        };
    };

    dedicated_selection_from_matches(requested, matches)
}

/// 候选必须有标准账单，或携带来源专用校验产生的明确零行证据。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_with_parser(
    parser: &DedicatedParser,
    input: &DedicatedParserInput<'_>,
) -> Option<DedicatedParserMatch> {
    if !parser
        .info
        .supported_extensions
        .iter()
        .any(|extension| extension.strip_prefix('.') == Some(input.suffix()))
    {
        return None;
    }
    let (bills, empty_source) = match (parser.parse)(input) {
        DedicatedParseOutcome::NoMatch => return None,
        DedicatedParseOutcome::Bills(bills) => (bills, None),
        DedicatedParseOutcome::RecognizedEmpty(source) => (Vec::new(), Some(source)),
    };
    let mut evidence = parser_evidence(parser.info, &bills);
    if let Some(source) = empty_source {
        evidence.push(source.evidence().to_owned());
    }
    Some(DedicatedParserMatch {
        candidate: DedicatedParserCandidate {
            parser_id: parser.info.id.to_string(),
            parser_label: parser.info.source_label.to_string(),
            confidence: 1.0,
            parsed_count: bills.len(),
            evidence,
        },
        bills,
        empty_source,
    })
}

/// 将候选解析结果收敛成 exactly-one/no_match/conflict 三态决策。
fn dedicated_selection_from_matches(
    requested: String,
    mut matches: Vec<DedicatedParserMatch>,
) -> DedicatedParserSelection {
    match matches.len() {
        0 => DedicatedParserSelection {
            decision: no_match_decision(
                requested,
                "No dedicated Rust parser matched the uploaded file",
            ),
            selected: None,
        },
        1 => {
            let selected = matches.remove(0);
            DedicatedParserSelection {
                decision: DedicatedParserDecision {
                    requested_parser: requested,
                    status: "matched".to_string(),
                    selected_parser_id: Some(selected.candidate.parser_id.clone()),
                    candidates: vec![selected.candidate.clone()],
                    conflict_group: Vec::new(),
                    error_code: None,
                    reason: selected
                        .empty_source
                        .map_or(
                            "Exactly one dedicated Rust parser matched the uploaded file",
                            |source| source.reason(),
                        )
                        .to_owned(),
                },
                selected: Some(selected),
            }
        }
        _ => {
            let candidates = matches
                .into_iter()
                .map(|candidate_match| candidate_match.candidate)
                .collect::<Vec<_>>();
            DedicatedParserSelection {
                decision: DedicatedParserDecision {
                    requested_parser: requested,
                    status: "conflict".to_string(),
                    selected_parser_id: None,
                    conflict_group: candidates
                        .iter()
                        .map(|candidate| candidate.parser_id.clone())
                        .collect(),
                    candidates,
                    error_code: None,
                    reason: "Multiple dedicated Rust parsers matched the uploaded file".to_string(),
                },
                selected: None,
            }
        }
    }
}

/// 构造未命中决策，保持 API 暴露的 no_match 字段结构一致。
fn no_match_decision(requested_parser: String, reason: &str) -> DedicatedParserDecision {
    no_match_decision_with_code(requested_parser, reason, None)
}

fn no_match_decision_with_code(
    requested_parser: String,
    reason: &str,
    error_code: Option<&str>,
) -> DedicatedParserDecision {
    DedicatedParserDecision {
        requested_parser,
        status: "no_match".to_string(),
        selected_parser_id: None,
        candidates: Vec::new(),
        conflict_group: Vec::new(),
        error_code: error_code.map(str::to_string),
        reason: reason.to_string(),
    }
}

fn spreadsheet_error_code(kind: SpreadsheetValidationErrorKind) -> &'static str {
    match kind {
        SpreadsheetValidationErrorKind::TooLarge => "spreadsheet_too_large",
        SpreadsheetValidationErrorKind::Invalid => "invalid_spreadsheet",
    }
}

/// PDF 校验失败的稳定错误码，口令错误与结构异常必须能被前端区分。
fn pdf_error_code(kind: PdfValidationErrorKind) -> &'static str {
    match kind {
        PdfValidationErrorKind::Encrypted => "pdf_password_required",
        PdfValidationErrorKind::TooLarge => "pdf_too_large",
        PdfValidationErrorKind::Invalid => "invalid_pdf",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{test_password_protected_pdf, test_plain_pdf};
    use crate::spreadsheet::MAX_SPREADSHEET_INPUT_BYTES;

    #[test]
    fn reports_undecodable_pdf_bytes_with_a_stable_error_code() {
        let decision = detect_dedicated_import_bytes("statement.pdf", b"not a pdf", "auto");

        assert_eq!(decision.error_code(), Some("invalid_pdf"));
    }

    #[test]
    fn reports_missing_pdf_password_and_accepts_the_supplied_one() {
        let bytes = test_password_protected_pdf("fixture-pass");

        let locked = parse_dedicated_import_bytes_with_decision_and_pdf_password(
            "statement.pdf",
            &bytes,
            "auto",
            None,
        );
        assert_eq!(
            locked.decision.error_code(),
            Some("pdf_password_required"),
            "an encrypted PDF without a password must be reported, not silently ignored"
        );

        let unlocked = parse_dedicated_import_bytes_with_decision_and_pdf_password(
            "statement.pdf",
            &bytes,
            "auto",
            Some("fixture-pass"),
        );
        assert_eq!(unlocked.decision.error_code(), None);
    }

    #[test]
    fn reports_pdf_over_budget_and_prepares_plain_pdf() {
        let oversized = vec![b'%'; MAX_SPREADSHEET_INPUT_BYTES + 1];
        let decision = detect_dedicated_import_bytes("huge.pdf", &oversized, "auto");
        assert_eq!(decision.error_code(), Some("pdf_too_large"));

        let decision = detect_dedicated_import_bytes("plain.pdf", &test_plain_pdf(), "auto");
        assert_eq!(decision.error_code(), None);
    }
}
