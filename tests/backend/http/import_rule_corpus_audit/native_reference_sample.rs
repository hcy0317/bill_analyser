use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

const SELECTOR_LIMIT: usize = 20;

/// Private audit sample: eligible template rows and all pre-dedup reference occurrences.
#[derive(Default)]
pub(super) struct NativeReferenceSample {
    // Digest first gives selectors a stable order independent of observation/recording order.
    occurrences: BTreeMap<(String, usize), Vec<usize>>,
    eligible: BTreeSet<usize>,
    field_groups: BTreeMap<usize, [u8; 32]>,
    raw_groups: BTreeMap<[u8; 32], RawGroup>,
}

impl NativeReferenceSample {
    /// Observe every native template occurrence; only replay-wide unique indices may be used.
    pub(super) fn observe(
        &mut self,
        file_ordinal: usize,
        template_index: usize,
        reference_digest: Option<String>,
    ) {
        if let Some(digest) = reference_digest {
            self.occurrences
                .entry((digest, file_ordinal))
                .or_default()
                .push(template_index);
        }
    }

    /// Record only a row whose final own-primary eligibility has been established by the audit.
    pub(super) fn record(&mut self, template_index: usize) {
        self.eligible.insert(template_index);
    }

    /// Observe every raw matched field group, including rows later folded out of replay.
    pub(super) fn observe_field_group(
        &mut self,
        template_index: usize,
        key: [u8; 32],
        raw_eligible: bool,
    ) {
        self.field_groups.insert(template_index, key);
        let group = self.raw_groups.entry(key).or_default();
        group.raw_rows += 1;
        group.raw_counterexamples += usize::from(!raw_eligible);
    }

    /// Resolve the same-file uniqueness once for either report; never filter occurrences
    /// before testing uniqueness. Selectable rows arrive in digest/ordinal order.
    fn resolve_references(&self, mut select: impl FnMut(usize, &str, usize)) -> ReferenceCounts {
        let mut counts = ReferenceCounts {
            eligible: self.eligible.len(),
            missing_reference: self.eligible.len(),
            ..Default::default()
        };
        for ((digest, file_ordinal), occurrences) in &self.occurrences {
            let eligible_occurrences = occurrences
                .iter()
                .filter(|index| self.eligible.contains(*index))
                .count();
            counts.missing_reference -= eligible_occurrences;
            if occurrences.len() > 1 {
                counts.ambiguous_reference += eligible_occurrences;
            } else if eligible_occurrences == 1 {
                counts.selectable += 1;
                select(occurrences[0], digest, *file_ordinal);
            }
        }
        counts
    }

    /// Contains selectors and must only be serialized to the private runtime report.
    pub(super) fn into_json(self) -> Value {
        let mut selectors = Vec::with_capacity(SELECTOR_LIMIT);
        let counts = self.resolve_references(|_, digest, file_ordinal| {
            if selectors.len() < SELECTOR_LIMIT {
                selectors.push(selector_json(digest, file_ordinal));
            }
        });
        json!({
            "eligible": counts.eligible,
            "missing_reference": counts.missing_reference,
            "ambiguous_reference": counts.ambiguous_reference,
            "selectable": counts.selectable,
            "selectors": selectors,
        })
    }

    /// Group size describes retained audit eligibility, not native reference availability
    /// or shared transaction purpose. Raw counts include prefilter observations.
    pub(super) fn into_group_json(self) -> Value {
        let mut groups = BTreeMap::<[u8; 32], EligibleGroup>::new();
        let mut eligible_with_group = 0;
        for index in &self.eligible {
            if let Some(key) = self.field_groups.get(index) {
                groups.entry(*key).or_default().eligible_rows += 1;
                eligible_with_group += 1;
            }
        }
        let counts = self.resolve_references(|index, digest, file_ordinal| {
            if let Some(key) = self.field_groups.get(&index) {
                let group = groups.get_mut(key).expect("eligible group counted");
                // First selectable index in the existing stable digest/ordinal order wins.
                if group.representative.is_none() {
                    group.representative = Some((digest.to_owned(), file_ordinal));
                }
            }
        });
        let mut singleton_groups = 0;
        let mut largest_group = 0;
        let mut groups_with_raw_counterexample = 0;
        let mut eligible_in_groups_with_raw_counterexample = 0;
        let mut ranked = Vec::new();
        for (key, group) in &groups {
            let raw = &self.raw_groups[key];
            singleton_groups += usize::from(group.eligible_rows == 1);
            largest_group = largest_group.max(group.eligible_rows);
            if raw.raw_counterexamples > 0 {
                groups_with_raw_counterexample += 1;
                eligible_in_groups_with_raw_counterexample += group.eligible_rows;
            }
            if let Some(representative) = &group.representative {
                ranked.push((group.eligible_rows, representative, raw));
            }
        }
        ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        let mut represented_eligible_rows = 0;
        let representatives: Vec<_> = ranked
            .into_iter()
            .take(SELECTOR_LIMIT)
            .map(|(eligible_rows, (digest, file_ordinal), raw)| {
                represented_eligible_rows += eligible_rows;
                json!({
                    "selector": selector_json(digest, *file_ordinal),
                    "eligible_rows": eligible_rows,
                    "raw_rows": raw.raw_rows,
                    "raw_counterexamples": raw.raw_counterexamples,
                })
            })
            .collect();
        json!({
            "eligible": counts.eligible,
            "missing_reference": counts.missing_reference,
            "ambiguous_reference": counts.ambiguous_reference,
            "selectable": counts.selectable,
            "eligible_with_group": eligible_with_group,
            "eligible_without_group": counts.eligible - eligible_with_group,
            "groups": groups.len(),
            "singleton_groups": singleton_groups,
            "multi_groups": groups.len() - singleton_groups,
            "largest_group": largest_group,
            "groups_with_raw_counterexample": groups_with_raw_counterexample,
            "eligible_in_groups_with_raw_counterexample": eligible_in_groups_with_raw_counterexample,
            "representatives": representatives,
            "represented_eligible_rows": represented_eligible_rows,
        })
    }
}

fn selector_json(digest: &str, file_ordinal: usize) -> Value {
    json!({
        "file_ordinal": file_ordinal,
        "transaction_ref_sha256": digest,
    })
}

#[derive(Default)]
struct ReferenceCounts {
    eligible: usize,
    missing_reference: usize,
    ambiguous_reference: usize,
    selectable: usize,
}

#[derive(Default)]
struct RawGroup {
    raw_rows: usize,
    raw_counterexamples: usize,
}

#[derive(Default)]
struct EligibleGroup {
    eligible_rows: usize,
    representative: Option<(String, usize)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_digest(id: usize) -> String {
        format!("{id:064x}")
    }

    fn selector(file_ordinal: usize, id: usize) -> Value {
        json!({
            "file_ordinal": file_ordinal,
            "transaction_ref_sha256": synthetic_digest(id),
        })
    }

    #[test]
    fn same_digest_is_selectable_in_each_file_and_output_has_only_contract_fields() {
        let mut sample = NativeReferenceSample::default();
        sample.observe(10, 0, Some(synthetic_digest(1)));
        sample.observe(2, 1, Some(synthetic_digest(1)));
        sample.observe(1, 2, Some(synthetic_digest(0)));
        sample.record(0);
        sample.record(1);

        assert_eq!(
            sample.into_json(),
            json!({
                "eligible": 2,
                "missing_reference": 0,
                "ambiguous_reference": 0,
                "selectable": 2,
                "selectors": [selector(2, 1), selector(10, 1)],
            })
        );
    }

    #[test]
    fn a_dedup_discarded_occurrence_still_blocks_its_same_file_digest() {
        let mut sample = NativeReferenceSample::default();
        sample.observe(1, 0, Some(synthetic_digest(1)));
        sample.observe(1, 1, Some(synthetic_digest(1)));
        sample.observe(2, 2, Some(synthetic_digest(1)));
        sample.observe(1, 3, None);
        sample.observe(1, 4, Some(synthetic_digest(2)));
        sample.observe(1, 5, Some(synthetic_digest(2)));
        for index in [0, 2, 3, 4, 5] {
            sample.record(index);
        }

        assert_eq!(
            sample.into_json(),
            json!({
                "eligible": 5,
                "missing_reference": 1,
                "ambiguous_reference": 3,
                "selectable": 1,
                "selectors": [selector(2, 1)],
            })
        );
    }

    #[test]
    fn native_field_groups_rank_unique_representatives_and_report_raw_counterexamples() {
        // A: four retained rows, two selectable; a folded raw counterexample blocks
        // the same-file reference but not the same digest in a different file.
        // B: three retained rows, none selectable, still contributes group statistics.
        let rows: Vec<_> = [
            (1, 0, Some(1), Some(200), true, true),
            (1, 1, Some(1), Some(200), false, false),
            (2, 2, Some(1), Some(200), true, true),
            (1, 3, None, Some(200), true, true),
            (1, 4, Some(5), Some(200), true, true),
            (1, 5, Some(6), Some(201), true, true),
            (1, 6, Some(6), Some(201), false, false),
            (1, 7, None, Some(201), true, true),
            (1, 8, None, Some(201), true, true),
            (1, 9, Some(9), None, true, true),
            (1, 10, Some(10), Some(202), false, false),
        ]
        .into_iter()
        .chain((20..41).map(|id| (1, id, Some(id), Some(100 - id as u8), true, true)))
        .collect();
        let build = |reverse: bool| {
            let mut sample = NativeReferenceSample::default();
            let mut ordered = rows.clone();
            if reverse {
                ordered.reverse();
            }
            for (ordinal, index, digest, key, raw_eligible, retained) in ordered {
                sample.observe(ordinal, index, digest.map(synthetic_digest));
                if let Some(key) = key {
                    sample.observe_field_group(index, [key; 32], raw_eligible);
                }
                if retained {
                    sample.record(index);
                }
            }
            sample.into_group_json()
        };
        let representatives: Vec<_> = std::iter::once(json!({
            "selector": selector(2, 1),
            "eligible_rows": 4,
            "raw_rows": 5,
            "raw_counterexamples": 1,
        }))
        .chain((20..39).map(|id| {
            json!({
                "selector": selector(1, id),
                "eligible_rows": 1,
                "raw_rows": 1,
                "raw_counterexamples": 0,
            })
        }))
        .collect();
        // Exact JSON equality also forbids exposing the group key or raw field values.
        let expected = json!({
            "eligible": 29,
            "missing_reference": 3,
            "ambiguous_reference": 2,
            "selectable": 24,
            "eligible_with_group": 28,
            "eligible_without_group": 1,
            "groups": 23,
            "singleton_groups": 21,
            "multi_groups": 2,
            "largest_group": 4,
            "groups_with_raw_counterexample": 2,
            "eligible_in_groups_with_raw_counterexample": 7,
            "representatives": representatives,
            "represented_eligible_rows": 23,
        });
        assert_eq!(build(false), expected);
        assert_eq!(build(true), expected);
    }

    #[test]
    fn selects_first_twenty_by_digest_then_ordinal_regardless_of_insertion_order() {
        let mut forward = NativeReferenceSample::default();
        let mut reverse = NativeReferenceSample::default();
        // At the cutoff, choose ordinal 2 instead of ordinal 10 for the same digest.
        let rows: Vec<_> = (0..19)
            .map(|index| (1, index, index))
            .chain([(10, 19, 19), (2, 20, 19), (1, 21, 20)])
            .collect();
        for &(ordinal, index, digest_id) in &rows {
            forward.observe(ordinal, index, Some(synthetic_digest(digest_id)));
            forward.record(index);
        }
        for &(ordinal, index, digest_id) in rows.iter().rev() {
            reverse.observe(ordinal, index, Some(synthetic_digest(digest_id)));
            reverse.record(index);
        }

        let expected: Vec<_> = (0..19)
            .map(|index| selector(1, index))
            .chain([selector(2, 19)])
            .collect();
        let expected = json!({
            "eligible": 22,
            "missing_reference": 0,
            "ambiguous_reference": 0,
            "selectable": 22,
            "selectors": expected,
        });
        assert_eq!(forward.into_json(), expected);
        assert_eq!(reverse.into_json(), expected);
    }
}
