// 中文导读：账单解析层，负责 provider 检测、RawBill 采集和 StandardBill 标准化。
// 维护重点：只保留来源识别、字段清洗和 parser_tags，不写入导入 staging、分类、账户或数据库。
// 不变式：解析结果的金额、时间、类型和来源标签必须在进入导入管线前保持可复核的原始来源语义。

use bill_analyser_core::{parse_bill_datetime, Money};

use crate::{
    pdf::PdfTextRun, post_process::post_process_complete_statement, post_process_raw_bills,
    RawBill, StandardBill,
};

use super::amount::{legacy_positive_table_amount, legacy_signed_table_amount, StatementAmount};
use super::bank_text::{BankTextSource, ABC_CREDIT_COLUMNS, ABC_DEBIT_COLUMNS};
use super::common::{self, contains_all_text, get, rows_to_maps, HeaderText, RowMap};
use super::types::DedicatedParserInput;

/// 解析农业银行导出文件，按扩展名分派文本或表格解析分支。
#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse",
        "business operation entered"
    );
    let suffix = input.suffix();
    match suffix {
        "csv" | "txt" => parse_csv(input.legacy_text()),
        "xlsx" | "xls" => parse_sheet(input),
        "pdf" => parse_pdf(input).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// 解析农业银行 CSV/TXT 内容，兼容常见中文表头和少数字形差异。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_csv(text: &str) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_csv",
        "business operation entered"
    );
    // A bank name in the counterparty fields cannot override a BOC statement title.
    if super::boc::debit_table(text).is_some() {
        return Vec::new();
    }
    let Some(rows) = BankTextSource::Abc.csv_records(
        text,
        |text| {
            let probe = text.lines().take(15).collect::<Vec<_>>().join("\n");
            probe.contains("农业银行")
                || contains_all_text(&probe, &["交易日期", "交易时间", "收入金额", "支出金额"])
                || contains_all_text(&probe, &["交易日期", "交易金额", "对手信息"])
        },
        |line| BankTextSource::Abc.has_date_header_fragment(HeaderText::Text(line)),
    ) else {
        return Vec::new();
    };
    post_process_raw_bills("abc", &rows.iter().filter_map(raw_abc).collect::<Vec<_>>())
}

/// 解析农业银行 Excel/HTML 表格，先用来源关键词排除非农行文件。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_sheet(input: &DedicatedParserInput<'_>) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "parse_sheet",
        "business operation entered"
    );
    let Some(spreadsheet) = input.spreadsheet() else {
        return Vec::new();
    };
    let rows = spreadsheet.rows();
    if rows.is_empty() {
        return Vec::new();
    }
    if !spreadsheet.contains("农业银行")
        && !spreadsheet.contains("农业银⾏")
        && !spreadsheet.contains_all(&["交易日期", "交易时间", "交易金额"])
        && !spreadsheet.contains_all(&["交易日期", "交易时间", "收入金额", "支出金额"])
    {
        return Vec::new();
    }
    let maps = rows_to_maps(rows, |row| {
        BankTextSource::Abc.has_date_header_fragment(HeaderText::Cells(row))
    });
    post_process_raw_bills("abc", &maps.iter().filter_map(raw_abc).collect::<Vec<_>>())
}

const PDF_TITLE: &str = "中国农业银行账户活期交易明细清单";
const PDF_COLUMNS: [&str; 9] = [
    "交易日期",
    "交易时间",
    "交易摘要",
    "交易金额",
    "本次余额",
    "对手信息",
    "日志号",
    "交易渠道",
    "交易附言",
];

fn pdf_cells(row: &[PdfTextRun], anchors: &[f64]) -> Option<[String; 9]> {
    let mut cells: [String; 9] = Default::default();
    for run in row {
        let (index, anchor) = common::nearest_pdf_column(run.x, anchors)?;
        // This export left-aligns both headings and data, including wrap lines.
        if (run.x - anchor).abs() > 4.0 {
            return None;
        }
        cells[index].push_str(&run.text);
    }
    Some(cells)
}

fn parse_pdf(input: &DedicatedParserInput<'_>) -> Option<Vec<StandardBill>> {
    let mut raws = Vec::new();
    for page in input.pdf_document()?.positioned_pages() {
        if page.is_empty() {
            continue;
        }
        let (header, anchors) = common::unique_pdf_header(page, &PDF_COLUMNS, None)?;
        let preamble = page[..header]
            .iter()
            .map(|row| common::compact_pdf_metadata(row))
            .collect::<Vec<_>>();
        if !preamble.iter().any(|row| row == PDF_TITLE)
            || !preamble.iter().any(|row| row.starts_with("币种:人民币"))
        {
            return None;
        }
        let mut pending: Option<(f64, [String; 9])> = None;
        let mut footer_seen = false;
        for row in &page[header + 1..] {
            let y = row.first()?.y;
            let compact = row
                .iter()
                .flat_map(|run| common::statement_chars_without_whitespace(&run.text))
                .collect::<String>();
            // The export ends the transaction area with a standard reference note.
            if row.len() == 1
                && pending.as_ref().is_some_and(|(start, _)| *start - y > 9.0)
                && compact.starts_with("该交易明细")
                && compact.ends_with("仅供参考")
                && !footer_seen
            {
                footer_seen = true;
                continue;
            }
            let cells = pdf_cells(row, &anchors);
            // A geometrically valid continuation can itself contain page words.
            if !footer_seen {
                if let (Some((start, previous)), Some(cells)) = (pending.as_mut(), cells.as_ref()) {
                    if (2.0..=9.0).contains(&(*start - y))
                        && cells
                            .iter()
                            .enumerate()
                            .all(|(i, cell)| matches!(i, 5 | 8) || cell.is_empty())
                    {
                        append_pdf_wrap(&mut previous[8], &cells[8]);
                        continue;
                    }
                }
            }
            if footer_seen
                && row.len() == 1
                && pending.as_ref().is_some_and(|(start, _)| *start - y > 9.0)
                && is_pdf_page_marker(&compact)
            {
                continue;
            }
            if footer_seen {
                return None;
            }
            let cells = cells?;
            if cells[0].is_empty() {
                return None;
            }
            if let Some((_, previous)) = pending.replace((y, cells)) {
                push_pdf_row(&mut raws, previous)?;
            }
        }
        if let Some((_, cells)) = pending {
            push_pdf_row(&mut raws, cells)?;
        } else {
            return None;
        }
    }
    post_process_complete_statement("abc", &raws)
}

fn is_pdf_page_marker(compact: &str) -> bool {
    let Some((current, total)) = compact
        .strip_prefix('第')
        .and_then(|text| text.strip_suffix('页'))
        .and_then(|text| {
            text.split_once("页共")
                .or_else(|| text.split_once("页，共"))
        })
    else {
        return false;
    };
    if !current.bytes().all(|ch| ch.is_ascii_digit())
        || !total.bytes().all(|ch| ch.is_ascii_digit())
    {
        return false;
    }
    matches!((current.parse::<u64>(), total.parse::<u64>()), (Ok(current), Ok(total)) if current > 0 && current <= total)
}

fn append_pdf_wrap(value: &mut String, continuation: &str) {
    if !continuation.is_empty() {
        if !value.is_empty() {
            value.push(' ');
        }
        value.push_str(continuation);
    }
}

fn push_pdf_row(raws: &mut Vec<RawBill>, cells: [String; 9]) -> Option<()> {
    let [date, time, summary, amount, balance, _, log, channel, remark] = cells;
    if date.len() != 8
        || !date.bytes().all(|ch| ch.is_ascii_digit())
        || log.len() != 10
        || !log.bytes().all(|ch| ch.is_ascii_alphanumeric())
    {
        return None;
    }
    // Missing clock and an explicitly observed midnight are different evidence.
    let mut trade_time = format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]);
    if !time.is_empty() {
        if time.len() != 6 || !time.bytes().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        trade_time.push_str(&format!(" {}:{}:{}", &time[..2], &time[2..4], &time[4..]));
    }
    if parse_bill_datetime(&trade_time).is_none() || !amount.starts_with(['+', '-']) {
        return None;
    }
    let amount = StatementAmount::PlainCents.parse(&amount)?;
    StatementAmount::PlainCents.parse(&balance)?; // Never substitute the running balance for movement.
                                                  // The export includes genuine zero-amount informational records. Validate
                                                  // those rows too, but do not send them to the ledger as money movement.
    if amount == Money::ZERO {
        return Some(());
    }
    raws.push(RawBill {
        trade_time,
        summary,
        description: remark,
        payment_method: channel,
        channel: "农业银行".to_string(),
        transaction_type: if amount.is_positive() {
            "收入"
        } else {
            "支出"
        }
        .to_string(),
        amount: amount.to_yuan_string(),
        // The compound opponent cell includes account data, and the bare packet
        // log is not a unique transaction identifier across exports.
        ..Default::default()
    });
    Some(())
}

/// 将农业银行表格行映射为 RawBill，并从收支列或单金额列推断方向。
#[tracing::instrument(level = "debug", skip_all)]
fn raw_abc(row: &RowMap) -> Option<RawBill> {
    let mut date = get(row, BankTextSource::Abc.date_columns());
    let time = get(row, &["交易时间"]);
    if !date.is_empty() && !time.is_empty() {
        date = format!("{date} {time}");
    }
    if date.is_empty() {
        return None;
    }
    // 先按元文本选列；未证实的正金额拒绝本行，不改采后续列。
    let (amount, transaction_type) = if let Some(amount) =
        legacy_positive_table_amount(&get(row, &ABC_CREDIT_COLUMNS)).ok()?
    {
        (amount, "收入")
    } else if let Some(amount) = legacy_positive_table_amount(&get(row, &ABC_DEBIT_COLUMNS)).ok()? {
        (amount, "支出")
    } else {
        let single = legacy_signed_table_amount(&get(row, BankTextSource::Abc.amount_columns()))?;
        (
            single.magnitude,
            if single.negative { "支出" } else { "收入" },
        )
    };
    Some(RawBill {
        trade_time: date,
        transaction_type: transaction_type.to_string(),
        counterparty: get(row, &["对方户名", "对方名称", "对⼿信息", "对方账号"]),
        description: get(row, &["交易用途", "用途", "摘要", "交易附⾔"]),
        summary: get(row, &["交易摘要"]),
        amount,
        channel: "农业银行".to_string(),
        ..Default::default()
    })
}

#[cfg(test)]
mod pdf_tests {
    use super::*;
    use crate::pdf::test_positioned_document;

    type Line = Vec<(f64, f64, &'static str)>;

    fn page(currency: &'static str) -> Vec<Line> {
        let mut header = PDF_COLUMNS.to_vec();
        header[6] = "日 志 号";
        let line = |y, cells: Vec<&'static str>| {
            cells
                .into_iter()
                .enumerate()
                .filter(|(_, text)| !text.is_empty())
                .map(|(i, text)| (50.0 + 45.0 * i as f64, y, text))
                .collect()
        };
        vec![
            vec![(195.0, 790.0, PDF_TITLE)],
            vec![(50.0, 770.0, currency)],
            line(745.0, header),
            line(
                725.0,
                vec![
                    "20280109",
                    "083012",
                    "测试支出",
                    "-11.25",
                    "200.53",
                    "不导出的对手字段",
                    "T000000001",
                    "示例渠道",
                    "合成附言",
                ],
            ),
            line(
                719.5,
                vec!["", "", "", "", "", "对手续行", "", "", "合成续行"],
            ),
            line(
                710.0,
                vec![
                    "20280109",
                    "",
                    "测试收入",
                    "+21.25",
                    "221.78",
                    "不导出的对手字段",
                    "0000000002",
                    "",
                    "",
                ],
            ),
            line(
                695.0,
                vec![
                    "20280109",
                    "",
                    "合成零额记录",
                    "+0.00",
                    "221.78",
                    "",
                    "0000000003",
                    "",
                    "",
                ],
            ),
            vec![(50.0, 60.0, "该交易明细为合成示例仅供参考")],
            vec![(260.0, 40.0, "第1页共1页")],
        ]
    }

    #[test]
    fn abc_pdf_preserves_wraps_signed_movement_and_blank_time() {
        let source = page("币种：人民币");
        let document = test_positioned_document(vec![source, vec![]]);
        let input = DedicatedParserInput::new("synthetic.pdf", &[], None, Some(&document));
        let bills = parse(&input);
        assert_eq!(bills.len(), 2);
        assert_eq!(
            (bills[0].amount.to_cents(), bills[1].amount.to_cents()),
            (-1125, 2125)
        );
        assert_eq!(bills[0].date, "2028-01-09 08:30:12");
        assert_eq!(bills[1].date, "2028-01-09 00:00:00");
        assert!(!bills[0].observed_date_only);
        assert!(bills[1].observed_date_only);
        let mut with_real_midnight = page("币种：人民币");
        with_real_midnight[3][1].2 = "000000";
        let document = test_positioned_document(vec![with_real_midnight]);
        let real_midnight = parse(&DedicatedParserInput::new(
            "synthetic.pdf",
            &[],
            None,
            Some(&document),
        ));
        assert_eq!(real_midnight[0].date, bills[1].date);
        assert!(!real_midnight[0].observed_date_only);
        assert!(bills[0].description.contains("合成附言 合成续行"));
        assert!(!bills[0].description.contains("不导出的对手字段"));
        assert!(bills[0].transaction_id.is_empty());
        assert!(bills.iter().all(|bill| bill.source_account_id == "abc"));
        assert!(super::super::cmbc::parse(&input).is_empty());
    }

    #[test]
    fn abc_pdf_wrap_page_words_are_not_footer() {
        let mut source = page("币种：人民币");
        source[4] = vec![(410.0, 719.5, "第1页合成附言")];
        let document = test_positioned_document(vec![source]);
        let input = DedicatedParserInput::new("synthetic.pdf", &[], None, Some(&document));
        let bills = parse(&input);
        assert_eq!(bills.len(), 2);
        assert!(bills[0].description.contains("合成附言 第1页合成附言"));
    }

    #[test]
    fn abc_pdf_page_footer_requires_complete_page_number() {
        let parse_page = |source| {
            let document = test_positioned_document(vec![source]);
            parse(&DedicatedParserInput::new(
                "synthetic.pdf",
                &[],
                None,
                Some(&document),
            ))
        };
        for marker in [
            "第1页共1页",
            "第 1 页 共 1 页",
            "第2页共3页",
            "第1页，共21页",
            "第 1 页 ， 共 21 页",
            "第21页，共21页",
        ] {
            let mut source = page("币种：人民币");
            source.last_mut().unwrap()[0].2 = marker;
            assert_eq!(parse_page(source).len(), 2, "{marker}");
        }
        for marker in [
            "第1页合成附言",
            "第1页",
            "第页共1页",
            "第1页共页",
            "第0页共1页",
            "第1页共0页",
            "第2页共1页",
            "第+1页共1页",
            "第１页共１页",
            "第1页共1页额外数据",
            "第1页,共21页",
            "第1页，，共21页",
            "第1页，共21页，",
            "第1页，共21页。",
            "第1页，共21页额外数据",
            "第0页，共21页",
            "第22页，共21页",
            "第1页，共0页",
            "第页，共21页",
            "第1页，共页",
            "第１页，共21页",
            "第+1页，共21页",
        ] {
            let mut before_note = page("币种：人民币");
            before_note.insert(7, vec![(260.0, 80.0, marker)]);
            assert!(parse_page(before_note).is_empty(), "{marker}");
            let mut after_note = page("币种：人民币");
            after_note.last_mut().unwrap()[0].2 = marker;
            assert!(parse_page(after_note).is_empty(), "{marker}");
        }
        let mut without_note = page("币种：人民币");
        without_note.remove(7);
        assert!(parse_page(without_note).is_empty());
    }

    #[test]
    fn abc_pdf_fails_closed_on_wrong_title_currency_or_bad_later_row() {
        let mut bad_title = page("币种：人民币");
        bad_title[0][0].2 = "其他银行账户交易明细";
        let mut bad_amount = page("币种：人民币");
        bad_amount[3][3].2 = "11.25";
        let mut bad_time = page("币种：人民币");
        bad_time[3][1].2 = "603012";
        let mut short_time = page("币种：人民币");
        short_time[3][1].2 = "83012";
        let mut bad_header = page("币种：人民币");
        bad_header[2][4].2 = "其他余额";
        for bad in [
            page("币种：外币"),
            bad_title,
            bad_amount,
            bad_time,
            short_time,
            bad_header,
        ] {
            let document = test_positioned_document(vec![page("币种：人民币"), bad]);
            assert!(parse(&DedicatedParserInput::new(
                "synthetic.pdf",
                &[],
                None,
                Some(&document)
            ))
            .is_empty());
        }
    }
}
