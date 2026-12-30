use std::{borrow::Cow, sync::LazyLock};

use encoding_rs::{GB18030, GBK};
use regex::Regex;

use super::{
    SpreadsheetPreviewRows, SpreadsheetValidationError, MAX_SPREADSHEET_CELLS,
    MAX_SPREADSHEET_CELL_BYTES, MAX_SPREADSHEET_COLUMNS, MAX_SPREADSHEET_ROWS,
    MAX_SPREADSHEET_TOTAL_CELL_BYTES, SPREADSHEET_PREVIEW_SAMPLE_ROWS,
};

static ROW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<tr[^>]*>(.*?)</tr>").expect("valid HTML row regex"));
static CELL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<t[dh][^>]*>(.*?)</t[dh]>").expect("valid HTML cell regex"));
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<[^>]+>").expect("valid HTML tag regex"));

pub(super) fn parse_preview_rows(
    bytes: &[u8],
) -> Result<SpreadsheetPreviewRows, SpreadsheetValidationError> {
    parse_rows(bytes, SPREADSHEET_PREVIEW_SAMPLE_ROWS)
}

pub(super) fn parse_rows(
    bytes: &[u8],
    materialized_row_limit: usize,
) -> Result<SpreadsheetPreviewRows, SpreadsheetValidationError> {
    let text = decode(bytes)?;
    let mut sample = Vec::new();
    let mut total_rows = 0usize;
    let mut total_cells = 0usize;
    let mut total_cell_bytes = 0usize;

    for row_capture in ROW.captures_iter(text.trim_start_matches('\u{feff}')) {
        let body = row_capture
            .get(1)
            .map(|value| value.as_str())
            .unwrap_or_default();
        let materialize = sample.len() < materialized_row_limit;
        let mut row = Vec::new();
        let mut nonempty = false;
        for (column, cell_capture) in CELL.captures_iter(body).enumerate() {
            if column >= MAX_SPREADSHEET_COLUMNS {
                return Err(shape_limit());
            }
            let raw = cell_capture
                .get(1)
                .map(|value| value.as_str())
                .unwrap_or_default();
            let untagged = TAG.replace_all(raw, "");
            let value = clean_cell(&untagged);
            if value.len() > MAX_SPREADSHEET_CELL_BYTES {
                return Err(SpreadsheetValidationError::too_large(
                    "Import preview worksheet contains an oversized cell",
                ));
            }
            total_cells = total_cells.checked_add(1).ok_or_else(cell_limit)?;
            if total_cells > MAX_SPREADSHEET_CELLS {
                return Err(cell_limit());
            }
            total_cell_bytes = total_cell_bytes
                .checked_add(value.len())
                .ok_or_else(byte_limit)?;
            if total_cell_bytes > MAX_SPREADSHEET_TOTAL_CELL_BYTES {
                return Err(byte_limit());
            }
            nonempty |= !value.is_empty();
            if materialize {
                row.push(value.into_owned());
            }
        }
        if !nonempty {
            continue;
        }
        total_rows = total_rows.checked_add(1).ok_or_else(shape_limit)?;
        if total_rows > MAX_SPREADSHEET_ROWS {
            return Err(shape_limit());
        }
        if materialize {
            sample.push(row);
        }
    }

    if total_rows == 0 {
        return Err(SpreadsheetValidationError::invalid(
            "Import preview worksheet contains no rows",
        ));
    }
    Ok(SpreadsheetPreviewRows {
        rows: sample,
        total_rows,
    })
}

fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, SpreadsheetValidationError> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(Cow::Borrowed(text));
    }
    let (text, _, had_errors) = GB18030.decode(bytes);
    if !had_errors {
        return Ok(text);
    }
    let (text, _, had_errors) = GBK.decode(bytes);
    if had_errors {
        return Err(invalid());
    }
    Ok(text)
}

fn clean_cell(value: &str) -> Cow<'_, str> {
    let mut value = Cow::Borrowed(value);
    if value.contains('&') {
        // 解码顺序影响 &amp;lt; 等嵌套实体，须与原有逐次替换一致。
        for (entity, text) in [
            ("&nbsp;", " "),
            ("&amp;", "&"),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&#13;", " "),
        ] {
            if value.contains(entity) {
                value = Cow::Owned(value.replace(entity, text));
            }
        }
    }
    if !value.contains(char::is_whitespace) {
        return value;
    }
    let mut cleaned = String::with_capacity(value.len());
    for word in value.split_whitespace() {
        if !cleaned.is_empty() {
            cleaned.push(' ');
        }
        cleaned.push_str(word);
    }
    Cow::Owned(cleaned)
}

fn invalid() -> SpreadsheetValidationError {
    SpreadsheetValidationError::invalid("Import preview spreadsheet content is invalid")
}

fn shape_limit() -> SpreadsheetValidationError {
    SpreadsheetValidationError::too_large(
        "Import preview worksheet exceeds the row or column limit",
    )
}

fn cell_limit() -> SpreadsheetValidationError {
    SpreadsheetValidationError::too_large("Import preview worksheet exceeds the cell limit")
}

fn byte_limit() -> SpreadsheetValidationError {
    SpreadsheetValidationError::too_large("Import preview worksheet exceeds the byte limit")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_bounded_html_and_returns_preview_rows() {
        let preview = parse_preview_rows(
            b"<table><tr><th>Date</th><th>Amount</th></tr><tr><td>2026-01-01</td><td>1.00</td></tr></table>",
        )
        .expect("bounded HTML spreadsheet");
        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.rows[1], ["2026-01-01", "1.00"]);
    }

    #[test]
    fn sampling_keeps_entity_order_and_still_checks_every_omitted_cell() {
        let first = "\u{feff}<TABLE><TR><TD><b>甲</b>\u{3000} 乙</TD><TD>&amp;lt;&amp;nbsp;&amp;#13;末</TD></TR>";
        let html = format!("{first}<tr><td>&nbsp;</td></tr><tr><td>tail</td></tr></table>");
        let preview = parse_rows(html.as_bytes(), 1).unwrap();
        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.rows, [vec!["甲 乙", "<&nbsp; 末"]]);
        for cells in [
            format!("<td>{}</td>", "x".repeat(MAX_SPREADSHEET_CELL_BYTES + 1)),
            "<td></td>".repeat(MAX_SPREADSHEET_COLUMNS + 1),
        ] {
            let html = format!("{first}<tr>{cells}</tr></table>");
            assert_eq!(
                parse_rows(html.as_bytes(), 1).unwrap_err().kind(),
                crate::SpreadsheetValidationErrorKind::TooLarge
            );
        }
    }

    #[test]
    fn rejects_empty_oversized_cell_and_wide_html() {
        let error = parse_preview_rows(b"<table></table>").expect_err("empty HTML");
        assert_eq!(error.kind(), crate::SpreadsheetValidationErrorKind::Invalid);

        let large = format!(
            "<table><tr><td>{}</td></tr></table>",
            "x".repeat(MAX_SPREADSHEET_CELL_BYTES + 1)
        );
        assert_eq!(
            parse_preview_rows(large.as_bytes()).unwrap_err().kind(),
            crate::SpreadsheetValidationErrorKind::TooLarge
        );

        let cells = "<td>x</td>".repeat(MAX_SPREADSHEET_COLUMNS + 1);
        let wide = format!("<table><tr>{cells}</tr></table>");
        assert_eq!(
            parse_preview_rows(wide.as_bytes()).unwrap_err().kind(),
            crate::SpreadsheetValidationErrorKind::TooLarge
        );
    }

    #[test]
    fn decodes_legacy_chinese_and_normalizes_html_entities() {
        let html = "<table><tr><td>  建设&nbsp;银行 &amp; 测试&#13;完成 </td></tr></table>";
        let (encoded, _, had_errors) = GBK.encode(html);
        assert!(!had_errors);
        let preview = parse_preview_rows(&encoded).expect("GBK HTML spreadsheet");
        assert_eq!(preview.rows[0], ["建设 银行 & 测试 完成"]);
        assert!(decode(&[0x81]).is_err());
        assert_eq!(clean_cell("&lt;b&gt;  one\n two &gt;"), "<b> one two >");
    }

    #[test]
    fn ignores_empty_rows_and_enforces_total_row_limit() {
        let html = "<table><tr><td> </td></tr><tr><td>x</td></tr></table>";
        let preview = parse_preview_rows(html.as_bytes()).unwrap();
        assert_eq!(preview.total_rows, 1);
        assert_eq!(preview.rows, [vec!["x".to_string()]]);

        let rows = "<tr><td>x</td></tr>".repeat(MAX_SPREADSHEET_ROWS + 1);
        assert_eq!(
            parse_preview_rows(rows.as_bytes()).unwrap_err().kind(),
            crate::SpreadsheetValidationErrorKind::TooLarge
        );
    }
}
