use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsStr,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use bill_analyser_core::{
    account_rules::AccountRuleCandidate, DedupBill, SmartDeduplicationEngine, TransactionType,
};
use bill_analyser_db::{
    dedup_bills_from_parser_templates, parser_template_draft_from_standard_bill,
    preview_drafts_from_dedup_bills, ImportAccountCatalogRecord, ImportCategoryCatalogRecord,
    ImportParserTemplateRow, ImportPreviewDraft, ImportStage2CategoryRuleRecord,
    ImportStage2ContextRows,
};
use bill_analyser_parsers::{parse_dedicated_import_bytes_with_decision, StandardBill};
use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use sha2::{Digest, Sha256};

mod import_parser_default_trial {
    include!("import_parser_default_trial.rs");
}

mod import_rule_conflict_contracts {
    include!("import_rule_conflict_contracts.rs");
}

mod import_source_overlap_audit {
    include!("import_source_overlap_audit.rs");
}

mod import_source_overlap_contracts {
    include!("import_source_overlap_contracts.rs");
}

mod native_reference_sample {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/backend/http/import_rule_corpus_audit/native_reference_sample.rs"
    ));
}

use import_parser_default_trial::ParserDefaultTrial;
use import_source_overlap_audit::{AlipaySourceOverlapAudit, AlipaySourceOverlapCounts};
use native_reference_sample::NativeReferenceSample;

use super::super::{
    enforce_import_preview_invariants, finish_import_intelligence_snapshot,
    is_transfer_protected_preview, prepare_import_intelligence_snapshot, preview_type_code,
    ImportIntelligenceStats, ImportStage2ContextSnapshot, Stage2ParserAccountDefaults,
};

// Deserialize only fields consumed by the typed Stage 2 rows. The export can
// carry other catalog metadata, but it is not trusted identity or currency evidence.
#[derive(Deserialize)]
struct CatalogSnapshot {
    user_id: i64,
    categories: Vec<CategorySnapshot>,
    accounts: Vec<AccountSnapshot>,
    category_rules: Vec<RuleSnapshot>,
    account_rules: Vec<RuleSnapshot>,
}

#[derive(Deserialize, PartialEq)]
struct CategorySnapshot {
    id: i64,
    name: String,
    #[serde(rename = "type")]
    category_type: Option<String>,
    path: Option<String>,
    active: bool,
    display_order: i32,
}

#[derive(Deserialize, PartialEq)]
struct AccountSnapshot {
    id: i64,
    name: String,
    active: bool,
}

#[derive(Deserialize)]
struct RuleSnapshot {
    id: i64,
    category_id: Option<i64>,
    account_id: Option<i64>,
    expression: Value,
    #[serde(default)]
    regex_enabled: bool,
    priority: i32,
    enabled: bool,
}

impl CatalogSnapshot {
    fn into_stage2_rows(self) -> ImportStage2ContextRows {
        let mut categories = self.categories;
        categories.sort_by_key(|row| (row.display_order, row.id));
        let categories = categories
            .into_iter()
            .filter(|row| row.active)
            .map(|row| ImportCategoryCatalogRecord {
                id: row.id,
                name: row.name,
                category_type: row.category_type,
                path: row.path,
            })
            .collect::<Vec<_>>();
        let accounts = self
            .accounts
            .into_iter()
            .filter(|row| row.active)
            .map(|row| ImportAccountCatalogRecord {
                id: row.id,
                name: row.name,
            })
            .collect::<Vec<_>>();
        let active_accounts = accounts.iter().map(|row| row.id).collect::<BTreeSet<_>>();
        let category_rules = self
            .category_rules
            .into_iter()
            .filter(|row| row.enabled)
            .filter_map(|row| {
                // from_rows resolves category targets against the active catalog.
                Some(ImportStage2CategoryRuleRecord {
                    id: row.id,
                    category_id: row.category_id?,
                    priority: row.priority,
                    rule_expression: row.expression,
                })
            })
            .collect();
        let account_rules = self
            .account_rules
            .into_iter()
            .filter(|row| row.enabled)
            .filter_map(|row| {
                let account_id = row.account_id.filter(|id| active_accounts.contains(id))?;
                // Same JSON-to-text row projection as the Stage 2 account-rule loader.
                let expression = row
                    .expression
                    .as_str()
                    .or_else(|| row.expression.get("expression").and_then(Value::as_str));
                Some(AccountRuleCandidate {
                    rule_id: row.id,
                    account_id,
                    rule_expression: expression.unwrap_or_default().to_owned(),
                    regex_enabled: row.regex_enabled,
                    priority: i64::from(row.priority),
                    enabled: row.enabled,
                })
            })
            .collect();
        ImportStage2ContextRows {
            user_id: self.user_id,
            categories,
            accounts,
            category_rules,
            account_rules,
            learning_rules: Vec::new(),
            recurring_templates: Vec::new(),
            cash_transfer_category_id: None,
        }
    }
}

#[derive(Default, Serialize)]
struct FileCounts {
    ordinal: usize,
    parser_id: Option<String>,
    parser_status: String,
    parsed: usize,
    retained: usize,
    category_ruled: usize,
    category_builtin: usize,
    category_conflict: usize,
    category_unresolved: usize,
    account_assigned: usize,
    account_conflict: usize,
    account_unresolved: usize,
    transaction_type_changed: usize,
}

impl FileCounts {
    fn record_preview(
        &mut self,
        draft: &ImportPreviewDraft,
        previous_type: Option<i64>,
        active_accounts: &BTreeSet<i64>,
    ) {
        self.retained += 1;
        let after_type = preview_type_code(&draft.preview_type);
        if previous_type.is_some() && previous_type != after_type {
            self.transaction_type_changed += 1;
        }
        let feedback = &draft.preview_matching_feedback;
        match category_conflict_kind(&feedback["classification_policy"]["category"]) {
            Some(_) => {
                self.category_conflict += 1;
            }
            _ if draft.category_id.is_none() => self.category_unresolved += 1,
            _ if category_rule_id(draft).is_some() => self.category_ruled += 1,
            // No manual/learned category exists in this replay. Includes the
            // built-in keyword fallback and the Stage 2 default transfer category.
            _ => self.category_builtin += 1,
        }
        match account_readiness(draft, active_accounts) {
            AccountReadiness::Complete => self.account_assigned += 1,
            AccountReadiness::Conflict => self.account_conflict += 1,
            _ => self.account_unresolved += 1,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccountReadiness {
    Complete,
    Conflict,
    MissingSource,
    MissingDestination,
    SameAccount,
}

impl AccountReadiness {
    fn reason(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Conflict => "conflict",
            Self::MissingSource => "missing_source",
            Self::MissingDestination => "missing_destination",
            Self::SameAccount => "same_account",
        }
    }
}

fn account_readiness(
    draft: &ImportPreviewDraft,
    active_accounts: &BTreeSet<i64>,
) -> AccountReadiness {
    let feedback = &draft.preview_matching_feedback;
    if ["source_account", "destination_account"]
        .iter()
        .any(|side| {
            feedback["classification_policy"][*side]["code"].as_str()
                == Some("account_rule_conflict")
        })
    {
        return AccountReadiness::Conflict;
    }
    let source = draft.preview_source_account_id;
    if !source.is_some_and(|id| active_accounts.contains(&id)) {
        return AccountReadiness::MissingSource;
    }
    if bill_analyser_core::TransactionType::from_backend_name(&draft.preview_type)
        .is_ok_and(bill_analyser_core::TransactionType::requires_destination_account)
    {
        let destination = draft.preview_destination_account_id;
        if !destination.is_some_and(|id| active_accounts.contains(&id)) {
            return AccountReadiness::MissingDestination;
        }
        if source == destination {
            return AccountReadiness::SameAccount;
        }
    }
    AccountReadiness::Complete
}

#[derive(Default, Serialize)]
struct DedupTypeCounts {
    groups: usize,
    removed: usize,
}

#[derive(Serialize)]
struct CorpusReport {
    files: Vec<FileCounts>,
    dedup_by_type: BTreeMap<&'static str, DedupTypeCounts>,
    removed_total: usize,
    direction_changes: BTreeMap<String, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shadow: Option<ShadowComparison>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shadow_files: Option<Vec<ShadowFileEvidence>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    direction_scenarios: Option<BTreeMap<&'static str, DirectionScenario>>,
}

#[derive(Default, Serialize)]
struct ShadowComparison {
    newly_categorized: usize,
    changed_existing_category: usize,
    newly_assigned_source_account: usize,
    changed_existing_account: usize,
    new_category_conflicts: usize,
    new_account_conflicts: usize,
    changed_transaction_type: usize,
}

fn is_newly_categorized(original: &ImportPreviewDraft, trial: &ImportPreviewDraft) -> bool {
    original.category_id.is_none() && trial.category_id.is_some()
}

fn category_rule_id(draft: &ImportPreviewDraft) -> Option<i64> {
    draft
        .preview_matching_feedback
        .pointer("/category_rule/rule_id")
        .and_then(Value::as_i64)
}

impl ShadowComparison {
    fn record(&mut self, original: &ImportPreviewDraft, trial: &ImportPreviewDraft) {
        self.newly_categorized += usize::from(is_newly_categorized(original, trial));
        self.changed_existing_category += usize::from(
            original.category_id.is_some() && original.category_id != trial.category_id,
        );
        self.newly_assigned_source_account += usize::from(
            original.preview_source_account_id.is_none()
                && trial.preview_source_account_id.is_some(),
        );
        self.changed_existing_account += usize::from(
            [
                (
                    original.preview_source_account_id,
                    trial.preview_source_account_id,
                ),
                (
                    original.preview_destination_account_id,
                    trial.preview_destination_account_id,
                ),
            ]
            .into_iter()
            .any(|(before, after)| before.is_some() && before != after),
        );
        let conflict = |draft: &ImportPreviewDraft, field: &str| {
            draft.preview_matching_feedback["classification_policy"][field]["code"]
                .as_str()
                .is_some_and(|code| code.ends_with("_conflict"))
        };
        self.new_category_conflicts +=
            usize::from(!conflict(original, "category") && conflict(trial, "category"));
        self.new_account_conflicts += usize::from(
            ["source_account", "destination_account"]
                .into_iter()
                .any(|field| !conflict(original, field) && conflict(trial, field)),
        );
        self.changed_transaction_type += usize::from(
            preview_type_code(&original.preview_type) != preview_type_code(&trial.preview_type),
        );
    }
}

/// Redacted witnesses: no rule IDs, transaction labels, or identities leave this report.
#[derive(Default, Serialize)]
struct ShadowFileEvidence {
    ordinal: usize,
    compared_rows: usize,
    #[serde(flatten)]
    outcomes: ShadowComparison,
    same_category_different_rule: usize,
    complete_accounts_gained: usize,
    complete_accounts_lost: usize,
}

impl ShadowFileEvidence {
    fn record(
        &mut self,
        original: &ImportPreviewDraft,
        trial: &ImportPreviewDraft,
        accounts: &BTreeSet<i64>,
    ) {
        self.compared_rows += 1;
        self.outcomes.record(original, trial);
        self.same_category_different_rule += usize::from(
            original.category_id.is_some()
                && original.category_id == trial.category_id
                && category_rule_id(original) != category_rule_id(trial),
        );
        let complete = |draft| account_readiness(draft, accounts) == AccountReadiness::Complete;
        match (complete(original), complete(trial)) {
            (false, true) => self.complete_accounts_gained += 1,
            (true, false) => self.complete_accounts_lost += 1,
            _ => {}
        }
    }
}

fn parser_template(
    bill: &StandardBill,
    parser_id: &str,
    user_id: i64,
    id: i64,
) -> ImportParserTemplateRow {
    let draft = parser_template_draft_from_standard_bill(bill, parser_id);
    ImportParserTemplateRow {
        preview_base_row: None,
        observed_dedicated_parser_id: None,
        observed_native_status: None,
        observed_native_product_remark: None,
        observed_date_only: bill.observed_date_only,
        observed_alipay_ref: (parser_id == "alipay")
            .then(|| {
                bill_analyser_core::AlipayTransactionRef::from_observed_number(&bill.transaction_id)
            })
            .flatten(),
        observed_transaction_ref: bill_analyser_core::ScopedTransactionRef::from_observed(
            parser_id,
            &bill.transaction_id,
        ),
        id,
        session_id: "offline-corpus-replay".into(),
        user_id,
        parser_date: draft.parser_date,
        parser_amount_cents: draft.parser_amount_cents,
        parser_type: draft.parser_type,
        parser_description: draft.parser_description,
        parser_id: draft.parser_id,
        parser_tags: draft
            .parser_tags
            .map(|tags| {
                serde_json::from_value(tags)
                    .unwrap_or_else(|_| panic!("invalid staged parser tags"))
            })
            .unwrap_or_default(),
        parser_counterparty: draft.parser_counterparty,
        parser_payment_method: draft.parser_payment_method,
        parser_original_type: draft.parser_original_type,
        parser_original_category: draft.parser_original_category,
        parser_account_id: draft.parser_account_id,
        parser_is_processed: false,
        created_at: String::new(),
    }
}

#[derive(Default)]
struct CategoryConflictCount {
    count: usize,
    rule_evidence: BTreeMap<(Vec<i64>, i32), usize>,
    shadow_transition: Option<ShadowCategoryTransition>,
}

struct CategoryConflictEvidence {
    category_ids: Vec<i64>,
    rules: Option<(Vec<i64>, i32)>,
}

fn category_conflict_evidence(
    issue: &Value,
    kind: &str,
    context: &ImportStage2ContextSnapshot,
) -> Option<CategoryConflictEvidence> {
    if issue["status"].as_str() != Some("abstained") {
        return None;
    }
    let ids = issue["candidate_ids"]
        .as_array()?
        .iter()
        .map(|id| id.as_i64().filter(|id| *id > 0))
        .collect::<Option<BTreeSet<_>>>()?
        .into_iter()
        .collect::<Vec<_>>();

    let (category_ids, rules) = if kind == "category_rule_conflict" {
        // The production selector already emitted its leading rule IDs. Only
        // join them to the very same compiled snapshot; never re-match rows.
        let matched = ids
            .iter()
            .map(|id| {
                let mut candidates = context.category_rules.iter().filter(|rule| rule.id == *id);
                let rule = candidates.next()?;
                candidates.next().is_none().then_some(rule)
            })
            .collect::<Option<Vec<_>>>()?;
        let priority = matched.first()?.priority;
        if matched.iter().any(|rule| rule.priority != priority) {
            return None;
        }
        let targets = matched
            .iter()
            .map(|rule| rule.category_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        (targets, Some((ids, priority)))
    } else {
        // Built-in fallback reports category IDs directly, not rule IDs.
        (ids, None)
    };
    if category_ids.len() < 2 || category_ids.iter().any(|id| !known_category(context, *id)) {
        return None;
    }
    Some(CategoryConflictEvidence {
        category_ids,
        rules,
    })
}

fn known_category(context: &ImportStage2ContextSnapshot, id: i64) -> bool {
    id > 0
        && context
            .categories
            .iter()
            .filter(|row| row.id == id)
            .take(2)
            .count()
            == 1
}

fn category_conflict_kind(issue: &Value) -> Option<&'static str> {
    match issue["code"].as_str() {
        Some("category_rule_conflict") => Some("category_rule_conflict"),
        Some("category_fallback_conflict") => Some("category_fallback_conflict"),
        _ => None,
    }
}

#[derive(Default, Serialize)]
struct ShadowCategoryTransition {
    still_conflicted: usize,
    assigned_to_original_candidate: usize,
    assigned_outside_original_candidates: usize,
    unclassified: usize,
    indeterminate: usize,
    original_target_counts: BTreeMap<i64, usize>,
}

impl ShadowCategoryTransition {
    fn record(
        &mut self,
        original_candidates: Option<&[i64]>,
        trial: &ImportPreviewDraft,
        context: &ImportStage2ContextSnapshot,
    ) {
        let Some(original_candidates) = original_candidates else {
            self.indeterminate += 1;
            return;
        };
        let feedback = &trial.preview_matching_feedback;
        let issue = &feedback["classification_policy"]["category"];
        if feedback.get("category_rule").is_some_and(|rule| {
            trial.category_id.is_none() || rule["category_id"].as_i64() != trial.category_id
        }) {
            self.indeterminate += 1;
            return;
        }
        match (trial.category_id, category_conflict_kind(issue)) {
            (None, Some(kind)) if category_conflict_evidence(issue, kind, context).is_some() => {
                self.still_conflicted += 1;
            }
            (Some(id), None) if issue.is_null() && known_category(context, id) => {
                if original_candidates.binary_search(&id).is_ok() {
                    self.assigned_to_original_candidate += 1;
                    *self.original_target_counts.entry(id).or_default() += 1;
                } else {
                    self.assigned_outside_original_candidates += 1;
                }
            }
            (None, None) if issue.is_null() => self.unclassified += 1,
            _ => self.indeterminate += 1,
        }
    }
}

#[derive(Default, Serialize)]
struct ShadowAccountFieldTransitions {
    unchanged_absent: usize,
    new: usize,
    unchanged_assigned: usize,
    replaced: usize,
    lost: usize,
}

impl ShadowAccountFieldTransitions {
    fn record(&mut self, before: Option<i64>, after: Option<i64>) {
        match (before, after) {
            (None, None) => self.unchanged_absent += 1,
            (None, Some(_)) => self.new += 1,
            (Some(before), Some(after)) if before == after => self.unchanged_assigned += 1,
            (Some(_), Some(_)) => self.replaced += 1,
            (Some(_), None) => self.lost += 1,
        }
    }
}

#[derive(Default, Serialize)]
struct ShadowAccountTransitions {
    compared_rows: usize,
    source: ShadowAccountFieldTransitions,
    destination: ShadowAccountFieldTransitions,
}

impl ShadowAccountTransitions {
    // Compare projected IDs within each role, not active catalog membership or
    // readiness. The same account moving between roles is not unchanged.
    fn record(&mut self, original: &ImportPreviewDraft, trial: &ImportPreviewDraft) {
        self.compared_rows += 1;
        self.source.record(
            original.preview_source_account_id,
            trial.preview_source_account_id,
        );
        self.destination.record(
            original.preview_destination_account_id,
            trial.preview_destination_account_id,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum PrimaryWallet {
    Alipay,
    Wechat,
}

impl PrimaryWallet {
    fn from_parser_id(parser_id: &str) -> Option<Self> {
        match parser_id {
            "alipay" => Some(Self::Alipay),
            "wechat" => Some(Self::Wechat),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum NativeReferenceSampleMode {
    WalletExpense(PrimaryWallet),
    IcbcUnclassified,
    AlipayDiningExpense,
    AlipayDiningGroups,
}

impl NativeReferenceSampleMode {
    fn report_key(self) -> &'static str {
        match self {
            Self::WalletExpense(PrimaryWallet::Alipay) => "alipay_expense_sample",
            Self::WalletExpense(PrimaryWallet::Wechat) => "wechat_expense_sample",
            Self::IcbcUnclassified => "icbc_unclassified_sample",
            Self::AlipayDiningExpense => "alipay_dining_sample",
            Self::AlipayDiningGroups => "alipay_dining_groups",
        }
    }

    fn observes(
        self,
        parser_wallet: Option<PrimaryWallet>,
        own_icbc_source: bool,
        own_alipay_source: bool,
    ) -> bool {
        match self {
            Self::WalletExpense(wallet) => parser_wallet == Some(wallet),
            Self::IcbcUnclassified => own_icbc_source,
            Self::AlipayDiningExpense | Self::AlipayDiningGroups => own_alipay_source,
        }
    }

    fn qualifies(
        self,
        location: &PrimaryTemplateLocation,
        previous_type: Option<i64>,
        draft: &ImportPreviewDraft,
    ) -> bool {
        let eligible_primary = match self {
            Self::WalletExpense(wallet) => {
                location.wallet_status == Some((wallet, PrimaryStatus::SuccessObserved))
                    && previous_type == Some(3)
            }
            Self::IcbcUnclassified => location.own_icbc_source,
            Self::AlipayDiningExpense | Self::AlipayDiningGroups => {
                location.own_alipay_dining_label
                    && location.wallet_status
                        == Some((PrimaryWallet::Alipay, PrimaryStatus::SuccessObserved))
                    && previous_type == Some(3)
            }
        };
        eligible_primary && CategoryOutcome::from_draft(draft) == CategoryOutcome::Unclassified
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum PrimaryStatus {
    SuccessObserved,
    RefundOrReversalObserved,
    NotSuccessOrOther,
    StatusAbsent,
}

fn primary_wallet_status(wallet: PrimaryWallet, bill: &StandardBill) -> PrimaryStatus {
    use PrimaryStatus::*;
    use PrimaryWallet::*;
    // Exact provider vocabulary only. These statements are offline observations,
    // not proof of settlement; no inference from direction, description or receipts.
    match (wallet, bill.status.trim()) {
        (Alipay, "交易成功") | (Wechat, "支付成功") => SuccessObserved,
        (_, "退款成功") => RefundOrReversalObserved,
        (_, "") => StatusAbsent,
        // Other includes unknowns; it does not assert that a transaction failed.
        _ => NotSuccessOrOther,
    }
}

fn own_alipay_dining_label(own_alipay_source: bool, bill: &StandardBill) -> bool {
    own_alipay_source && bill.original_category == "餐饮美食"
}

fn alipay_dining_group_key(own_alipay_source: bool, bill: &StandardBill) -> Option<[u8; 32]> {
    // Blank and exact slash placeholders cannot establish detail evidence. Keep the
    // actual observed strings (including whitespace) in the exact typed tuple.
    let substantive = |value: &str| !matches!(value.trim(), "" | "/");
    if !own_alipay_source || !substantive(&bill.counterparty) {
        return None;
    }
    let native = bill.observed_native_product_remark.as_ref()?;
    if !native.product.as_deref().is_some_and(substantive)
        && !native.remark.as_deref().is_some_and(substantive)
    {
        return None;
    }
    let framed = serde_json::to_vec(&(&bill.counterparty, &native.product, &native.remark))
        .expect("native field tuple serializes");
    Some(Sha256::digest(framed).into())
}

fn alipay_dining_raw_eligible(own_alipay_source: bool, bill: &StandardBill) -> bool {
    own_alipay_dining_label(own_alipay_source, bill)
        && primary_wallet_status(PrimaryWallet::Alipay, bill) == PrimaryStatus::SuccessObserved
        && bill.original_type == "支出"
        && bill.transaction_type == "支出"
}

#[derive(Clone, Copy)]
struct PrimaryTemplateLocation {
    template_index: usize,
    file_index: usize,
    standard_row_ordinal: usize,
    wallet_status: Option<(PrimaryWallet, PrimaryStatus)>,
    own_icbc_source: bool,
    own_alipay_dining_label: bool,
}

const MAX_NEW_CATEGORY_REVIEW_ROWS: usize = 100;

#[derive(Serialize)]
struct NewCategoryRowLocator {
    file_ordinal: usize,
    standard_row_ordinal: usize,
    dedup_source_count: usize,
}

#[derive(Default, Serialize)]
struct NewCategoryRowsReview {
    total_new: usize,
    truncated: bool,
    rows: Vec<NewCategoryRowLocator>,
}

impl NewCategoryRowsReview {
    fn record(&mut self, location: PrimaryTemplateLocation, bill: &DedupBill) {
        self.total_new += 1;
        if self.rows.len() < MAX_NEW_CATEGORY_REVIEW_ROWS {
            self.rows.push(NewCategoryRowLocator {
                file_ordinal: location.file_index + 1,
                standard_row_ordinal: location.standard_row_ordinal,
                dedup_source_count: bill.dedup_source_ids().len(),
            });
        } else {
            self.truncated = true;
        }
    }
}

fn configure_new_category_row_review(
    review: &mut Option<ReviewBreakdown>,
    enabled: bool,
    has_shadow: bool,
) -> Result<(), &'static str> {
    if !enabled {
        return Ok(());
    }
    let Some(review) = review.as_mut().filter(|_| has_shadow) else {
        return Err("new category row review requires a private review file and a shadow catalog");
    };
    review.new_category_rows = Some(NewCategoryRowsReview::default());
    Ok(())
}

#[derive(Default)]
struct CategoryGapCounts {
    unclassified_non_conflict: usize,
    conflict: usize,
}

impl CategoryGapCounts {
    fn total(&self) -> usize {
        self.unclassified_non_conflict + self.conflict
    }
}

#[derive(Default)]
struct PrimaryStatusCounts {
    retained: usize,
    category: CategoryOutcomeCounts,
    source_account_missing: usize,
}

impl PrimaryStatusCounts {
    fn record(&mut self, draft: &ImportPreviewDraft) {
        self.retained += 1;
        self.category.record(draft);
        // Independent of the category outcome or destination account readiness.
        self.source_account_missing += usize::from(draft.preview_source_account_id.is_none());
    }
}

// observed_type is the existing post-dedup, pre-Stage-2 preview direction code.
type PrimaryStatusBreakdown =
    BTreeMap<(PrimaryWallet, Option<i64>, PrimaryStatus), PrimaryStatusCounts>;

fn configure_primary_status_review(
    review: &mut Option<ReviewBreakdown>,
    enabled: bool,
) -> Result<(), &'static str> {
    if enabled {
        let review = review
            .as_mut()
            .ok_or("primary status review requires a private review file")?;
        review.primary_status = Some(BTreeMap::new());
    }
    Ok(())
}

fn source_reference_digest(bill: &StandardBill) -> Option<String> {
    // Never hash a missing ID, or normalize the bytes of a nonblank ID.
    (!bill.transaction_id.trim().is_empty())
        .then(|| format!("{:x}", Sha256::digest(bill.transaction_id.as_bytes())))
}

const MAX_SOURCE_COHORT_ENTRIES: usize = 100;
const MAX_SOURCE_COHORT_BYTES: u64 = 64 * 1024;
const INVALID_SOURCE_COHORT: &str = "invalid private source cohort JSON";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceCohortEntry {
    file_ordinal: usize,
    transaction_ref_sha256: String,
}

enum SourceCohortMatch {
    Missing,
    Unique(String),
    Ambiguous,
}

// The selector is in-memory only; only the counts below are serialized.
#[derive(Default)]
struct SourceCohortAudit {
    by_file: BTreeMap<usize, BTreeMap<String, SourceCohortMatch>>,
    unique_templates: BTreeSet<String>,
    counts: SourceCohortCounts,
}

impl SourceCohortAudit {
    fn from_json(bytes: &[u8]) -> Result<Self, &'static str> {
        let entries: Vec<&RawValue> =
            serde_json::from_slice(bytes).map_err(|_| INVALID_SOURCE_COHORT)?;
        if !(1..=MAX_SOURCE_COHORT_ENTRIES).contains(&entries.len()) {
            return Err(INVALID_SOURCE_COHORT);
        }
        let mut audit = Self::default();
        for entry in entries {
            // Forbid positional arrays without discarding duplicate JSON keys.
            if !entry.get().trim_start().starts_with('{') {
                return Err(INVALID_SOURCE_COHORT);
            }
            let entry: SourceCohortEntry =
                serde_json::from_str(entry.get()).map_err(|_| INVALID_SOURCE_COHORT)?;
            let digest = entry.transaction_ref_sha256;
            if entry.file_ordinal == 0
                || digest.len() != 64
                || !digest
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(INVALID_SOURCE_COHORT);
            }
            if audit
                .by_file
                .entry(entry.file_ordinal)
                .or_default()
                .insert(digest, SourceCohortMatch::Missing)
                .is_some()
            {
                return Err(INVALID_SOURCE_COHORT);
            }
        }
        Ok(audit)
    }

    fn observe(&mut self, file_ordinal: usize, bill: &StandardBill, template_id: i64) {
        let Some(requested) = self.by_file.get_mut(&file_ordinal) else {
            return;
        };
        let Some(digest) = source_reference_digest(bill) else {
            return;
        };
        if let Some(found) = requested.get_mut(&digest) {
            *found = match found {
                SourceCohortMatch::Missing => SourceCohortMatch::Unique(template_id.to_string()),
                _ => SourceCohortMatch::Ambiguous,
            };
        }
    }

    fn resolve(&mut self, has_shadow: bool) {
        // Resolve all parser observations before using any kept result. A
        // duplicate reference cannot become unique because one copy was folded.
        for found in std::mem::take(&mut self.by_file)
            .into_values()
            .flat_map(BTreeMap::into_values)
        {
            self.counts.requested += 1;
            match found {
                SourceCohortMatch::Missing => self.counts.missing += 1,
                SourceCohortMatch::Unique(template_id) => {
                    self.counts.individually_matched += 1;
                    self.unique_templates.insert(template_id);
                }
                SourceCohortMatch::Ambiguous => self.counts.ambiguous += 1,
            }
        }
        self.counts.shadow = has_shadow.then(SourceCohortShadow::default);
    }

    fn is_primary(&self, kept: &DedupBill) -> bool {
        kept.template_id
            .as_ref()
            .is_some_and(|id| self.unique_templates.contains(id))
    }

    fn record_primary(
        &mut self,
        kept: &DedupBill,
        before: Option<i64>,
        after: Option<i64>,
        draft: &ImportPreviewDraft,
    ) {
        if !self.is_primary(kept) {
            return;
        }
        self.counts.primary_kept += 1;
        let before = self.counts.before_stage2_types.record(before);
        let after = self.counts.after_stage2_types.record(after);
        *self
            .counts
            .stage2_direction_transitions
            .entry(format!("{before}->{after}"))
            .or_default() += 1;
        self.counts.after_stage2_categories.record(draft);
    }

    fn record_shadow(
        &mut self,
        kept: &DedupBill,
        baseline: &ImportPreviewDraft,
        trial: &ImportPreviewDraft,
        new_rule_ids: &BTreeSet<i64>,
    ) {
        let inside = self.is_primary(kept);
        let Some(shadow) = self.counts.shadow.as_mut() else {
            return;
        };
        if !inside {
            shadow.changes.outside.record(baseline, trial, new_rule_ids);
            return;
        }
        shadow.changes.inside.record(baseline, trial, new_rule_ids);
        let before = source_cohort_type_key(preview_type_code(&baseline.preview_type));
        let after = shadow
            .after_stage2_types
            .record(preview_type_code(&trial.preview_type));
        *shadow
            .baseline_direction_transitions
            .entry(format!("{before}->{after}"))
            .or_default() += 1;
        shadow.after_stage2_categories.record(trial);
    }

    fn into_counts(self) -> SourceCohortCounts {
        let mut counts = self.counts;
        // Do not infer which retained bill received a folded source, or claim
        // the source is itself an independent transaction in the preview.
        counts.folded_or_unavailable = counts.individually_matched - counts.primary_kept;
        counts
    }
}

#[derive(Default, Serialize)]
struct SourceCohortCounts {
    requested: usize,
    individually_matched: usize,
    ambiguous: usize,
    missing: usize,
    primary_kept: usize,
    folded_or_unavailable: usize,
    // Both distributions are over the same primary post-dedup preview rows.
    before_stage2_types: SourceCohortTypeCounts,
    after_stage2_types: SourceCohortTypeCounts,
    stage2_direction_transitions: BTreeMap<String, usize>,
    after_stage2_categories: CategoryOutcomeCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    shadow: Option<SourceCohortShadow>,
}

#[derive(Default, Serialize)]
struct SourceCohortShadow {
    after_stage2_types: SourceCohortTypeCounts,
    baseline_direction_transitions: BTreeMap<String, usize>,
    after_stage2_categories: CategoryOutcomeCounts,
    changes: SourceCohortShadowChanges,
}

#[derive(Default, Serialize)]
struct SourceCohortShadowChanges {
    inside: ShadowSubsetChanges,
    outside: ShadowSubsetChanges,
}

// Counts over paired final Stage 2 drafts. "Changed" covers both directions of
// a transition, including None -> Some and Some -> None for optional IDs.
#[derive(Default, Serialize)]
struct ShadowSubsetChanges {
    compared_rows: usize,
    changed_rows: usize,
    category_id_changed: usize,
    category_rule_winner_changed: usize,
    direction_changed: usize,
    source_account_id_changed: usize,
    destination_account_id_changed: usize,
    category_conflict_changed: usize,
    source_account_conflict_changed: usize,
    destination_account_conflict_changed: usize,
    trial_winner_is_new_rule: usize,
}

impl ShadowSubsetChanges {
    fn record(
        &mut self,
        before: &ImportPreviewDraft,
        after: &ImportPreviewDraft,
        new_rule_ids: &BTreeSet<i64>,
    ) {
        let trial_winner = category_rule_id(after);
        let conflict_changed =
            |field| shadow_conflict(before, field) != shadow_conflict(after, field);
        let changes = [
            (
                &mut self.category_id_changed,
                before.category_id != after.category_id,
            ),
            (
                &mut self.category_rule_winner_changed,
                category_rule_id(before) != trial_winner,
            ),
            (
                &mut self.direction_changed,
                preview_type_code(&before.preview_type) != preview_type_code(&after.preview_type),
            ),
            (
                &mut self.source_account_id_changed,
                before.preview_source_account_id != after.preview_source_account_id,
            ),
            (
                &mut self.destination_account_id_changed,
                before.preview_destination_account_id != after.preview_destination_account_id,
            ),
            (
                &mut self.category_conflict_changed,
                conflict_changed("category"),
            ),
            (
                &mut self.source_account_conflict_changed,
                conflict_changed("source_account"),
            ),
            (
                &mut self.destination_account_conflict_changed,
                conflict_changed("destination_account"),
            ),
        ];
        let mut changed_row = false;
        for (count, changed) in changes {
            *count += usize::from(changed);
            changed_row |= changed;
        }
        self.compared_rows += 1;
        self.changed_rows += usize::from(changed_row);
        self.trial_winner_is_new_rule +=
            usize::from(trial_winner.is_some_and(|id| new_rule_ids.contains(&id)));
    }
}

fn shadow_conflict(
    draft: &ImportPreviewDraft,
    field: &str,
) -> Option<(&'static str, BTreeSet<i64>)> {
    let issue = &draft.preview_matching_feedback["classification_policy"][field];
    let kind = if field == "category" {
        category_conflict_kind(issue)?
    } else if issue["code"].as_str() == Some("account_rule_conflict") {
        "account_rule_conflict"
    } else {
        return None;
    };
    // Compare canonical conflict evidence, not display reason or array order.
    let candidates = issue["candidate_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    Some((kind, candidates))
}

fn source_cohort_type_key(code: Option<i64>) -> &'static str {
    match code {
        Some(2) => "2",
        Some(3) => "3",
        Some(4) => "4",
        Some(5) => "5",
        _ => "unknown",
    }
}

#[derive(Serialize)]
#[serde(transparent)]
struct SourceCohortTypeCounts(BTreeMap<&'static str, usize>);

impl Default for SourceCohortTypeCounts {
    fn default() -> Self {
        Self(BTreeMap::from([
            ("2", 0),
            ("3", 0),
            ("4", 0),
            ("5", 0),
            ("unknown", 0),
        ]))
    }
}

impl SourceCohortTypeCounts {
    fn record(&mut self, code: Option<i64>) -> &'static str {
        let key = source_cohort_type_key(code);
        *self.0.entry(key).or_default() += 1;
        key
    }
}

#[derive(Default, Serialize)]
struct CategoryOutcomeCounts {
    matched: usize,
    conflict: usize,
    unclassified: usize,
}

#[derive(PartialEq, Eq)]
enum CategoryOutcome {
    Matched,
    Conflict,
    Unclassified,
}

impl CategoryOutcome {
    fn from_draft(draft: &ImportPreviewDraft) -> Self {
        let issue = &draft.preview_matching_feedback["classification_policy"]["category"];
        if category_conflict_kind(issue).is_some() {
            Self::Conflict
        } else if draft.category_id.is_some() {
            Self::Matched
        } else {
            Self::Unclassified
        }
    }
}

impl CategoryOutcomeCounts {
    fn record(&mut self, draft: &ImportPreviewDraft) {
        match CategoryOutcome::from_draft(draft) {
            CategoryOutcome::Conflict => self.conflict += 1,
            CategoryOutcome::Matched => self.matched += 1,
            CategoryOutcome::Unclassified => self.unclassified += 1,
        }
    }
}

#[derive(Default, Serialize)]
struct InitialDirectionCounts {
    income: usize,
    expense: usize,
    other: usize,
}

#[derive(Default)]
struct AlipayStatusDisagreementCounts {
    pairs: usize,
    observations: usize,
    one_primary: usize,
    no_primary: usize,
    multiple_primary: usize,
    initial: InitialDirectionCounts,
    outcome: CategoryOutcomeCounts,
}

impl AlipayStatusDisagreementCounts {
    fn from_projection(
        pairs: Vec<[usize; 2]>,
        template_count: usize,
        template_locations: &BTreeMap<String, PrimaryTemplateLocation>,
        kept_bills: &[DedupBill],
        initial_drafts: &[ImportPreviewDraft],
        projected_drafts: &[ImportPreviewDraft],
    ) -> Self {
        assert!(
            kept_bills.len() == initial_drafts.len() && kept_bills.len() == projected_drafts.len(),
            "Alipay status disagreement projection is out of scope"
        );
        let mut primary = vec![None; template_count];
        for ((bill, initial), projected) in
            kept_bills.iter().zip(initial_drafts).zip(projected_drafts)
        {
            // Only the retained bill's own staging identity counts. Neither
            // the merged source chain nor the retained row's position is an identity.
            let slot = bill
                .template_id
                .as_ref()
                .and_then(|id| template_locations.get(id))
                .and_then(|location| primary.get_mut(location.template_index))
                .expect("retained Alipay status disagreement projection is out of scope");
            assert!(
                slot.replace((initial, projected)).is_none(),
                "duplicate retained Alipay status disagreement projection"
            );
        }

        let mut counts = Self {
            pairs: pairs.len(),
            ..Self::default()
        };
        for [left, right] in pairs {
            assert!(
                left != right && left < template_count && right < template_count,
                "Alipay status disagreement pair is out of scope"
            );
            counts.observations += 2;
            match (primary[left], primary[right]) {
                (None, None) => counts.no_primary += 1,
                (Some(_), Some(_)) => counts.multiple_primary += 1,
                (Some((initial, projected)), None) | (None, Some((initial, projected))) => {
                    counts.one_primary += 1;
                    match TransactionType::from_backend_name(&initial.preview_type) {
                        Ok(TransactionType::Income) => counts.initial.income += 1,
                        Ok(TransactionType::Expense) => counts.initial.expense += 1,
                        _ => counts.initial.other += 1,
                    }
                    counts.outcome.record(projected);
                }
            }
        }
        assert_eq!(counts.observations, 2 * counts.pairs);
        assert_eq!(
            counts.pairs,
            counts.one_primary + counts.no_primary + counts.multiple_primary
        );
        assert_eq!(
            counts.one_primary,
            counts.initial.income + counts.initial.expense + counts.initial.other
        );
        assert_eq!(
            counts.one_primary,
            counts.outcome.matched + counts.outcome.conflict + counts.outcome.unclassified
        );
        counts
    }

    fn into_json(self) -> Value {
        // Status differences and category outcomes do not prove product origin or settlement.
        serde_json::json!({
            "pairs": self.pairs,
            "observations": self.observations,
            "one_primary": self.one_primary,
            "no_primary": self.no_primary,
            "multiple_primary": self.multiple_primary,
            "initial": self.initial,
            "outcome": {
                "classified": self.outcome.matched,
                "conflict": self.outcome.conflict,
                "unclassified": self.outcome.unclassified,
            },
        })
    }
}

enum ParserDefaultTrialReview {
    Pending(ParserDefaultTrial),
    Evaluated(Value),
}

// Optional local evidence. It never enters the ordinary redacted replay report.
#[derive(Default)]
struct ReviewBreakdown {
    category_gaps: BTreeMap<(String, String, Option<i64>), CategoryGapCounts>,
    source_account_gaps: BTreeMap<(String, String), usize>,
    direction_rules: BTreeMap<(i64, i64, i64), usize>,
    category_conflicts: BTreeMap<(&'static str, Option<Vec<i64>>), CategoryConflictCount>,
    alipay_source_overlap: AlipaySourceOverlapCounts,
    alipay_status_disagreement: Option<AlipayStatusDisagreementCounts>,
    native_reference_sample: Option<(NativeReferenceSampleMode, NativeReferenceSample)>,
    shadow_account_transitions: Option<ShadowAccountTransitions>,
    new_category_rows: Option<NewCategoryRowsReview>,
    primary_status: Option<PrimaryStatusBreakdown>,
    source_cohort: Option<SourceCohortAudit>,
    parser_default_trial: Option<ParserDefaultTrialReview>,
}

impl ReviewBreakdown {
    fn record_category_conflict(
        &mut self,
        projected: &ImportPreviewDraft,
        context: &ImportStage2ContextSnapshot,
    ) {
        self.record_category_conflict_with_trial(projected, context, None);
    }

    fn record_category_conflict_transition(
        &mut self,
        baseline: &ImportPreviewDraft,
        trial: &ImportPreviewDraft,
        baseline_context: &ImportStage2ContextSnapshot,
        trial_context: &ImportStage2ContextSnapshot,
    ) {
        self.record_category_conflict_with_trial(
            baseline,
            baseline_context,
            Some((trial, trial_context)),
        );
    }

    fn record_category_conflict_with_trial(
        &mut self,
        baseline: &ImportPreviewDraft,
        baseline_context: &ImportStage2ContextSnapshot,
        trial: Option<(&ImportPreviewDraft, &ImportStage2ContextSnapshot)>,
    ) {
        let issue = &baseline.preview_matching_feedback["classification_policy"]["category"];
        let Some(kind) = category_conflict_kind(issue) else {
            return;
        };
        // Keep each known conflict-code row counted even if its evidence is
        // incomplete. Other abstention codes are not part of this report.
        let (key, rule_evidence) = match category_conflict_evidence(issue, kind, baseline_context) {
            Some(evidence) => ((kind, Some(evidence.category_ids)), evidence.rules),
            None => (("unknown", None), None),
        };
        let group = self.category_conflicts.entry(key.clone()).or_default();
        if let Some((trial, trial_context)) = trial {
            let original_candidates = key.1.as_deref().filter(|_| baseline.category_id.is_none());
            group
                .shadow_transition
                .get_or_insert_with(Default::default)
                .record(original_candidates, trial, trial_context);
        }
        group.count += 1;
        if let Some(rules) = rule_evidence {
            *group.rule_evidence.entry(rules).or_default() += 1;
        }
    }

    fn record(
        &mut self,
        bill: &DedupBill,
        projected: &ImportPreviewDraft,
        before: Option<i64>,
        after: Option<i64>,
    ) {
        if projected.category_id.is_none() {
            let gap = self
                .category_gaps
                .entry((
                    bill.parser_id.clone(),
                    bill.original_category.clone(),
                    before,
                ))
                .or_default();
            let issue = &projected.preview_matching_feedback["classification_policy"]["category"];
            if category_conflict_kind(issue).is_some() {
                gap.conflict += 1;
            } else {
                gap.unclassified_non_conflict += 1;
            }
        }
        if projected.preview_source_account_id.is_none() {
            *self
                .source_account_gaps
                .entry((
                    bill.parser_id.clone(),
                    projected.preview_payment_method.clone(),
                ))
                .or_default() += 1;
        }
        if let (Some(rule_id), Some(before), Some(after)) =
            (category_rule_id(projected), before, after)
        {
            if before != after {
                *self
                    .direction_rules
                    .entry((rule_id, before, after))
                    .or_default() += 1;
            }
        }
    }

    fn record_primary_status(
        &mut self,
        location: &PrimaryTemplateLocation,
        draft: &ImportPreviewDraft,
        observed_type: Option<i64>,
    ) {
        if let Some(((wallet, status), breakdown)) =
            location.wallet_status.zip(self.primary_status.as_mut())
        {
            breakdown
                .entry((wallet, observed_type, status))
                .or_default()
                .record(draft);
        }
    }

    fn into_json(self) -> Value {
        let mut report = serde_json::json!({
            "alipay_source_overlap": self.alipay_source_overlap,
            "category_gaps": self.category_gaps.into_iter().map(|((parser, label, observed_type), gap)| {
                serde_json::json!({"parser":parser,"provider_label":label,"observed_type":observed_type,"count":gap.total(),
                    "unclassified_non_conflict":gap.unclassified_non_conflict,"conflict":gap.conflict})
            }).collect::<Vec<_>>(),
            "source_account_gaps": self.source_account_gaps.into_iter().map(|((parser, payment_hint), count)| {
                serde_json::json!({"parser":parser,"payment_hint":payment_hint,"count":count})
            }).collect::<Vec<_>>(),
            "direction_rules": self.direction_rules.into_iter().map(|((rule_id, before, after), count)| {
                serde_json::json!({"rule_id":rule_id,"before":before,"after":after,"count":count})
            }).collect::<Vec<_>>(),
            "category_conflicts": self.category_conflicts.into_iter().map(|((kind, category_ids), group)| {
                let rule_evidence = group.rule_evidence.into_iter().map(|((rule_ids, priority), count)| {
                    serde_json::json!({"rule_ids":rule_ids,"priority":priority,"count":count})
                }).collect::<Vec<_>>();
                let mut json = serde_json::json!({"kind":kind,"candidate_category_ids":category_ids,
                                                  "count":group.count,"rule_evidence":rule_evidence});
                if let Some(transition) = group.shadow_transition {
                    json["shadow_transition"] = serde_json::json!(transition);
                }
                json
            }).collect::<Vec<_>>()
        });
        if let Some(counts) = self.alipay_status_disagreement {
            report["alipay_status_disagreement"] = counts.into_json();
        }
        if let Some((mode, sample)) = self.native_reference_sample {
            report[mode.report_key()] = match mode {
                NativeReferenceSampleMode::AlipayDiningGroups => sample.into_group_json(),
                _ => sample.into_json(),
            };
        }
        if let Some(transitions) = self.shadow_account_transitions {
            report["shadow_account_transitions"] = serde_json::json!(transitions);
        }
        if let Some(rows) = self.new_category_rows {
            report["new_category_rows"] = serde_json::json!(rows);
        }
        if let Some(breakdown) = self.primary_status {
            report["primary_status"] = serde_json::json!(breakdown
                .into_iter()
                .map(|((parser, observed_type, status), counts)| {
                    serde_json::json!({
                        "parser": parser, "observed_type": observed_type, "status": status,
                        "retained": counts.retained, "classified": counts.category.matched,
                        "conflict": counts.category.conflict, "unclassified": counts.category.unclassified,
                        "source_account_missing": counts.source_account_missing,
                    })
                })
                .collect::<Vec<_>>());
        }
        if let Some(cohort) = self.source_cohort {
            report["source_cohort"] = serde_json::json!(cohort.into_counts());
        }
        if let Some(ParserDefaultTrialReview::Evaluated(trial)) = self.parser_default_trial {
            report["parser_default_trial"] = trial;
        }
        report
    }
}

fn replay_corpus(
    rows: ImportStage2ContextRows,
    shadow_rows: Option<ImportStage2ContextRows>,
    inputs: impl IntoIterator<Item = (String, Vec<u8>)>,
    mut review: Option<&mut ReviewBreakdown>,
    compare_directions: bool,
    compare_shadow_files: bool,
) -> CorpusReport {
    let mut files = Vec::new();
    let mut templates = Vec::new();
    let mut template_locations = BTreeMap::new();
    let capture_all_wallet_status = review
        .as_deref()
        .is_some_and(|review| review.primary_status.is_some());
    let mut source_overlap = review.is_some().then(AlipaySourceOverlapAudit::default);
    for (index, (name, bytes)) in inputs.into_iter().enumerate() {
        let result = parse_dedicated_import_bytes_with_decision(&name, &bytes, "auto");
        let mut file = FileCounts {
            ordinal: index + 1,
            parser_id: result.decision.selected_parser_id,
            parser_status: result.decision.status,
            ..Default::default()
        };
        // Only the opt-in observes parser proof; the normal input rows and dedup
        // never receive this trial provenance. Match and pin the same bytes parsed above.
        let (mut trial, mut cohort, native_sample) = match review.as_deref_mut() {
            Some(review) => {
                let trial = match review.parser_default_trial.as_mut() {
                    Some(ParserDefaultTrialReview::Pending(trial)) => {
                        let proved = trial
                            .observe_file(
                                file.ordinal,
                                &bytes,
                                &file.parser_status,
                                file.parser_id.as_deref(),
                                result
                                    .parsed
                                    .as_ref()
                                    .map(|parsed| parsed.parser_id.as_str()),
                            )
                            .unwrap_or_else(|error| panic!("{error}"));
                        proved.then_some(trial)
                    }
                    _ => None,
                };
                (
                    trial,
                    review.source_cohort.as_mut(),
                    review.native_reference_sample.as_mut(),
                )
            }
            None => (None, None, None),
        };
        if let Some(parsed) = result.parsed {
            let parser_wallet = PrimaryWallet::from_parser_id(&parsed.parser_id);
            // Keep the own source's decision and actual parser proof on each location,
            // independent of the parser provenance that dedup may merge into its winner.
            let own_icbc_source = file.parser_status == "matched"
                && file.parser_id.as_deref() == Some("icbc")
                && parsed.parser_id == "icbc";
            let own_alipay_source = file.parser_status == "matched"
                && file.parser_id.as_deref() == Some("alipay")
                && parsed.parser_id == "alipay";
            let mut native_sample = native_sample.and_then(|(mode, sample)| {
                mode.observes(parser_wallet, own_icbc_source, own_alipay_source)
                    .then_some((*mode, sample))
            });
            let status_wallet =
                parser_wallet.filter(|_| capture_all_wallet_status || native_sample.is_some());
            file.parsed = parsed.bills.len();
            for (row_index, bill) in parsed.bills.iter().enumerate() {
                let template_index = templates.len();
                let id = i64::try_from(template_index + 1).expect("too many corpus rows");
                if let Some(audit) = &mut source_overlap {
                    audit.observe(file.ordinal, template_index, &parsed.parser_id, bill);
                }
                if let Some(cohort) = cohort.as_deref_mut() {
                    cohort.observe(file.ordinal, bill, id);
                }
                if let Some((mode, sample)) = native_sample.as_mut() {
                    // Every actual parser row can make a same-file reference ambiguous,
                    // even if dedup removes it or its final outcome would not qualify.
                    // These parsers leave the generic order_id fallback unset.
                    sample.observe(file.ordinal, template_index, source_reference_digest(bill));
                    if matches!(mode, NativeReferenceSampleMode::AlipayDiningGroups) {
                        if let Some(key) = alipay_dining_group_key(own_alipay_source, bill) {
                            sample.observe_field_group(
                                template_index,
                                key,
                                alipay_dining_raw_eligible(own_alipay_source, bill),
                            );
                        }
                    }
                }
                let template = parser_template(bill, &parsed.parser_id, rows.user_id, id);
                if let Some(trial) = trial.as_deref_mut() {
                    trial
                        .observe_primary_template(file.ordinal, &template)
                        .unwrap_or_else(|error| panic!("{error}"));
                }
                templates.push(template);
                template_locations.insert(
                    id.to_string(),
                    PrimaryTemplateLocation {
                        template_index,
                        file_index: index,
                        standard_row_ordinal: row_index + 1,
                        wallet_status: status_wallet
                            .map(|wallet| (wallet, primary_wallet_status(wallet, bill))),
                        own_icbc_source,
                        own_alipay_dining_label: own_alipay_dining_label(own_alipay_source, bill),
                    },
                );
            }
        }
        files.push(file);
    }
    if let Some(cohort) = review
        .as_deref_mut()
        .and_then(|review| review.source_cohort.as_mut())
    {
        cohort.resolve(shadow_rows.is_some());
    }
    let status_disagreement_pairs = source_overlap
        .as_ref()
        .filter(|_| {
            review
                .as_deref()
                .is_some_and(|review| review.alipay_status_disagreement.is_some())
        })
        .map(AlipaySourceOverlapAudit::status_only_disagreement_pairs);
    // One synthetic session, with no history and no repository-resolved account/currency claims.
    let dedup = SmartDeduplicationEngine.process(dedup_bills_from_parser_templates(&templates));
    if let Some((audit, review)) = source_overlap.zip(review.as_deref_mut()) {
        review.alipay_source_overlap = audit.summarize(templates.len(), &dedup.duplicate_groups);
    }
    let mut dedup_by_type = BTreeMap::<_, DedupTypeCounts>::new();
    for group in &dedup.duplicate_groups {
        let counts = dedup_by_type.entry(group.dedup_type.as_str()).or_default();
        counts.groups += 1;
        counts.removed += group.remove_indices.len();
    }
    for (kind, count) in [
        ("transfer", dedup.transfer_pairs.len()),
        ("split", dedup.split_groups.len()),
    ] {
        // Each same-batch transfer removes its incoming leg; each split removes its total.
        if count > 0 {
            dedup_by_type.insert(
                kind,
                DedupTypeCounts {
                    groups: count,
                    removed: count,
                },
            );
        }
    }
    assert_eq!(
        dedup_by_type
            .values()
            .map(|count| count.removed)
            .sum::<usize>(),
        dedup.removed_count
    );
    // Only the kept bill's own template_id identifies the primary observation.
    // Do not look at the preview's merged source chain (it also has no raw status).
    let kept_locations = dedup
        .kept_bills
        .iter()
        .map(|bill| {
            bill.template_id
                .as_ref()
                .and_then(|id| template_locations.get(id))
                .copied()
                .expect("retained row has no originating file")
        })
        .collect::<Vec<_>>();
    let initial_drafts = preview_drafts_from_dedup_bills(&dedup.kept_bills);
    let active_accounts = rows.accounts.iter().map(|row| row.id).collect();
    let context = ImportStage2ContextSnapshot::from_rows(rows);
    let drafts = project_stage2(&context, initial_drafts.clone());
    if let Some((pairs, review)) = status_disagreement_pairs.zip(review.as_deref_mut()) {
        review.alipay_status_disagreement = Some(AlipayStatusDisagreementCounts::from_projection(
            pairs,
            templates.len(),
            &template_locations,
            &dedup.kept_bills,
            &initial_drafts,
            &drafts,
        ));
    }
    if let Some(review) = review.as_deref_mut() {
        if let Some(ParserDefaultTrialReview::Pending(trial)) = &review.parser_default_trial {
            let evidence = trial
                .evaluate(&context, &dedup.kept_bills, &initial_drafts, &drafts)
                .unwrap_or_else(|error| panic!("{error}"));
            review.parser_default_trial = Some(ParserDefaultTrialReview::Evaluated(evidence));
        }
    }
    let mut direction_changes = BTreeMap::new();
    for (index, ((location, previous), draft)) in kept_locations
        .iter()
        .zip(&initial_drafts)
        .zip(&drafts)
        .enumerate()
    {
        let previous_type = preview_type_code(&previous.preview_type);
        let after_type = preview_type_code(&draft.preview_type);
        files[location.file_index].record_preview(draft, previous_type, &active_accounts);
        if let Some(review) = review.as_deref_mut() {
            review.record(&dedup.kept_bills[index], draft, previous_type, after_type);
            review.record_primary_status(location, draft, previous_type);
            if let Some((mode, sample)) = review.native_reference_sample.as_mut() {
                if mode.qualifies(location, previous_type, draft) {
                    sample.record(location.template_index);
                }
            }
            if let Some(cohort) = review.source_cohort.as_mut() {
                cohort.record_primary(&dedup.kept_bills[index], previous_type, after_type, draft);
            }
            // With a shadow, record each baseline group once in the paired pass below.
            if shadow_rows.is_none() {
                review.record_category_conflict(draft, &context);
            }
        }
        record_direction_change(&mut direction_changes, previous_type, after_type);
    }
    let direction_scenarios = compare_directions
        .then(|| compare_direction_scenarios(&context, &initial_drafts, &drafts, &active_accounts));
    let mut shadow_files = None;
    let shadow = shadow_rows.map(|rows| {
        let trial_context = ImportStage2ContextSnapshot::from_rows(rows);
        let new_rule_ids = review
            .as_deref()
            .and_then(|review| review.source_cohort.as_ref())
            .map(|_| {
                // New to the effective rule catalog, not just new to this row.
                let baseline_ids: BTreeSet<_> =
                    context.category_rules.iter().map(|rule| rule.id).collect();
                trial_context
                    .category_rules
                    .iter()
                    .map(|rule| rule.id)
                    .filter(|id| !baseline_ids.contains(id))
                    .collect()
            });
        let trial = project_stage2(&trial_context, initial_drafts);
        let mut comparison = ShadowComparison::default();
        let mut account_transitions = ShadowAccountTransitions::default();
        let mut detail = compare_shadow_files.then(|| {
            files
                .iter()
                .map(|file| ShadowFileEvidence {
                    ordinal: file.ordinal,
                    ..Default::default()
                })
                .collect::<Vec<_>>()
        });
        for (index, (location, (original, changed))) in kept_locations
            .iter()
            .zip(drafts.iter().zip(&trial))
            .enumerate()
        {
            comparison.record(original, changed);
            if let Some(review) = review.as_deref_mut() {
                account_transitions.record(original, changed);
                if let Some((cohort, new_rule_ids)) =
                    review.source_cohort.as_mut().zip(new_rule_ids.as_ref())
                {
                    cohort.record_shadow(&dedup.kept_bills[index], original, changed, new_rule_ids);
                }
                if let Some(rows) = review
                    .new_category_rows
                    .as_mut()
                    .filter(|_| is_newly_categorized(original, changed))
                {
                    rows.record(*location, &dedup.kept_bills[index]);
                }
                review.record_category_conflict_transition(
                    original,
                    changed,
                    &context,
                    &trial_context,
                );
            }
            if let Some(rows) = detail.as_mut() {
                rows[location.file_index].record(original, changed, &active_accounts);
            }
        }
        if let Some(review) = review {
            if let Some(rows) = &review.new_category_rows {
                assert_eq!(rows.total_new, comparison.newly_categorized);
            }
            review.shadow_account_transitions = Some(account_transitions);
        }
        shadow_files = detail;
        comparison
    });
    CorpusReport {
        files,
        dedup_by_type,
        removed_total: dedup.removed_count,
        direction_changes,
        shadow,
        shadow_files,
        direction_scenarios,
    }
}

fn project_stage2(
    context: &ImportStage2ContextSnapshot,
    drafts: Vec<ImportPreviewDraft>,
) -> Vec<ImportPreviewDraft> {
    project_stage2_with_defaults(context, drafts, None).0
}

fn project_stage2_with_defaults(
    context: &ImportStage2ContextSnapshot,
    mut drafts: Vec<ImportPreviewDraft>,
    parser_defaults: Option<Stage2ParserAccountDefaults<'_>>,
) -> (Vec<ImportPreviewDraft>, ImportIntelligenceStats) {
    let (mut stats, learning, category_before) =
        prepare_import_intelligence_snapshot(&mut drafts, context)
            .unwrap_or_else(|_| panic!("offline Stage 2 preparation failed"));
    finish_import_intelligence_snapshot(
        &mut drafts,
        context,
        learning,
        category_before,
        &BTreeMap::new(),
        &mut stats,
        parser_defaults,
    );
    enforce_import_preview_invariants(&mut drafts);
    (drafts, stats)
}

// These counterfactuals only adjust rule eligibility. Both reuse production
// priority, conflict detection, built-in fallback and final account projection.
#[derive(Default, Serialize)]
struct DirectionScenario {
    evaluated: usize,
    passthrough: usize,
    category_assigned: usize,
    category_conflicts: usize,
    category_unresolved: usize,
    account_assigned: usize,
    account_unresolved: usize,
    categories_lost: usize,
    categories_reselected: usize,
    categories_gained: usize,
    account_assignment_changes: usize,
    complete_accounts_gained: usize,
    complete_accounts_lost: usize,
    account_status: BTreeMap<&'static str, usize>,
    type_changes_from_baseline: usize,
    direction_changes: BTreeMap<String, usize>,
}

fn record_direction_change(
    counts: &mut BTreeMap<String, usize>,
    before: Option<i64>,
    after: Option<i64>,
) {
    if let Some(before) = before.filter(|_| before != after) {
        let after = after.map_or_else(|| "unknown".into(), |code| code.to_string());
        *counts.entry(format!("{before}->{after}")).or_default() += 1;
    }
}

fn compare_direction_scenarios(
    context: &ImportStage2ContextSnapshot,
    initial: &[ImportPreviewDraft],
    baseline: &[ImportPreviewDraft],
    accounts: &BTreeSet<i64>,
) -> BTreeMap<&'static str, DirectionScenario> {
    let mut groups = BTreeMap::<Option<i64>, Vec<usize>>::new();
    for (index, draft) in initial.iter().enumerate() {
        groups
            .entry(
                preview_type_code(&draft.preview_type)
                    .filter(|_| !is_transfer_protected_preview(draft)),
            )
            .or_default()
            .push(index);
    }
    [
        ("observed_type_only", false),
        ("observed_type_or_investment", true),
    ]
    .into_iter()
    .map(|(name, allow_investment)| {
        let mut result = DirectionScenario::default();
        let mut counts = FileCounts::default();
        for (&observed, indices) in &groups {
            if let Some(direction @ (2 | 3 | 5)) = observed {
                let mut trial_context = context.clone();
                trial_context.category_rules.retain(|rule| {
                    i64::from(rule.category_type) == direction
                        || (allow_investment && rule.category_type == 5)
                });
                let selected = indices
                    .iter()
                    .map(|&index| initial[index].clone())
                    .collect();
                let trial = project_stage2(&trial_context, selected);
                result.evaluated += indices.len();
                for (&index, after) in indices.iter().zip(&trial) {
                    let before = &baseline[index];
                    counts.record_preview(after, observed, accounts);
                    let after_type = preview_type_code(&after.preview_type);
                    record_direction_change(&mut result.direction_changes, observed, after_type);
                    result.type_changes_from_baseline +=
                        usize::from(preview_type_code(&before.preview_type) != after_type);
                    let readiness = account_readiness(after, accounts);
                    *result.account_status.entry(readiness.reason()).or_default() += 1;
                    let was_complete =
                        account_readiness(before, accounts) == AccountReadiness::Complete;
                    let is_complete = readiness == AccountReadiness::Complete;
                    result.complete_accounts_gained += usize::from(!was_complete && is_complete);
                    result.complete_accounts_lost += usize::from(was_complete && !is_complete);
                    match (before.category_id, after.category_id) {
                        (Some(_), None) => result.categories_lost += 1,
                        (None, Some(_)) => result.categories_gained += 1,
                        (Some(left), Some(right)) if left != right => {
                            result.categories_reselected += 1
                        }
                        _ => {}
                    }
                    if (
                        before.preview_source_account_id,
                        before.preview_destination_account_id,
                    ) != (
                        after.preview_source_account_id,
                        after.preview_destination_account_id,
                    ) {
                        result.account_assignment_changes += 1;
                    }
                }
            } else {
                // Refund/unknown and protected transfer semantics are not part of this trial.
                result.passthrough += indices.len();
                for &index in indices {
                    counts.record_preview(&baseline[index], observed, accounts);
                    *result
                        .account_status
                        .entry(account_readiness(&baseline[index], accounts).reason())
                        .or_default() += 1;
                    record_direction_change(
                        &mut result.direction_changes,
                        preview_type_code(&initial[index].preview_type),
                        preview_type_code(&baseline[index].preview_type),
                    );
                }
            }
        }
        result.category_assigned = counts.category_ruled + counts.category_builtin;
        result.category_conflicts = counts.category_conflict;
        result.category_unresolved = counts.category_unresolved;
        result.account_assigned = counts.account_assigned;
        result.account_unresolved = counts.account_unresolved + counts.account_conflict;
        (name, result)
    })
    .collect()
}

fn read_catalog(path: &Path) -> CatalogSnapshot {
    let bytes = fs::read(path).unwrap_or_else(|_| panic!("cannot read catalog snapshot"));
    serde_json::from_slice(&bytes).unwrap_or_else(|_| panic!("invalid catalog snapshot JSON"))
}

fn required_replay_path(key: &str) -> PathBuf {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("{key} must explicitly name a path"))
}

const PARSER_DEFAULT_TRIAL_STATEMENT_COUNT: usize = 102;
const ALIPAY_STATUS_DISAGREEMENT_STATEMENT_COUNT: usize = 102;
const NATIVE_REFERENCE_SAMPLE_STATEMENT_COUNT: usize = 102;

fn native_reference_sample_config(
    modes: [bool; 5],
    has_private_review: bool,
    has_incompatible_scenario: bool,
    expected_count: Option<usize>,
) -> Result<Option<(NativeReferenceSampleMode, usize)>, String> {
    use NativeReferenceSampleMode::{
        AlipayDiningExpense, AlipayDiningGroups, IcbcUnclassified, WalletExpense,
    };
    let (mode, name) = match modes {
        [false, false, false, true, false] => (AlipayDiningExpense, "Alipay dining expense"),
        [false, false, false, false, true] => (AlipayDiningGroups, "Alipay dining groups"),
        [false, false, false, false, false] => return Ok(None),
        [true, false, false, false, false] => {
            (WalletExpense(PrimaryWallet::Alipay), "Alipay expense")
        }
        [false, true, false, false, false] => {
            (WalletExpense(PrimaryWallet::Wechat), "WeChat expense")
        }
        [false, false, true, false, false] => (IcbcUnclassified, "ICBC unclassified"),
        [true, true, false, false, false] => {
            return Err("Alipay and WeChat expense samples cannot be enabled together".into());
        }
        _ => return Err("native reference samples cannot be enabled together".into()),
    };
    if !has_private_review {
        return Err(format!("{name} sample requires a private review file"));
    }
    if has_incompatible_scenario {
        return Err(format!(
            "{name} sample cannot be combined with other replay scenarios"
        ));
    }
    if !matches!(
        expected_count,
        None | Some(NATIVE_REFERENCE_SAMPLE_STATEMENT_COUNT)
    ) {
        return Err(format!(
            "{name} sample requires {NATIVE_REFERENCE_SAMPLE_STATEMENT_COUNT} statement files"
        ));
    }
    Ok(Some((mode, NATIVE_REFERENCE_SAMPLE_STATEMENT_COUNT)))
}

#[derive(Clone, Copy)]
enum PrivateReplayInput<'a> {
    SourceCohort(&'a OsStr),
    ParserDefaultFiles(&'a OsStr),
}

impl<'a> PrivateReplayInput<'a> {
    fn name_and_role(self) -> (&'a OsStr, &'static str) {
        match self {
            Self::SourceCohort(name) => (name, "private source cohort"),
            Self::ParserDefaultFiles(name) => (name, "private parser default trial manifest"),
        }
    }
}

// The operator owns the private .runtime ACL and must keep the inputs stable
// between path screening and replay. Output creation never follows or replaces
// an existing entry, even if it is a redirect.
fn private_runtime_replay_paths(
    workspace: &Path,
    review_name: Option<&OsStr>,
    private_input: Option<PrivateReplayInput<'_>>,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    let private_input = private_input.map(PrivateReplayInput::name_and_role);
    let Some(review_name) = review_name else {
        return match private_input {
            Some((_, role)) => Err(format!("{role} requires a private review file")),
            None => Ok((None, None)),
        };
    };
    let workspace = fs::canonicalize(workspace).map_err(|_| "workspace path must resolve")?;
    let directory = workspace.join(".runtime");
    if !plain_metadata(&directory, "private .runtime directory")?.is_dir()
        || fs::canonicalize(&directory).ok().as_ref() != Some(&directory)
    {
        return Err("private .runtime directory must exist and must not redirect elsewhere".into());
    }
    let review = private_runtime_json_path(&directory, review_name, "private review")?;
    let input = private_input
        .map(|(name, role)| private_runtime_json_path(&directory, name, role))
        .transpose()?;
    if input.is_some() {
        require_new_private_review(&review)?;
    }
    Ok((Some(review), input))
}

fn require_new_private_review(path: &Path) -> Result<(), &'static str> {
    if matches!(fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
    {
        Ok(())
    } else {
        Err("private review must name a new output file")
    }
}

fn private_runtime_json_path(
    directory: &Path,
    name: &OsStr,
    role: &str,
) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if !name
        .to_str()
        .is_some_and(|text| !text.contains(['/', '\\', ':']) && !text.chars().any(char::is_control))
        || path.components().count() != 1
        || path.file_name() != Some(name)
        || path.extension() != Some(OsStr::new("json"))
    {
        return Err(format!(
            "{role} must name a JSON file directly under .runtime"
        ));
    }
    Ok(directory.join(path))
}

fn read_source_cohort(path: &Path) -> Result<SourceCohortAudit, String> {
    let metadata = plain_metadata(path, "private source cohort")?;
    if !metadata.is_file() {
        return Err("private source cohort must be a regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_SOURCE_COHORT_BYTES + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| "cannot read private source cohort")?;
    if bytes.len() as u64 > MAX_SOURCE_COHORT_BYTES {
        return Err("private source cohort is too large".into());
    }
    SourceCohortAudit::from_json(&bytes).map_err(str::to_owned)
}

#[test]
#[ignore = "requires three explicit private corpus paths; never runs in the standard test suite"]
fn private_statement_rule_replay() {
    let input_dir = required_replay_path("BILL_CORPUS_INPUT_DIR");
    let catalog_path = required_replay_path("BILL_CORPUS_CATALOG_JSON");
    let report_path = required_replay_path("BILL_CORPUS_REPORT_JSON");
    let review_name = env::var_os("BILL_CORPUS_PRIVATE_REVIEW_FILE");
    let cohort_name = env::var_os("BILL_CORPUS_PRIVATE_SOURCE_COHORT");
    let parser_default_files = env::var_os("BILL_CORPUS_PRIVATE_PARSER_DEFAULT_FILES");
    let parser_default_trial = parser_default_files.is_some();
    let shadow_path = env::var_os("BILL_CORPUS_SHADOW_CATALOG_JSON").map(PathBuf::from);
    let new_category_rows = env::var("BILL_CORPUS_REVIEW_NEW_CATEGORY_ROWS").as_deref() == Ok("1");
    let primary_status = env::var("BILL_CORPUS_REVIEW_PRIMARY_STATUS").as_deref() == Ok("1");
    let alipay_status_disagreement =
        env::var("BILL_CORPUS_REVIEW_ALIPAY_STATUS_DISAGREEMENT").as_deref() == Ok("1");
    let alipay_expense_sample =
        env::var("BILL_CORPUS_REVIEW_ALIPAY_EXPENSE_SAMPLE").as_deref() == Ok("1");
    let wechat_expense_sample =
        env::var("BILL_CORPUS_REVIEW_WECHAT_EXPENSE_SAMPLE").as_deref() == Ok("1");
    let icbc_unclassified_sample =
        env::var("BILL_CORPUS_REVIEW_ICBC_UNCLASSIFIED_SAMPLE").as_deref() == Ok("1");
    let alipay_dining_sample =
        env::var("BILL_CORPUS_REVIEW_ALIPAY_DINING_SAMPLE").as_deref() == Ok("1");
    let alipay_dining_groups =
        env::var("BILL_CORPUS_REVIEW_ALIPAY_DINING_GROUPS").as_deref() == Ok("1");
    let compare_directions = env::var("BILL_CORPUS_COMPARE_DIRECTIONS").as_deref() == Ok("1");
    let compare_shadow_files = env::var("BILL_CORPUS_COMPARE_SHADOW_FILES").as_deref() == Ok("1");
    let other_review_scenario = cohort_name.is_some()
        || shadow_path.is_some()
        || new_category_rows
        || compare_directions
        || compare_shadow_files;
    assert!(
        !parser_default_trial || !(other_review_scenario || primary_status),
        "private parser default trial cannot be combined with other replay scenarios"
    );
    assert!(
        !alipay_status_disagreement
            || !(parser_default_trial || other_review_scenario || primary_status),
        "Alipay status disagreement review cannot be combined with other replay scenarios"
    );
    assert!(
        !alipay_status_disagreement || review_name.is_some(),
        "Alipay status disagreement review requires a private review file"
    );
    let expected_count = env::var_os("BILL_CORPUS_EXPECTED_INPUT_COUNT").map(|value| {
        value
            .to_str()
            .and_then(|text| text.parse::<usize>().ok())
            .filter(|&count| count > 0)
            .unwrap_or_else(|| panic!("expected input count must be a positive integer"))
    });
    // Primary status is compatible but is not implicitly enabled by sampling.
    let native_sample = native_reference_sample_config(
        [
            alipay_expense_sample,
            wechat_expense_sample,
            icbc_unclassified_sample,
            alipay_dining_sample,
            alipay_dining_groups,
        ],
        review_name.is_some(),
        other_review_scenario || parser_default_trial || alipay_status_disagreement,
        expected_count,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let private_input = parser_default_files
        .as_deref()
        .map(PrivateReplayInput::ParserDefaultFiles)
        .or_else(|| cohort_name.as_deref().map(PrivateReplayInput::SourceCohort));
    let (review_path, private_input_path) = private_runtime_replay_paths(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."),
        review_name.as_deref(),
        private_input,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let mut review = review_path.as_deref().map(|path| {
        let mut review = ReviewBreakdown::default();
        if alipay_status_disagreement || native_sample.is_some() {
            require_new_private_review(path).unwrap_or_else(|error| panic!("{error}"));
        }
        if alipay_status_disagreement {
            review.alipay_status_disagreement = Some(AlipayStatusDisagreementCounts::default());
        }
        review.native_reference_sample =
            native_sample.map(|(mode, _)| (mode, NativeReferenceSample::default()));
        review
    });
    if let Some((review, path)) = review.as_mut().zip(private_input_path.as_deref()) {
        if parser_default_trial {
            let trial =
                ParserDefaultTrial::from_manifest(path).unwrap_or_else(|error| panic!("{error}"));
            review.parser_default_trial = Some(ParserDefaultTrialReview::Pending(trial));
        } else {
            review.source_cohort =
                Some(read_source_cohort(path).unwrap_or_else(|error| panic!("{error}")));
        }
    }
    let additional_dirs = env::var_os("BILL_CORPUS_ADDITIONAL_DIRS").unwrap_or_default();
    let roots = std::iter::once(input_dir)
        .chain(env::split_paths(&additional_dirs).filter(|path| !path.as_os_str().is_empty()));
    let expected_count = if let Some((_, count)) = native_sample {
        Some(count)
    } else if alipay_status_disagreement {
        assert!(
            matches!(
                expected_count,
                None | Some(ALIPAY_STATUS_DISAGREEMENT_STATEMENT_COUNT)
            ),
            "Alipay status disagreement review requires 102 statement files"
        );
        Some(ALIPAY_STATUS_DISAGREEMENT_STATEMENT_COUNT)
    } else if parser_default_trial {
        assert!(
            matches!(
                expected_count,
                None | Some(PARSER_DEFAULT_TRIAL_STATEMENT_COUNT)
            ),
            "private parser default trial requires 102 statement files"
        );
        Some(PARSER_DEFAULT_TRIAL_STATEMENT_COUNT)
    } else {
        expected_count
    };
    let files = statement_paths(roots, &catalog_path, shadow_path.as_deref(), expected_count)
        .unwrap_or_else(|error| {
            if parser_default_trial {
                panic!("cannot screen private parser default trial statement files");
            }
            panic!("{error}")
        });
    if let Some((path, input)) = private_input_path.zip(private_input) {
        let (_, role) = input.name_and_role();
        let path = fs::canonicalize(path).unwrap_or_else(|_| panic!("cannot resolve {role}"));
        assert!(!files.contains(&path), "{role} cannot be a statement input");
    }
    let catalog = read_catalog(&catalog_path);
    if let Some(ParserDefaultTrialReview::Pending(trial)) = review
        .as_mut()
        .and_then(|review| review.parser_default_trial.as_mut())
    {
        trial.reserve_catalog_accounts(catalog.accounts.iter().map(|account| account.id));
    }
    let shadow = shadow_path.as_deref().map(read_catalog).map(|shadow| {
        assert!(
            catalog.user_id == shadow.user_id
                && catalog.categories == shadow.categories
                && catalog.accounts == shadow.accounts,
            "shadow catalog may only change rules, not user or accounting identities"
        );
        shadow.into_stage2_rows()
    });
    let inputs = files.into_iter().enumerate().map(|(index, path)| {
        let ordinal = index + 1;
        if parser_default_trial {
            // Repeat the shared plain-entry guard at read time for all ordinals,
            // including every pinned file. The local owner must keep inputs stable.
            let current = checked_input_path(&path, "statement file", false)
                .unwrap_or_else(|error| panic!("{error}"));
            assert!(current == path, "statement file path changed");
        }
        let name = Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_else(|| {
                if parser_default_trial {
                    panic!("invalid private parser default trial statement filename");
                }
                panic!("invalid filename at ordinal {ordinal}")
            });
        let bytes = fs::read(&path).unwrap_or_else(|_| {
            if parser_default_trial {
                panic!("cannot read private parser default trial statement file");
            }
            panic!("cannot read file at ordinal {ordinal}")
        });
        (name.to_owned(), bytes)
    });
    configure_new_category_row_review(&mut review, new_category_rows, shadow.is_some())
        .unwrap_or_else(|error| panic!("{error}"));
    configure_primary_status_review(&mut review, primary_status)
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(
        !compare_shadow_files || shadow.is_some(),
        "per-file shadow evidence requires a shadow catalog"
    );
    let report = replay_corpus(
        catalog.into_stage2_rows(),
        shadow,
        inputs,
        review.as_mut(),
        compare_directions,
        compare_shadow_files,
    );
    write_new_json(report_path, &report);
    if let Some((path, review)) = review_path.zip(review) {
        write_new_json(path, &review.into_json());
    }
}

// Metadata-only screening of explicit redirects; the operator still owns ACLs and
// must keep inputs unchanged between this check and replay.
fn plain_metadata(path: &Path, role: &str) -> Result<fs::Metadata, String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| format!("cannot inspect {role}"))?;
    #[cfg(windows)]
    let redirected = {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let redirected = metadata.file_type().is_symlink();
    if redirected {
        return Err(format!("redirected {role}"));
    }
    Ok(metadata)
}

fn checked_input_path(path: &Path, role: &str, directory: bool) -> Result<PathBuf, String> {
    let cwd = if path.is_absolute() {
        None
    } else {
        // Do not join the entire raw path onto a verbatim Windows prefix:
        // PathBuf::push can normalize away components before we inspect them.
        if path.has_root()
            || matches!(
                path.components().next(),
                Some(std::path::Component::Prefix(_))
            )
        {
            return Err(format!("cannot resolve {role}"));
        }
        Some(env::current_dir().map_err(|_| format!("cannot resolve {role}"))?)
    };
    // Inspect each traversed prefix before resolving even the final component.
    // In particular a redirect followed by '..' must not disappear first.
    let mut prefix = PathBuf::new();
    let mut components = cwd
        .iter()
        .flat_map(|cwd| cwd.components())
        .chain(path.components())
        .peekable();
    while let Some(component) = components.next() {
        prefix.push(component);
        if matches!(component, std::path::Component::Prefix(_)) && components.peek().is_some() {
            continue;
        }
        let metadata = plain_metadata(&prefix, role)?;
        if components.peek().is_some() || directory {
            if !metadata.is_dir() {
                return Err(format!("not a directory for {role}"));
            }
        } else if !metadata.is_file() {
            return Err(format!("not a file for {role}"));
        }
    }
    fs::canonicalize(path).map_err(|_| format!("cannot resolve {role}"))
}

fn statement_paths(
    roots: impl IntoIterator<Item = PathBuf>,
    catalog_path: &Path,
    shadow_path: Option<&Path>,
    expected_count: Option<usize>,
) -> Result<Vec<PathBuf>, String> {
    let catalog_path = checked_input_path(catalog_path, "catalog", false)?;
    let shadow_path = shadow_path
        .map(|path| checked_input_path(path, "shadow catalog", false))
        .transpose()?;
    let mut seen = BTreeSet::new();
    let mut files = Vec::new();
    for root in roots {
        let root = checked_input_path(&root, "corpus directory", true)?;
        if !seen.insert(root.clone()) {
            return Err("the same corpus directory was supplied twice".into());
        }
        let start = files.len();
        for entry in fs::read_dir(root).map_err(|_| "cannot list corpus directory")? {
            let path = entry
                .map_err(|_| "cannot inspect corpus directory entry")?
                .path();
            if plain_metadata(&path, "corpus entry")?.is_file()
                && path != catalog_path
                && shadow_path.as_deref() != Some(path.as_path())
            {
                files.push(path);
            }
        }
        // Preserve the first directory's ordinals across appended batches.
        files[start..].sort_unstable();
    }
    if let Some(expected) = expected_count {
        if files.len() != expected {
            return Err(format!(
                "expected {expected} statement files, found {}",
                files.len()
            ));
        }
    }
    if files.is_empty() {
        return Err("corpus directory has no statement files".into());
    }
    Ok(files)
}

fn write_new_json(path: PathBuf, report: &impl Serialize) {
    let bytes = serde_json::to_vec_pretty(report).expect("serialize corpus report");
    // Never overwrite the catalog, an input statement, or an earlier report.
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options
        .open(path)
        .unwrap_or_else(|_| panic!("cannot create new corpus report"));
    output
        .write_all(&bytes)
        .unwrap_or_else(|_| panic!("cannot write corpus report"));
}

#[test]
fn statement_paths_append_sorted_batches_without_renumbering_the_first_batch() {
    let base = tempfile::tempdir().unwrap();
    let original = base.path().join("original");
    let recent = base.path().join("recent");
    fs::create_dir(&original).unwrap();
    fs::create_dir(&recent).unwrap();
    let catalog = original.join("catalog.json");
    let shadow = recent.join("shadow.json");
    for path in [
        &catalog,
        &shadow,
        &original.join("b.csv"),
        &original.join("a.xls"),
        &recent.join("a.pdf"),
    ] {
        fs::write(path, b"synthetic test data").unwrap();
    }
    let catalog = fs::canonicalize(catalog).unwrap();
    let shadow = fs::canonicalize(shadow).unwrap();
    let paths = statement_paths([original, recent], &catalog, Some(&shadow), Some(3)).unwrap();
    let names = paths
        .iter()
        .map(|path| path.file_name().unwrap().to_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["a.xls", "b.csv", "a.pdf"]);
}

#[test]
fn statement_paths_reject_missing_inputs_duplicate_batches_and_incomplete_counts() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("batch");
    let catalog = base.path().join("catalog");
    let missing = base.path().join("absent");
    fs::create_dir(&root).unwrap();
    assert_eq!(
        statement_paths([root.clone()], &catalog, None, None).unwrap_err(),
        "cannot inspect catalog"
    );
    fs::write(&catalog, []).unwrap();
    assert_eq!(
        statement_paths([root.clone()], &catalog, Some(&missing), None).unwrap_err(),
        "cannot inspect shadow catalog"
    );
    assert_eq!(
        statement_paths([missing], &catalog, None, None).unwrap_err(),
        "cannot inspect corpus directory"
    );
    assert_eq!(
        statement_paths([root.clone(), root.join(".")], &catalog, None, None).unwrap_err(),
        "the same corpus directory was supplied twice"
    );
    for index in 1..64 {
        fs::write(root.join(index.to_string()), []).unwrap();
    }
    assert_eq!(
        statement_paths([root.clone()], &catalog, None, Some(64)).unwrap_err(),
        "expected 64 statement files, found 63"
    );
    fs::write(root.join("64"), []).unwrap();
    assert_eq!(
        statement_paths([root], &catalog, None, Some(64))
            .unwrap()
            .len(),
        64
    );
}

#[cfg(any(unix, windows))]
#[test]
fn statement_paths_reject_redirects_before_resolving_ancestors_or_scanning_files() {
    let base = tempfile::tempdir().unwrap();
    let target = base.path().join("target");
    let redirect = base.path().join("redirect");
    fs::create_dir_all(target.join("nested")).unwrap();
    let catalog = target.join("catalog");
    fs::write(&catalog, []).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &redirect).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .current_dir(base.path())
        .args(["/D", "/C", "mklink", "/J", "redirect", "target"])
        .output()
        .unwrap()
        .status
        .success());
    for root in [
        redirect.clone(),
        redirect.join("nested"),
        redirect.join("..").join("target"),
    ] {
        assert_eq!(
            statement_paths([root], &catalog, None, None).unwrap_err(),
            "redirected corpus directory"
        );
    }
    let redirected_catalog = redirect.join("catalog");
    assert_eq!(
        statement_paths([target.clone()], &redirected_catalog, None, None).unwrap_err(),
        "redirected catalog"
    );
    assert_eq!(
        statement_paths([target.clone()], &catalog, Some(&redirected_catalog), None).unwrap_err(),
        "redirected shadow catalog"
    );
    assert_eq!(
        statement_paths([base.path().to_owned()], &catalog, None, None).unwrap_err(),
        "redirected corpus entry"
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&catalog, target.join("entry")).unwrap();
        assert_eq!(
            statement_paths([target], &catalog, None, None).unwrap_err(),
            "redirected corpus entry"
        );
    }
}

#[test]
fn shadow_witness_reports_same_target_rule_replacement_without_exposing_ids() {
    let before = ImportPreviewDraft {
        preview_type: "支出".into(),
        preview_source_account_id: Some(1),
        category_id: Some(222),
        preview_matching_feedback: serde_json::json!({"category_rule":{"rule_id":999,"object":"private-marker"}}),
        ..Default::default()
    };
    let mut after = before.clone();
    after.preview_matching_feedback["category_rule"]["rule_id"] = serde_json::json!(888);
    after.preview_source_account_id = None;
    let mut evidence = ShadowFileEvidence::default();
    evidence.record(&before, &after, &BTreeSet::from([1]));
    assert_eq!(evidence.same_category_different_rule, 1);
    assert_eq!(evidence.outcomes.changed_existing_category, 0);
    assert_eq!(evidence.complete_accounts_lost, 1);
    let encoded = serde_json::to_string(&evidence).unwrap();
    assert!(!["private-marker", "999", "888", "222"]
        .iter()
        .any(|text| encoded.contains(text)));
}

#[test]
fn account_readiness_depends_on_projected_type_as_well_as_ids() {
    let mut draft = ImportPreviewDraft {
        preview_source_account_id: Some(1),
        preview_type: "支出".into(),
        ..Default::default()
    };
    let active = BTreeSet::from([1, 2]);
    assert_eq!(account_readiness(&draft, &active).reason(), "complete");
    draft.preview_type = "投资".into();
    assert_eq!(
        account_readiness(&draft, &active).reason(),
        "missing_destination"
    );
    draft.preview_destination_account_id = Some(1);
    assert_eq!(account_readiness(&draft, &active).reason(), "same_account");
    draft.preview_destination_account_id = Some(2);
    assert_eq!(account_readiness(&draft, &active).reason(), "complete");
}

#[test]
fn bank_fee_same_summary_projects_positive_source_to_expense_preview() {
    use serde_json::json;

    const CATEGORY_ID: i64 = 740_001;
    const RULE_ID: i64 = 740_002;
    let catalog: CatalogSnapshot = serde_json::from_value(json!({
        "user_id": 1,
        "categories": [{
            "id": CATEGORY_ID, "name": "合成费用", "type": "expense",
            "path": "合成银行分类/合成费用", "active": true, "display_order": 0
        }],
        "category_rules": [{
            "id": RULE_ID, "category_id": CATEGORY_ID, "priority": 1, "enabled": true,
            "expression": "OR={合成星轨手续费}"
        }],
        "accounts": [],
        "account_rules": []
    }))
    .unwrap();
    let csv = concat!(
        "中国工商银行历史明细,,,,,,,,,\n",
        "交易日期,交易金额,对方户名,对方账号,摘要,交易流水号,收/支,用途,交易摘要,交易附言\n",
        "2040-05-01 08:00:00,-5.01,合成银行对手,,合成星轨手续费,SYNTHETIC-ICBC-FEE-1,支出,,,\n",
        "2040-05-11 08:00:00,5.02,合成银行对手,,合成星轨手续费,SYNTHETIC-ICBC-FEE-2,收入,,,\n",
        "2040-05-21 08:00:00,5.03,合成银行对手,,合成星轨入账,SYNTHETIC-ICBC-NEAR-3,收入,,,\n",
    );
    let parsed =
        parse_dedicated_import_bytes_with_decision("statement.csv", csv.as_bytes(), "auto")
            .parsed
            .expect("synthetic statement matches the ICBC parser");
    assert_eq!(parsed.parser_id, "icbc");
    let cases = [
        (
            "SYNTHETIC-ICBC-FEE-1",
            101,
            1,
            "合成星轨手续费",
            -501_i64,
            3,
            3,
            Some(CATEGORY_ID),
        ),
        (
            "SYNTHETIC-ICBC-FEE-2",
            102,
            11,
            "合成星轨手续费",
            502,
            2,
            3,
            Some(CATEGORY_ID),
        ),
        (
            "SYNTHETIC-ICBC-NEAR-3",
            103,
            21,
            "合成星轨入账",
            503,
            2,
            2,
            None,
        ),
    ];
    assert_eq!(parsed.bills.len(), cases.len());
    let templates = parsed
        .bills
        .iter()
        .map(|bill| {
            let &(_, staging_id, ..) = cases
                .iter()
                .find(|(native_id, ..)| *native_id == bill.transaction_id.as_str())
                .unwrap_or_else(|| {
                    panic!("unexpected native transaction ID: {}", bill.transaction_id)
                });
            parser_template(bill, &parsed.parser_id, catalog.user_id, staging_id)
        })
        .collect::<Vec<_>>();
    let dedup = SmartDeduplicationEngine.process(dedup_bills_from_parser_templates(&templates));
    assert_eq!(dedup.removed_count, 0);
    let initial = preview_drafts_from_dedup_bills(&dedup.kept_bills);
    assert_eq!(initial.len(), cases.len());
    let context = ImportStage2ContextSnapshot::from_rows(catalog.into_stage2_rows());
    let projected = project_stage2(&context, initial.clone());
    assert_eq!(projected.len(), cases.len());

    // Native IDs are verified at parse time; dedup and preview use the linked staging IDs.
    // A positive source amount is not evidence of a reversal; this only checks rule projection.
    for (native_id, staging_id, day, summary, cents, before_code, after_code, category_id) in cases
    {
        let bill = parsed
            .bills
            .iter()
            .find(|bill| bill.transaction_id == native_id)
            .unwrap_or_else(|| panic!("missing parsed bill for {native_id}"));
        assert_eq!(bill.date, format!("2040-05-{day:02} 08:00:00"));
        assert_eq!(bill.amount.to_cents(), cents, "{native_id}");
        assert_eq!(
            preview_type_code(&bill.transaction_type),
            Some(before_code),
            "{native_id}"
        );
        assert_eq!(
            bill.description,
            format!("{summary} | 合成银行对手 | {}", bill.transaction_type)
        );
        let template_id = staging_id.to_string();
        let retained = dedup
            .kept_bills
            .iter()
            .find(|bill| bill.template_id.as_deref() == Some(template_id.as_str()))
            .unwrap_or_else(|| panic!("missing retained bill for {native_id}"));
        assert_eq!(retained.amount.to_cents(), cents, "{native_id}");
        assert_eq!(
            preview_type_code(&retained.transaction_type),
            Some(before_code),
            "{native_id}"
        );
        assert_eq!(retained.transfer_account_currency, None, "{native_id}");
        let before = initial
            .iter()
            .find(|draft| draft.dedup_source_ids.as_slice() == [staging_id])
            .unwrap_or_else(|| panic!("missing preview for {native_id}"));
        let after = projected
            .iter()
            .find(|draft| draft.dedup_source_ids.as_slice() == [staging_id])
            .unwrap_or_else(|| panic!("missing preview for {native_id}"));
        assert_eq!(before.preview_date, bill.date, "{native_id}");
        assert_eq!(before.preview_amount_cents, cents.abs(), "{native_id}");
        assert_eq!(before.preview_description, bill.description, "{native_id}");
        assert_eq!(before.category_id, None, "{native_id}");
        assert!(before.preview_main_category.is_empty(), "{native_id}");
        assert!(before.preview_sub_category.is_empty(), "{native_id}");
        assert!(
            before
                .preview_matching_feedback
                .get("category_rule")
                .is_none(),
            "{native_id}"
        );
        assert_eq!(
            (
                preview_type_code(&before.preview_type),
                preview_type_code(&after.preview_type)
            ),
            (Some(before_code), Some(after_code)),
            "{native_id}"
        );

        let mut expected = before.clone();
        if let Some(category_id) = category_id {
            expected.preview_type = "支出".into();
            expected.category_id = Some(category_id);
            expected.preview_main_category = "合成银行分类".into();
            expected.preview_sub_category = "合成费用".into();
            expected.preview_matching_feedback["category_rule"] = json!({
                "rule_id": RULE_ID,
                "category_id": category_id,
                "priority": 1,
                "reason": "category rule expression matched",
                "review_status": "auto_applied"
            });
        }
        expected.preview_matching_feedback["stage2_baseline"] = json!({
            "preview_type": expected.preview_type,
            "category_id": expected.category_id,
            "preview_main_category": expected.preview_main_category,
            "preview_sub_category": expected.preview_sub_category,
            "preview_source_account_id": null,
            "preview_destination_account_id": null
        });
        assert_eq!(after, &expected, "{native_id}");
    }
}

#[test]
fn direction_scenarios_keep_matching_priority_and_make_investment_tradeoff_explicit() {
    let snapshot: CatalogSnapshot = serde_json::from_value(serde_json::json!({
        "user_id": 1,
        "categories": [
            {"id": 1, "name": "收入测试", "type": "2", "active": true, "display_order": 0},
            {"id": 2, "name": "支出测试", "type": "3", "active": true, "display_order": 0},
            {"id": 3, "name": "投资测试", "type": "5", "active": true, "display_order": 0}
        ],
        "category_rules": [
            {"id": 1, "category_id": 1, "priority": 1, "enabled": true, "expression": "OR={case-a}"},
            {"id": 2, "category_id": 3, "priority": 2, "enabled": true, "expression": "OR={case-a,case-b}"},
            {"id": 3, "category_id": 2, "priority": 3, "enabled": true, "expression": "OR={case-a}"}
        ],
        "accounts": [],
        "account_rules": []
    })).unwrap();
    let context = ImportStage2ContextSnapshot::from_rows(snapshot.into_stage2_rows());
    let mut initial = [("支出", "case-a"), ("支出", "case-b"), ("退款", "case-a")]
        .into_iter()
        .map(|(kind, label)| ImportPreviewDraft {
            preview_type: kind.into(),
            preview_description: label.into(),
            preview_amount_cents: 100,
            ..Default::default()
        })
        .collect::<Vec<_>>();
    initial.push(ImportPreviewDraft {
        preview_type: "支出".into(),
        preview_description: "case-a".into(),
        preview_amount_cents: 100,
        preview_matching_feedback: serde_json::json!({"transfer": {"candidate_type": "transfer", "review_status": "pending"}}),
        ..Default::default()
    });
    let baseline = project_stage2(&context, initial.clone());
    assert_eq!(
        baseline
            .iter()
            .map(|draft| draft.category_id)
            .collect::<Vec<_>>(),
        [Some(1), Some(3), Some(1), None]
    );
    let scenarios = compare_direction_scenarios(&context, &initial, &baseline, &BTreeSet::new());
    let strict = &scenarios["observed_type_only"];
    assert_eq!((strict.evaluated, strict.passthrough), (2, 2)); // Refund and structured transfer remain identical to baseline.
    assert_eq!(strict.type_changes_from_baseline, 2);
    assert_eq!(
        (
            strict.category_assigned,
            strict.categories_lost,
            strict.categories_reselected
        ),
        (2, 1, 1)
    );
    // The original structured transfer still projects to transfer in both arms.
    assert_eq!(
        strict.direction_changes,
        BTreeMap::from([("3->4".to_owned(), 1)])
    );
    let allow_invest = &scenarios["observed_type_or_investment"];
    assert_eq!(
        (
            allow_invest.category_assigned,
            allow_invest.categories_lost,
            allow_invest.categories_reselected
        ),
        (3, 0, 1)
    );
    assert_eq!(allow_invest.direction_changes.get("3->5"), Some(&2));
}

#[test]
fn private_category_gaps_split_known_conflicts_without_requiring_candidate_evidence() {
    use serde_json::json;
    let bill = DedupBill {
        parser_id: "fixture-parser".into(),
        original_category: "fixture-label".into(),
        counterparty: "never-emit-counterparty".into(),
        ..Default::default()
    };
    let mut review = ReviewBreakdown::default();
    let mut counts = FileCounts::default();
    // All but the last row share the observed expense bucket. Do not group by
    // projected type or rely on joining candidate IDs to a catalog.
    for (before, category_id, feedback) in [
        (3, Some(42), json!({"category_rule":{"rule_id":7}})),
        (
            3,
            Some(42),
            json!({"classification_policy":{"category":{"code":"category_rule_conflict"}}}),
        ),
        (3, None, json!({})),
        (
            3,
            None,
            json!({"classification_policy":{"category":{"status":"abstained","code":"never-emit-unknown"}}}),
        ),
        (
            3,
            None,
            json!({"classification_policy":{"category":{"status":"abstained","code":"category_rule_conflict","candidate_ids":[7,8]}}}),
        ),
        (
            3,
            None,
            json!({"classification_policy":{"category":{"code":"category_fallback_conflict"}}}),
        ),
        (2, None, json!({})),
    ] {
        let draft = ImportPreviewDraft {
            category_id,
            preview_type: "收入".into(),
            preview_source_account_id: Some(1),
            preview_matching_feedback: feedback,
            ..Default::default()
        };
        review.record(&bill, &draft, Some(before), Some(2));
        counts.record_preview(&draft, Some(before), &BTreeSet::from([1]));
    }
    // The ordinary file-level metric counts codes even for an anomalous assigned row;
    // the legacy private gap denominator excludes every assigned row.
    assert_eq!(
        (counts.category_conflict, counts.category_unresolved),
        (3, 3)
    );
    let private = review.into_json();
    assert_eq!(
        private["category_gaps"],
        json!([
            {"parser":"fixture-parser","provider_label":"fixture-label","observed_type":2,"count":1,"unclassified_non_conflict":1,"conflict":0},
            {"parser":"fixture-parser","provider_label":"fixture-label","observed_type":3,"count":4,"unclassified_non_conflict":2,"conflict":2}
        ])
    );
    assert_eq!(
        private["direction_rules"],
        json!([{"rule_id":7,"before":3,"after":2,"count":1}])
    );
    assert!(!private.to_string().contains("never-emit"));
}

#[test]
fn native_reference_sample_config_selects_one_private_full_batch_mode() {
    let configure = |alipay, wechat, icbc, dining, private, incompatible, count| {
        native_reference_sample_config(
            [alipay, wechat, icbc, dining, false],
            private,
            incompatible,
            count,
        )
        .map(|config| config.map(|(mode, count)| (mode.report_key(), count)))
    };
    assert_eq!(
        configure(false, false, false, false, false, true, Some(101)),
        Ok(None)
    );
    assert_eq!(
        configure(true, true, false, false, true, false, None),
        Err("Alipay and WeChat expense samples cannot be enabled together".into())
    );
    for (alipay, wechat) in [(true, false), (false, true), (true, true)] {
        assert_eq!(
            configure(alipay, wechat, true, false, true, false, None),
            Err("native reference samples cannot be enabled together".into())
        );
    }
    for (alipay, wechat, icbc) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, true, true),
    ] {
        assert_eq!(
            configure(alipay, wechat, icbc, true, true, false, None),
            Err("native reference samples cannot be enabled together".into())
        );
    }
    for (alipay, wechat, icbc, dining, name, key) in [
        (
            true,
            false,
            false,
            false,
            "Alipay expense",
            "alipay_expense_sample",
        ),
        (
            false,
            true,
            false,
            false,
            "WeChat expense",
            "wechat_expense_sample",
        ),
        (
            false,
            false,
            true,
            false,
            "ICBC unclassified",
            "icbc_unclassified_sample",
        ),
        (
            false,
            false,
            false,
            true,
            "Alipay dining expense",
            "alipay_dining_sample",
        ),
    ] {
        assert_eq!(
            configure(alipay, wechat, icbc, dining, false, false, None),
            Err(format!("{name} sample requires a private review file"))
        );
        assert_eq!(
            configure(alipay, wechat, icbc, dining, true, true, None),
            Err(format!(
                "{name} sample cannot be combined with other replay scenarios"
            ))
        );
        assert_eq!(
            configure(alipay, wechat, icbc, dining, true, false, Some(101)),
            Err(format!("{name} sample requires 102 statement files"))
        );
        for count in [None, Some(102)] {
            assert_eq!(
                configure(alipay, wechat, icbc, dining, true, false, count),
                Ok(Some((key, 102)))
            );
        }
    }
}

#[test]
fn wallet_expense_sample_uses_primary_status_initial_type_and_final_category() {
    let mut primary = PrimaryTemplateLocation {
        template_index: 13,
        file_index: 0,
        standard_row_ordinal: 1,
        wallet_status: None,
        own_icbc_source: false,
        own_alipay_dining_label: false,
    };
    let draft = ImportPreviewDraft::default();
    let categorized = ImportPreviewDraft {
        category_id: Some(42),
        ..draft.clone()
    };
    let conflicted = ImportPreviewDraft {
        preview_matching_feedback: serde_json::json!({"classification_policy": {
            "category": {"code": "category_fallback_conflict"}
        }}),
        ..draft.clone()
    };
    for (wallet, other_wallet) in [
        (PrimaryWallet::Alipay, PrimaryWallet::Wechat),
        (PrimaryWallet::Wechat, PrimaryWallet::Alipay),
    ] {
        let qualifies =
            |location: &PrimaryTemplateLocation, observed_type, projected: &ImportPreviewDraft| {
                NativeReferenceSampleMode::WalletExpense(wallet).qualifies(
                    location,
                    observed_type,
                    projected,
                )
            };
        primary.wallet_status = Some((wallet, PrimaryStatus::SuccessObserved));
        assert!(qualifies(&primary, Some(3), &draft));
        for observed_type in [Some(2), None] {
            assert!(!qualifies(&primary, observed_type, &draft));
        }
        for projected in [&categorized, &conflicted] {
            assert!(!qualifies(&primary, Some(3), projected));
        }
        for wallet_status in [
            None,
            Some((wallet, PrimaryStatus::NotSuccessOrOther)),
            Some((other_wallet, PrimaryStatus::SuccessObserved)),
        ] {
            primary.wallet_status = wallet_status;
            assert!(!qualifies(&primary, Some(3), &draft));
        }
    }
}

#[test]
fn alipay_dining_groups_use_exact_native_fields_and_own_source() {
    use bill_analyser_parsers::NativeProductRemark;
    use NativeReferenceSampleMode::AlipayDiningGroups;

    let configure = |other, groups, private, incompatible, count| {
        native_reference_sample_config(
            [other, false, false, false, groups],
            private,
            incompatible,
            count,
        )
        .map(|config| config.map(|(mode, count)| (mode.report_key(), count)))
    };
    assert_eq!(
        configure(false, true, true, false, None),
        Ok(Some(("alipay_dining_groups", 102)))
    );
    assert!(configure(true, true, true, false, None).is_err());
    assert!(configure(false, true, false, false, None).is_err());
    assert!(configure(false, true, true, true, None).is_err());
    assert!(configure(false, true, true, false, Some(101)).is_err());

    let mut bill = StandardBill::from_json_value(&serde_json::json!({
        "counterparty": "FixtureMerchant", "description": "FixtureAggregate",
        "status": "交易成功", "original_type": "支出", "type": "支出",
        "original_category": "餐饮美食"
    }));
    assert!(AlipayDiningGroups.observes(Some(PrimaryWallet::Alipay), false, true));
    assert!(!AlipayDiningGroups.observes(Some(PrimaryWallet::Alipay), false, false));
    assert!(alipay_dining_group_key(true, &bill).is_none());
    bill.observed_native_product_remark = NativeProductRemark::from_fields("/", " ");
    assert!(alipay_dining_group_key(true, &bill).is_none());
    bill.observed_native_product_remark = NativeProductRemark::from_fields("FixtureDetail", "");
    let key = alipay_dining_group_key(true, &bill).expect("own native detail");
    assert!(alipay_dining_group_key(false, &bill).is_none());
    assert!(alipay_dining_raw_eligible(true, &bill));
    assert!(!alipay_dining_raw_eligible(false, &bill));
    bill.description = "DifferentAggregate".into();
    assert_eq!(alipay_dining_group_key(true, &bill), Some(key));
    bill.original_type = "不计收支".into();
    assert!(!alipay_dining_raw_eligible(true, &bill));
    bill.observed_native_product_remark = NativeProductRemark::from_fields("", "FixtureDetail");
    assert_ne!(alipay_dining_group_key(true, &bill), Some(key));
    bill.observed_native_product_remark = NativeProductRemark::from_fields("FixtureDetail ", "");
    assert_ne!(alipay_dining_group_key(true, &bill), Some(key));
    bill.counterparty = " ".into();
    assert!(alipay_dining_group_key(true, &bill).is_none());
}

#[test]
fn alipay_dining_sample_qualifies_only_own_native_label_and_success_expense() {
    let mode = NativeReferenceSampleMode::AlipayDiningExpense;
    let draft = ImportPreviewDraft::default();
    let mut bill = StandardBill::from_json_value(&serde_json::json!({}));
    bill.status = "交易成功".into();
    bill.original_category = "餐饮美食".into();
    let location = |own_source, bill: &StandardBill| PrimaryTemplateLocation {
        template_index: 0,
        file_index: 0,
        standard_row_ordinal: 1,
        wallet_status: Some((
            PrimaryWallet::Alipay,
            primary_wallet_status(PrimaryWallet::Alipay, bill),
        )),
        own_icbc_source: false,
        own_alipay_dining_label: own_alipay_dining_label(own_source, bill),
    };
    assert!(mode.observes(Some(PrimaryWallet::Alipay), false, true));
    assert!(!mode.observes(Some(PrimaryWallet::Alipay), false, false));
    assert!(!mode.observes(Some(PrimaryWallet::Wechat), false, false));
    assert!(mode.qualifies(&location(true, &bill), Some(3), &draft));
    assert!(!mode.qualifies(&location(false, &bill), Some(3), &draft));
    for observed_type in [Some(2), Some(1), None] {
        assert!(!mode.qualifies(&location(true, &bill), observed_type, &draft));
    }
    for projected in [
        ImportPreviewDraft {
            category_id: Some(42),
            ..draft.clone()
        },
        ImportPreviewDraft {
            preview_matching_feedback: serde_json::json!({"classification_policy": {"category": {"code": "category_fallback_conflict"}}}),
            ..draft.clone()
        },
    ] {
        assert!(!mode.qualifies(&location(true, &bill), Some(3), &projected));
    }
    for label in ["", "餐饮", "餐饮美食补充", "餐饮美食 "] {
        bill.original_category = label.into();
        assert!(!mode.qualifies(&location(true, &bill), Some(3), &draft));
    }
    bill.original_category = "餐饮美食".into();
    for status in ["", "退款成功", "交易关闭", "交易成功凭证", "支付成功"] {
        bill.status = status.into();
        assert!(!mode.qualifies(&location(true, &bill), Some(3), &draft));
    }
}

#[test]
fn primary_status_review_counts_only_retained_wallet_primary_observations() {
    use serde_json::json;

    let catalog: CatalogSnapshot = serde_json::from_value(json!({
        "user_id": 1,
        "categories": [
            {"id": 730001, "name": "IncomeFixture", "type": "income", "active": true, "display_order": 0},
            {"id": 730002, "name": "ExpenseFixtureA", "type": "expense", "active": true, "display_order": 0},
            {"id": 730003, "name": "ExpenseFixtureB", "type": "expense", "active": true, "display_order": 0}
        ],
        "accounts": [{"id": 730004, "name": "AccountFixture", "active": true}],
        "category_rules": [
            {"id": 730005, "category_id": 730001, "expression": "OR={PrimaryStatusClassified,FixtureStatusOnlyCanary}", "enabled": true, "priority": 1},
            {"id": 730006, "category_id": 730002, "expression": "OR={PrimaryStatusConflict}", "enabled": true, "priority": 1},
            {"id": 730007, "category_id": 730003, "expression": "OR={PrimaryStatusConflict}", "enabled": true, "priority": 1}
        ],
        "account_rules": [
            {"id": 730008, "account_id": 730004, "expression": "OR={PrimaryStatusClassified,FixtureStatusOnlyCanary}", "enabled": true, "priority": 1}
        ]
    }))
    .unwrap();
    let rows = catalog.into_stage2_rows();
    let alipay_header = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易状态,交易订单号,商家订单号\n",
    );
    let first = concat!(
        "2040-05-01 12:00:00,FixtureWallet,PrimaryStatusClosed,支出,10.01,交易关闭,SYNTHETIC-PRIMARY-CLOSED,\n",
        "2040-05-02 12:00:00,FixtureWallet,PrimaryStatusBlank,支出,10.02,,SYNTHETIC-PRIMARY-BLANK,\n",
        "2040-05-03 12:00:00,PrimaryStatusClassified,VisibleOnlyInInput,支出,10.03,交易成功,SYNTHETIC-PRIMARY-SUCCESS,\n",
    );
    let folded = concat!(
        "2040-05-01 12:00:00,FixtureWallet,PrimaryStatusClosed,支出,10.01,交易成功,SYNTHETIC-PRIMARY-CLOSED,\n",
        "2040-05-02 12:00:00,FixtureWallet,PrimaryStatusBlank,支出,10.02,交易成功,SYNTHETIC-PRIMARY-BLANK,\n",
    );
    let wallet_header =
        "交易时间,交易类型,交易对方,商品,收/支,金额（元）,支付方式,当前状态,交易单号,商户单号,备注";
    let wechat = concat!(
        "2040-05-04 12:00:00,商户消费,PrimaryStatusConflict,FixtureProduct,支出,10.04,零钱,支付成功,SYNTHETIC-WX-C1,,\n",
        "2040-05-05 12:00:00,退款,FixtureWallet,FixtureProduct,收入,10.05,零钱,退款成功,SYNTHETIC-WX-R1,,\n",
        "2040-05-06 12:00:00,商户消费,FixtureWallet,FixtureProduct,支出,10.06,零钱,支付成功凭证-FixtureStatusOnlyCanary,SYNTHETIC-WX-V1,,支付成功\n",
        "2040-05-07 12:00:00,商户消费,FixtureWallet,FixtureProduct,支出,10.07,零钱,交易成功,SYNTHETIC-WX-O1,,\n",
    );
    let qq = "2040-05-08 12:00:00,商户消费,FixtureWallet,FixtureProduct,支出,10.08,零钱,支付成功,SYNTHETIC-QQ-1,,\n";
    let inputs = [
        (
            "a.csv".into(),
            format!("{alipay_header}{first}").into_bytes(),
        ),
        (
            "b.csv".into(),
            format!("{alipay_header}{folded}").into_bytes(),
        ),
        (
            "c.csv".into(),
            format!("微信支付账单明细\n{wallet_header}\n{wechat}").into_bytes(),
        ),
        (
            "d.csv".into(),
            format!("QQ钱包账单明细\n{wallet_header}\n{qq}").into_bytes(),
        ),
    ];
    let ordinary = replay_corpus(rows.clone(), None, inputs.clone(), None, false, false);
    let mut default_review = ReviewBreakdown::default();
    replay_corpus(
        rows.clone(),
        None,
        inputs.clone(),
        Some(&mut default_review),
        false,
        false,
    );
    let default_private = default_review.into_json();
    assert!(default_private.get("primary_status").is_none());
    assert!(default_private.get("alipay_expense_sample").is_none());
    assert!(default_private.get("wechat_expense_sample").is_none());
    assert!(default_private.get("icbc_unclassified_sample").is_none());
    assert!(default_private.get("alipay_dining_sample").is_none());
    assert!(default_private.get("alipay_dining_groups").is_none());

    // The success observations on the folded copies cannot qualify their kept
    // primary rows. The remaining successful Alipay primary is categorized.
    let mut sample_review = ReviewBreakdown {
        native_reference_sample: Some((
            NativeReferenceSampleMode::WalletExpense(PrimaryWallet::Alipay),
            NativeReferenceSample::default(),
        )),
        ..Default::default()
    };
    let sampled = replay_corpus(
        rows.clone(),
        None,
        inputs.clone(),
        Some(&mut sample_review),
        false,
        false,
    );
    assert_eq!(
        serde_json::to_vec_pretty(&ordinary).unwrap(),
        serde_json::to_vec_pretty(&sampled).unwrap()
    );
    let mut sample_private = sample_review.into_json();
    let sample = sample_private
        .as_object_mut()
        .unwrap()
        .remove("alipay_expense_sample")
        .unwrap();
    assert_eq!(sample, NativeReferenceSample::default().into_json());
    assert_eq!(sample_private, default_private);

    assert_eq!(
        configure_primary_status_review(&mut None, true),
        Err("primary status review requires a private review file")
    );
    let mut review = Some(ReviewBreakdown::default());
    configure_primary_status_review(&mut review, true).unwrap();
    let opted_in = replay_corpus(rows, None, inputs, review.as_mut(), false, false);
    assert_eq!(
        serde_json::to_vec_pretty(&ordinary).unwrap(),
        serde_json::to_vec_pretty(&opted_in).unwrap()
    );
    assert_eq!(opted_in.removed_total, 2);
    assert_eq!(opted_in.dedup_by_type["exact"].removed, 2);
    assert_eq!(
        opted_in
            .files
            .iter()
            .map(|f| f.retained)
            .collect::<Vec<_>>(),
        [3, 0, 4, 1]
    );
    // Classified row's category changed its type to income; the bucket still uses initial expense.
    assert_eq!(opted_in.direction_changes.get("3->2"), Some(&1));

    let mut private = review.unwrap().into_json();
    assert!(private.get("new_category_rows").is_none());
    let status = private
        .as_object_mut()
        .unwrap()
        .remove("primary_status")
        .unwrap();
    // The opt-in adds only this section. Exact JSON equality below also locks
    // out raw statuses, text, IDs and row locators from the new diagnostic.
    assert_eq!(private, default_private);
    assert_eq!(
        status,
        json!([
            {"parser":"alipay","observed_type":3,"status":"success_observed","retained":1,"classified":1,"conflict":0,"unclassified":0,"source_account_missing":0},
            {"parser":"alipay","observed_type":3,"status":"not_success_or_other","retained":1,"classified":0,"conflict":0,"unclassified":1,"source_account_missing":1},
            {"parser":"alipay","observed_type":3,"status":"status_absent","retained":1,"classified":0,"conflict":0,"unclassified":1,"source_account_missing":1},
            {"parser":"wechat","observed_type":2,"status":"refund_or_reversal_observed","retained":1,"classified":0,"conflict":0,"unclassified":1,"source_account_missing":1},
            {"parser":"wechat","observed_type":3,"status":"success_observed","retained":1,"classified":0,"conflict":1,"unclassified":0,"source_account_missing":1},
            {"parser":"wechat","observed_type":3,"status":"not_success_or_other","retained":2,"classified":0,"conflict":0,"unclassified":2,"source_account_missing":2}
        ])
    );
}

#[test]
fn wallet_expense_sample_uses_native_csv_references_without_changing_other_output() {
    use serde_json::json;

    let rows = CatalogSnapshot {
        user_id: 1,
        categories: vec![],
        accounts: vec![],
        category_rules: vec![],
        account_rules: vec![],
    }
    .into_stage2_rows();
    let wechat = concat!(
        "微信支付账单明细\n",
        "交易时间,交易类型,交易对方,商品,收/支,金额（元）,支付方式,当前状态,交易单号,商户单号,备注\n",
        "2040-05-01 12:00:00,商户消费,FixtureWallet,NativeReference,支出,10.01,零钱,支付成功,  SYNTHETIC-WX  甲  ,SYNTHETIC-MERCHANT,\n",
        "2040-05-02 12:00:00,商户消费,FixtureWallet,MerchantOnly,支出,10.02,零钱,支付成功,,SYNTHETIC-MERCHANT-ONLY,\n",
        "2040-05-03 12:00:00,商户消费,FixtureWallet,Ambiguous,支出,10.03,零钱,支付成功,SYNTHETIC-WX-DUP,,\n",
        "2040-05-03 12:00:00,商户消费,FixtureWallet,Ambiguous,支出,10.03,零钱,交易成功,SYNTHETIC-WX-DUP,,\n",
        "2040-05-04 12:00:00,商户消费,FixtureWallet,FoldedSuccess,支出,10.04,零钱,支付成功凭证,SYNTHETIC-WX-FOLD,,\n",
        "2040-05-04 12:00:00,商户消费,FixtureWallet,FoldedSuccess,支出,10.04,零钱,支付成功,SYNTHETIC-WX-FOLD,,\n",
    );
    let alipay = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易状态,交易订单号,商家订单号\n",
        "2040-05-05 12:00:00,FixtureWallet,AlipayReference,支出,10.05,交易成功,SYNTHETIC-ALI,SYNTHETIC-ALI-MERCHANT\n",
    );
    let inputs = [
        ("alipay.csv".into(), wechat.as_bytes().to_vec()),
        ("wechat.csv".into(), alipay.as_bytes().to_vec()),
    ];
    let mut baseline_review = Some(ReviewBreakdown::default());
    configure_primary_status_review(&mut baseline_review, true).unwrap();
    let baseline = replay_corpus(
        rows.clone(),
        None,
        inputs.clone(),
        baseline_review.as_mut(),
        false,
        false,
    );
    assert_eq!(baseline.files[0].parser_id.as_deref(), Some("wechat"));
    assert_eq!(baseline.files[0].parsed, 6);
    assert_eq!(baseline.files[0].retained, 4);
    assert_eq!(baseline.files[1].parser_id.as_deref(), Some("alipay"));
    assert_eq!(baseline.files[1].retained, 1);
    assert_eq!(baseline.dedup_by_type["exact"].removed, 2);
    let baseline_private = baseline_review.unwrap().into_json();

    for (wallet, key, ordinal, reference, eligible, missing, ambiguous) in [
        (
            PrimaryWallet::Wechat,
            "wechat_expense_sample",
            1,
            "SYNTHETIC-WX  甲",
            3,
            1,
            1,
        ),
        (
            PrimaryWallet::Alipay,
            "alipay_expense_sample",
            2,
            "SYNTHETIC-ALI",
            1,
            0,
            0,
        ),
    ] {
        let mut review = Some(ReviewBreakdown {
            native_reference_sample: Some((
                NativeReferenceSampleMode::WalletExpense(wallet),
                NativeReferenceSample::default(),
            )),
            ..Default::default()
        });
        configure_primary_status_review(&mut review, true).unwrap();
        let sampled = replay_corpus(
            rows.clone(),
            None,
            inputs.clone(),
            review.as_mut(),
            false,
            false,
        );
        assert_eq!(
            serde_json::to_vec_pretty(&sampled).unwrap(),
            serde_json::to_vec_pretty(&baseline).unwrap()
        );
        let mut private = review.unwrap().into_json();
        assert_eq!(
            private.as_object_mut().unwrap().remove(key).unwrap(),
            json!({
                "eligible": eligible,
                "missing_reference": missing,
                "ambiguous_reference": ambiguous,
                "selectable": 1,
                "selectors": [{
                    "file_ordinal": ordinal,
                    "transaction_ref_sha256": format!("{:x}", Sha256::digest(reference.as_bytes())),
                }],
            })
        );
        assert_eq!(private, baseline_private);
    }
}

#[test]
fn icbc_unclassified_sample_uses_own_native_csv_references_without_changing_other_output() {
    use serde_json::json;

    let rows = serde_json::from_value::<CatalogSnapshot>(json!({
        "user_id": 1,
        "categories": [
            {"id": 731001, "name": "IcbcFixtureA", "type": "expense", "active": true, "display_order": 0},
            {"id": 731002, "name": "IcbcFixtureB", "type": "expense", "active": true, "display_order": 0}
        ],
        "accounts": [],
        "category_rules": [
            {"id": 731003, "category_id": 731001, "expression": "OR={IcbcClassifiedCanary,IcbcConflictCanary}", "enabled": true, "priority": 1},
            {"id": 731004, "category_id": 731002, "expression": "OR={IcbcConflictCanary}", "enabled": true, "priority": 1}
        ],
        "account_rules": []
    }))
    .unwrap()
    .into_stage2_rows();
    let abc = concat!(
        "中国农业银行账户明细查询,,,,,\n",
        "交易日期,交易金额,对手信息,对方户名,摘要,交易流水号\n",
        "2040-05-21 08:00:00,-21.09,,FixtureParty,IcbcSecondaryOnly,SYNTHETIC-ABC-ONLY\n",
    );
    let icbc = concat!(
        "中国工商银行历史明细,,,,,,,,,\n",
        "交易日期,交易金额,对方户名,对方账号,摘要,交易流水号,收/支,凭证号,交易摘要,交易附言\n",
        "2040-05-01 08:00:00,-11.01,FixtureParty,,IcbcOutgoing,  SYNTHETIC-ICBC  OUT  ,支出,,,\n",
        "2040-05-03 08:00:00,11.02,FixtureParty,,IcbcIncoming,SYNTHETIC-ICBC-IN,收入,,,\n",
        "2040-05-05 08:00:00,-11.03,FixtureParty,,IcbcVoucherOnly,,支出,SYNTHETIC-NON-REFERENCE,,\n",
        "2040-05-07 08:00:00,-11.04,FixtureParty,,IcbcFold,SYNTHETIC-ICBC-FOLD,支出,,,\n",
        "2040-05-07 08:00:00,-11.04,FixtureParty,,IcbcFold,SYNTHETIC-ICBC-FOLD,支出,,,\n",
        "2040-05-11 08:00:00,11.05,FixtureParty,,IcbcCrossDirection,SYNTHETIC-ICBC-CROSS,收入,,,\n",
        "2040-05-13 08:00:00,-11.06,FixtureParty,,IcbcClassifiedCanary,SYNTHETIC-ICBC-CROSS,支出,,,\n",
        "2040-05-15 08:00:00,-11.07,FixtureParty,,IcbcConflictCanary,SYNTHETIC-ICBC-CONFLICT,支出,,,\n",
        "2040-05-21 08:00:00,-21.09,FixtureParty,,IcbcSecondaryOnly,SYNTHETIC-ICBC-SECONDARY,支出,,,\n",
    );
    let inputs = [
        ("icbc.csv".into(), abc.as_bytes().to_vec()),
        ("abc.csv".into(), icbc.as_bytes().to_vec()),
    ];
    let ordinary = replay_corpus(rows.clone(), None, inputs.clone(), None, false, false);
    assert_eq!(ordinary.files[0].parser_id.as_deref(), Some("abc"));
    assert_eq!(ordinary.files[0].parser_status, "matched");
    assert_eq!(ordinary.files[0].category_unresolved, 1);
    assert_eq!(ordinary.files[1].parser_id.as_deref(), Some("icbc"));
    assert_eq!(ordinary.files[1].parser_status, "matched");
    assert_eq!(ordinary.files[1].parsed, 9);
    assert_eq!(ordinary.files[1].retained, 7);
    assert_eq!(ordinary.files[1].category_ruled, 1);
    assert_eq!(ordinary.files[1].category_conflict, 1);
    assert_eq!(ordinary.files[1].category_unresolved, 5);
    assert_eq!(ordinary.dedup_by_type["exact"].removed, 2);
    let ordinary = serde_json::to_vec_pretty(&ordinary).unwrap();
    let mut digests = ["SYNTHETIC-ICBC  OUT", "SYNTHETIC-ICBC-IN"]
        .map(|reference| format!("{:x}", Sha256::digest(reference.as_bytes())));
    digests.sort();
    let expected_sample = json!({
        "eligible": 5,
        "missing_reference": 1,
        "ambiguous_reference": 2,
        "selectable": 2,
        "selectors": digests.map(|digest| json!({
            "file_ordinal": 2,
            "transaction_ref_sha256": digest,
        })),
    });

    // The ABC row wins the cross-source exact fold; the ICBC secondary's
    // native reference does not turn that retained row into an ICBC primary.
    for primary_status in [false, true] {
        let mut baseline_review = Some(ReviewBreakdown::default());
        configure_primary_status_review(&mut baseline_review, primary_status).unwrap();
        let baseline = replay_corpus(
            rows.clone(),
            None,
            inputs.clone(),
            baseline_review.as_mut(),
            false,
            false,
        );
        assert_eq!(serde_json::to_vec_pretty(&baseline).unwrap(), ordinary);
        let baseline_private = baseline_review.unwrap().into_json();
        assert!(baseline_private.get("icbc_unclassified_sample").is_none());
        if primary_status {
            assert_eq!(baseline_private["primary_status"], json!([]));
        } else {
            assert!(baseline_private.get("primary_status").is_none());
        }

        let mut review = Some(ReviewBreakdown {
            native_reference_sample: Some((
                NativeReferenceSampleMode::IcbcUnclassified,
                NativeReferenceSample::default(),
            )),
            ..Default::default()
        });
        configure_primary_status_review(&mut review, primary_status).unwrap();
        let sampled = replay_corpus(
            rows.clone(),
            None,
            inputs.clone(),
            review.as_mut(),
            false,
            false,
        );
        assert_eq!(serde_json::to_vec_pretty(&sampled).unwrap(), ordinary);
        let mut private = review.unwrap().into_json();
        assert_eq!(
            private
                .as_object_mut()
                .unwrap()
                .remove("icbc_unclassified_sample")
                .unwrap(),
            expected_sample
        );
        assert_eq!(private, baseline_private);
    }
}

#[test]
fn alipay_status_disagreement_counts_only_the_retained_primary() {
    use serde_json::json;

    let rows = serde_json::from_value::<CatalogSnapshot>(json!({
        "user_id": 1,
        "categories": [
            {"id": 1, "name": "IncomeFixture", "type": "income", "active": true, "display_order": 0}
        ],
        "accounts": [],
        "category_rules": [
            {"id": 2, "category_id": 1, "expression": "OR={StatusDisagreementFixture}", "enabled": true, "priority": 1}
        ],
        "account_rules": [],
    }))
    .unwrap()
    .into_stage2_rows();
    let header = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易状态,交易订单号,商家订单号\n",
    );
    let unrelated = "2040-02-01 12:00:00,UnrelatedFixture,ProductFixture,收入,5.00,交易成功,2040022822001001010000000001,\n";
    let observation = "2040-02-02 12:00:00,StatusDisagreementFixture,ProductFixture,支出,8.00";
    let reference = "2040022822001001010000000002";
    let inputs = [
        (
            "neutral-a.csv".into(),
            // Fold the leading repetition too, so retained-row positions differ from template indices.
            format!("{header}{unrelated}{unrelated}{observation},交易成功,{reference},\n")
                .into_bytes(),
        ),
        (
            "neutral-b.csv".into(),
            format!("{header}{observation},交易关闭,{reference},\n").into_bytes(),
        ),
    ];
    let mut baseline = ReviewBreakdown::default();
    let ordinary = replay_corpus(
        rows.clone(),
        None,
        inputs.clone(),
        Some(&mut baseline),
        false,
        false,
    );
    let mut review = ReviewBreakdown {
        alipay_status_disagreement: Some(Default::default()),
        ..Default::default()
    };
    let opted_in = replay_corpus(rows, None, inputs, Some(&mut review), false, false);
    assert_eq!(
        serde_json::to_value(&ordinary).unwrap(),
        serde_json::to_value(&opted_in).unwrap(),
    );
    assert_eq!(opted_in.removed_total, 2);
    assert_eq!(opted_in.direction_changes.get("3->2"), Some(&1));

    let mut private = review.into_json();
    let counts = private
        .as_object_mut()
        .unwrap()
        .remove("alipay_status_disagreement")
        .unwrap();
    assert_eq!(private, baseline.into_json());
    assert_eq!(
        counts,
        json!({
            "pairs": 1, "observations": 2,
            "one_primary": 1, "no_primary": 0, "multiple_primary": 0,
            "initial": {"income": 0, "expense": 1, "other": 0},
            "outcome": {"classified": 1, "conflict": 0, "unclassified": 0},
        }),
    );
}

fn synthetic_cohort_selector(entries: &[(usize, &str)]) -> Vec<u8> {
    let entries = entries
        .iter()
        .map(|&(file_ordinal, reference)| {
            serde_json::json!({
                "file_ordinal": file_ordinal,
                "transaction_ref_sha256": format!("{:x}", Sha256::digest(reference.as_bytes())),
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_vec(&entries).unwrap()
}

#[test]
fn source_cohort_rejects_untrusted_shape_and_content_without_echoing_it() {
    let digest = "ab".repeat(32);
    let record = format!(r#"{{"file_ordinal":1,"transaction_ref_sha256":"{digest}"}}"#);
    for json in [
        "[]".into(),
        record.clone(),
        format!("[{record},{record}]"),
        format!(r#"[[1,"{digest}"]]"#),
        format!(r#"[{{"file_ordinal":1,"file_ordinal":2,"transaction_ref_sha256":"{digest}"}}]"#),
        format!(
            r#"[{{"file_ordinal":1,"transaction_ref_sha256":"{digest}","synthetic_secret":17}}]"#
        ),
        format!(r#"[{{"file_ordinal":0,"transaction_ref_sha256":"{digest}"}}]"#),
        format!(
            r#"[{{"file_ordinal":1,"transaction_ref_sha256":"{}"}}]"#,
            digest.to_uppercase()
        ),
        format!(r#"[{{"file_ordinal":1,"transaction_ref_sha256":"{digest}0"}}]"#),
        r#"[{"file_ordinal":1}]"#.into(),
        r#"[{"file_ordinal":1,"transaction_ref_sha256":""}]"#.into(),
        r#"[{"file_ordinal":1,"transaction_ref_sha256":"synthetic_secret"}]"#.into(),
    ] {
        assert_eq!(
            SourceCohortAudit::from_json(json.as_bytes()).err(),
            Some(INVALID_SOURCE_COHORT)
        );
    }
    let entries: Vec<_> = (1..=101)
        .map(|file| (file, "same-ref-per-distinct-file"))
        .collect();
    assert!(SourceCohortAudit::from_json(&synthetic_cohort_selector(&entries[..100])).is_ok());
    assert_eq!(
        SourceCohortAudit::from_json(&synthetic_cohort_selector(&entries)).err(),
        Some(INVALID_SOURCE_COHORT)
    );
}

#[test]
fn source_cohort_requires_private_review_and_plain_bounded_input() {
    let root = tempfile::tempdir().unwrap();
    let review = OsStr::new("review.json");
    let selector = OsStr::new("selector.json");
    let cohort = Some(PrivateReplayInput::SourceCohort(selector));
    assert_eq!(
        private_runtime_replay_paths(root.path(), None, cohort).unwrap_err(),
        "private source cohort requires a private review file"
    );
    assert_eq!(
        private_runtime_replay_paths(root.path(), None, None).unwrap(),
        (None, None)
    );
    let runtime = root.path().join(".runtime");
    fs::create_dir(&runtime).unwrap();
    for name in [
        "",
        "../selector.json",
        "nested\\selector.json",
        "main.json:stream.json",
        "selector.json/.",
        "selector.txt",
    ] {
        assert_eq!(
            private_runtime_replay_paths(
                root.path(),
                Some(review),
                Some(PrivateReplayInput::SourceCohort(OsStr::new(name))),
            )
            .unwrap_err(),
            "private source cohort must name a JSON file directly under .runtime"
        );
    }
    let (_, path) = private_runtime_replay_paths(root.path(), Some(review), cohort).unwrap();
    let path = path.unwrap();
    fs::write(&path, synthetic_cohort_selector(&[(1, "fixture-only")])).unwrap();
    assert!(read_source_cohort(&path).is_ok());
    assert_eq!(
        private_runtime_replay_paths(root.path(), Some(selector), cohort).unwrap_err(),
        "private review must name a new output file"
    );
    fs::write(&path, vec![b' '; MAX_SOURCE_COHORT_BYTES as usize + 1]).unwrap();
    assert_eq!(
        read_source_cohort(&path).err().as_deref(),
        Some("private source cohort is too large")
    );
    #[cfg(unix)]
    {
        let redirect = runtime.join("redirect.json");
        std::os::unix::fs::symlink(&path, &redirect).unwrap();
        assert_eq!(
            read_source_cohort(&redirect).err().as_deref(),
            Some("redirected private source cohort")
        );
    }
    #[cfg(windows)]
    {
        fs::create_dir(runtime.join("target")).unwrap();
        assert!(std::process::Command::new("cmd.exe")
            .current_dir(&runtime)
            .args(["/D", "/C", "mklink", "/J", "redirect.json", "target"])
            .output()
            .unwrap()
            .status
            .success());
        assert_eq!(
            read_source_cohort(&runtime.join("redirect.json"))
                .err()
                .as_deref(),
            Some("redirected private source cohort")
        );
    }
}

#[test]
fn parser_default_trial_requires_new_private_review_and_direct_manifest_name() {
    let root = tempfile::tempdir().unwrap();
    let review = OsStr::new("review.json");
    let manifest = OsStr::new("manifest.json");
    let trial = Some(PrivateReplayInput::ParserDefaultFiles(manifest));
    assert_eq!(
        private_runtime_replay_paths(root.path(), None, trial).unwrap_err(),
        "private parser default trial manifest requires a private review file"
    );
    let runtime = root.path().join(".runtime");
    fs::create_dir(&runtime).unwrap();
    for name in [
        "",
        "../manifest.json",
        r"aux\manifest.json",
        "manifest.json:stream.json",
    ] {
        let unsafe_trial = Some(PrivateReplayInput::ParserDefaultFiles(OsStr::new(name)));
        assert_eq!(
            private_runtime_replay_paths(root.path(), Some(review), unsafe_trial).unwrap_err(),
            "private parser default trial manifest must name a JSON file directly under .runtime"
        );
    }
    let (output, input) = private_runtime_replay_paths(root.path(), Some(review), trial).unwrap();
    let runtime = fs::canonicalize(runtime).unwrap();
    assert_eq!(output.as_deref(), Some(runtime.join(review).as_path()));
    assert_eq!(input.as_deref(), Some(runtime.join(manifest).as_path()));
    fs::write(runtime.join(review), b"existing fixture output").unwrap();
    assert_eq!(
        private_runtime_replay_paths(root.path(), Some(review), trial).unwrap_err(),
        "private review must name a new output file"
    );
}

#[test]
fn parser_default_trial_appends_only_to_the_private_review() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join(".runtime");
    fs::create_dir(&runtime).unwrap();
    let manifest_path = runtime.join("manifest.json");
    let mut inputs = Vec::new();
    let mut pins = Vec::new();
    for ordinal in 1..=4 {
        // Use the accepted synthetic ABC layout with distinct posting dates.
        let statement = format!(
            "中国农业银行账户明细查询,,,,,,\n\
             交易日期,交易时间,\"合成列\n\
             备注\",收入金额,支出金额,对方户名,交易用途,交易摘要,本次余额\n\
             2026-01-{ordinal:02},08:15:00,,,18.60,中国民生银行,早餐,门店消费,1000.00\n"
        );
        pins.push(serde_json::json!({
            "file_ordinal": ordinal,
            "file_sha256": format!("{:x}", Sha256::digest(statement.as_bytes())),
        }));
        inputs.push((format!("fixture-{ordinal}.csv"), statement.into_bytes()));
    }
    inputs.push(("unknown.csv".into(), b"unknown synthetic input".to_vec()));
    fs::write(&manifest_path, serde_json::to_vec(&pins).unwrap()).unwrap();
    let drive = |review: Option<&mut ReviewBreakdown>| {
        let catalog: CatalogSnapshot = serde_json::from_str(
            r#"{"user_id":1,"categories":[],"accounts":[],"category_rules":[],"account_rules":[]}"#,
        )
        .unwrap();
        let report = replay_corpus(
            catalog.into_stage2_rows(),
            None,
            inputs.clone(),
            review,
            false,
            false,
        );
        serde_json::to_vec_pretty(&report).unwrap()
    };
    let anonymous = drive(None);
    let mut unopted = ReviewBreakdown::default();
    assert_eq!(drive(Some(&mut unopted)), anonymous);
    let unopted = unopted.into_json();
    assert!(unopted.get("parser_default_trial").is_none());

    let mut opted = ReviewBreakdown {
        parser_default_trial: Some(ParserDefaultTrialReview::Pending(
            ParserDefaultTrial::from_manifest(&manifest_path).unwrap(),
        )),
        ..Default::default()
    };
    assert_eq!(drive(Some(&mut opted)), anonymous);
    let mut private = opted.into_json();
    let evidence = private
        .as_object_mut()
        .unwrap()
        .remove("parser_default_trial")
        .unwrap();
    assert_eq!(private, unopted);
    assert_eq!(
        evidence,
        serde_json::json!({
            "requested_files": 4, "proved_files": 4, "parsed_rows": 4, "retained_rows": 4,
            "eligible_evidenced_rows": 4, "gained_inside": 4, "gained_outside": 0,
            "not_primary_eligible": 0,
            "blocked": {
                "disposition_changed": 0, "existing_source": 0, "manual_source": 0,
                "source_abstained": 0, "target_unavailable": 0,
            },
        }),
    );
}

#[test]
fn source_cohort_duplicate_parser_reference_is_ambiguous_even_if_one_row_is_folded() {
    let catalog: CatalogSnapshot = serde_json::from_str(
        r#"{"user_id":1,"categories":[],"accounts":[],"category_rules":[],"account_rules":[]}"#,
    )
    .unwrap();
    let row = "2026-01-02 03:04:05,FixtureDuplicate,Item,支出,12.34,DuplicatedRef,MerchantRef\n";
    let input = format!(
        "支付宝交易记录明细查询\n交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n{row}{row}"
    );
    let mut review = ReviewBreakdown {
        source_cohort: Some(
            SourceCohortAudit::from_json(&synthetic_cohort_selector(&[(1, "DuplicatedRef")]))
                .unwrap(),
        ),
        ..Default::default()
    };
    let report = replay_corpus(
        catalog.into_stage2_rows(),
        None,
        [("duplicate.csv".into(), input.into_bytes())],
        Some(&mut review),
        false,
        false,
    );
    assert_eq!(report.files[0].parsed, 2);
    assert_eq!(report.files[0].retained, 1);
    let result = review.into_json();
    let cohort = &result["source_cohort"];
    assert_eq!(cohort["requested"], 1);
    assert_eq!(cohort["ambiguous"], 1);
    assert_eq!(cohort["missing"], 0);
    assert_eq!(cohort["individually_matched"], 0);
    assert_eq!(cohort["primary_kept"], 0);
    assert_eq!(cohort["folded_or_unavailable"], 0);
    assert_eq!(
        cohort["stage2_direction_transitions"],
        serde_json::json!({})
    );
    assert!(cohort.get("shadow").is_none());
}

#[test]
fn private_cohort_shadow_detects_equal_priority_same_category_winner_outside() {
    use serde_json::json;

    let catalog: CatalogSnapshot = serde_json::from_value(json!({
        "user_id": 1,
        "categories": [
            {"id": 810001, "name": "FixtureIncome", "type": "income", "active": true, "display_order": 0},
            {"id": 810002, "name": "FixtureExpense", "type": "expense", "active": true, "display_order": 0}
        ],
        "category_rules": [
            {"id": 820001, "category_id": 810001, "expression": "OR={FixtureTargetA,FixtureTargetB}", "enabled": true, "priority": 1},
            {"id": 820002, "category_id": 810002, "expression": "OR={FixtureNeighbor}", "enabled": true, "priority": 1},
            {"id": 820003, "category_id": 810002, "expression": "OR={FixtureNeighbor}", "enabled": true, "priority": 1}
        ],
        "accounts": [],
        "account_rules": []
    })).unwrap();
    let baseline = catalog.into_stage2_rows();
    let mut trial = baseline.clone();
    trial.category_rules[0].rule_expression = json!("OR={FixtureOther}");
    trial.category_rules[1].rule_expression = json!("OR={FixtureOther}");
    trial.category_rules.push(ImportStage2CategoryRuleRecord {
        id: 820004,
        category_id: 810002,
        priority: 1,
        rule_expression: json!("OR={FixtureTargetA,FixtureTargetB}"),
    });
    let header = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易状态,交易订单号,商家订单号\n",
    );
    let inside_and_refund = concat!(
        "2041-02-01 10:00:00,FixtureTargetA,Item,支出,10.01,交易成功,FixtureRefA,\n",
        "2041-02-02 10:00:00,FixtureTargetB,Item,支出,10.02,交易成功,FixtureRefB,\n",
        "2041-02-03 10:00:00,FixtureTarget,Refund,退款,10.03,退款成功,FixtureRefund,\n",
    );
    let neighbor = "2041-02-04 10:00:00,FixtureNeighbor,Item,支出,10.04,交易成功,FixtureRefC,\n";
    let inputs = [
        (
            "fixture-first.csv".into(),
            format!("{header}{inside_and_refund}{neighbor}").into_bytes(),
        ),
        (
            "fixture-folded.csv".into(),
            format!("{header}{neighbor}").into_bytes(),
        ),
    ];
    let mut default_review = ReviewBreakdown::default();
    let ordinary = replay_corpus(
        baseline.clone(),
        Some(trial.clone()),
        inputs.clone(),
        Some(&mut default_review),
        false,
        false,
    );
    let entries = [(1, "FixtureRefA"), (1, "FixtureRefB"), (2, "FixtureRefC")];
    let mut review = ReviewBreakdown {
        source_cohort: Some(
            SourceCohortAudit::from_json(&synthetic_cohort_selector(&entries)).unwrap(),
        ),
        ..Default::default()
    };
    let opted_in = replay_corpus(
        baseline.clone(),
        Some(trial.clone()),
        inputs,
        Some(&mut review),
        false,
        false,
    );
    assert_eq!(
        serde_json::to_value(opted_in).unwrap(),
        serde_json::to_value(ordinary).unwrap()
    );
    let mut private = review.into_json();
    let cohort = private
        .as_object_mut()
        .unwrap()
        .remove("source_cohort")
        .unwrap();
    assert_eq!(private, default_review.into_json());
    assert_eq!(cohort["primary_kept"], 2);
    assert_eq!(cohort["folded_or_unavailable"], 1);
    assert_eq!(
        cohort["shadow"]["baseline_direction_transitions"],
        json!({"2->3":2})
    );
    // The surviving neighbor is outside, even though its folded copy was requested.
    // Exact equality also protects the count-only format.
    assert_eq!(
        cohort["shadow"]["changes"],
        json!({
            "inside": {
                "compared_rows": 2, "changed_rows": 2, "category_id_changed": 2,
                "category_rule_winner_changed": 2, "direction_changed": 2,
                "source_account_id_changed": 0, "destination_account_id_changed": 0,
                "category_conflict_changed": 0, "source_account_conflict_changed": 0,
                "destination_account_conflict_changed": 0, "trial_winner_is_new_rule": 2
            },
            "outside": {
                "compared_rows": 2, "changed_rows": 1, "category_id_changed": 0,
                "category_rule_winner_changed": 1, "direction_changed": 0,
                "source_account_id_changed": 0, "destination_account_id_changed": 0,
                "category_conflict_changed": 0, "source_account_conflict_changed": 0,
                "destination_account_conflict_changed": 0, "trial_winner_is_new_rule": 0
            }
        })
    );

    // The same rule-hit text on an explicitly owned preview category is protected.
    // Such manual rows cannot be constructed from a statement alone.
    let manual = ImportPreviewDraft {
        preview_type: "支出".into(),
        category_id: Some(810002),
        preview_description: "FixtureTargetA".into(),
        preview_matching_feedback: json!({"annotation":{"manual_fields":{"category_id":true}}}),
        ..Default::default()
    };
    let before = project_stage2(
        &ImportStage2ContextSnapshot::from_rows(baseline),
        vec![manual.clone()],
    );
    let after = project_stage2(&ImportStage2ContextSnapshot::from_rows(trial), vec![manual]);
    let mut changes = ShadowSubsetChanges::default();
    changes.record(&before[0], &after[0], &BTreeSet::from([820004]));
    assert_eq!(before[0].category_id, Some(810002));
    assert_eq!(category_rule_id(&after[0]), None);
    assert_eq!(
        (changes.changed_rows, changes.trial_winner_is_new_rule),
        (0, 0)
    );
}

#[test]
fn shadow_subset_counts_both_legs_and_changed_conflict_candidates() {
    use serde_json::json;

    let before = ImportPreviewDraft {
        preview_type: "转账".into(),
        preview_source_account_id: Some(830001),
        preview_destination_account_id: Some(830002),
        ..Default::default()
    };
    let after = ImportPreviewDraft {
        preview_source_account_id: Some(830002),
        preview_destination_account_id: Some(830001),
        ..before.clone()
    };
    let mut counts = ShadowSubsetChanges::default();
    let no_new_rules = BTreeSet::new();
    counts.record(&before, &after, &no_new_rules);
    // A leg gaining or losing an ID must count even when the other is stable.
    let missing = ImportPreviewDraft {
        preview_destination_account_id: None,
        ..after.clone()
    };
    counts.record(&after, &missing, &no_new_rules);
    counts.record(&missing, &after, &no_new_rules);

    let conflicting = ImportPreviewDraft {
        preview_matching_feedback: json!({"classification_policy":{
            "category":{"status":"abstained","code":"category_rule_conflict","candidate_ids":[820005,820006]},
            "source_account":{"status":"abstained","code":"account_rule_conflict","candidate_ids":[840001,840002]},
            "destination_account":{"status":"abstained","code":"account_rule_conflict","candidate_ids":[840003,840004]}
        }}),
        ..Default::default()
    };
    let mut revised = conflicting.clone();
    let policy = &mut revised.preview_matching_feedback["classification_policy"];
    policy["category"]["candidate_ids"] = json!([820005, 820007]);
    policy["source_account"]["candidate_ids"] = json!([840001, 840005]);
    policy["destination_account"] = Value::Null;
    counts.record(&conflicting, &revised, &no_new_rules);

    let mut reordered = conflicting.clone();
    let issue = &mut reordered.preview_matching_feedback["classification_policy"]["category"];
    issue["candidate_ids"] = json!([820006, 820005]);
    issue["reason"] = json!("synthetic-display-only");
    counts.record(&conflicting, &reordered, &no_new_rules);
    assert_eq!(
        serde_json::to_value(counts).unwrap(),
        json!({
            "compared_rows": 5, "changed_rows": 4, "category_id_changed": 0,
            "category_rule_winner_changed": 0, "direction_changed": 0,
            "source_account_id_changed": 1, "destination_account_id_changed": 3,
            "category_conflict_changed": 1, "source_account_conflict_changed": 1,
            "destination_account_conflict_changed": 1, "trial_winner_is_new_rule": 0
        })
    );
}

#[test]
fn statement_rule_replay_counts_unique_conflicting_and_builtin_outcomes() {
    let catalog: CatalogSnapshot = serde_json::from_str(r#"{
        "user_id": 1,
        "categories": [
            {"id":1,"name":"Unique","type":"income","active":true,"display_order":0},
            {"id":2,"name":"Other","type":"expense","active":true,"display_order":0},
            {"id":3,"name":"公交地铁","type":"expense","path":"交通出行/公交地铁","active":true,"display_order":0},
            {"id":4,"name":"Inactive","type":"expense","active":false,"display_order":0}
        ],
        "accounts": [
            {"id":1,"name":"First","active":true},
            {"id":2,"name":"Second","active":true},
            {"id":3,"name":"Inactive","active":false}
        ],
        "category_rules": [
            {"id":1,"category_id":1,"expression":"OR={FixtureUnique}","enabled":true,"priority":1},
            {"id":2,"category_id":1,"expression":"OR={FixtureAmbiguous}","enabled":true,"priority":1},
            {"id":3,"category_id":2,"expression":"OR={FixtureAmbiguous}","enabled":true,"priority":1},
            {"id":4,"category_id":4,"expression":"OR={FixtureUnique}","enabled":true,"priority":0},
            {"id":5,"category_id":null,"expression":"OR={FixtureUnique}","enabled":true,"priority":0}
        ],
        "account_rules": [
            {"id":1,"account_id":1,"expression":{"expression":"OR={FixtureUnique,FixtureAmbiguous}"},"enabled":true,"priority":1},
            {"id":2,"account_id":2,"expression":"OR={FixtureAmbiguous}","enabled":true,"priority":1},
            {"id":3,"account_id":3,"expression":"OR={FixtureUnique}","enabled":true,"priority":0},
            {"id":4,"account_id":null,"expression":"OR={FixtureUnique}","enabled":true,"priority":0}
        ]
    }"#).unwrap();
    let header = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n",
    );
    let unique = "2026-01-02 03:04:05,FixtureUnique,Item,支出,12.34,T1,M1\n";
    let second = concat!(
        "2026-01-03 03:04:05,FixtureAmbiguous,Item,支出,23.45,T2,M2\n",
        "2026-01-04 03:04:05,乘车码,Item,支出,34.56,T3,M3\n",
        "2026-01-05 03:04:05,FixtureUnmatched,Item,支出,45.67,T4,M4\n",
    );
    let baseline = catalog.into_stage2_rows();
    let mut shadow = baseline.clone();
    shadow.account_rules.push(AccountRuleCandidate {
        rule_id: 9,
        account_id: 1,
        rule_expression: "OR={FixtureUnmatched}".into(),
        regex_enabled: false,
        enabled: true,
        priority: 120,
    });
    let inputs = [
        ("a.csv".into(), format!("{header}{unique}").into_bytes()),
        (
            "b.csv".into(),
            format!("{header}{unique}{second}").into_bytes(),
        ),
        ("c.csv".into(), b"unknown".to_vec()),
    ];
    let ordinary = replay_corpus(
        baseline.clone(),
        Some(shadow.clone()),
        inputs.clone(),
        None,
        false,
        true,
    );
    let selector =
        synthetic_cohort_selector(&[(1, "T1"), (2, "T1"), (2, "T2"), (2, "T4"), (3, "T4")]);
    let mut review = ReviewBreakdown {
        source_cohort: Some(SourceCohortAudit::from_json(&selector).unwrap()),
        ..Default::default()
    };
    let mut report = replay_corpus(
        baseline,
        Some(shadow),
        inputs,
        Some(&mut review),
        false,
        true,
    );
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        serde_json::to_value(ordinary).unwrap()
    );
    assert_eq!(review.direction_rules.get(&(1, 3, 2)), Some(&1));
    assert_eq!(
        review
            .category_gaps
            .values()
            .map(CategoryGapCounts::total)
            .sum::<usize>(),
        2
    );
    assert_eq!(review.source_account_gaps.values().sum::<usize>(), 3);
    // Exact full object is also a leakage contract: no reference, digest, ordinal,
    // raw field, rule identity, or path can be appended to the cohort output.
    assert_eq!(
        review.into_json()["source_cohort"],
        serde_json::json!({
            "requested":5,"individually_matched":4,"ambiguous":0,"missing":1,
            "primary_kept":3,"folded_or_unavailable":1,
            "before_stage2_types":{"2":0,"3":3,"4":0,"5":0,"unknown":0},
            "after_stage2_types":{"2":1,"3":2,"4":0,"5":0,"unknown":0},
            "stage2_direction_transitions":{"3->2":1,"3->3":2},
            "after_stage2_categories":{"matched":1,"conflict":1,"unclassified":1},
            "shadow":{
                "after_stage2_types":{"2":1,"3":2,"4":0,"5":0,"unknown":0},
                "baseline_direction_transitions":{"2->2":1,"3->3":2},
                "after_stage2_categories":{"matched":1,"conflict":1,"unclassified":1},
                "changes":{
                    "inside":{
                        "compared_rows":3,"changed_rows":1,"category_id_changed":0,
                        "category_rule_winner_changed":0,"direction_changed":0,
                        "source_account_id_changed":1,"destination_account_id_changed":0,
                        "category_conflict_changed":0,"source_account_conflict_changed":0,
                        "destination_account_conflict_changed":0,"trial_winner_is_new_rule":0
                    },
                    "outside":{
                        "compared_rows":1,"changed_rows":0,"category_id_changed":0,
                        "category_rule_winner_changed":0,"direction_changed":0,
                        "source_account_id_changed":0,"destination_account_id_changed":0,
                        "category_conflict_changed":0,"source_account_conflict_changed":0,
                        "destination_account_conflict_changed":0,"trial_winner_is_new_rule":0
                    }
                }
            }
        })
    );
    let details = report.shadow_files.take().unwrap();
    assert_eq!(
        details
            .iter()
            .map(|file| (file.ordinal, file.compared_rows))
            .collect::<Vec<_>>(),
        [(1, 1), (2, 3), (3, 0)]
    );
    assert_eq!(
        details
            .iter()
            .map(|file| file.complete_accounts_gained)
            .collect::<Vec<_>>(),
        [0, 1, 0]
    );
    assert_eq!(details[1].outcomes.newly_assigned_source_account, 1);
    assert_eq!(details[0].same_category_different_rule, 0);
    assert_eq!(
        serde_json::to_value(report).unwrap(),
        serde_json::json!({
            "files": [
                {"ordinal":1,"parser_id":"alipay","parser_status":"matched","parsed":1,"retained":1,
                 "category_ruled":1,"category_builtin":0,"category_conflict":0,"category_unresolved":0,
                 "account_assigned":1,"account_conflict":0,"account_unresolved":0,"transaction_type_changed":1},
                {"ordinal":2,"parser_id":"alipay","parser_status":"matched","parsed":4,"retained":3,
                 "category_ruled":0,"category_builtin":1,"category_conflict":1,"category_unresolved":1,
                 "account_assigned":0,"account_conflict":1,"account_unresolved":2,"transaction_type_changed":0},
                {"ordinal":3,"parser_id":null,"parser_status":"no_match","parsed":0,"retained":0,
                 "category_ruled":0,"category_builtin":0,"category_conflict":0,"category_unresolved":0,
                 "account_assigned":0,"account_conflict":0,"account_unresolved":0,"transaction_type_changed":0}
            ],
            "dedup_by_type":{"exact":{"groups":1,"removed":1}},
            "removed_total":1,
            "direction_changes":{"3->2":1},
            "shadow":{"newly_categorized":0,"changed_existing_category":0,"newly_assigned_source_account":1,
                      "changed_existing_account":0,"new_category_conflicts":0,"new_account_conflicts":0,
                      "changed_transaction_type":0}
        })
    );
}
