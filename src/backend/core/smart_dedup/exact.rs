// 中文导读：同批完全重复账单折叠规则。
// 维护重点：按四字段原值分组，保留来源证据。
// 不变式：完全重复只折叠当前 runtime 批次，不执行跨批或历史账单写入。

#[derive(PartialEq, Eq, Hash)]
struct ExactDedupKey<'a> {
    date: &'a str,
    amount_cents: i64,
    counterparty: &'a str,
    description: &'a str,
}

enum ExactBucket {
    Single(usize),
    Multiple(Vec<usize>),
}

#[tracing::instrument(level = "debug", skip_all)]
fn find_exact_duplicates(bills: &mut [DedupBill], excluded: &mut [bool]) -> Vec<DuplicateGroup> {
    // 借用账单文本建桶，只带出重复组的索引，再修改账单。
    let duplicate_buckets: Vec<_> = {
        let mut by_key: HashMap<ExactDedupKey<'_>, ExactBucket> = HashMap::new();
        for (index, bill) in bills.iter().enumerate() {
            if !bill.removed && !excluded[index] {
                let key = ExactDedupKey {
                    date: &bill.date,
                    amount_cents: bill.amount.to_cents(),
                    counterparty: &bill.counterparty,
                    description: &bill.description,
                };
                by_key
                    .entry(key)
                    .and_modify(|bucket| match bucket {
                        ExactBucket::Single(first) => {
                            *bucket = ExactBucket::Multiple(vec![*first, index]);
                        }
                        ExactBucket::Multiple(indices) => indices.push(index),
                    })
                    .or_insert(ExactBucket::Single(index));
            }
        }
        by_key
            .into_values()
            .filter_map(|bucket| match bucket {
                ExactBucket::Single(_) => None,
                ExactBucket::Multiple(indices) => Some(indices),
            })
            .collect()
    };

    let mut groups = Vec::new();
    for mut indices in duplicate_buckets {
        if conflicting_transaction_refs(indices.iter().map(|&index| &bills[index])) {
            indices.iter().for_each(|&index| excluded[index] = true);
            continue;
        }
        indices.sort_by_key(|index| source_priority(&bills[*index].source_type()));
        let keep_index = indices[0];
        let remove_indices = indices[1..].to_vec();
        for index in &remove_indices {
            merge_bill_fields(bills, keep_index, *index, true);
        }
        bills[keep_index].dedup_type = Some(DeduplicationType::Exact.as_str().to_string());
        groups.push(DuplicateGroup {
            dedup_type: DeduplicationType::Exact,
            bill_indices: indices,
            keep_index,
            remove_indices,
            reason: format!(
                "完全重复，保留 {} 来源",
                bills[keep_index].source_identifier()
            ),
        });
    }

    groups
}
