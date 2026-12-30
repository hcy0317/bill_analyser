//! PostgreSQL-only repository foundations for the Bill Analyser Rust runtime.
//!
//! HTTP business routes use PostgreSQL as the sole authority and Weaviate for
//! vector recall.

// 中文导读：PostgreSQL repository 层，负责 schema 管理、user-scope 查询、row helper 和跨表写入边界。
// 维护重点：SQL 与数据行映射集中在本层，HTTP handler 不应复制查询逻辑或绕过事务 helper。

pub mod app_settings;
pub mod auth;
pub mod auth_credentials;
pub mod auth_desktop;
pub mod auth_postgres;
pub mod auth_registration;
pub mod auth_registration_defaults;
pub mod backup;
pub mod backup_postgres;
pub mod bills;
pub mod budgets;
mod category_governance;
mod category_path;
mod category_reference_coordination;
pub mod error;
mod import_catalog;
pub mod import_config;
pub mod import_stage2;
pub mod import_staging;
pub mod investment;
pub mod llm;
pub mod matching;
pub mod postgres;
pub mod recurring;
pub mod runtime;
pub mod runtime_cluster;
pub mod schedule_occurrences;
pub mod statistics;
mod stored_rule_expression;
pub mod taxonomy;
pub mod user_data;
pub mod user_scope;
pub mod vector_outbox;

pub use app_settings::{
    get_postgres_app_setting, get_postgres_app_setting_row, load_postgres_ocr_config_setting,
    normalize_ocr_config_for_storage, set_postgres_app_setting, store_postgres_ocr_config_setting,
    AppSettingDraft, AppSettingRow, OCR_CONFIG_SETTING_KEY,
};
pub use auth::{
    ApplicationCloudSettingDraft, ApplicationCloudSettingRow, AuthLogDraft, AuthLoginUserRow,
    AuthLogoutSessionRow, AuthRefreshSessionRow, AuthTokenUserRow, AuthUserProfileRow,
    AuthUserProfileUpdate, CreateTokenSessionDraft, ExternalAuthRow, LoginFailureUpdate,
    TokenSessionRow,
};
pub use auth_credentials::{peek_oidc_transaction, reserve_oidc_link_attempt};
pub use auth_postgres::{
    cleanup_postgres_expired_sessions, consume_postgres_two_factor_recovery_code,
    count_postgres_auth_events_since, count_postgres_recent_token_password_failures,
    create_and_bind_tailscale_oidc_user, create_postgres_auth_log,
    create_postgres_auth_log_under_event_limit, create_postgres_registered_user_with_defaults,
    create_postgres_token_session, delete_postgres_application_cloud_settings,
    delete_postgres_user_external_auth, disable_postgres_two_factor_and_clear_recovery_codes,
    enable_postgres_two_factor_with_recovery_codes_and_session,
    find_postgres_login_users_by_email_ci, get_postgres_active_refresh_session,
    get_postgres_active_session_id_by_token_hash, get_postgres_auth_token_user,
    get_postgres_auth_user_profile, get_postgres_auth_user_two_factor_enabled,
    get_postgres_authoritative_access_session_id, get_postgres_login_user_by_id,
    get_postgres_login_user_by_login_name, get_postgres_operation_password,
    get_postgres_user_external_auth, increment_postgres_failed_login,
    invalidate_other_postgres_user_sessions, invalidate_postgres_session_by_id,
    invalidate_postgres_session_by_token_hash, list_postgres_application_cloud_settings,
    list_postgres_user_external_auths, list_postgres_user_sessions,
    postgres_auth_account_belongs_to_user, postgres_auth_category_belongs_to_user,
    postgres_auth_email_exists, postgres_auth_email_exists_for_other_user,
    postgres_auth_username_exists, replace_postgres_two_factor_recovery_codes,
    rotate_postgres_refresh_token_session, set_postgres_user_email_verified,
    update_postgres_application_cloud_settings, update_postgres_auth_user_profile,
    update_postgres_auth_user_profile_with_auth_log, update_postgres_user_last_login,
    update_postgres_user_password_hash,
};
pub use auth_registration::{
    RegisterDefaultSeedPackage, RegisterDefaultSeedSummary, RegisterPresetCategory,
    RegisterPresetSubCategory, RegisterUserDraft, RegisterUserResult,
};
pub use backup::{
    BackupAuditLogDraft, BackupJobDraft, BackupJobRow, BackupRecordDraft, BackupRecordRow,
};
pub use backup_postgres::{
    create_or_update_postgres_backup_job, create_postgres_backup_audit_log_best_effort,
    list_postgres_backup_jobs, list_postgres_backup_records,
    update_postgres_backup_record_by_filename, upsert_postgres_backup_record,
};
pub use bills::postgres_reads::{
    batch_create_postgres_bills, batch_delete_postgres_bills, batch_update_postgres_bills,
    create_postgres_bill, delete_postgres_bill, get_first_postgres_account_id,
    get_postgres_bill_by_id, get_postgres_bill_tags, get_postgres_bill_tags_by_ids,
    get_postgres_reconciliation_account, list_postgres_bill_records_snapshot,
    list_postgres_reconciliation_bill_windows, list_postgres_reconciliation_categories,
    postgres_category_filters_for_ids, query_postgres_bills, resolve_postgres_category_by_id,
    sync_all_postgres_account_balances, update_postgres_bill, PostgresLedgerQueries,
    PostgresReconciliationAccount,
};
pub use bills::{
    AccountBalanceDiscrepancy, BatchUpdateBillsResult, BillCategoryFilter, BillCreateDraft,
    BillFilters, BillPage, BillRecord, BillRecurringBindResult, BillRecurringCandidates,
    BillUpdateDraft, PostgresReconciliationBillRow, PostgresReconciliationBillWindows,
    SyncAllAccountBalancesResult,
};
pub use budgets::postgres_reads::{
    create_postgres_budget, create_postgres_budget_execution_snapshots, delete_postgres_budget,
    export_postgres_budgets, get_postgres_budget_by_id, import_postgres_budgets,
    query_postgres_budget_execution_details, query_postgres_budget_execution_history,
    query_postgres_budget_forecast, query_postgres_budgets_for_listing, update_postgres_budget,
};
pub use budgets::{
    BudgetCreateDraft, BudgetExecutionFilters, BudgetFilters, BudgetForecastFilters, BudgetRecord,
    BudgetUpdateDraft,
};
pub use error::{DbError, DbResult};
pub use import_catalog::{
    load_import_account_catalog_records, load_import_category_catalog_records,
    ImportAccountCatalogRecord, ImportCategoryCatalogRecord,
};
pub use import_config::{
    delete_postgres_import_config, list_postgres_import_configs, match_postgres_import_config,
    save_postgres_import_config, ImportConfigRepositoryError,
};
pub use import_stage2::{
    load_import_stage2_account_rule_candidates, load_import_stage2_category_rule_records,
    load_import_stage2_context, load_import_stage2_learning_lifecycle_views,
    load_import_stage2_recurring_template_records, ImportStage2CategoryRuleRecord,
    ImportStage2ContextRows, ImportStage2LearningRuleRecord, ImportStage2RecurringTemplateRecord,
};
pub use import_staging::preview_source_directory::{
    get_import_preview_sources_by_session, ImportPreviewSourceSummary,
};
pub use import_staging::{
    apply_import_decision_group_command, apply_preview_learning_decision,
    apply_preview_llm_recommendation, apply_preview_patches_and_load_selected_if_current,
    apply_preview_patches_and_update_selection_by_query,
    apply_preview_patches_preserving_selection, apply_preview_transfer_decision,
    audit_import_preview_signal_read_parity, backfill_import_preview_signal_projection_batch,
    batch_update_preview_classification, claim_import_group_reclassification,
    clear_import_preview_materialization_state, clear_session_data, clear_user_import_staging_data,
    confirm_import_command, confirm_import_command_with_receipt_read_source,
    confirm_preview_to_bills, confirm_preview_to_bills_with_ack,
    confirm_versioned_import_command_with_receipt_read_source, count_preview_by_session,
    create_import_session, create_llm_memory_event, dedup_bill_from_parser_template,
    dedup_bills_from_parser_templates, finish_import_group_reclassification,
    get_decision_group_canonical_preview_rows, get_import_annotation_samples,
    get_import_decision_groups_by_session, get_import_group_reclassification_state,
    get_import_history_candidate_bills_for_session, get_import_history_materializations_by_session,
    get_import_learning_lifecycle_view, get_import_preview_categories_by_ids,
    get_import_preview_category_by_id, get_import_session, get_import_sources_by_session,
    get_import_standard_rows_by_session, get_llm_memory_events, get_parser_templates_by_session,
    get_preview_bill_by_id, get_preview_by_ids, get_preview_by_session,
    get_preview_filter_index_by_session, get_preview_page_by_session,
    get_trusted_llm_memory_events, get_unprocessed_templates_for_dedup,
    import_preview_row_needs_llm_identity, init_import_staging_schema,
    insert_import_decision_groups_batch, insert_import_history_materializations_batch,
    insert_parser_template, insert_parser_templates_batch, insert_preview_bill,
    insert_preview_bills_batch, insert_preview_bills_batch_with_base_rows,
    list_recoverable_import_sessions, mark_unprocessed_parser_templates_processed_for_session,
    parser_template_draft_from_standard_bill, parser_template_drafts_from_standard_bills,
    patch_preview_selection, prepare_bounded_import_preview_action, preview_draft_from_dedup_bill,
    preview_draft_from_history_duplicate, preview_draft_from_history_transfer,
    preview_drafts_from_dedup_bills, preview_id_snapshot_hash,
    promote_import_preview_rows_to_learning, publish_stage2_preview_batch,
    query_preview_page_by_session, record_formal_bill_learning_feedback,
    record_import_learning_lifecycle_feedback, replace_preview_selection_with_patches,
    reset_session_preview_selection, review_preview_llm_recommendation,
    save_import_annotation_samples, set_import_decision_materialization_failed,
    set_import_decision_materialization_status, stage_import_parser_templates,
    stage_import_parser_templates_with_sources, update_import_session_status,
    update_parser_template_status, update_preview_bill, update_preview_bills_batch,
    update_preview_recurring_match_decision, update_preview_selection,
    update_session_preview_selection_by_query, ClearSessionDataResult, ConfirmCommand,
    ConfirmOutcome, ConfirmPreviewResult, ConfirmReceiptReadSource, ConfirmTimeEffect,
    FormalBillLearningInput, ImportAnnotationSampleDraft, ImportAnnotationSampleRow,
    ImportDecisionGroupCommand, ImportDecisionGroupCommandResult, ImportDecisionGroupDraft,
    ImportDecisionGroupMemberDraft, ImportDecisionGroupMemberRow, ImportDecisionGroupMutation,
    ImportDecisionGroupRow, ImportDecisionPreviewVersion, ImportHistoryBillRow,
    ImportHistoryDuplicatePreviewInput, ImportHistoryMaterializationDraft,
    ImportHistoryMaterializationRow, ImportHistoryRewriteAcknowledgement,
    ImportHistoryRewriteAcknowledgementOperation, ImportHistoryTransferPreviewInput,
    ImportLearningLifecycleRecordInput, ImportLearningLifecycleView, ImportLearningPromoteSummary,
    ImportParseStagingResult, ImportParserTemplateDraft, ImportParserTemplateRow,
    ImportPreviewActionPreflushResult, ImportPreviewBaseRow, ImportPreviewBoundedAction,
    ImportPreviewBoundedRows, ImportPreviewBoundedScope, ImportPreviewCategoryLookup,
    ImportPreviewClassificationUpdate, ImportPreviewConditionalSelectionCommand,
    ImportPreviewCounts, ImportPreviewDecision, ImportPreviewDecisionResult, ImportPreviewDraft,
    ImportPreviewExpectedSource, ImportPreviewExpectedState, ImportPreviewFacetEntry,
    ImportPreviewFacets, ImportPreviewFilterIndexRow, ImportPreviewLearningApply,
    ImportPreviewLlmApplyRequest, ImportPreviewLlmDecisionResult, ImportPreviewLlmEligibility,
    ImportPreviewLlmReviewRequest, ImportPreviewLlmSuggestion, ImportPreviewMetadata,
    ImportPreviewPageRequest, ImportPreviewPageResult, ImportPreviewPatch, ImportPreviewPatchField,
    ImportPreviewPatchValue, ImportPreviewQueryFilters, ImportPreviewRecurringCandidate,
    ImportPreviewRecurringMatchUpdate, ImportPreviewRow, ImportPreviewSelectionMode,
    ImportPreviewSelectionMutationResult, ImportPreviewSelectionTarget,
    ImportPreviewSignalBackfillBatchReport, ImportPreviewSignalReadParityReport,
    ImportSessionDraft, ImportSessionRow, ImportSessionStatusUpdate, ImportSourceDraft,
    ImportSourceRow, ImportStandardRow, ImportStandardRowDraft, LlmMemoryEventDraft,
    LlmMemoryEventRow, Stage2PreviewBatchResult, IMPORT_PREVIEW_SIGNAL_BACKFILL_MAX_BATCH_SIZE,
};
pub use llm::{
    accept_postgres_llm_candidate, activate_postgres_llm_config, count_postgres_llm_candidates,
    create_postgres_llm_candidate, create_postgres_llm_config, default_llm_runtime_config,
    delete_postgres_llm_config, effective_postgres_llm_config_from_saved,
    get_postgres_active_llm_config, get_postgres_llm_candidate_by_id, get_postgres_llm_config,
    has_postgres_llm_account_rule_candidate_duplicate, has_postgres_llm_rule_candidate_duplicate,
    list_postgres_llm_candidates, list_postgres_llm_configs,
    list_postgres_llm_rule_synthesis_bills, reject_postgres_llm_candidate,
    update_postgres_llm_candidate_status, update_postgres_llm_config, LlmCandidateDraft,
    LlmConfigDraft, LlmConfigUpdate, LlmRuleSynthesisBill,
};
pub use matching::postgres_reads::{
    create_postgres_manual_matching_pair, delete_postgres_manual_matching_pair,
    query_postgres_matching_bill_candidates_payload, query_postgres_matching_bill_feedback_payload,
    query_postgres_matching_pairs_payload, query_postgres_matching_session_candidates_payload,
    query_postgres_reconciliation_candidates_payload,
};
pub use matching::{
    MatchingRuntimeError, PreviewMatchingActionRequest, ReconciliationCandidateFilters,
};
pub use postgres::{
    embedded_postgres_migration_versions, is_transient_postgres_migration_error,
    postgres_initial_schema_path, postgres_migration_manifest, postgres_migrations_dir,
    run_postgres_migrations, run_postgres_migrations_with_retry, PostgresMigrationDescriptor,
    PostgresPool, StartupMigrationRetryPolicy, DEFAULT_STARTUP_MIGRATION_RETRY_BUDGET_SECS,
    MAX_STARTUP_MIGRATION_RETRY_BUDGET_SECS, POSTGRES_INITIAL_SCHEMA_FILE,
    POSTGRES_MIGRATIONS_RELATIVE_DIR,
};
pub use recurring::{
    accept_postgres_recurring_suggestion, bind_postgres_bill_to_recurring,
    count_postgres_recurring_suggestions, detect_and_save_postgres_recurring_suggestions,
    get_postgres_bill_recurring_candidates, get_postgres_bills_linked_to_recurring,
    list_postgres_recent_bills_for_recurring_detection, list_postgres_recurring_suggestions,
    reject_postgres_recurring_suggestion, unbind_postgres_bill_from_recurring,
    RecurringSuggestionSaveSummary,
};
pub use runtime::{DatabaseRuntimeConfig, DatabaseRuntimeProvider, PostgresRepositoryRuntime};
pub use statistics::{
    delete_postgres_user_custom_exchange_rate, find_postgres_statistics_all_date_range,
    get_postgres_statistics_user_default_currency, list_postgres_user_custom_exchange_rates,
    query_postgres_asset_trends_payload, query_postgres_calendar_events_payload,
    query_postgres_category_pie_payload, query_postgres_category_statistics_payload,
    query_postgres_category_trends_payload, query_postgres_filtered_transaction_amount_period,
    query_postgres_insight_anomaly_summary_payload, query_postgres_net_worth_payload,
    query_postgres_statistics_analyzer_category_payload,
    query_postgres_statistics_analyzer_comparison_payload,
    query_postgres_statistics_analyzer_report_payload,
    query_postgres_statistics_analyzer_trends_payload, query_postgres_top_merchants_payload,
    query_postgres_transaction_amount_period, query_postgres_transaction_amount_windows,
    upsert_postgres_user_custom_exchange_rate, StatisticsAllDateRange, StatisticsBillFilters,
    TransactionAmountExclusions, TransactionAmountWindow, UserCustomExchangeRateUpsert,
};
pub use taxonomy::account_rules::AccountRuleRecord;
pub use taxonomy::category_rules::CategoryRuleRecord;
pub use taxonomy::postgres_reads::{
    create_postgres_account, create_postgres_account_audit_event, create_postgres_category,
    create_postgres_category_rule, delete_postgres_account,
    delete_postgres_categories_by_main_category, delete_postgres_category,
    get_postgres_account_by_id, get_postgres_category_by_id, get_postgres_category_by_name,
    get_postgres_sub_accounts, list_postgres_category_rules, update_postgres_account,
    update_postgres_account_display_orders, update_postgres_category,
    update_postgres_category_display_order, update_postgres_category_rule,
    update_postgres_main_category_name, AccountAuditEventDraft, CategoryRuleUpdateOutcome,
};
pub use user_data::{
    clear_postgres_user_data, clear_postgres_user_transactions,
    create_postgres_user_data_audit_event, get_postgres_user_data_statistics,
    list_postgres_user_data_categories, load_postgres_user_data_export, PostgresUserDataAuditEvent,
    UserDataClearAllResult, UserDataExportBundle, UserDataExportCategory,
};
pub use user_scope::UserScope;
pub use vector_outbox::{
    claim_pending_vector_outbox_events, enqueue_vector_outbox_event,
    has_import_learning_feature_vector_sources, import_learning_feature_owner,
    load_import_learning_feature_vector_sources, load_import_learning_feature_vector_sources_after,
    load_import_learning_feature_vector_sources_by_ids,
    load_import_learning_vector_recall_availability, mark_vector_outbox_event_failed,
    mark_vector_outbox_event_succeeded, ImportLearningFeatureVectorSource,
    ImportLearningVectorRecallAvailability, VectorOutboxEvent, VectorOutboxEventDraft,
    VECTOR_OUTBOX_STATUS_COMPLETED, VECTOR_OUTBOX_STATUS_FAILED, VECTOR_OUTBOX_STATUS_PENDING,
    VECTOR_OUTBOX_STATUS_PROCESSING,
};
