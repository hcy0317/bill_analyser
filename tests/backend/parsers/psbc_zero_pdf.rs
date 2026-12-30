// Synthetic PSBC page layouts shared by parser and HTTP tests.
use super::pdf_support::{pdf, PdfRun};

#[derive(Clone, Copy)]
pub enum Case {
    RepaymentOnly,
    LegacyDash,
    ContradictorySlash,
    WithPurchase,
    BadLateRow,
    HeaderOnly,
    NoActivity,
    Neighbor,
}

pub fn statement(case: Case) -> Vec<u8> {
    let title = if matches!(case, Case::Neighbor) {
        "中国建设银行信用卡账单"
    } else {
        "中国邮政储蓄银行信用卡对账单"
    };
    let cover = vec![(300.0, 440.0, title)];
    let mut table: Vec<PdfRun<'_>> = vec![
        (170.0, 500.0, "交易日"),
        (235.0, 500.0, "记账日"),
        (330.0, 500.0, "交易摘要"),
        (425.0, 500.0, "人民币金额"),
        (510.0, 500.0, "卡号末四位"),
        (580.0, 500.0, "交易国别"),
        (630.0, 500.0, "境内外交易标识"),
    ];
    let transaction = |y, date, summary, amount| {
        [
            (160.0, y, date),
            (226.0, y, "20400229"),
            (315.0, y, summary),
            (430.0, y, amount),
            (519.0, y, "0000"),
            (590.0, y, "中国"),
            (650.0, y, "境内"),
        ]
    };
    if matches!(case, Case::NoActivity) {
        table.push((315.0, 460.0, "本期无交易"));
    } else if !matches!(case, Case::HeaderOnly) {
        let summary = match case {
            Case::LegacyDash => "合成字样-付款尾号:9753/银联入账",
            Case::ContradictorySlash => "合成冲正/付款尾号:9753/银联入账",
            _ => "合成字样/付款尾号:9753/银联入账",
        };
        table.extend(transaction(460.0, "20400228", summary, "￥-200.00"));
    }
    if matches!(case, Case::WithPurchase) {
        table.extend(transaction(422.0, "20400227", "合成独立消费", "￥123.45"));
    }
    if matches!(case, Case::BadLateRow) {
        let mut later = table[..7].to_vec();
        later.extend(transaction(460.0, "20400230", "合成损坏日期", "￥8.00"));
        return pdf(&[cover, table, later], false, None);
    }
    pdf(&[cover, table], false, None)
}

pub fn unknown() -> Vec<u8> {
    pdf(&[vec![(170.0, 500.0, "合成未知 PDF")]], false, None)
}
