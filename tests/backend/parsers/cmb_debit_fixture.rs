use super::pdf_support::{pdf, PdfRun};

// Only the title, column anchors/names and controlled transaction kinds describe the format.
// All dates, amounts, balances, and free-text cells below are invented for this contract.
pub(super) const TITLE: &str = "招商银行交易流水";
const X: [f32; 7] = [36., 88., 135., 214., 292., 376., 480.];
pub(super) const HEADER: [&str; 7] = [
    "记账日期",
    "货币",
    "交易金额",
    "联机余额",
    "交易摘要",
    "对手信息",
    "客户摘要",
];
pub(super) const PAYMENT: [&str; 7] = [
    "2044-02-28",
    "CNY",
    "-2,468.17",
    "6,910.48",
    "银联快捷支付",
    "虚构对手甲",
    "虚构附言甲",
];
pub(super) const REFUND: [&str; 7] = [
    "2044-02-29",
    "CNY",
    "123.09",
    "7,033.57",
    "快捷退款",
    "虚构对手乙",
    "虚构附言乙",
];

pub(super) const SALARY: [&str; 7] = [
    "2044-03-01",
    "CNY",
    "3,210.45",
    "10,244.02",
    "代发工资",
    "虚构对手账号0000000000000099",
    "虚构附言丙",
];

pub(super) const CARDLESS_PURCHASE: [&str; 7] = [
    "2044-03-02",
    "CNY",
    "-87.36",
    "10,156.66",
    "银联无卡自助消费",
    "虚构对手丁",
    "虚构附言丁",
];

pub(super) fn row(y: f32, cells: [&str; 7]) -> Vec<PdfRun<'_>> {
    X.into_iter()
        .zip(cells)
        .filter(|(_, text)| !text.is_empty())
        .map(|(x, text)| (x, y, text))
        .collect()
}

pub(super) fn first_page(title: &str) -> Vec<PdfRun<'_>> {
    let mut page = vec![(200., 720., title)];
    page.extend(row(660., HEADER));
    page.extend(row(590., PAYMENT));
    page
}

pub(super) fn continuation(cells: [&str; 7]) -> Vec<PdfRun<'_>> {
    let mut page = row(760., HEADER);
    page.extend(row(690., cells));
    page
}

pub(super) fn two_page_statement(extra_rows: &[PdfRun<'_>]) -> Vec<u8> {
    let mut second = continuation(REFUND);
    second.extend_from_slice(extra_rows);
    pdf(&[first_page(TITLE), second], false, None)
}

pub(super) fn synthetic_salary_statement() -> Vec<u8> {
    let mut extra = row(645., SALARY);
    extra.extend(row(600., CARDLESS_PURCHASE));
    two_page_statement(&extra)
}
