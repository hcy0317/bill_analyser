// 中文导读：PDF 文档解析层，负责在资源预算内把明文或口令加密的 PDF 还原为按行组织的文本网格。
// 维护重点：只做口令解密、按坐标抽取文本和版面重组，不做来源识别、字段归一或入库。
// 不变式：页数、单页解压字节、文本长度、行数与单元格数都必须先过预算，超限或结构异常一律失败关闭。

use std::collections::BTreeMap;

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Encoding, Object, ObjectId};

#[cfg(test)]
use lopdf::content::Operation;
#[cfg(test)]
use lopdf::{dictionary, Stream};

use super::spreadsheet::MAX_SPREADSHEET_INPUT_BYTES;

/// 单份 PDF 允许的最大页数，超过即失败关闭。
pub const MAX_PDF_PAGES: usize = 200;
/// 单页内容流允许的最大解压字节数，防止压缩炸弹。
pub const MAX_PDF_PAGE_CONTENT_BYTES: usize = 4 * 1024 * 1024;
/// 整份 PDF 允许抽取的最大文本字符数。
pub const MAX_PDF_TOTAL_TEXT_CHARS: usize = 2_000_000;
/// 单页允许的最大文本片段数。
pub const MAX_PDF_RUNS_PER_PAGE: usize = 50_000;
/// 整份 PDF 允许的最大行数。
pub const MAX_PDF_ROWS: usize = 20_000;
/// 整份 PDF 允许的最大单元格数。
pub const MAX_PDF_CELLS: usize = 200_000;
/// 单个单元格允许的最大字符数。
pub const MAX_PDF_CELL_CHARS: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PdfValidationErrorKind {
    Invalid,
    Encrypted,
    TooLarge,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PdfValidationError {
    kind: PdfValidationErrorKind,
    message: &'static str,
}

impl PdfValidationError {
    fn invalid(message: &'static str) -> Self {
        Self {
            kind: PdfValidationErrorKind::Invalid,
            message,
        }
    }

    fn encrypted(message: &'static str) -> Self {
        Self {
            kind: PdfValidationErrorKind::Encrypted,
            message,
        }
    }

    fn too_large(message: &'static str) -> Self {
        Self {
            kind: PdfValidationErrorKind::TooLarge,
            message,
        }
    }

    pub fn kind(&self) -> PdfValidationErrorKind {
        self.kind
    }

    pub fn message(&self) -> &'static str {
        self.message
    }
}

impl std::fmt::Display for PdfValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for PdfValidationError {}

/// 已按页重组好的 PDF 文本网格，供 dedicated parser 只读复用。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreparedPdfDocument {
    pages: Vec<Vec<Vec<String>>>,
    unaligned_pages: Vec<Vec<Vec<String>>>,
    positioned_pages: Vec<Vec<Vec<PdfTextRun>>>,
}

impl PreparedPdfDocument {
    /// 返回按页组织的文本网格；每页表头独立，消费方按页重新定位表头。
    pub fn pages(&self) -> &[Vec<Vec<String>>] {
        &self.pages
    }

    /// Dedicated layouts that have their own cover pages, headers and table segments.
    /// These visual lines are not cropped, padded, or shifted to another bank's grid.
    pub(crate) fn unaligned_pages(&self) -> &[Vec<Vec<String>>] {
        &self.unaligned_pages
    }

    pub(crate) fn positioned_pages(&self) -> &[Vec<Vec<PdfTextRun>>] {
        &self.positioned_pages
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.iter().all(|page| page.is_empty())
    }
}

/// 在预算内读取 PDF（可选打开口令）并把每页文本还原为按行列组织的网格。
#[tracing::instrument(level = "debug", skip_all)]
pub fn prepare_pdf_document(
    bytes: &[u8],
    password: Option<&str>,
) -> Result<PreparedPdfDocument, PdfValidationError> {
    prepare_pdf_document_with_header(bytes, password, None)
}

type HeaderPredicate = fn(&[String]) -> bool;

/// Source-specific header knowledge is supplied by the dedicated parser, not the layout layer.
pub(crate) fn prepare_pdf_document_with_header(
    bytes: &[u8],
    password: Option<&str>,
    header: Option<HeaderPredicate>,
) -> Result<PreparedPdfDocument, PdfValidationError> {
    if bytes.len() > MAX_SPREADSHEET_INPUT_BYTES {
        return Err(PdfValidationError::too_large(
            "PDF input exceeds the supported size",
        ));
    }
    if !bytes.starts_with(b"%PDF-") {
        return Err(PdfValidationError::invalid("uploaded bytes are not a PDF"));
    }
    // 口令缺失时也显式传空口令，这样受口令保护的文档会得到明确的 Encrypted 结果而不是静默解出乱码。
    let options = lopdf::LoadOptions {
        password: Some(password.unwrap_or_default().to_string()),
        max_decompressed_size: Some(MAX_PDF_PAGE_CONTENT_BYTES),
        ..Default::default()
    };
    let document =
        Document::load_mem_with_options(bytes, options).map_err(|error| match error {
            lopdf::Error::InvalidPassword => PdfValidationError::encrypted(
                "PDF document is password protected and the supplied password was rejected",
            ),
            _ => PdfValidationError::invalid("PDF document could not be read"),
        })?;
    let page_ids = document
        .get_pages()
        .into_values()
        .collect::<Vec<ObjectId>>();
    if page_ids.len() > MAX_PDF_PAGES {
        return Err(PdfValidationError::too_large(
            "PDF page count exceeds the supported budget",
        ));
    }

    let mut budget = PdfBudget::default();
    let mut flow_budget = PdfBudget::default();
    let mut pages = Vec::with_capacity(page_ids.len());
    let mut unaligned_pages = Vec::new();
    let mut positioned_pages = Vec::new();
    let mut aligned_valid = true;
    for page_id in page_ids {
        budget.consume_page()?;
        let page = page_runs(&document, page_id, &mut budget)?;
        if header.is_some() {
            if page.had_decode_failure {
                return Ok(PreparedPdfDocument::default());
            }
            let positioned = unaligned_rows(&page.runs, &mut flow_budget)?;
            unaligned_pages.push(
                positioned
                    .iter()
                    .map(|row| row.iter().map(|run| run.text.clone()).collect())
                    .collect(),
            );
            positioned_pages.push(positioned);
        }
        if aligned_valid {
            let rows = layout_rows(&page.runs, &mut budget, header)?;
            if header.is_some() && !page.runs.is_empty() && rows.is_empty() {
                // Do not return a silently partial aligned statement. Other providers
                // can still use the independently bounded, complete visual lines.
                aligned_valid = false;
                pages.clear();
            } else {
                pages.push(rows);
            }
        }
    }
    Ok(PreparedPdfDocument {
        pages,
        unaligned_pages,
        positioned_pages,
    })
}

#[derive(Default)]
struct PdfBudget {
    pages: usize,
    chars: usize,
    rows: usize,
    cells: usize,
}

impl PdfBudget {
    fn consume_page(&mut self) -> Result<(), PdfValidationError> {
        self.pages += 1;
        if self.pages > MAX_PDF_PAGES {
            return Err(PdfValidationError::too_large(
                "PDF page count exceeds the supported budget",
            ));
        }
        Ok(())
    }

    fn consume_text(&mut self, chars: usize) -> Result<(), PdfValidationError> {
        self.chars += chars;
        if self.chars > MAX_PDF_TOTAL_TEXT_CHARS {
            return Err(PdfValidationError::too_large(
                "PDF extracted text exceeds the supported budget",
            ));
        }
        Ok(())
    }

    fn consume_cell(&mut self, chars: usize) -> Result<(), PdfValidationError> {
        if chars > MAX_PDF_CELL_CHARS {
            return Err(PdfValidationError::too_large(
                "PDF cell text exceeds the supported budget",
            ));
        }
        self.cells += 1;
        if self.cells > MAX_PDF_CELLS {
            return Err(PdfValidationError::too_large(
                "PDF cell count exceeds the supported budget",
            ));
        }
        Ok(())
    }

    fn consume_row(&mut self) -> Result<(), PdfValidationError> {
        self.rows += 1;
        if self.rows > MAX_PDF_ROWS {
            return Err(PdfValidationError::too_large(
                "PDF row count exceeds the supported budget",
            ));
        }
        Ok(())
    }
}

/// 页面阅读方向框架：MediaBox 与 /Rotate 决定内容空间到阅读方向的换算。
#[derive(Clone, Copy, Debug)]
struct PageFrame {
    media_box: (f64, f64, f64, f64),
    rotate: i64,
}

impl PageFrame {
    const FALLBACK: Self = Self {
        media_box: (0.0, 0.0, 595.0, 842.0),
        rotate: 0,
    };

    /// 内容坐标先过 CTM 得到设备坐标，再按 /Rotate 旋转回阅读方向，行列重组才能对齐人眼看到的方向。
    fn visual_position(self, device: (f64, f64)) -> (f64, f64) {
        let (x, y) = device;
        let (llx, lly, urx, ury) = self.media_box;
        match self.rotate.rem_euclid(360) {
            90 => (y - lly, urx - x),
            180 => (urx - x, ury - y),
            270 => (ury - y, x - llx),
            _ => (x, y),
        }
    }
}

/// 读取页面 MediaBox 与 /Rotate，允许沿父节点继承，缺失时退回 A4 纵向与不旋转。
fn page_frame(document: &Document, page_id: ObjectId) -> PageFrame {
    let mut frame = PageFrame::FALLBACK;
    let mut media_box_found = false;
    let mut rotate_found = false;
    let mut current = Some(page_id);
    for _ in 0..8 {
        let Some(dictionary_id) = current else { break };
        let Ok(dictionary) = document.get_dictionary(dictionary_id) else {
            break;
        };
        if !media_box_found {
            if let Some(values) = dictionary
                .get(b"MediaBox")
                .ok()
                .and_then(|object| object.as_array().ok())
                .filter(|values| values.len() == 4)
                .and_then(|values| {
                    Some((
                        number(&values[0])?,
                        number(&values[1])?,
                        number(&values[2])?,
                        number(&values[3])?,
                    ))
                })
            {
                frame.media_box = values;
                media_box_found = true;
            }
        }
        if !rotate_found {
            if let Some(value) = dictionary.get(b"Rotate").ok().and_then(number) {
                frame.rotate = value as i64;
                rotate_found = true;
            }
        }
        if media_box_found && rotate_found {
            break;
        }
        current = dictionary
            .get(b"Parent")
            .ok()
            .and_then(|object| object.as_reference().ok());
    }
    frame
}

/// 页内一段带坐标的文本，坐标已经过文本矩阵、CTM 与页面旋转换算。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PdfTextRun {
    pub(crate) x: f64,
    pub(crate) y: f64,
    size: f64,
    pub(crate) text: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Matrix {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Matrix {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    fn multiply(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.b * other.c,
            b: self.a * other.b + self.b * other.d,
            c: self.c * other.a + self.d * other.c,
            d: self.c * other.b + self.d * other.d,
            e: self.e * other.a + self.f * other.c + other.e,
            f: self.e * other.b + self.f * other.d + other.f,
        }
    }
}

struct PageText {
    runs: Vec<PdfTextRun>,
    had_decode_failure: bool,
}

// Type3 glyph names may be arbitrary (for example browser-exported icon names).
// Their explicit ToUnicode map is more authoritative than generic glyph names.
fn resolve_page_font<'a>(font: &'a Dictionary, document: &'a Document) -> Option<Encoding<'a>> {
    if font.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type3") {
        if let Ok(to_unicode) = font.get(b"ToUnicode") {
            let mut mapping_only = Dictionary::new();
            mapping_only.set("Type", Object::Name(b"Font".to_vec()));
            mapping_only.set("ToUnicode", to_unicode.clone());
            // This encoding variant owns the CMap; no borrowed encoding from the
            // synthetic dictionary escapes this scope.
            return match mapping_only
                .get_font_encoding_with_limit(document, MAX_PDF_PAGE_CONTENT_BYTES)
            {
                Ok(Encoding::UnicodeMapEncoding(map)) => Some(Encoding::UnicodeMapEncoding(map)),
                _ => None,
            };
        }
    }
    font.get_font_encoding_with_limit(document, MAX_PDF_PAGE_CONTENT_BYTES)
        .ok()
}

fn is_image_xobject(
    document: &Document,
    resources: &(Option<&Dictionary>, Vec<ObjectId>),
    name: &[u8],
) -> bool {
    let (direct, inherited) = resources;
    direct
        .iter()
        .copied()
        .chain(
            inherited
                .iter()
                .filter_map(|id| document.get_dictionary(*id).ok()),
        )
        .filter_map(|resource| {
            resource
                .get_deref(b"XObject", document)
                .ok()?
                .as_dict()
                .ok()
        })
        .find_map(|objects| objects.get_deref(name, document).ok())
        .and_then(|object| object.as_stream().ok())
        .and_then(|stream| stream.dict.get(b"Subtype").ok()?.as_name().ok())
        == Some(b"Image")
}

/// 读取单页文本片段并保留非空文本解码失败的证据，避免把丢失数据当作空白页。
fn page_runs(
    document: &Document,
    page_id: ObjectId,
    budget: &mut PdfBudget,
) -> Result<PageText, PdfValidationError> {
    let fonts = document
        .get_page_fonts(page_id)
        .map_err(|_| PdfValidationError::invalid("PDF page fonts could not be read"))?;
    let mut encodings = BTreeMap::<&[u8], Option<Encoding>>::new();
    let resources = document
        .get_page_resources(page_id)
        .map_err(|_| PdfValidationError::invalid("PDF page resources could not be read"))?;
    let content_bytes = document
        .get_page_content_with_limit(page_id, MAX_PDF_PAGE_CONTENT_BYTES)
        .map_err(|_| {
            PdfValidationError::too_large("PDF page content exceeds the decompression budget")
        })?;
    let content = Content::decode(&content_bytes)
        .map_err(|_| PdfValidationError::invalid("PDF page content could not be decoded"))?;

    let frame = page_frame(document, page_id);
    let mut runs: Vec<PdfTextRun> = Vec::new();
    let mut had_decode_failure = false;
    let mut ctm = Matrix::IDENTITY;
    let mut ctm_stack: Vec<Matrix> = Vec::new();
    let mut text_matrix = Matrix::IDENTITY;
    let mut leading = 0.0f64;
    let mut size = 0.0f64;
    let mut font_name: Option<&[u8]> = None;

    for operation in &content.operations {
        match operation.operator.as_str() {
            "q" => ctm_stack.push(ctm),
            "Q" => {
                if let Some(previous) = ctm_stack.pop() {
                    ctm = previous;
                }
            }
            "cm" => {
                if let Some(next) = matrix(&operation.operands) {
                    ctm = next.multiply(ctm);
                }
            }
            "BT" => text_matrix = Matrix::IDENTITY,
            "Tf" => {
                if let Some(Ok(name)) = operation.operands.first().map(Object::as_name) {
                    font_name = Some(name);
                }
                if let Some(value) = operation.operands.get(1).and_then(number) {
                    size = value;
                }
            }
            "Tm" => {
                if let Some(next) = matrix(&operation.operands) {
                    text_matrix = next;
                }
            }
            "Td" | "TD" => {
                if let Some((tx, ty)) = pair(&operation.operands) {
                    text_matrix.e += tx;
                    text_matrix.f += ty;
                    if operation.operator == "TD" {
                        leading = -ty;
                    }
                }
            }
            "TL" => {
                if let Some(value) = operation.operands.first().and_then(number) {
                    leading = value;
                }
            }
            "T*" => text_matrix.f -= leading,
            "Do" => {
                let name = operation
                    .operands
                    .first()
                    .and_then(|operand| operand.as_name().ok());
                had_decode_failure |=
                    name.is_none_or(|name| !is_image_xobject(document, &resources, name));
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if operation.operator == "'" || operation.operator == "\"" {
                    text_matrix.f -= leading;
                }
                let operands = if operation.operator == "\"" {
                    operation.operands.get(2..).unwrap_or_default()
                } else {
                    operation.operands.as_slice()
                };
                let encoding = if let Some(name) = font_name {
                    if !encodings.contains_key(name) && encodings.len() >= 64 {
                        return Err(PdfValidationError::too_large(
                            "PDF used-font count exceeds the page budget",
                        ));
                    }
                    encodings
                        .entry(name)
                        .or_insert_with(|| {
                            fonts
                                .get(name)
                                .and_then(|font| resolve_page_font(font, document))
                        })
                        .as_ref()
                } else {
                    None
                };
                let (text, failed) = decode_operands(operands, encoding);
                had_decode_failure |= failed;
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                budget.consume_text(trimmed.chars().count())?;
                let (x, y) = frame.visual_position(device_position(ctm, text_matrix));
                runs.push(PdfTextRun {
                    x,
                    y,
                    size,
                    text: trimmed.to_string(),
                });
                if runs.len() > MAX_PDF_RUNS_PER_PAGE {
                    return Err(PdfValidationError::too_large(
                        "PDF page text run count exceeds the supported budget",
                    ));
                }
                text_matrix.e += estimate_width(trimmed, size);
            }
            _ => {}
        }
    }
    Ok(PageText {
        runs,
        had_decode_failure,
    })
}

// The flow layout retains ordinary visual baselines for statements with cover pages,
// separate transaction sections, and row-specific column offsets.
fn unaligned_rows(
    runs: &[PdfTextRun],
    budget: &mut PdfBudget,
) -> Result<Vec<Vec<PdfTextRun>>, PdfValidationError> {
    let mut runs: Vec<_> = runs.iter().collect();
    runs.sort_by(|left, right| right.y.total_cmp(&left.y));
    let mut lines: Vec<Vec<&PdfTextRun>> = Vec::new();
    for run in runs {
        if let Some(row) = lines
            .last_mut()
            .filter(|row| (row[0].y - run.y).abs() <= 2.0)
        {
            row.push(run);
        } else {
            lines.push(vec![run]);
        }
    }
    lines
        .into_iter()
        .map(|mut line| {
            budget.consume_row()?;
            line.sort_by(|left, right| left.x.total_cmp(&right.x));
            line.into_iter()
                .map(|run| {
                    budget.consume_cell(run.text.chars().count())?;
                    Ok(run.clone())
                })
                .collect()
        })
        .collect()
}

/// 把页内文本片段按 y 聚成行、再按 x 间距切成单元格，最后对齐到表格列。
fn layout_rows(
    runs: &[PdfTextRun],
    budget: &mut PdfBudget,
    header: Option<HeaderPredicate>,
) -> Result<Vec<Vec<String>>, PdfValidationError> {
    if runs.is_empty() {
        return Ok(Vec::new());
    }
    let mut sizes = runs
        .iter()
        .map(|run| run.size)
        .filter(|size| *size > 0.0)
        .collect::<Vec<f64>>();
    let median_size = median(&mut sizes).unwrap_or(10.0).clamp(1.0, 200.0);

    // 行容忍度取 y 间距上半部分中位数的一半：既能合并单元格内的上下两行（如日期与时间），又不会跨行。
    let mut ys = runs.iter().map(|run| run.y).collect::<Vec<f64>>();
    ys.sort_by(|left, right| right.partial_cmp(left).unwrap_or(std::cmp::Ordering::Equal));
    ys.dedup_by(|left, right| (*left - *right).abs() < 0.01);
    let mut gaps = ys
        .windows(2)
        .map(|pair| pair[0] - pair[1])
        .filter(|gap| *gap > 0.01)
        .collect::<Vec<f64>>();
    gaps.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    let row_tolerance = if gaps.is_empty() {
        median_size
    } else {
        let upper = &gaps[gaps.len() / 2..];
        (median_of_slice(upper) * 0.5).max(0.5)
    };

    let mut ordered = runs.iter().collect::<Vec<&PdfTextRun>>();
    ordered.sort_by(|left, right| {
        right
            .y
            .partial_cmp(&left.y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                left.x
                    .partial_cmp(&right.x)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    let mut rows: Vec<Vec<&PdfTextRun>> = Vec::new();
    for run in ordered {
        let starts_new_row = match rows.last().and_then(|row| row.last()) {
            Some(previous) => previous.y - run.y > row_tolerance,
            None => true,
        };
        if starts_new_row {
            rows.push(vec![run]);
        } else if let Some(row) = rows.last_mut() {
            row.push(run);
        }
    }

    // 行内最终按 x 升序排列，行归属只依赖 y。
    for row in rows.iter_mut() {
        row.sort_by(|left, right| {
            left.x
                .partial_cmp(&right.x)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    // 单元格间距按文档自适应：同行相邻片段起始 x 的中位间距决定列切分阈值。
    let mut gaps = Vec::new();
    for row in &rows {
        for pair in row.windows(2) {
            let gap = pair[1].x - pair[0].x;
            if gap > 0.01 {
                gaps.push(gap);
            }
        }
    }
    let median_gap = median(&mut gaps).unwrap_or(median_size * 5.0);
    let cell_gap = (median_size * 1.2).max(median_gap * 0.4);

    // 先按起始 x 间距切成单元格，并保留每个单元格的起始 x；单元格内的跨行片段补一个空格。
    let mut split_rows: Vec<Vec<(f64, String)>> = Vec::with_capacity(rows.len());
    for row in rows {
        budget.consume_row()?;
        let mut cells: Vec<(f64, String)> = Vec::new();
        let mut previous: Option<&PdfTextRun> = None;
        for run in row {
            let starts_new_cell = previous
                .map(|value| run.x - value.x > cell_gap)
                .unwrap_or(true);
            if starts_new_cell {
                cells.push((run.x, String::new()));
            } else if let (Some(previous), Some((_, text))) = (previous, cells.last_mut()) {
                if (previous.y - run.y).abs() > 0.1 && !text.is_empty() {
                    text.push(' ');
                }
            }
            if let Some((_, text)) = cells.last_mut() {
                text.push_str(&run.text);
            }
            previous = Some(run);
        }
        for (_, text) in &cells {
            if text.chars().count() > MAX_PDF_CELL_CHARS {
                return Err(PdfValidationError::too_large(
                    "PDF cell text exceeds the supported budget",
                ));
            }
        }
        split_rows.push(cells);
    }

    let rows = align_rows(
        split_rows,
        cell_gap,
        header,
        MAX_PDF_CELLS.saturating_sub(budget.cells),
    )?;
    for row in &rows {
        for cell in row {
            budget.consume_cell(cell.chars().count())?;
        }
    }
    Ok(rows)
}

/// 专用解析以来源验证过的完整表头为列模板；无来源策略的公共文本网格接口保留众数宽度兼容。
///
/// 表头与数据列在源文件里并不总是严格同 x（中文表头常居中），缺失单元格也不会留下空文本对象，
/// 因此这里用「就近单调匹配 + 超过容忍度丢弃」补齐列位：缺列补空串，混入表体的页脚文本被丢弃，
/// 避免整行错位后把余额当成交易金额。
fn align_rows(
    split_rows: Vec<Vec<(f64, String)>>,
    cell_gap: f64,
    header: Option<HeaderPredicate>,
    remaining_cells: usize,
) -> Result<Vec<Vec<String>>, PdfValidationError> {
    let to_text = |row: &[(f64, String)]| -> Vec<String> {
        row.iter().map(|(_, text)| text.clone()).collect()
    };
    if split_rows.is_empty() {
        return Ok(Vec::new());
    }
    let template_index = if let Some(is_header) = header {
        let candidates = split_rows
            .iter()
            .enumerate()
            .filter(|(_, row)| is_header(&to_text(row)))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let Some(&first) = candidates.first() else {
            return Ok(Vec::new());
        };
        let template = &split_rows[first];
        if template.len() < 2
            || candidates.iter().skip(1).any(|&index| {
                let row = &split_rows[index];
                row.len() != template.len()
                    || row
                        .iter()
                        .zip(template)
                        .any(|((x, text), (tx, tt))| text != tt || (x - tx).abs() > 0.5)
            })
        {
            return Ok(Vec::new());
        }
        first
    } else {
        // Preserve the public, source-neutral text-grid API. Bank imports always
        // supply their verified header predicate before any width reduction.
        let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
        for row in &split_rows {
            if row.len() >= 2 {
                *counts.entry(row.len()).or_default() += 1;
            }
        }
        let width = counts
            .iter()
            .max_by_key(|(width, count)| (**count, **width))
            .map(|(width, _)| *width)
            .unwrap_or(0);
        let Some(index) = split_rows.iter().position(|row| row.len() == width) else {
            return Ok(split_rows.iter().map(|row| to_text(row)).collect());
        };
        index
    };
    let template = &split_rows[template_index];
    let width = template.len();
    if width < 2 {
        return Ok(split_rows.iter().map(|row| to_text(row)).collect());
    }
    let first_row = if header.is_some() { template_index } else { 0 };
    // Check the padded matrix before allocating it, not only after materialization.
    if width > remaining_cells / (split_rows.len() - first_row) {
        return Err(PdfValidationError::too_large(
            "PDF cell count exceeds the supported budget",
        ));
    }
    let anchors = template.iter().map(|(x, _)| *x).collect::<Vec<f64>>();
    // 每一列的可接受范围是到相邻列中点为止：右对齐金额列允许漂移，混入表体的页眉/页脚文本会被拒绝。
    let tolerances = (0..anchors.len())
        .map(|index| {
            let left = index
                .checked_sub(1)
                .map(|previous| (anchors[index] - anchors[previous]).abs());
            let right = anchors
                .get(index + 1)
                .map(|next| (next - anchors[index]).abs());
            match (left, right) {
                (Some(left), Some(right)) => (left.min(right) * 0.5).max(cell_gap * 0.25),
                (Some(only), None) | (None, Some(only)) => (only * 0.5).max(cell_gap * 0.25),
                (None, None) => cell_gap,
            }
        })
        .collect::<Vec<f64>>();

    let mut grid = Vec::with_capacity(split_rows.len());
    for row in &split_rows[first_row..] {
        let mut cells: Vec<Option<String>> = vec![None; width];
        let mut cell_index = 0usize;
        let mut anchor_index = 0usize;
        while cell_index < row.len() && anchor_index < anchors.len() {
            let (x, text) = &row[cell_index];
            let tolerance = tolerances.get(anchor_index).copied().unwrap_or(cell_gap);
            let distance = (anchors[anchor_index] - x).abs();
            if distance <= tolerance {
                match cells.get_mut(anchor_index) {
                    Some(Some(existing)) => {
                        if !existing.is_empty() && !text.is_empty() {
                            existing.push(' ');
                        }
                        existing.push_str(text);
                    }
                    Some(slot) => *slot = Some(text.clone()),
                    None => {}
                }
                cell_index += 1;
                anchor_index += 1;
                continue;
            }
            // 当前格在本列放不下：若下一格更贴合本列，说明当前格是混入表体的页脚/页眉文本，丢弃它。
            let next_cell_fits = row
                .get(cell_index + 1)
                .map(|(next_x, _)| (anchors[anchor_index] - next_x).abs() <= tolerance)
                .unwrap_or(false);
            if next_cell_fits {
                cell_index += 1;
            } else {
                anchor_index += 1;
            }
        }
        grid.push(
            cells
                .into_iter()
                .map(|value| value.unwrap_or_default())
                .collect::<Vec<String>>(),
        );
    }
    Ok(grid)
}

fn number(object: &Object) -> Option<f64> {
    match object {
        Object::Real(value) => Some(f64::from(*value)),
        Object::Integer(value) => Some(*value as f64),
        _ => None,
    }
}

fn matrix(operands: &[Object]) -> Option<Matrix> {
    let values = operands.iter().filter_map(number).collect::<Vec<f64>>();
    if values.len() != 6 {
        return None;
    }
    Some(Matrix {
        a: values[0],
        b: values[1],
        c: values[2],
        d: values[3],
        e: values[4],
        f: values[5],
    })
}

fn pair(operands: &[Object]) -> Option<(f64, f64)> {
    let values = operands.iter().filter_map(number).collect::<Vec<f64>>();
    if values.len() != 2 {
        return None;
    }
    Some((values[0], values[1]))
}

fn device_position(ctm: Matrix, text_matrix: Matrix) -> (f64, f64) {
    (
        text_matrix.e * ctm.a + text_matrix.f * ctm.c + ctm.e,
        text_matrix.e * ctm.b + text_matrix.f * ctm.d + ctm.f,
    )
}

/// 按字体编码解码 Tj/TJ 操作数；CID 字体依赖 PDF 内嵌的 ToUnicode CMap。
fn decode_operands(operands: &[Object], encoding: Option<&Encoding>) -> (String, bool) {
    let mut text = String::new();
    let mut failed = false;
    for operand in operands {
        failed |= collect_text(operand, encoding, &mut text);
    }
    (text, failed)
}

fn collect_text(operand: &Object, encoding: Option<&Encoding>, output: &mut String) -> bool {
    match operand {
        Object::String(bytes, _) if !bytes.is_empty() => {
            match encoding.map(|encoding| encoding.bytes_to_string(bytes)) {
                Some(Ok(decoded)) if !decoded.is_empty() => {
                    output.push_str(&decoded);
                    false
                }
                _ => true,
            }
        }
        Object::Array(items) => {
            let mut failed = false;
            for item in items {
                failed |= collect_text(item, encoding, output);
            }
            failed
        }
        _ => false,
    }
}

/// 估算一段文本的横向宽度（CJK 按一个全角、其余按半个全角），只用于同一单元格内的原文推进。
fn estimate_width(text: &str, size: f64) -> f64 {
    let factor = text
        .chars()
        .map(|character| if character.is_ascii() { 0.5 } else { 1.0 })
        .sum::<f64>();
    size.max(0.0) * factor
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    Some(median_of_slice(values))
}

fn median_of_slice(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values[values.len() / 2]
}

/// 测试专用：直接用已组好的网格构造文档，避免为单元测试引入真实 PDF 依赖。
#[cfg(test)]
pub(crate) fn test_document(pages: Vec<Vec<Vec<String>>>) -> PreparedPdfDocument {
    PreparedPdfDocument {
        unaligned_pages: pages.clone(),
        pages,
        ..Default::default()
    }
}

#[cfg(test)]
type TestPositionedPage<'a> = Vec<Vec<(f64, f64, &'a str)>>;

#[cfg(test)]
pub(crate) fn test_positioned_document(pages: Vec<TestPositionedPage<'_>>) -> PreparedPdfDocument {
    let positioned_pages = pages
        .into_iter()
        .map(|page| {
            page.into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|(x, y, text)| PdfTextRun {
                            x,
                            y,
                            size: 10.0,
                            text: text.to_owned(),
                        })
                        .collect()
                })
                .collect()
        })
        .collect();
    PreparedPdfDocument {
        positioned_pages,
        ..Default::default()
    }
}

/// 测试专用：生成一份带 RC4 打开口令的最小 PDF。
#[cfg(test)]
pub(crate) fn test_password_protected_pdf(password: &str) -> Vec<u8> {
    synthetic_pdf(&[(100.0, 700.0, "secret")], Some(password), None)
}

/// 测试专用：生成一份无口令的最小 PDF。
#[cfg(test)]
pub(crate) fn test_plain_pdf() -> Vec<u8> {
    synthetic_pdf(&[(100.0, 700.0, "plain")], None, None)
}

/// 生成最小可用 PDF：页内按 (x, y) 写入文本片段，可选 RC4 打开口令。
#[cfg(test)]
fn synthetic_pdf(
    runs: &[(f64, f64, &str)],
    password: Option<&str>,
    rotate: Option<i64>,
) -> Vec<u8> {
    let mut document = Document::with_version("1.5");
    let pages_id = document.new_object_id();
    let font_id = document.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Courier",
    });
    let resources_id = document.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let mut operations = Vec::new();
    if rotate.is_some() {
        // 与真实工行导出一致：内容流先整体旋转 90°，页面再声明 /Rotate。
        operations.push(Operation::new(
            "cm",
            vec![
                Object::Real(0.0),
                Object::Real(1.0),
                Object::Real(-1.0),
                Object::Real(0.0),
                Object::Real(595.0),
                Object::Real(0.0),
            ],
        ));
    }
    for (x, y, text) in runs {
        operations.push(Operation::new("BT", vec![]));
        operations.push(Operation::new(
            "Tf",
            vec![Object::Name(b"F1".to_vec()), Object::Real(10.0)],
        ));
        operations.push(Operation::new(
            "Tm",
            vec![
                Object::Real(1.0),
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(1.0),
                Object::Real(*x as f32),
                Object::Real(*y as f32),
            ],
        ));
        operations.push(Operation::new("Tj", vec![Object::string_literal(*text)]));
        operations.push(Operation::new("ET", vec![]));
    }
    let content = Content { operations }.encode().expect("encode content");
    let content_id = document.add_object(Stream::new(dictionary! {}, content));
    let page_id = document.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(595),
            Object::Integer(842),
        ],
        "Rotate" => Object::Integer(rotate.unwrap_or(0)),
    });
    document.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => Object::Integer(1),
        }),
    );
    let catalog_id = document.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    document.trailer.set("Root", catalog_id);
    if let Some(password) = password {
        document.trailer.set(
            "ID",
            vec![
                Object::string_literal("id-1"),
                Object::string_literal("id-2"),
            ],
        );
        let state = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
            document: &document,
            owner_password: password,
            user_password: password,
            key_length: 128,
            permissions: lopdf::Permissions::all(),
        })
        .expect("encryption state");
        document.encrypt(&state).expect("encrypt document");
    }
    let mut buffer = Vec::new();
    document.save_to(&mut buffer).expect("save pdf");
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(x: f64, y: f64, text: &str) -> PdfTextRun {
        PdfTextRun {
            x,
            y,
            size: 7.0,
            text: text.to_string(),
        }
    }

    #[test]
    fn header_aligned_padding_counts_toward_cell_budget() {
        let runs = vec![
            run(100., 700., "date"),
            run(240., 700., "amount"),
            run(380., 700., "party"),
            run(520., 700., "account"),
            run(100., 680., "2026-01-01"),
            run(240., 680., "-10"),
            run(520., 680., "SYNTHETIC"),
        ];
        let header: HeaderPredicate = |row| row.first().map(String::as_str) == Some("date");
        let mut budget = PdfBudget {
            cells: MAX_PDF_CELLS - 7,
            ..Default::default()
        };
        assert_eq!(
            layout_rows(&runs, &mut budget, Some(header))
                .unwrap_err()
                .kind(),
            PdfValidationErrorKind::TooLarge
        );
        let mut budget = PdfBudget {
            cells: MAX_PDF_CELLS - 8,
            ..Default::default()
        };
        let rows = layout_rows(&runs, &mut budget, Some(header)).unwrap();
        assert_eq!(rows[1], ["2026-01-01", "-10", "", "SYNTHETIC"]);
        assert_eq!(budget.cells, MAX_PDF_CELLS);
    }

    #[test]
    fn layout_merges_stacked_date_and_time_into_one_cell() {
        let runs = vec![
            run(94.61, 531.99, "交易日期"),
            run(165.06, 531.99, "账号"),
            run(346.48, 531.99, "摘要"),
            run(91.11, 517.49, "2011-11-19"),
            run(94.61, 510.49, "10:05:30"),
            run(138.81, 513.99, "4402085401104152143"),
            run(346.48, 513.99, "开户"),
        ];
        let mut budget = PdfBudget::default();
        let rows = layout_rows(&runs, &mut budget, None).expect("rows");

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], vec!["交易日期", "账号", "摘要"]);
        assert_eq!(
            rows[1],
            vec!["2011-11-19 10:05:30", "4402085401104152143", "开户"]
        );
    }

    #[test]
    fn layout_keeps_adjacent_fragments_in_one_cell_without_separator() {
        let runs = vec![
            run(100.0, 700.0, "中国工商"),
            run(128.0, 700.0, "银行"),
            run(200.0, 700.0, "ICBC"),
        ];
        let mut budget = PdfBudget::default();
        let rows = layout_rows(&runs, &mut budget, None).expect("rows");

        assert_eq!(rows, vec![vec!["中国工商银行", "ICBC"]]);
    }

    #[test]
    fn type_three_font_prefers_bounded_explicit_unicode_to_glyph_names() {
        let mut document = Document::with_version("1.5");
        let cmap = br"/CIDInit /ProcSet findresource begin 12 dict begin begincmap
/CMapType 2 def
1 begincodespacerange
<00> <FF>
endcodespacerange
1 beginbfchar
<41> <4e2d>
endbfchar
endcmap CMapName currentdict /CMap defineresource pop end end";
        let map = document.add_object(Stream::new(dictionary! {}, cmap.to_vec()));
        let mut font = dictionary! {
            "Type" => "Font", "Subtype" => "Type3", "Encoding" => "WinAnsiEncoding",
            "ToUnicode" => map,
        };
        assert_eq!(
            resolve_page_font(&font, &document)
                .unwrap()
                .bytes_to_string(b"A")
                .unwrap(),
            "中"
        );
        font.set("ToUnicode", Object::Null);
        assert!(resolve_page_font(&font, &document).is_none());
        font.remove(b"ToUnicode");
        assert_eq!(
            resolve_page_font(&font, &document)
                .unwrap()
                .bytes_to_string(b"A")
                .unwrap(),
            "A"
        );
    }

    #[test]
    fn table_specific_alignment_can_reject_without_cropping_visual_lines() {
        let bytes = synthetic_pdf(
            &[
                (100.0, 700.0, "Cover title"),
                (100.0, 680.0, "Date"),
                (300.0, 679.5, "Amount"),
                (100.0, 661.0, "2026-01-01"),
                (300.0, 659.5, "100.00"),
                (160.0, 654.0, "continuation"),
            ],
            None,
            None,
        );
        let document = prepare_pdf_document_with_header(&bytes, None, Some(|_| false)).unwrap();
        assert!(document.pages().is_empty());
        assert_eq!(
            document.unaligned_pages()[0],
            [
                vec!["Cover title".to_string()],
                vec!["Date".to_string(), "Amount".to_string()],
                vec!["2026-01-01".to_string(), "100.00".to_string()],
                vec!["continuation".to_string()],
            ]
        );
        let runs = &document.positioned_pages()[0][2];
        assert_eq!((runs[0].x, runs[0].y, runs[1].x), (100.0, 661.0, 300.0));
        let mut budgets = PdfBudget {
            cells: MAX_PDF_CELLS,
            ..Default::default()
        };
        assert_eq!(
            unaligned_rows(runs, &mut budgets).unwrap_err().kind(),
            PdfValidationErrorKind::TooLarge
        );
    }

    #[test]
    fn dedicated_pdf_rejects_a_visible_table_with_an_unread_form() {
        let bytes = synthetic_pdf(&[(100.0, 700.0, "visible table")], None, None);
        let mut pdf = Document::load_mem(&bytes).unwrap();
        let page_id = *pdf.get_pages().values().next().unwrap();
        let mut content = pdf.get_page_content(page_id);
        content.extend_from_slice(b"\n/Embedded Do\n");
        let content_id = pdf.add_object(Stream::new(dictionary! {}, content));
        let form = pdf.add_object(Stream::new(
            dictionary! { "Type" => "XObject", "Subtype" => "Form" },
            b"BT (unread transaction) Tj ET".to_vec(),
        ));
        let resources_id = pdf
            .get_dictionary(page_id)
            .unwrap()
            .get(b"Resources")
            .unwrap()
            .as_reference()
            .unwrap();
        pdf.get_dictionary_mut(resources_id)
            .unwrap()
            .set("XObject", dictionary! {"Embedded" => form});
        pdf.get_dictionary_mut(page_id)
            .unwrap()
            .set("Contents", content_id);
        let mut file = Vec::new();
        pdf.save_to(&mut file).unwrap();
        let prepared = prepare_pdf_document_with_header(&file, None, Some(|_| true)).unwrap();
        assert!(prepared.pages().is_empty());
        assert!(prepared.positioned_pages().is_empty());
        let parsed =
            crate::parse_dedicated_import_bytes_with_decision("statement.pdf", &file, "auto");
        assert!(parsed.parsed.is_none());
    }

    #[test]
    fn layout_orders_rows_from_top_to_bottom() {
        let runs = vec![
            run(10.0, 100.0, "第三行"),
            run(10.0, 300.0, "第一行"),
            run(10.0, 200.0, "第二行"),
        ];
        let mut budget = PdfBudget::default();
        let rows = layout_rows(&runs, &mut budget, None).expect("rows");

        assert_eq!(rows, vec![vec!["第一行"], vec!["第二行"], vec!["第三行"]]);
    }

    #[test]
    fn reads_plain_pdf_into_a_positional_grid() {
        let bytes = synthetic_pdf(
            &[
                (100.0, 700.0, "Trade Date"),
                (300.0, 700.0, "Amount"),
                (100.0, 680.0, "2026-01-01"),
                (300.0, 680.0, "+100.00"),
            ],
            None,
            None,
        );
        let prepared = prepare_pdf_document(&bytes, None).expect("prepared pdf");

        assert_eq!(prepared.page_count(), 1);
        assert_eq!(
            prepared.pages()[0],
            vec![
                vec!["Trade Date".to_string(), "Amount".to_string()],
                vec!["2026-01-01".to_string(), "+100.00".to_string()],
            ]
        );
    }

    #[test]
    fn reads_password_protected_pdf_only_with_the_supplied_password() {
        let bytes = synthetic_pdf(&[(100.0, 700.0, "secret")], Some("fixture-pass"), None);

        let error = prepare_pdf_document(&bytes, None).expect_err("password required");
        assert_eq!(error.kind(), PdfValidationErrorKind::Encrypted);

        let error = prepare_pdf_document(&bytes, Some("000000")).expect_err("wrong password");
        assert_eq!(error.kind(), PdfValidationErrorKind::Encrypted);

        let prepared =
            prepare_pdf_document(&bytes, Some("fixture-pass")).expect("opened with password");
        assert_eq!(prepared.pages()[0], vec![vec!["secret".to_string()]]);
    }

    #[test]
    fn drops_intruding_footer_text_but_keeps_the_row_aligned() {
        let runs = vec![
            run(94.61, 531.99, "交易日期"),
            run(165.06, 531.99, "账号"),
            run(346.48, 531.99, "摘要"),
            run(91.11, 517.49, "2011-11-19"),
            run(165.06, 513.99, "4402085401104152143"),
            run(346.48, 513.99, "开户"),
            run(28.0, 495.99, "中国工商银行 61617876 2026-10-09"),
            run(91.11, 495.99, "2011-11-21"),
            run(165.06, 495.99, "4402085401104152143"),
            run(346.48, 495.99, "跨行"),
        ];
        let mut budget = PdfBudget::default();
        let rows = layout_rows(&runs, &mut budget, None).expect("rows");

        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[2],
            vec!["2011-11-21", "4402085401104152143", "跨行"],
            "footer text must not shift the row"
        );
    }

    #[test]
    fn pads_rows_whose_cell_is_missing_in_the_source() {
        let runs = vec![
            run(94.61, 531.99, "交易日期"),
            run(165.06, 531.99, "账号"),
            run(346.48, 531.99, "摘要"),
            run(383.09, 531.99, "地区"),
            run(91.11, 517.49, "2011-11-19"),
            run(165.06, 513.99, "4402085401104152143"),
            run(346.48, 513.99, "开户"),
            run(383.09, 513.99, "4402"),
            run(91.11, 499.49, "2011-11-21"),
            run(165.06, 495.99, "4402085401104152143"),
            run(383.09, 495.99, "4402"),
        ];
        let mut budget = PdfBudget::default();
        let rows = layout_rows(&runs, &mut budget, None).expect("rows");

        assert_eq!(
            rows[2],
            vec!["2011-11-21", "4402085401104152143", "", "4402"],
            "missing 摘要 cell must stay empty instead of shifting the row"
        );
    }

    #[test]
    fn applies_page_rotation_before_rebuilding_rows() {
        // 与真实工行导出同形：内容流整体旋转 90°，页面再声明 /Rotate 90，最终必须还原成正常表格。
        // 内置标准字体无法表达中文，因此这里用 ASCII 采样验证几何还原，中文解码依赖 ToUnicode CMap。
        let bytes = synthetic_pdf(
            &[
                (94.61, 531.99, "Trade Date"),
                (165.06, 531.99, "Account"),
                (91.11, 517.49, "2011-11-19"),
                (94.61, 510.49, "10:05:30"),
                (165.06, 513.99, "4402085401104152143"),
            ],
            None,
            Some(90),
        );
        let prepared = prepare_pdf_document(&bytes, None).expect("prepared pdf");

        assert_eq!(
            prepared.pages()[0],
            vec![
                vec!["Trade Date".to_string(), "Account".to_string()],
                vec![
                    "2011-11-19 10:05:30".to_string(),
                    "4402085401104152143".to_string()
                ],
            ]
        );
    }

    #[test]
    fn accepts_password_for_plain_documents_and_rejects_foreign_bytes() {
        let bytes = synthetic_pdf(&[(100.0, 700.0, "hello")], None, None);
        assert!(prepare_pdf_document(&bytes, Some("ignored")).is_ok());

        let error = prepare_pdf_document(b"not a pdf at all", None).expect_err("rejected");
        assert_eq!(error.kind(), PdfValidationErrorKind::Invalid);
    }

    #[test]
    fn refuses_oversized_input_and_page_budgets() {
        let oversized = vec![0u8; MAX_SPREADSHEET_INPUT_BYTES + 1];
        let error = prepare_pdf_document(&oversized, None).expect_err("rejected");
        assert_eq!(error.kind(), PdfValidationErrorKind::TooLarge);

        let mut budget = PdfBudget {
            pages: MAX_PDF_PAGES,
            ..Default::default()
        };
        let error = budget.consume_page().expect_err("rejected");
        assert_eq!(error.kind(), PdfValidationErrorKind::TooLarge);

        let mut budget = PdfBudget::default();
        let error = budget
            .consume_cell(MAX_PDF_CELL_CHARS + 1)
            .expect_err("rejected");
        assert_eq!(error.kind(), PdfValidationErrorKind::TooLarge);

        let mut budget = PdfBudget {
            chars: MAX_PDF_TOTAL_TEXT_CHARS,
            ..Default::default()
        };
        assert!(budget.consume_text(1).is_err());
    }
}
