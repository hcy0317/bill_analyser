//! Calendar rules shared by occurrence discovery and existing recurring matching.
//! Missing calendar days are skipped, never clamped into a different occurrence.

use std::collections::BTreeSet;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OccurrenceAmounts {
    pub matched_amount_cents: Option<i64>,
    pub remaining_amount_cents: Option<i64>,
    pub overpayment_cents: Option<i64>,
}

/// Allocation evidence changes fulfillment only; it never creates cash movements.
/// Uncertain source evidence remains unknown, while confirmed deletion contributes zero.
pub fn settle_occurrence_amounts(
    expected_cents: i64,
    payments: i128,
    refunds: i128,
    requires_review: bool,
) -> Result<OccurrenceAmounts, &'static str> {
    if expected_cents < 0 || payments < 0 || refunds < 0 {
        return Err("invalid occurrence amounts");
    }
    if requires_review {
        return Ok(OccurrenceAmounts {
            matched_amount_cents: None,
            remaining_amount_cents: None,
            overpayment_cents: None,
        });
    }
    let net = payments
        .checked_sub(refunds)
        .ok_or("occurrence amount overflow")?;
    let expected = i128::from(expected_cents);
    let convert = |value| i64::try_from(value).map_err(|_| "occurrence amount overflow");
    Ok(OccurrenceAmounts {
        matched_amount_cents: Some(convert(net)?),
        remaining_amount_cents: Some(convert((expected - net.max(0)).max(0))?),
        overpayment_cents: Some(convert((net - expected).max(0))?),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleRule {
    start: NaiveDate,
    end: Option<NaiveDate>,
    frequency: Frequency,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Frequency {
    Days(i64),
    Months(i32),
    Weekdays(BTreeSet<u32>),
    Monthdays(BTreeSet<u32>),
}

impl ScheduleRule {
    pub fn parse(
        kind: Option<i64>,
        frequency: &str,
        start: &str,
        end: Option<&str>,
    ) -> Result<Self, &'static str> {
        let parse_date = |value: &str| {
            NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| "invalid schedule date")
        };
        let start = parse_date(start)?;
        let end = end
            .filter(|value| !value.is_empty())
            .map(parse_date)
            .transpose()?;
        if end.is_some_and(|end| end < start) {
            return Err("schedule end precedes start");
        }
        let frequency = match (kind, frequency.trim()) {
            (Some(1), "weekly") | (Some(2), "monthly") => "",
            (_, value) => value,
        };
        let rule = match kind {
            Some(1 | 2) => {
                let weekly = kind == Some(1);
                let values = if frequency.is_empty() {
                    BTreeSet::from([if weekly {
                        start.weekday().num_days_from_sunday()
                    } else {
                        start.day()
                    }])
                } else {
                    frequency
                        .split(',')
                        .map(|value| {
                            value
                                .trim()
                                .parse::<u32>()
                                .map_err(|_| "invalid schedule frequency")
                        })
                        .collect::<Result<BTreeSet<_>, _>>()?
                };
                if values.iter().any(|value| {
                    if weekly {
                        *value > 6
                    } else {
                        !(1..=31).contains(value)
                    }
                }) {
                    return Err("invalid schedule frequency");
                }
                if weekly {
                    Frequency::Weekdays(values)
                } else {
                    Frequency::Monthdays(values)
                }
            }
            None | Some(0) => match frequency {
                "daily" => Frequency::Days(1),
                "weekly" => Frequency::Days(7),
                "biweekly" => Frequency::Days(14),
                "monthly" => Frequency::Months(1),
                "bimonthly" => Frequency::Months(2),
                "quarterly" => Frequency::Months(3),
                "semiannual" => Frequency::Months(6),
                "annual" | "yearly" => Frequency::Months(12),
                _ => {
                    let interval = frequency
                        .strip_prefix("every_")
                        .and_then(|value| value.strip_suffix("_days"))
                        .and_then(|value| value.parse::<i64>().ok())
                        .filter(|value| *value > 0)
                        .ok_or("unsupported schedule frequency")?;
                    Frequency::Days(interval)
                }
            },
            _ => return Err("unsupported schedule frequency"),
        };
        Ok(Self {
            start,
            end,
            frequency: rule,
        })
    }

    pub fn due_on(&self, date: NaiveDate) -> bool {
        if date < self.start || self.end.is_some_and(|end| date > end) {
            return false;
        }
        match &self.frequency {
            Frequency::Days(interval) => (date - self.start).num_days() % interval == 0,
            Frequency::Months(interval) => {
                let months = (date.year() - self.start.year()) * 12 + date.month() as i32
                    - self.start.month() as i32;
                months % interval == 0 && date.day() == self.start.day()
            }
            Frequency::Weekdays(days) => days.contains(&date.weekday().num_days_from_sunday()),
            Frequency::Monthdays(days) => days.contains(&date.day()),
        }
    }
}
