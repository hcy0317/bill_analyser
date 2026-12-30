use bill_analyser_core::schedules::{settle_occurrence_amounts, ScheduleRule};
use chrono::NaiveDate;

fn date(value: &str) -> NaiveDate {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
}

#[test]
fn actual_allocations_partial_refunds_overpayment_and_unknown_are_distinct() {
    for (payments, refunds, net, remaining, excess) in [
        (6000, 0, 6000, 4000, 0),
        (6000, 2000, 4000, 6000, 0),
        (15000, 2000, 13000, 0, 3000),
        (0, 2000, -2000, 10000, 0),
    ] {
        let result = settle_occurrence_amounts(10000, payments, refunds, false).unwrap();
        assert_eq!(result.matched_amount_cents, Some(net));
        assert_eq!(result.remaining_amount_cents, Some(remaining));
        assert_eq!(result.overpayment_cents, Some(excess));
    }
    let unknown = settle_occurrence_amounts(10000, 6000, 0, true).unwrap();
    assert_eq!(unknown.remaining_amount_cents, None);
    assert_eq!(unknown.matched_amount_cents, None);
    assert_eq!(unknown.overpayment_cents, None);
    assert!(settle_occurrence_amounts(-1, 0, 0, false).is_err());
    assert!(settle_occurrence_amounts(0, -1, 0, false).is_err());
    assert!(settle_occurrence_amounts(0, 0, -1, false).is_err());
    assert!(settle_occurrence_amounts(1, i128::MAX, 0, false).is_err());
}

fn rule(kind: Option<i64>, frequency: &str, start: &str) -> ScheduleRule {
    ScheduleRule::parse(kind, frequency, start, None).unwrap()
}

#[test]
fn calendar_months_skip_missing_days_without_drifting_anchor() {
    let monthly = rule(Some(2), "31", "2024-01-31");
    assert!(!monthly.due_on(date("2024-02-29")));
    assert!(monthly.due_on(date("2024-03-31")));
    assert!(!monthly.due_on(date("2024-04-30")));
    let leap = rule(None, "yearly", "2024-02-29");
    assert!(!leap.due_on(date("2025-02-28")));
    assert!(leap.due_on(date("2028-02-29")));
}

#[test]
fn named_rules_and_numeric_weekdays_share_one_calendar_contract() {
    for (frequency, expected, not_due) in [
        ("daily", "2024-01-02", "2023-12-31"),
        ("weekly", "2024-01-08", "2024-01-02"),
        ("biweekly", "2024-01-15", "2024-01-08"),
        ("monthly", "2024-02-01", "2024-01-02"),
        ("bimonthly", "2024-03-01", "2024-02-01"),
        ("quarterly", "2024-04-01", "2024-02-01"),
        ("semiannual", "2024-07-01", "2024-02-01"),
        ("annual", "2025-01-01", "2024-02-01"),
        ("every_10_days", "2024-01-11", "2024-01-02"),
        ("yearly", "2025-01-01", "2024-02-01"),
    ] {
        let schedule = rule(None, frequency, "2024-01-01");
        assert!(schedule.due_on(date(expected)), "{frequency}");
        assert!(!schedule.due_on(date(not_due)), "{frequency}");
    }
    let weekdays = rule(Some(1), "0,3,3", "2024-01-01");
    assert!(weekdays.due_on(date("2024-01-03")));
    assert!(weekdays.due_on(date("2024-01-07")));
    assert!(!weekdays.due_on(date("2024-01-08")));
    assert!(rule(Some(1), "", "2024-01-01").due_on(date("2024-01-08")));
    assert!(rule(Some(2), "", "2024-01-01").due_on(date("2024-02-01")));
}

#[test]
fn rule_boundaries_and_invalid_data_fail_closed() {
    assert!(rule(Some(2), "monthly", "2024-01-01").due_on(date("2024-02-01")));
    assert!(rule(Some(1), "weekly", "2024-01-01").due_on(date("2024-01-08")));
    let ended = ScheduleRule::parse(Some(1), "1", "2024-01-01", Some("2024-01-08")).unwrap();
    assert!(ended.due_on(date("2024-01-08")));
    assert!(!ended.due_on(date("2024-01-15")));
    assert!(!ended.due_on(date("2023-12-25")));
    for (kind, frequency, start, end) in [
        (Some(1), "7", "2024-01-01", None),
        (Some(2), "0", "2024-01-01", None),
        (Some(2), "32", "2024-01-01", None),
        (Some(2), "1,broken", "2024-01-01", None),
        (Some(3), "1", "2024-01-01", None),
        (None, "unsupported", "2024-01-01", None),
        (None, "every_0_days", "2024-01-01", None),
        (None, "every_bad_days", "2024-01-01", None),
        (None, "monthly", "bad", None),
        (None, "monthly", "2024-01-01", Some("bad")),
        (None, "monthly", "2024-01-01", Some("2023-01-01")),
        (Some(0), "", "2024-01-01", None),
    ] {
        assert!(ScheduleRule::parse(kind, frequency, start, end).is_err());
    }
    assert!(rule(Some(0), "monthly", "2024-01-31").due_on(date("2024-03-31")));
}
