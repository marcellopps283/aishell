use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    #[error("Process execution failed: {0}")]
    SpawnFailed(String),

    #[error("Timeout reached after {0} seconds")]
    Timeout(u64),
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ExecutionResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub rtk_sanitized_stdout: String,
    pub rtk_sanitized_stderr: String,
    pub timed_out: bool,
}

pub async fn execute_cmd(
    cmd: &str,
    args: &[&str],
    cwd: Option<&Path>,
    timeout_secs: Option<u64>,
) -> Result<ExecutionResult, ExecError> {
    execute_cmd_full(cmd, args, timeout_secs, cwd, None, 1000).await
}

pub async fn execute_cmd_full(
    cmd: &str,
    args: &[&str],
    timeout_secs: Option<u64>,
    cwd: Option<&Path>,
    stdin_data: Option<&str>,
    max_tokens: usize,
) -> Result<ExecutionResult, ExecError> {
    let (real_cmd, real_args) = if cfg!(windows) {
        match cmd {
            "echo" => {
                let line = format!("echo {}", args.join(" "));
                ("cmd".to_string(), vec!["/C".to_string(), line])
            }
            "cat" => {
                let target = if args.is_empty() { "NUL".to_string() } else { args.join(" ") };
                let line = format!("type {}", target);
                ("cmd".to_string(), vec!["/C".to_string(), line])
            }
            "pwd" => ("cmd".to_string(), vec!["/C".to_string(), "cd".to_string()]),
            "sleep" => {
                let sec: u64 = args.first().and_then(|s| s.parse().ok()).unwrap_or(1);
                ("cmd".to_string(), vec!["/C".to_string(), format!("ping 127.0.0.1 -n {}", sec + 1)])
            }
            "cmd" => {
                if !args.is_empty() && (args[0] == "/C" || args[0] == "/c") {
                    let cmd_line = args[1..].join(" ");
                    ("cmd".to_string(), vec!["/C".to_string(), cmd_line])
                } else {
                    (cmd.to_string(), args.iter().map(|s| s.to_string()).collect())
                }
            }
            _ => (cmd.to_string(), args.iter().map(|s| s.to_string()).collect()),
        }
    } else {
        (cmd.to_string(), args.iter().map(|s| s.to_string()).collect())
    };

    let mut command = Command::new(&real_cmd);
    command.args(&real_args);

    if let Some(dir) = cwd {
        command.current_dir(dir);
    }

    // Inject non-interactive environment variables
    command
        .env("CI", "1")
        .env("PAGER", "cat")
        .env("GIT_PAGER", "cat")
        .env("DEBIAN_FRONTEND", "noninteractive")
        .env("PIP_NO_INPUT", "true");

    if stdin_data.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }

    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());

    let mut child = command
        .spawn()
        .map_err(|e| ExecError::SpawnFailed(e.to_string()))?;

    if let Some(input) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes()).await;
            let _ = stdin.flush().await;
        }
    }

    let stdout_handle = child.stdout.take();
    let stderr_handle = child.stderr.take();

    let read_stdout = async move {
        let mut buf = Vec::new();
        if let Some(mut h) = stdout_handle {
            let _ = AsyncReadExt::read_to_end(&mut h, &mut buf).await;
        }
        buf
    };

    let read_stderr = async move {
        let mut buf = Vec::new();
        if let Some(mut h) = stderr_handle {
            let _ = AsyncReadExt::read_to_end(&mut h, &mut buf).await;
        }
        buf
    };

    let timeout_duration = timeout_secs.map(Duration::from_secs);

    let (stdout_bytes, stderr_bytes, exit_code, timed_out) = match timeout_duration {
        Some(dur) => {
            let wait_fut = async {
                let (out, err, status_res) = tokio::join!(read_stdout, read_stderr, child.wait());
                (out, err, status_res)
            };
            match tokio::time::timeout(dur, wait_fut).await {
                Ok((out, err, Ok(status))) => {
                    let code = status.code().unwrap_or(-1);
                    (out, err, code, false)
                }
                Ok((_out, _err, Err(e))) => return Err(ExecError::SpawnFailed(e.to_string())),
                Err(_) => {
                    let _ = child.kill().await;
                    (Vec::new(), Vec::new(), 124, true)
                }
            }
        }
        None => {
            let (out, err, status_res) = tokio::join!(read_stdout, read_stderr, child.wait());
            match status_res {
                Ok(status) => (out, err, status.code().unwrap_or(-1), false),
                Err(e) => return Err(ExecError::SpawnFailed(e.to_string())),
            }
        }
    };

    let stdout_str = String::from_utf8_lossy(&stdout_bytes).to_string();
    let stderr_str = String::from_utf8_lossy(&stderr_bytes).to_string();

    let sanitized_stdout = crate::rtk::sanitize_output(&stdout_str, max_tokens);
    let sanitized_stderr = crate::rtk::sanitize_output(&stderr_str, max_tokens);

    Ok(ExecutionResult {
        exit_code,
        stdout: stdout_str,
        stderr: stderr_str,
        rtk_sanitized_stdout: sanitized_stdout.cleaned_text,
        rtk_sanitized_stderr: sanitized_stderr.cleaned_text,
        timed_out,
    })
}
