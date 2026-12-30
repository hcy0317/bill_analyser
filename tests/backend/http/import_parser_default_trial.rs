use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::File,
    io::Read,
    path::Path,
};

use bill_analyser_core::{DedupBill, TransactionType};
use bill_analyser_db::{ImportParserTemplateRow, ImportPreviewBaseRow, ImportPreviewDraft};
use serde::Deserialize;
use serde_json::{json, value::RawValue, Value};
use sha2::{Digest, Sha256};

use super::super::super::{
    ImportIntelligenceAccount, ImportStage2ContextSnapshot, Stage2ParserAccountDefaults,
    Stage2PreviewBaseRow,
};
use super::{project_stage2, project_stage2_with_defaults, PARSER_DEFAULT_TRIAL_STATEMENT_COUNT};

const ABC: &str = "abc";
const MANIFEST_FILES: usize = 4;
const MAX_MANIFEST_BYTES: usize = 4096;
const INVALID_MANIFEST: &str = "invalid parser default trial manifest";
const UNPROVED_INPUT: &str = "parser default trial input evidence mismatch";
const PROJECTION_DRIFT: &str = "parser default trial projection drift";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestRow {
    file_ordinal: usize,
    file_sha256: String,
}

pub(super) struct ParserDefaultTrial {
    manifest: BTreeMap<usize, String>,
    proved_files: BTreeSet<usize>,
    primary_rows: HashMap<i64, Stage2PreviewBaseRow>,
    reserved_accounts: BTreeSet<i64>,
}

impl ParserDefaultTrial {
    pub(super) fn from_manifest(path: &Path) -> Result<Self, String> {
        let metadata = super::plain_metadata(path, "parser default trial manifest")
            .map_err(|_| INVALID_MANIFEST)?;
        if !metadata.is_file() {
            return Err(INVALID_MANIFEST.into());
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| {
                file.take(MAX_MANIFEST_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
            })
            .map_err(|_| INVALID_MANIFEST)?;
        Self::from_manifest_bytes(&bytes)
    }

    pub(super) fn from_manifest_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(INVALID_MANIFEST.into());
        }
        let entries: [&RawValue; MANIFEST_FILES] =
            serde_json::from_slice(bytes).map_err(|_| INVALID_MANIFEST)?;
        let mut manifest = BTreeMap::new();
        for raw in entries {
            // Struct deserialization alone would also accept positional arrays.
            if !raw.get().starts_with('{') {
                return Err(INVALID_MANIFEST.into());
            }
            let row: ManifestRow = serde_json::from_str(raw.get()).map_err(|_| INVALID_MANIFEST)?;
            let hash = row.file_sha256;
            if !(1..=PARSER_DEFAULT_TRIAL_STATEMENT_COUNT).contains(&row.file_ordinal)
                || hash.len() != 64
                || !hash
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                || manifest.values().any(|value| value == &hash)
                || manifest.insert(row.file_ordinal, hash).is_some()
            {
                return Err(INVALID_MANIFEST.into());
            }
        }
        Ok(Self {
            manifest,
            proved_files: BTreeSet::new(),
            primary_rows: HashMap::new(),
            reserved_accounts: BTreeSet::new(),
        })
    }

    /// Reserve exported accounts before the normal catalog drops inactive rows.
    pub(super) fn reserve_catalog_accounts(&mut self, ids: impl IntoIterator<Item = i64>) {
        self.reserved_accounts.extend(ids);
    }

    /// Consume the existing auto dispatch result, never a candidate, hint, or second parse.
    pub(super) fn observe_file(
        &mut self,
        ordinal: usize,
        bytes: &[u8],
        decision_status: &str,
        selected_id: Option<&str>,
        parsed_id: Option<&str>,
    ) -> Result<bool, String> {
        let selected_abc = selected_id == Some(ABC);
        let parsed_abc = parsed_id == Some(ABC);
        if decision_status == "matched" && selected_abc != parsed_abc {
            return Err(UNPROVED_INPUT.into());
        }
        let matched_abc = decision_status == "matched" && selected_abc && parsed_abc;
        match (self.manifest.get(&ordinal), matched_abc) {
            (None, false) => Ok(false),
            (Some(hash), true)
                if *hash == format!("{:x}", Sha256::digest(bytes))
                    && self.proved_files.insert(ordinal) =>
            {
                Ok(true)
            }
            _ => Err(UNPROVED_INPUT.into()),
        }
    }

    pub(super) fn observe_primary_template(
        &mut self,
        file_ordinal: usize,
        template: &ImportParserTemplateRow,
    ) -> Result<(), String> {
        if !self.proved_files.contains(&file_ordinal)
            || template.id <= 0
            || template.parser_id != ABC
            || template.parser_is_processed
            || self.primary_rows.contains_key(&template.id)
        {
            return Err(UNPROVED_INPUT.into());
        }
        let transaction_type = TransactionType::from_backend_name(&template.parser_type)
            .map_err(|_| UNPROVED_INPUT)?;
        let source_id = i64::try_from(file_ordinal).map_err(|_| UNPROVED_INPUT)?;
        self.primary_rows.insert(
            template.id,
            Stage2PreviewBaseRow {
                base_row: ImportPreviewBaseRow {
                    standard_row_id: template.id,
                    source_id,
                    source_version: 1,
                    require_current: false,
                },
                transaction_type,
                observed_dedicated_parser_id: Some(ABC),
            },
        );
        Ok(())
    }

    pub(super) fn evaluate(
        &self,
        context: &ImportStage2ContextSnapshot,
        kept: &[DedupBill],
        initial: &[ImportPreviewDraft],
        normal: &[ImportPreviewDraft],
    ) -> Result<Value, String> {
        if self.proved_files.len() != self.manifest.len() {
            return Err(UNPROVED_INPUT.into());
        }
        if kept.len() != initial.len() || kept.len() != normal.len() {
            return Err(PROJECTION_DRIFT.into());
        }

        let mut retained_ids = BTreeSet::new();
        let mut not_primary_eligible = 0;
        let mut base_rows = Vec::with_capacity(kept.len());
        for (bill, draft) in kept.iter().zip(initial) {
            // Never promote merged source IDs or infer provenance from draft feedback.
            let primary = bill.template_id.as_deref().and_then(|id| {
                let parsed = id.parse::<i64>().ok()?;
                (self.primary_rows.contains_key(&parsed) && id == parsed.to_string())
                    .then_some(parsed)
            });
            let base_row = if let Some(primary) = primary {
                if !retained_ids.insert(primary) {
                    return Err(PROJECTION_DRIFT.into());
                }
                let row = Stage2PreviewBaseRow::from_kept_bill(bill, draft, &self.primary_rows);
                not_primary_eligible += usize::from(row.is_none());
                row
            } else {
                None
            };
            base_rows.push(base_row);
        }
        let eligible_evidenced_rows = base_rows.iter().flatten().count();

        // The target is present only in this synthetic catalog. Its presence says nothing
        // about whether a real user has an available or configured default account.
        let sentinel = unused_account_id(context, initial, normal, &self.reserved_accounts)
            .ok_or(PROJECTION_DRIFT)?;
        let mut synthetic = context.clone();
        let name = "synthetic parser default trial";
        synthetic.accounts.push(ImportIntelligenceAccount {
            id: sentinel,
            name: name.into(),
        });
        // The typed Stage 2 account has no currency field; CNY is solely synthetic metadata.
        synthetic
            .account_values
            .push(json!({"id": sentinel, "name": name, "currency": "CNY"}));

        // Isolate the catalog addition before permitting the actual default to act.
        let control = project_stage2(&synthetic, initial.to_vec());
        if control.as_slice() != normal {
            return Err(PROJECTION_DRIFT.into());
        }
        let (trial, stats) = project_stage2_with_defaults(
            &synthetic,
            initial.to_vec(),
            Some(Stage2ParserAccountDefaults {
                base_rows: &mut base_rows,
                accounts_by_parser: BTreeMap::from([(ABC.into(), sentinel)]),
            }),
        );
        if trial.len() != normal.len() {
            return Err(PROJECTION_DRIFT.into());
        }
        let mut gained_inside = 0;
        for ((baseline, projected), base_row) in normal.iter().zip(&trial).zip(&base_rows) {
            gained_inside += usize::from(verify_row(
                baseline,
                projected,
                base_row.as_ref(),
                sentinel,
            )?);
        }

        let counts = stats.parser_defaults;
        let blocked = BTreeMap::from([
            ("disposition_changed", counts.disposition_changed),
            ("existing_source", counts.existing_source),
            ("manual_source", counts.manual_source),
            ("source_abstained", counts.source_abstained),
            ("target_unavailable", counts.target_unavailable),
        ]);
        if counts.applied != gained_inside
            || eligible_evidenced_rows != counts.applied + blocked.values().sum::<usize>()
            || retained_ids.len() != eligible_evidenced_rows + not_primary_eligible
        {
            return Err(PROJECTION_DRIFT.into());
        }

        // Aggregate counts only: no user, account, file, or row identifiers.
        Ok(json!({
            "requested_files": self.manifest.len(),
            "proved_files": self.proved_files.len(),
            "parsed_rows": self.primary_rows.len(),
            "retained_rows": retained_ids.len(),
            "eligible_evidenced_rows": eligible_evidenced_rows,
            "gained_inside": gained_inside,
            "gained_outside": 0,
            "not_primary_eligible": not_primary_eligible,
            "blocked": blocked,
        }))
    }
}

fn unused_account_id(
    context: &ImportStage2ContextSnapshot,
    initial: &[ImportPreviewDraft],
    normal: &[ImportPreviewDraft],
    reserved_accounts: &BTreeSet<i64>,
) -> Option<i64> {
    let used: BTreeSet<i64> = context
        .accounts
        .iter()
        .map(|account| account.id)
        .chain(
            context
                .account_values
                .iter()
                .filter_map(|row| row.get("id")?.as_i64()),
        )
        .chain(
            context
                .account_rules
                .iter()
                .map(|rule| rule.rule.account_id),
        )
        .chain(context.learning_rules.iter().flat_map(|rule| {
            [
                rule.learned_source_account_id,
                rule.learned_destination_account_id,
            ]
            .into_iter()
            .flatten()
        }))
        .chain(initial.iter().chain(normal).flat_map(|draft| {
            [
                draft.preview_source_account_id,
                draft.preview_destination_account_id,
            ]
            .into_iter()
            .flatten()
        }))
        .collect();
    (1..=i64::MAX)
        .rev()
        .find(|id| !used.contains(id) && !reserved_accounts.contains(id))
}

fn verify_row(
    baseline: &ImportPreviewDraft,
    trial: &ImportPreviewDraft,
    base_row: Option<&Stage2PreviewBaseRow>,
    sentinel: i64,
) -> Result<bool, String> {
    // This marker proves only the in-memory projection opted into a source check.
    let marked = base_row.is_some_and(|row| row.base_row.require_current);
    if baseline == trial && !marked {
        return Ok(false);
    }
    if !marked || baseline.preview_source_account_id.is_some() {
        return Err(PROJECTION_DRIFT.into());
    }
    let mut expected = baseline.clone();
    expected.preview_source_account_id = Some(sentinel);
    let baseline_source = expected
        .preview_matching_feedback
        .pointer_mut("/stage2_baseline/preview_source_account_id")
        .filter(|value| value.is_null())
        .ok_or(PROJECTION_DRIFT)?;
    *baseline_source = Value::from(sentinel);
    let previous = expected
        .preview_matching_feedback
        .as_object_mut()
        .ok_or(PROJECTION_DRIFT)?
        .insert(
            "parser_default_account".into(),
            json!({"parser_id": ABC, "account_id": sentinel, "review_status": "auto_applied"}),
        );
    if previous.is_some() || &expected != trial {
        return Err(PROJECTION_DRIFT.into());
    }
    Ok(true)
}

#[cfg(test)]
mod contracts {
    include!("import_parser_default_trial_contracts.rs");
}
