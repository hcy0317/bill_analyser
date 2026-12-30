// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use axum::http::HeaderMap;
use bill_analyser_core::statistics::{
    parse_statistics_timestamp_range, parse_statistics_year_month_range,
    validate_asset_trends_span, StatisticsTimestampRange, StatisticsYearMonthRange,
    StatisticsYearMonthRangeMode,
};
use bill_analyser_db::{StatisticsAllDateRange, StatisticsBillFilters};
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use serde::Deserialize;
use serde_json::Value;

use super::response::{
    asset_trends_error_response, bad_request, statistics_error_response, RouteResult,
};
#[derive(Debug, Default, Deserialize)]
pub(super) struct CategoryStatisticsQuery {
    #[serde(rename = "startTime")]
    pub(super) start_time_camel: Option<String>,
    #[serde(rename = "endTime")]
    pub(super) end_time_camel: Option<String>,
    pub(super) start_time: Option<String>,
    pub(super) end_time: Option<String>,
    pub(super) keyword: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct CategoryTrendsQuery {
    #[serde(rename = "startYearMonth")]
    pub(super) start_year_month_camel: Option<String>,
    #[serde(rename = "endYearMonth")]
    pub(super) end_year_month_camel: Option<String>,
    pub(super) start_year_month: Option<String>,
    pub(super) end_year_month: Option<String>,
    pub(super) keyword: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct BasicStatisticsQuery {
    #[serde(rename = "type")]
    pub(super) transaction_type: Option<String>,
    pub(super) start_date: Option<String>,
    pub(super) end_date: Option<String>,
    pub(super) limit: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct TransactionAmountsQuery {
    pub(super) use_transaction_timezone: Option<String>,
    pub(super) utc_offset: Option<String>,
    pub(super) query: Option<String>,
    pub(super) periods: Option<String>,
    pub(super) exclude_account_ids: Option<String>,
    pub(super) exclude_category_ids: Option<String>,
}

impl TransactionAmountsQuery {
    pub(super) fn offset_minutes(&self, headers: &HeaderMap) -> RouteResult<i32> {
        let offset = self
            .utc_offset
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::parse::<i32>)
            .transpose()
            .map_err(|_| Box::new(bad_request("Invalid utc_offset")))?;
        // Both modes use client calendar days; validate the flag even though the stored
        // wall clocks have no per-transaction offsets to apply.
        self.use_transaction_timezone
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::parse::<bool>)
            .transpose()
            .map_err(|_| Box::new(bad_request("Invalid use_transaction_timezone")))?;
        timezone_offset_minutes(headers, offset)
    }
}

/// Minutes east of UTC. Explicit overview parameters override the browser header.
pub(super) fn timezone_offset_minutes(
    headers: &HeaderMap,
    utc_offset: Option<i32>,
) -> RouteResult<i32> {
    let invalid_header = || Box::new(bad_request("Invalid X-Timezone-Offset header"));
    let offset = match (utc_offset, headers.get("X-Timezone-Offset")) {
        (Some(offset), _) => offset,
        (None, None) => 0,
        (None, Some(raw)) => {
            let text = raw.to_str().map_err(|_| invalid_header())?.trim();
            if text.is_empty() {
                0
            } else {
                text.parse().map_err(|_| invalid_header())?
            }
        }
    };
    if !(-840..=840).contains(&offset) {
        return Err(if utc_offset.is_some() {
            Box::new(bad_request("Invalid utc_offset"))
        } else {
            invalid_header()
        });
    }
    Ok(offset)
}

pub(super) fn statistics_exclusion_ids(value: Option<&str>) -> Option<Vec<i64>> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| id.parse::<i64>().ok().filter(|id| *id > 0))
        .collect()
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct AnalyzerStatisticsQuery {
    pub(super) period: Option<String>,
    pub(super) category: Option<String>,
    #[serde(rename = "type")]
    pub(super) compare_type: Option<String>,
    pub(super) main_category: Option<String>,
    pub(super) granularity: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct InsightsAnomaliesQuery {
    pub(super) months: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ExchangeRatesQuery {
    pub(super) base_currency: Option<String>,
    pub(super) base: Option<String>,
    pub(super) provider: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct UserCustomExchangeRateRequest {
    pub(super) currency: Option<String>,
    pub(super) rate: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ResolvedTimestampRange {
    pub(super) start_time: i64,
    pub(super) end_time: i64,
    pub(super) start_date: Option<String>,
    pub(super) end_date: Option<String>,
}

pub(super) fn timestamp_range_from_query(
    start_raw: Option<&str>,
    end_raw: Option<&str>,
    default_current_month: bool,
) -> RouteResult<ResolvedTimestampRange> {
    let (start_raw, end_raw) = match (start_raw, end_raw) {
        (Some(start), Some(end)) => (start.to_string(), end.to_string()),
        _ if default_current_month => {
            let (start, end) = current_month_timestamp_range();
            (start.to_string(), end.to_string())
        }
        _ => (String::new(), String::new()),
    };
    match parse_statistics_timestamp_range(Some(&start_raw), Some(&end_raw)) {
        Ok(StatisticsTimestampRange::All) => Ok(ResolvedTimestampRange {
            start_time: 0,
            end_time: 0,
            start_date: None,
            end_date: None,
        }),
        Ok(StatisticsTimestampRange::Bounded {
            start_time,
            end_time,
        }) => {
            let start_date = date_from_timestamp(start_time).ok_or_else(|| {
                Box::new(bad_request(
                    "Invalid timestamp format: timestamp out of range",
                ))
            })?;
            let end_date = date_from_timestamp(end_time).ok_or_else(|| {
                Box::new(bad_request(
                    "Invalid timestamp format: timestamp out of range",
                ))
            })?;
            Ok(ResolvedTimestampRange {
                start_time,
                end_time,
                start_date: Some(start_date.to_string()),
                end_date: Some(end_date.to_string()),
            })
        }
        Err(error) => Err(Box::new(statistics_error_response(error, false))),
    }
}

pub(super) fn year_month_range_from_values(
    start_raw: &str,
    end_raw: &str,
    all_range: Option<StatisticsAllDateRange>,
) -> RouteResult<Option<StatisticsYearMonthRange>> {
    match parse_statistics_year_month_range(Some(start_raw), Some(end_raw)) {
        Ok(StatisticsYearMonthRangeMode::Bounded(range)) => Ok(Some(range)),
        Ok(StatisticsYearMonthRangeMode::All) => {
            let Some(range) = all_range else {
                return Ok(None);
            };
            let start = range.start_date.chars().take(7).collect::<String>();
            let end = range.end_date.chars().take(7).collect::<String>();
            match parse_statistics_year_month_range(Some(&start), Some(&end)) {
                Ok(StatisticsYearMonthRangeMode::Bounded(range)) => Ok(Some(range)),
                Ok(StatisticsYearMonthRangeMode::All) => Ok(None),
                Err(error) => Err(Box::new(statistics_error_response(error, true))),
            }
        }
        Err(error) => Err(Box::new(statistics_error_response(error, true))),
    }
}

pub(super) fn default_year_month_query_values(
    start_raw: Option<&str>,
    end_raw: Option<&str>,
) -> (String, String) {
    match (start_raw, end_raw) {
        (Some(start), Some(end)) => (start.to_string(), end.to_string()),
        _ => {
            let now = Local::now();
            (format!("{}01", now.year()), format!("{}12", now.year()))
        }
    }
}

pub(super) fn asset_date_range_from_all_range(
    all_range: Option<StatisticsAllDateRange>,
) -> RouteResult<Option<(NaiveDate, NaiveDate)>> {
    let Some(range) = all_range else {
        return Ok(None);
    };
    Ok(Some((
        parse_date_prefix(&range.start_date)?,
        parse_date_prefix(&range.end_date)?,
    )))
}

pub(super) fn asset_date_range_from_timestamp_range(
    range: ResolvedTimestampRange,
) -> RouteResult<Option<(NaiveDate, NaiveDate)>> {
    let (Some(start_date), Some(end_date)) = (range.start_date, range.end_date) else {
        return Ok(None);
    };
    validate_asset_trends_span(range.start_time, range.end_time, false)
        .map_err(|error| Box::new(asset_trends_error_response(error)))?;
    Ok(Some((
        parse_date_prefix(&start_date)?,
        parse_date_prefix(&end_date)?,
    )))
}

pub(super) fn bill_filters_for_timestamp_range(
    range: &ResolvedTimestampRange,
    keyword: Option<&str>,
) -> StatisticsBillFilters {
    StatisticsBillFilters {
        start_date: range.start_date.clone(),
        end_date: range.end_date.clone(),
        keyword: keyword
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string),
        ..StatisticsBillFilters::default()
    }
}

pub(super) fn parse_date_prefix(value: &str) -> RouteResult<NaiveDate> {
    NaiveDate::parse_from_str(
        value
            .get(..10)
            .ok_or_else(|| Box::new(bad_request("Invalid timestamp format: invalid date")))?,
        "%Y-%m-%d",
    )
    .map_err(|_| Box::new(bad_request("Invalid timestamp format: invalid date")))
}

pub(super) fn current_month_timestamp_range() -> (i64, i64) {
    let now = Local::now();
    let month_start = Local
        .with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
        .single()
        .unwrap_or(now);
    let next_month = if now.month() == 12 {
        Local.with_ymd_and_hms(now.year() + 1, 1, 1, 0, 0, 0)
    } else {
        Local.with_ymd_and_hms(now.year(), now.month() + 1, 1, 0, 0, 0)
    }
    .single()
    .unwrap_or(now);
    (month_start.timestamp(), next_month.timestamp() - 1)
}

pub(super) fn date_from_timestamp(value: i64) -> Option<NaiveDate> {
    Local
        .timestamp_opt(value, 0)
        .single()
        .map(|datetime| datetime.date_naive())
}
pub(super) fn non_empty_string(value: Option<&String>) -> Option<String> {
    value
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

pub(super) fn analyzer_period(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("month")
        .to_string()
}

pub(super) fn insights_analyzed_months(value: Option<&str>) -> Result<u32, String> {
    let Some(raw) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(6);
    };
    raw.parse::<u32>()
        .map(|months| months.min(24))
        .map_err(|_| format!("invalid literal for int() with base 10: '{raw}'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn overview_query_parses_blank_and_invalid_timezone_values_as_json() {
        let mut headers = HeaderMap::new();
        headers.insert("X-Timezone-Offset", "-300".parse().unwrap());
        let parse = |text: &str| {
            let uri = format!("/?{text}").parse().unwrap();
            let axum::extract::Query(query) =
                axum::extract::Query::<TransactionAmountsQuery>::try_from_uri(&uri).unwrap();
            query.offset_minutes(&headers)
        };
        assert_eq!(
            parse("utc_offset=&use_transaction_timezone=").unwrap(),
            -300
        );
        assert_eq!(
            parse("utc_offset=%20&use_transaction_timezone=%20").unwrap(),
            -300
        );
        assert_eq!(
            parse("utc_offset=480&use_transaction_timezone=true").unwrap(),
            480
        );
        for (input, field) in [
            ("utc_offset=abc", "utc_offset"),
            ("utc_offset=841", "utc_offset"),
            ("use_transaction_timezone=oops", "use_transaction_timezone"),
        ] {
            let response = parse(input).unwrap_err();
            assert_eq!(response.status(), 400);
            assert_eq!(response.headers()["content-type"], "application/json");
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&bytes).unwrap(),
                serde_json::json!({
                    "success": false, "error": format!("Invalid {field}")
                })
            );
        }
    }

    #[test]
    fn timezone_offset_is_east_positive_with_explicit_query_precedence() {
        let mut headers = HeaderMap::new();
        assert_eq!(timezone_offset_minutes(&headers, None).unwrap(), 0);
        for (text, expected) in [(" ", 0), (" -840 ", -840), ("840", 840)] {
            headers.insert("X-Timezone-Offset", text.parse().unwrap());
            assert_eq!(timezone_offset_minutes(&headers, None).unwrap(), expected);
        }
        for text in ["bad", "-841", "841"] {
            headers.insert("X-Timezone-Offset", text.parse().unwrap());
            assert!(timezone_offset_minutes(&headers, None).is_err());
            assert_eq!(timezone_offset_minutes(&headers, Some(480)).unwrap(), 480);
        }
        headers.insert(
            "X-Timezone-Offset",
            axum::http::HeaderValue::from_bytes(&[0xff]).unwrap(),
        );
        assert!(timezone_offset_minutes(&headers, None).is_err());
        assert!(timezone_offset_minutes(&headers, Some(-841)).is_err());
        assert!(timezone_offset_minutes(&headers, Some(841)).is_err());
    }

    fn local_timestamp(year: i32, month: u32, day: u32) -> i64 {
        Local
            .with_ymd_and_hms(year, month, day, 0, 0, 0)
            .single()
            .expect("local test timestamp")
            .timestamp()
    }

    #[test]
    fn timestamp_queries_preserve_all_and_bounded_contracts() {
        let all =
            timestamp_range_from_query(Some("0"), Some("0"), false).expect("all timestamp range");
        assert_eq!(
            all,
            ResolvedTimestampRange {
                start_time: 0,
                end_time: 0,
                start_date: None,
                end_date: None,
            }
        );

        let start = local_timestamp(2026, 3, 1);
        let end = local_timestamp(2026, 3, 31);
        let bounded =
            timestamp_range_from_query(Some(&start.to_string()), Some(&end.to_string()), false)
                .expect("bounded timestamp range");
        assert_eq!(bounded.start_time, start);
        assert_eq!(bounded.end_time, end);
        assert_eq!(bounded.start_date.as_deref(), Some("2026-03-01"));
        assert_eq!(bounded.end_date.as_deref(), Some("2026-03-31"));

        let defaulted =
            timestamp_range_from_query(None, None, true).expect("default current month");
        assert!(defaulted.start_time <= defaulted.end_time);
        assert!(defaulted.start_date.is_some());
        assert!(timestamp_range_from_query(Some("bad"), Some("0"), false).is_err());
    }

    #[test]
    fn year_month_and_asset_range_helpers_keep_route_fallbacks() {
        let explicit = default_year_month_query_values(Some("202601"), Some("202612"));
        assert_eq!(explicit, ("202601".to_string(), "202612".to_string()));

        let all_range = StatisticsAllDateRange {
            start_date: "2026-02-03".to_string(),
            end_date: "2026-04-05".to_string(),
        };
        let range = year_month_range_from_values("197001", "0", Some(all_range.clone()))
            .expect("all range")
            .expect("resolved all range");
        assert_eq!(range.start_date, "2026-02-01");
        assert_eq!(range.end_date, "2026-04-30");

        let asset_all = asset_date_range_from_all_range(Some(all_range))
            .expect("asset all date range")
            .expect("asset range");
        assert_eq!(asset_all.0.to_string(), "2026-02-03");
        assert_eq!(asset_all.1.to_string(), "2026-04-05");

        let start = local_timestamp(2026, 3, 1);
        let end = local_timestamp(2026, 3, 2);
        let asset_bounded = asset_date_range_from_timestamp_range(ResolvedTimestampRange {
            start_time: start,
            end_time: end,
            start_date: Some("2026-03-01".to_string()),
            end_date: Some("2026-03-02".to_string()),
        })
        .expect("asset timestamp date range")
        .expect("asset bounded range");
        assert_eq!(asset_bounded.0.to_string(), "2026-03-01");
        assert_eq!(asset_bounded.1.to_string(), "2026-03-02");
    }

    #[test]
    fn filter_and_scalar_helpers_trim_defaults_and_errors() {
        let filters = bill_filters_for_timestamp_range(
            &ResolvedTimestampRange {
                start_time: 1,
                end_time: 2,
                start_date: Some("2026-03-01".to_string()),
                end_date: Some("2026-03-31".to_string()),
            },
            Some("  coffee  "),
        );
        assert_eq!(filters.start_date.as_deref(), Some("2026-03-01"));
        assert_eq!(filters.end_date.as_deref(), Some("2026-03-31"));
        assert_eq!(filters.keyword.as_deref(), Some("coffee"));

        assert_eq!(
            parse_date_prefix("2026-03-01T10:00:00")
                .unwrap()
                .to_string(),
            "2026-03-01"
        );
        assert!(parse_date_prefix("bad").is_err());
        assert_eq!(
            non_empty_string(Some(&"  value  ".to_string())).as_deref(),
            Some("value")
        );
        assert_eq!(analyzer_period(None), "month");
        assert_eq!(analyzer_period(Some("  year  ")), "year");
        assert_eq!(insights_analyzed_months(None).unwrap(), 6);
        assert_eq!(insights_analyzed_months(Some("48")).unwrap(), 24);
        assert_eq!(
            insights_analyzed_months(Some("abc")).unwrap_err(),
            "invalid literal for int() with base 10: 'abc'"
        );
    }
}
