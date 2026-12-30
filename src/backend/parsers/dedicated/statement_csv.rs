use std::sync::LazyLock;

use csv::{ReaderBuilder, Trim};
use regex::bytes::Regex;

// The CSV reader is permissive about malformed quotes; validate record syntax first.
// Require comma-delimited records without blank lines.
static CSV_SYNTAX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?-u:\A(?:(?:[^,"\r\n\x00]*|"(?:[^"\x00]|"")*")(?:,(?:[^,"\r\n\x00]*|"(?:[^"\x00]|"")*"))+(?:\r?\n|\z))+\z)"#)
        .expect("valid BOC CSV syntax regex")
});

/// Check record syntax without imposing a text encoding.
pub(super) fn has_strict_csv_syntax(table: &[u8]) -> bool {
    CSV_SYNTAX.is_match(table)
}

/// Validate CSV syntax and the full ordered schema before reading rows.
pub(super) fn strict_statement_csv<'a>(
    table: &'a str,
    columns: &[&str],
) -> Option<csv::Reader<&'a [u8]>> {
    if !has_strict_csv_syntax(table.as_bytes()) {
        return None;
    }
    let mut reader = ReaderBuilder::new()
        .trim(Trim::All)
        .from_reader(table.as_bytes());
    if !reader.headers().ok()?.iter().eq(columns.iter().copied()) {
        return None;
    }
    Some(reader)
}

#[cfg(test)]
mod tests {
    use super::{has_strict_csv_syntax, strict_statement_csv};

    #[test]
    fn statement_csv_byte_syntax() {
        let cases: &[(&str, &[u8], bool)] = &[
            ("LF", b"left,right\nx,y\n", true),
            ("CRLF", b"left,right\r\nx,y\r\n", true),
            ("quoted comma", b"left,right\n\"x,y\",z", true),
            ("escaped quote", b"left,right\n\"x\"\"y\",z\n", true),
            ("embedded newline", b"left,right\n\"x\ny\",z\n", true),
            (
                "non-UTF-8 bytes",
                b"left,right\n\xD6\xD0,\"\x81\x40\"\n",
                true,
            ),
            ("blank row", b"left,right\n\nx,y\n", false),
            ("unclosed quote", b"left,right\n\"x,y\n", false),
            ("text after quote", b"left,right\n\"x\"y,z\n", false),
            ("unquoted NUL", b"left,right\nx\0,y\n", false),
            ("quoted NUL", b"left,right\n\"x\0\",y\n", false),
        ];
        for &(case, table, expected) in cases {
            assert_eq!(has_strict_csv_syntax(table), expected, "{case}");
        }
    }

    #[test]
    fn statement_csv_requires_the_full_ordered_header_after_trimming() {
        let columns = ["left", "right"];
        let mut reader = strict_statement_csv(" left , right \n x , y \n", &columns).unwrap();
        let row = reader.records().next().unwrap().unwrap();
        assert!(row.iter().eq(["x", "y"]));

        for table in ["right,left\nx,y\n", "left,right,extra\nx,y,z\n"] {
            assert!(has_strict_csv_syntax(table.as_bytes()));
            assert!(strict_statement_csv(table, &columns).is_none(), "{table:?}");
        }
    }
}
