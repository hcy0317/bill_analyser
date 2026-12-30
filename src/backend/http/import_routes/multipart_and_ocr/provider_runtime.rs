use super::{
    multipart_network_llm_ocr::run_network_llm_ocr,
    multipart_ocr_local_json::run_local_json_ocr,
    multipart_ocr_tesseract::run_tesseract_ocr, OcrConfigContract, OcrProviderTextResult,
    NETWORK_OCR_PROVIDER_NAME,
};
use std::{
    io::{self, Read, Write},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    time::{Duration as StdDuration, Instant},
};

pub(super) const MAX_OCR_SUBPROCESS_STDOUT_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_OCR_SUBPROCESS_STDERR_BYTES: usize = 1024 * 1024;

pub(super) struct SubprocessRunOutput {
    pub(super) status: ExitStatus,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
}

#[derive(Debug)]
pub(super) enum SubprocessRunError {
    Spawn(io::Error),
    Io(io::Error),
    TimedOut,
    OutputLimitExceeded,
}

fn read_pipe_draining_with_cap<R: Read>(mut reader: R, cap: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut buf = Vec::new();
    let mut exceeded = false;
    let mut chunk = [0u8; 8192];
    loop {
        let read = reader.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        if buf.len() < cap {
            let keep = (cap - buf.len()).min(read);
            buf.extend_from_slice(&chunk[..keep]);
            if keep < read {
                exceeded = true;
            }
        } else {
            exceeded = true;
        }
    }
    Ok((buf, exceeded))
}

/// 终止超时子进程及其存活子树。
/// 边界说明：工作区禁止 `unsafe_code`，无法直接调用 Win32 Job Object FFI；
/// 因此 Windows 侧通过 `taskkill /F /T` 清理存活进程树，Unix 侧通过进程组 `kill -KILL -pid` 清理，
/// 若包装进程已提前退出但孙进程仍占用继承管道，则由 `recv_timeout(deadline)` 保证请求按时限返回。
fn kill_process_tree(child: &mut Child) {
    let pid = child.id();
    #[cfg(windows)]
    {
        // 管道可能仍由孙进程持有。已退出的父进程不能再作为 taskkill /T 的根，
        // 此时启动 taskkill 只会延长超时响应。Unix 的进程组仍需单独清理。
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        // Slim 镜像只有 shell 内建 kill。用 -- 区分负进程组 ID 和信号选项，
        // 仅通过位置参数传递系统分配的 PID，脚本本身固定。
        let _ = Command::new("/bin/sh")
            .args(["-c", r#"kill -s KILL -- "$1""#, "ocr-timeout", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 执行本地 OCR 子进程并并发排空 stdout/stderr/stdin，彻底消除 OS 管道缓冲写满导致的死锁。
pub(super) fn run_subprocess_with_pipes(
    program: &str,
    args: &[String],
    stdin_bytes: Option<Vec<u8>>,
    timeout: StdDuration,
) -> Result<SubprocessRunOutput, SubprocessRunError> {
    run_subprocess_with_pipes_and_limits(
        Command::new(program).args(args),
        stdin_bytes,
        timeout,
        MAX_OCR_SUBPROCESS_STDOUT_BYTES,
        MAX_OCR_SUBPROCESS_STDERR_BYTES,
    )
}

fn run_subprocess_with_pipes_and_limits(
    command: &mut Command,
    stdin_bytes: Option<Vec<u8>>,
    timeout: StdDuration,
    max_stdout_bytes: usize,
    max_stderr_bytes: usize,
) -> Result<SubprocessRunOutput, SubprocessRunError> {
    command
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(SubprocessRunError::Spawn)?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdin_pipe = child.stdin.take();

    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    let (stdin_tx, stdin_rx) = mpsc::channel();

    std::thread::spawn(move || {
        let result = match stdout_pipe {
            Some(pipe) => read_pipe_draining_with_cap(pipe, max_stdout_bytes),
            None => Ok((Vec::new(), false)),
        };
        let _ = stdout_tx.send(result);
    });
    std::thread::spawn(move || {
        let result = match stderr_pipe {
            Some(pipe) => read_pipe_draining_with_cap(pipe, max_stderr_bytes),
            None => Ok((Vec::new(), false)),
        };
        let _ = stderr_tx.send(result);
    });
    let has_stdin = if let Some((bytes, mut pipe)) = stdin_bytes.zip(stdin_pipe) {
        std::thread::spawn(move || {
            let result = pipe.write_all(&bytes);
            drop(pipe);
            let _ = stdin_tx.send(result);
        });
        true
    } else {
        false
    };

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(SubprocessRunError::Io)? {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                kill_process_tree(&mut child);
                return Err(SubprocessRunError::TimedOut);
            }
            None => std::thread::sleep(StdDuration::from_millis(5)),
        }
    };

    let recv_within_deadline = |rx: &mpsc::Receiver<io::Result<(Vec<u8>, bool)>>, child: &mut Child| -> Result<(Vec<u8>, bool), SubprocessRunError> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(Ok(data)) => Ok(data),
            Ok(Err(err)) => Err(SubprocessRunError::Io(err)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                kill_process_tree(child);
                Err(SubprocessRunError::TimedOut)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(SubprocessRunError::Io(io::Error::other("pipe reader disconnected")))
            }
        }
    };
    let (stdout, stdout_exceeded) = recv_within_deadline(&stdout_rx, &mut child)?;
    let (stderr, _stderr_exceeded) = recv_within_deadline(&stderr_rx, &mut child)?;
    if has_stdin {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match stdin_rx.recv_timeout(remaining) {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                if status.success() && err.kind() != io::ErrorKind::BrokenPipe {
                    return Err(SubprocessRunError::Io(err));
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                kill_process_tree(&mut child);
                return Err(SubprocessRunError::TimedOut);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(SubprocessRunError::Io(io::Error::other("stdin writer disconnected")));
            }
        }
    }
    if stdout_exceeded {
        return Err(SubprocessRunError::OutputLimitExceeded);
    }
    Ok(SubprocessRunOutput {
        status,
        stdout,
        stderr,
    })
}

/// OCR provider 执行失败的 transport-neutral 分类；HTTP 状态与 JSON 由 response adapter 投影。
#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) enum OcrProviderFailure {
    Unavailable { message: String },
    TimedOut { message: String },
    InvalidOutput { message: String },
    ReauthenticationRequired { message: String },
}

impl OcrProviderFailure {
    pub(super) fn unavailable(message: impl Into<String>) -> Self {
        Self::Unavailable {
            message: message.into(),
        }
    }

    pub(super) fn timed_out(message: impl Into<String>) -> Self {
        Self::TimedOut {
            message: message.into(),
        }
    }

    pub(super) fn invalid_output(message: impl Into<String>) -> Self {
        Self::InvalidOutput {
            message: message.into(),
        }
    }

    pub(super) fn reauthentication_required(message: impl Into<String>) -> Self {
        Self::ReauthenticationRequired {
            message: message.into(),
        }
    }
}

/// 静态分发到三个已配置 OCR adapter；未知 provider 失败关闭且不创建动态 registry。
#[tracing::instrument(level = "debug", skip_all)]
pub(super) async fn run_ocr_provider(
    config: &OcrConfigContract,
    image_bytes: Vec<u8>,
    mime: String,
) -> Result<OcrProviderTextResult, OcrProviderFailure> {
    match config.provider.as_str() {
        "cloud_stub" => Err(OcrProviderFailure::unavailable(
            "cloud_ocr_not_configured",
        )),
        "tesseract" => run_tesseract_ocr(config.lang.clone(), image_bytes, mime).await,
        "local_json_ocr" => run_local_json_ocr(image_bytes, mime).await,
        NETWORK_OCR_PROVIDER_NAME => run_network_llm_ocr(config, image_bytes, mime).await,
        "remote_http_ocr" => super::multipart_remote_http_ocr::run_remote_http_ocr(config,image_bytes,mime).await,
        "server_default" => super::multipart_remote_http_ocr::run_remote_http_ocr(&super::multipart_remote_http_ocr::server_default_config(),image_bytes,mime).await,
        _ => Err(OcrProviderFailure::unavailable(
            "ocr provider not configured",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(provider: &str) -> OcrConfigContract {
        OcrConfigContract {
            provider: provider.to_string(),
            lang: "chi_sim+eng".to_string(),
            model: String::new(),
            base_url: String::new(),
            parameters: json!({}),
            credential_config: json!({}),
        }
    }

    #[tokio::test]
    async fn dispatcher_fails_closed_stub_and_unknown_providers() {
        let cloud = run_ocr_provider(
            &config("cloud_stub"),
            Vec::new(),
            "image/png".to_string(),
        )
        .await
        .expect_err("cloud stub stays unavailable");
        assert_eq!(
            cloud,
            OcrProviderFailure::unavailable("cloud_ocr_not_configured")
        );

        let unknown = run_ocr_provider(
            &config("future_provider"),
            Vec::new(),
            "image/png".to_string(),
        )
        .await
        .expect_err("unknown provider fails closed");
        assert_eq!(
            unknown,
            OcrProviderFailure::unavailable("ocr provider not configured")
        );
    }

    #[test]
    fn failure_constructors_preserve_typed_messages() {
        assert_eq!(
            OcrProviderFailure::timed_out("timeout"),
            OcrProviderFailure::TimedOut {
                message: "timeout".to_string()
            }
        );
        assert_eq!(
            OcrProviderFailure::invalid_output("invalid"),
            OcrProviderFailure::InvalidOutput {
                message: "invalid".to_string()
            }
        );
        assert_eq!(
            OcrProviderFailure::reauthentication_required("login"),
            OcrProviderFailure::ReauthenticationRequired {
                message: "login".to_string()
            }
        );
    }

    // 用同一测试二进制构造真实进程树，避免将外部脚本运行时的冷启动算进 150ms 窗口。
    fn ocr_tree_command(role: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .arg("subprocess_runner_enforces_stdout_cap_draining_and_inherited_pipe_deadline")
            .arg("--nocapture")
            .env("BILL_TEST_OCR_TREE_ROLE", role);
        command
    }

    fn run_ocr_tree_fixture(role: &str) {
        let child_role = match role {
            "short" => return std::thread::sleep(StdDuration::from_secs(3)),
            "long" => return std::thread::sleep(StdDuration::from_secs(10)),
            "write" => {
                println!("nested OCR output");
                return;
            }
            "complete" => "write",
            "inherited" => "short",
            "live" => "long",
            _ => panic!("unknown OCR test process role"),
        };
        let mut grandchild = ocr_tree_command(child_role).spawn().unwrap();
        let path = std::env::var_os("BILL_TEST_OCR_TREE_PID_FILE").unwrap();
        std::fs::write(path, grandchild.id().to_string()).unwrap();
        if role == "inherited" {
            // 包装进程先退出，孙进程保持管道打开，直至自然结束。
            std::process::exit(0);
        }
        assert!(grandchild.wait().unwrap().success());
    }

    #[test]
    fn subprocess_runner_enforces_stdout_cap_draining_and_inherited_pipe_deadline() {
        if let Ok(role) = std::env::var("BILL_TEST_OCR_TREE_ROLE") {
            return run_ocr_tree_fixture(&role);
        }
        let overflow = run_subprocess_with_pipes_and_limits(
            Command::new("node").args([
                "-e",
                "process.stdout.write('X'.repeat(4096)); process.stderr.write('E'.repeat(2048));",
            ]),
            None,
            StdDuration::from_secs(5),
            1024,
            512,
        );
        assert!(matches!(overflow, Err(SubprocessRunError::OutputLimitExceeded)));

        let stderr_cap = run_subprocess_with_pipes_and_limits(
            Command::new("node").args([
                "-e",
                "process.stderr.write('E'.repeat(2048)); process.stdout.write('ok');",
            ]),
            None,
            StdDuration::from_secs(5),
            1024,
            256,
        )
        .expect("stderr cap must drain without failing stdout");
        assert_eq!(stderr_cap.stdout, b"ok");
        assert_eq!(stderr_cap.stderr.len(), 256);

        let scratch = tempfile::tempdir().unwrap();
        let completed = run_subprocess_with_pipes_and_limits(
            ocr_tree_command("complete")
                .env("BILL_TEST_OCR_TREE_PID_FILE", scratch.path().join("complete.pid")),
            None,
            StdDuration::from_secs(5),
            1024,
            1024,
        )
        .expect("a normally completed grandchild must drain the inherited pipes");
        assert!(completed.status.success());
        assert!(String::from_utf8_lossy(&completed.stdout).contains("nested OCR output"));

        let inherited_pid = scratch.path().join("inherited.pid");
        let started = Instant::now();
        let inherited = run_subprocess_with_pipes_and_limits(
            ocr_tree_command("inherited").env("BILL_TEST_OCR_TREE_PID_FILE", &inherited_pid),
            None,
            StdDuration::from_millis(150),
            1024,
            1024,
        );
        assert!(matches!(inherited, Err(SubprocessRunError::TimedOut)));
        assert!(
            started.elapsed() < StdDuration::from_millis(1200),
            "must time out well before grandchild 3000ms natural EOF"
        );
        assert!(
            inherited_pid.is_file(),
            "grandchild must inherit the pipes before timeout"
        );

        // Live wrapper + long-lived grandchild: timeout must terminate the live process tree.
        let pid_file = scratch.path().join("live.pid");
        let live_started = Instant::now();
        let live_timeout = run_subprocess_with_pipes_and_limits(
            ocr_tree_command("live").env("BILL_TEST_OCR_TREE_PID_FILE", &pid_file),
            None,
            StdDuration::from_millis(800),
            1024,
            1024,
        );
        assert!(matches!(live_timeout, Err(SubprocessRunError::TimedOut)));
        assert!(
            live_started.elapsed() < StdDuration::from_secs(3),
            "live wrapper + grandchild tree must terminate promptly on timeout"
        );
        let raw_pid = std::fs::read_to_string(&pid_file)
            .expect("wrapper should write grandchild pid before timeout");
        let grandchild_pid: u32 = raw_pid.trim().parse().expect("grandchild pid");
        #[cfg(windows)]
        {
            let probe = Command::new("tasklist")
                .args(["/FI", &format!("PID eq {grandchild_pid}"), "/NH"])
                .output()
                .expect("tasklist probe");
            assert!(
                probe.status.success(),
                "tasklist probe failed with status {:?}: {}",
                probe.status.code(),
                String::from_utf8_lossy(&probe.stderr)
            );
            let stdout = String::from_utf8_lossy(&probe.stdout);
            assert!(
                !stdout.contains(&grandchild_pid.to_string()),
                "grandchild pid {grandchild_pid} should be killed by taskkill /T: {stdout}"
            );
        }
        #[cfg(unix)]
        {
            let probe_deadline = Instant::now() + StdDuration::from_millis(500);
            let mut alive = true;
            while Instant::now() < probe_deadline {
                let probe = Command::new("ps")
                    .args(["-o", "stat=", "-p", &grandchild_pid.to_string()])
                    .output()
                    .expect("ps probe");
                let stat = String::from_utf8_lossy(&probe.stdout).trim().to_string();
                if !probe.status.success() || stat.is_empty() || stat.starts_with('Z') {
                    alive = false;
                    break;
                }
                std::thread::sleep(StdDuration::from_millis(20));
            }
            assert!(
                !alive,
                "grandchild pid {grandchild_pid} should be killed by process group kill"
            );
        }
    }
}
