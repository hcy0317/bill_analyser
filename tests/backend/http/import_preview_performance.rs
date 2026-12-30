//! Repeatable synthetic HTTP -> repository -> PostgreSQL preview-read probe.
//! Default size is a correctness smoke test. Larger runs are explicitly selected
//! by environment; timings are evidence, never machine-dependent CI assertions.
use std::{
    error::Error,
    io::Write,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use axum::{body::Bytes, http::StatusCode};
use bill_analyser_core::UserId;
use bill_analyser_db::{
    create_import_session, insert_preview_bills_batch, ImportPreviewDraft, ImportSessionDraft,
};
use bill_analyser_http::{import_routes::import_runtime_router, HttpAppState, HttpShellConfig};
use serde_json::{json, Value};
use tracing_subscriber::{
    layer::{Context, SubscriberExt},
    Layer,
};

#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

#[derive(Clone)]
struct QueryCounter {
    enabled: Arc<AtomicBool>,
    count: Arc<AtomicUsize>,
}
impl<S: tracing::Subscriber> Layer<S> for QueryCounter {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if self.enabled.load(Ordering::SeqCst) && event.metadata().target() == "sqlx::query" {
            self.count.fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn setting(name: &str, default: usize, maximum: usize) -> Result<usize, Box<dyn Error>> {
    let value = std::env::var(name).map_or(Ok(default), |value| value.parse::<usize>())?;
    if value == 0 || value > maximum {
        return Err(format!("invalid {name}").into());
    }
    Ok(value)
}

async fn read_page(client: reqwest::Client, uri: &str) -> (Bytes, f64) {
    let start = Instant::now();
    let response = client
        .get(uri)
        .header("x-user-id", "1")
        .header(
            "x-bill-analyser-trusted-user-secret",
            "preview-perf-synthetic",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.bytes().await.unwrap();
    (body, start.elapsed().as_secs_f64() * 1000.0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn measured_preview_http_reads_preserve_output_and_do_not_write() -> Result<(), Box<dyn Error>>
{
    let count = setting("BILL_ANALYSER_PREVIEW_PERF_ROWS", 100, 50_000)?;
    let concurrency = setting("BILL_ANALYSER_PREVIEW_PERF_CONCURRENCY", 2, 32)?;
    let samples = setting("BILL_ANALYSER_PREVIEW_PERF_SAMPLES", 2, 100)?;
    let counter = QueryCounter {
        enabled: Arc::new(AtomicBool::new(false)),
        count: Arc::new(AtomicUsize::new(0)),
    };
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(counter.clone()))?;
    let db = postgres_test_support::isolated_postgres_database(&format!(
        "preview_perf_{}",
        std::process::id()
    ))
    .await?
    .ok_or("isolated PostgreSQL required")?;
    sqlx::query("INSERT INTO users (id,username) VALUES(1,'preview-perf-synthetic')")
        .execute(&db.pool)
        .await?;
    let user = UserId::new(1)?;
    let session = "preview-perf";
    create_import_session(
        &db.pool,
        &ImportSessionDraft {
            session_id: session.into(),
            user_id: user,
            file_count: 1,
        },
    )?;
    let drafts = (0..count)
        .map(|index| ImportPreviewDraft {
            preview_date: "2026-10-05 12:00:00".into(),
            preview_type: "支出".into(),
            preview_amount_cents: -1234,
            preview_selected: index % 2 == 0,
            preview_description: format!("synthetic statement {index}"),
            preview_counterparty: format!("synthetic merchant {}", index % 20),
            preview_parser_id: "performance-fixture".into(),
            ..ImportPreviewDraft::default()
        })
        .collect::<Vec<_>>();
    insert_preview_bills_batch(&db.pool, session, user, &drafts)?;
    drop(drafts);
    let before: (i64, i64, Value) = sqlx::query_as("SELECT version,total_preview,metadata FROM import_sessions WHERE user_id=1 AND session_key=$1")
        .bind(session).fetch_one(&db.pool).await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&format!("/{}", db.db_name));
    let state = HttpAppState::new(
        HttpShellConfig::default()
            .with_postgres_url(url.to_string())?
            .with_trusted_user_header_secret("preview-perf-synthetic"),
    )?;
    let app = import_runtime_router().with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(60))
        .build()?;
    let uri = format!("http://{address}/api/bills/import/v2/preview/{session}?page_size=50");
    let (expected, cold_ms) = read_page(client.clone(), &uri).await;
    let parsed: Value = serde_json::from_slice(&expected)?;
    assert_eq!(parsed["data"]["total"], count);
    for _ in 0..3 {
        assert_eq!(read_page(client.clone(), &uri).await.0, expected);
    }
    println!(
        "PREVIEW_PERF_READY pid={} rows={count} concurrency={concurrency} samples={samples}",
        std::process::id()
    );
    std::io::stdout().flush()?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    counter.count.store(0, Ordering::SeqCst);
    counter.enabled.store(true, Ordering::SeqCst);
    let start = Instant::now();
    let mut jobs = tokio::task::JoinSet::new();
    for _ in 0..concurrency {
        let client = client.clone();
        let uri = uri.clone();
        let expected = expected.clone();
        jobs.spawn(async move {
            let mut values = Vec::with_capacity(samples);
            for _ in 0..samples {
                let (body, milliseconds) = read_page(client.clone(), &uri).await;
                assert_eq!(
                    body, expected,
                    "every request must preserve the full response"
                );
                values.push(milliseconds);
            }
            values
        });
    }
    let mut values = Vec::new();
    while let Some(result) = jobs.join_next().await {
        values.extend(result?);
    }
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    counter.enabled.store(false, Ordering::SeqCst);
    let queries = counter.count.load(Ordering::SeqCst);
    assert!(
        queries >= values.len(),
        "SQLx query instrumentation must be active"
    );
    values.sort_by(f64::total_cmp);
    let percentile = |p: usize| values[(values.len() * p).div_ceil(100) - 1];
    let after: (i64, i64, Value) = sqlx::query_as("SELECT version,total_preview,metadata FROM import_sessions WHERE user_id=1 AND session_key=$1")
        .bind(session).fetch_one(&db.pool).await?;
    assert_eq!(before, after);
    let bills: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills WHERE user_id=1")
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(bills, 0);
    println!(
        "PREVIEW_PERF_RESULT {}",
        json!({
            "rows":count,"concurrency":concurrency,"samples_per_worker":samples,"requests":values.len(),
            "cold_ms":cold_ms,"p50_ms":percentile(50),"p95_ms":percentile(95),"elapsed_ms":elapsed_ms,
            "sqlx_query_events":queries,"response_bytes":expected.len(),"output_equal":true,"writes":0,
            "runtime_workers":2,"pool_limit":5
        })
    );
    drop(client);
    server.abort();
    let _ = server.await;
    db.cleanup().await?;
    Ok(())
}
