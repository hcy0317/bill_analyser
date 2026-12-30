use bill_analyser_core::matching::{
    allocation::AllocationRole,
    transfer_path::{project_transfer_path, TransferPathHop, TransferPathHopKind, TransferPathLeg},
};
use serde_json::{json, Value};

fn settlement_path_fixture() -> Value {
    let mut incoming = leg(2, 20, AllocationRole::Incoming, 1372, 1);
    incoming.currency = "USD".into();
    let mut onward = hop(3, 20, 30, 1000, 2);
    for leg in &mut onward.legs {
        leg.currency = "USD".into();
    }
    json!([
        {"kind":"group","id":90,"legs":[leg(1,10,AllocationRole::Outgoing,10000,0),incoming],
         "fees":[leg(99,10,AllocationRole::Outgoing,50,0)],
         "settlement":{"includedFeeMinorUnits":200,"feeSource":"bank fee receipt",
            "fx":{"rate":"0.14","source":"historical bank quote","effectiveDate":"2026-04-02"}}},
        onward
    ])
}

#[test]
fn confirmed_fee_fx_hops_keep_native_receipts_and_do_not_invent_fee_attribution() {
    let hops: Vec<TransferPathHop> = serde_json::from_value(settlement_path_fixture()).unwrap();
    let result = serde_json::to_value(project_transfer_path(&hops).unwrap()).unwrap();
    assert!(
        result["currency"].is_null(),
        "mixed currencies have no aggregate currency"
    );
    assert!(
        result["rootAmountMinorUnits"].is_null(),
        "no mixed-currency scalar total"
    );
    let accounts = result["accounts"].as_array().unwrap();
    let intermediate = accounts.iter().find(|a| a["accountId"] == 20).unwrap();
    assert_eq!(intermediate["currency"], "USD");
    assert_eq!(intermediate["unlinkedMinorUnits"], 372);
    assert_eq!(
        result["hops"][0]["settlement"]["includedFeeMinorUnits"],
        200
    );
    assert_eq!(result["hops"][0]["settlement"]["fx"]["rate"], "0.14");
    assert_eq!(result["hops"][0]["fees"][0]["amountMinorUnits"], 50);
    assert_eq!(
        result["hops"][0]["legs"][0]["amountMinorUnits"], 10000,
        "no guessed per-source fee deduction"
    );
}

#[test]
fn settlement_paths_reject_missing_quotes_stale_units_capacity_and_chronology() {
    for case in 0..10 {
        let mut raw = settlement_path_fixture();
        match case {
            0 => raw[0]["settlement"] = Value::Null,
            1 => raw[0]["settlement"]["fx"]["rate"] = json!("0.15"),
            2 => {
                raw[1]["legs"][0]["currency"] = json!("CNY");
                raw[1]["legs"][1]["currency"] = json!("CNY");
            }
            3 => raw[0]["fees"][0]["billId"] = json!(1),
            4 => raw[0]["fees"][0]["amountMinorUnits"] = json!(51),
            5 => {
                for leg in raw[1]["legs"].as_array_mut().unwrap() {
                    leg["amountMinorUnits"] = json!(1400);
                    leg["capacityMinorUnits"] = json!(1400);
                }
            }
            6 => raw[0]["settlement"]["feeSource"] = json!(""),
            7 => raw[0]["kind"] = json!("bill"),
            8 => raw[0]["legs"][1]["occurredAt"] = json!(-1),
            _ => raw[0]["fees"][0]["currency"] = json!("USD"),
        }
        let hops: Vec<TransferPathHop> = serde_json::from_value(raw).unwrap();
        assert!(project_transfer_path(&hops).is_err(), "case {case}");
    }
}

fn leg(bill: i64, account: i64, role: AllocationRole, amount: i64, time: i64) -> TransferPathLeg {
    TransferPathLeg {
        bill_id: bill,
        account_id: account,
        role,
        amount_minor_units: amount,
        capacity_minor_units: amount,
        currency: "CNY".into(),
        occurred_at: time,
    }
}
fn hop(id: i64, from: i64, to: i64, amount: i64, time: i64) -> TransferPathHop {
    TransferPathHop {
        kind: TransferPathHopKind::Bill,
        settlement: None,
        fees: vec![],
        id,
        legs: vec![
            leg(id, from, AllocationRole::Outgoing, amount, time),
            leg(id, to, AllocationRole::Incoming, amount, time + 1),
        ],
    }
}

#[test]
fn cash_paths_keep_intermediates_residuals_and_real_round_trips() {
    let hops = vec![hop(1, 10, 20, 10000, 0), hop(2, 20, 30, 7000, 2)];
    let path = project_transfer_path(&hops).unwrap();
    assert_eq!(path.root_amount_minor_units, Some(10000));
    assert_eq!(
        path.hops, hops,
        "never collapse A->B->C to a fabricated A->C movement"
    );
    assert_eq!(
        path.accounts
            .iter()
            .find(|account| account.account_id == 20)
            .unwrap()
            .unlinked_minor_units,
        3000
    );
    assert_eq!(
        path.accounts
            .iter()
            .find(|account| account.account_id == 30)
            .unwrap()
            .unlinked_minor_units,
        7000
    );
    let round_trip =
        project_transfer_path(&[hop(1, 10, 20, 10000, 0), hop(2, 20, 10, 10000, 2)]).unwrap();
    assert_eq!(
        round_trip
            .accounts
            .iter()
            .find(|account| account.account_id == 10)
            .unwrap()
            .unlinked_minor_units,
        10000
    );
    assert_eq!(round_trip.hops.len(), 2);
}

#[test]
fn split_branches_merge_at_accounts_without_guessing_a_unique_receipt_lineage() {
    let root = TransferPathHop {
        kind: TransferPathHopKind::Group,
        settlement: None,
        fees: vec![],
        id: 10,
        legs: vec![
            leg(1, 10, AllocationRole::Outgoing, 10000, 0),
            leg(2, 20, AllocationRole::Incoming, 5000, 1),
            leg(3, 30, AllocationRole::Incoming, 5000, 1),
        ],
    };
    let path = project_transfer_path(&[
        root,
        hop(4, 20, 40, 5000, 2),
        hop(5, 30, 40, 5000, 2),
        hop(6, 40, 50, 10000, 4),
    ])
    .unwrap();
    assert_eq!(
        path.accounts
            .iter()
            .find(|account| account.account_id == 40)
            .unwrap()
            .unlinked_minor_units,
        0
    );
    assert_eq!(
        path.accounts
            .iter()
            .find(|account| account.account_id == 50)
            .unwrap()
            .unlinked_minor_units,
        10000
    );
    assert_eq!(
        path.accounts
            .iter()
            .map(|account| account.unlinked_minor_units)
            .sum::<i64>(),
        path.root_amount_minor_units.unwrap()
    );
}

#[test]
fn path_evidence_rejects_missing_late_overdrawn_duplicate_and_inconsistent_legs() {
    assert!(project_transfer_path(&[]).is_err());
    assert!(project_transfer_path(&[hop(1, 10, 20, 100, 0)]).is_err());
    assert!(project_transfer_path(&vec![hop(1, 10, 20, 100, 0); 21]).is_err());
    for hops in [
        vec![hop(1, 10, 20, 100, 0), hop(2, 30, 40, 100, 2)],
        vec![hop(1, 10, 20, 100, 5), hop(2, 20, 30, 100, 2)],
        vec![hop(1, 10, 20, 100, 0), hop(2, 20, 30, 101, 2)],
        vec![hop(1, 10, 20, 100, 0), hop(1, 20, 10, 100, 2)],
    ] {
        assert!(project_transfer_path(&hops).is_err());
    }
    for case in 0..9 {
        let mut hops = vec![hop(1, 10, 20, 100, 0), hop(2, 20, 30, 100, 2)];
        match case {
            0 => hops[0].id = 0,
            1 => hops[0].legs[0].amount_minor_units = 0,
            2 => hops[0].legs[0].capacity_minor_units = 99,
            3 => hops[0].legs[1].currency = "USD".into(),
            4 => hops[0].legs[0].currency = "cny".into(),
            5 => hops[0].legs[1].account_id = 10,
            6 => hops[0].legs[1].bill_id = 999,
            7 => hops[0].legs[1].amount_minor_units = 99,
            8 => hops[0].kind = TransferPathHopKind::Group,
            _ => unreachable!(),
        }
        assert!(project_transfer_path(&hops).is_err(), "case {case}");
    }
    let mut repeated = hop(1, 10, 20, 100, 0);
    repeated.kind = TransferPathHopKind::Group;
    repeated.legs[1].bill_id = 2;
    let mut second = repeated.clone();
    second.id = 2;
    assert!(project_transfer_path(&[repeated, second])
        .unwrap_err()
        .contains("capacity"));
}
