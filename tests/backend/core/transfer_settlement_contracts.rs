use bill_analyser_core::matching::{
    allocation::{AllocationLeg, AllocationRole},
    settlement::{validate_transfer_settlement, TransferFxEvidence, TransferSettlementEvidence},
};

fn leg(id: i64, account: i64, role: AllocationRole, amount: i64, currency: &str) -> AllocationLeg {
    AllocationLeg {
        bill_id: id,
        account_id: account,
        role,
        currency: currency.into(),
        capacity_minor_units: amount,
        reserved_minor_units: 0,
        amount_minor_units: amount,
    }
}
fn evidence(fee: i64) -> TransferSettlementEvidence {
    TransferSettlementEvidence {
        included_fee_minor_units: fee,
        fee_source: if fee > 0 {
            "statement fee".into()
        } else {
            String::new()
        },
        fx: None,
    }
}

#[test]
fn included_and_external_fees_explain_existing_cash_without_deducting_twice() {
    let principal = vec![
        leg(1, 10, AllocationRole::Outgoing, 10000, "CNY"),
        leg(2, 20, AllocationRole::Incoming, 9900, "CNY"),
    ];
    let result = validate_transfer_settlement(&principal, &[], &evidence(100)).unwrap();
    assert_eq!(result.included_fee_minor_units, 100);
    assert_eq!(result.total_paid_by_currency["CNY"], 10000);
    assert_eq!(result.target_amount_minor_units, 9900);
    let fees = vec![leg(3, 10, AllocationRole::Outgoing, 50, "CNY")];
    let result = validate_transfer_settlement(&principal, &fees, &evidence(100)).unwrap();
    assert_eq!(result.total_paid_by_currency["CNY"], 10050);
    assert_eq!(result.target_amount_minor_units, 9900);
    assert!(
        validate_transfer_settlement(&principal, &[], &evidence(0)).is_err(),
        "a difference is not automatically a fee"
    );
    let mut no_source = evidence(100);
    no_source.fee_source.clear();
    assert!(validate_transfer_settlement(&principal, &[], &no_source).is_err());
    assert!(
        validate_transfer_settlement(&principal, &[principal[0].clone()], &evidence(100)).is_err(),
        "principal cannot be linked again as a fee"
    );
}

#[test]
fn fx_uses_explicit_historical_evidence_exact_rounding_and_native_totals() {
    let principal = vec![
        leg(1, 10, AllocationRole::Outgoing, 10000, "CNY"),
        leg(2, 20, AllocationRole::Incoming, 1386, "USD"),
    ];
    let mut proof = evidence(100);
    assert!(validate_transfer_settlement(&principal, &[], &proof).is_err());
    proof.fx = Some(TransferFxEvidence {
        rate: "0.14".into(),
        source: "bank statement".into(),
        effective_date: "2026-10-03".into(),
    });
    let fees = vec![leg(3, 30, AllocationRole::Outgoing, 10, "EUR")];
    let result = validate_transfer_settlement(&principal, &fees, &proof).unwrap();
    assert_eq!(result.source_currency, "CNY");
    assert_eq!(result.target_currency, "USD");
    assert_eq!(result.total_paid_by_currency.len(), 2);
    assert_eq!(result.total_paid_by_currency["CNY"], 10000);
    assert_eq!(result.total_paid_by_currency["EUR"], 10);
    assert_eq!(result.fx.unwrap().source, "bank statement");
    let rounded = vec![
        leg(1, 10, AllocationRole::Outgoing, 1, "CNY"),
        leg(2, 20, AllocationRole::Incoming, 1, "USD"),
    ];
    proof.included_fee_minor_units = 0;
    proof.fx.as_mut().unwrap().rate = "0.5".into();
    assert_eq!(
        validate_transfer_settlement(&rounded, &[], &proof)
            .unwrap()
            .target_amount_minor_units,
        1
    );
}

#[test]
fn settlement_rejects_invalid_capacity_currency_fees_rates_and_duplicate_legs() {
    let principal = vec![
        leg(1, 10, AllocationRole::Outgoing, 100, "CNY"),
        leg(2, 20, AllocationRole::Incoming, 100, "USD"),
    ];
    let mut proof = evidence(0);
    proof.fx = Some(TransferFxEvidence {
        rate: "1".into(),
        source: "statement".into(),
        effective_date: "2026-10-03".into(),
    });
    assert!(validate_transfer_settlement(&[], &[], &proof).is_err());
    for rate in [
        "",
        "0",
        "-1",
        "NaN",
        "1e3",
        "1.2.3",
        "0.0000000000001",
        "999999999999999999999999999999999999",
    ] {
        let mut invalid = proof.clone();
        invalid.fx.as_mut().unwrap().rate = rate.into();
        assert!(
            validate_transfer_settlement(&principal, &[], &invalid).is_err(),
            "{rate}"
        );
    }
    for case in 0..7 {
        let mut legs = principal.clone();
        let mut invalid = proof.clone();
        match case {
            0 => legs[0].reserved_minor_units = 1,
            1 => legs[1].account_id = 10,
            2 => legs[1].currency = "usd".into(),
            3 => invalid.included_fee_minor_units = -1,
            4 => invalid.fx.as_mut().unwrap().source.clear(),
            5 => invalid.fx.as_mut().unwrap().effective_date = "2026-02-30".into(),
            _ => legs.push(legs[0].clone()),
        };
        assert!(
            validate_transfer_settlement(&legs, &[], &invalid).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn fx_preserves_fixed_cent_scale_and_allows_single_fractional_rounding_boundary() {
    let mut proof = evidence(0);
    proof.fx = Some(TransferFxEvidence {
        rate: "150.25".into(),
        source: "bank statement".into(),
        effective_date: "2026-10-03".into(),
    });
    // Bill Analyser stores all currencies in fixed 1/100 major units (`amount_cents`):
    // $100.00 USD (10000) * 150.25 = ¥15,025.00 JPY (1_502_500).
    let usd_to_jpy = vec![
        leg(1, 10, AllocationRole::Outgoing, 10000, "USD"),
        leg(2, 20, AllocationRole::Incoming, 1_502_500, "JPY"),
    ];
    assert_eq!(
        validate_transfer_settlement(&usd_to_jpy, &[], &proof)
            .unwrap()
            .target_amount_minor_units,
        1_502_500
    );
    let mut exact_off_by_one = usd_to_jpy.clone();
    exact_off_by_one[1].amount_minor_units = 1_502_501;
    exact_off_by_one[1].capacity_minor_units = 1_502_501;
    assert!(validate_transfer_settlement(&exact_off_by_one, &[], &proof).is_err());

    // Fractional FX: 10000 * 0.14015 = 1401.5 -> both 1401 (bank truncation) and 1402 (half-up) valid, 1400/1403 invalid.
    proof.fx.as_mut().unwrap().rate = "0.14015".into();
    for (target, ok) in [(1400, false), (1401, true), (1402, true), (1403, false)] {
        let legs = vec![
            leg(1, 10, AllocationRole::Outgoing, 10000, "CNY"),
            leg(2, 20, AllocationRole::Incoming, target, "USD"),
        ];
        assert_eq!(
            validate_transfer_settlement(&legs, &[], &proof).is_ok(),
            ok,
            "target={target}"
        );
    }
}
