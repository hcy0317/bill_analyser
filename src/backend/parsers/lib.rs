// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

mod dedicated;
mod money_serde;
mod normalization;
mod pdf;
mod post_process;
mod spreadsheet;
mod tags;
mod types;

pub use dedicated::{
    blocked_statement_import, detect_dedicated_import_bytes, find_dedicated_parser_info,
    parse_dedicated_import_bytes, parse_dedicated_import_bytes_with_decision,
    parse_dedicated_import_bytes_with_decision_and_pdf_password, parser_registry,
    parser_source_label, DedicatedParseResult, DedicatedParseSelectionResult,
    DedicatedParserCandidate, DedicatedParserDecision, StatementImportBlock,
};
pub use normalization::{normalize_amount_text, normalize_transaction_type};
pub use pdf::{
    prepare_pdf_document, PdfValidationError, PdfValidationErrorKind, PreparedPdfDocument,
};
pub use post_process::{aggregate_description, post_process_raw_bills};

pub use spreadsheet::{
    parse_html_spreadsheet_preview_rows, parse_spreadsheet_preview_rows, parse_spreadsheet_rows,
    validate_dedicated_spreadsheet_payload, validate_spreadsheet_payload, SpreadsheetPreviewRows,
    SpreadsheetValidationError, SpreadsheetValidationErrorKind, MAX_SPREADSHEET_TOTAL_CELL_BYTES,
};
pub use tags::{
    build_parser_tags, normalize_parser_tags, normalize_parser_tags_text,
    normalize_parser_tags_value, resolve_parser_tags, serialize_parser_tags,
};
pub use types::{NativeProductRemark, NativeProductSource, ParserInfo, RawBill, StandardBill};
