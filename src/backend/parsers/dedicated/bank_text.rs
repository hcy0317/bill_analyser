use super::common::{
    csv_record_maps, csv_records_from_matching_header, detect_delimiter, HeaderText, RowMap,
};

pub(super) const ABC_CREDIT_COLUMNS: [&str; 3] = ["收入金额", "转入金额", "收⼊⾦额"];
pub(super) const ABC_DEBIT_COLUMNS: [&str; 3] = ["支出金额", "转出金额", "⽀出⾦额"];
pub(super) const CMBC_CREDIT_COLUMN: &str = "存入金额";
pub(super) const CMBC_DEBIT_COLUMN: &str = "支出金额";
pub(super) const ICBC_TRANSACTION_REF_COLUMN: &str = "交易流水号";

const TRANSACTION_AMOUNT_COLUMN: &str = "交易金额";
const AMOUNT_COLUMN: &str = "金额";
const ICBC_INCOME_EXPENSE_AMOUNT_COLUMN: &str = "收入/支出金额";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BankTextSource {
    Icbc,
    Abc,
    Cmbc,
}

impl BankTextSource {
    pub(super) fn date_columns(self) -> &'static [&'static str] {
        match self {
            Self::Abc => &["交易日期", "交易⽇期", "记账日期"],
            Self::Cmbc => &["交易日期", "记账日期", "交易时间"],
            Self::Icbc => &["交易日期", "记账日期"],
        }
    }

    pub(super) fn amount_columns(self) -> &'static [&'static str] {
        match self {
            Self::Abc => &[TRANSACTION_AMOUNT_COLUMN, "交易⾦额", AMOUNT_COLUMN],
            Self::Cmbc => &[TRANSACTION_AMOUNT_COLUMN, AMOUNT_COLUMN],
            Self::Icbc => &[
                ICBC_INCOME_EXPENSE_AMOUNT_COLUMN,
                TRANSACTION_AMOUNT_COLUMN,
                AMOUNT_COLUMN,
            ],
        }
    }

    pub(super) fn has_date_header_fragment(self, header: HeaderText<'_>) -> bool {
        self.date_columns()
            .iter()
            .any(|&label| header.contains(label))
    }

    /// 精确账单抬头只从表头前的 CSV 记录获取；没有确证时保留原解析器的探测分支。
    pub(super) fn csv_records(
        self,
        text: &str,
        legacy_probe: impl FnOnce(&str) -> bool,
        legacy_header: impl FnMut(&str) -> bool,
    ) -> Option<Vec<RowMap<'static>>> {
        let optional_aliases: &[&str] = if self == Self::Icbc {
            &[ICBC_TRANSACTION_REF_COLUMN]
        } else {
            &[]
        };
        let mut tried = Vec::new();
        let mut best: Option<BankTextTable<'_>> = None;
        let mut offset = 0;
        for line in text.split_inclusive('\n') {
            let before = best.as_ref().map_or(u64::MAX, |table| table.header_offset);
            if offset > before {
                break;
            }
            offset += line.len() as u64;
            if !line.contains("金额") && !line.contains("⾦额") {
                continue;
            }
            // A physical line can suggest a delimiter, but only a logical record
            // in a well-formed preamble can decide where the table starts.
            let delimiter = detect_delimiter(line);
            if !line.contains(delimiter) || tried.contains(&delimiter) {
                continue;
            }
            tried.push(delimiter);
            if let Some(table) = bank_text_table(text, delimiter as u8, before) {
                best = Some(table);
            }
        }
        if let Some(mut table) = best {
            if table.conflicting_titles {
                return None;
            }
            if let Some(owner) = table.owner {
                if owner != self || !self.recognizes_header(&table.header) {
                    return None;
                }
                return csv_record_maps(
                    &table.header,
                    table.reader.records(),
                    &[],
                    optional_aliases,
                );
            }
        }
        if !legacy_probe(text) {
            return None;
        }
        csv_records_from_matching_header(text, legacy_header, &[], optional_aliases)
    }

    fn from_title(title: &str) -> Option<Self> {
        match title {
            "中国工商银行历史明细" => Some(Self::Icbc),
            "中国农业银行账户明细查询" => Some(Self::Abc),
            "中国民生银行股份有限公司个人账户对账单" => Some(Self::Cmbc),
            _ => None,
        }
    }

    fn recognizes_header(self, fields: &csv::StringRecord) -> bool {
        let has = |label| fields.iter().any(|field| field.trim() == label);
        match self {
            Self::Icbc => {
                has("对方户名")
                    && ((has("对方账号")
                        && ((has("交易日期") && has(TRANSACTION_AMOUNT_COLUMN))
                            || (has("记账日期") && has(AMOUNT_COLUMN))))
                        || (has("交易日期") && has(ICBC_INCOME_EXPENSE_AMOUNT_COLUMN)))
            }
            Self::Abc => {
                self.date_columns().iter().copied().any(has)
                    && ((has("交易时间")
                        && ABC_CREDIT_COLUMNS.into_iter().any(has)
                        && ABC_DEBIT_COLUMNS.into_iter().any(has))
                        || (self.amount_columns().iter().copied().any(has)
                            && ["对手信息", "对⼿信息"].into_iter().any(has)))
            }
            Self::Cmbc => {
                self.date_columns().iter().copied().any(has)
                    && ((self.amount_columns().iter().copied().any(has) && has("交易对手"))
                        || [CMBC_CREDIT_COLUMN, CMBC_DEBIT_COLUMN, "账户余额"]
                            .into_iter()
                            .all(has))
            }
        }
    }
}

/// The first plausible transaction header ends the preamble, even when the
/// header does not belong to the bank named in the title.
fn bank_text_header(fields: &csv::StringRecord) -> bool {
    let has_date = fields.iter().map(str::trim).any(|field| {
        BankTextSource::Abc.date_columns().contains(&field)
            || BankTextSource::Cmbc.date_columns().contains(&field)
    });
    has_date
        && fields.iter().map(str::trim).any(|field| {
            [
                BankTextSource::Abc.amount_columns(),
                BankTextSource::Cmbc.amount_columns(),
                BankTextSource::Icbc.amount_columns(),
                &ABC_CREDIT_COLUMNS,
                &ABC_DEBIT_COLUMNS,
                &[CMBC_CREDIT_COLUMN, CMBC_DEBIT_COLUMN],
            ]
            .into_iter()
            .any(|columns| columns.contains(&field))
        })
}

struct BankTextTable<'a> {
    header_offset: u64,
    header: csv::StringRecord,
    owner: Option<BankTextSource>,
    conflicting_titles: bool,
    reader: csv::Reader<&'a [u8]>,
}

// csv::Reader accepts quotes in unquoted fields and text after closing quotes.
// Neither can prove this is the right delimiter for the preamble and header.
fn bank_csv_quote_syntax(prefix: &[u8], delimiter: u8) -> bool {
    let mut bytes = prefix.iter().copied().peekable();
    let mut at_field_start = true;
    while let Some(byte) = bytes.next() {
        if byte != b'"' {
            at_field_start = byte == delimiter || matches!(byte, b'\r' | b'\n');
            continue;
        }
        if !at_field_start {
            return false;
        }
        loop {
            match bytes.next() {
                Some(b'"') if bytes.peek() == Some(&b'"') => {
                    bytes.next();
                }
                Some(b'"') => break,
                Some(_) => {}
                None => return false,
            }
        }
        if bytes
            .peek()
            .is_some_and(|&next| next != delimiter && !matches!(next, b'\r' | b'\n'))
        {
            return false;
        }
        at_field_start = false;
    }
    true
}

fn bank_text_table(text: &str, delimiter: u8, before: u64) -> Option<BankTextTable<'_>> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes());
    let mut owner = None;
    let mut conflicting_titles = false;
    let mut record = csv::StringRecord::new();
    while reader.position().byte() < before && reader.read_record(&mut record).ok()? {
        if bank_text_header(&record) {
            let header_offset = record.position()?.byte();
            if header_offset >= before {
                return None;
            }
            let end = usize::try_from(reader.position().byte()).ok()?;
            return bank_csv_quote_syntax(text.as_bytes().get(..end)?, delimiter).then_some(
                BankTextTable {
                    header_offset,
                    header: record,
                    owner,
                    conflicting_titles,
                    reader,
                },
            );
        }
        let mut cells = record.iter().map(str::trim).filter(|cell| !cell.is_empty());
        let Some(title) = cells.next().and_then(BankTextSource::from_title) else {
            continue;
        };
        if cells.next().is_none() {
            conflicting_titles |= owner.is_some_and(|other| other != title);
            owner = Some(title);
        }
    }
    None
}
