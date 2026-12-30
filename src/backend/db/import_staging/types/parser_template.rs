#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportParserTemplateDraft {
    pub parser_date: String,
    pub parser_amount_cents: i64,
    pub parser_type: String,
    pub parser_description: String,
    pub parser_id: String,
    pub parser_tags: Option<Value>,
    pub parser_counterparty: String,
    pub parser_payment_method: String,
    pub parser_original_type: String,
    pub parser_original_category: String,
    pub parser_account_id: String,
}

/// Provenance read with a parser template, using the staging source version (not the row version).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportPreviewBaseRow {
    pub standard_row_id: i64,
    pub source_id: i64,
    pub source_version: i64,
    /// False for read provenance; publication opts in when it depends on this source version.
    pub require_current: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportParserTemplateRow {
    /// Present only when the source belongs to the template's user and session.
    #[serde(skip)]
    pub preview_base_row: Option<ImportPreviewBaseRow>,
    /// The registered Rust parser observed to match this row in its current source generation.
    #[serde(skip)]
    pub observed_dedicated_parser_id: Option<String>,
    /// Exact native status observed in the verified current source generation.
    #[serde(skip)]
    pub observed_native_status: Option<String>,
    /// Native product and remark observed in the verified current source generation.
    #[serde(skip)]
    pub observed_native_product_remark: Option<bill_analyser_parsers::NativeProductRemark>,
    /// Runtime evidence, not part of the staging DTO wire representation.
    #[serde(skip)]
    pub observed_alipay_ref: Option<bill_analyser_core::AlipayTransactionRef>,
    /// Scoped transaction-reference runtime evidence from a verified dedicated parser.
    #[serde(skip)]
    pub observed_transaction_ref: Option<bill_analyser_core::ScopedTransactionRef>,
    #[serde(skip)]
    pub observed_date_only: bool,
    pub id: i64,
    pub session_id: String,
    pub user_id: i64,
    pub parser_date: String,
    #[serde(
        rename = "parser_amount",
        serialize_with = "serialize_parser_template_row_amount",
        deserialize_with = "deserialize_parser_template_row_amount"
    )]
    pub parser_amount_cents: i64,
    pub parser_type: String,
    pub parser_description: String,
    pub parser_id: String,
    pub parser_tags: Vec<String>,
    pub parser_counterparty: String,
    pub parser_payment_method: String,
    pub parser_original_type: String,
    pub parser_original_category: String,
    pub parser_account_id: String,
    pub parser_is_processed: bool,
    pub created_at: String,
}

impl ImportParserTemplateRow {
    /// Compatibility projection for legacy JSON only; business logic uses cents.
    pub fn parser_amount_yuan(&self) -> f64 {
        parser_template_row_amount_yuan(self.parser_amount_cents)
    }
}

fn parser_template_row_amount_yuan(amount_cents: i64) -> f64 {
    amount_cents as f64 / 100.0
}

fn serialize_parser_template_row_amount<S>(
    amount_cents: &i64,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_f64(parser_template_row_amount_yuan(*amount_cents))
}

fn deserialize_parser_template_row_amount<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let amount_yuan = f64::deserialize(deserializer)?;
    Ok(Money::from_yuan_str(&finite_float_text(amount_yuan))
        .unwrap_or(Money::ZERO)
        .to_cents())
}

/// 把 parser 标准账单的整数分原样投影为 staging template。
pub fn parser_template_draft_from_standard_bill(
    bill: &StandardBill,
    parser_id: &str,
) -> ImportParserTemplateDraft {
    ImportParserTemplateDraft {
        parser_date: bill.date.clone(),
        parser_amount_cents: bill.amount.to_cents(),
        parser_type: parser_template_type(&bill.transaction_type, bill.amount),
        parser_description: bill.description.clone(),
        parser_id: parser_id.to_string(),
        parser_tags: standard_bill_parser_tags_value(bill),
        parser_counterparty: bill.counterparty.clone(),
        parser_payment_method: bill.payment_method.clone(),
        parser_original_type: bill.original_type.clone(),
        parser_original_category: bill.original_category.clone(),
        parser_account_id: bill.source_account_id.clone(),
    }
}

pub fn parser_template_drafts_from_standard_bills(
    bills: &[StandardBill],
    parser_id: &str,
) -> Vec<ImportParserTemplateDraft> {
    bills
        .iter()
        .map(|bill| parser_template_draft_from_standard_bill(bill, parser_id))
        .collect()
}

/// 把 staging template 还原成 dedup 输入，必须保留 parser_tags、原始类型和金额精度。
pub fn dedup_bill_from_parser_template(template: &ImportParserTemplateRow) -> DedupBill {
    // Standard-row storage keeps absolute cents plus direction; reconstruct the signed core boundary.
    let raw_cents = template.parser_amount_cents;
    let amount_cents = match (raw_cents.checked_abs(), template.parser_type.as_str()) {
        // No representable magnitude for i64::MIN; retain the zero sentinel for all types.
        (None, _) => 0,
        (Some(magnitude), "支出" | "expense") => -magnitude,
        (Some(magnitude), "收入" | "income") => magnitude,
        (Some(_), _) => raw_cents,
    };
    let amount = Money::from_cents(amount_cents);
    let payment_method = first_non_empty([
        template.parser_payment_method.as_str(),
        template.parser_id.as_str(),
    ]);
    DedupBill {
        observed_alipay_ref: template.observed_alipay_ref,
        observed_transaction_ref: template.observed_transaction_ref,
        observed_date_only: template.observed_date_only,
        date: template.parser_date.clone(),
        amount,
        transaction_type: template.parser_type.clone(),
        source_account_id: template.parser_account_id.clone(),
        parser_id: template.parser_id.clone(),
        source: template.parser_id.clone(),
        counterparty: template.parser_counterparty.clone(),
        payment_method,
        description: template.parser_description.clone(),
        original_type: template.parser_original_type.clone(),
        original_category: template.parser_original_category.clone(),
        template_id: Some(template.id.to_string()),
        parser_tags: template.parser_tags.clone(),
        session_id: Some(template.session_id.clone()),
        ..DedupBill::default()
    }
}

pub fn dedup_bills_from_parser_templates(templates: &[ImportParserTemplateRow]) -> Vec<DedupBill> {
    templates
        .iter()
        .map(dedup_bill_from_parser_template)
        .collect()
}
