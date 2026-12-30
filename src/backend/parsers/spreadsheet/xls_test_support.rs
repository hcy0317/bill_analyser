//! 中文导读：导入解析测试支撑，负责在内存中构造最小可用的 BIFF8 xls 样本。
//! 维护重点：只提供全合成样本，不读取真实账单，也不落地二进制 fixture。
//! 不变式：构造结果必须同时被仓库 preflight 与 calamine 接受，并能复现真实世界的代码页声明缺陷。

use std::collections::BTreeMap;

const END_OF_CHAIN: u32 = 0xffff_fffe;
const FREE_SECTOR: u32 = 0xffff_ffff;
const FAT_SECTOR: u32 = 0xffff_fffd;
const SECTOR_SIZE: usize = 512;
const MINI_SECTOR_SIZE: usize = 64;
pub(crate) const MINI_STREAM_CUTOFF: usize = 4096;
const OLE_MAGIC: &[u8; 8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

/// 工作簿全局子流。
pub(crate) const BOF_WORKBOOK_GLOBALS: u16 = 0x0005;
/// 工作表子流。
pub(crate) const BOF_WORKSHEET: u16 = 0x0010;

/// 字符串按 `fHighByte=1` 的 UTF-16 存储：真实兴业银行信用卡 xls 导出的形态。
pub(crate) const STRING_UTF16: u8 = 0x01;
/// 字符串按 `fHighByte=0` 的本地代码页压缩存储：只支持 ASCII 护栏用例。
pub(crate) const STRING_COMPRESSED: u8 = 0x00;

/// 全合成的单工作表 BIFF8 工作簿；空字符串表示空单元格。
#[derive(Default)]
pub(crate) struct SyntheticWorkbook {
    rows: Vec<Vec<String>>,
}

impl SyntheticWorkbook {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 追加一行；空字符串代表该单元格不写入 LABELSST 记录。
    pub(crate) fn row(&mut self, cells: &[&str]) -> &mut Self {
        self.rows
            .push(cells.iter().map(|cell| (*cell).to_string()).collect());
        self
    }

    /// 生成字符串一律按 UTF-16 写入的 xls 字节，代码页声明由调用方指定。
    pub(crate) fn bytes(&self, codepage: u16) -> Vec<u8> {
        compound_file(&self.workbook_stream(codepage, STRING_UTF16))
    }

    /// 生成走 mini 扇区流的 xls 字节，用于覆盖小于 4096 字节的小型导出工作簿。
    pub(crate) fn mini_bytes(&self, codepage: u16) -> Vec<u8> {
        mini_compound_file(&self.workbook_stream(codepage, STRING_UTF16))
    }

    /// 生成字符串按本地代码页压缩写入的 xls 字节，用于验证“不修复”护栏。
    pub(crate) fn compressed_bytes(&self, codepage: u16) -> Vec<u8> {
        compound_file(&self.workbook_stream(codepage, STRING_COMPRESSED))
    }

    fn workbook_stream(&self, codepage: u16, string_flag: u8) -> Vec<u8> {
        let (unique, indices, total) = self.shared_strings();
        let mut sst = Vec::new();
        sst.extend_from_slice(&total.to_le_bytes());
        sst.extend_from_slice(
            &u32::try_from(unique.len())
                .expect("unique string count")
                .to_le_bytes(),
        );
        for text in &unique {
            sst.extend_from_slice(&sst_string(text, string_flag));
        }

        let mut sheet = bof(BOF_WORKSHEET);
        for (row, cells) in self.rows.iter().enumerate() {
            for (column, cell) in cells.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                let mut payload = Vec::new();
                payload.extend_from_slice(&u16::try_from(row).expect("row index").to_le_bytes());
                payload
                    .extend_from_slice(&u16::try_from(column).expect("column index").to_le_bytes());
                payload.extend_from_slice(&0u16.to_le_bytes());
                payload.extend_from_slice(&indices[cell.as_str()].to_le_bytes());
                sheet.extend_from_slice(&record(0x00FD, &payload));
            }
        }
        sheet.extend_from_slice(&record(0x000A, &[]));

        let mut globals = bof(BOF_WORKBOOK_GLOBALS);
        globals.extend_from_slice(&record(0x0042, &codepage.to_le_bytes()));
        globals.extend_from_slice(&record(0x00FC, &sst));
        let placeholder = boundsheet(0, "Sheet1");
        let sheet_offset = globals.len() + placeholder.len() + 4;
        globals.extend_from_slice(&boundsheet(
            u32::try_from(sheet_offset).expect("sheet offset"),
            "Sheet1",
        ));
        globals.extend_from_slice(&record(0x000A, &[]));
        globals.extend_from_slice(&sheet);
        globals
    }

    fn shared_strings(&self) -> (Vec<&str>, BTreeMap<&str, u32>, u32) {
        let mut indices = BTreeMap::new();
        let mut unique: Vec<&str> = Vec::new();
        let mut total = 0u32;
        for cell in self.rows.iter().flatten().filter(|cell| !cell.is_empty()) {
            total += 1;
            if !indices.contains_key(cell.as_str()) {
                indices.insert(
                    cell.as_str(),
                    u32::try_from(unique.len()).expect("string index"),
                );
                unique.push(cell.as_str());
            }
        }
        (unique, indices, total)
    }
}

/// 构造一条 BIFF 记录头与负载。
pub(crate) fn record(kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes.extend_from_slice(
        &u16::try_from(payload.len())
            .expect("record length")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(payload);
    bytes
}

/// 构造 BIFF8 BOF 记录。
pub(crate) fn bof(kind: u16) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&0x0600u16.to_le_bytes());
    payload.extend_from_slice(&kind.to_le_bytes());
    payload.extend_from_slice(&0x0DBBu16.to_le_bytes());
    payload.extend_from_slice(&0x07CCu16.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    record(0x0809, &payload)
}

/// 构造一条 `XLUnicodeRichExtendedString`，可选附带 FormatRun 与 ExtRst 数据块。
pub(crate) fn sst_string_with_blocks(
    text: &str,
    string_flag: u8,
    runs: &[u8],
    extension: &[u8],
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let units: Vec<u16> = text.encode_utf16().collect();
    bytes.extend_from_slice(
        &u16::try_from(units.len())
            .expect("string length")
            .to_le_bytes(),
    );
    let mut grbit = string_flag;
    if !runs.is_empty() {
        grbit |= 0x08;
    }
    if !extension.is_empty() {
        grbit |= 0x04;
    }
    bytes.push(grbit);
    if !runs.is_empty() {
        bytes.extend_from_slice(
            &u16::try_from(runs.len() / 4)
                .expect("run count")
                .to_le_bytes(),
        );
    }
    if !extension.is_empty() {
        bytes.extend_from_slice(
            &u32::try_from(extension.len())
                .expect("extension length")
                .to_le_bytes(),
        );
    }
    if string_flag == STRING_UTF16 {
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    } else {
        assert!(
            text.is_ascii(),
            "compressed synthetic strings must stay ASCII"
        );
        bytes.extend_from_slice(text.as_bytes());
    }
    bytes.extend_from_slice(runs);
    bytes.extend_from_slice(extension);
    bytes
}

fn sst_string(text: &str, string_flag: u8) -> Vec<u8> {
    sst_string_with_blocks(text, string_flag, &[], &[])
}

fn boundsheet(offset: u32, name: &str) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&offset.to_le_bytes());
    payload.extend_from_slice(&0u16.to_le_bytes());
    payload.push(u8::try_from(name.encode_utf16().count()).expect("sheet name length"));
    payload.push(STRING_UTF16);
    for unit in name.encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    record(0x0085, &payload)
}

/// 扇区索引到文件偏移：512 字节复合文档头本身不是扇区。
fn sector_file_offset(index: usize) -> usize {
    SECTOR_SIZE * (1 + index)
}

fn write_compound_header(file: &mut [u8], mini_fat: (u32, u32)) {
    file[..8].copy_from_slice(OLE_MAGIC);
    put_u16(file, 24, 0x003E);
    put_u16(file, 26, 0x0003);
    put_u16(file, 28, 0xFFFE);
    put_u16(file, 30, 9);
    put_u16(file, 32, 6);
    put_u32(file, 40, 1);
    put_u32(file, 44, 1);
    put_u32(file, 48, 1);
    put_u32(
        file,
        56,
        u32::try_from(MINI_STREAM_CUTOFF).expect("mini cutoff"),
    );
    put_u32(file, 60, mini_fat.0);
    put_u32(file, 64, mini_fat.1);
    put_u32(file, 68, END_OF_CHAIN);
    put_u32(file, 72, 0);
    put_u32(file, 76, 0);
    for index in 1..SECTOR_SIZE / 4 {
        put_u32(file, 76 + index * 4, FREE_SECTOR);
    }
}

fn write_sector_entries(file: &mut [u8], sector_index: usize, entries: &[u32]) {
    for (index, value) in entries.iter().enumerate() {
        put_u32(file, sector_file_offset(sector_index) + index * 4, *value);
    }
}

/// 把 BIFF 流包装成 MS-CFB 复合文档；Workbook 流使用扇区 2 起的常规 FAT 链。
fn compound_file(stream: &[u8]) -> Vec<u8> {
    assert!(
        stream.len() >= MINI_STREAM_CUTOFF,
        "synthetic workbook stream must stay in regular sectors; add more rows"
    );
    let workbook_sectors = stream.len().div_ceil(SECTOR_SIZE);
    // 布局：头 + FAT(0) + 目录(1) + Workbook 流扇区(2..)。
    let mut file = vec![0u8; SECTOR_SIZE * (1 + 2 + workbook_sectors)];
    write_compound_header(&mut file, (END_OF_CHAIN, 0));
    let mut fat = vec![FREE_SECTOR; SECTOR_SIZE / 4];
    fat[0] = FAT_SECTOR;
    fat[1] = END_OF_CHAIN;
    for index in 0..workbook_sectors {
        fat[2 + index] = if index + 1 == workbook_sectors {
            END_OF_CHAIN
        } else {
            u32::try_from(3 + index).expect("next sector")
        };
    }
    write_sector_entries(&mut file, 0, &fat);
    let directory = sector_file_offset(1);
    write_directory_entry(&mut file, directory, 0, "Root Entry", 5, END_OF_CHAIN, 0);
    put_u32(&mut file, directory + 76, 1);
    write_directory_entry(
        &mut file,
        directory,
        1,
        "Workbook",
        2,
        2,
        u32::try_from(stream.len()).expect("stream length"),
    );
    let start = sector_file_offset(2);
    file[start..start + stream.len()].copy_from_slice(stream);
    file
}

/// 把 BIFF 流包装成 mini 扇区流的 MS-CFB 复合文档；小于 4096 字节的工作簿走这条布局。
fn mini_compound_file(stream: &[u8]) -> Vec<u8> {
    assert!(
        stream.len() < MINI_STREAM_CUTOFF,
        "mini stream workbooks must stay below the mini stream cutoff"
    );
    let mini_sectors = stream.len().div_ceil(MINI_SECTOR_SIZE);
    let mini_stream_len = mini_sectors * MINI_SECTOR_SIZE;
    let mini_stream_sectors = mini_stream_len.div_ceil(SECTOR_SIZE);
    // 布局：头 + FAT(0) + 目录(1) + miniFAT(2) + mini 扇区流(3..)。
    let mut file = vec![0u8; SECTOR_SIZE * (1 + 3 + mini_stream_sectors)];
    write_compound_header(&mut file, (2, 1));
    let mut fat = vec![FREE_SECTOR; SECTOR_SIZE / 4];
    fat[0] = FAT_SECTOR;
    fat[1] = END_OF_CHAIN;
    fat[2] = END_OF_CHAIN;
    for index in 0..mini_stream_sectors {
        fat[3 + index] = if index + 1 == mini_stream_sectors {
            END_OF_CHAIN
        } else {
            u32::try_from(4 + index).expect("next sector")
        };
    }
    write_sector_entries(&mut file, 0, &fat);
    let mut mini_fat = vec![FREE_SECTOR; SECTOR_SIZE / 4];
    for (index, entry) in mini_fat.iter_mut().enumerate().take(mini_sectors) {
        *entry = if index + 1 == mini_sectors {
            END_OF_CHAIN
        } else {
            u32::try_from(index + 1).expect("next mini sector")
        };
    }
    write_sector_entries(&mut file, 2, &mini_fat);
    let directory = sector_file_offset(1);
    write_directory_entry(
        &mut file,
        directory,
        0,
        "Root Entry",
        5,
        3,
        u32::try_from(mini_stream_len).expect("mini stream length"),
    );
    put_u32(&mut file, directory + 76, 1);
    write_directory_entry(
        &mut file,
        directory,
        1,
        "Workbook",
        2,
        0,
        u32::try_from(stream.len()).expect("stream length"),
    );
    let start = sector_file_offset(3);
    file[start..start + stream.len()].copy_from_slice(stream);
    file
}

fn write_directory_entry(
    file: &mut [u8],
    directory: usize,
    index: usize,
    name: &str,
    kind: u8,
    start_sector: u32,
    stream_len: u32,
) {
    let base = directory + index * 128;
    let units: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    for (offset, unit) in units.iter().enumerate() {
        put_u16(file, base + offset * 2, *unit);
    }
    put_u16(
        file,
        base + 64,
        u16::try_from(units.len() * 2).expect("directory name bytes"),
    );
    file[base + 66] = kind;
    file[base + 67] = 1;
    put_u32(file, base + 68, FREE_SECTOR);
    put_u32(file, base + 72, FREE_SECTOR);
    put_u32(file, base + 76, FREE_SECTOR);
    put_u32(file, base + 116, start_sector);
    put_u32(file, base + 120, stream_len);
}

fn put_u16(file: &mut [u8], offset: usize, value: u16) {
    file[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(file: &mut [u8], offset: usize, value: u32) {
    file[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
