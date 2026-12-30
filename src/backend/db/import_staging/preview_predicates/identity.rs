fn push_annotation_predicate(query: &mut QueryBuilder<'_, Postgres>, alias: &str, value: &str) {
    match value {
        "needs-review" => {
            query.push(" AND ");
            push_preview_current_review_condition(query, alias);
        }
        "no-issues" => {
            query.push(" AND NOT ");
            push_preview_current_review_condition(query, alias);
        }
        _ => {
            query.push(" AND ");
            query.push(alias);
            query.push(".preview_payload#>>'{preview_matching_feedback,annotation}' ILIKE ");
            query.push_bind(like_pattern(value));
        }
    }
}

fn push_preview_selection_target_predicates(
    query: &mut QueryBuilder<'_, Postgres>,
    target: ImportPreviewSelectionTarget,
    alias: &str,
) {
    match target {
        ImportPreviewSelectionTarget::All => {}
        ImportPreviewSelectionTarget::Valid => {
            query.push(" AND NOT ");
            push_preview_current_review_condition(query, alias);
        }
        ImportPreviewSelectionTarget::NeedsReview => {
            query.push(" AND ");
            push_preview_current_review_condition(query, alias);
        }
    }
}

fn push_preview_current_review_condition(query: &mut QueryBuilder<'_, Postgres>, alias: &str) {
    query.push("(");
    push_preview_missing_category_condition(query, alias);
    query.push(" OR ");
    push_preview_missing_source_account_condition(query, alias);
    query.push(" OR ");
    push_preview_missing_destination_account_condition(query, alias);
    query.push(" OR ");
    push_preview_same_transfer_accounts_condition(query, alias);
    query.push(" OR ");
    push_preview_identity_feedback_condition(query, alias);
    query.push(" OR ");
    push_preview_unknown_signal_status_condition(query, alias);
    query.push(")");
}

fn push_preview_current_review_condition_with_joins(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
    matching_feedback_expr: &str,
) {
    query.push("((");
    push_preview_category_required_type_condition(query, alias);
    query.push(" AND (");
    query.push(alias);
    query.push(".category_id IS NULL OR c.id IS NULL OR (");
    push_preview_category_type_mismatch_condition(query, alias, "c");
    query.push(" AND NOT ");
    push_preview_manual_category_ownership_from_matching_feedback_condition(
        query,
        matching_feedback_expr,
    );
    query.push(")");
    query.push(")) OR (");
    query.push(alias);
    query.push(".account_id IS NULL OR source_account.id IS NULL) OR (");
    push_preview_destination_account_type_condition(query, alias);
    query.push(" AND (");
    query.push(alias);
    query.push(".transfer_target_account_id IS NULL OR target_account.id IS NULL)) OR ");
    push_preview_same_transfer_accounts_condition(query, alias);
    query.push(" OR ");
    push_preview_identity_feedback_from_matching_feedback_condition(
        query,
        matching_feedback_expr,
    );
    query.push(" OR ");
    push_preview_unknown_signal_status_from_matching_feedback_condition(
        query,
        matching_feedback_expr,
    );
    query.push(")");
}

fn push_preview_identity_feedback_from_matching_feedback_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    matching_feedback_expr: &str,
) {
    query.push("COALESCE((jsonb_typeof(");
    query.push(matching_feedback_expr);
    query.push("#>'{identity_validation,issues}') = 'array' AND jsonb_array_length(");
    query.push(matching_feedback_expr);
    query.push("#>'{identity_validation,issues}') > 0), false)");
}

fn push_preview_identity_feedback_condition(query: &mut QueryBuilder<'_, Postgres>, alias: &str) {
    query.push("COALESCE((jsonb_typeof(");
    query.push(alias);
    query.push(".preview_payload#>'{preview_matching_feedback,identity_validation,issues}') = 'array' AND jsonb_array_length(");
    query.push(alias);
    query.push(".preview_payload#>'{preview_matching_feedback,identity_validation,issues}') > 0), false)");
}

fn push_preview_missing_category_condition(query: &mut QueryBuilder<'_, Postgres>, alias: &str) {
    query.push("(");
    push_preview_category_required_type_condition(query, alias);
    query.push(" AND ");
    query.push("(");
    query.push(alias);
    query.push(".category_id IS NULL OR NOT EXISTS (SELECT 1 FROM categories c WHERE c.user_id = ");
    query.push(alias);
    query.push(".user_id AND c.id = ");
    query.push(alias);
    query.push(".category_id AND c.is_active = true) OR EXISTS (SELECT 1 FROM categories c WHERE c.user_id = ");
    query.push(alias);
    query.push(".user_id AND c.id = ");
    query.push(alias);
    query.push(".category_id AND c.is_active = true AND ");
    push_preview_category_type_mismatch_condition(query, alias, "c");
    query.push(" AND NOT ");
    push_preview_manual_category_ownership_condition(query, alias);
    query.push(")))");
}

fn push_preview_manual_category_ownership_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
) {
    query.push("COALESCE((");
    query.push(alias);
    query.push(".preview_payload#>'{preview_matching_feedback,annotation,manual_fields,category_id}') = 'true'::jsonb, false)");
}

fn push_preview_manual_category_ownership_from_matching_feedback_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    matching_feedback_expr: &str,
) {
    query.push("COALESCE((");
    query.push(matching_feedback_expr);
    query.push("#>'{annotation,manual_fields,category_id}') = 'true'::jsonb, false)");
}

fn push_preview_missing_source_account_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
) {
    query.push("(");
    query.push(alias);
    query.push(".account_id IS NULL OR NOT EXISTS (SELECT 1 FROM accounts a WHERE a.user_id = ");
    query.push(alias);
    query.push(".user_id AND a.id = ");
    query.push(alias);
    query.push(".account_id AND a.is_active = true))");
}

fn push_preview_missing_destination_account_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
) {
    query.push("(");
    push_preview_destination_account_type_condition(query, alias);
    query.push(" AND (");
    query.push(alias);
    query.push(".transfer_target_account_id IS NULL OR NOT EXISTS (SELECT 1 FROM accounts a WHERE a.user_id = ");
    query.push(alias);
    query.push(".user_id AND a.id = ");
    query.push(alias);
    query.push(".transfer_target_account_id AND a.is_active = true)))");
}

fn push_preview_same_transfer_accounts_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
) {
    query.push("(");
    push_preview_destination_account_type_condition(query, alias);
    query.push(" AND ");
    query.push(alias);
    query.push(".account_id IS NOT NULL AND ");
    query.push(alias);
    query.push(".transfer_target_account_id IS NOT NULL AND ");
    query.push(alias);
    query.push(".account_id = ");
    query.push(alias);
    query.push(".transfer_target_account_id)");
}

fn push_preview_category_required_type_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
) {
    push_preview_type_condition(query, alias, TransactionType::ALL);
}

fn push_preview_destination_account_type_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
) {
    push_preview_type_condition(
        query,
        alias,
        TransactionType::ALL.into_iter().filter(|kind| kind.requires_destination_account()),
    );
}

fn push_preview_type_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
    kinds: impl IntoIterator<Item = TransactionType>,
) {
    query.push("lower(");
    query.push(sanitize_sql_alias(alias));
    // Storage predicate deliberately does not trim; preserve SQL legacy matching.
    query.push(".transaction_type) = ANY(");
    query.push_bind(kinds.into_iter().flat_map(TransactionType::backend_aliases).collect::<Vec<_>>());
    query.push(")");
}

fn push_preview_category_type_mismatch_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    preview_alias: &str,
    category_alias: &str,
) {
    let category_alias = sanitize_sql_alias(category_alias);
    query.push("NOT (");
    query.push(category_alias);
    query.push(".category_type IS NULL OR trim(");
    query.push(category_alias);
    query.push(".category_type) = '' OR lower(");
    query.push(category_alias);
    query.push(".category_type) IN ('0', '1', 'all', '通用')");
    for kind in TransactionType::ALL {
        let [_, storage, numeric] = kind.backend_aliases();
        query.push(" OR (lower(");
        query.push(category_alias);
        // Category storage admits English names and numeric legacy values, not localized labels.
        query.push(".category_type) = ANY(");
        query.push_bind(vec![storage, numeric]);
        query.push(") AND ");
        push_preview_type_condition(query, preview_alias, [kind]);
        query.push(")");
    }
    query.push(")");
}

fn sanitize_sql_alias(alias: &str) -> &str {
    match alias {
        "p" | "c" | "a" => alias,
        _ => "p",
    }
}

fn push_preview_account_filter_invalid_condition(
    query: &mut QueryBuilder<'_, Postgres>,
    alias: &str,
) {
    query.push("(");
    push_preview_missing_source_account_condition(query, alias);
    query.push(" OR ");
    push_preview_missing_destination_account_condition(query, alias);
    query.push(" OR ");
    push_preview_same_transfer_accounts_condition(query, alias);
    query.push(")");
}

fn push_preview_empty_parser_tags_condition(query: &mut QueryBuilder<'_, Postgres>, alias: &str) {
    query.push("(NOT EXISTS (SELECT 1 FROM jsonb_array_elements_text(CASE WHEN jsonb_typeof(");
    query.push(alias);
    query.push(".preview_payload->'preview_parser_tags') = 'array' THEN ");
    query.push(alias);
    query.push(".preview_payload->'preview_parser_tags' ELSE '[]'::jsonb END) AS parser_tag(value) WHERE btrim(parser_tag.value, ");
    query.push_bind(IMPORT_PREVIEW_SIGNAL_TRIM_CHARS);
    query.push(") <> ''))");
}
