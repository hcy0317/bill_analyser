// 中文导读：当前导入解析映射 helper，只服务 /api/bills/import/v2 当前路径。
// 维护重点：只保留 column-mapped 文本导入和当前 DTO 转换，不恢复历史读取/迁移入口。

fn spreadsheet_validation_error_response(
    error: bill_analyser_parsers::SpreadsheetValidationError,
) -> ImportV2RouteResponse {
    let status_code = match error.kind() {
        bill_analyser_parsers::SpreadsheetValidationErrorKind::Invalid => 400,
        bill_analyser_parsers::SpreadsheetValidationErrorKind::TooLarge => 413,
    };
    import_v2_error_response(status_code, error.message())
}

#[tracing::instrument(level = "debug", skip_all)]
fn detect_csv_table_start(text: &str, require_known_headers: bool) -> Option<(usize, char)> {
    for (index, line) in text.lines().enumerate() {
        let Some(delimiter) = detect_delimiter_for_line(line, None) else {
            continue;
        };
        let headers = split_preview_line(line, delimiter);
        if require_known_headers {
            if looks_like_import_headers(headers.iter().map(String::as_str)) {
                return Some((index, delimiter));
            }
        } else if headers.len() > 1 {
            return Some((index, delimiter));
        }
    }
    None
}

fn looks_like_import_headers<'a>(headers: impl Iterator<Item = &'a str>) -> bool {
    let headers = headers.map(normalized_header_key).collect::<Vec<_>>();
    let has_date = headers.iter().any(|header| {
        header.contains("交易时间")
            || header.contains("交易日期")
            || header.contains("记账日期")
            || header == "date"
            || header == "time"
            || header.contains("trade_time")
    });
    let has_amount = headers.iter().any(|header| {
        header.contains("金额") || header == "amount" || header.contains("source_amount")
    });
    has_date && has_amount
}

fn normalized_header_key(header: &str) -> String {
    header
        .trim_matches(|ch: char| ch == '\u{feff}' || ch == '"' || ch == '\'')
        .trim()
        .replace([' ', '\t', '\r', '\n'], "")
        .to_ascii_lowercase()
}

fn standard_bills_from_temp_path_payload(
    object: &Map<String, Value>,
    temp_path: &str,
    user_id: UserId,
    session_id: &str,
) -> Result<Vec<StandardBill>, ImportV2RouteResponse> {
    let path = validate_import_temp_path(temp_path, user_id, Some(session_id))?;
    let bytes = read_bounded_preview_file(&path, IMPORT_FILE_PREVIEW_HARD_MAX_BYTES)?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let rows = match extension.as_str() {
        "csv" | "txt" => {
            let encoding = first_text_from_object(object, &["file_encoding", "fileEncoding"])
                .unwrap_or_else(|| "auto".to_string());
            let encoding = normalize_preview_encoding(&encoding)?;
            let (text, _) = decode_preview_text(&bytes, encoding)?;
            let delimiter = object.get("delimiter").and_then(value_to_text);
            csv_rows_from_text(&text, delimiter.as_deref())?
        }
        "xls" | "xlsx" => bill_analyser_parsers::parse_spreadsheet_rows(&bytes)
            .map_err(spreadsheet_validation_error_response)?,
        _ => {
            return Err(import_v2_error_response(
                415,
                "Generic column mapping file type is not supported",
            ))
        }
    };
    standard_bills_from_column_mapped_rows(object, rows)
}

fn standard_bills_from_column_mapped_rows(
    object: &Map<String, Value>,
    mut rows: Vec<Vec<String>>,
) -> Result<Vec<StandardBill>, ImportV2RouteResponse> {
    let column_mapping = column_mapping_from_payload(object)?;
    if !column_mapping.contains_key(&1) || !column_mapping.contains_key(&8) {
        return Err(import_v2_error_response(
            400,
            "Column mapping requires transaction time and amount columns",
        ));
    }
    let amount_format = MappedAmountFormat::from_payload(object)?;
    let type_mapping = transaction_type_mapping_from_payload(object);
    let has_header =
        bool_field_from_object(object, &["has_header_line", "hasHeaderLine"]).unwrap_or(false);
    if has_header {
        if let Some(header_index) = rows
            .iter()
            .position(|row| looks_like_import_headers(row.iter().map(String::as_str)))
        {
            rows = rows.split_off(header_index);
        }
    }
    let mut bills = Vec::new();
    for row in rows.iter().skip(usize::from(has_header)) {
        let Some((mut raw_bill, main_category, sub_category)) =
            raw_bill_from_column_mapped_row(row, &column_mapping, &type_mapping)
        else {
            continue;
        };
        if let Some(format) = amount_format {
            let Some(amount) = format.normalize_yuan(&raw_bill.amount) else {
                continue;
            };
            raw_bill.amount = amount;
        }
        let mut parsed = post_process_raw_bills("generic", &[raw_bill]);
        for bill in &mut parsed {
            bill.main_category = main_category.clone();
            bill.sub_category = sub_category.clone();
        }
        bills.extend(parsed);
    }
    Ok(bills)
}

// The eight formats exposed by the generic mapping UI. None preserves legacy cleaning.
#[derive(Clone, Copy)]
struct MappedAmountFormat {
    decimal: char,
    grouping: Option<char>,
}

impl MappedAmountFormat {
    fn from_payload(object: &Map<String, Value>) -> Result<Option<Self>, ImportV2RouteResponse> {
        let decimal = amount_format_symbol(
            object,
            ["amount_decimal_separator", "amountDecimalSeparator"],
        )?;
        let grouping = amount_format_symbol(
            object,
            ["amount_digit_grouping_symbol", "amountDigitGroupingSymbol"],
        )?;
        match (decimal, grouping) {
            (None, None) => Ok(None),
            (Some("."), None | Some("," | " " | "'"))
            | (Some(","), None | Some("." | " " | "'")) => Ok(Some(Self {
                decimal: if decimal == Some(".") { '.' } else { ',' },
                grouping: grouping.and_then(|symbol| symbol.chars().next()),
            })),
            _ => Err(import_v2_error_response(400, "Invalid amount format")),
        }
    }

    fn normalize_yuan(self, amount: &str) -> Option<String> {
        fn digits(text: &str) -> bool {
            !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
        }

        let unsigned = amount.strip_prefix('-').unwrap_or(amount);
        let (integer, fraction) = unsigned
            .split_once(self.decimal)
            .map_or((unsigned, None), |(integer, fraction)| {
                (integer, Some(fraction))
            });
        let valid_integer = match self.grouping {
            Some(grouping) => integer.split(grouping).all(digits),
            None => digits(integer),
        };
        if !valid_integer || fraction.is_some_and(|fraction| !digits(fraction)) {
            return None;
        }

        // Keep the signed value in raw yuan; shared post-processing owns rounding and cents.
        let ungrouped = match self.grouping {
            Some(grouping) => amount.replace(grouping, ""),
            None => amount.to_string(),
        };
        Some(ungrouped.replace(self.decimal, "."))
    }
}

fn amount_format_symbol<'a>(
    object: &'a Map<String, Value>,
    keys: [&str; 2],
) -> Result<Option<&'a str>, ImportV2RouteResponse> {
    let mut symbol = None;
    for key in keys {
        match object.get(key) {
            None | Some(Value::Null) => continue,
            Some(Value::String(text)) if text.is_empty() => continue,
            Some(Value::String(text)) if symbol.is_none() || symbol == Some(text.as_str()) => {
                symbol = Some(text.as_str());
            }
            _ => return Err(import_v2_error_response(400, "Invalid amount format")),
        }
    }
    Ok(symbol)
}

fn column_mapping_from_payload(
    object: &Map<String, Value>,
) -> Result<HashMap<i64, usize>, ImportV2RouteResponse> {
    let Some(mapping) = first_value(
        object,
        &["column_mapping", "columnMapping", "dataColumnMapping"],
    ) else {
        return Err(import_v2_error_response(400, "Missing column_mapping"));
    };
    let mapping_value = value_or_json_object(mapping)?;
    let mut result = HashMap::new();
    for (key, value) in &mapping_value {
        let Some(column_type) = key.parse::<i64>().ok().filter(|value| *value > 0) else {
            continue;
        };
        let Some(column_index) = value_to_i64(value)
            .filter(|value| *value >= 0)
            .and_then(|value| usize::try_from(value).ok())
        else {
            continue;
        };
        result.insert(column_type, column_index);
    }
    if result.is_empty() {
        return Err(import_v2_error_response(400, "Invalid column_mapping"));
    }
    Ok(result)
}

fn transaction_type_mapping_from_payload(object: &Map<String, Value>) -> HashMap<String, String> {
    let Some(mapping) = first_value(
        object,
        &["transaction_type_mapping", "transactionTypeMapping"],
    ) else {
        return HashMap::new();
    };
    let Ok(mapping_value) = value_or_json_object(mapping) else {
        return HashMap::new();
    };
    mapping_value
        .iter()
        .filter_map(|(source, target)| {
            let mapped = value_to_i64(target).and_then(transaction_type_label_from_i64)?;
            Some((source.trim().to_string(), mapped.to_string()))
        })
        .collect()
}

fn value_or_json_object(value: &Value) -> Result<Map<String, Value>, ImportV2RouteResponse> {
    if let Some(object) = value.as_object() {
        return Ok(object.clone());
    }
    if let Some(text) = value.as_str() {
        let parsed = serde_json::from_str::<Value>(text)
            .map_err(|_| import_v2_error_response(400, "Invalid request"))?;
        if let Some(object) = parsed.as_object() {
            return Ok(object.clone());
        }
    }
    Err(import_v2_error_response(400, "Invalid request"))
}

fn raw_bill_from_column_mapped_row(
    row: &[String],
    column_mapping: &HashMap<i64, usize>,
    type_mapping: &HashMap<String, String>,
) -> Option<(RawBill, String, String)> {
    let mut raw_bill = RawBill {
        trade_time: mapped_column_text(row, column_mapping, 1),
        transaction_type: mapped_column_text(row, column_mapping, 3),
        amount: mapped_column_text(row, column_mapping, 8),
        payment_method: mapped_column_text(row, column_mapping, 6),
        description: mapped_column_text(row, column_mapping, 14),
        original_category: mapped_column_text(row, column_mapping, 4),
        ..RawBill::default()
    };
    if let Some(mapped_type) = type_mapping.get(raw_bill.transaction_type.trim()) {
        raw_bill.transaction_type = mapped_type.clone();
    }
    if raw_bill.description.trim().is_empty() {
        raw_bill.description = first_non_empty_text([
            mapped_column_text(row, column_mapping, 4),
            mapped_column_text(row, column_mapping, 5),
            raw_bill.payment_method.clone(),
        ]);
    }
    if raw_bill.trade_time.trim().is_empty() || raw_bill.amount.trim().is_empty() {
        return None;
    }
    let main_category = mapped_column_text(row, column_mapping, 4);
    let sub_category = mapped_column_text(row, column_mapping, 5);
    Some((raw_bill, main_category, sub_category))
}

fn mapped_column_text(
    row: &[String],
    column_mapping: &HashMap<i64, usize>,
    column_type: i64,
) -> String {
    column_mapping
        .get(&column_type)
        .and_then(|index| row.get(*index))
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

fn transaction_type_label_from_i64(value: i64) -> Option<&'static str> {
    match value {
        2 => Some("收入"),
        3 => Some("支出"),
        4 => Some("转账"),
        5 => Some("投资"),
        _ => None,
    }
}

fn first_non_empty_text(values: impl IntoIterator<Item = String>) -> String {
    values
        .into_iter()
        .find(|value| !value.trim().is_empty())
        .unwrap_or_default()
}

fn value_to_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::Number(number) => number.as_i64().map(|value| value != 0),
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "y" => Some(true),
            "false" | "0" | "no" | "n" => Some(false),
            _ => None,
        },
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

fn user_id_i64_value(user_id: UserId) -> Result<i64, ImportV2RouteResponse> {
    i64::try_from(user_id.get())
        .map_err(|_| import_v2_error_response(400, "user id exceeds PostgreSQL BIGINT range"))
}

#[cfg(test)]
mod mapped_amount_format_tests {
    use super::*;

    fn parse_amounts(
        mut settings: Value,
        rows: &[(&str, &str)],
    ) -> Result<Vec<StandardBill>, ImportV2RouteResponse> {
        settings["column_mapping"] = json!({"1": 0, "8": 1, "3": 2});
        settings["transaction_type_mapping"] = json!({"credit": 2, "debit": 3, "move": 4});
        standard_bills_from_column_mapped_rows(
            settings.as_object().unwrap(),
            rows.iter()
                .map(|(amount, kind)| vec!["2026-01-15".into(), (*amount).into(), (*kind).into()])
                .collect(),
        )
    }

    #[test]
    fn all_eight_formats_share_the_existing_money_and_type_path() {
        for (decimal, grouping, amount) in [
            (".", "", "1234.565"),
            (",", "", "1234,565"),
            (".", ",", "12,34.565"),
            (",", ".", "12.34,565"),
            (".", " ", "12 34.565"),
            (",", " ", "12 34,565"),
            (".", "'", "12'34.565"),
            (",", "'", "12'34,565"),
        ] {
            let negative = format!("-{amount}");
            let bills = parse_amounts(
                json!({"amount_decimal_separator": decimal, "amount_digit_grouping_symbol": grouping}),
                &[(amount, "credit"), (amount, "debit"), (&negative, "move"), (amount, "move"), ("7", "credit")],
            ).unwrap();
            assert_eq!(
                bills
                    .iter()
                    .map(|bill| bill.amount.to_cents())
                    .collect::<Vec<_>>(),
                [123457, -123457, -123457, 123457, 700]
            );
            assert_eq!(bills[2].original_type, "转账");
            assert_eq!(bills[2].transaction_type, "支出");
            assert_eq!(bills[3].transaction_type, "收入");
        }
    }

    #[test]
    fn invalid_amounts_are_skipped_not_reinterpreted() {
        let bills = parse_amounts(
            json!({"amountDecimalSeparator": ".", "amountDigitGroupingSymbol": ","}),
            &[
                ("1,,2.3", "credit"),
                (",12.3", "credit"),
                ("12,.3", "credit"),
                ("12.3,4", "credit"),
                ("12.3.4", "credit"),
                (".3", "credit"),
                ("12.", "credit"),
                ("+12", "credit"),
                ("¥12", "credit"),
                ("１２", "credit"),
                ("1 2", "credit"),
                ("0.004", "credit"),
                ("92233720368547758.08", "credit"),
                ("-92233720368547758.08", "credit"),
                ("12.34", "credit"),
            ],
        )
        .unwrap();
        assert_eq!(bills.len(), 1);
        assert_eq!(bills[0].amount.to_cents(), 1234);

        let bills = parse_amounts(
            json!({"amount_decimal_separator": "."}),
            &[("1,23", "credit"), ("1.23", "credit")],
        )
        .unwrap();
        assert_eq!(bills.len(), 1);
        assert_eq!(bills[0].amount.to_cents(), 123);
    }

    #[test]
    fn missing_format_keeps_legacy_cleaning_and_rounding() {
        for settings in [
            json!({}),
            json!({"amount_decimal_separator": null, "amount_digit_grouping_symbol": ""}),
            json!({"amountDecimalSeparator": "", "amountDigitGroupingSymbol": null}),
        ] {
            let bills = parse_amounts(
                settings,
                &[
                    ("¥1,234.565", "credit"),
                    ("12,34", "debit"),
                    ("+.5", "credit"),
                ],
            )
            .unwrap();
            assert_eq!(
                bills
                    .iter()
                    .map(|bill| bill.amount.to_cents())
                    .collect::<Vec<_>>(),
                [123457, -123400, 50]
            );
        }
    }

    #[test]
    fn unsupported_or_conflicting_settings_are_bad_requests_even_without_rows() {
        for settings in [
            json!({"amount_decimal_separator": " "}),
            json!({"amount_decimal_separator": 1}),
            json!({"amount_digit_grouping_symbol": ","}),
            json!({"amount_decimal_separator": ".", "amount_digit_grouping_symbol": "."}),
            json!({"amount_decimal_separator": ",", "amount_digit_grouping_symbol": ","}),
            json!({"amount_decimal_separator": ".", "amount_digit_grouping_symbol": "  "}),
            json!({"amount_decimal_separator": ".", "amount_digit_grouping_symbol": " "}),
            json!({"amount_decimal_separator": ".", "amountDecimalSeparator": ","}),
            json!({"amount_decimal_separator": ".", "amount_digit_grouping_symbol": " ", "amountDigitGroupingSymbol": "'"}),
        ] {
            let error = parse_amounts(settings, &[]).unwrap_err();
            assert_eq!(error.status_code, 400);
            assert_eq!(
                error.body,
                json!({"success": false, "error": "Invalid amount format"})
            );
        }
    }
}
