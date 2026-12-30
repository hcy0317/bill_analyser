use bill_analyser_core::matching::allocation::{
    validate_allocation, AllocationLeg, AllocationRole,
};

fn leg(id: i64, role: AllocationRole, capacity: i64, reserved: i64, amount: i64) -> AllocationLeg {
    AllocationLeg {
        bill_id: id,
        account_id: id,
        role,
        currency: "CNY".into(),
        capacity_minor_units: capacity,
        reserved_minor_units: reserved,
        amount_minor_units: amount,
    }
}

#[test]
fn split_merge_and_partial_allocations_are_conservative_and_order_independent() {
    for part in [1, 37, 12345, 999999] {
        let outgoing = leg(1, AllocationRole::Outgoing, part * 4, part, part * 2);
        let incoming = leg(2, AllocationRole::Incoming, part, 0, part);
        let incoming2 = leg(3, AllocationRole::Incoming, part, 0, part);
        let mut legs = vec![outgoing, incoming, incoming2];
        let split = validate_allocation(&legs).unwrap();
        assert_eq!(split.kind, "split");
        assert_eq!(split.total_minor_units, part * 2);
        assert_eq!(split.members[0].remaining_minor_units, part);
        legs.reverse();
        assert_eq!(validate_allocation(&legs).unwrap(), split);
        for item in &mut legs {
            item.role = if item.role == AllocationRole::Incoming {
                AllocationRole::Outgoing
            } else {
                AllocationRole::Incoming
            };
        }
        assert_eq!(validate_allocation(&legs).unwrap().kind, "merge");
        let pair = vec![
            leg(1, AllocationRole::Outgoing, part * 2, 0, part),
            leg(2, AllocationRole::Incoming, part * 2, 0, part),
        ];
        assert_eq!(validate_allocation(&pair).unwrap().kind, "one_to_one");
    }
}

#[test]
fn rejects_invalid_identity_currency_capacity_shape_and_overflow() {
    let valid = vec![
        leg(1, AllocationRole::Outgoing, 100, 0, 100),
        leg(2, AllocationRole::Incoming, 100, 0, 100),
    ];
    assert!(validate_allocation(&[]).is_err());
    assert!(validate_allocation(&valid[..1]).is_err());
    assert!(validate_allocation(&vec![valid[0].clone(); 21]).is_err());
    for case in 0..13 {
        let mut invalid = valid.clone();
        match case {
            0 => invalid[0].bill_id = 0,
            1 => invalid[0].account_id = 0,
            2 => invalid[1].bill_id = 1,
            3 => invalid[1].account_id = 1,
            4 => invalid[1].currency = "USD".into(),
            5 => invalid[0].currency = "cny".into(),
            6 => invalid[0].amount_minor_units = 0,
            7 => invalid[0].amount_minor_units = -1,
            8 => invalid[0].reserved_minor_units = -1,
            9 => invalid[0].reserved_minor_units = 101,
            10 => invalid[0].capacity_minor_units = 0,
            11 => invalid[0].reserved_minor_units = 1,
            12 => invalid[0].amount_minor_units = 99,
            _ => unreachable!(),
        }
        assert!(validate_allocation(&invalid).is_err(), "case {case}");
    }
    let mut invalid = valid.clone();
    invalid[1].role = AllocationRole::Outgoing;
    assert!(validate_allocation(&invalid).is_err());
    let complex = vec![
        valid[0].clone(),
        valid[1].clone(),
        leg(3, AllocationRole::Outgoing, 100, 0, 100),
        leg(4, AllocationRole::Incoming, 100, 0, 100),
    ];
    assert!(validate_allocation(&complex).is_err());
    let overflow = vec![
        leg(1, AllocationRole::Outgoing, i64::MAX, 0, i64::MAX),
        leg(2, AllocationRole::Outgoing, 1, 0, 1),
        leg(3, AllocationRole::Incoming, i64::MAX, 0, i64::MAX),
    ];
    assert!(validate_allocation(&overflow).is_err());
}
