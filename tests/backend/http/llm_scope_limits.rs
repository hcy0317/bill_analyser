use std::{
    error::Error,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode},
    routing::post,
    Json, Router,
};
use bill_analyser_core::UserId;
use bill_analyser_db::{
    create_import_session, get_preview_bill_by_id, insert_preview_bills_batch,
    preview_id_snapshot_hash, ImportPreviewDraft, ImportPreviewQueryFilters, ImportSessionDraft,
};
use bill_analyser_http::{
    import_routes::{
        llm_analyze_transactions_runtime_handler, llm_preview_recommend_runtime_handler,
    },
    HttpAppState, HttpShellConfig,
};
use serde_json::{json, Value};

#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

type TestResult = Result<(), Box<dyn Error>>;
static NEXT_USER: AtomicI64 = AtomicI64::new(700_000);
static TEST_PROVIDER_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn automatic_and_unverified_memory_never_becomes_prompt_feedback() -> TestResult {
    let f = fixture(1).await?;
    sqlx::query("INSERT INTO llm_memory_events(user_id,event_type,decision,suggested_main_category,metadata) VALUES($1,'preview_review','accept','HUMAN-PROVEN',$2::jsonb)")
        .bind(f.user.get() as i64).bind(json!({"producer":"preview_review","actor":"user","evidence_state":"active"}).to_string()).execute(&f.db.pool).await?;
    for event_type in ["preview_generated", "preview_apply", "preview_review"] {
        sqlx::query("INSERT INTO llm_memory_events(user_id,event_type,decision,suggested_main_category) SELECT $1,$2,'accept','UNVERIFIED-AUTO' FROM generate_series(1,21)")
            .bind(f.user.get() as i64).bind(event_type).execute(&f.db.pool).await?;
    }
    let (calls, server) = fake_provider(&f).await?;
    let (status, body) = request(&f, all_matching(), json!([]), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let prompt = calls.lock().unwrap()[0]["prompt"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(prompt.contains("HUMAN-PROVEN"));
    assert!(!prompt.contains("UNVERIFIED-AUTO"));
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-user-id",
        HeaderValue::from_str(&f.user.get().to_string())?,
    );
    headers.insert(
        "x-bill-analyser-trusted-user-secret",
        HeaderValue::from_static("llm-scope-test-only"),
    );
    let response = bill_analyser_http::import_routes::llm_rule_synthesis_runtime_handler(
        State(f.state.clone()),
        headers,
        "{}".into(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let summary: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await?)?;
    let feedback = &summary["data"]["knowledge_summary_pack"]["recent_llm_feedback"];
    assert_eq!(feedback.as_array().unwrap().len(), 1);
    assert_eq!(feedback[0]["suggested_main_category"], "HUMAN-PROVEN");
    assert_eq!(
        bill_analyser_db::get_llm_memory_events(&f.db.pool, f.user, None, 100)?.len(),
        64,
        "raw audit history is retained"
    );
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn model_round_trip_cannot_overwrite_a_newer_manual_row_or_create_accept_evidence(
) -> TestResult {
    let f = fixture(1).await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'model-bank','CNY') RETURNING id",
    )
    .bind(f.user.get() as i64)
    .fetch_one(&f.db.pool)
    .await?;
    let gate = Arc::new((tokio::sync::Notify::new(), tokio::sync::Notify::new()));
    let answer =
        json!([{"preview_id":f.ids[0],"resolved_source_account_id":account,"confidence":0.9}]);
    let (_, server) =
        fake_provider_gated(&f, answer.to_string(), StatusCode::OK, Some(gate.clone())).await?;
    let edit = async {
        tokio::time::timeout(Duration::from_secs(15), gate.0.notified())
            .await
            .unwrap();
        let patch = bill_analyser_db::ImportPreviewPatch::new(f.ids[0])
            .with_expected_row_version(1)
            .with_change(
                bill_analyser_db::ImportPreviewPatchField::Description,
                bill_analyser_db::ImportPreviewPatchValue::Text("manual wins".into()),
            );
        bill_analyser_db::replace_preview_selection_with_patches(
            &f.db.pool,
            &f.session,
            f.user,
            &[patch],
        )
        .unwrap();
        gate.1.notify_one();
    };
    let ((status, body), ()) = tokio::join!(request(&f, all_matching(), json!([]), false), edit);
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "PREVIEW_ROW_VERSION_CONFLICT");
    assert_eq!(body["data"]["expected_row_version"], 1);
    assert_eq!(body["data"]["actual_row_version"], 2);
    assert_eq!(
        body["data"]["previewItem"]["preview_description"],
        "manual wins"
    );
    let row = get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?.unwrap();
    assert_eq!(row.version, 2);
    assert_eq!(row.preview_description, "manual wins");
    assert!(row.preview_source_account_id.is_none());
    let events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM llm_memory_events WHERE user_id=$1")
        .bind(f.user.get() as i64)
        .fetch_one(&f.db.pool)
        .await?;
    assert_eq!(events, 0);
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn late_model_result_cannot_revive_a_reviewed_deleted_or_terminal_preview() -> TestResult {
    for mode in ["reject", "confirm", "cancel", "delete", "inactive"] {
        let f = fixture(1).await?;
        let account: i64 = sqlx::query_scalar(
            "INSERT INTO accounts(user_id,name,currency) VALUES($1,'bank','CNY') RETURNING id",
        )
        .bind(f.user.get() as i64)
        .fetch_one(&f.db.pool)
        .await?;
        if mode == "reject" {
            sqlx::query("UPDATE import_preview_rows SET preview_payload=jsonb_set(preview_payload,'{preview_matching_feedback}','{\"llm\":{\"review_status\":\"pending\"}}') WHERE id=$1").bind(f.ids[0]).execute(&f.db.pool).await?;
        }
        let gate = Arc::new((tokio::sync::Notify::new(), tokio::sync::Notify::new()));
        let answer =
            json!([{"preview_id":f.ids[0],"resolved_source_account_id":account,"confidence":0.9}]);
        let (_, server) =
            fake_provider_gated(&f, answer.to_string(), StatusCode::OK, Some(gate.clone())).await?;
        let mutate = async {
            tokio::time::timeout(Duration::from_secs(15), gate.0.notified())
                .await
                .unwrap();
            match mode {
                "reject" => {
                    bill_analyser_db::review_preview_llm_recommendation(
                        &f.db.pool,
                        &bill_analyser_db::ImportPreviewLlmReviewRequest {
                            session_id: &f.session,
                            preview_id: f.ids[0],
                            user_id: f.user,
                            decision: bill_analyser_db::ImportPreviewDecision::Reject,
                            suggestion: None,
                            user_correction_category: None,
                            user_correction_account: None,
                            expected_state: Some(&bill_analyser_db::ImportPreviewExpectedState {
                                expected_row_version: Some(1),
                                ..Default::default()
                            }),
                        },
                    )
                    .unwrap();
                }
                "confirm" => {
                    sqlx::query(
                        "UPDATE import_sessions SET status='confirmed' WHERE session_key=$1",
                    )
                    .bind(&f.session)
                    .execute(&f.db.pool)
                    .await
                    .unwrap();
                }
                "cancel" => {
                    sqlx::query("DELETE FROM import_sessions WHERE session_key=$1")
                        .bind(&f.session)
                        .execute(&f.db.pool)
                        .await
                        .unwrap();
                }
                "delete" => {
                    sqlx::query("DELETE FROM import_preview_rows WHERE id=$1")
                        .bind(f.ids[0])
                        .execute(&f.db.pool)
                        .await
                        .unwrap();
                }
                _ => {
                    sqlx::query("UPDATE accounts SET is_active=false WHERE id=$1")
                        .bind(account)
                        .execute(&f.db.pool)
                        .await
                        .unwrap();
                }
            }
            gate.1.notify_one();
        };
        let ((status, body), ()) =
            tokio::join!(request(&f, all_matching(), json!([]), false), mutate);
        assert_eq!(
            status,
            if mode == "inactive" {
                StatusCode::UNPROCESSABLE_ENTITY
            } else {
                StatusCode::CONFLICT
            },
            "{mode}: {body}"
        );
        assert_eq!(body["data"]["processed_count"], 0);
        let events = bill_analyser_db::get_llm_memory_events(&f.db.pool, f.user, None, 20)?;
        assert!(events
            .iter()
            .all(|event| event.event_type == "preview_review"
                && event.decision.as_deref() == Some("reject")));
        if mode == "reject" {
            assert_eq!(
                get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?
                    .unwrap()
                    .preview_matching_feedback["llm"]["review_status"],
                "rejected"
            );
        }
        server.abort();
        f.db.cleanup().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn model_snapshot_is_captured_after_successful_draft_preflush() -> TestResult {
    let f = fixture(1).await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'bank','CNY') RETURNING id",
    )
    .bind(f.user.get() as i64)
    .fetch_one(&f.db.pool)
    .await?;
    let answer =
        json!([{"preview_id":f.ids[0],"resolved_source_account_id":account,"confidence":0.9}]);
    let (_, server) = fake_provider_answer(&f, answer.to_string(), StatusCode::OK).await?;
    let updates = json!([{"id":f.ids[0],"expected_row_version":1,"preview_type":"支出","preview_amount_cents":100,"preview_description":"preflushed"}]);
    let (status, body) = request(&f, all_matching(), updates, false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let row = get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?.unwrap();
    assert_eq!(row.version, 3);
    let events = bill_analyser_db::get_llm_memory_events(&f.db.pool, f.user, None, 20)?;
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].metadata.as_ref().unwrap()["request_row_version"],
        2
    );
    assert!(events[0].decision.is_none());
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bounded_provider_preserves_persisted_classification_contract() -> TestResult {
    let f = fixture(0).await?;
    let bill_id: i64 = sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,merchant,description) VALUES($1,now(),100,'expense','expense','fixture','coffee') RETURNING id")
        .bind(f.user.get() as i64).fetch_one(&f.db.pool).await?;
    let answer = json!([{"bill_id":bill_id,"main_category":"Food","sub_category":"Coffee","confidence":0.9}]);
    let (calls, server) = fake_provider_answer(&f, answer.to_string(), StatusCode::OK).await?;
    let (status, body) = request_payload(&f, json!({"bill_ids":[bill_id],"limit":20}), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["candidates_created"], 1);
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn text_budget_rejects_before_provider_and_invalid_json_does_not_retry() -> TestResult {
    let f = fixture(1).await?;
    sqlx::query("UPDATE import_preview_rows SET preview_payload=jsonb_set(preview_payload,'{preview_description}',to_jsonb($1::TEXT)) WHERE id=$2")
        .bind("界".repeat(12_000)).bind(f.ids[0]).execute(&f.db.pool).await?;
    let (calls, server) = fake_provider(&f).await?;
    let (status, body) = request(&f, all_matching(), json!([]), false).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "LLM_INPUT_TOKEN_LIMIT");
    assert_eq!(body["data"]["remaining_count"], 1);
    assert!(calls.lock().unwrap().is_empty());
    server.abort();
    f.db.cleanup().await?;
    let f = fixture(1).await?;
    let (calls, server) = fake_provider_answer(&f, "not-json".into(), StatusCode::OK).await?;
    let (status, body) = request(&f, all_matching(), json!([]), false).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["data"]["processed_count"], 0);
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert_eq!(
        get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?
            .unwrap()
            .version,
        1
    );
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scoped_filters_preserve_membership_and_reject_foreign_drafts_or_sessions() -> TestResult {
    let mut f = fixture(2).await?;
    sqlx::query("UPDATE import_preview_rows SET description='outside',preview_payload=jsonb_set(preview_payload,'{preview_description}','\"outside\"') WHERE id=$1").bind(f.ids[1]).execute(&f.db.pool).await?;
    let scope = matching_scope(ImportPreviewQueryFilters {
        description: Some("original".into()),
        ..ImportPreviewQueryFilters::default()
    });
    let (calls, server) = fake_provider(&f).await?;
    let patch = |id, description| json!([{"id":id,"expected_row_version":1,"preview_amount_cents":100,"preview_type":"支出","preview_description":description}]);
    let (status, body) = request(&f, scope.clone(), patch(f.ids[1], "original"), false).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = request(&f, scope, patch(f.ids[0], "changed outside filter"), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["eligible_count"], 1);
    assert!(calls.lock().unwrap()[0]["prompt"]
        .as_str()
        .unwrap()
        .contains("changed outside filter"));
    assert_eq!(
        get_preview_bill_by_id(&f.db.pool, f.ids[1], f.user)?
            .unwrap()
            .version,
        1
    );
    let user = f.user;
    f.user = UserId::new(user.get() + 100_000)?;
    let (status, _) = request(&f, all_matching(), json!([]), false).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    f.user = user;
    sqlx::query("UPDATE import_sessions SET status='confirmed' WHERE session_key=$1")
        .bind(&f.session)
        .execute(&f.db.pool)
        .await?;
    let (status, _) = request(&f, all_matching(), json!([]), false).await;
    assert!(!status.is_success());
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_valid_recommendation_reports_only_the_completed_row() -> TestResult {
    let f = fixture(2).await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'bank','CNY') RETURNING id",
    )
    .bind(f.user.get() as i64)
    .fetch_one(&f.db.pool)
    .await?;
    let response = json!([{"preview_id":f.ids[0],"suggested_type":"支出","resolved_source_account_id":account,"confidence":0.95,"reason":"fixture"}]);
    let (calls, server) = fake_provider_answer(&f, response.to_string(), StatusCode::OK).await?;
    let (status, body) = request(&f, all_matching(), json!([]), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["selected_count"], 2);
    assert_eq!(body["data"]["processed_count"], 1);
    assert_eq!(body["data"]["remaining_count"], 1);
    assert_eq!(
        get_preview_bill_by_id(&f.db.pool, f.ids[1], f.user)?
            .unwrap()
            .version,
        1
    );
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

struct Fixture {
    db: postgres_test_support::IsolatedPostgres,
    state: HttpAppState,
    user: UserId,
    session: String,
    ids: Vec<i64>,
}

async fn fixture(count: usize) -> Result<Fixture, Box<dyn Error>> {
    let id = NEXT_USER.fetch_add(1, Ordering::Relaxed);
    let prefix = format!("llm_scope_{}_{}", std::process::id(), id);
    let db = postgres_test_support::isolated_postgres_database(&prefix)
        .await?
        .ok_or("isolated test PostgreSQL required")?;
    sqlx::query("INSERT INTO users (id,username) VALUES ($1,$2)")
        .bind(id)
        .bind(format!("scope-{id}"))
        .execute(&db.pool)
        .await?;
    let user = UserId::new(id as u64)?;
    let session = format!("scope-{id}");
    create_import_session(
        &db.pool,
        &ImportSessionDraft {
            session_id: session.clone(),
            user_id: user,
            file_count: 1,
        },
    )?;
    let draft = ImportPreviewDraft {
        preview_date: "2026-10-03 10:00:00".into(),
        preview_type: "支出".into(),
        preview_amount_cents: 100,
        preview_selected: true,
        preview_description: "original".into(),
        ..ImportPreviewDraft::default()
    };
    insert_preview_bills_batch(&db.pool, &session, user, &vec![draft; count])?;
    let ids = sqlx::query_scalar("SELECT id FROM import_preview_rows WHERE user_id=$1 ORDER BY id")
        .bind(id)
        .fetch_all(&db.pool)
        .await?;
    bill_analyser_db::update_preview_selection(&db.pool, &ids, true, user)?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&format!("/{}", db.db_name));
    let config = HttpShellConfig::new("", Duration::from_secs(3), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_trusted_user_header_secret("llm-scope-test-only");
    Ok(Fixture {
        db,
        state: HttpAppState::new(config)?,
        user,
        session,
        ids,
    })
}

fn all_matching() -> Value {
    matching_scope(ImportPreviewQueryFilters::default())
}

fn matching_scope(filters: ImportPreviewQueryFilters) -> Value {
    let hash = serde_json::to_string(&filters)
        .unwrap()
        .bytes()
        .fold(2_166_136_261_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
        });
    json!({"kind":"all_matching", "filters":filters, "filter_hash":format!("fnv1a32:{hash:08x}")})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_and_outside_scopes_never_write_and_duplicate_ids_count_once() -> TestResult {
    let f = fixture(2).await?;
    let (calls, server) = fake_provider(&f).await?;
    let patch = json!([{"id":f.ids[1],"expected_row_version":1,"preview_amount_cents":100,"preview_type":"支出","preview_description":"changed"}]);
    let cases = [
        (
            json!({"kind":"selected","selection_hash":"stale"}),
            StatusCode::CONFLICT,
        ),
        (
            json!({"kind":"all_matching","filters":ImportPreviewQueryFilters::default(),"filter_hash":"stale"}),
            StatusCode::CONFLICT,
        ),
        (
            json!({"kind":"explicit_selected","preview_ids":[f.ids[0]]}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"kind":"explicit_selected","preview_ids":[99999999]}),
            StatusCode::BAD_REQUEST,
        ),
    ];
    for (scope, expected) in cases {
        let (status, body) = request(&f, scope, patch.clone(), false).await;
        assert_eq!(status, expected, "{body}");
        assert_eq!(
            get_preview_bill_by_id(&f.db.pool, f.ids[1], f.user)?
                .unwrap()
                .version,
            1
        );
    }
    assert!(calls.lock().unwrap().is_empty());
    let (status, body) = request(
        &f,
        json!({"kind":"explicit_selected","preview_ids":[f.ids[0],f.ids[0]]}),
        json!([]),
        false,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["selected_count"], 1);
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bounded_preflush_rolls_back_on_conflict_and_keeps_the_requested_rows() -> TestResult {
    let f = fixture(2).await?;
    let (calls, server) = fake_provider(&f).await?;
    let updates = json!([
        {"id":f.ids[0],"expected_row_version":1,"preview_amount_cents":100,"preview_type":"支出","preview_description":"first"},
        {"id":f.ids[1],"expected_row_version":9,"preview_amount_cents":100,"preview_type":"支出","preview_description":"second"}
    ]);
    let (status, body) = request(&f, all_matching(), updates, false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?
            .unwrap()
            .version,
        1
    );
    assert!(calls.lock().unwrap().is_empty());
    let (status, body) = request(&f, scopes(&f)[0].clone(), json!([{"id":f.ids[0],"expected_row_version":1,"preview_amount_cents":100,"preview_type":"支出","preview_description":"draft"}]), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["selected_count"], 2);
    assert_eq!(body["data"]["eligible_count"], 2);
    assert_eq!(
        get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?
            .unwrap()
            .preview_description,
        "draft"
    );
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn analysis_counts_rows_separately_from_rules_and_empty_scope_needs_no_model() -> TestResult {
    let f = fixture(2).await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'bank','CNY') RETURNING id",
    )
    .bind(f.user.get() as i64)
    .fetch_one(&f.db.pool)
    .await?;
    sqlx::query("UPDATE import_preview_rows SET account_id=$1 WHERE id=$2")
        .bind(account)
        .bind(f.ids[0])
        .execute(&f.db.pool)
        .await?;
    let (calls, server) = fake_provider(&f).await?;
    let (status, body) = request(&f, all_matching(), json!([]), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["selected_count"], 2);
    assert_eq!(body["data"]["eligible_count"], 1);
    assert_eq!(body["data"]["processed_count"], 1);
    assert_eq!(body["data"]["remaining_count"], 0);
    assert_eq!(body["data"]["candidates_created"], 0);
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
    f.db.cleanup().await?;
    let f = fixture(0).await?;
    let (status, body) = request(&f, all_matching(), json!([]), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["selected_count"], 0);
    f.db.cleanup().await?;
    Ok(())
}

fn scopes(f: &Fixture) -> Vec<Value> {
    vec![
        json!({"kind":"selected","selection_hash":preview_id_snapshot_hash(&f.ids)}),
        all_matching(),
        json!({"kind":"explicit_selected","preview_ids":f.ids}),
    ]
}

async fn request(f: &Fixture, scope: Value, updates: Value, analyze: bool) -> (StatusCode, Value) {
    let payload =
        json!({"session_id":f.session,"action_scope":scope,"preview_updates":updates,"limit":20});
    request_payload(f, payload, analyze).await
}

async fn request_payload(f: &Fixture, payload: Value, analyze: bool) -> (StatusCode, Value) {
    let _guard = TEST_PROVIDER_LOCK.lock().await;
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-user-id",
        HeaderValue::from_str(&f.user.get().to_string()).unwrap(),
    );
    headers.insert(
        "x-bill-analyser-trusted-user-secret",
        HeaderValue::from_static("llm-scope-test-only"),
    );
    let body = Body::from(payload.to_string());
    let bytes = to_bytes(body, 1024 * 1024).await.unwrap();
    let response = if analyze {
        llm_analyze_transactions_runtime_handler(State(f.state.clone()), headers, bytes).await
    } else {
        llm_preview_recommend_runtime_handler(State(f.state.clone()), headers, bytes).await
    };
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

async fn fake_provider(
    f: &Fixture,
) -> Result<(Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>), Box<dyn Error>> {
    fake_provider_answer(f, "[]".into(), StatusCode::OK).await
}

async fn fake_provider_answer(
    f: &Fixture,
    content: String,
    status: StatusCode,
) -> Result<(Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>), Box<dyn Error>> {
    fake_provider_gated(f, content, status, None).await
}

async fn fake_provider_gated(
    f: &Fixture,
    content: String,
    status: StatusCode,
    gate: Option<Arc<(tokio::sync::Notify, tokio::sync::Notify)>>,
) -> Result<(Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>), Box<dyn Error>> {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = requests.clone();
    let app = Router::new().route(
        "/api/generate",
        post(move |Json(payload): Json<Value>| {
            let recorded = recorded.clone();
            let content = content.clone();
            let gate = gate.clone();
            async move {
                recorded.lock().unwrap().push(payload);
                if let Some(gate) = gate {
                    gate.0.notify_one();
                    gate.1.notified().await;
                }
                (
                    status,
                    Json(json!({"response":content,"model":"scope-fixture"})),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    static TEST_ORIGINS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    {
        let mut origins = TEST_ORIGINS.lock().unwrap();
        origins.push(origin.clone());
        std::env::set_var("BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST", origins.join(","));
    }
    f.state.set_llm_runtime_config(f.user.get() as i64, json!({"enabled":true,"provider":"ollama","provider_config":{"base_url":origin,"model":"scope-fixture"}}));
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Ok((requests, server))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_failure_is_not_blindly_retried_and_invalid_result_ids_never_write() -> TestResult
{
    for mode in ["unavailable", "unknown", "duplicate"] {
        let f = fixture(1).await?;
        let content = match mode {
            "unknown" => json!([{"preview_id":9999999,"confidence":0.9}]),
            "duplicate" => {
                json!([{"preview_id":f.ids[0],"confidence":0.9},{"preview_id":f.ids[0],"confidence":0.9}])
            }
            _ => json!([]),
        };
        let status = if mode == "unavailable" {
            StatusCode::BAD_GATEWAY
        } else {
            StatusCode::OK
        };
        let (calls, server) = fake_provider_answer(&f, content.to_string(), status).await?;
        let (status, body) = request(&f, all_matching(), json!([]), false).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(
            calls.lock().unwrap().len(),
            1,
            "uncertain billable calls must not auto-retry"
        );
        if mode != "unavailable" {
            assert_eq!(body["code"], "LLM_RESPONSE_SCOPE_INVALID");
        }
        assert_eq!(
            get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?
                .unwrap()
                .version,
            1
        );
        server.abort();
        f.db.cleanup().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn complete_rows_are_counted_but_not_sent_to_the_model_or_modified() -> TestResult {
    let f = fixture(20).await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'bank','CNY') RETURNING id",
    )
    .bind(f.user.get() as i64)
    .fetch_one(&f.db.pool)
    .await?;
    let category: i64 = sqlx::query_scalar("INSERT INTO categories(user_id,name,path,category_type) VALUES($1,'food','支出/food','3') RETURNING id").bind(f.user.get() as i64).fetch_one(&f.db.pool).await?;
    sqlx::query("UPDATE import_preview_rows SET account_id=$1,category_id=$2 WHERE id=$3")
        .bind(account)
        .bind(category)
        .bind(f.ids[0])
        .execute(&f.db.pool)
        .await?;
    let (calls, server) = fake_provider(&f).await?;
    let (status, body) = request(&f, all_matching(), json!([]), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["selected_count"], 20);
    assert_eq!(body["data"]["eligible_count"], 19);
    let prompt = calls.lock().unwrap()[0]["prompt"]
        .as_str()
        .unwrap()
        .to_owned();
    let transaction_text = prompt
        .split("待处理账单：\n")
        .nth(1)
        .unwrap()
        .split("\n\n约束：")
        .next()
        .unwrap();
    let transactions: Vec<Value> = serde_json::from_str(transaction_text)?;
    assert_eq!(transactions.len(), 19);
    assert!(transactions.iter().all(|row| row["id"] != f.ids[0]));
    assert_eq!(
        get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?
            .unwrap()
            .version,
        1
    );
    server.abort();
    f.db.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_scope_is_rejected_before_provider_and_before_preflush_writes() -> TestResult {
    for count in [21, 10_000] {
        let f = fixture(count).await?;
        let (calls, server) = fake_provider(&f).await?;
        for scope in scopes(&f) {
            for analyze in [false, true] {
                let updates = json!([{"id":f.ids[0],"expected_row_version":1,"preview_amount_cents":100,"preview_type":"支出","preview_description":"must not commit"}]);
                let (status, body) = request(&f, scope.clone(), updates, analyze).await;
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
                assert_eq!(body["code"], "LLM_SCOPE_LIMIT_EXCEEDED");
                assert_eq!(body["data"]["selected_count"], count);
                assert_eq!(
                    body["data"]["eligible_count"],
                    if analyze { 0 } else { count }
                );
                assert_eq!(body["data"]["processed_count"], 0);
                assert_eq!(body["data"]["limit"], 20);
                let row = get_preview_bill_by_id(&f.db.pool, f.ids[0], f.user)?.unwrap();
                assert_eq!(row.version, 1);
                assert_eq!(row.preview_description, "original");
            }
        }
        assert!(calls.lock().unwrap().is_empty());
        server.abort();
        f.db.cleanup().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn empty_and_limit_sized_scopes_report_distinct_selection_and_processing_counts() -> TestResult
{
    for count in [0, 20] {
        let f = fixture(count).await?;
        let (calls, server) = fake_provider(&f).await?;
        for scope in scopes(&f).into_iter().take(if count == 0 { 2 } else { 3 }) {
            let (status, body) = request(&f, scope, json!([]), false).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["data"]["selected_count"], count);
            assert_eq!(body["data"]["eligible_count"], count);
            assert_eq!(body["data"]["processed_count"], 0);
            assert_eq!(body["data"]["remaining_count"], count);
        }
        assert_eq!(calls.lock().unwrap().len(), if count == 0 { 0 } else { 3 });
        server.abort();
        f.db.cleanup().await?;
    }
    Ok(())
}
