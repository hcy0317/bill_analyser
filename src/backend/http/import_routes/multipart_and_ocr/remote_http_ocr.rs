//! Explicit JSON OCR service contract; not an OpenAI-compatible vision endpoint.
use super::{
    multipart_ocr_local_json::parse_local_json_ocr_output,
    multipart_ocr_provider_runtime::OcrProviderFailure, read_limited_llm_provider_body,
};
use base64::{engine::general_purpose, Engine as _};
use bill_analyser_core::{provider_auth_access_token, OcrConfigContract, OcrProviderTextResult};
use serde_json::json;
use std::time::Duration;

pub(super) fn server_default_config() -> OcrConfigContract {
    OcrConfigContract {
        provider: "remote_http_ocr".into(),
        lang: "chi_sim+eng".into(),
        model: String::new(),
        base_url: std::env::var("BILL_ANALYSER_OCR_HTTP_URL").unwrap_or_default(),
        parameters: json!({}),
        credential_config: bill_analyser_core::normalize_provider_auth_config(Some(
            &json!({"credential_mode":"api_key","credential_json":{"api_key":std::env::var("BILL_ANALYSER_OCR_HTTP_KEY").unwrap_or_default()}}),
        )),
    }
}
pub(super) fn validate_endpoint(endpoint: &str) -> Result<(), OcrProviderFailure> {
    bill_analyser_core::ai_ocr_llm::validate_remote_ocr_base_url(endpoint)
        .map_err(|_| OcrProviderFailure::unavailable("OCR service address is not allowed"))
}
pub(super) async fn run_remote_http_ocr(
    config: &OcrConfigContract,
    image: Vec<u8>,
    mime: String,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    validate_endpoint(&config.base_url)?;
    let client = crate::state::no_redirect_http_client(Duration::from_secs(60))
        .map_err(|_| OcrProviderFailure::unavailable("OCR service unavailable"))?;
    let mut request = client
        .post(&config.base_url)
        .header("content-type", "application/json")
        .body(
            json!({"image":general_purpose::STANDARD.encode(image),"mime":mime,"lang":config.lang})
                .to_string(),
        );
    if let Some(token) = provider_auth_access_token(&config.credential_config) {
        request = request.bearer_auth(token);
    }
    let response = request
        .send()
        .await
        .map_err(|_| OcrProviderFailure::unavailable("OCR service request failed"))?;
    if !response.status().is_success() {
        return Err(OcrProviderFailure::unavailable(
            "OCR service returned an error",
        ));
    }
    let body = read_limited_llm_provider_body(response)
        .await
        .map_err(|_| {
            OcrProviderFailure::invalid_output(
                "OCR service response exceeds limits or is unreadable",
            )
        })?;
    let mut result = parse_local_json_ocr_output(&body, &mime).map_err(|_| {
        OcrProviderFailure::invalid_output("OCR service returned invalid text or lines")
    })?;
    // Do not echo arbitrary service metadata or credentials back to the browser.
    result.raw_provider_response = json!({"engine":"remote_http_ocr","mime":mime});
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn remote_http_contract_roundtrip() {
        if std::env::var_os("BILL_TEST_REMOTE_OCR_CHILD").is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["remote_http_contract_roundtrip", "--nocapture"])
                .env("BILL_TEST_REMOTE_OCR_CHILD", "1")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{} {}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        for (status, body, success) in [
            (
                200,
                r#"{"text":"支出 12.00","confidence":0.9,"token":"must-not-echo"}"#,
                true,
            ),
            (200, "invalid", false),
            (503, "failure", false),
            (302, "redirect", false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/ocr", listener.local_addr().unwrap());
            std::env::set_var("BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST", &url);
            std::env::set_var("BILL_ANALYSER_OCR_HTTP_URL", &url);
            std::env::set_var("BILL_ANALYSER_OCR_HTTP_KEY", "synthetic-ocr-key");
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = vec![0; 8192];
                let size = socket.read(&mut buffer).await.unwrap();
                let request = String::from_utf8_lossy(&buffer[..size]);
                assert!(request.contains("Bearer synthetic-ocr-key"));
                assert!(request.contains("POST /ocr"));
                socket.write_all(format!("HTTP/1.1 {status} Result\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            });
            let result = super::super::multipart_ocr_provider_runtime::run_ocr_provider(
                &OcrConfigContract {
                    provider: "server_default".into(),
                    ..server_default_config()
                },
                vec![1, 2],
                "image/png".into(),
            )
            .await;
            server.await.unwrap();
            assert_eq!(result.is_ok(), success);
            if let Ok(result) = result {
                assert_eq!(result.text, "支出 12.00");
                assert!(!result
                    .raw_provider_response
                    .to_string()
                    .contains("must-not-echo"));
            }
        }
        let config = OcrConfigContract {
            base_url: "invalid".into(),
            ..server_default_config()
        };
        assert!(
            super::super::multipart_ocr_provider_runtime::run_ocr_provider(
                &config,
                vec![1],
                "image/png".into()
            )
            .await
            .is_err()
        );
    }
    #[test]
    fn endpoints_reject_metadata_credentials_and_query_secrets() {
        for url in [
            "invalid",
            "http://169.254.169.254/ocr",
            "https://user:secret@api.openai.com/ocr",
            "https://api.openai.com/ocr?key=secret",
            "https://api.openai.com/ocr#token",
        ] {
            assert!(validate_endpoint(url).is_err());
        }
        assert!(validate_endpoint("https://api.openai.com/ocr").is_ok());
        let config = server_default_config();
        assert_eq!(config.provider, "remote_http_ocr");
    }
}
