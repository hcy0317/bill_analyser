//! Numeric cells from strict statement layouts and legacy table exports.
//! Currency and transaction direction belong to each layout.

use bill_analyser_core::Money;

use crate::money_serde::clean_amount_text;

#[derive(Clone, Copy)]
pub(super) enum StatementAmount {
    PlainCents,
    GroupedCents,
    GroupedOptionalFraction,
}

impl StatementAmount {
    /// Check the lexeme without range conversion. A malformed or out-of-range
    /// record may still need the provider's own separate row detection cues.
    pub(super) fn has_shape(self, text: &str) -> bool {
        let body = text.strip_prefix(['+', '-']).unwrap_or(text);
        let whole = match body.split_once('.') {
            Some((whole, fraction)) => {
                let correct_precision = match self {
                    Self::GroupedOptionalFraction => (1..=2).contains(&fraction.len()),
                    _ => fraction.len() == 2,
                };
                if !correct_precision || !ascii_digits(fraction) {
                    return false;
                }
                whole
            }
            None if matches!(self, Self::GroupedOptionalFraction) => body,
            None => return false,
        };
        let Some((head, tail)) = whole.split_once(',') else {
            return ascii_digits(whole);
        };
        !matches!(self, Self::PlainCents)
            && head.len() <= 3
            && ascii_digits(head)
            && tail
                .split(',')
                .all(|part| part.len() == 3 && ascii_digits(part))
    }

    /// Convert only a validated lexeme. Money stays the integer-cents and range authority.
    pub(super) fn parse(self, text: &str) -> Option<Money> {
        if !self.has_shape(text) {
            return None;
        }
        if text.contains(',') {
            Money::from_yuan_str(&text.replace(',', "")).ok()
        } else {
            Money::from_yuan_str(text).ok()
        }
    }
}

fn ascii_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Debug)]
pub(super) struct UnsupportedLegacyTableAmount;

pub(super) struct LegacySignedTableAmount {
    pub(super) magnitude: String,
    pub(super) negative: bool,
}

/// Select a positive column before conversion to cents. A positive value written
/// in complete scientific notation or as infinity rejects the row, without fallback.
pub(super) fn legacy_positive_table_amount(
    input: &str,
) -> Result<Option<String>, UnsupportedLegacyTableAmount> {
    let cleaned = clean_amount_text(input);
    let unsigned = cleaned.strip_prefix('+').unwrap_or(&cleaned);
    if unsigned.eq_ignore_ascii_case("inf") || unsigned.eq_ignore_ascii_case("infinity") {
        return Err(UnsupportedLegacyTableAmount);
    }

    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (unsigned, None),
    };
    if !nonzero_unsigned_decimal(mantissa) {
        return Ok(None);
    }
    if let Some(exponent) = exponent {
        let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        return if ascii_digits(digits) {
            Err(UnsupportedLegacyTableAmount)
        } else {
            Ok(None)
        };
    }
    Ok(Some(unsigned.to_string()))
}

/// Preserve the source sign and the exact decimal magnitude. The shared post-processing
/// step, not column selection or direction inference, converts the magnitude to cents.
pub(super) fn legacy_signed_table_amount(input: &str) -> Option<LegacySignedTableAmount> {
    let cleaned = clean_amount_text(input);
    let negative = cleaned.starts_with('-');
    let magnitude = cleaned.strip_prefix(['+', '-']).unwrap_or(&cleaned);
    nonzero_unsigned_decimal(magnitude).then(|| LegacySignedTableAmount {
        magnitude: magnitude.to_string(),
        negative,
    })
}

fn nonzero_unsigned_decimal(text: &str) -> bool {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let mut digits = whole.bytes().chain(fraction.bytes());
    digits.clone().all(|digit| digit.is_ascii_digit()) && digits.any(|digit| digit != b'0')
}

#[cfg(test)]
mod tests {
    use super::StatementAmount::*;
    use super::{
        legacy_positive_table_amount, legacy_signed_table_amount, UnsupportedLegacyTableAmount,
    };

    #[test]
    fn statement_amount_grammar_does_not_trim_round_or_ignore_punctuation() {
        for (shape, text, cents) in [
            (PlainCents, "+1000.01", 100001),
            (PlainCents, "-0.01", -1),
            (GroupedCents, "-1,234,567.01", -123456701),
            (GroupedCents, "0.00", 0),
            (GroupedOptionalFraction, "9,123", 912300),
            (GroupedOptionalFraction, "+1,123.4", 112340),
            (GroupedOptionalFraction, "-92233720368547758.08", i64::MIN),
        ] {
            assert_eq!(shape.parse(text).unwrap().to_cents(), cents);
        }
        for text in [
            ".01",
            "1.",
            "01.234",
            "--1.01",
            "−1.01",
            "¥1.01",
            " 1.01",
            "1.01 ",
            "１.01",
            "12,34.56",
            "1234,567.89",
            "1,234,.05",
            ",123.45",
            "1.00x",
            "1..0",
        ] {
            for shape in [PlainCents, GroupedCents, GroupedOptionalFraction] {
                assert!(!shape.has_shape(text), "{text:?}");
                assert!(shape.parse(text).is_none());
            }
        }
        assert!(PlainCents.parse("1,234.56").is_none());
        assert!(GroupedCents.parse("1,234.5").is_none());
        assert!(PlainCents.parse("1").is_none());
        let overflow = "92233720368547758.08";
        assert!(GroupedCents.has_shape(overflow));
        assert!(GroupedCents.parse(overflow).is_none());
    }

    #[test]
    fn legacy_table_amounts_keep_cleaned_decimal_magnitudes_without_rounding() {
        for (text, magnitude, negative) in [
            ("17", "17", false),
            ("+17", "17", false),
            ("+0001.2300", "0001.2300", false),
            ("  ¥$+1,23，4.5670  ", "1234.5670", false),
            ("-$1，234.50", "1234.50", true),
            ("+.0001", ".0001", false),
            ("-.0001", ".0001", true),
            ("1.", "1.", false),
            ("+90071992547409.93", "90071992547409.93", false),
            ("92233720368547758.07", "92233720368547758.07", false),
            ("-92233720368547758.08", "92233720368547758.08", true),
            (
                "999999999999999999999999999999999999999.99",
                "999999999999999999999999999999999999999.99",
                false,
            ),
        ] {
            let signed = legacy_signed_table_amount(text).unwrap();
            assert_eq!(signed.magnitude, magnitude, "{text:?}");
            assert_eq!(signed.negative, negative, "{text:?}");
            assert_eq!(
                legacy_positive_table_amount(text).unwrap().as_deref(),
                (!negative).then_some(magnitude),
                "{text:?}"
            );
        }
    }

    #[test]
    fn legacy_table_amounts_skip_empty_zero_and_malformed_cells() {
        for text in [
            "",
            "  ¥$，,  ",
            "+",
            "-",
            "0",
            "+00.",
            "-.00",
            ".",
            "+.",
            "1..0",
            "1.2.3",
            "-+1",
            "++1",
            "1 2.3",
            "１.０",
            "−1.0",
            "NaN",
            "1e",
            "1E+",
            "1e--2",
            "1e2e3",
            "1e.3",
            "1..2e3",
            "e3",
            ".e3",
            "+0.0e+3",
            "-1e3",
            "-Inf",
            "-INFINITY",
            "Infinityx",
        ] {
            assert!(
                legacy_positive_table_amount(text).unwrap().is_none(),
                "{text:?}"
            );
            assert!(legacy_signed_table_amount(text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn legacy_positive_table_amount_rejects_complete_unsupported_positive_cells() {
        for text in ["1e3", "+.1E+3", "1.e-3", "1e-999999", "INF", "+Infinity"] {
            assert!(
                matches!(
                    legacy_positive_table_amount(text),
                    Err(UnsupportedLegacyTableAmount)
                ),
                "{text:?}"
            );
            assert!(legacy_signed_table_amount(text).is_none(), "{text:?}");
        }
    }
}
