use super::{
    configure_new_category_row_review, project_stage2, replay_corpus, CatalogSnapshot,
    ImportPreviewDraft, ImportStage2ContextRows, ImportStage2ContextSnapshot, ReviewBreakdown,
    ShadowAccountTransitions, MAX_NEW_CATEGORY_REVIEW_ROWS,
};
use serde_json::{json, Value};

const CATEGORY_A: i64 = 8_201_101;
const CATEGORY_B: i64 = 8_201_102;
const CATEGORY_WEAKER: i64 = 8_201_103;
const FALLBACK_INVESTMENT: i64 = 8_201_104;
const FALLBACK_TRANSPORT: i64 = 8_201_105;
const RULE_A: i64 = 8_202_101;
const RULE_B: i64 = 8_202_102;
const RULE_SAME_TARGET: i64 = 8_202_103;
const RULE_WEAKER: i64 = 8_202_104;
const RULE_NONMATCHING: i64 = 8_202_105;
const STRONG: i32 = -4;
const AMBIGUOUS: &str = "SyntheticAmbiguousWitness";
const SAME_TARGET: &str = "SyntheticSameTargetWitness";
const STRONGER: &str = "SyntheticStrongerWitness";

fn catalog(reverse_rules: bool) -> ImportStage2ContextRows {
    let rule = |id, target, priority, expression: &str| {
        json!({
            "id": id, "category_id": target, "expression": expression,
            "priority": priority, "enabled": true,
        })
    };
    let mut rules = vec![
        rule(
            RULE_SAME_TARGET,
            CATEGORY_A,
            STRONG,
            "OR={SyntheticAmbiguousWitness,SyntheticSameTargetWitness}",
        ),
        rule(
            RULE_WEAKER,
            CATEGORY_WEAKER,
            10,
            "OR={SyntheticAmbiguousWitness,SyntheticStrongerWitness}",
        ),
        rule(RULE_B, CATEGORY_B, STRONG, "OR={SyntheticAmbiguousWitness}"),
        rule(
            RULE_NONMATCHING,
            CATEGORY_WEAKER,
            i32::MIN,
            "OR={SyntheticNeverMatches}",
        ),
        rule(
            RULE_A,
            CATEGORY_A,
            STRONG,
            "OR={SyntheticAmbiguousWitness,SyntheticSameTargetWitness,SyntheticStrongerWitness}",
        ),
    ];
    if reverse_rules {
        rules.reverse();
    }
    let snapshot: CatalogSnapshot = serde_json::from_value(json!({
        "user_id": 1,
        "categories": [
            {"id": CATEGORY_A, "name": "SyntheticPrivateCategoryA", "type": "expense", "active": true, "display_order": 0},
            {"id": CATEGORY_B, "name": "SyntheticPrivateCategoryB", "type": "expense", "active": true, "display_order": 0},
            {"id": CATEGORY_WEAKER, "name": "SyntheticPrivateCategoryWeak", "type": "expense", "active": true, "display_order": 0},
            {"id": FALLBACK_TRANSPORT, "name": "公交地铁", "path": "交通出行/公交地铁", "type": "expense", "active": true, "display_order": 0},
            {"id": FALLBACK_INVESTMENT, "name": "投资支出", "path": "金融保险/投资支出", "type": "expense", "active": true, "display_order": 0},
        ],
        "accounts": [],
        "category_rules": rules,
        "account_rules": [],
    }))
    .unwrap();
    snapshot.into_stage2_rows()
}

fn expense(description: &str) -> ImportPreviewDraft {
    ImportPreviewDraft {
        preview_type: "支出".into(),
        preview_description: description.into(),
        preview_amount_cents: 1234,
        ..Default::default()
    }
}

fn statement() -> (String, Vec<u8>) {
    statement_with(&[AMBIGUOUS, AMBIGUOUS, SAME_TARGET, STRONGER])
}

fn statement_with(descriptions: &[&str]) -> (String, Vec<u8>) {
    let mut csv = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n",
    )
    .to_owned();
    for (index, description) in descriptions.iter().enumerate() {
        let day = index + 1;
        csv.push_str(&format!(
            "2026-01-{day:02} 03:04:05,{description},SyntheticPrivateItem,支出,12.34,MOCK-{day},\n"
        ));
    }
    ("synthetic-private-source-name.csv".into(), csv.into_bytes())
}

#[test]
fn private_rule_conflicts_use_the_production_winning_band_in_either_order() {
    for reverse_rules in [false, true] {
        let rows = catalog(reverse_rules);
        let context = ImportStage2ContextSnapshot::from_rows(rows.clone());
        let projected = project_stage2(
            &context,
            [AMBIGUOUS, SAME_TARGET, STRONGER]
                .into_iter()
                .map(expense)
                .collect(),
        );
        assert!(projected[0].category_id.is_none());
        let conflict = &projected[0].preview_matching_feedback["classification_policy"]["category"];
        assert_eq!(conflict["status"], "abstained");
        assert_eq!(conflict["code"], "category_rule_conflict");
        assert_eq!(
            conflict["candidate_ids"],
            json!([RULE_A, RULE_B, RULE_SAME_TARGET])
        );
        for draft in &projected[1..] {
            assert_eq!(draft.category_id, Some(CATEGORY_A));
            assert_eq!(
                draft.preview_matching_feedback["category_rule"]["rule_id"],
                RULE_A
            );
            assert_eq!(
                draft.preview_matching_feedback["category_rule"]["priority"],
                STRONG
            );
        }

        let default = replay_corpus(rows.clone(), None, [statement()], None, false, false);
        let mut review = ReviewBreakdown::default();
        let observed = replay_corpus(rows, None, [statement()], Some(&mut review), false, false);
        let default = serde_json::to_value(default).unwrap();
        assert_eq!(default, serde_json::to_value(observed).unwrap());
        assert_eq!(default["files"][0]["category_conflict"], 2);
        assert_eq!(default["files"][0]["category_ruled"], 2);
        assert_eq!(
            review.into_json()["category_conflicts"],
            json!([{
                "kind": "category_rule_conflict", "candidate_category_ids": [CATEGORY_A, CATEGORY_B],
                "count": 2, "rule_evidence": [{
                    "rule_ids": [RULE_A, RULE_B, RULE_SAME_TARGET], "priority": STRONG, "count": 2,
                }],
            }]),
        );
        let redacted = default.to_string();
        assert!(default.get("category_conflicts").is_none());
        for id in [
            CATEGORY_A,
            CATEGORY_B,
            RULE_A,
            RULE_B,
            RULE_SAME_TARGET,
            RULE_WEAKER,
        ] {
            assert!(!redacted.contains(&id.to_string()));
        }
        for text in [
            AMBIGUOUS,
            "SyntheticPrivateItem",
            "SyntheticPrivateCategoryA",
            "synthetic-private-source-name.csv",
        ] {
            assert!(!redacted.contains(text));
        }
    }
}

#[test]
fn private_fallback_conflicts_keep_category_ids_separate_from_rule_ids() {
    let context = ImportStage2ContextSnapshot::from_rows(catalog(false));
    let mut drafts = project_stage2(&context, vec![expense("基金定投 乘车码")]);
    let draft = drafts.pop().unwrap();
    assert!(draft.category_id.is_none());
    let conflict = &draft.preview_matching_feedback["classification_policy"]["category"];
    assert_eq!(conflict["status"], "abstained");
    assert_eq!(conflict["code"], "category_fallback_conflict");
    assert_eq!(
        conflict["candidate_ids"],
        json!([FALLBACK_INVESTMENT, FALLBACK_TRANSPORT])
    );

    let mut review = ReviewBreakdown::default();
    review.record_category_conflict(&draft, &context);
    assert_eq!(
        review.into_json()["category_conflicts"],
        json!([{
            "kind": "category_fallback_conflict",
            "candidate_category_ids": [FALLBACK_INVESTMENT, FALLBACK_TRANSPORT],
            "count": 1, "rule_evidence": [],
        }]),
    );
}

fn draft_with_policy(policy: Value) -> ImportPreviewDraft {
    ImportPreviewDraft {
        preview_matching_feedback: json!({"classification_policy": {"category": policy}}),
        ..expense("SyntheticUnverifiableEvidence")
    }
}

#[test]
fn known_conflicts_with_unprovable_details_are_counted_without_guesses() {
    let context = ImportStage2ContextSnapshot::from_rows(catalog(false));
    let mut review = ReviewBreakdown::default();
    let unprovable = [
        json!({"code": "category_rule_conflict", "candidate_ids": [RULE_A, RULE_B]}),
        json!({"status": "abstained", "code": "category_rule_conflict"}),
        json!({"status": "abstained", "code": "category_rule_conflict", "candidate_ids": [RULE_A, "bogus"]}),
        json!({"status": "abstained", "code": "category_rule_conflict", "candidate_ids": [RULE_A, CATEGORY_B]}),
        json!({"status": "abstained", "code": "category_rule_conflict", "candidate_ids": [RULE_A, RULE_SAME_TARGET]}),
        json!({"status": "abstained", "code": "category_rule_conflict", "candidate_ids": [RULE_A, RULE_WEAKER]}),
        json!({"status": "abstained", "code": "category_fallback_conflict", "candidate_ids": []}),
        json!({"status": "abstained", "code": "category_fallback_conflict", "candidate_ids": [FALLBACK_INVESTMENT, RULE_B]}),
    ];
    let expected_count = unprovable.len();
    for policy in unprovable.into_iter().chain([
        Value::Null,
        json!({"status": "abstained", "code": "account_rule_conflict", "candidate_ids": [RULE_A, RULE_B]}),
    ]) {
        review.record_category_conflict(&draft_with_policy(policy), &context);
    }
    // A duplicate ID is not an authoritative mapping, even if the snapshot
    // builder can compile the rule by choosing one copy for its lookup map.
    for duplicate_rule in [false, true] {
        let mut rows = catalog(false);
        if duplicate_rule {
            let mut duplicate = rows
                .category_rules
                .iter()
                .find(|rule| rule.id == RULE_A)
                .unwrap()
                .clone();
            duplicate.category_id = CATEGORY_B;
            rows.category_rules.push(duplicate);
        } else {
            let mut duplicate = rows
                .categories
                .iter()
                .find(|category| category.id == CATEGORY_A)
                .unwrap()
                .clone();
            duplicate.category_type = Some("income".into());
            rows.categories.push(duplicate);
        }
        let context = ImportStage2ContextSnapshot::from_rows(rows);
        let draft = draft_with_policy(json!({
            "status": "abstained", "code": "category_rule_conflict",
            "candidate_ids": [RULE_A, RULE_B],
        }));
        review.record_category_conflict(&draft, &context);
    }
    assert_eq!(
        review.into_json()["category_conflicts"],
        json!([{
            "kind": "unknown", "candidate_category_ids": null,
            "count": expected_count + 2, "rule_evidence": [],
        }]),
    );
}

const SHADOW_ONLY_RULE: i64 = 8_202_106;
const DUPLICATE_RULE: i64 = 8_202_107;
const SHADOW_FALLBACK_RULE: i64 = 8_202_108;
const SHADOW_LABELS: [&str; 7] = [
    "SyntheticShadowOriginal",
    "SyntheticShadowUnassigned",
    "SyntheticShadowOutside",
    "SyntheticShadowStill",
    "SyntheticShadowNotInBaselineGroup",
    "SyntheticShadowUnknownBaseline",
    "基金定投 乘车码",
];

fn transition_catalog(shadow: bool) -> ImportStage2ContextRows {
    let mut rows = catalog(false);
    let rule =
        |id, category_id, labels: &[&str]| bill_analyser_db::ImportStage2CategoryRuleRecord {
            id,
            category_id,
            priority: STRONG,
            rule_expression: json!(format!("OR={{{}}}", labels.join(","))),
        };
    rows.category_rules = if shadow {
        vec![
            // Reuse baseline IDs with different targets on purpose, and give
            // continuing conflicts an ID that exists only in the shadow snapshot.
            rule(RULE_A, CATEGORY_WEAKER, &[SHADOW_LABELS[2]]),
            rule(
                RULE_B,
                CATEGORY_A,
                &[
                    SHADOW_LABELS[0],
                    SHADOW_LABELS[3],
                    SHADOW_LABELS[4],
                    SHADOW_LABELS[5],
                ],
            ),
            rule(
                SHADOW_ONLY_RULE,
                CATEGORY_B,
                &[SHADOW_LABELS[3], SHADOW_LABELS[4]],
            ),
            rule(
                SHADOW_FALLBACK_RULE,
                FALLBACK_TRANSPORT,
                &[SHADOW_LABELS[6]],
            ),
        ]
    } else {
        vec![
            rule(RULE_A, CATEGORY_A, &SHADOW_LABELS[..5]),
            rule(RULE_B, CATEGORY_B, &SHADOW_LABELS[..4]),
            rule(DUPLICATE_RULE, CATEGORY_A, &[SHADOW_LABELS[5]]),
            rule(DUPLICATE_RULE, CATEGORY_B, &[SHADOW_LABELS[5]]),
        ]
    };
    rows
}

fn conflict_group<'a>(review: &'a Value, kind: &str) -> &'a Value {
    review["category_conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["kind"] == kind)
        .expect("fixture conflict group exists")
}

fn assert_transition_totals(group: &Value) {
    let transition = &group["shadow_transition"];
    let sum = [
        "still_conflicted",
        "assigned_to_original_candidate",
        "assigned_outside_original_candidates",
        "unclassified",
        "indeterminate",
    ]
    .iter()
    .map(|&kind| transition[kind].as_u64().unwrap())
    .sum::<u64>();
    assert_eq!(sum, group["count"].as_u64().unwrap());
    let target_sum = transition["original_target_counts"]
        .as_object()
        .unwrap()
        .values()
        .map(|count| count.as_u64().unwrap())
        .sum::<u64>();
    assert_eq!(
        target_sum,
        transition["assigned_to_original_candidate"]
            .as_u64()
            .unwrap()
    );
}

#[test]
fn private_shadow_transitions_keep_the_original_conflict_denominator() {
    let baseline = transition_catalog(false);
    let shadow = transition_catalog(true);
    let mut review = ReviewBreakdown::default();
    let report = replay_corpus(
        baseline.clone(),
        Some(shadow.clone()),
        [statement_with(&SHADOW_LABELS)],
        Some(&mut review),
        false,
        false,
    );
    let mut without_shadow_review = ReviewBreakdown::default();
    let _ = replay_corpus(
        baseline.clone(),
        None,
        [statement_with(&SHADOW_LABELS)],
        Some(&mut without_shadow_review),
        false,
        false,
    );
    let redacted_without_review = replay_corpus(
        baseline,
        Some(shadow),
        [statement_with(&SHADOW_LABELS)],
        None,
        false,
        false,
    );
    let report = serde_json::to_value(report).unwrap();
    assert_eq!(
        report,
        serde_json::to_value(redacted_without_review).unwrap()
    );
    assert_eq!(report["files"][0]["category_conflict"], 6);
    // This newly introduced shadow conflict was not a baseline conflict member.
    assert_eq!(report["shadow"]["new_category_conflicts"], 1);
    assert!(report.get("category_conflicts").is_none());
    for id in [
        CATEGORY_A,
        CATEGORY_B,
        CATEGORY_WEAKER,
        RULE_A,
        RULE_B,
        SHADOW_ONLY_RULE,
        DUPLICATE_RULE,
    ] {
        assert!(!report.to_string().contains(&id.to_string()));
    }

    let private = review.into_json();
    let without_shadow = without_shadow_review.into_json();
    let mut stripped = private.clone();
    assert!(stripped
        .as_object_mut()
        .unwrap()
        .remove("shadow_account_transitions")
        .is_some());
    for group in stripped["category_conflicts"].as_array_mut().unwrap() {
        group
            .as_object_mut()
            .unwrap()
            .remove("shadow_transition")
            .unwrap();
    }
    assert_eq!(stripped, without_shadow);
    let known = conflict_group(&private, "category_rule_conflict");
    assert_eq!(
        known["candidate_category_ids"],
        json!([CATEGORY_A, CATEGORY_B])
    );
    assert_eq!(
        known["rule_evidence"],
        json!([{"rule_ids": [RULE_A, RULE_B], "priority": STRONG, "count": 4}])
    );
    assert_eq!(known["count"], 4);
    assert_eq!(
        known["shadow_transition"],
        json!({
            "still_conflicted": 1,
            "assigned_to_original_candidate": 1,
            "assigned_outside_original_candidates": 1,
            "unclassified": 1,
            "indeterminate": 0,
            "original_target_counts": { (CATEGORY_A.to_string()): 1 },
        })
    );
    let unknown = conflict_group(&private, "unknown");
    assert!(unknown["candidate_category_ids"].is_null());
    assert_eq!(unknown["count"], 1);
    assert_eq!(unknown["shadow_transition"]["indeterminate"], 1);
    let fallback = conflict_group(&private, "category_fallback_conflict");
    assert_eq!(
        fallback["candidate_category_ids"],
        json!([FALLBACK_INVESTMENT, FALLBACK_TRANSPORT])
    );
    assert_eq!(fallback["count"], 1);
    assert_eq!(
        fallback["shadow_transition"]["original_target_counts"],
        json!({ (FALLBACK_TRANSPORT.to_string()): 1 })
    );
    assert_transition_totals(known);
    assert_transition_totals(unknown);
    assert_transition_totals(fallback);
}

#[test]
fn private_shadow_transitions_refuse_inconsistent_trial_feedback() {
    let original_context = ImportStage2ContextSnapshot::from_rows(transition_catalog(false));
    let mut trial_rows = transition_catalog(true);
    trial_rows.category_rules.retain(|rule| rule.id != RULE_A);
    let trial_context = ImportStage2ContextSnapshot::from_rows(trial_rows);
    let original = project_stage2(&original_context, vec![expense(SHADOW_LABELS[3])]).remove(0);
    let mut status_conflicts_with_assignment =
        project_stage2(&trial_context, vec![expense(SHADOW_LABELS[3])]).remove(0);
    assert_eq!(
        status_conflicts_with_assignment.preview_matching_feedback["classification_policy"]
            ["category"]["code"],
        "category_rule_conflict"
    );
    status_conflicts_with_assignment.category_id = Some(CATEGORY_A);

    let mut inactive_assignment =
        project_stage2(&trial_context, vec![expense(SHADOW_LABELS[0])]).remove(0);
    assert_eq!(inactive_assignment.category_id, Some(CATEGORY_A));
    inactive_assignment.category_id = Some(i64::MAX);

    let mut unproven_conflict =
        project_stage2(&trial_context, vec![expense(SHADOW_LABELS[3])]).remove(0);
    unproven_conflict.preview_matching_feedback["classification_policy"]["category"]
        ["candidate_ids"] = json!([RULE_A, RULE_B]); // These are valid in the baseline, not a proof of this trial's conflict.
    let mut review = ReviewBreakdown::default();
    for trial in [
        status_conflicts_with_assignment,
        inactive_assignment,
        unproven_conflict,
    ] {
        review.record_category_conflict_transition(
            &original,
            &trial,
            &original_context,
            &trial_context,
        );
    }
    let private = review.into_json();
    let group = conflict_group(&private, "category_rule_conflict");
    assert_eq!(group["count"], 3);
    assert_eq!(group["shadow_transition"]["indeterminate"], 3);
    assert_transition_totals(group);
}

#[test]
fn private_shadow_account_roles_compare_each_row_even_when_assignments_cancel_in_aggregate() {
    const A: i64 = 8_203_101;
    const B: i64 = 8_203_102;
    const C: i64 = 8_203_103;
    let row = |source, destination| ImportPreviewDraft {
        preview_source_account_id: source,
        preview_destination_account_id: destination,
        // A non-transfer can already be ready with only its source assigned.
        ..expense("Synthetic account witness")
    };
    let pairs = [
        (row(Some(A), None), row(Some(A), Some(B))),
        (row(Some(A), Some(B)), row(Some(B), Some(A))),
        (row(Some(B), Some(A)), row(Some(A), Some(B))),
        (row(Some(A), Some(C)), row(Some(A), Some(C))),
        (row(Some(C), Some(A)), row(None, None)),
        (row(None, None), row(Some(A), None)),
        (row(None, None), row(None, None)),
    ];
    let active = [A, B, C].into_iter().collect();
    assert_eq!(
        super::account_readiness(&pairs[0].0, &active).reason(),
        "complete"
    );
    assert_eq!(
        super::account_readiness(&pairs[0].1, &active).reason(),
        "complete"
    );

    let mut transitions = ShadowAccountTransitions::default();
    for (original, trial) in &pairs {
        transitions.record(original, trial);
    }
    let result = serde_json::to_value(transitions).unwrap();
    assert_eq!(
        result,
        json!({
            "compared_rows": 7,
            "source": {"unchanged_absent":1, "new":1, "unchanged_assigned":2, "replaced":2, "lost":1},
            "destination": {"unchanged_absent":2, "new":1, "unchanged_assigned":1, "replaced":2, "lost":1},
        })
    );
    for role in ["source", "destination"] {
        let total: u64 = result[role]
            .as_object()
            .unwrap()
            .values()
            .map(|n| n.as_u64().unwrap())
            .sum();
        assert_eq!(total, result["compared_rows"].as_u64().unwrap());
    }
    for id in [A, B, C] {
        assert!(!result.to_string().contains(&id.to_string()));
    }
    assert!(!result.to_string().contains("Synthetic account witness"));
}

#[test]
fn private_shadow_account_summary_distinguishes_absent_shadow_and_zero_compared_rows() {
    let rows = catalog(false);
    let mut no_shadow = ReviewBreakdown::default();
    let _ = replay_corpus(rows.clone(), None, [], Some(&mut no_shadow), false, false);
    assert!(no_shadow
        .into_json()
        .get("shadow_account_transitions")
        .is_none());

    let mut empty_shadow = ReviewBreakdown::default();
    let with_review = replay_corpus(
        rows.clone(),
        Some(rows.clone()),
        [],
        Some(&mut empty_shadow),
        false,
        false,
    );
    let public = replay_corpus(rows.clone(), Some(rows), [], None, false, false);
    let with_review = serde_json::to_value(with_review).unwrap();
    assert_eq!(with_review, serde_json::to_value(public).unwrap());
    assert!(with_review.get("shadow_account_transitions").is_none());
    assert_eq!(
        with_review["shadow"],
        json!({
            "newly_categorized": 0, "changed_existing_category": 0, "newly_assigned_source_account": 0,
            "changed_existing_account": 0, "new_category_conflicts": 0, "new_account_conflicts": 0,
            "changed_transaction_type": 0,
        })
    );
    let bucket =
        json!({"unchanged_absent":0, "new":0, "unchanged_assigned":0, "replaced":0, "lost":0});
    assert_eq!(
        empty_shadow.into_json()["shadow_account_transitions"],
        json!({
            "compared_rows": 0, "source": bucket, "destination": bucket,
        })
    );
}

const LOCATOR_NEW: &str = "SyntheticLocatorNew";
const LOCATOR_REPLACED: &str = "SyntheticLocatorChangedCategory";
const LOCATOR_UNCHANGED: &str = "SyntheticLocatorUnchanged";
const LOCATOR_NEITHER: &str = "SyntheticLocatorUnclassified";

fn locator_catalog(shadow: bool) -> ImportStage2ContextRows {
    let mut rows = catalog(false);
    let rule = |id, category_id, token| bill_analyser_db::ImportStage2CategoryRuleRecord {
        id,
        category_id,
        priority: STRONG,
        rule_expression: json!(format!("OR={{{token}}}")),
    };
    rows.category_rules = vec![
        rule(
            RULE_A,
            if shadow { CATEGORY_B } else { CATEGORY_A },
            LOCATOR_REPLACED,
        ),
        rule(RULE_B, CATEGORY_A, LOCATOR_UNCHANGED),
    ];
    if shadow {
        rows.category_rules
            .push(rule(RULE_SAME_TARGET, CATEGORY_A, LOCATOR_NEW));
    }
    rows
}

fn locator_csv(name: &str, wechat: bool, lines: &[&str]) -> (String, Vec<u8>) {
    let preamble = if wechat {
        concat!(
            "微信支付账单明细\n",
            "交易时间,交易对方,商品,收/支,金额(元),交易单号,商户单号\n"
        )
    } else {
        concat!(
            "支付宝交易记录明细查询\n",
            "交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n"
        )
    };
    (
        name.to_owned(),
        format!("{preamble}{}\n", lines.join("\n")).into_bytes(),
    )
}

fn locator_files() -> [(String, Vec<u8>); 2] {
    let zero = format!("2040-02-01 11:00:00,SyntheticMerchant,{LOCATOR_NEW},支出,0.00,,");
    let duplicated = format!("2040-02-05 10:00:00,{LOCATOR_NEW},{LOCATOR_NEW},支出,18.60,,");
    let replaced = format!("2040-02-07 10:00:00,SyntheticMerchant,{LOCATOR_REPLACED},支出,20.00,,");
    let unchanged =
        format!("2040-02-03 09:00:00,SyntheticMerchant,{LOCATOR_UNCHANGED},支出,21.00,,");
    let new_a = format!("2040-02-11 08:00:00,SyntheticMerchant,{LOCATOR_NEW},支出,23.60,,");
    let new_b = format!("2040-02-02 08:00:00,SyntheticMerchant,{LOCATOR_NEW},支出,24.60,,");
    let neither = format!("2040-02-06 10:00:00,SyntheticMerchant,{LOCATOR_NEITHER},支出,22.00,,");
    [
        locator_csv(
            "synthetic-first.csv",
            false,
            &[&zero, &duplicated, &replaced, &unchanged, &new_a],
        ),
        locator_csv(
            "synthetic-second.csv",
            true,
            &[&zero, &neither, &duplicated, &new_b],
        ),
    ]
}

#[test]
fn private_new_category_rows_use_the_retained_primary_standard_coordinates() {
    let baseline = locator_catalog(false);
    let trial = locator_catalog(true);
    let mut enabled = Some(ReviewBreakdown::default());
    configure_new_category_row_review(&mut enabled, true, true).unwrap();
    let report = replay_corpus(
        baseline.clone(),
        Some(trial.clone()),
        locator_files(),
        enabled.as_mut(),
        false,
        true,
    );
    let mut private_without_rows = ReviewBreakdown::default();
    let control = replay_corpus(
        baseline.clone(),
        Some(trial.clone()),
        locator_files(),
        Some(&mut private_without_rows),
        false,
        true,
    );
    let public = replay_corpus(baseline, Some(trial), locator_files(), None, false, true);
    let serialized = serde_json::to_string(&report).unwrap();
    assert_eq!(serialized, serde_json::to_string(&control).unwrap());
    assert_eq!(serialized, serde_json::to_string(&public).unwrap());
    let redacted = serde_json::to_value(report).unwrap();
    assert!(redacted.get("new_category_rows").is_none());
    assert_eq!(redacted["files"][0]["parser_id"], "alipay");
    assert_eq!(redacted["files"][1]["parser_id"], "wechat");
    assert_eq!(redacted["files"][0]["parsed"], 4);
    assert_eq!(redacted["files"][1]["parsed"], 3);
    assert_eq!(
        redacted["dedup_by_type"]["exact"],
        json!({"groups":1, "removed":1})
    );
    assert_eq!(redacted["shadow"]["newly_categorized"], 3);
    assert_eq!(redacted["shadow"]["changed_existing_category"], 1);

    let mut private = enabled.unwrap().into_json();
    let list = private
        .as_object_mut()
        .unwrap()
        .remove("new_category_rows")
        .unwrap();
    assert_eq!(private, private_without_rows.into_json());
    // WeChat has the stronger exact priority: the matching observation in
    // file 1 was removed. Two zero rows consumed raw records, not StandardBill
    // ordinals. A chronological/retained-row/raw-hit index yields other values.
    assert_eq!(
        list,
        json!({
            "total_new": 3, "truncated": false, "rows": [
                {"file_ordinal":1, "standard_row_ordinal":4, "dedup_source_count":1},
                {"file_ordinal":2, "standard_row_ordinal":2, "dedup_source_count":2},
                {"file_ordinal":2, "standard_row_ordinal":3, "dedup_source_count":1},
            ],
        })
    );
}

#[test]
fn private_new_category_rows_fail_closed_without_both_inputs_and_distinguish_zero() {
    let mut absent = None;
    assert!(configure_new_category_row_review(&mut absent, true, true).is_err());
    assert!(absent.is_none());
    let mut without_shadow = Some(ReviewBreakdown::default());
    assert!(configure_new_category_row_review(&mut without_shadow, true, false).is_err());
    assert!(without_shadow
        .unwrap()
        .into_json()
        .get("new_category_rows")
        .is_none());
    let mut disabled = Some(ReviewBreakdown::default());
    configure_new_category_row_review(&mut disabled, false, true).unwrap();
    assert!(disabled
        .unwrap()
        .into_json()
        .get("new_category_rows")
        .is_none());

    let catalog = locator_catalog(false);
    let mut enabled = Some(ReviewBreakdown::default());
    configure_new_category_row_review(&mut enabled, true, true).unwrap();
    let same = replay_corpus(
        catalog.clone(),
        Some(catalog),
        locator_files(),
        enabled.as_mut(),
        false,
        false,
    );
    assert_eq!(
        serde_json::to_value(same).unwrap()["shadow"]["newly_categorized"],
        0
    );
    assert_eq!(
        enabled.unwrap().into_json()["new_category_rows"],
        json!({"total_new":0, "truncated":false, "rows":[]})
    );
}

#[test]
fn private_new_category_rows_cap_the_list_but_not_the_total() {
    assert_eq!(MAX_NEW_CATEGORY_REVIEW_ROWS, 100);
    for n in [
        MAX_NEW_CATEGORY_REVIEW_ROWS,
        MAX_NEW_CATEGORY_REVIEW_ROWS + 3,
    ] {
        let csv_rows = (0..n)
            .map(|i| {
                format!(
                    "2040-02-01 {:02}:{:02}:00,SyntheticMerchant,{LOCATOR_NEW},支出,18.60,,",
                    i / 60,
                    i % 60
                )
            })
            .collect::<Vec<_>>();
        let input = locator_csv(
            "synthetic-cap.csv",
            false,
            &csv_rows.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let mut enabled = Some(ReviewBreakdown::default());
        configure_new_category_row_review(&mut enabled, true, true).unwrap();
        let report = replay_corpus(
            locator_catalog(false),
            Some(locator_catalog(true)),
            [input],
            enabled.as_mut(),
            false,
            false,
        );
        let public = serde_json::to_value(report).unwrap();
        assert!(public.get("new_category_rows").is_none());
        assert_eq!(public["shadow"]["newly_categorized"], n);
        let private = enabled.unwrap().into_json();
        let expected_rows: Vec<_> = (1..=MAX_NEW_CATEGORY_REVIEW_ROWS)
            .map(|ordinal| {
                json!({
                    "file_ordinal":1, "standard_row_ordinal":ordinal, "dedup_source_count":1,
                })
            })
            .collect();
        assert_eq!(
            private["new_category_rows"],
            json!({
                "total_new":n, "truncated":n > MAX_NEW_CATEGORY_REVIEW_ROWS, "rows":expected_rows,
            })
        );
    }
}
