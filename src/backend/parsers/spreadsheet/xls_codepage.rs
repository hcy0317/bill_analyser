//! 中文导读：xls 导入兼容层，负责在 calamine 之前修正 BIFF8 代码页声明与字符串编码不一致。
//! 维护重点：只做可证明安全的等长字节修复，任何结构不确定都放弃修复并保留原始字节。
//! 不变式：修复只允许改写 CODEPAGE 记录的 2 字节声明值，不改动字符串数据、记录长度或流长度。

use super::xls_preflight::CompoundFile;

/// BIFF8 规范推荐的代码页：UTF-16LE，也是 `fHighByte=1` 字符串的正确解码器。
const UTF16_CODEPAGE: u16 = 1200;

const BIFF8_VERSION: u16 = 0x0600;

const RECORD_EOF: u16 = 0x000A;
const RECORD_CONTINUE: u16 = 0x003C;
const RECORD_CODEPAGE: u16 = 0x0042;
const RECORD_BOF: u16 = 0x0809;
const RECORD_SST: u16 = 0x00FC;

/// `XLUnicodeRichExtendedString.fHighByte`：置位表示字符数据为 UTF-16 双字节。
const FLAG_HIGH_BYTE: u8 = 0x01;
/// `XLUnicodeRichExtendedString.fExtSt`：置位表示字符串后跟 ExtRst 数据块。
const FLAG_EXTENDED: u8 = 0x04;
/// `XLUnicodeRichExtendedString.fRichSt`：置位表示字符串后跟 FormatRun 数据块。
const FLAG_RICH_TEXT: u8 = 0x08;

/// 检测“声明了旧代码页却写入 UTF-16 字符串”的 BIFF8 工作簿，并返回修复后的完整 xls 字节。
///
/// 只有同时满足下列条件才修复，否则返回 `None` 让导入保持原样：
/// 1. 复合文档能被仓库 preflight 解析，且存在 Workbook 流；
/// 2. 工作簿为 BIFF8，带 CODEPAGE 记录，且其值不是 1200；
/// 3. 存在 SST，且其中每一条字符串都声明为 UTF-16 字符数据。
///
/// 第 3 条是关键护栏：只要出现一条按本地代码页压缩存储的字符串，改写声明就会破坏它。
pub(super) fn repair_biff8_codepage(bytes: &[u8]) -> Option<Vec<u8>> {
    let compound = CompoundFile::parse(bytes).ok()?;
    let mut stream = compound.workbook_stream().ok()?;
    let offset = codepage_value_offset(&stream)?;
    stream
        .get_mut(offset..offset + 2)?
        .copy_from_slice(&UTF16_CODEPAGE.to_le_bytes());
    let mut repaired = bytes.to_vec();
    compound
        .rewrite_workbook_stream(&mut repaired, &stream)
        .ok()?;
    Some(repaired)
}

/// 返回需要改写的 CODEPAGE 记录 payload 在 Workbook 流内的偏移；无需或无法安全修复时返回 `None`。
fn codepage_value_offset(stream: &[u8]) -> Option<usize> {
    let mut records = BiffRecords::new(stream);
    let (kind, payload, len) = records.next()?;
    if kind != RECORD_BOF || len < 2 || read_u16(stream, payload)? != BIFF8_VERSION {
        return None;
    }
    let mut codepage = None;
    let mut flags = SstFlags::default();
    let mut saw_sst = false;
    let mut complete = false;
    while let Some((kind, payload, len)) = records.next() {
        match kind {
            RECORD_EOF => {
                complete = true;
                break;
            }
            RECORD_CODEPAGE if len >= 2 && codepage.is_none() => codepage = Some(payload),
            RECORD_SST => {
                let mut parts = vec![payload_slice(stream, payload, len)?];
                while records.peek_kind() == Some(RECORD_CONTINUE) {
                    let (_, payload, len) = records.next()?;
                    parts.push(payload_slice(stream, payload, len)?);
                }
                scan_sst_flags(&parts, &mut flags)?;
                saw_sst = true;
            }
            _ => {}
        }
    }
    if !complete || !saw_sst || flags.compressed || !flags.utf16 {
        return None;
    }
    let offset = codepage?;
    (read_u16(stream, offset)? != UTF16_CODEPAGE).then_some(offset)
}

/// 顺序读取 BIFF 记录头；记录体越界时立即结束遍历，绝不猜测长度。
struct BiffRecords<'a> {
    stream: &'a [u8],
    offset: usize,
}

impl<'a> BiffRecords<'a> {
    fn new(stream: &'a [u8]) -> Self {
        Self { stream, offset: 0 }
    }

    fn peek_kind(&self) -> Option<u16> {
        read_u16(self.stream, self.offset)
    }

    fn next(&mut self) -> Option<(u16, usize, usize)> {
        let kind = read_u16(self.stream, self.offset)?;
        let len = usize::from(read_u16(self.stream, self.offset.checked_add(2)?)?);
        let payload = self.offset.checked_add(4)?;
        let end = payload.checked_add(len)?;
        if end > self.stream.len() {
            return None;
        }
        self.offset = end;
        Some((kind, payload, len))
    }
}

/// SST 中出现的字符编码位统计；只关心声明，不保留任何文本。
#[derive(Default)]
struct SstFlags {
    compressed: bool,
    utf16: bool,
}

impl SstFlags {
    fn observe(&mut self, grbit: u8) {
        if grbit & FLAG_HIGH_BYTE == 0 {
            self.compressed = true;
        } else {
            self.utf16 = true;
        }
    }
}

/// 按 `XLUnicodeRichExtendedString` 走完 SST 的全部字符串，并要求恰好用完所有 CONTINUE 负载。
fn scan_sst_flags(parts: &[&[u8]], flags: &mut SstFlags) -> Option<()> {
    let unique = usize::try_from(read_u32(parts.first()?, 4)?).ok()?;
    let mut cursor = SstCursor::new(parts)?;
    cursor.skip(8)?;
    for _ in 0..unique {
        cursor.walk_string(flags)?;
    }
    cursor.at_end().then_some(())
}

/// 跨 CONTINUE 的 SST 字节游标；只有字符数据允许跨部分并重读一次编码位。
struct SstCursor<'a> {
    parts: &'a [&'a [u8]],
    part: usize,
    offset: usize,
}

impl<'a> SstCursor<'a> {
    fn new(parts: &'a [&'a [u8]]) -> Option<Self> {
        parts.first()?;
        Some(Self {
            parts,
            part: 0,
            offset: 0,
        })
    }

    fn remaining(&self) -> usize {
        self.parts[self.part].len().saturating_sub(self.offset)
    }

    fn read_u8(&mut self) -> Option<u8> {
        let value = *self.parts[self.part].get(self.offset)?;
        self.offset += 1;
        Some(value)
    }

    fn read_u16(&mut self) -> Option<u16> {
        let bytes = self.read_slice(2)?;
        Some(u16::from_le_bytes(bytes.try_into().ok()?))
    }

    fn read_u32(&mut self) -> Option<u32> {
        let bytes = self.read_slice(4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }

    /// 记录头、FormatRun 与 ExtRst 数据都不允许跨 CONTINUE，跨了就放弃修复。
    fn read_slice(&mut self, width: usize) -> Option<&'a [u8]> {
        let end = self.offset.checked_add(width)?;
        let bytes = self.parts[self.part].get(self.offset..end)?;
        self.offset = end;
        Some(bytes)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.read_slice(count).map(|_| ())
    }

    fn next_part(&mut self) -> Option<()> {
        let next = self.part.checked_add(1)?;
        if next >= self.parts.len() {
            return None;
        }
        self.part = next;
        self.offset = 0;
        Some(())
    }

    /// 字符串之间的 CONTINUE 边界不携带编码位字节，只有字符数据内部的边界才携带。
    fn advance_between_strings(&mut self) -> Option<()> {
        if self.remaining() == 0 && self.part + 1 < self.parts.len() {
            return self.next_part();
        }
        Some(())
    }

    fn at_end(&self) -> bool {
        self.remaining() == 0 && self.part + 1 == self.parts.len()
    }

    /// 走完一条 `XLUnicodeRichExtendedString`，并记录它用到的字符宽度声明。
    fn walk_string(&mut self, flags: &mut SstFlags) -> Option<()> {
        self.advance_between_strings()?;
        let characters = usize::from(self.read_u16()?);
        let mut grbit = self.read_u8()?;
        flags.observe(grbit);
        let runs = if grbit & FLAG_RICH_TEXT != 0 {
            usize::from(self.read_u16()?)
        } else {
            0
        };
        let extension = if grbit & FLAG_EXTENDED != 0 {
            usize::try_from(self.read_u32()?).ok()?
        } else {
            0
        };
        let mut remaining = characters;
        while remaining > 0 {
            let mut width = if grbit & FLAG_HIGH_BYTE != 0 { 2 } else { 1 };
            if self.remaining() < width {
                // CONTINUE 段落的首字节为剩余字符重新声明编码位。
                self.next_part()?;
                grbit = self.read_u8()?;
                flags.observe(grbit);
                width = if grbit & FLAG_HIGH_BYTE != 0 { 2 } else { 1 };
                if self.remaining() < width {
                    return None;
                }
            }
            self.skip(width)?;
            remaining -= 1;
        }
        self.skip(runs.checked_mul(4)?)?;
        self.skip(extension)
    }
}

fn payload_slice(stream: &[u8], payload: usize, len: usize) -> Option<&[u8]> {
    stream.get(payload..payload.checked_add(len)?)
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let value = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes(value.try_into().ok()?))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let value = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(value.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spreadsheet::xls;
    use crate::spreadsheet::xls_preflight::CompoundFile;
    use crate::spreadsheet::xls_test_support::{
        bof, record, sst_string_with_blocks, SyntheticWorkbook, BOF_WORKBOOK_GLOBALS,
        MINI_STREAM_CUTOFF, STRING_COMPRESSED, STRING_UTF16,
    };

    const RECORD_CODEPAGE_KIND: u16 = 0x0042;
    const RECORD_CONTINUE_KIND: u16 = 0x003C;
    const RECORD_EOF_KIND: u16 = 0x000A;
    const RECORD_SST_KIND: u16 = 0x00FC;

    fn sst_payload(strings: &[Vec<u8>]) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&u32::try_from(strings.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(&u32::try_from(strings.len()).unwrap().to_le_bytes());
        for string in strings {
            payload.extend_from_slice(string);
        }
        payload
    }

    fn globals(codepage: Option<u16>, sst: Option<Vec<u8>>) -> Vec<u8> {
        let mut stream = bof(BOF_WORKBOOK_GLOBALS);
        if let Some(value) = codepage {
            stream.extend_from_slice(&record(RECORD_CODEPAGE_KIND, &value.to_le_bytes()));
        }
        if let Some(payload) = sst {
            stream.extend_from_slice(&record(RECORD_SST_KIND, &payload));
        }
        stream.extend_from_slice(&record(RECORD_EOF_KIND, &[]));
        stream
    }

    fn codepage_offset() -> usize {
        bof(BOF_WORKBOOK_GLOBALS).len() + 4
    }

    fn utf16(text: &str) -> Vec<u8> {
        sst_string_with_blocks(text, STRING_UTF16, &[], &[])
    }

    #[test]
    fn flags_legacy_codepage_hiding_utf16_strings() {
        let sst = sst_payload(&[utf16("交易日期"), utf16("Trans Date")]);
        let stream = globals(Some(1252), Some(sst));
        assert_eq!(codepage_value_offset(&stream), Some(codepage_offset()));
        assert_eq!(read_u16(&stream, codepage_offset()), Some(1252));
    }

    #[test]
    fn skips_rich_text_and_extension_blocks() {
        let sst = sst_payload(&[
            sst_string_with_blocks("交易日期", STRING_UTF16, &[0; 8], &[0; 4]),
            utf16("Trans Date"),
        ]);
        let stream = globals(Some(936), Some(sst));
        assert_eq!(codepage_value_offset(&stream), Some(codepage_offset()));
    }

    #[test]
    fn keeps_consistent_or_unprovable_workbooks_untouched() {
        let consistent = sst_payload(&[utf16("交易日期")]);
        assert_eq!(
            codepage_value_offset(&globals(Some(1200), Some(consistent.clone()))),
            None
        );

        let mixed = sst_payload(&[utf16("交易日期"), utf16("PASS")]);
        let mut mixed_with_compressed = sst_payload(&[utf16("交易日期")]);
        mixed_with_compressed.extend_from_slice(&sst_string_with_blocks(
            "PASS",
            STRING_COMPRESSED,
            &[],
            &[],
        ));
        assert_eq!(
            codepage_value_offset(&globals(Some(1252), Some(mixed_with_compressed))),
            None
        );
        assert_eq!(
            codepage_value_offset(&globals(
                Some(1252),
                Some(sst_payload(&[sst_string_with_blocks(
                    "PASS",
                    STRING_COMPRESSED,
                    &[],
                    &[],
                )])),
            )),
            None
        );
        assert_ne!(mixed.len(), 0);

        assert_eq!(codepage_value_offset(&globals(Some(1252), None)), None);
        assert_eq!(
            codepage_value_offset(&globals(None, Some(consistent.clone()))),
            None
        );

        let mut truncated = globals(Some(1252), Some(consistent.clone()));
        truncated.truncate(truncated.len() - 4);
        assert_eq!(codepage_value_offset(&truncated), None);

        let mut biff5 = globals(Some(1252), Some(consistent.clone()));
        biff5[4..6].copy_from_slice(&0x0500u16.to_le_bytes());
        assert_eq!(codepage_value_offset(&biff5), None);

        let mut padded = consistent.clone();
        padded.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(
            codepage_value_offset(&globals(Some(1252), Some(padded))),
            None
        );

        let mut overrun = bof(BOF_WORKBOOK_GLOBALS);
        overrun.extend_from_slice(&record(RECORD_CODEPAGE_KIND, &1252u16.to_le_bytes()));
        overrun.extend_from_slice(&[0xFC, 0x00, 0xFF, 0x00]);
        assert_eq!(codepage_value_offset(&overrun), None);

        let mut empty = bof(BOF_WORKBOOK_GLOBALS);
        empty.truncate(2);
        assert_eq!(codepage_value_offset(&empty), None);
        assert_eq!(codepage_value_offset(&[]), None);
    }

    #[test]
    fn follows_continue_records_across_split_strings() {
        let units: Vec<u16> = "交易日期序".encode_utf16().collect();
        let mut sst = Vec::new();
        sst.extend_from_slice(&1u32.to_le_bytes());
        sst.extend_from_slice(&1u32.to_le_bytes());
        sst.extend_from_slice(&u16::try_from(units.len()).unwrap().to_le_bytes());
        sst.push(STRING_UTF16);
        for unit in &units[..2] {
            sst.extend_from_slice(&unit.to_le_bytes());
        }
        let mut continuation = vec![STRING_UTF16];
        for unit in &units[2..] {
            continuation.extend_from_slice(&unit.to_le_bytes());
        }

        let mut stream = bof(BOF_WORKBOOK_GLOBALS);
        stream.extend_from_slice(&record(RECORD_CODEPAGE_KIND, &1252u16.to_le_bytes()));
        stream.extend_from_slice(&record(RECORD_SST_KIND, &sst));
        stream.extend_from_slice(&record(RECORD_CONTINUE_KIND, &continuation));
        stream.extend_from_slice(&record(RECORD_EOF_KIND, &[]));
        assert_eq!(codepage_value_offset(&stream), Some(codepage_offset()));

        let mut switched = bof(BOF_WORKBOOK_GLOBALS);
        switched.extend_from_slice(&record(RECORD_CODEPAGE_KIND, &1252u16.to_le_bytes()));
        switched.extend_from_slice(&record(RECORD_SST_KIND, &sst));
        switched.extend_from_slice(&record(
            RECORD_CONTINUE_KIND,
            &[&[STRING_COMPRESSED][..], b"abc"].concat(),
        ));
        switched.extend_from_slice(&record(RECORD_EOF_KIND, &[]));
        assert_eq!(codepage_value_offset(&switched), None);
    }

    #[test]
    fn accepts_continue_boundaries_between_strings() {
        let mut first = Vec::new();
        first.extend_from_slice(&2u32.to_le_bytes());
        first.extend_from_slice(&2u32.to_le_bytes());
        first.extend_from_slice(&utf16("交易"));

        let mut stream = bof(BOF_WORKBOOK_GLOBALS);
        stream.extend_from_slice(&record(RECORD_CODEPAGE_KIND, &1252u16.to_le_bytes()));
        stream.extend_from_slice(&record(RECORD_SST_KIND, &first));
        stream.extend_from_slice(&record(RECORD_CONTINUE_KIND, &utf16("日期序")));
        stream.extend_from_slice(&record(RECORD_EOF_KIND, &[]));
        assert_eq!(codepage_value_offset(&stream), Some(codepage_offset()));
    }

    /// 全合成的兴业银行信用卡导出形态：中英双语表头、¥ 文本金额、附卡尾号与合计行。
    fn credit_card_export(codepage: u16) -> Vec<u8> {
        let mut workbook = SyntheticWorkbook::new();
        workbook.row(&["兴业银行信用卡历史账单交易流水"]);
        workbook.row(&["(20251001-20260930)"]);
        workbook.row(&["交易明细"]);
        workbook.row(&["交易日期", "记账日期", "交易金额", "交易摘要", "尾号4位"]);
        workbook.row(&[
            "Trans Date",
            "Post Date",
            "Amount",
            "Tran Description",
            "Card No.",
        ]);
        for index in 0..40u32 {
            let date = format!(
                "2026{:02}{:02} {:02}:{:02}",
                index % 9 + 1,
                index % 28 + 1,
                index % 24,
                index % 60
            );
            let booked = format!("2026{:02}{:02}", index % 9 + 1, index % 28 + 1);
            let amount = format!("¥{}.{:02}", 10 + index, index % 100);
            let merchant = format!("财付通快捷--合成商户{index:02}");
            workbook.row(&[&date, &booked, &amount, &merchant, "附卡3096"]);
        }
        workbook.row(&["共计40条记录"]);
        workbook.bytes(codepage)
    }

    #[test]
    fn repairs_legacy_codepage_before_calamine_reads_the_workbook() {
        let bytes = credit_card_export(1252);
        let raw = xls::parse_calamine_rows(&bytes, 512).expect("synthetic workbook parses");
        assert!(
            !raw.rows.iter().flatten().any(|cell| cell == "交易日期"),
            "synthetic sample must reproduce the real-world codepage defect first"
        );

        let repaired = repair_biff8_codepage(&bytes).expect("legacy codepage with UTF-16 strings");
        assert_eq!(repaired.len(), bytes.len());
        let stream = CompoundFile::parse(&repaired)
            .expect("repaired file stays a compound document")
            .workbook_stream()
            .expect("repaired workbook stream reads");
        assert_eq!(codepage_value_offset(&stream), None, "repair is idempotent");

        let rows = xls::parse_rows(&repaired, 512).expect("repaired workbook parses");
        let cells: Vec<&str> = rows.rows.iter().flatten().map(String::as_str).collect();
        assert!(cells.contains(&"交易日期"), "{cells:?}");
        assert!(cells.contains(&"财付通快捷--合成商户00"), "{cells:?}");
        assert!(cells.contains(&"¥10.00"), "{cells:?}");

        let preview =
            crate::spreadsheet::parse_spreadsheet_preview_rows(&repaired).expect("preview reads");
        assert!(preview.rows.iter().flatten().any(|cell| cell == "交易日期"));
    }

    #[test]
    fn repairs_legacy_codepage_in_mini_stream_workbooks() {
        let mut workbook = SyntheticWorkbook::new();
        workbook.row(&["交易日期", "交易金额", "交易摘要"]);
        workbook.row(&["20260101 10:00", "¥12.34", "财付通快捷--合成商户"]);
        let bytes = workbook.mini_bytes(1252);
        assert!(bytes.len() < MINI_STREAM_CUTOFF);

        let raw = xls::parse_calamine_rows(&bytes, 16).expect("mini workbook parses");
        assert!(
            !raw.rows.iter().flatten().any(|cell| cell == "交易日期"),
            "small exports must reproduce the same codepage defect"
        );

        let repaired = repair_biff8_codepage(&bytes).expect("mini stream workbook is repaired");
        assert_eq!(repaired.len(), bytes.len());
        let rows = xls::parse_rows(&repaired, 16).expect("repaired mini workbook parses");
        assert!(rows.rows.iter().flatten().any(|cell| cell == "交易日期"));
        assert!(rows
            .rows
            .iter()
            .flatten()
            .any(|cell| cell == "财付通快捷--合成商户"));
    }

    #[test]
    fn leaves_consistent_and_mixed_workbooks_untouched() {
        let consistent = credit_card_export(1200);
        assert!(repair_biff8_codepage(&consistent).is_none());
        let rows = xls::parse_rows(&consistent, 512).expect("consistent workbook parses");
        assert!(rows.rows.iter().flatten().any(|cell| cell == "交易日期"));

        let mut workbook = SyntheticWorkbook::new();
        workbook.row(&["date", "memo"]);
        for index in 0..200 {
            let memo = format!("synthetic row {index:03}");
            workbook.row(&["20260101", &memo]);
        }

        // 压缩字符串 + 自洽的 1200 声明：calamine 能正确解码，修复必须放弃。
        let compressed_consistent = workbook.compressed_bytes(1200);
        assert!(repair_biff8_codepage(&compressed_consistent).is_none());
        let rows =
            xls::parse_rows(&compressed_consistent, 512).expect("compressed workbook parses");
        assert!(rows
            .rows
            .iter()
            .flatten()
            .any(|cell| cell == "synthetic row 007"));

        // 旧代码页声明下混入压缩字符串：改写声明会破坏本地代码页字符串，同样放弃。
        assert!(repair_biff8_codepage(&workbook.compressed_bytes(1252)).is_none());
    }

    #[test]
    fn credit_card_export_reaches_the_dedicated_parser_after_repair() {
        let bytes = credit_card_export(1252);
        let repaired = repair_biff8_codepage(&bytes).expect("export is repaired");
        let parsed = crate::dedicated::parse_dedicated_import_bytes(
            "信用卡历史账单交易流水20261009.xls",
            &repaired,
            "auto",
        )
        .expect("repaired export matches the credit card parser");
        assert_eq!(parsed.parser_id, "cib_credit");
        assert_eq!(parsed.bills.len(), 40);
        let first = &parsed.bills[0];
        assert_eq!(first.date, "2026-01-01 00:00:00");
        assert_eq!(first.amount.to_cents(), -1000);
        assert_eq!(first.transaction_type, "支出");
        assert!(
            first.description.contains("财付通快捷--合成商户00"),
            "{}",
            first.description
        );
    }

    #[test]
    fn rewrites_the_repaired_stream_into_the_compound_document() {
        let original =
            include_bytes!("../../../../tests/fixtures/import_samples/abc_statement_sample.xls");
        let compound = CompoundFile::parse(original).expect("fixture parses");
        let mut stream = compound
            .workbook_stream()
            .expect("fixture workbook stream reads");

        let needle: Vec<u8> = "中国农业银行"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let replacement: Vec<u8> = "中国农业很行"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let position = stream
            .windows(needle.len())
            .position(|window| window == needle)
            .expect("fixture title is present");
        stream[position..position + needle.len()].copy_from_slice(&replacement);

        let mut file = original.to_vec();
        compound
            .rewrite_workbook_stream(&mut file, &stream)
            .expect("equal-length rewrite succeeds");
        assert_eq!(file.len(), original.len());
        let rows = xls::parse_rows(&file, 16).expect("rewritten workbook parses");
        assert!(rows
            .rows
            .iter()
            .flatten()
            .any(|cell| cell == "中国农业很行交易明细"));

        let mut shortened = stream.clone();
        shortened.truncate(stream.len() - 1);
        assert!(compound
            .rewrite_workbook_stream(&mut file, &shortened)
            .is_err());
    }

    #[test]
    fn ignores_inputs_that_are_not_compound_documents() {
        assert!(repair_biff8_codepage(b"").is_none());
        assert!(repair_biff8_codepage(b"date,amount\n20260101,12.34\n").is_none());
        assert!(repair_biff8_codepage(&[0u8; 512]).is_none());
    }

    #[test]
    fn codepage_repair_fails_closed_on_single_byte_mutations() {
        let bytes = credit_card_export(1252);
        for index in 0..bytes.len() {
            for replacement in [0u8, 0xff] {
                if bytes[index] == replacement {
                    continue;
                }
                let mut mutated = bytes.clone();
                mutated[index] = replacement;
                if let Some(repaired) = repair_biff8_codepage(&mutated) {
                    assert_eq!(repaired.len(), mutated.len());
                    assert!(repair_biff8_codepage(&repaired).is_none());
                }
            }
        }
    }
}
