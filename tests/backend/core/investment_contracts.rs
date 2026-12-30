use bill_analyser_core::{
    investment::{
        build_cashflow_report, InvestmentBill, InvestmentFee, InvestmentScope, ProfitEvidence,
    },
    TransactionType,
};

fn scope() -> InvestmentScope {
    InvestmentScope {
        account_ids: vec![2, 3],
        currency: "CNY".to_owned(),
    }
}

fn transfer(id: i64, source: i64, target: i64, amount: i64) -> InvestmentBill {
    InvestmentBill {
        id,
        transaction_type: TransactionType::Investment,
        source_account_id: Some(source),
        destination_account_id: Some(target),
        amount_minor_units: amount,
        destination_amount_minor_units: Some(amount),
        source_currency: Some("CNY".to_owned()),
        destination_currency: Some("CNY".to_owned()),
    }
}

#[test]
fn account_group_excludes_internal_transfers_and_does_not_call_net_outflow_a_loss() {
    let report = build_cashflow_report(
        &scope(),
        &[
            transfer(1, 1, 2, 1_000_000),
            transfer(2, 2, 3, 600_000),
            transfer(3, 3, 1, 200_000),
        ],
        &[],
        &ProfitEvidence::Open,
    )
    .expect("valid account-group report");

    assert_eq!(report.contributions_minor_units, 1_000_000);
    assert_eq!(report.withdrawals_minor_units, 200_000);
    assert_eq!(report.internal_transfers_minor_units, 600_000);
    assert_eq!(report.net_cash_flow_minor_units, -800_000);
    assert_eq!(report.profit_minor_units, None);
}

#[test]
fn retained_income_and_account_expenses_are_not_principal_contributions_or_withdrawals() {
    let mut dividend = transfer(2, 2, 2, 80_000);
    dividend.transaction_type = TransactionType::Income;
    dividend.destination_account_id = None;
    let mut fee = transfer(3, 2, 2, 2_000);
    fee.transaction_type = TransactionType::Expense;
    fee.destination_account_id = None;
    let report = build_cashflow_report(
        &scope(),
        &[transfer(1, 1, 2, 1_000_000), dividend, fee],
        &[],
        &ProfitEvidence::Open,
    )
    .unwrap();

    assert_eq!(report.contributions_minor_units, 1_000_000);
    assert_eq!(report.withdrawals_minor_units, 0);
    assert_eq!(report.investment_income_minor_units, 80_000);
    assert_eq!(report.investment_expenses_minor_units, 2_000);
}

fn closed() -> ProfitEvidence {
    ProfitEvidence::Closed {
        cash_flows_complete: true,
        no_remaining_assets: true,
        evidence_current: true,
    }
}

#[test]
fn closed_profit_deducts_only_known_fees_not_already_in_net_return() {
    let paid = transfer(1, 1, 2, 1_000_000);
    let returned = transfer(2, 2, 1, 1_080_000);
    assert_eq!(
        build_cashflow_report(&scope(), &[paid.clone(), returned.clone()], &[], &closed())
            .unwrap()
            .profit_minor_units,
        Some(80_000)
    );
    let mut fee = InvestmentFee {
        bill_id: 3,
        amount_minor_units: 2_000,
        currency: "CNY".to_owned(),
        already_included: false,
    };
    assert_eq!(
        build_cashflow_report(
            &scope(),
            &[paid.clone(), returned],
            &[fee.clone()],
            &closed()
        )
        .unwrap()
        .profit_minor_units,
        Some(78_000)
    );
    fee.already_included = true;
    assert_eq!(
        build_cashflow_report(
            &scope(),
            &[paid, transfer(2, 2, 1, 1_078_000)],
            &[fee],
            &closed(),
        )
        .unwrap()
        .profit_minor_units,
        Some(78_000)
    );
}

#[test]
fn period_profit_uses_total_assets_and_distinguishes_missing_from_explicit_zero() {
    let bills = [transfer(1, 1, 2, 1_000_000), transfer(2, 2, 1, 200_000)];
    for (opening, closing, expected) in [
        (Some(0), Some(850_000), Some(50_000)),
        (Some(0), None, None),
        (None, Some(850_000), None),
        (Some(0), Some(0), Some(-800_000)),
    ] {
        let report = build_cashflow_report(
            &scope(),
            &bills,
            &[],
            &ProfitEvidence::Period {
                opening_total_assets_minor_units: opening,
                closing_total_assets_minor_units: closing,
            },
        )
        .unwrap();
        assert_eq!(report.profit_minor_units, expected);
    }
}

#[test]
fn missing_account_or_fx_evidence_prevents_profit_and_invalid_duplicates_are_rejected() {
    let mut foreign = transfer(1, 1, 2, 1_000_000);
    foreign.source_currency = Some("USD".to_owned());
    let mut missing = transfer(2, 2, 1, 1_080_000);
    missing.destination_account_id = None;
    for bill in [foreign, missing] {
        assert_eq!(
            build_cashflow_report(&scope(), &[bill], &[], &closed())
                .unwrap()
                .profit_minor_units,
            None
        );
    }
    let paid = transfer(1, 1, 2, 1_000_000);
    assert!(build_cashflow_report(&scope(), &[paid.clone(), paid], &[], &closed()).is_err());
    let fee = InvestmentFee {
        bill_id: 3,
        amount_minor_units: 2_000,
        currency: "CNY".to_owned(),
        already_included: false,
    };
    assert!(build_cashflow_report(&scope(), &[], &[fee.clone(), fee], &closed()).is_err());
    let empty = InvestmentScope {
        account_ids: vec![],
        ..scope()
    };
    assert!(build_cashflow_report(&empty, &[], &[], &closed()).is_err());
}

#[test]
fn foreign_flows_keep_native_amounts_without_inventing_a_conversion() {
    let mut paid = transfer(1, 1, 2, 100_000);
    paid.source_currency = Some("USD".to_owned());
    paid.destination_amount_minor_units = Some(710_000);
    let mut returned = transfer(2, 2, 1, 780_000);
    returned.destination_currency = Some("USD".to_owned());
    returned.destination_amount_minor_units = Some(108_000);
    let report = build_cashflow_report(&scope(), &[paid, returned], &[], &closed()).unwrap();
    assert_eq!(report.profit_minor_units, None);
    assert!(!report.cash_flows_complete);
    let usd = report
        .native_currency_flows
        .iter()
        .find(|flow| flow.currency == "USD")
        .unwrap();
    assert_eq!(usd.contributions_minor_units, 100_000);
    assert_eq!(usd.withdrawals_minor_units, 108_000);
    assert_eq!(
        report.contributions_minor_units, 0,
        "do not add dollars to yuan"
    );
}

#[test]
fn foreign_withdrawal_without_target_amount_does_not_reuse_source_units() {
    let mut returned = transfer(1, 2, 1, 710_000);
    returned.destination_currency = Some("USD".to_owned());
    returned.destination_amount_minor_units = None;
    let report = build_cashflow_report(&scope(), &[returned], &[], &closed()).unwrap();
    assert_eq!(report.profit_minor_units, None);
    assert!(report.native_currency_flows.is_empty());
}

#[test]
fn invalid_scope_and_amount_boundaries_fail_without_saturating() {
    for ids in [vec![], vec![0], vec![-1], vec![1; 101]] {
        assert!(InvestmentScope {
            account_ids: ids,
            ..scope()
        }
        .normalized()
        .is_err());
    }
    assert!(InvestmentScope {
        currency: "invalid!".into(),
        ..scope()
    }
    .normalized()
    .is_err());
    assert_eq!(
        InvestmentScope {
            account_ids: vec![3, 2, 2],
            currency: " cny ".into()
        }
        .normalized()
        .unwrap(),
        scope()
    );
    for bills in [
        vec![transfer(0, 1, 2, 1)],
        vec![transfer(1, 1, 2, i64::MIN)],
        vec![transfer(1, 1, 2, i64::MAX), transfer(2, 1, 2, 1)],
    ] {
        assert!(build_cashflow_report(&scope(), &bills, &[], &closed()).is_err());
    }
    let evidence = ProfitEvidence::Period {
        opening_total_assets_minor_units: Some(i64::MIN),
        closing_total_assets_minor_units: Some(i64::MAX),
    };
    assert!(build_cashflow_report(&scope(), &[], &[], &evidence).is_err());
}

#[test]
fn fees_require_valid_identity_currency_and_nonduplicated_scope_treatment() {
    let fee = InvestmentFee {
        bill_id: 1,
        amount_minor_units: 2000,
        currency: "CNY".into(),
        already_included: false,
    };
    let mut expense = transfer(1, 2, 3, 2000);
    expense.transaction_type = TransactionType::Expense;
    let report =
        build_cashflow_report(&scope(), &[expense], std::slice::from_ref(&fee), &closed()).unwrap();
    assert_eq!(report.profit_minor_units, None);
    assert_eq!(report.issues[0].reason, "fee_already_in_scope");
    for invalid in [
        InvestmentFee {
            bill_id: 0,
            ..fee.clone()
        },
        InvestmentFee {
            amount_minor_units: -1,
            ..fee.clone()
        },
    ] {
        assert!(build_cashflow_report(&scope(), &[], &[invalid], &closed()).is_err());
    }
    let foreign = InvestmentFee {
        currency: "USD".into(),
        ..fee
    };
    let report = build_cashflow_report(&scope(), &[], &[foreign], &closed()).unwrap();
    assert_eq!(report.issues[0].reason, "fee_currency_evidence_missing");
    assert_eq!(
        report.native_currency_flows[0].deducted_fees_minor_units,
        2000
    );
}

#[test]
fn currency_income_expense_outside_accounts_and_incomplete_closures_are_explicit() {
    let mut foreign_income = transfer(1, 2, 3, 10);
    foreign_income.transaction_type = TransactionType::Income;
    foreign_income.source_currency = Some("USD".into());
    let mut outside_income = foreign_income.clone();
    outside_income.id = 2;
    outside_income.source_account_id = Some(99);
    let mut same_currency = transfer(3, 2, 1, -100);
    same_currency.transaction_type = TransactionType::Transfer;
    same_currency.destination_amount_minor_units = None;
    let report = build_cashflow_report(
        &scope(),
        &[
            foreign_income,
            outside_income,
            same_currency,
            transfer(4, 90, 99, 888),
        ],
        &[],
        &closed(),
    )
    .unwrap();
    assert_eq!(report.withdrawals_minor_units, 100);
    assert_eq!(report.issues.len(), 1);
    assert_eq!(
        report.native_currency_flows[1].investment_income_minor_units,
        10
    );
    for evidence in [
        ProfitEvidence::Closed {
            cash_flows_complete: false,
            no_remaining_assets: true,
            evidence_current: true,
        },
        ProfitEvidence::Closed {
            cash_flows_complete: true,
            no_remaining_assets: false,
            evidence_current: true,
        },
        ProfitEvidence::Closed {
            cash_flows_complete: true,
            no_remaining_assets: true,
            evidence_current: false,
        },
    ] {
        assert_eq!(
            build_cashflow_report(&scope(), &[], &[], &evidence)
                .unwrap()
                .profit_minor_units,
            None
        );
    }
    let mut missing = transfer(1, 1, 2, 1);
    missing.source_currency = None;
    assert!(
        !build_cashflow_report(&scope(), &[missing], &[], &closed())
            .unwrap()
            .cash_flows_complete
    );
}
