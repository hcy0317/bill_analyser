use super::*;
#[path = "tests_transfer_pair_shadow.rs"]
mod shadow;

fn row(account: &str, cents: i64, second: u8) -> DedupBill {
    DedupBill {
        source_account_id: account.as_bytes()[0].to_string(), parser_id: account.into(),
        transfer_account_currency: Some("CNY".into()),
        date: format!("2026-10-03 12:00:{second:02}"), amount: Money::from_cents(cents),
        transaction_type: if cents < 0 { "支出" } else { "收入" }.into(),
        template_id: Some(format!("{account}-{second}")), ..Default::default()
    }
}

#[test]
fn same_batch_ambiguity_is_not_resolved_by_input_order_or_nearest_time() {
    for count in [2,10] {
        let mut original=vec![row("a",-10000,0)];
        original.extend((1..=count).map(|s|row("b",10000,s)));
        for shift in 0..original.len() {
            let mut rows=original.clone(); rows.rotate_left(shift);
            assert!(find_transfer_pairs(&mut rows).is_empty());
            assert!(rows.iter().all(|r|!r.removed && r.dedup_type.is_none()));
        }
    }
}

#[test]
fn both_endpoints_must_be_unique_before_any_pair_is_mutated() {
    let original=vec![row("a",-10000,0),row("b",10000,1),row("c",-10000,2)];
    for shift in 0..3 {
        let mut rows=original.clone(); rows.rotate_left(shift);
        assert!(find_transfer_pairs(&mut rows).is_empty());
    }
    let mut unique=vec![row("a",-10000,0),row("b",10000,1),row("c",-22000,2),row("d",22000,3)];
    assert_eq!(find_transfer_pairs(&mut unique).len(),2);
    assert_eq!(unique.iter().filter(|r|r.removed).count(),2);
}

#[test]
fn same_batch_rejects_same_account_and_cross_midnight() {
    let a=row("a",-10000,0); let mut b=row("a",10000,1); b.parser_id="other".into();
    assert!(find_transfer_pairs(&mut [a.clone(),b]).is_empty());
    let mut a=a; a.date="2026-10-03 23:59:59".into();
    let mut b=row("b",10000,0); b.date="2026-10-04 00:00:01".into();
    assert!(find_transfer_pairs(&mut [a,b]).is_empty());
}

#[test]
fn missing_or_conflicting_identity_and_currency_never_authorize_folding() {
    let a=row("a",-10000,0); let b=row("b",10000,1);
    for currency in [None,Some("USD".into()),Some("".into()),Some("cny".into())] {
        let mut other=b.clone(); other.transfer_account_currency=currency;
        assert!(find_transfer_pairs(&mut [a.clone(),other]).is_empty());
    }
    for account in ["", "0", "-1", "wechat"] {
        let mut other=b.clone(); other.source_account_id=account.into();
        assert!(find_transfer_pairs(&mut [a.clone(),other]).is_empty());
    }
    let serialized=serde_json::to_value(&a).unwrap();
    assert!(serialized.get("transfer_account_currency").is_none());
    let spoof: DedupBill=serde_json::from_value(serde_json::json!({"transfer_account_currency":"CNY"})).unwrap();
    assert!(spoof.transfer_account_currency.is_none());
}

#[test]
fn history_competes_with_same_batch_before_either_is_folded() {
    let mut two_imports=vec![row("a",-10000,0),row("b",-10000,2)];
    assert!(find_transfer_pairs_with_history(&mut two_imports,&[row("c",10000,1)]).is_empty());
    assert!(two_imports.iter().all(|bill|bill.transfer_review_reason.is_some()));
    let mut rows=vec![row("a",-10000,0),row("b",10000,1)];
    let mut history=row("c",10000,2); history.id=Some("91".into());
    assert!(find_transfer_pairs_with_history(&mut rows,&[history.clone()]).is_empty());
    assert!(rows.iter().all(|row|!row.removed && row.transfer_review_reason.is_some()));
    let mut rows=vec![row("a",-10000,0)];
    let mut second=history.clone(); second.id=Some("92".into());
    assert!(find_transfer_pairs_with_history(&mut rows,&[history,second]).is_empty());
    assert!(rows[0].transfer_review_reason.as_deref().unwrap().contains("Multiple historical"));
}

#[test]
fn cross_batch_competing_imports_do_not_claim_first_history_row() {
    let original=vec![row("a",-10000,0),row("c",-10000,2)];
    let mut history=row("b",10000,1); history.id=Some("71".into());
    for mut imports in [original.clone(),original.into_iter().rev().collect()] {
        assert!(find_cross_batch_transfer_pairs(&mut imports,&[history.clone()]).is_empty());
        assert!(imports.iter().all(|r|r.dedup_type.is_none()));
    }
    let mut imports=vec![row("a",-10000,0)];
    let mut other=history.clone(); other.id=Some("72".into());
    assert!(find_cross_batch_transfer_pairs(&mut imports,&[history,other]).is_empty());
}

#[test]
fn incoming_import_keeps_outgoing_account_direction_and_both_original_legs() {
    let mut imports=vec![row("b",10000,1)];
    let mut history=row("a",-10000,0); history.id=Some("81".into());
    assert_eq!(find_cross_batch_transfer_pairs(&mut imports,&[history]).len(),1);
    assert!(imports[0].amount.is_negative());
    assert_eq!(imports[0].source_account_id,"97");
    assert_eq!(imports[0].destination_account_id.as_deref(),Some("98"));
    assert_eq!(imports[0].transfer_pair_sources[0].role,"outgoing");
    assert_eq!(imports[0].transfer_pair_sources[1].role,"incoming");
    assert_eq!(imports[0].transfer_pair_order.as_deref(),Some("incoming_import"));
}

#[test]
fn folded_transfer_snapshots_keep_original_dates_minor_units_and_currency() {
    let mut outgoing = row("a", -12345, 0);
    outgoing.parser_tags = vec!["parser:a".into()];
    let mut incoming = row("b", 12345, 1);
    incoming.original_type = "incoming-original".into();
    incoming.parser_tags = vec!["parser:b".into()];
    incoming.account_name = "Destination".into();
    let fixture = [outgoing, incoming];
    for (mut bills, outgoing_index, incoming_index) in [
        (fixture.clone(), 0, 1),
        ([fixture[1].clone(), fixture[0].clone()], 1, 0),
    ] {
        assert_eq!(find_transfer_pairs(&mut bills), vec![TransferPair {
            outgoing_index,
            incoming_index,
            cross_batch_db_id: None,
        }]);
        let kept = &bills[outgoing_index];
        let removed = &bills[incoming_index];
        assert!(!kept.removed);
        assert!(removed.removed);
        assert_eq!(kept.transaction_type, "转账");
        assert_eq!(removed.transaction_type, "转账");
        assert_eq!(kept.dedup_type.as_deref(), Some("transfer"));
        assert_eq!(kept.source_account_id, "97");
        assert_eq!(kept.destination_account_id.as_deref(), Some("98"));
        assert_eq!(kept.destination_account_name, "Destination");
        assert_eq!(kept.destination_parser_id, "b");
        assert_eq!(kept.template_id.as_deref(), Some("a-0"));
        assert_eq!(removed.template_id.as_deref(), Some("b-1"));
        assert_eq!(removed.merged_into.as_deref(), Some("a-0"));
        assert_eq!(kept.merged_template_ids, vec!["b-1"]);
        assert_eq!(kept.parser_tags, vec!["parser:a"]);
        assert_eq!(removed.parser_tags, vec!["parser:b"]);
        assert_eq!(kept.transfer_pair_order.as_deref(), Some("outgoing_first"));
        assert_eq!(kept.transfer_pair_sources.len(), 2);
        let sources = serde_json::to_value(&kept.transfer_pair_sources).unwrap();
        assert_eq!(sources[0]["transaction_type"], "支出");
        assert_eq!(sources[1]["transaction_type"], "收入");
        assert_eq!(sources[0]["original_type"], "", "unknown parser type is not reconstructed");
        assert_eq!(sources[1]["original_type"], "incoming-original");
        assert_eq!(sources[0]["amount_cents"], -12345);
        assert_eq!(sources[1]["amount_cents"], 12345);
        assert_eq!(sources[0]["date"], "2026-10-03 12:00:00");
        assert_eq!(sources[1]["date"], "2026-10-03 12:00:01");
        assert_eq!(sources[0]["currency"], "CNY");
        assert_eq!(sources[1]["currency"], "CNY");
        assert_eq!(sources[0]["role"], "outgoing");
        assert_eq!(sources[1]["role"], "incoming");
        assert_eq!(sources[0]["source"], "a");
        assert_eq!(sources[1]["source"], "b");
        assert_eq!(sources[0]["parser_id"], "a");
        assert_eq!(sources[1]["parser_id"], "b");
        assert_eq!(sources[0]["source_account_id"], "97");
        assert_eq!(sources[1]["source_account_id"], "98");
        assert_eq!(sources[0]["template_id"], "a-0");
        assert_eq!(sources[1]["template_id"], "b-1");
        assert_eq!(sources[0]["tags"], serde_json::json!(["parser:a"]));
        assert_eq!(sources[1]["tags"], serde_json::json!(["parser:b"]));
    }
    let legacy: TransferSourceSnapshot = serde_json::from_value(serde_json::json!({"role":"outgoing"})).unwrap();
    let legacy = serde_json::to_value(legacy).unwrap();
    assert!(legacy["amount_cents"].is_null());
    assert!(legacy["currency"].is_null());
    assert!(legacy["date"].is_null());
}
