use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;

fn decode_inline_import_json(
    body: &[u8],
) -> Result<Value, axum::extract::rejection::JsonRejection> {
    // Let Axum/Value validate the whole first JSON value (including ignored
    // fields and overwritten values) with the original range and depth limits.
    let Json(mut payload) = Json::<Value>::from_bytes(body)?;
    let Some(object) = payload.as_object_mut() else {
        return Ok(payload);
    };
    if first_value(object, IMPORT_PARSE_TEMP_PATH_KEYS).is_some_and(has_nonblank_import_text) {
        return Ok(payload);
    }
    let Some(key) = INLINE_IMPORT_ARRAY_KEYS
        .iter()
        .copied()
        .find(|&key| object.contains_key(key))
    else {
        return Ok(payload);
    };
    let Some(rows) = object.get_mut(key).and_then(Value::as_array_mut) else {
        return Ok(payload);
    };
    if rows.is_empty() {
        return Ok(payload);
    }
    if let Some(raw) = inline_import_raw_field(body, key) {
        let mut deserializer = serde_json::Deserializer::from_str(raw.get());
        // The raw view is optional evidence only; it never rejects an
        // already accepted Value or supplies data for a different shape.
        let _ = serde::Deserializer::deserialize_seq(&mut deserializer, InlineImportRawRows(rows));
    }
    Ok(payload)
}

fn inline_import_raw_field<'a>(body: &'a [u8], key: &str) -> Option<&'a RawValue> {
    let mut deserializer = serde_json::Deserializer::from_slice(body);
    // Like Json::from_bytes, read the first value without requiring end-of-input.
    serde::Deserializer::deserialize_map(&mut deserializer, InlineImportRawField(key))
        .ok()
        .flatten()
}

struct InlineImportRawField<'a>(&'a str);

impl<'de> Visitor<'de> for InlineImportRawField<'_> {
    type Value = Option<&'de RawValue>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("an inline import JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut field = None;
        // Decode escaped keys and use the last occurrence, just like Value.
        // Keep only the requested field's borrowed span, not a second map.
        while let Some(key) = map.next_key::<String>()? {
            if key == self.0 {
                field = Some(map.next_value()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(field)
    }
}

struct InlineImportRawRows<'a>(&'a mut [Value]);

impl<'de> Visitor<'de> for InlineImportRawRows<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("an inline import JSON array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<(), A::Error> {
        for row in self.0 {
            let Some((key, amount)) = inline_import_amount_number(row) else {
                if sequence.next_element::<IgnoredAny>()?.is_none() {
                    break;
                }
                continue;
            };
            let Some(raw_row) = sequence.next_element::<&RawValue>()? else {
                break;
            };
            if let Some(raw) = inline_import_raw_field(raw_row.get().as_bytes(), key) {
                let text = raw.get();
                // RawValue has already delimited a JSON token. Require an
                // actual number token, and let exponent notation keep its
                // old Value::Number -> Money behavior.
                if matches!(text.as_bytes().first().copied(), Some(b'-' | b'0'..=b'9'))
                    && !text.contains(['e', 'E'])
                {
                    *amount = Value::String(text.to_owned());
                }
            }
        }
        Ok(())
    }
}

fn inline_import_amount_number(row: &mut Value) -> Option<(&'static str, &mut Value)> {
    let object = row.as_object_mut()?;
    let key = alias_if_target_missing(
        object,
        INLINE_IMPORT_AMOUNT_KEY,
        INLINE_IMPORT_AMOUNT_ALIASES,
    )
    .map_or(INLINE_IMPORT_AMOUNT_KEY, |(key, _)| key);
    let amount = object.get_mut(key).filter(|value| value.is_number())?;
    Some((key, amount))
}

#[cfg(test)]
mod inline_import_json_amount_tests {
    use super::*;

    #[test]
    fn preserves_the_winning_plain_amount_lexemes_for_money() {
        let body = r#"{
            "rows": [{"amount": 4.005}],
            "bills": [{"amount": 9.005}],
            "b\u0069lls": [
                {"date": "2026-01-01", "amount": 8.005, "\u0061mount": 0.0049999999999999999999,
                 "金额": 3.005, "description": 2.005, "extra": {"amount": 5.005}},
                {"date": "2026-01-02", "amount": null, "\u91d1\u989d": -92233720368547758.08},
                {"date": "2026-01-03", "amount": " \t", "金额": null, "金额(元)": 6.005},
                {"date": "2026-01-04", "amount": [], "交易金额": 7.005},
                {"date": "2026-01-05", "amount": 5E-1, "交易金额": 11.005},
                null,
                {"date": "2026-01-06", "amount": " ", "金额(元)": 1.2350, "amount_cents": 200}
            ]
        }"#;
        let Json(mut expected) = Json::<Value>::from_bytes(body.as_bytes()).unwrap();
        expected["bills"][0]["amount"] = json!("0.0049999999999999999999");
        expected["bills"][1]["金额"] = json!("-92233720368547758.08");
        expected["bills"][6]["金额(元)"] = json!("1.2350");
        let payload = decode_inline_import_json(body.as_bytes()).unwrap();
        assert_eq!(payload, expected);

        let Ok(bills) = standard_bills_from_payload(payload.as_object().unwrap()) else {
            panic!("synthetic inline bills should parse");
        };
        let cents: Vec<_> = bills.iter().map(|bill| bill.amount.to_cents()).collect();
        assert_eq!(cents, [0, i64::MIN, 0, 0, 50, 124]);
    }

    #[test]
    fn preserves_unselected_shapes_and_axum_first_value_semantics() {
        for body in [
            br#"[{"amount": 1.005}]"#.as_slice(),
            br#"{"bills":[{"amount":1.005}],"b\u0069lls":null,"rows":[{"amount":2.005}]}"#,
            br#"{"bills":[],"rows":[{"amount":2.005}]}"#,
            br#"{"tempPath":"example.csv","bills":[{"amount":1.005}]}"#,
            br#"{"bills":[{"amount":{"$serde_json::private::RawValue":"1.005"}}]}"#,
            br#"{"bills":{"$serde_json::private::RawValue":"[{\"amount\":1.005}]"}}"#,
        ] {
            let Json(expected) = Json::<Value>::from_bytes(body).unwrap();
            assert_eq!(decode_inline_import_json(body).unwrap(), expected);
        }
        let body = br#"{"temp_path":" ","tempPath":"example.csv","bills":[{"amount":1.005}]} []"#;
        let decoded = decode_inline_import_json(body).unwrap();
        assert_eq!(decoded["bills"][0]["amount"], "1.005");
    }

    #[test]
    fn retains_axum_json_errors_before_reading_raw_fields() {
        let deep = format!(
            r#"{{"unknown":{}0{},"bills":[]}}"#,
            "[".repeat(128),
            "]".repeat(128)
        );
        for body in [
            b"".as_slice(),
            br#"{"bills": [{"amount": 1.05,}]}"#,
            br#"{"bills": [{"amount": 1e999, "amount": 1.05}]}"#,
            b"{\"ignored\":\"\xff\",\"bills\":[]}",
            deep.as_bytes(),
        ] {
            let expected = Json::<Value>::from_bytes(body).unwrap_err();
            let actual = decode_inline_import_json(body).unwrap_err();
            assert_eq!(actual.status(), expected.status());
            assert_eq!(actual.body_text(), expected.body_text());
        }
    }
}
