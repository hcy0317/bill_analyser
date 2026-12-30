// Hand-built DOM. Only column/section labels and topology model the public format.
// All dates, amounts and free text below were invented for this contract.
pub const HEADERS: [&str; 5] = [
    "交易日期",
    "记账日期",
    "交易说明",
    "交易币种/金额",
    "入账币种/金额",
];
pub const CREDIT: &str = "以下是您的还款、退货及费用返还明细";
pub const DEBIT: &str = "以下是您的消费、取现及其他费用明细";
pub const REFUND: [&str; 5] = [
    "2044-02-29",
    "2044-03-01",
    "退货 合成甲",
    "CNY 41.92",
    "CNY 12.43",
];
pub const PURCHASE: [&str; 5] = [
    "2044-03-02",
    "2044-03-03",
    "消费 合成乙",
    "CNY 65.08",
    "CNY 87.36",
];
pub const REPAY: [&str; 5] = [
    "2044-03-01",
    "2044-03-02",
    "信用卡还款 合成丙",
    "CNY 55.01",
    "CNY 35.14",
];

pub fn row(tag: &str, cells: &[&str]) -> String {
    let cells = cells
        .iter()
        .map(|text| format!("<{tag}>{text}</{tag}>"))
        .collect::<String>();
    format!("<tr>{cells}</tr>")
}

pub fn section(title: &str, rows: &[[&str; 5]]) -> String {
    let heading =
        format!("<table><tbody><tr><td></td><td><font>{title}</font></td></tr></tbody></table>");
    let header = row("th", &HEADERS);
    let group = |text: &str| format!("<tr><td colspan='5'><span>{text}</span></td></tr>");
    let account = group("人民币账户明细");
    let card = if title == CREDIT {
        group("主卡 卡号末四位 0000")
    } else {
        String::new()
    };
    let postings = rows
        .iter()
        .map(|cells| row("td", cells))
        .collect::<String>();
    format!("{heading}<div><table><thead>{header}</thead><tbody>{account}{card}{postings}</tbody></table></div>")
}

pub fn document(groups: &str) -> String {
    let issuer = "感谢您使用交通银行信用卡，以下是您2044年03月份的信用卡电子账单。";
    format!("<head></head><body><table><tbody><tr><td><img src='https://synthetic.invalid/image'><table><tbody><tr><td><table><tbody><tr><td>{issuer}</td></tr></tbody></table></td></tr></tbody></table>{groups}</td></tr></tbody></table></body>")
}

pub fn statement(credit: &[[&str; 5]], debit: &[[&str; 5]]) -> String {
    document(&(section(CREDIT, credit) + &section(DEBIT, debit)))
}

pub fn mixed() -> String {
    statement(&[REFUND, REPAY], &[PURCHASE])
}
pub fn repayment_only() -> String {
    statement(&[REPAY], &[])
}
// The body is already transfer-encoded. Both parser and HTTP tests use this envelope.
pub fn eml(encoded_html: &str, transfer_encoding: &str) -> String {
    format!(
        concat!(
            "From: Synthetic <noreply@example.invalid>\r\n",
            "Subject: synthetic statement\r\nMIME-Version: 1.0\r\n",
            "Content-Type: multipart/alternative; boundary=synthetic-boundary\r\n\r\n",
            "--synthetic-boundary\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSynthetic\r\n",
            "--synthetic-boundary\r\nContent-Type: text/html; charset=utf-8\r\n",
            "Content-Transfer-Encoding: {}\r\nContent-Disposition: inline\r\n\r\n{}\r\n",
            "--synthetic-boundary--\r\n"
        ),
        transfer_encoding, encoded_html
    )
}

pub fn bad_late() -> String {
    let mut invalid = PURCHASE;
    invalid[4] = "CNY 5.789";
    statement(&[REFUND, REPAY], &[PURCHASE, invalid])
}
