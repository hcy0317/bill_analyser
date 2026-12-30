use bill_analyser_core::{normalize_bill_date_text_with_calendar_witness, Money};

use crate::normalization::{normalize_amount_text, normalize_transaction_type};
use crate::tags::{build_parser_tags, normalize_parser_tags};
use crate::{NativeProductRemark, NativeProductSource, RawBill, StandardBill};

/// 聚合来源描述字段，去掉空值和占位符后形成可复核的导入描述文本。
#[tracing::instrument(level = "debug", skip_all)]
pub fn aggregate_description(raw_bill: &RawBill) -> String {
    let mut values = [
        raw_bill.description.as_str(),
        raw_bill.counterparty.as_str(),
        raw_bill.goods.as_str(),
        raw_bill.product.as_str(),
        raw_bill.remark.as_str(),
        raw_bill.note.as_str(),
        raw_bill.memo.as_str(),
        raw_bill.abstract_text.as_str(),
        raw_bill.summary.as_str(),
        raw_bill.payment_method.as_str(),
        raw_bill.original_category.as_str(),
        raw_bill.merchant.as_str(),
        raw_bill.shop.as_str(),
        raw_bill.transaction_type.as_str(),
        raw_bill.opponent_account.as_str(),
    ];

    // 前缀保存已选取的借用切片，只为最终拼接的描述分配字符串。
    let mut count = 0;
    for index in 0..values.len() {
        let cleaned = values[index].trim();
        if cleaned.is_empty()
            || matches!(cleaned, "/" | "-" | "无" | "空" | "nan" | "None")
            || values[..count].contains(&cleaned)
        {
            continue;
        }
        values[count] = cleaned;
        count += 1;
    }

    values[..count].join(" | ")
}

/// 将来源局部账单行转换为导入草稿，仍不触碰 DB staging、分类、账户和 learning 决策。
#[tracing::instrument(level = "debug", skip_all)]
pub fn post_process_raw_bills(parser_id: &str, raw_bills: &[RawBill]) -> Vec<StandardBill> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "post_process_raw_bills",
        "business operation entered"
    );
    let mut processed = Vec::new();
    // 注册来源的渠道由注册表决定。通用来源仍须逐行读取支付方式与渠道。
    let source_tags = (raw_bills.len() > 1
        && crate::dedicated::source_channel_tag(parser_id).is_some())
    .then(|| build_parser_tags(parser_id, "", ""));

    for raw_bill in raw_bills {
        let observed_native_product_remark = raw_bill.native_product_source.and_then(|source| {
            let product = match source {
                NativeProductSource::Description => &raw_bill.description,
                NativeProductSource::Goods => &raw_bill.goods,
            };
            NativeProductRemark::from_fields(product, &raw_bill.remark)
        });
        let raw_date = if raw_bill.date.trim().is_empty() {
            raw_bill.trade_time.as_str()
        } else {
            raw_bill.date.as_str()
        };
        if raw_date.trim().is_empty() {
            continue;
        }

        let (normalized_date, observed_date_only) =
            normalize_bill_date_text_with_calendar_witness(raw_date);
        let original_type = raw_bill.transaction_type.clone();
        let original_category = raw_bill.original_category.clone();
        let amount = normalize_amount_text(&raw_bill.amount);
        let mut transaction_type = if raw_bill.transaction_type.trim().is_empty() {
            "支出".to_string()
        } else {
            let normalized = normalize_transaction_type(&raw_bill.transaction_type);
            if matches!(normalized.as_str(), "投资" | "转账") {
                if amount.is_negative() {
                    "支出".to_string()
                } else {
                    "收入".to_string()
                }
            } else {
                normalized
            }
        };

        let signed_amount = match transaction_type.as_str() {
            "支出" => amount
                .checked_abs()
                .and_then(Money::checked_negated)
                .unwrap_or(Money::ZERO),
            "收入" | "退款" => amount.checked_abs().unwrap_or(Money::ZERO),
            _ => amount,
        };

        if normalized_date.is_empty() || signed_amount == Money::ZERO {
            continue;
        }

        if transaction_type.is_empty() {
            transaction_type = "支出".to_string();
        }

        processed.push(StandardBill {
            observed_date_only,
            observed_native_product_remark,
            date: normalized_date,
            amount: signed_amount,
            transaction_type,
            description: aggregate_description(raw_bill),
            source_account_id: parser_id.to_string(),
            counterparty: raw_bill.counterparty.clone(),
            payment_method: if raw_bill.payment_method.is_empty() {
                raw_bill.channel.clone()
            } else {
                raw_bill.payment_method.clone()
            },
            parser_tags: if !raw_bill.parser_tags.is_empty() {
                normalize_parser_tags(&raw_bill.parser_tags)
            } else if let Some(tags) = &source_tags {
                tags.clone()
            } else {
                build_parser_tags(parser_id, &raw_bill.payment_method, &raw_bill.channel)
            },
            original_type,
            original_category,
            transaction_id: if raw_bill.transaction_id.is_empty() {
                raw_bill.order_id.clone()
            } else {
                raw_bill.transaction_id.clone()
            },
            merchant_id: raw_bill.merchant_id.clone(),
            status: raw_bill.status.clone(),
            main_category: String::new(),
            sub_category: String::new(),
        });
    }

    processed
}

/// 仅当所有原始行都完成标准化时返回结果；空输入返回空结果，由调用方判定来源证据。
pub(crate) fn post_process_complete_statement(
    parser_id: &str,
    raws: &[RawBill],
) -> Option<Vec<StandardBill>> {
    let bills = post_process_raw_bills(parser_id, raws);
    (bills.len() == raws.len()).then_some(bills)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_statement_accepts_empty_input() {
        assert_eq!(
            post_process_complete_statement("synthetic", &[]),
            Some(vec![])
        );
    }

    #[test]
    fn batch_tags_respect_explicit_overrides_and_per_row_channel_fallbacks() {
        let row = RawBill {
            date: "2026-01-02".into(),
            amount: "1.23".into(),
            payment_method: "微信".into(),
            ..RawBill::default()
        };
        let rows = [
            row.clone(),
            RawBill {
                payment_method: "信用卡".into(),
                ..row.clone()
            },
            RawBill {
                parser_tags: vec![" CUSTOM ".into(), "custom".into()],
                ..row
            },
        ];
        for parser in ["icbc", "generic", " ICBC "] {
            let bills = post_process_raw_bills(parser, &rows);
            assert_eq!(bills.len(), rows.len());
            for (bill, raw) in bills.iter().zip(&rows) {
                assert_eq!(
                    bill,
                    &post_process_raw_bills(parser, std::slice::from_ref(raw))[0]
                );
            }
            assert_eq!(bills[2].parser_tags, ["custom"]);
        }
    }

    #[test]
    fn complete_statement_preserves_normalized_values_in_input_order() {
        let raws = [
            RawBill {
                date: "2024-06-20T18:15:00".to_string(),
                amount: "12.34".to_string(),
                transaction_type: "消费".to_string(),
                transaction_id: "synthetic-2".to_string(),
                ..RawBill::default()
            },
            RawBill {
                date: "2024-06-02".to_string(),
                amount: "5.67".to_string(),
                transaction_type: "退款".to_string(),
                transaction_id: "synthetic-1".to_string(),
                ..RawBill::default()
            },
        ];

        let bills = post_process_complete_statement("synthetic", &raws)
            .expect("both rows should normalize");
        let [expense, refund] = bills.as_slice() else {
            panic!("expected two normalized rows");
        };
        assert_eq!(expense.transaction_id, "synthetic-2");
        assert_eq!(expense.date, "2024-06-20 18:15:00");
        assert_eq!(expense.amount, Money::from_cents(-1234));
        assert_eq!(expense.transaction_type, "支出");
        assert_eq!(expense.source_account_id, "synthetic");
        assert_eq!(refund.transaction_id, "synthetic-1");
        assert_eq!(refund.date, "2024-06-02 00:00:00");
        assert_eq!(refund.amount, Money::from_cents(567));
        assert_eq!(refund.transaction_type, "退款");
        assert_eq!(refund.source_account_id, "synthetic");
    }

    #[test]
    fn complete_statement_rejects_partial_and_fully_filtered_input() {
        let good = RawBill {
            date: "2024-06-20".to_string(),
            amount: "12.34".to_string(),
            ..RawBill::default()
        };
        let missing_date = RawBill {
            date: String::new(),
            ..good.clone()
        };
        let invalid_amount = RawBill {
            amount: "not an amount".to_string(),
            ..good.clone()
        };

        assert!(post_process_complete_statement(
            "synthetic",
            &[missing_date.clone(), good.clone()]
        )
        .is_none());
        assert!(
            post_process_complete_statement("synthetic", &[good, invalid_amount.clone()]).is_none()
        );
        assert!(
            post_process_complete_statement("synthetic", &[missing_date, invalid_amount]).is_none()
        );
    }
}
