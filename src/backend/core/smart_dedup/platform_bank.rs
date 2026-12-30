#[derive(Clone, Copy, Default)]
enum PlatformBankDegree {
    #[default]
    NoCandidates,
    Sole(usize),
    Competing,
}

impl PlatformBankDegree {
    fn observe(&mut self, partner: usize) {
        *self = match self {
            Self::NoCandidates => Self::Sole(partner),
            Self::Sole(_) | Self::Competing => Self::Competing,
        };
    }
}

// 中文说明：只折叠双方候选均唯一的同批平台银行重复，并标出弱去重不得处理的歧义行。
#[tracing::instrument(level = "debug", skip_all)]
fn find_platform_bank_duplicates(
    bills: &mut [DedupBill],
    excluded: &mut [bool],
    columns: &DedupColumns,
) -> Vec<DuplicateGroup> {
    let source_types: Vec<String> = bills.iter().map(DedupBill::source_type).collect();
    let DedupColumns { datetimes, timestamps, amount_cents } = columns;
    let platform_indices: Vec<usize> = bills
        .iter()
        .enumerate()
        .filter_map(|(index, bill)| {
            (!bill.removed && is_platform_source(&source_types[index])).then_some(index)
        })
        .collect();
    let bank_indices: Vec<usize> = bills
        .iter()
        .enumerate()
        .filter_map(|(index, bill)| {
            (!bill.removed && is_bank_source(&source_types[index])).then_some(index)
        })
        .collect();

    if platform_indices.is_empty() || bank_indices.is_empty() {
        return Vec::new();
    }

    let bank_time_amount_buckets =
        build_time_amount_buckets(bank_indices, timestamps, |index| amount_cents[index].abs());
    let mut degrees = vec![PlatformBankDegree::default(); bills.len()];
    // 先从未改写的账单统计双边度数；只保留唯一候选，不保存所有边。
    for &platform_index in &platform_indices {
        let (Some(platform_ts), Some(platform_dt)) =
            (timestamps[platform_index], datetimes[platform_index])
        else {
            continue;
        };

        for target_amount in amount_tolerance_values(amount_cents[platform_index].abs()) {
            for bank_index in
                nearby_time_amount_indices(&bank_time_amount_buckets, platform_ts, target_amount)
            {
                let Some(bank_dt) = datetimes[bank_index] else {
                    continue;
                };
                if !time_close(platform_dt, bank_dt, TIME_TOLERANCE_SECONDS)
                    || !abs_amount_close(bills[platform_index].amount, bills[bank_index].amount)
                    || !is_platform_bank_duplicate_candidate(
                        &bills[platform_index],
                        &bills[bank_index],
                    )
                {
                    continue;
                }

                degrees[platform_index].observe(bank_index);
                degrees[bank_index].observe(platform_index);
            }
        }
    }

    // 竞争节点以及唯一候选正在被争抢的节点都不得进入后续弱去重。
    for (degree, blocked) in degrees.iter().zip(excluded.iter_mut()) {
        *blocked |= match *degree {
            PlatformBankDegree::NoCandidates => false,
            PlatformBankDegree::Sole(partner) => {
                matches!(degrees[partner], PlatformBankDegree::Competing)
            }
            PlatformBankDegree::Competing => true,
        };
    }

    let mut groups = Vec::new();
    for platform_index in platform_indices {
        let PlatformBankDegree::Sole(bank_index) = degrees[platform_index] else {
            continue;
        };
        // Already blocked rows remain in the immutable graph: removing them must
        // not make another candidate look unique on either side.
        if excluded[platform_index]
            || excluded[bank_index]
            || conflicting_transaction_refs([&bills[platform_index], &bills[bank_index]])
            || has_conflicting_platform_bank_merchants(&bills[platform_index], &bills[bank_index])
        {
            excluded[platform_index] = true;
            excluded[bank_index] = true;
            continue;
        }
        merge_bill_fields(bills, platform_index, bank_index, true);
        bills[platform_index].dedup_type =
            Some(DeduplicationType::PlatformBank.as_str().to_string());
        groups.push(DuplicateGroup {
            dedup_type: DeduplicationType::PlatformBank,
            bill_indices: vec![platform_index, bank_index],
            keep_index: platform_index,
            remove_indices: vec![bank_index],
            reason: format!(
                "支付平台({})与银行({})重复，金额={}，保留平台账单",
                bills[platform_index].source_type(),
                bills[bank_index].source_type(),
                bills[platform_index].amount.to_yuan_string()
            ),
        });
    }

    groups
}
