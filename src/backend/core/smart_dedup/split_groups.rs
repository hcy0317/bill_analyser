// 中文说明：识别一笔总账单被拆成多笔分账单的场景，按来源、时间窗口和金额求和范围生成 split group。
#[tracing::instrument(level = "debug", skip_all)]
fn find_split_bills(
    bills: &mut [DedupBill],
    excluded: &[bool],
    columns: &DedupColumns,
) -> Vec<SplitGroup> {
    let mut groups = Vec::new();
    if !has_multiple_active_sources(bills, |bill| normalized_source(&bill.source_account_id)) {
        return groups;
    }

    let source_account_ids: Vec<String> = bills
        .iter()
        .map(|bill| normalized_source(&bill.source_account_id))
        .collect();
    let DedupColumns { datetimes, timestamps, amount_cents } = columns;
    let mut unavailable_indices = HashSet::new();
    let active_indices: Vec<usize> = bills
        .iter()
        .enumerate()
        .filter_map(|(index, bill)| {
            (!excluded[index] && !bill.removed && bill.amount != Money::ZERO).then_some(index)
        })
        .collect();
    let split_groups = build_split_source_groups(
        &active_indices,
        timestamps,
        amount_cents,
        &source_account_ids,
    );
    if split_groups.is_empty() {
        return groups;
    }

    for total_index in &active_indices {
        if unavailable_indices.contains(total_index)
            || abs_cents(bills[*total_index].amount) < 1_000
        {
            continue;
        }
        let Some(total_ts) = timestamps[*total_index] else {
            continue;
        };
        let Some(total_dt) = datetimes[*total_index] else {
            continue;
        };
        let total_source = &source_account_ids[*total_index];
        if total_source.is_empty() {
            continue;
        }

        let total = SplitTotalCandidate {
            timestamp: total_ts,
            datetime: total_dt,
            source: total_source,
            amount_cents: amount_cents[*total_index],
        };
        let Some((candidates, source_splits)) = find_split_candidates_for_total(
            &split_groups,
            amount_cents,
            datetimes,
            &unavailable_indices,
            total,
        ) else {
            continue;
        };

        let mut contradicted = false;
        for &index in &candidates {
            if conflicting_transaction_refs([&bills[*total_index], &bills[index]]) {
                unavailable_indices.insert(index);
                contradicted = true;
            }
        }
        if contradicted {
            // A contradicted part may otherwise become a later total or be reused in a split.
            unavailable_indices.insert(*total_index);
            continue;
        }
        bills[*total_index].removed = true;
        unavailable_indices.insert(*total_index);
        let total_template_id = bills[*total_index].template_id.clone();
        for candidate_index in &candidates {
            unavailable_indices.insert(*candidate_index);
            bills[*candidate_index].dedup_type = Some("split".to_string());
            merge_template_id(&mut bills[*candidate_index], &total_template_id);
        }
        groups.push(SplitGroup {
            total_index: *total_index,
            split_indices: candidates,
            total_amount: bills[*total_index].amount,
            source_total: total_source.clone(),
            source_splits,
            reason: format!("总账单({total_source})拆分为多笔分账单"),
        });
    }

    groups
}

// 中文说明：确认当前批次至少存在两个有效来源，避免单一来源内误触发跨来源去重或拆分逻辑。
fn has_multiple_active_sources<F>(bills: &[DedupBill], mut source_for: F) -> bool
where
    F: FnMut(&DedupBill) -> String,
{
    let mut first_source: Option<String> = None;
    for bill in bills {
        if bill.removed {
            continue;
        }
        let source = source_for(bill);
        if source.is_empty() {
            continue;
        }
        match &first_source {
            Some(existing) if existing != &source => return true,
            Some(_) => {}
            None => first_source = Some(source),
        }
    }
    false
}

fn timestamps_from_datetimes(datetimes: &[Option<NaiveDateTime>]) -> Vec<Option<i64>> {
    datetimes
        .iter()
        .map(|datetime| datetime.map(|value| value.and_utc().timestamp()))
        .collect()
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
struct TimeAmountKey {
    bucket: i64,
    amount_cents: i128,
}

type SplitGroupIndex<'a> = HashMap<(i64, i8), Vec<SplitSourceGroup<'a>>>;

struct SplitSourceGroup<'a> {
    source: &'a str,
    indices: Vec<usize>,
    range: SplitAmountRange,
}

#[derive(Debug, Clone, Copy)]
struct SplitTotalCandidate<'a> {
    timestamp: i64,
    datetime: NaiveDateTime,
    source: &'a str,
    amount_cents: i128,
}

#[derive(Debug, Clone, Copy)]
struct SplitAmountRange {
    min_possible_sum: i128,
    max_possible_sum: i128,
}

fn amount_cents_for_bills(bills: &[DedupBill]) -> Vec<i128> {
    bills
        .iter()
        .map(|bill| i128::from(bill.amount.to_cents()))
        .collect()
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：按时间桶和金额建立候选索引，供转账、平台银行、相似和拆分算法快速查找邻近账单。
fn build_time_amount_buckets<I, F>(
    indices: I,
    timestamps: &[Option<i64>],
    mut amount_for: F,
) -> HashMap<TimeAmountKey, Vec<usize>>
where
    I: IntoIterator<Item = usize>,
    F: FnMut(usize) -> i128,
{
    let mut buckets: HashMap<TimeAmountKey, Vec<usize>> = HashMap::new();
    for index in indices {
        if let Some(timestamp) = timestamps.get(index).and_then(|value| *value) {
            buckets
                .entry(TimeAmountKey {
                    bucket: time_bucket_key(timestamp),
                    amount_cents: amount_for(index),
                })
                .or_default()
                .push(index);
        }
    }
    buckets
}

fn nearby_time_amount_indices(
    buckets: &HashMap<TimeAmountKey, Vec<usize>>,
    timestamp: i64,
    amount_cents: i128,
) -> impl Iterator<Item = usize> + '_ {
    let bucket = time_bucket_key(timestamp);
    (bucket - 1..=bucket + 1).flat_map(move |nearby_bucket| {
        buckets
            .get(&TimeAmountKey {
                bucket: nearby_bucket,
                amount_cents,
            })
            .into_iter()
            .flat_map(|values| values.iter().copied())
    })
}

fn amount_tolerance_values(amount_cents: i128) -> impl Iterator<Item = i128> {
    (amount_cents - AMOUNT_TOLERANCE_CENTS)..=(amount_cents + AMOUNT_TOLERANCE_CENTS)
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：按来源、时间桶和金额方向聚合拆分候选，后续用金额范围快速剪枝。
fn build_split_source_groups<'a>(
    indices: &[usize],
    timestamps: &[Option<i64>],
    amount_cents: &[i128],
    source_account_ids: &'a [String],
) -> SplitGroupIndex<'a> {
    let mut groups: HashMap<(i64, i8, &str), Vec<usize>> = HashMap::new();
    for &index in indices {
        let Some(timestamp) = timestamps.get(index).and_then(|value| *value) else {
            continue;
        };
        let source = source_account_ids[index].as_str();
        if source.is_empty() {
            continue;
        }
        let direction = amount_direction(amount_cents[index]);
        if direction == 0 {
            continue;
        }
        groups
            .entry((time_bucket_key(timestamp), direction, source))
            .or_default()
            .push(index);
    }

    // 单笔分组无法拆分。按桶和方向索引其余分组，避免每笔总额遍历所有来源和日期。
    let mut by_bucket = SplitGroupIndex::new();
    for ((bucket, direction, source), indices) in groups {
        if let Some(range) = split_group_possible_sum_range(&indices, amount_cents) {
            by_bucket
                .entry((bucket, direction))
                .or_default()
                .push(SplitSourceGroup {
                    source,
                    indices,
                    range,
                });
        }
    }
    by_bucket
}

fn split_group_possible_sum_range(
    indices: &[usize],
    amount_cents: &[i128],
) -> Option<SplitAmountRange> {
    // 中文说明：为同来源同方向候选估算至少两笔到全量求和的可能范围，用于总账单匹配剪枝。
    if indices.len() < 2 {
        return None;
    }

    let mut values = indices
        .iter()
        .map(|index| amount_cents[*index])
        .collect::<Vec<_>>();
    values.sort_unstable();

    let full_sum = values.iter().sum::<i128>();
    let first = *values.first()?;
    let second = values.get(1).copied()?;
    let last = *values.last()?;
    let before_last = values.get(values.len().saturating_sub(2)).copied()?;

    if last < 0 {
        Some(SplitAmountRange {
            min_possible_sum: full_sum,
            max_possible_sum: before_last + last,
        })
    } else if first > 0 {
        Some(SplitAmountRange {
            min_possible_sum: first + second,
            max_possible_sum: full_sum,
        })
    } else {
        None
    }
}

#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：为某笔总账单寻找可相加匹配的分账候选，要求不同来源、近邻时间和金额和落入容差。
fn find_split_candidates_for_total(
    groups: &SplitGroupIndex<'_>,
    amount_cents: &[i128],
    datetimes: &[Option<NaiveDateTime>],
    matched_indices: &HashSet<usize>,
    total: SplitTotalCandidate<'_>,
) -> Option<(Vec<usize>, String)> {
    let direction = amount_direction(total.amount_cents);
    let total_bucket = time_bucket_key(total.timestamp);
    let mut nearby = (total_bucket - 1..=total_bucket + 1)
        .filter_map(|bucket| groups.get(&(bucket, direction)))
        .flatten()
        .filter(|group| {
            group.source != total.source
                && total.amount_cents >= group.range.min_possible_sum - AMOUNT_TOLERANCE_CENTS
                && total.amount_cents <= group.range.max_possible_sum + AMOUNT_TOLERANCE_CENTS
        })
        .collect::<Vec<_>>();
    // 账单按输入顺序入组，每个索引只属于一组。优先级取原始首行，不能取剩余候选的首行。
    nearby.sort_unstable_by_key(|group| group.indices[0]);

    for group in nearby {
        let candidates = group
            .indices
            .iter()
            .copied()
            .filter(|candidate_index| !matched_indices.contains(candidate_index))
            .filter(|candidate_index| {
                datetimes[*candidate_index]
                    .map(|candidate_dt| {
                        time_close(total.datetime, candidate_dt, TIME_TOLERANCE_SECONDS)
                    })
                    .unwrap_or(false)
            })
            .collect::<Vec<_>>();
        if candidates.len() < 2 {
            continue;
        }
        let split_sum = candidates
            .iter()
            .map(|index| amount_cents[*index])
            .sum::<i128>();
        if (split_sum - total.amount_cents).abs() <= AMOUNT_TOLERANCE_CENTS {
            return Some((candidates, group.source.to_string()));
        }
    }
    None
}

fn amount_direction(amount_cents: i128) -> i8 {
    match amount_cents.cmp(&0) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}
