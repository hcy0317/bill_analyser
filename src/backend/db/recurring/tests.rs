mod tests {
    use super::*;

    fn record(entries: impl IntoIterator<Item = (&'static str, Value)>) -> BillRecord {
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect()
    }

    #[test]
    fn uninterpretable_legacy_calendar_keeps_only_explicit_dates_and_active_range() {
        let recurring = record([
            ("frequency", json!("irregular")),
            ("start_date", json!("2024-01-01")),
            ("next_date", json!("2024-02-01")),
            ("end_date", json!("2024-03-01")),
        ]);
        for (date, expected) in [
            ("2024-01-01", true),
            ("2024-02-01", true),
            ("2024-02-02", false),
            ("2023-12-31", false),
            ("2024-04-01", false),
        ] {
            assert_eq!(
                pg_recurring_due_on_date(&recurring, pg_parse_date_value(date).unwrap()),
                expected
            );
        }
    }

    #[test]
    fn recurring_candidates_match_and_serialize_explicit_cents() {
        let bill = record([
            ("id", json!(100)),
            ("date", json!("2026-06-12T09:00:00Z")),
            ("type", json!("expense")),
            ("amount_cents", json!(-12345)),
            ("source_account_id", json!("11")),
            ("destination_account_id", json!("0")),
        ]);
        let recurring = record([
            ("id", json!(7)),
            ("name", json!("月租")),
            ("type", json!("expense")),
            ("category", json!("9")),
            ("account", json!("11")),
            ("counterparty", json!("0")),
            ("source_amount_cents", json!(12345)),
            ("destination_amount_cents", json!(0)),
            ("frequency", json!("monthly")),
            ("start_date", json!("2026-01-12")),
            ("next_date", json!("2026-06-12")),
            ("utc_offset", json!(480)),
            ("hide_amount", json!(0)),
            ("display_order", json!(1)),
            ("hidden", json!(0)),
            ("scheduled_frequency_type", json!(2)),
            ("tag", json!("1,2")),
            ("comment", json!("备注")),
        ]);

        let candidates = build_postgres_recurring_candidates_for_bill_data(
            &bill,
            std::slice::from_ref(&recurring),
            None,
            3,
            &RecurringCandidateCurrencies::default(),
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["sourceAmountCents"], json!(12345));
        assert_eq!(candidates[0]["destinationAmountCents"], json!(0));
        assert!(candidates[0]["matchReasons"]
            .as_array()
            .expect("reasons")
            .contains(&json!("amount")));

        let serialized = serialize_postgres_recurring_template_row(&recurring);
        assert_eq!(serialized.get("sourceAmountCents"), Some(&json!(12345)));
        assert_eq!(serialized.get("destinationAmountCents"), Some(&json!(0)));
        assert!(serialized.get("sourceAmount").is_none());
    }

    #[test]
    fn recurring_candidates_exclude_only_verified_currency_mismatches() {
        let bill = record([
            ("date", json!("2026-06-12")),
            ("type", json!("expense")),
            ("amount_cents", json!(-10000)),
        ]);
        let templates = ["11", "12", "13", "14", "unknown"].map(|account| {
            record([
                ("type", json!("expense")),
                ("account", json!(account)),
                ("name", json!(account)),
                ("source_amount_cents", json!(10000)),
                ("start_date", json!("2026-06-12")),
            ])
        });
        let mut currencies = RecurringCandidateCurrencies {
            bill: Some(" usD ".into()),
            accounts: [
                (11, "cNy".into()),
                (12, " Usd ".into()),
                (13, " ".into()),
                (14, "BAD!".into()),
            ]
            .into(),
        };
        let candidates = build_postgres_recurring_candidates_for_bill_data(
            &bill,
            &templates,
            None,
            0,
            &currencies,
        );
        let accounts: Vec<_> = candidates
            .iter()
            .map(|c| c["sourceAccountId"].as_str().unwrap())
            .collect();
        assert_eq!(accounts, ["12", "13", "14", "unknown"]);
        for unknown in [None, Some("  ".into()), Some("12X".into())] {
            currencies.bill = unknown;
            let candidates = build_postgres_recurring_candidates_for_bill_data(
                &bill,
                &templates,
                None,
                0,
                &currencies,
            );
            assert_eq!(candidates.len(), templates.len());
        }
    }

    #[tokio::test]
    async fn postgres_recurring_candidates_verify_bill_and_template_source_currencies(
    ) -> DbResult<()> {
        let Ok(url) = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
            return Ok(());
        };
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await?;
        sqlx::raw_sql(
            r#"
            CREATE TEMP TABLE accounts (id bigint, user_id bigint, currency text);
            INSERT INTO accounts VALUES (11, 1, 'USD'), (12, 1, 'CNY'), (13, 2, 'CNY'), (14, 1, NULL);
            CREATE TEMP TABLE categories (id bigint, user_id bigint, name text, path text);
            CREATE TEMP TABLE bills AS
                SELECT id::bigint, 1::bigint AS user_id, '2026-06-12 12:00Z'::timestamptz AS occurred_at,
                       'expense' AS transaction_type, -10000::bigint AS amount_cents,
                       NULL::text AS merchant, NULL::text AS description, NULL::text AS payment_method,
                       payload::jsonb AS standard_payload, NULL::text AS source_hash,
                       now() AS created_at, now() AS updated_at, account_id::bigint,
                       source_account_id::bigint, NULL::bigint AS target_account_id,
                       NULL::bigint AS transfer_target_account_id, NULL::bigint AS category_id,
                       false AS is_deleted
                FROM (VALUES
                    (1, NULL, NULL, '{"currency":" usd "}'),
                    (2, 12, 11, '{}'),
                    (3, 12, NULL, '{"currency":null}'),
                    (4, NULL, 11, '{"currency":"  "}'),
                    (5, NULL, NULL, '{}'),
                    (6, NULL, 11, '{"currency":"CNY"}'),
                    (7, NULL, 11, '{"currency":123}'),
                    (8, NULL, 11, '{"currency":"bad!"}'),
                    (9, NULL, 11, '{"currency":" usd "}')
                ) AS b(id, account_id, source_account_id, payload);
            CREATE TEMP TABLE transaction_templates AS
                SELECT id::bigint, 1::bigint AS user_id, 2 AS template_type, id::text AS name,
                       NULL::text AS description, 'expense' AS transaction_type, NULL::text AS category_id,
                       id::text AS source_account_id, NULL::text AS destination_account_id,
                       10000::bigint AS source_amount_minor_units, 0::bigint AS destination_amount_minor_units,
                       false AS hide_amount, '[]'::jsonb AS tag_ids, NULL::text AS comment,
                       'monthly' AS scheduled_frequency, 2 AS scheduled_frequency_type,
                       '2026-06-12' AS scheduled_start_date, NULL::text AS scheduled_end_date,
                       NULL::text AS scheduled_next_date, true AS enabled, false AS auto_create,
                       0 AS display_order, false AS hidden, 0 AS utc_offset, now() AS created_at, now() AS updated_at
                FROM generate_series(11, 14) AS t(id);
            "#,
        )
        .execute(&pool)
        .await?;

        // Account 13 belongs to another user: its currency must never suppress a candidate.
        for (bill_id, excluded) in [
            (1, Some("12")),
            (2, Some("12")),
            (3, Some("11")),
            (4, Some("12")),
            (5, None),
            (6, None),
            (7, None),
            (8, None),
            (9, Some("12")),
        ] {
            let result =
                get_postgres_bill_recurring_candidates(&pool, UserId::new(1).unwrap(), bill_id, 0)
                    .await?
                    .expect("bill");
            let mut actual: Vec<_> = result
                .candidates
                .iter()
                .map(|c| c["id"].as_str().unwrap())
                .collect();
            actual.sort_unstable();
            let expected: Vec<_> = ["11", "12", "13", "14"]
                .into_iter()
                .filter(|id| Some(*id) != excluded)
                .collect();
            assert_eq!(actual, expected, "bill {bill_id}");
        }
        Ok(())
    }
}
