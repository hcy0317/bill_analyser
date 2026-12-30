// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

use bill_analyser_core::{is_bill_calendar_date, parse_bill_datetime, Money};
use encoding_rs::{GB18030, GBK};

use crate::normalize_amount_text;

/// 同一表内的行共享一次表头索引，保留 CSV 记录或直接借用已有表格行。
pub(super) struct RowMap<'a> {
    plan: Rc<ColumnSelectionPlan>,
    cells: RowCells<'a>,
}

enum RowCells<'a> {
    Csv(csv::StringRecord),
    Sheet(&'a [String]),
}

/// 按 UTF-8、GB18030、GBK 顺序解码来源文本，并去除 BOM。
pub(super) fn decode_text(bytes: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Cow::Borrowed(text.trim_start_matches('\u{feff}'));
    }
    let (text, _, had_errors) = GB18030.decode(bytes);
    if !had_errors {
        return trim_decoded_bom(text);
    }
    let (text, _, _) = GBK.decode(bytes);
    trim_decoded_bom(text)
}

fn trim_decoded_bom(text: Cow<'_, str>) -> Cow<'_, str> {
    match text {
        Cow::Borrowed(text) => Cow::Borrowed(text.trim_start_matches('\u{feff}')),
        Cow::Owned(mut text) => {
            let prefix_len = text.len() - text.trim_start_matches('\u{feff}').len();
            if prefix_len != 0 {
                text.drain(..prefix_len);
            }
            Cow::Owned(text)
        }
    }
}

/// 从文本中定位业务表头后解析 CSV/TSV/分号表格，返回清洗后的行映射。
#[tracing::instrument(name = "csv_records_from_text", level = "debug", skip_all)]
pub(super) fn csv_records_from_matching_header(
    text: &str,
    mut header_matcher: impl FnMut(&str) -> bool,
    required_columns: &[&str],
    optional_aliases: &[&str],
) -> Option<Vec<RowMap<'static>>> {
    let (header_offset, _) =
        physical_lines_with_offsets(text).find(|&(_, line)| header_matcher(line))?;
    csv_records_from_header(&text[header_offset..], required_columns, optional_aliases)
}

/// Yield the same physical lines as str::lines, with their original byte offsets.
pub(super) fn physical_lines_with_offsets(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    text.split_inclusive('\n').map(move |physical_line| {
        let start = offset;
        offset += physical_line.len();
        (start, physical_line.lines().next().unwrap_or_default())
    })
}

/// 兼容探测使用前 15 个物理行的合并文本；仅验证首个匹配物理行起读的 CSV 表头。
pub(super) fn legacy_probed_csv_records(
    text: &str,
    row_text_like_header: impl Fn(&str) -> bool,
    has_issuer_marker: impl Fn(&str) -> bool,
    required_columns: &[&str],
    optional_aliases: &[&str],
) -> Option<Vec<RowMap<'static>>> {
    let probe = text.lines().take(15).collect::<Vec<_>>().join("\n");
    if !has_issuer_marker(&probe) && !row_text_like_header(&probe) {
        return None;
    }
    csv_records_from_matching_header(
        text,
        row_text_like_header,
        required_columns,
        optional_aliases,
    )
}

pub(super) fn csv_records_from_header(
    csv_text: &str,
    required_columns: &[&str],
    optional_aliases: &[&str],
) -> Option<Vec<RowMap<'static>>> {
    let header_line = csv_text.lines().next()?;
    let delimiter = detect_delimiter(header_line);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .delimiter(delimiter as u8)
        .from_reader(csv_text.as_bytes());
    let headers = reader.headers().ok()?.clone();
    csv_record_maps(
        &headers,
        reader.records(),
        required_columns,
        optional_aliases,
    )
}

enum EmptyHeaderKeys {
    Keep,
    Skip,
}

struct ColumnSelectionPlan {
    columns: HashMap<String, usize>,
}

impl ColumnSelectionPlan {
    fn from_header<'a>(
        headers: impl Iterator<Item = &'a str>,
        required_columns: &[&str],
        optional_aliases: &[&str],
        empty_keys: EmptyHeaderKeys,
    ) -> Option<Rc<Self>> {
        let mut columns: Vec<_> = headers.map(clean_cell).enumerate().collect();
        let occurrences = |name: &str| {
            columns
                .iter()
                .filter(|(_, key)| key.as_str() == name)
                .take(2)
                .count()
        };
        // Validate the cleaned header before dropping any physical columns.
        if !required_columns.iter().all(|name| occurrences(name) == 1) {
            return None;
        }
        let omit_aliases = optional_aliases.iter().any(|name| occurrences(name) == 2);
        columns.retain(|(_, key)| {
            (matches!(empty_keys, EmptyHeaderKeys::Keep) || !key.is_empty())
                && !(omit_aliases && optional_aliases.contains(&key.as_str()))
        });
        // 按物理顺序写入，普通重名列仍以最后一列为准，包括短行缺失的末列。
        let mut indexes = HashMap::with_capacity(columns.len());
        for (index, key) in columns {
            indexes.insert(key, index);
        }
        Some(Rc::new(Self { columns: indexes }))
    }

    fn map_row<'a>(self: &Rc<Self>, cells: RowCells<'a>) -> RowMap<'a> {
        RowMap {
            plan: Rc::clone(self),
            cells,
        }
    }
}

pub(super) fn csv_record_maps(
    headers: &csv::StringRecord,
    records: impl Iterator<Item = csv::Result<csv::StringRecord>>,
    required_columns: &[&str],
    optional_aliases: &[&str],
) -> Option<Vec<RowMap<'static>>> {
    let plan = ColumnSelectionPlan::from_header(
        headers.iter(),
        required_columns,
        optional_aliases,
        EmptyHeaderKeys::Keep,
    )?;
    Some(
        records
            .filter_map(Result::ok)
            .map(|record| plan.map_row(RowCells::Csv(record)))
            .collect(),
    )
}

/// 根据表头行中常见分隔符出现次数推断 CSV reader 使用的分隔符。
pub(super) fn detect_delimiter(line: &str) -> char {
    [
        (',', line.matches(',').count()),
        ('\t', line.matches('\t').count()),
        (';', line.matches(';').count()),
    ]
    .into_iter()
    .max_by_key(|(_, count)| *count)
    .map(|(delimiter, _)| delimiter)
    .unwrap_or(',')
}

/// 从二维表格中定位业务表头并生成 RowMap，丢弃空表头列。
pub(super) fn rows_to_maps(
    rows: &[Vec<String>],
    header_matcher: impl Fn(&[String]) -> bool,
) -> Vec<RowMap<'_>> {
    rows_to_maps_with_column_policy(rows, header_matcher, &[], &[])
}

/// 仅检查首个匹配表头：必需列须恰好出现一次，可选别名任一重复则省略整组。
/// 省略空表头列，并按原物理列索引映射数据。
#[tracing::instrument(name = "rows_to_maps", level = "debug", skip_all)]
pub(super) fn rows_to_maps_with_column_policy<'a>(
    rows: &'a [Vec<String>],
    header_matcher: impl Fn(&[String]) -> bool,
    required_columns: &[&str],
    optional_aliases: &[&str],
) -> Vec<RowMap<'a>> {
    let Some(header_index) = rows.iter().position(|row| header_matcher(row)) else {
        return Vec::new();
    };
    let Some(plan) = ColumnSelectionPlan::from_header(
        rows[header_index].iter().map(String::as_str),
        required_columns,
        optional_aliases,
        EmptyHeaderKeys::Skip,
    ) else {
        return Vec::new();
    };
    rows.iter()
        .skip(header_index + 1)
        .map(|row| plan.map_row(RowCells::Sheet(row)))
        .collect()
}

/// 按 PDF 横坐标的绝对距离选择列锚点，等距时保留切片中最早的候选。
pub(super) fn nearest_pdf_column(x: f64, anchors: &[f64]) -> Option<(usize, &f64)> {
    anchors
        .iter()
        .enumerate()
        .min_by(|(_, left), (_, right)| (x - **left).abs().total_cmp(&(x - **right).abs()))
}

/// 清洗来源单元格文本，统一去除 BOM、引号、转义 tab 和不间断空格。
pub(super) fn clean_cell(value: &str) -> String {
    cleaned_cell(value).into_owned()
}

fn trim_cell(value: &str) -> &str {
    value.trim_matches(['\u{feff}', '"', '\'']).trim()
}

fn cleaned_cell(value: &str) -> Cow<'_, str> {
    let value = trim_cell(value);
    if !value.contains("\\t") && !value.contains('\u{a0}') {
        return Cow::Borrowed(value);
    }
    Cow::Owned(
        value
            .replace("\\t", " ")
            .replace('\u{a0}', " ")
            .trim()
            .to_owned(),
    )
}

/// 跳过账单文本中的 Unicode 空白字符，原样保留其余字符。
pub(super) fn statement_chars_without_whitespace(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|ch| !ch.is_whitespace())
}

/// 按输入顺序压缩单行 PDF 元数据，仅移除 Unicode 空白并转换全角冒号。
pub(super) fn compact_pdf_metadata(runs: &[crate::pdf::PdfTextRun]) -> String {
    runs.iter()
        .flat_map(|run| statement_chars_without_whitespace(&run.text))
        .map(|ch| if ch == '：' { ':' } else { ch })
        .collect()
}

/// 来源允许以完整标签表示的相邻两列。
#[derive(Clone, Copy)]
pub(super) struct PdfHeaderMerge<'a> {
    pub(super) first: &'a str,
    pub(super) next: &'a str,
    pub(super) label: &'a str,
}

/// 返回页内唯一有效表头的原始行索引和列锚点。
pub(super) fn unique_pdf_header(
    page: &[Vec<crate::pdf::PdfTextRun>],
    columns: &[&str],
    merge: Option<PdfHeaderMerge<'_>>,
) -> Option<(usize, Vec<f64>)> {
    let mut headers = page.iter().enumerate().filter_map(|(index, row)| {
        pdf_header_anchors(row, columns, merge).map(|anchors| (index, anchors))
    });
    let header = headers.next()?;
    if headers.next().is_some() {
        return None;
    }
    Some(header)
}

/// 按列顺序匹配完整 PDF 表头，返回严格递增的锚点。
fn pdf_header_anchors(
    row: &[crate::pdf::PdfTextRun],
    columns: &[&str],
    merge: Option<PdfHeaderMerge<'_>>,
) -> Option<Vec<f64>> {
    let mut runs = row.iter().peekable();
    let mut anchors = Vec::with_capacity(columns.len());
    let mut columns = columns.iter().copied().peekable();
    while let Some(column) = columns.next() {
        let anchor = runs.peek()?.x;
        anchors.push(anchor);
        let merged = merge
            .as_ref()
            .filter(|merge| merge.first == column && columns.peek() == Some(&merge.next))
            .map(|merge| merge.label);
        if consume_pdf_label(&mut runs, column, merged)? == PdfLabelMatch::Merged {
            // 第二列由合并标签表示，只插入锚点，不消费下一段文本。
            let _ = columns.next();
            anchors.push(f64::midpoint(anchor, runs.peek()?.x));
        }
    }
    (runs.next().is_none() && anchors.windows(2).all(|pair| pair[0] < pair[1])).then_some(anchors)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PdfLabelMatch {
    Exact,
    Merged,
}

/// 按 run 累计标签，只跳过 Unicode 空白；空列不消费 run。
/// 仅完整的合并标签可以越过当前列的前缀约束。
fn consume_pdf_label<'a>(
    runs: &mut impl Iterator<Item = &'a crate::pdf::PdfTextRun>,
    column: &str,
    merged: Option<&str>,
) -> Option<PdfLabelMatch> {
    let mut label = String::new();
    while label != column {
        label.extend(statement_chars_without_whitespace(&runs.next()?.text));
        if merged == Some(label.as_str()) {
            return Some(PdfLabelMatch::Merged);
        }
        if !column.starts_with(&label) {
            return None;
        }
    }
    Some(PdfLabelMatch::Exact)
}

/// Matches nonempty literal markers supplied by the source parser without normalization.
/// Text is searched as-is; a spreadsheet row is never joined, so each marker
/// must appear in a single cell, though different markers may use different cells.
#[derive(Clone, Copy)]
pub(super) enum HeaderText<'a> {
    Text(&'a str),
    Cells(&'a [String]),
}

impl HeaderText<'_> {
    pub(super) fn contains(self, needle: &str) -> bool {
        match self {
            Self::Text(text) => text.contains(needle),
            Self::Cells(cells) => cells.iter().any(|cell| cell.contains(needle)),
        }
    }

    pub(super) fn contains_all(self, needles: &[&str]) -> bool {
        needles.iter().all(|&needle| self.contains(needle))
    }
}

/// 判断文本是否同时包含来源 parser 需要的所有关键词。
pub(super) fn contains_all_text(text: &str, needles: &[&str]) -> bool {
    needles.iter().all(|needle| text.contains(needle))
}

/// 按候选表头顺序读取首个非空、非占位来源字段。
pub(super) fn get(row: &RowMap, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| {
            let index = *row.plan.columns.get(*key)?;
            let raw = match &row.cells {
                RowCells::Csv(record) => record.get(index)?,
                RowCells::Sheet(cells) => cells.get(index)?.as_str(),
            };
            // 旧映射和取值各清洗一次。首轮去空白后可能露出引号，仍须再裁一次。
            let cleaned = cleaned_cell(raw);
            let value = trim_cell(&cleaned);
            (!is_empty_placeholder(value)).then(|| value.to_owned())
        })
        .unwrap_or_default()
}

/// 判断来源字段是否是空值占位，避免把 nan/null 写进 RawBill。
fn is_empty_placeholder(value: &str) -> bool {
    let text = value.trim();
    text.is_empty() || matches!(text, "nan" | "NaN" | "None" | "null")
}

/// 把来源金额列归一为整数分绝对值；空值、占位符和 0 都返回 `Money::ZERO`。
///
/// 金额一律走十进制文本到整数分，不在 parser 边界引入 f64 回环。
pub(super) fn absolute_amount(value: &str) -> Money {
    normalize_amount_text(value)
        .checked_abs()
        .unwrap_or(Money::ZERO)
}

/// 判断来源字段是否仍是表头文本，避免多页导出的重复表头行被当成账单。
pub(super) fn is_header_text(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "日期" | "交易日期" | "交易时间" | "记账日" | "记账日期" | "trans date" | "trade date"
    )
}

pub(super) fn has_iso_date_shape(text: &str) -> bool {
    text.len() == 10
        && text.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// 只接受原样的 ASCII `YYYY-MM-DD`，日历有效性沿用 core 校验。
pub(super) fn is_strict_iso_calendar_date(text: &str) -> bool {
    has_iso_date_shape(text) && is_bill_calendar_date(text)
}

/// 仅接受已经符合 core 规范化结果的账单日期时间；不清洗或改写输入。
pub(super) fn is_canonical_statement_datetime(text: &str) -> bool {
    parse_bill_datetime(text).is_some_and(|value| value.normalize() == text)
}

/// 只接受指定字节长度的 ASCII 数字，不清洗输入。
pub(super) fn has_fixed_ascii_digits(text: &str, width: usize) -> bool {
    text.len() == width && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// 将原样的 ASCII `YYYYMMDD` 转为 ISO 日期，日历有效性沿用 core 校验。
pub(super) fn parse_compact_calendar_date(text: &str) -> Option<String> {
    if !has_fixed_ascii_digits(text, 8) {
        return None;
    }
    let iso = format!("{}-{}-{}", &text[..4], &text[4..6], &text[6..]);
    parse_bill_datetime(&iso)?;
    Some(iso)
}

/// 将 `YYYYMMDD` 形式的银行日期压缩值转换为标准日期文本。
pub(super) fn compact_date(date: &str) -> String {
    let text = date.trim();
    if text.len() >= 8 && text.chars().take(8).all(|ch| ch.is_ascii_digit()) {
        let part = &text[..8];
        format!("{}-{}-{}", &part[0..4], &part[4..6], &part[6..8])
    } else {
        text.to_string()
    }
}

/// 将 `HHMMSS` 形式的银行时间压缩值转换为标准时间文本。
pub(super) fn compact_time(time: &str) -> String {
    let text = time.trim();
    if text.len() >= 6 && text.chars().take(6).all(|ch| ch.is_ascii_digit()) {
        let part = &text[..6];
        format!("{}:{}:{}", &part[0..2], &part[2..4], &part[4..6])
    } else {
        text.to_string()
    }
}

/// 归一「20260807 13:14」这类压缩日期时间；已经是标准文本时原样返回。
pub(super) fn normalize_compact_datetime(value: &str) -> String {
    let text = value.trim();
    let (date_part, time_part) = match text.split_once(' ') {
        Some((date, time)) => (date.trim(), time.trim()),
        None => (text, ""),
    };
    let date = compact_date(date_part);
    if time_part.is_empty() {
        date
    } else {
        format!("{date} {time_part}")
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compact_pdf_metadata, consume_pdf_label, has_fixed_ascii_digits, has_iso_date_shape,
        is_canonical_statement_datetime, is_strict_iso_calendar_date, nearest_pdf_column,
        parse_bill_datetime, parse_compact_calendar_date, pdf_header_anchors,
        statement_chars_without_whitespace, unique_pdf_header, HeaderText, PdfHeaderMerge,
        PdfLabelMatch,
    };
    use crate::pdf::test_positioned_document;
    use std::borrow::Cow;

    #[test]
    fn csv_and_sheet_keep_physical_columns_and_clean_selected_values_twice() {
        let header = [
            "",
            "名称",
            " 别名 ",
            "名称",
            "单号",
            " 单号",
            "备用号",
            "描述",
        ];
        let values = [
            [
                "空列",
                "旧名",
                "别名甲",
                " '新名' ",
                "1",
                "2",
                "3",
                " \\t'甲\u{a0}乙'\\t ",
            ],
            [
                "空列",
                "旧名",
                "别名乙",
                " 'null' ",
                "4",
                "5",
                "6",
                " \\t'甲\\t乙'\\t ",
            ],
        ];
        let mut sheet = vec![header.map(str::to_owned).to_vec()];
        sheet.extend(values.map(|row| row.map(str::to_owned).to_vec()));
        sheet.push(vec!["短行".into(), "旧名".into(), "别名丙".into()]);
        let csv = sheet
            .iter()
            .map(|row| row.join(","))
            .collect::<Vec<_>>()
            .join("\n");
        let aliases = &["单号", "备用号"];
        let csv_rows = super::csv_records_from_header(&csv, &["别名"], aliases).unwrap();
        let sheet_rows =
            super::rows_to_maps_with_column_policy(&sheet, |_| true, &["别名"], aliases);
        assert_eq!(super::get(&csv_rows[0], &[""]), "空列");
        assert_eq!(super::get(&sheet_rows[0], &[""]), "");
        for rows in [&csv_rows, &sheet_rows] {
            assert_eq!(rows.len(), 3);
            for (row, name) in rows.iter().zip(["新名", "别名乙", "别名丙"]) {
                assert_eq!(super::get(row, &["名称", "别名"]), name);
                assert_eq!(super::get(row, aliases), "");
            }
            assert_eq!(super::get(&rows[0], &["描述"]), "甲 乙");
            assert_eq!(super::get(&rows[1], &["描述"]), "甲 乙");
            assert_eq!(super::get(&rows[2], &["描述"]), "");
        }
    }

    #[test]
    fn decode_text_borrows_exact_utf8_suffix() {
        for (input, offset, expected) in [
            ("甲\r\n乙\u{feff} ", 0, "甲\r\n乙\u{feff} "),
            ("\u{feff}\u{feff}甲\r\n乙\u{feff} ", 6, "甲\r\n乙\u{feff} "),
            ("\u{feff}\u{feff}", 6, ""),
            ("", 0, ""),
        ] {
            let Cow::Borrowed(decoded) = super::decode_text(input.as_bytes()) else {
                panic!("valid UTF-8 must be borrowed");
            };
            assert_eq!(decoded, expected);
            assert_eq!(decoded.as_ptr(), input[offset..].as_ptr());
        }
    }

    #[test]
    fn decode_text_preserves_legacy_decoding_and_bom_trimming() {
        for (input, expected) in [
            (&b"\xd6\xd0\r\n "[..], "中\r\n "),
            (&b"\x90\x30\x81\x30\r\n"[..], "\u{10000}\r\n"),
            (&b"\xd6\xd0\r\n\x81"[..], "中\r\n\u{fffd}"),
            (&b"\xff\xfe\xff\xfe\xff\xfeA\x00\r\x00\n\x00"[..], "A\r\n"),
        ] {
            let Cow::Owned(decoded) = super::decode_text(input) else {
                panic!("transcoded text must be owned");
            };
            assert_eq!(decoded, expected);
        }
    }

    #[test]
    fn header_text_matches_each_whole_marker_without_joining_cells() {
        let cells = ["alpha".to_owned(), "beta".to_owned()];
        let row = HeaderText::Cells(&cells);
        let text = HeaderText::Text("alpha beta");

        assert!(row.contains_all(&["alpha", "beta"]));
        assert!(!row.contains_all(&["alpha", "alpha beta"]));
        assert!(text.contains_all(&["alpha", "alpha beta"]));
    }

    #[test]
    fn statement_chars_without_whitespace_removes_only_unicode_whitespace() {
        for (text, expected) in [
            ("A B\tC\nD", "ABCD"),
            ("甲\u{00a0}乙\u{3000}丙", "甲乙丙"),
            (
                "Ａ\u{200b}b \u{200d}中\u{feff}",
                "Ａ\u{200b}b\u{200d}中\u{feff}",
            ),
            ("", ""),
        ] {
            assert!(
                statement_chars_without_whitespace(text).eq(expected.chars()),
                "{text:?} should retain exactly {expected:?}"
            );
        }
    }

    #[test]
    fn compact_pdf_metadata_preserves_run_order_and_only_normalizes_whitespace_and_colons() {
        let document = test_positioned_document(vec![vec![vec![
            (30.0, 10.0, "甲\u{00a0}"),
            (20.0, 10.0, ""),
            (10.0, 10.0, "\t乙\u{3000}："),
            (40.0, 10.0, " Ａ，９:尾\u{200b} "),
        ]]]);

        assert_eq!(
            compact_pdf_metadata(&document.positioned_pages()[0][0]),
            "甲乙:Ａ，９:尾\u{200b}"
        );
        assert_eq!(compact_pdf_metadata(&[]), "");
    }

    #[test]
    fn consume_pdf_label_stops_at_match_or_first_invalid_prefix() {
        use PdfLabelMatch::{Exact, Merged};

        for (case, texts, column, merged, expected, remaining) in [
            (
                "split exact stops at the column even with a merged alternative",
                &["甲\u{00a0}", "\t\u{3000}", "乙", "丙丁"][..],
                "甲乙",
                Some("甲乙丙丁"),
                Some(Exact),
                &["丙丁"][..],
            ),
            (
                "one run matches the full merged label",
                &["甲乙\u{3000}丙丁", "下一列"],
                "甲乙",
                Some("甲乙丙丁"),
                Some(Merged),
                &["下一列"],
            ),
            (
                "a split merge can follow a valid column prefix",
                &["甲", "乙丙丁", "下一列"],
                "甲乙",
                Some("甲乙丙丁"),
                Some(Merged),
                &["下一列"],
            ),
            (
                "an overlong prefix of only the merged label fails immediately",
                &["甲", "乙丙", "丁", "下一列"],
                "甲乙",
                Some("甲乙丙丁"),
                None,
                &["丁", "下一列"],
            ),
            (
                "missing run after a valid prefix",
                &["甲"],
                "甲乙",
                None,
                None,
                &[],
            ),
            (
                "no runs for a nonempty column",
                &[],
                "甲乙",
                None,
                None,
                &[],
            ),
            (
                "empty column consumes nothing",
                &["甲"],
                "",
                Some("甲"),
                Some(Exact),
                &["甲"],
            ),
        ] {
            let row = texts.iter().map(|&text| (0.0, 0.0, text)).collect();
            let document = test_positioned_document(vec![vec![row]]);
            let mut runs = document.positioned_pages()[0][0].iter();
            assert_eq!(
                consume_pdf_label(&mut runs, column, merged),
                expected,
                "{case}"
            );
            assert_eq!(
                runs.map(|run| run.text.as_str()).collect::<Vec<_>>(),
                remaining,
                "{case}: remaining runs"
            );
        }
    }

    #[test]
    fn pdf_header_anchors_match_the_whole_row_in_schema_order() {
        const MERGE: PdfHeaderMerge<'_> = PdfHeaderMerge {
            first: "甲乙",
            next: "丙",
            label: "甲乙丙",
        };
        let columns = &["甲乙", "丙", "丁"][..];
        let merged = &[(10.0, "甲"), (14.0, "乙\u{3000}丙"), (30.0, "丁")][..];
        let expected_anchors = Some(&[10.0, 20.0, 30.0][..]);
        for (case, texts, columns, merge, expected) in [
            (
                "exact columns with a merge declared",
                &[(10.0, "甲乙"), (20.0, "丙"), (30.0, "丁")][..],
                columns,
                Some(MERGE),
                expected_anchors,
            ),
            (
                "split heading anchors at its first run",
                &[(10.0, "甲\t"), (14.0, "乙"), (20.0, "丙"), (30.0, "丁")],
                columns,
                None,
                expected_anchors,
            ),
            (
                "merged midpoint",
                merged,
                columns,
                Some(MERGE),
                expected_anchors,
            ),
            ("merge not declared", merged, columns, None, None),
            (
                "merged heading without a following run",
                &[(10.0, "甲乙丙")],
                &["甲乙", "丙"],
                Some(MERGE),
                None,
            ),
            (
                "declared columns are not adjacent",
                &[(10.0, "甲乙丙"), (30.0, "丙")],
                &["甲乙", "丁", "丙"],
                Some(MERGE),
                None,
            ),
            (
                "extra heading",
                &[(10.0, "甲乙"), (20.0, "丙"), (30.0, "丁"), (40.0, "戊")],
                columns,
                None,
                None,
            ),
            (
                "duplicate anchors",
                &[(10.0, "甲乙"), (10.0, "丙"), (30.0, "丁")],
                columns,
                None,
                None,
            ),
            (
                "reversed anchors",
                &[(20.0, "甲乙"), (10.0, "丙"), (30.0, "丁")],
                columns,
                None,
                None,
            ),
        ] {
            let row = texts.iter().map(|&(x, text)| (x, 0.0, text)).collect();
            let document = test_positioned_document(vec![vec![row]]);
            assert_eq!(
                pdf_header_anchors(&document.positioned_pages()[0][0], columns, merge).as_deref(),
                expected,
                "{case}"
            );
        }
    }

    #[test]
    fn unique_pdf_header_requires_one_valid_row_and_preserves_its_index() {
        let columns = ["甲", "乙", "丙"];
        let header = vec![(10.0, 0.0, "甲"), (20.0, 0.0, "乙"), (30.0, 0.0, "丙")];
        let mut extra_run = header.clone();
        extra_run.push((40.0, 0.0, "丁"));
        let document = test_positioned_document(vec![vec![
            vec![(10.0, 0.0, "标题")],
            vec![(20.0, 0.0, "甲"), (10.0, 0.0, "乙"), (30.0, 0.0, "丙")],
            header.clone(),
            extra_run,
            header,
        ]]);
        let page = &document.positioned_pages()[0];

        assert_eq!(unique_pdf_header(&page[..2], &columns, None), None);
        assert_eq!(
            unique_pdf_header(&page[..4], &columns, None),
            Some((2, vec![10.0, 20.0, 30.0]))
        );
        assert_eq!(unique_pdf_header(page, &columns, None), None);
    }

    #[test]
    fn unique_pdf_header_counts_merged_rows_only_when_enabled() {
        let columns = ["甲", "乙", "丙"];
        let merge = PdfHeaderMerge {
            first: "甲",
            next: "乙",
            label: "甲乙",
        };
        let document = test_positioned_document(vec![vec![
            vec![(10.0, 0.0, "甲乙"), (34.0, 0.0, "丙")],
            vec![(11.0, 0.0, "甲"), (22.0, 0.0, "乙"), (33.0, 0.0, "丙")],
        ]]);
        let page = &document.positioned_pages()[0];

        assert_eq!(
            unique_pdf_header(&page[..1], &columns, Some(merge)),
            Some((0, vec![10.0, 22.0, 34.0]))
        );
        assert_eq!(
            unique_pdf_header(page, &columns, None),
            Some((1, vec![11.0, 22.0, 33.0]))
        );
        assert_eq!(unique_pdf_header(page, &columns, Some(merge)), None);
    }

    #[test]
    fn nearest_pdf_column_uses_absolute_distance_and_preserves_anchor_order() {
        for (x, anchors, expected) in [
            (20.0, &[0.0, 10.0, 30.0][..], Some((1, &10.0))),
            (20.0, &[30.0, 10.0], Some((0, &30.0))),
            (13.0, &[30.0, 10.0], Some((1, &10.0))),
            (27.0, &[30.0, 10.0], Some((0, &30.0))),
            (20.0, &[], None),
        ] {
            assert_eq!(
                nearest_pdf_column(x, anchors),
                expected,
                "{x} vs {anchors:?}"
            );
        }
    }

    #[test]
    fn fixed_ascii_digits_requires_exact_width_without_trimming() {
        for (text, width, expected) in [
            ("0000", 4, true),
            ("0012", 4, true),
            ("0012", 8, false),
            ("20240229", 8, true),
            ("012", 4, false),
            ("00012", 4, false),
            (" 012", 4, false),
            ("012 ", 4, false),
            ("01x2", 4, false),
            ("０1", 4, false),
        ] {
            assert_eq!(has_fixed_ascii_digits(text, width), expected, "{text:?}");
        }
    }

    #[test]
    fn compact_calendar_date_preserves_padding_and_validates_exact_input() {
        for (text, expected) in [
            ("20240109", Some("2024-01-09")),
            ("20240229", Some("2024-02-29")),
            ("00010203", Some("0001-02-03")),
            ("20230229", None),
            ("20241301", None),
            ("20240431", None),
            ("2024029", None),
            ("202402290", None),
            (" 20240229", None),
            ("20240229 ", None),
            ("２０２４０２２９", None),
            ("２02229", None),
        ] {
            assert_eq!(
                parse_compact_calendar_date(text).as_deref(),
                expected,
                "{text:?}"
            );
        }
    }

    #[test]
    fn strict_iso_calendar_date_requires_both_shape_and_calendar_validity() {
        for (text, shape, calendar) in [
            ("2024-02-29", true, true),
            ("2023-02-29", true, false),
            ("2024-13-01", true, false),
            ("2024-04-31", true, false),
            (" 2024-02-29\t", false, true),
            ("２０２４-０２-２９", false, false),
            ("2024/02/29", false, true),
            ("2024-02-2x", false, false),
            ("2024-02-29T00:00:00", false, false),
        ] {
            assert_eq!(has_iso_date_shape(text), shape, "shape: {text:?}");
            assert_eq!(
                bill_analyser_core::is_bill_calendar_date(text),
                calendar,
                "core calendar: {text:?}"
            );
            assert_eq!(
                is_strict_iso_calendar_date(text),
                shape && calendar,
                "strict calendar: {text:?}"
            );
        }
    }

    #[test]
    fn canonical_statement_datetime_requires_an_exact_core_round_trip() {
        for (text, parseable, canonical) in [
            ("2024-01-01 00:00:00", true, true),
            ("2024-02-29 23:59:59", true, true),
            ("+999999-01-01 00:00:00", false, false),
            ("2023-02-29 00:00:00", false, false),
            ("20240229", false, false),
            ("20240229 010203", false, false),
            ("2024-02-29", true, false),
            ("2024-02-29T01:02:03", true, false),
            ("2024-02-29 01:02:03Z", true, false),
            (" 2024-02-29 01:02:03", true, false),
            ("2024-02-29 01:02:03\t", true, false),
            ("2024-02-29 01:02", true, false),
            ("2024-02-29 01:02:03.123", true, false),
        ] {
            assert_eq!(
                parse_bill_datetime(text).is_some(),
                parseable,
                "core: {text:?}"
            );
            assert_eq!(is_canonical_statement_datetime(text), canonical, "{text:?}");
        }
    }
}
