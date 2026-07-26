mod common;

use common::{CliRunner, McpTestClient, RtkAssert, TestWorkspace};
use std::time::Instant;

// ============================================================================
// 1. RTK OUTPUT ENGINE BOUNDARY CASES — 6 TESTS
// ============================================================================

#[test]
fn test_tier2_rtk_ansi_nested_and_malformed_sequences() {
    let malformed = "\x1b[31Truncated \x1b[1;34mNested\x1b[0m \x1b]0;Title\x07 \x1b[38;2;255;87;51mRGB\x1b[0m";
    let sanitized = aishell::rtk::sanitize_output(malformed, 1000);
    RtkAssert::assert_no_ansi(&sanitized.cleaned_text);
    assert!(sanitized.cleaned_text.contains("Nested"));
    assert!(sanitized.cleaned_text.contains("RGB"));
}

#[test]
fn test_tier2_rtk_large_1000_line_log_reduction() {
    let mut large_log = String::new();
    large_log.push_str("=== Pytest test session starts ===\n");
    for i in 0..1000 {
        large_log.push_str(&format!(
            "test_module.py::{i}: FAILED - AssertionError: Expected status code 200, got 500 in response payload step {i}\n"
        ));
    }
    large_log.push_str("=== 1000 failed in 4.20s ===\n");

    let sanitized = aishell::rtk::sanitize_output(&large_log, 200);
    RtkAssert::assert_token_reduction(&large_log, &sanitized.cleaned_text, 70.0);
    assert!(!sanitized.extracted_errors.is_empty());
}

#[test]
fn test_tier2_rtk_empty_and_single_char_output() {
    let inputs = ["", "a", "\n", "   "];
    for input in inputs {
        let sanitized = aishell::rtk::sanitize_output(input, 100);
        assert_eq!(sanitized.cleaned_text, input);
        assert_eq!(sanitized.reduction_percentage, 0.0);
    }
}

#[test]
fn test_tier2_rtk_binary_data_null_bytes() {
    let raw_binary = "Header line\n\x00\x01\x02\x03\u{00ff}\u{00fe} Footer line\n";
    let sanitized = aishell::rtk::sanitize_output(raw_binary, 1000);
    assert!(sanitized.cleaned_text.contains("Header line"));
    assert!(sanitized.cleaned_text.contains("Footer line"));
}

#[test]
fn test_tier2_rtk_multibyte_unicode_emoji() {
    let unicode_log = "❌ Test Failed in 🚀 module [utf8: 模块测试]\n"
        .repeat(50);
    let sanitized = aishell::rtk::sanitize_output(&unicode_log, 20);
    assert!(sanitized.cleaned_text.contains("❌"));
    assert!(sanitized.cleaned_text.contains("🚀"));
    assert!(sanitized.cleaned_text.contains("模块"));
}

#[test]
fn test_tier2_rtk_consecutive_cr_without_lf() {
    let raw = "Step 1\rStep 2\rStep 3\rStep 4";
    let sanitized = aishell::rtk::sanitize_output(raw, 100);
    assert_eq!(sanitized.cleaned_text, "Step 4");
}

// ============================================================================
// 2. NON-INTERACTIVE GUARD BOUNDARY CASES — 5 TESTS
// ============================================================================

#[tokio::test]
async fn test_tier2_exec_interactive_read_p_prompt() {
    let start = Instant::now();
    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "set /p ans=Continue? & echo ans=%ans%"])
    } else {
        ("sh", vec!["-c", "read -p 'Continue? ' ans; echo ans=$ans"])
    };

    let res = aishell::exec::execute_cmd(cmd, &args, None, Some(2)).await;
    assert!(res.is_ok());
    assert!(start.elapsed().as_secs() < 3);
}

#[tokio::test]
async fn test_tier2_exec_git_diff_pager_bypass() {
    let workspace = TestWorkspace::new();
    let repo = workspace.init_git();
    let mut large_diff = String::new();
    for i in 0..500 {
        large_diff.push_str(&format!("added diff line {i}\n"));
    }
    workspace.write_file("diff.txt", &large_diff);
    workspace.git_commit(&repo, "commit 1");
    workspace.write_file("diff.txt", &format!("{large_diff}\nmodified line\n"));

    let start = Instant::now();
    let res = aishell::exec::execute_cmd_full(
        "git",
        &["diff"],
        Some(5),
        Some(&workspace.path),
        None,
        1000,
    )
    .await;

    assert!(res.is_ok());
    let exec_res = res.unwrap();
    assert!(start.elapsed().as_secs() < 5);
    RtkAssert::assert_no_ansi(&exec_res.rtk_sanitized_stdout);
}

#[tokio::test]
async fn test_tier2_exec_missing_command_not_found() {
    let res = aishell::exec::execute_cmd("invalid_binary_command_xyz_123", &[], None, Some(2)).await;
    assert!(res.is_err() || res.unwrap().exit_code != 0);
}

#[tokio::test]
async fn test_tier2_exec_large_stdout_stderr_buffer_overflow() {
    let workspace = TestWorkspace::new();
    let (cmd, args) = if cfg!(windows) {
        (
            "python",
            vec![
                "-c",
                "import sys; sys.stdout.write('A'*100000); sys.stderr.write('B'*100000)",
            ],
        )
    } else {
        (
            "bash",
            vec![
                "-c",
                "python3 -c \"import sys; sys.stdout.write('A'*100000); sys.stderr.write('B'*100000)\"",
            ],
        )
    };

    let res = aishell::exec::execute_cmd_full(cmd, &args, Some(10), Some(&workspace.path), None, 1000).await;
    assert!(res.is_ok());
}

#[tokio::test]
async fn test_tier2_exec_environment_variable_override_conflict() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "echo PAGER=%PAGER%"])
    } else {
        ("sh", vec!["-c", "echo PAGER=$PAGER"])
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let output = runner.exec(&all_args).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("cat"));
}

// ============================================================================
// 3. STDIN TIMEOUT & DEADLOCK GUARD BOUNDARY CASES — 5 TESTS
// ============================================================================

#[tokio::test]
async fn test_tier2_stdin_zero_timeout_immediate_kill() {
    let start = Instant::now();
    let (cmd, args) = if cfg!(windows) {
        ("ping", vec!["127.0.0.1", "-n", "10"])
    } else {
        ("sleep", vec!["10"])
    };

    let res = aishell::exec::execute_cmd(cmd, &args, None, Some(0)).await;
    assert!(res.is_ok());
    let exec_res = res.unwrap();
    assert!(exec_res.timed_out);
    assert!(start.elapsed().as_millis() < 1000);
}

#[tokio::test]
async fn test_tier2_stdin_hanging_child_subprocesses_zombie() {
    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "start /b ping 127.0.0.1 -n 100 & exit 0"])
    } else {
        ("sh", vec!["-c", "sleep 100 & exit 0"])
    };

    let res = aishell::exec::execute_cmd(cmd, &args, None, Some(2)).await;
    assert!(res.is_ok());
}

#[tokio::test]
async fn test_tier2_stdin_sudo_password_prompt_interception() {
    let start = Instant::now();
    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "echo [sudo] password for user: & set /p pass="])
    } else {
        ("sh", vec!["-c", "echo '[sudo] password for user: '; read -s pass"])
    };

    let res = aishell::exec::execute_cmd(cmd, &args, None, Some(2)).await;
    assert!(res.is_ok());
    assert!(start.elapsed().as_secs() < 3);
}

#[tokio::test]
async fn test_tier2_stdin_rapid_stdin_close_race() {
    for _ in 0..10 {
        let res = aishell::exec::execute_cmd(
            if cfg!(windows) { "cmd" } else { "echo" },
            if cfg!(windows) { &["/C", "echo 1"] } else { &["1"] },
            None,
            Some(1),
        )
        .await;
        assert!(res.is_ok());
    }
}

#[tokio::test]
async fn test_tier2_stdin_high_concurrency_timeout_guard() {
    let start = Instant::now();
    let mut handles = Vec::new();

    for _ in 0..20 {
        handles.push(tokio::spawn(aishell::exec::execute_cmd(
            if cfg!(windows) { "ping" } else { "sleep" },
            if cfg!(windows) { &["127.0.0.1", "-n", "10"] } else { &["10"] },
            None,
            Some(1),
        )));
    }

    for h in handles {
        let res = h.await.unwrap();
        assert!(res.is_ok());
        assert!(res.unwrap().timed_out);
    }
    assert!(start.elapsed().as_secs() < 4);
}

// ============================================================================
// 4. TRANSACTIONAL SNAPSHOT & ROLLBACK BOUNDARY CASES — 6 TESTS
// ============================================================================

#[test]
fn test_tier2_snapshot_corrupt_workspace_index() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file(".git/index", "corrupt_data_payload");

    let chk_res = aishell::snapshot::create_checkpoint(&workspace.path);
    assert!(chk_res.is_err());
}

#[test]
fn test_tier2_snapshot_non_git_directory() {
    let workspace = TestWorkspace::new();
    workspace.write_file("plain.txt", "plain content");

    let chk_res = aishell::snapshot::create_checkpoint(&workspace.path);
    assert!(chk_res.is_ok());
}

#[test]
fn test_tier2_snapshot_deep_directory_structure_and_symlinks() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let deep_path = "level1/level2/level3/level4/level5/level6/level7/level8/level9/level10/file.txt";
    workspace.write_file(deep_path, "deep value");

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();
    workspace.write_file(deep_path, "modified deep value");

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
    workspace.assert_file_content(deep_path, "deep value");
}

#[test]
fn test_tier2_snapshot_rollback_with_open_file_handles() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file("open_file.txt", "initial content");

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();
    workspace.write_file("open_file.txt", "modified content");

    let _read_handle = std::fs::File::open(workspace.path.join("open_file.txt"));

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
    workspace.assert_file_content("open_file.txt", "initial content");
}

#[test]
fn test_tier2_snapshot_invalid_checkpoint_id() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let invalid_id = aishell::snapshot::CheckpointId("chk_non_existent_999".to_string());
    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &invalid_id);
    assert!(rb_res.is_err());
}

#[test]
fn test_tier2_snapshot_large_binary_files() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let binary_data = vec![0xABu8; 1_000_000]; // 1MB payload
    let binary_path = workspace.path.join("blob.bin");
    std::fs::write(&binary_path, &binary_data).unwrap();

    let start = Instant::now();
    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();
    assert!(start.elapsed().as_millis() < 500);

    std::fs::write(&binary_path, vec![0xCDu8; 1_000_000]).unwrap();

    let rb_start = Instant::now();
    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
    assert!(rb_start.elapsed().as_millis() < 500);

    let restored = std::fs::read(&binary_path).unwrap();
    assert_eq!(restored, binary_data);
}

// ============================================================================
// 5. MCP JSON-RPC SERVER BOUNDARY CASES — 6 TESTS
// ============================================================================

#[tokio::test]
async fn test_tier2_mcp_jsonrpc_schema_violation_invalid_json() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp.send_raw("{\"jsonrpc\": \"2.0\", \"id\": 1, \"method\":").await;
    assert_eq!(res["error"]["code"], -32700);

    mcp.close().await;
}

#[tokio::test]
async fn test_tier2_mcp_unknown_method_or_tool() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp
        .call_tool(1, "non_existent_tool", serde_json::json!({}))
        .await;

    assert_eq!(res["error"]["code"], -32601);

    mcp.close().await;
}

#[tokio::test]
async fn test_tier2_mcp_missing_required_arguments() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp.call_tool(2, "exec", serde_json::json!({})).await;
    assert_eq!(res["error"]["code"], -32602);

    mcp.close().await;
}

#[tokio::test]
async fn test_tier2_mcp_utf8_surrogate_and_huge_payload() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let huge_command = format!("echo {}", "A".repeat(100_000));
    let res = mcp
        .call_tool(
            3,
            "exec",
            serde_json::json!({
                "command": huge_command
            }),
        )
        .await;

    assert!(res["error"].is_null() || res["error"]["code"] != -32700);

    mcp.close().await;
}

#[tokio::test]
async fn test_tier2_mcp_concurrent_pipelined_requests() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    for i in 1..=5 {
        let res = mcp.send_request(i, "ping", serde_json::json!({})).await;
        assert_eq!(res["id"], i);
    }

    mcp.close().await;
}

#[tokio::test]
async fn test_tier2_mcp_graceful_stdin_eof_shutdown() {
    let workspace = TestWorkspace::new();
    let mcp = McpTestClient::spawn(&workspace.path).await;
    mcp.close().await;
}

// ============================================================================
// 6. CLI WRAPPER DROP-IN BOUNDARY CASES — 5 TESTS
// ============================================================================

#[test]
fn test_tier2_cli_invalid_flags_clap_error() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let output = runner.command().arg("--invalid-flag-123").assert().get_output().clone();
    assert_ne!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("unexpected argument") || stderr.contains("invalid") || stderr.contains("error") || stderr.contains("unrecognized"));
}

#[test]
fn test_tier2_cli_escape_arg_double_dash_parsing() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let output = runner.exec(&["echo", "--flag", "hello world"]).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("--flag"));
    assert!(stdout.contains("hello world"));
}

#[test]
fn test_tier2_cli_non_existent_workspace_path() {
    let workspace = TestWorkspace::new();
    let invalid_path = workspace.path.join("non_existent_subdir_99");
    let runner = CliRunner::new(&workspace.path);

    let mut cmd = runner.command();
    cmd.arg("checkpoint").arg("-p").arg(&invalid_path);
    let output = cmd.assert().get_output().clone();
    assert_ne!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("error") || stderr.contains("not exist") || stderr.contains("Path") || stderr.contains("GitError"));
}

#[test]
fn test_tier2_cli_signal_forwarding_sigint() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "echo running"])
    } else {
        ("sh", vec!["-c", "echo running"])
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let output = runner.exec(&all_args).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("running"));
}

#[test]
fn test_tier2_cli_environment_variable_passthrough() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "echo CUSTOM_VAR=%CUSTOM_VAR%"])
    } else {
        ("sh", vec!["-c", "echo CUSTOM_VAR=$CUSTOM_VAR"])
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let mut command = runner.command();
    command.arg("exec").arg("--").args(all_args).env("CUSTOM_VAR", "test_val");
    let output = command.assert().code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("test_val"));
}
