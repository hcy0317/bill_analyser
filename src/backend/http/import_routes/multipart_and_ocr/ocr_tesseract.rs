use super::multipart_ocr_provider_runtime::{
    run_subprocess_with_pipes, OcrProviderFailure, SubprocessRunError,
};
use bill_analyser_core::OcrProviderTextResult;
use serde_json::json;
use std::{
    env, io,
    time::Duration as StdDuration,
};

/// 运行 Tesseract OCR 的异步入口，通过 blocking 线程隔离外部命令执行。
#[tracing::instrument(level = "debug", skip_all)]
pub(super) async fn run_tesseract_ocr(
    lang: String,
    image_bytes: Vec<u8>,
    mime: String,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    match tokio::task::spawn_blocking(move || run_tesseract_ocr_blocking(lang, image_bytes, mime))
        .await
    {
        Ok(result) => result,
        Err(error) => Err(OcrProviderFailure::unavailable(format!(
            "tesseract provider unavailable: {error}"
        ))),
    }
}

/// 调用 Tesseract CLI 并写入图片字节到 stdin，负责超时、stderr 和 UTF-8 输出处理。
fn run_tesseract_ocr_blocking(
    lang: String,
    image_bytes: Vec<u8>,
    _mime: String,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    let program =
        env::var("BILL_ANALYSER_RUST_OCR_TESSERACT_COMMAND").unwrap_or_else(|_| "tesseract".into());
    let mut args = env::var("BILL_ANALYSER_RUST_OCR_TESSERACT_COMMAND_ARGS")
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
    args.extend([
        "stdin".to_string(),
        "stdout".to_string(),
        "-l".to_string(),
        lang.clone(),
    ]);
    let timeout = env::var("BILL_ANALYSER_RUST_OCR_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(StdDuration::from_millis)
        .unwrap_or_else(|| StdDuration::from_secs(30));

    run_tesseract_ocr_command(&program, &args, &lang, image_bytes, timeout)
}

fn run_tesseract_ocr_command(
    program: &str,
    args: &[String],
    lang: &str,
    image_bytes: Vec<u8>,
    timeout: StdDuration,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    let output = match run_subprocess_with_pipes(program, args, Some(image_bytes), timeout) {
        Ok(output) => output,
        Err(SubprocessRunError::Spawn(error)) => {
            return Err(OcrProviderFailure::unavailable(format!(
                "tesseract provider unavailable: {error}"
            )));
        }
        Err(SubprocessRunError::Io(error)) => return Err(ocr_io_failure(error)),
        Err(SubprocessRunError::TimedOut) => {
            return Err(OcrProviderFailure::timed_out("ocr provider timeout"));
        }
        Err(SubprocessRunError::OutputLimitExceeded) => {
            return Err(OcrProviderFailure::invalid_output(
                "tesseract provider output exceeded size limit",
            ));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(OcrProviderFailure::unavailable(format!(
            "tesseract provider unavailable{}",
            if stderr.is_empty() {
                String::new()
            } else {
                format!(": {stderr}")
            }
        )));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|error| OcrProviderFailure::invalid_output(error.to_string()))?;
    Ok(OcrProviderTextResult {
        text,
        confidence: 0.0,
        model: "tesseract".to_string(),
        raw_provider_response: json!({
            "engine": "tesseract",
            "lang": lang,
        }),
        lines: Vec::new(),
    })
}

/// 将 Tesseract IO 错误归一为 typed provider failure，兼容 Windows partial copy 错误。
fn ocr_io_failure(error: io::Error) -> OcrProviderFailure {
    if matches!(error.kind(), io::ErrorKind::BrokenPipe) || error.raw_os_error() == Some(299) {
        return OcrProviderFailure::unavailable("tesseract provider unavailable");
    }
    OcrProviderFailure::unavailable(format!("tesseract provider unavailable: {error}"))
}

#[cfg(test)]
mod ocr_io_error_tests {
    use super::*;

    #[test]
    fn ocr_io_failure_normalizes_windows_partial_copy() {
        let failure = ocr_io_failure(io::Error::from_raw_os_error(299));
        assert_eq!(
            failure,
            OcrProviderFailure::Unavailable {
                message: "tesseract provider unavailable".to_string()
            }
        );
    }

    #[test]
    fn ocr_io_failure_preserves_other_error_context() {
        let failure = ocr_io_failure(io::Error::other("disk"));
        assert_eq!(
            failure,
            OcrProviderFailure::Unavailable {
                message: "tesseract provider unavailable: disk".to_string()
            }
        );
    }

    #[test]
    fn tesseract_command_handles_large_pipes_errors_and_timeout() {
        let ok = run_tesseract_ocr_command(
            "node",
            &[
                "-e".to_string(),
                "process.stdin.resume(); process.stderr.write('e'.repeat(20000)); process.stdout.write('A'.repeat(130000));".to_string(),
            ],
            "chi_sim+eng",
            vec![1u8; 70_000],
            StdDuration::from_secs(10),
        )
        .expect("tesseract large stdout/stderr must not deadlock");
        assert_eq!(ok.text.len(), 130_000);
        assert_eq!(ok.model, "tesseract");

        let err = run_tesseract_ocr_command(
            "node",
            &["-e".to_string(), "process.stderr.write('bad lang'); process.exit(1);".to_string()],
            "eng",
            Vec::new(),
            StdDuration::from_secs(5),
        )
        .expect_err("non-zero fails");
        assert_eq!(
            err,
            OcrProviderFailure::unavailable("tesseract provider unavailable: bad lang")
        );

        let err_empty = run_tesseract_ocr_command(
            "node",
            &["-e".to_string(), "process.exit(1);".to_string()],
            "eng",
            Vec::new(),
            StdDuration::from_secs(5),
        )
        .expect_err("empty stderr fails");
        assert_eq!(
            err_empty,
            OcrProviderFailure::unavailable("tesseract provider unavailable")
        );

        let spawn_err = run_tesseract_ocr_command(
            "nonexistent-tesseract-s02-xyz",
            &[],
            "eng",
            Vec::new(),
            StdDuration::from_secs(5),
        )
        .expect_err("missing binary fails");
        assert!(matches!(spawn_err, OcrProviderFailure::Unavailable { .. }));

        let timed_out = run_tesseract_ocr_command(
            "node",
            &["-e".to_string(), "setTimeout(() => {}, 10000);".to_string()],
            "eng",
            Vec::new(),
            StdDuration::from_millis(80),
        )
        .expect_err("timeout fails");
        assert_eq!(timed_out, OcrProviderFailure::timed_out("ocr provider timeout"));
    }
}
