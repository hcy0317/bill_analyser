use std::collections::{BTreeSet, HashMap};

use bill_analyser_core::{
    is_bill_calendar_date, parse_bill_datetime, AlipayTransactionRef, BillDateTime, DuplicateGroup,
};
use bill_analyser_parsers::StandardBill;
use serde::Serialize;

// Input order is the order of staging templates passed to the dedup engine.
// The number keys and row-level observations are never serialized.
#[derive(Default)]
pub(super) struct AlipaySourceOverlapAudit {
    by_number: HashMap<String, Vec<SourceObservation>>,
}

struct SourceObservation {
    file_ordinal: usize,
    template_index: usize,
    date: Option<BillDateTime>,
    amount_cents: i64,
    transaction_type: String,
    has_observed_direction: bool,
    status: String,
}

#[derive(Default, Serialize)]
pub(super) struct AlipaySourceOverlapCounts {
    valid_observation_rows: usize,
    cross_file_groups: usize,
    cross_file_observation_rows: usize,
    matrix: OverlapMatrix,
}

#[derive(Default, Serialize)]
struct OverlapMatrix {
    consistent: ConnectivityCounts,
    different: ConnectivityCounts,
    incomplete: ConnectivityCounts,
}

#[derive(Default, Serialize)]
struct ConnectivityCounts {
    full: usize,
    partial: usize,
    none: usize,
}

// Ordering is the evidence precedence across fields: missing observations do
// not erase known disagreements, and are not disagreement themselves.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum FieldAgreement {
    Consistent,
    Incomplete,
    Different,
}

impl AlipaySourceOverlapAudit {
    /// Call only for successful dedicated parse output, before dedup.
    pub(super) fn observe(
        &mut self,
        file_ordinal: usize,
        template_index: usize,
        parser_id: &str,
        bill: &StandardBill,
    ) {
        let amount_cents = bill.amount.to_cents();
        if parser_id != "alipay" || amount_cents == 0 {
            return;
        }
        let number = bill.transaction_id.trim();
        if AlipayTransactionRef::from_observed_number(number).is_none() {
            return;
        }
        // Standardization pads calendar-only dates to midnight; that is not
        // evidence of a known transaction time.
        let date = if bill.observed_date_only || is_bill_calendar_date(&bill.date) {
            None
        } else {
            parse_bill_datetime(&bill.date)
        };
        let transaction_type = bill.transaction_type.trim();
        let original_type = bill.original_type.trim();
        // Defaulted and sign-inferred types are not observed directions.
        let has_observed_direction =
            matches!(original_type, "收入" | "支出") && transaction_type == original_type;
        self.by_number
            .entry(number.to_owned())
            .or_default()
            .push(SourceObservation {
                file_ordinal,
                template_index,
                date,
                amount_cents,
                transaction_type: transaction_type.to_owned(),
                has_observed_direction,
                status: bill.status.trim().to_owned(),
            });
    }

    /// Select replay indices only; dedup still decides which row survives.
    pub(super) fn status_only_disagreement_pairs(&self) -> Vec<[usize; 2]> {
        self.by_number
            .values()
            .filter_map(|observations| {
                let [first, second] = observations.as_slice() else {
                    return None;
                };
                (first.file_ordinal != second.file_ordinal
                    && first.date.is_some()
                    && first.date == second.date
                    && first.amount_cents == second.amount_cents
                    && first.has_observed_direction
                    && second.has_observed_direction
                    && first.transaction_type == second.transaction_type
                    && !first.status.is_empty()
                    && !second.status.is_empty()
                    && first.status != second.status)
                    .then_some([first.template_index, second.template_index])
            })
            .collect()
    }

    pub(super) fn summarize(
        self,
        template_count: usize,
        duplicate_groups: &[DuplicateGroup],
    ) -> AlipaySourceOverlapCounts {
        let components = duplicate_component_roots(template_count, duplicate_groups);
        let mut counts = AlipaySourceOverlapCounts::default();
        for observations in self.by_number.into_values() {
            counts.valid_observation_rows += observations.len();
            let first_file = observations[0].file_ordinal;
            if observations
                .iter()
                .all(|observation| observation.file_ordinal == first_file)
            {
                continue;
            }
            // Fixed denominator: keep all eligible observations of this number,
            // including additional repeats within any of its files.
            counts.cross_file_groups += 1;
            counts.cross_file_observation_rows += observations.len();
            let agreement = signature_agreement(&observations);
            let bucket = match agreement {
                FieldAgreement::Consistent => &mut counts.matrix.consistent,
                FieldAgreement::Different => &mut counts.matrix.different,
                FieldAgreement::Incomplete => &mut counts.matrix.incomplete,
            };
            let component_count = observations
                .iter()
                .map(|row| components[row.template_index])
                .collect::<BTreeSet<_>>()
                .len();
            if component_count == 1 {
                bucket.full += 1;
            } else if component_count == observations.len() {
                bucket.none += 1;
            } else {
                bucket.partial += 1;
            }
        }
        counts
    }
}

fn signature_agreement(observations: &[SourceObservation]) -> FieldAgreement {
    fn field_agreement<T: Eq>(values: impl Iterator<Item = Option<T>>) -> FieldAgreement {
        let mut first_known = None;
        let mut agreement = FieldAgreement::Consistent;
        for value in values {
            match (value, &first_known) {
                (None, _) => agreement = FieldAgreement::Incomplete,
                (Some(value), None) => first_known = Some(value),
                (Some(value), Some(first)) if &value != first => return FieldAgreement::Different,
                _ => {}
            }
        }
        agreement
    }
    fn known_text(value: &str) -> Option<&str> {
        (!value.is_empty()).then_some(value)
    }
    field_agreement(observations.iter().map(|row| row.date))
        .max(field_agreement(
            observations.iter().map(|row| Some(row.amount_cents)),
        ))
        .max(field_agreement(
            observations
                .iter()
                .map(|row| known_text(&row.transaction_type)),
        ))
        .max(field_agreement(
            observations.iter().map(|row| known_text(&row.status)),
        ))
}

fn duplicate_component_roots(
    template_count: usize,
    duplicate_groups: &[DuplicateGroup],
) -> Vec<usize> {
    fn root(parents: &mut [usize], mut node: usize) -> usize {
        while parents[node] != node {
            parents[node] = parents[parents[node]];
            node = parents[node];
        }
        node
    }

    // Build on all input rows, not just Alipay observations: a duplicate edge
    // may connect observations through a row from a different parser.
    let mut parents = (0..template_count).collect::<Vec<_>>();
    for group in duplicate_groups {
        let kept = root(&mut parents, group.keep_index);
        for &removed in &group.remove_indices {
            let removed = root(&mut parents, removed);
            parents[removed] = kept;
        }
    }
    (0..template_count)
        .map(|index| root(&mut parents, index))
        .collect()
}
