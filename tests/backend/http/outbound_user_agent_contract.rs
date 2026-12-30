// 中文导读：契约测试，确认后端出站 HTTP client 使用的统一 User-Agent 真的落到请求头上。
// 维护重点：新增出站 client 时保持 .user_agent(outbound_user_agent())，不要退回无标识请求。
// 不变式：默认标识形如 bill-analyser/<版本>，且请求头大小写不敏感可匹配。

use bill_analyser_core::outbound_user_agent::{outbound_user_agent, OUTBOUND_USER_AGENT_ENV};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn read_request_head(socket: &mut tokio::net::TcpStream) -> String {
    let mut collected = Vec::new();
    let mut buffer = [0_u8; 1024];

    for _ in 0..16 {
        let read = socket.read(&mut buffer).await.expect("读取请求");

        if read == 0 {
            break;
        }

        collected.extend_from_slice(&buffer[..read]);

        if collected.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }

    String::from_utf8_lossy(&collected).to_string()
}

#[tokio::test]
async fn outbound_clients_send_the_unified_user_agent() {
    // 环境变量可能被同进程其他用例覆盖，这里断言"使用同一个取值函数"而不是硬编码常量。
    let expected = outbound_user_agent();
    assert!(expected.starts_with("bill-analyser/"));
    assert!(!OUTBOUND_USER_AGENT_ENV.is_empty());

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定探针端口");
    let address = listener.local_addr().expect("读取探针地址");
    let probe = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("接受连接");
        let request = read_request_head(&mut socket).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .await
            .expect("写回响应");
        socket.flush().await.ok();
        request
    });

    let state = bill_analyser_http::HttpAppState::new(Default::default()).unwrap();
    let client = state
        .llm_http_client(std::time::Duration::from_secs(10))
        .unwrap();
    let response = client
        .get(format!("http://{address}/probe"))
        .send()
        .await
        .expect("发起探针请求");
    assert_eq!(response.status(), 200);

    let request = probe.await.expect("探针任务").to_ascii_lowercase();
    assert!(
        request.contains(&format!("user-agent: {}", expected.to_ascii_lowercase())),
        "出站请求必须携带统一 User-Agent，实际请求头: {request}"
    );
}

#[tokio::test]
async fn ocr_refresh_requires_authorization_before_sending_image_data() {
    use axum::{
        body::{to_bytes, Bytes},
        extract::State,
        http::HeaderMap,
    };
    use bill_analyser_http::{
        import_routes::ocr_recognition_runtime_handler, HttpAppState, HttpShellConfig,
    };

    let Ok(url) = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
        return;
    };
    let config = HttpShellConfig::default()
        .with_postgres_url(url)
        .unwrap()
        .with_postgres_max_connections(1)
        .unwrap()
        .with_trusted_user_header_secret("ocr-refresh");
    let state = HttpAppState::new(config).unwrap();
    let db = state
        .open_postgres_repository_runtime("ocr refresh")
        .unwrap();
    sqlx::query("CREATE TEMP TABLE settings (user_id BIGINT, key TEXT, value JSONB)")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("INSERT INTO pg_temp.settings VALUES (7421, 'receipt_ocr_config', $1)")
        .bind(serde_json::json!({
            "provider": "llm_vision", "base_url": "https://api.openai.com/v1",
            "credential_config": {"expires_at":"2000-01-01T00:00:00Z"}
        }))
        .execute(db.pool())
        .await
        .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-bill-analyser-trusted-user-secret",
        "ocr-refresh".parse().unwrap(),
    );
    headers.insert("x-user-id", "7421".parse().unwrap());
    let response =
        ocr_recognition_runtime_handler(State(state), headers, Bytes::from_static(b"test")).await;
    assert_eq!(response.status(), 502);
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("provider_relogin_required"));
}
