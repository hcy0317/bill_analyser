/// 查询用户账单的最小和最大日期，用于统计页“全部时间”范围兜底。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn find_postgres_statistics_all_date_range(
    pool: &PostgresPool,
    user_id: UserId,
) -> DbResult<Option<StatisticsAllDateRange>> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let row = sqlx::query(
        "
        SELECT
            MIN(occurred_at::date)::TEXT AS start_date,
            MAX(occurred_at::date)::TEXT AS end_date
        FROM bills
        WHERE user_id = $1 AND is_deleted = false
        ",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let start_date: Option<String> = row.try_get("start_date")?;
    let end_date: Option<String> = row.try_get("end_date")?;
    let (Some(start_date), Some(end_date)) = (start_date, end_date) else {
        return Ok(None);
    };
    if start_date.trim().is_empty() || end_date.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(StatisticsAllDateRange {
        start_date,
        end_date,
    }))
}

fn analyzer_trend_period_window(
    period: &str,
    today: NaiveDate,
    offset: i64,
) -> Option<(String, NaiveDate, NaiveDate)> {
    match period {
        "month" => {
            let first = today.with_day(1)?;
            let start = first.checked_sub_months(chrono::Months::new(offset.try_into().ok()?))?;
            let end = start
                .checked_add_months(chrono::Months::new(1))?
                .pred_opt()?;
            Some((format!("{}-{:02}", start.year(), start.month()), start, end))
        }
        "year" => {
            let year = today.year() - offset as i32;
            let start = first_day(year, 1)?;
            let end = first_day(year, 12)?.with_day(31)?;
            Some((format!("{year:04}"), start, end))
        }
        _ => None,
    }
}

fn first_day(year: i32, month: u32) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(year, month, 1)
}

#[cfg(test)]
#[test]
fn analyzer_months_are_consecutive_complete_calendar_months() {
    for (today, last_end) in [
        ("2026-03-01", "2026-02-28"),
        ("2026-08-31", "2026-07-31"),
        ("2024-02-29", "2024-01-31"),
        ("2024-03-01", "2024-02-29"),
    ] {
        let today = today.parse::<NaiveDate>().unwrap();
        let mut next = first_day(today.year() - 1, today.month()).unwrap();
        for offset in (1..=12).rev() {
            let (key, start, end) = analyzer_trend_period_window("month", today, offset).unwrap();
            assert_eq!(start, next);
            assert_eq!(start.day(), 1);
            assert_eq!(key, start.format("%Y-%m").to_string());
            assert_eq!(end.month(), start.month());
            next = end.succ_opt().unwrap();
        }
        assert_eq!(next.pred_opt().unwrap().to_string(), last_end);
    }
    assert!(analyzer_trend_period_window("month", NaiveDate::MIN, 1).is_none());
}
