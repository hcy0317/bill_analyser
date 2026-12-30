use bill_analyser_core::{
    account_rules::AccountRuleCandidate, DedupBill, SmartDeduplicationEngine,
};
use bill_analyser_db::{
    dedup_bills_from_parser_templates, preview_drafts_from_dedup_bills, ImportAccountCatalogRecord,
    ImportCategoryCatalogRecord, ImportStage2CategoryRuleRecord, ImportStage2ContextRows,
};
use bill_analyser_parsers::parse_dedicated_import_bytes_with_decision;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::super::{parser_template, project_stage2, ImportStage2ContextSnapshot};
use super::{ParserDefaultTrial, INVALID_MANIFEST, MAX_MANIFEST_BYTES, UNPROVED_INPUT};

const APPROVED: [usize; 4] = [5, 1, 4, 2];
const TEMPLATE_ID_BASE: i64 = 8_105_400;
const ACCOUNT_A: i64 = 8_105_701;
const ACCOUNT_B: i64 = 8_105_702;
const TRANSPORT: i64 = 8_105_801;

fn abc_statement(ordinal: usize) -> Vec<u8> {
    let (amount, description) = match ordinal {
        1 => ("-11.11", "合成公交地铁"),
        2 => ("+22.22", "SyntheticTrialBound"),
        4 => ("-44.44", "SyntheticTrialConflict"),
        5 => ("+55.55", "SyntheticTrialDirection"),
        _ => unreachable!("unsupported synthetic ABC ordinal"),
    };
    format!(
        "中国农业银行账户明细查询\n交易日期,交易时间,交易金额,对手信息,摘要\n\
         2028-01-{ordinal:02},10:20:30,{amount},合成对手,{description}\n"
    )
    .into_bytes()
}

fn manifest() -> Vec<Value> {
    APPROVED
        .into_iter()
        .map(|ordinal| {
            json!({
                "file_ordinal": ordinal,
                "file_sha256": format!("{:x}", Sha256::digest(abc_statement(ordinal))),
            })
        })
        .collect()
}

fn trial() -> ParserDefaultTrial {
    ParserDefaultTrial::from_manifest_bytes(&serde_json::to_vec(&manifest()).unwrap()).unwrap()
}

#[test]
fn strict_manifest_rejects_invalid_shape_and_identity() {
    for bytes in [b"".as_slice(), b"[", b"null", br#"{"files":[]}"#] {
        assert_eq!(
            ParserDefaultTrial::from_manifest_bytes(bytes)
                .err()
                .as_deref(),
            Some(INVALID_MANIFEST)
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic-allowlist.json");
    assert_eq!(
        ParserDefaultTrial::from_manifest(&path).err().as_deref(),
        Some(INVALID_MANIFEST)
    );
    std::fs::write(&path, vec![b' '; MAX_MANIFEST_BYTES + 1]).unwrap();
    assert_eq!(
        ParserDefaultTrial::from_manifest(&path).err().as_deref(),
        Some(INVALID_MANIFEST)
    );

    let good = manifest();
    let hash = good[0]["file_sha256"].as_str().unwrap();
    for (label, invalid) in [
        ("missing ordinal", json!({"file_sha256": hash})),
        ("missing digest", json!({"file_ordinal": 5})),
        (
            "unknown key",
            json!({"file_ordinal": 5, "file_sha256": hash, "parser_id": "abc"}),
        ),
        ("tuple row", json!([5, hash])),
        (
            "zero ordinal",
            json!({"file_ordinal": 0, "file_sha256": hash}),
        ),
        (
            "out-of-range ordinal",
            json!({"file_ordinal": 103, "file_sha256": hash}),
        ),
        (
            "noninteger ordinal",
            json!({"file_ordinal": 5.0, "file_sha256": hash}),
        ),
        (
            "string ordinal",
            json!({"file_ordinal": "5", "file_sha256": hash}),
        ),
        (
            "uppercase digest",
            json!({"file_ordinal": 5, "file_sha256": "A".repeat(64)}),
        ),
        (
            "nonhex digest",
            json!({"file_ordinal": 5, "file_sha256": "g".repeat(64)}),
        ),
        (
            "short digest",
            json!({"file_ordinal": 5, "file_sha256": &hash[..63]}),
        ),
        (
            "duplicate ordinal",
            json!({"file_ordinal": 1, "file_sha256": hash}),
        ),
        (
            "duplicate digest",
            json!({"file_ordinal": 5, "file_sha256": good[1]["file_sha256"]}),
        ),
    ] {
        let mut changed = good.clone();
        changed[0] = invalid;
        let bytes = serde_json::to_vec(&changed).unwrap();
        assert!(
            ParserDefaultTrial::from_manifest_bytes(&bytes).is_err(),
            "{label}"
        );
    }
    assert!(
        ParserDefaultTrial::from_manifest_bytes(&serde_json::to_vec(&good[..3]).unwrap()).is_err()
    );
    let mut excess = good;
    excess.push(json!({"file_ordinal": 102, "file_sha256": "0".repeat(64)}));
    assert!(
        ParserDefaultTrial::from_manifest_bytes(&serde_json::to_vec(&excess).unwrap()).is_err()
    );
}

#[test]
fn manifest_admission_requires_exact_bytes_and_both_auto_match_witnesses() {
    let bytes = abc_statement(1);
    let mut changed = bytes.clone();
    changed.push(b'\n');
    assert_eq!(
        trial()
            .observe_file(1, &changed, "matched", Some("abc"), Some("abc"))
            .err()
            .as_deref(),
        Some(UNPROVED_INPUT)
    );
    for (status, selected, parsed) in [
        ("matched", Some("alipay"), Some("alipay")),
        ("matched", Some("abc"), Some("alipay")),
        ("matched", Some("abc"), None),
        ("provided", Some("abc"), Some("abc")),
    ] {
        assert_eq!(
            trial()
                .observe_file(1, &bytes, status, selected, parsed)
                .err()
                .as_deref(),
            Some(UNPROVED_INPUT)
        );
    }
    // Even exact listed bytes cannot authorize a different, unlisted ordinal.
    assert_eq!(
        trial()
            .observe_file(3, &bytes, "matched", Some("abc"), Some("abc"))
            .err()
            .as_deref(),
        Some(UNPROVED_INPUT)
    );
    let mut trial = trial();
    for ordinal in [1, 2, 4] {
        assert!(trial
            .observe_file(
                ordinal,
                &abc_statement(ordinal),
                "matched",
                Some("abc"),
                Some("abc")
            )
            .unwrap());
    }
    let context = ImportStage2ContextSnapshot::from_rows(catalog());
    assert_eq!(
        trial.evaluate(&context, &[], &[], &[]).err().as_deref(),
        Some(UNPROVED_INPUT),
        "listed ordinal 5 never observed"
    );
}

fn catalog() -> ImportStage2ContextRows {
    ImportStage2ContextRows {
        user_id: 1,
        categories: vec![ImportCategoryCatalogRecord {
            id: TRANSPORT,
            name: "公交地铁".into(),
            category_type: Some("expense".into()),
            path: Some("交通出行/公交地铁".into()),
        }],
        category_rules: vec![],
        accounts: [
            (ACCOUNT_A, "SyntheticTrialAccountA"),
            (ACCOUNT_B, "SyntheticTrialAccountB"),
        ]
        .into_iter()
        .map(|(id, name)| ImportAccountCatalogRecord {
            id,
            name: name.into(),
        })
        .collect(),
        account_rules: vec![],
        learning_rules: vec![],
        recurring_templates: vec![],
        cash_transfer_category_id: None,
    }
}

fn fixture() -> (ParserDefaultTrial, Vec<DedupBill>) {
    let mut trial = trial();
    let mut templates = Vec::new();
    for ordinal in 1..=5 {
        let (bytes, expected_parser) = if ordinal == 3 {
            (
                concat!(
                    "支付宝交易记录明细查询\n",
                    "交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n",
                    "2028-01-03 10:20:30,SyntheticTrialOther,SyntheticTrialGoods,支出,33.33,MOCK-3,\n",
                ).as_bytes().to_vec(),
                "alipay",
            )
        } else {
            (abc_statement(ordinal), "abc")
        };
        let result =
            parse_dedicated_import_bytes_with_decision("synthetic-trial.csv", &bytes, "auto");
        let parsed = result.parsed.unwrap();
        assert_eq!(result.decision.status, "matched");
        assert_eq!(parsed.parser_id, expected_parser);
        assert_eq!(parsed.bills.len(), 1);
        let listed = trial
            .observe_file(
                ordinal,
                &bytes,
                &result.decision.status,
                result.decision.selected_parser_id.as_deref(),
                Some(&parsed.parser_id),
            )
            .unwrap();
        assert_eq!(listed, APPROVED.contains(&ordinal));
        let template =
            parser_template(&parsed.bills[0], &parsed.parser_id, 1, template_id(ordinal));
        if listed {
            trial.observe_primary_template(ordinal, &template).unwrap();
        }
        templates.push(template);
    }
    let result = SmartDeduplicationEngine.process(dedup_bills_from_parser_templates(&templates));
    assert_eq!(result.removed_count, 0);
    assert_eq!(result.kept_bills.len(), 5);
    (trial, result.kept_bills)
}

fn template_id(ordinal: usize) -> i64 {
    TEMPLATE_ID_BASE + i64::try_from(ordinal).unwrap()
}

fn draft_index(kept: &[DedupBill], ordinal: usize) -> usize {
    let id = template_id(ordinal).to_string();
    kept.iter()
        .position(|bill| bill.template_id.as_deref() == Some(id.as_str()))
        .unwrap()
}

fn counts(eligible: usize, gained: usize, not_primary_eligible: usize) -> Value {
    // Exact count-only equality rejects user/account/row IDs, digests, and statement content.
    json!({
        "requested_files": 4, "proved_files": 4, "parsed_rows": 4, "retained_rows": 4,
        "eligible_evidenced_rows": eligible, "gained_inside": gained, "gained_outside": 0,
        "not_primary_eligible": not_primary_eligible,
        "blocked": {
            "disposition_changed": 0, "existing_source": 0, "manual_source": 0,
            "source_abstained": 0, "target_unavailable": 0,
        },
    })
}

#[test]
fn only_listed_ordinary_missing_source_rows_gain_and_normal_fallback_is_preserved() {
    let (trial, kept) = fixture();
    let context = ImportStage2ContextSnapshot::from_rows(catalog());
    let initial = preview_drafts_from_dedup_bills(&kept);
    let normal = project_stage2(&context, initial.clone());
    let fallback_index = draft_index(&kept, 1);
    assert_eq!(initial[fallback_index].category_id, None);
    assert_eq!(normal[fallback_index].category_id, Some(TRANSPORT));
    assert!(normal
        .iter()
        .all(|draft| draft.preview_source_account_id.is_none()));
    assert_eq!(normal[draft_index(&kept, 1)].preview_type, "支出");
    assert_eq!(normal[draft_index(&kept, 2)].preview_type, "收入");
    assert_eq!(
        trial.evaluate(&context, &kept, &initial, &normal).unwrap(),
        counts(4, 4, 0)
    );
}

#[test]
fn merged_and_manual_source_rows_do_not_get_trial_fills() {
    let (trial, mut kept) = fixture();
    let context = ImportStage2ContextSnapshot::from_rows(catalog());
    let merged = draft_index(&kept, 1);
    kept[merged]
        .merged_template_ids
        .push((TEMPLATE_ID_BASE + 100).to_string());
    let mut initial = preview_drafts_from_dedup_bills(&kept);
    assert_eq!(initial[merged].dedup_source_ids.len(), 2);

    let manual = draft_index(&kept, 2);
    initial[manual].preview_matching_feedback["annotation"] =
        json!({"manual_fields": {"source_account_id": true}});
    let normal = project_stage2(&context, initial.clone());
    assert!(normal[manual].preview_source_account_id.is_none());
    let mut expected = counts(3, 2, 1);
    expected["blocked"]["manual_source"] = json!(1);
    assert_eq!(
        trial.evaluate(&context, &kept, &initial, &normal).unwrap(),
        expected
    );
}

#[test]
fn normal_binding_account_conflict_and_upstream_direction_change_win() {
    let (trial, kept) = fixture();
    let mut rows = catalog();
    rows.account_rules = [
        (ACCOUNT_A, "SyntheticTrialBound"),
        (ACCOUNT_A, "SyntheticTrialConflict"),
        (ACCOUNT_B, "SyntheticTrialConflict"),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (account_id, marker))| AccountRuleCandidate {
        rule_id: 8_105_900 + i64::try_from(index).unwrap(),
        account_id,
        rule_expression: format!("OR={{{marker}}}"),
        regex_enabled: false,
        priority: 0,
        enabled: true,
    })
    .collect();
    rows.category_rules.push(ImportStage2CategoryRuleRecord {
        id: 8_105_950,
        category_id: TRANSPORT,
        priority: 0,
        rule_expression: json!("OR={SyntheticTrialDirection}"),
    });
    let context = ImportStage2ContextSnapshot::from_rows(rows);
    let initial = preview_drafts_from_dedup_bills(&kept);
    let normal = project_stage2(&context, initial.clone());
    let bound = draft_index(&kept, 2);
    let conflict = draft_index(&kept, 4);
    let changed = draft_index(&kept, 5);
    assert_eq!(normal[bound].preview_source_account_id, Some(ACCOUNT_A));
    assert_eq!(normal[conflict].preview_source_account_id, None);
    assert_eq!(
        normal[conflict].preview_matching_feedback["classification_policy"]["source_account"]
            ["code"],
        "account_rule_conflict",
    );
    assert_eq!(initial[changed].preview_type, "收入");
    assert_eq!(normal[changed].preview_type, "支出");
    assert_eq!(normal[changed].preview_source_account_id, None);
    let mut expected = counts(4, 1, 0);
    expected["blocked"]["disposition_changed"] = json!(1);
    expected["blocked"]["existing_source"] = json!(1);
    expected["blocked"]["source_abstained"] = json!(1);
    assert_eq!(
        trial.evaluate(&context, &kept, &initial, &normal).unwrap(),
        expected
    );
}
