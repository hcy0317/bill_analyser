use super::{
    first_text_from_object, first_value,
    multipart_ocr_provider_runtime::{
        run_subprocess_with_pipes, OcrProviderFailure, SubprocessRunError,
    },
};
use bill_analyser_core::{OcrProviderTextLine, OcrProviderTextResult};
use serde_json::{json, Value};
use std::{
    env, io,
    io::Write,
    time::Duration as StdDuration,
};

/// 运行本地 JSON OCR provider 的异步入口，通过 blocking 线程隔离外部命令执行。
pub(super) async fn run_local_json_ocr(
    image_bytes: Vec<u8>,
    mime: String,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    match tokio::task::spawn_blocking(move || run_local_json_ocr_blocking(image_bytes, mime)).await
    {
        Ok(result) => result,
        Err(error) => Err(OcrProviderFailure::unavailable(format!(
            "local JSON OCR provider unavailable: {error}"
        ))),
    }
}

/// 执行本地 JSON OCR 命令，支持 stdin/file 两种输入模式、超时和临时文件清理。
fn run_local_json_ocr_blocking(
    image_bytes: Vec<u8>,
    mime: String,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    let program = env::var("BILL_ANALYSER_RUST_OCR_LOCAL_JSON_COMMAND")
        .map_err(|_| OcrProviderFailure::unavailable("local JSON OCR provider unavailable"))?;
    let input_mode = env::var("BILL_ANALYSER_RUST_OCR_LOCAL_JSON_INPUT_MODE")
        .unwrap_or_else(|_| "stdin".to_string())
        .trim()
        .to_ascii_lowercase();
    let mut args = env::var("BILL_ANALYSER_RUST_OCR_LOCAL_JSON_COMMAND_ARGS")
        .ok()
        .map(|value| {
            value
                .split(';')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut temp_file = None;
    if input_mode == "file" {
        let mut file = tempfile::NamedTempFile::new().map_err(ocr_local_json_io_failure)?;
        file.write_all(&image_bytes)
            .map_err(ocr_local_json_io_failure)?;
        let path = file.path().to_string_lossy().to_string();
        let mut replaced = false;
        for arg in &mut args {
            if arg.contains("{input}") {
                *arg = arg.replace("{input}", &path);
                replaced = true;
            }
            if arg.contains("{mime}") {
                *arg = arg.replace("{mime}", &mime);
            }
        }
        if !replaced {
            args.push(path);
        }
        temp_file = Some(file);
    } else {
        for arg in &mut args {
            if arg.contains("{mime}") {
                *arg = arg.replace("{mime}", &mime);
            }
        }
    }
    let timeout = env::var("BILL_ANALYSER_RUST_OCR_LOCAL_JSON_TIMEOUT_MS")
        .or_else(|_| env::var("BILL_ANALYSER_RUST_OCR_TIMEOUT_MS"))
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(StdDuration::from_millis)
        .unwrap_or_else(|| StdDuration::from_secs(30));

    let stdin_payload = (input_mode != "file").then_some(image_bytes);
    let result = run_local_json_ocr_command(&program, &args, stdin_payload, timeout, &mime);
    drop(temp_file);
    result
}

fn run_local_json_ocr_command(
    program: &str,
    args: &[String],
    stdin_payload: Option<Vec<u8>>,
    timeout: StdDuration,
    mime: &str,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    let output = match run_subprocess_with_pipes(program, args, stdin_payload, timeout) {
        Ok(output) => output,
        Err(SubprocessRunError::Spawn(error)) => {
            return Err(OcrProviderFailure::unavailable(format!(
                "local JSON OCR provider unavailable: {error}"
            )));
        }
        Err(SubprocessRunError::Io(error)) => {
            return Err(ocr_local_json_io_failure(error));
        }
        Err(SubprocessRunError::TimedOut) => {
            return Err(OcrProviderFailure::timed_out("ocr provider timeout"));
        }
        Err(SubprocessRunError::OutputLimitExceeded) => {
            return Err(OcrProviderFailure::invalid_output(
                "local JSON OCR provider output exceeded size limit",
            ));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(OcrProviderFailure::unavailable(format!(
            "local JSON OCR provider unavailable{}",
            if stderr.is_empty() {
                String::new()
            } else {
                format!(": {stderr}")
            }
        )));
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|error| OcrProviderFailure::invalid_output(error.to_string()))?;
    parse_local_json_ocr_output(&stdout, mime)
}

fn ocr_local_json_io_failure(error: io::Error) -> OcrProviderFailure {
    OcrProviderFailure::unavailable(format!("local JSON OCR provider unavailable: {error}"))
}

/// 解析本地 JSON OCR stdout，兼容单个 JSON 值和 JSON Lines 输出。
#[tracing::instrument(level = "debug", skip_all)]
pub(super) fn parse_local_json_ocr_output(
    stdout: &str,
    mime: &str,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Err(OcrProviderFailure::invalid_output(
            "local JSON OCR provider returned empty output",
        ));
    }
    let parsed = serde_json::from_str::<Value>(trimmed)
        .or_else(|_| parse_local_json_ocr_json_lines(trimmed))
        .map_err(|error| OcrProviderFailure::invalid_output(error.to_string()))?;
    local_json_ocr_result_from_value(parsed, mime)
}

/// 将 JSON Lines OCR 输出组装成数组，供后续统一解析为行结果。
#[tracing::instrument(level = "debug", skip_all)]
fn parse_local_json_ocr_json_lines(text: &str) -> serde_json::Result<Value> {
    let mut items = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        items.push(serde_json::from_str::<Value>(line)?);
    }
    Ok(Value::Array(items))
}

/// 将本地 OCR JSON 投影为统一 provider result，兼容 text/confidence/model/lines 多种字段。
fn local_json_ocr_result_from_value(
    value: Value,
    mime: &str,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    let mut model = "local_json_ocr".to_string();
    let mut explicit_text = None;
    let mut explicit_confidence = None;
    let mut line_source = value.clone();
    if let Some(object) = value.as_object() {
        if let Some(text) = first_text_from_object(object, &["text", "full_text", "fullText"]) {
            explicit_text = Some(text);
        }
        if let Some(value) = first_value(object, &["confidence", "score"]) {
            explicit_confidence = value.as_f64();
        }
        if let Some(raw_model) = first_text_from_object(object, &["model", "engine"]) {
            model = raw_model;
        }
        if let Some(lines) = first_value(object, &["lines", "items", "results"]) {
            line_source = lines.clone();
        }
    }
    let lines = local_json_ocr_lines_from_value(&line_source)?;
    let text = explicit_text.unwrap_or_else(|| {
        lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    });
    let confidence = explicit_confidence
        .or_else(|| average_ocr_line_confidence(&lines))
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    Ok(OcrProviderTextResult {
        text,
        confidence,
        model,
        raw_provider_response: json!({
            "engine": "local_json_ocr",
            "mime": mime,
            "response": value,
        }),
        lines,
    })
}

/// 从字符串、对象或数组 JSON 中提取 OCR 文本行、置信度和 bbox。
fn local_json_ocr_lines_from_value(
    value: &Value,
) -> Result<Vec<OcrProviderTextLine>, OcrProviderFailure> {
    let values = match value {
        Value::Array(items) => items.clone(),
        Value::Object(_) | Value::String(_) => vec![value.clone()],
        _ => Vec::new(),
    };
    let mut lines = Vec::new();
    for value in values {
        if let Some(text) = value.as_str() {
            if !text.trim().is_empty() {
                lines.push(OcrProviderTextLine {
                    text: text.trim().to_string(),
                    confidence: None,
                    bbox: None,
                });
            }
            continue;
        }
        let Some(object) = value.as_object() else {
            continue;
        };
        let Some(text) = first_text_from_object(object, &["text", "value", "label"]) else {
            continue;
        };
        let confidence = first_value(object, &["confidence", "score"]).and_then(Value::as_f64);
        let bbox = first_value(object, &["bbox", "box", "points"]).cloned();
        lines.push(OcrProviderTextLine {
            text,
            confidence,
            bbox,
        });
    }
    if lines.is_empty() {
        return Err(OcrProviderFailure::invalid_output(
            "local JSON OCR provider returned no text lines",
        ));
    }
    Ok(lines)
}

/// 计算行级置信度均值，缺失行级分数时让上层回退默认值。
fn average_ocr_line_confidence(lines: &[OcrProviderTextLine]) -> Option<f64> {
    let scores = lines
        .iter()
        .filter_map(|line| line.confidence)
        .collect::<Vec<_>>();
    (!scores.is_empty()).then(|| scores.iter().sum::<f64>() / scores.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_accepts_json_and_json_lines_with_typed_observations() {
        let object = parse_local_json_ocr_output(
            r#"{"model":"local-test","lines":[{"text":"Coffee","confidence":0.8},{"text":"12.34","confidence":1.0}]}"#,
            "image/png",
        )
        .expect("JSON object output");
        assert_eq!(object.text, "Coffee\n12.34");
        assert_eq!(object.model, "local-test");
        assert!((object.confidence - 0.9).abs() < f64::EPSILON);
        assert_eq!(object.lines.len(), 2);

        let json_lines = parse_local_json_ocr_output(
            "{\"text\":\"first\"}\n{\"text\":\"second\",\"score\":0.6}",
            "image/jpeg",
        )
        .expect("JSON Lines output");
        assert_eq!(json_lines.text, "first\nsecond");
        assert_eq!(json_lines.lines.len(), 2);
    }

    #[test]
    fn parser_returns_typed_invalid_output_failures() {
        assert_eq!(
            parse_local_json_ocr_output("  ", "image/png"),
            Err(OcrProviderFailure::invalid_output(
                "local JSON OCR provider returned empty output"
            ))
        );
        assert_eq!(
            parse_local_json_ocr_output("{\"lines\":[{}]}", "image/png"),
            Err(OcrProviderFailure::invalid_output(
                "local JSON OCR provider returned no text lines"
            ))
        );
    }

    #[test]
    fn local_json_io_failure_keeps_provider_specific_message() {
        let failure = ocr_local_json_io_failure(io::Error::other("disk"));
        assert_eq!(
            failure,
            OcrProviderFailure::unavailable("local JSON OCR provider unavailable: disk")
        );
    }

    #[test]
    fn local_json_command_handles_large_output_errors_and_timeout() {
        let ok = run_local_json_ocr_command(
            "node",
            &[
                "-e".to_string(),
                "const lines=[]; for (let i=0;i<3000;i++) lines.push({text:'行'+i,confidence:0.9}); process.stderr.write('w'.repeat(40000)); process.stdout.write(JSON.stringify({model:'pipe-test',lines}));".to_string(),
            ],
            Some(vec![b'x'; 70_000]),
            StdDuration::from_secs(10),
            "image/png",
        )
        .expect("large stdout/stderr must not deadlock");
        assert_eq!(ok.model, "pipe-test");
        assert_eq!(ok.lines.len(), 3000);

        let err_stderr = run_local_json_ocr_command(
            "node",
            &["-e".to_string(), "process.stderr.write('boom'); process.exit(2);".to_string()],
            None,
            StdDuration::from_secs(5),
            "image/png",
        )
        .expect_err("non-zero with stderr fails");
        assert_eq!(
            err_stderr,
            OcrProviderFailure::unavailable("local JSON OCR provider unavailable: boom")
        );

        let err_empty = run_local_json_ocr_command(
            "node",
            &["-e".to_string(), "process.exit(3);".to_string()],
            None,
            StdDuration::from_secs(5),
            "image/png",
        )
        .expect_err("non-zero without stderr fails");
        assert_eq!(
            err_empty,
            OcrProviderFailure::unavailable("local JSON OCR provider unavailable")
        );

        let bad_utf8 = run_local_json_ocr_command(
            "node",
            &["-e".to_string(), "process.stdout.write(Buffer.from([0xff, 0xfe]));".to_string()],
            None,
            StdDuration::from_secs(5),
            "image/png",
        )
        .expect_err("invalid utf-8 fails");
        assert!(matches!(bad_utf8, OcrProviderFailure::InvalidOutput { .. }));

        let spawn_err = run_local_json_ocr_command(
            "nonexistent-ocr-binary-s02-xyz",
            &[],
            None,
            StdDuration::from_secs(5),
            "image/png",
        )
        .expect_err("missing binary fails");
        assert!(matches!(spawn_err, OcrProviderFailure::Unavailable { .. }));

        let timed_out = run_local_json_ocr_command(
            "node",
            &["-e".to_string(), "setTimeout(() => {}, 10000);".to_string()],
            None,
            StdDuration::from_millis(80),
            "image/png",
        )
        .expect_err("slow process times out");
        assert_eq!(timed_out, OcrProviderFailure::timed_out("ocr provider timeout"));
    }
}
