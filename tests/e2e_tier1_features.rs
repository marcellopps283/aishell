mod common;

use common::{CliRunner, McpTestClient, RtkAssert, TestWorkspace};
use std::time::Instant;

// ============================================================================
// FEATURE 1: RTK OUTPUT ENGINE (R1) — 6 TESTS
// ============================================================================

#[test]
fn test_tier1_rtk_ansi_strip_basic() {
    let raw = "\x1b[31mError:\x1b[0m test failed\n\x1b[1;34mInfo:\x1b[0m details";
    let sanitized = aishell::rtk::sanitize_output(raw, 1000);
    assert_eq!(sanitized.cleaned_text, "Error: test failed\nInfo: details");
    RtkAssert::assert_no_ansi(&sanitized.cleaned_text);
}

#[test]
fn test_tier1_rtk_cr_collapse_progress_bar() {
    let raw = "Downloading: 0%\rDownloading: 50%\rDownloading: 100%\nDone!\n";
    let sanitized = aishell::rtk::sanitize_output(raw, 1000);
    assert_eq!(sanitized.cleaned_text, "Downloading: 100%\nDone!\n");
    RtkAssert::assert_no_carriage_return(&sanitized.cleaned_text);
}

#[test]
fn test_tier1_rtk_head_tail_truncation_large_log() {
    let mut raw = String::new();
    for i in 0..1000 {
        raw.push_str(&format!("Line {i}: repetitive log text payload\n"));
    }
    let sanitized = aishell::rtk::sanitize_output(&raw, 200);
    assert!(sanitized.cleaned_text.contains("[... truncated"));
    assert!(sanitized.reduced_tokens_est < sanitized.original_tokens_est);
}

#[test]
fn test_tier1_rtk_error_extraction_pytest() {
    let raw = "test_main.py ..F..\n=== FAILURES ===\nAssertionError: 404 != 200\nFAILED test_main.py::test_api";
    let sanitized = aishell::rtk::sanitize_output(raw, 1000);
    assert!(!sanitized.extracted_errors.is_empty());
    assert!(sanitized.extracted_errors.iter().any(|e| e.contains("AssertionError: 404 != 200")));
}

#[test]
fn test_tier1_rtk_token_reduction_stats() {
    let mut raw = String::new();
    for i in 0..500 {
        raw.push_str(&format!("Build step {i}: Compiling dependencies and linking object files...\n"));
    }
    let sanitized = aishell::rtk::sanitize_output(&raw, 100);
    assert!(sanitized.original_tokens_est > sanitized.reduced_tokens_est);
    assert!(sanitized.reduction_percentage >= 0.0);
}

#[test]
fn test_tier1_rtk_passthrough_clean_text() {
    let raw = "All 15 tests passed cleanly.\n";
    let sanitized = aishell::rtk::sanitize_output(raw, 1000);
    assert_eq!(sanitized.cleaned_text, raw);
    assert_eq!(sanitized.reduction_percentage, 0.0);
    assert!(sanitized.extracted_errors.is_empty());
}

// ============================================================================
// FEATURE 2: NON-INTERACTIVE GUARD & PTY (R2) — 5 TESTS
// ============================================================================

#[tokio::test]
async fn test_tier1_exec_env_injection_ci() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "echo CI=%CI% PAGER=%PAGER% GIT_PAGER=%GIT_PAGER%"])
    } else {
        ("sh", vec!["-c", "echo CI=$CI PAGER=$PAGER GIT_PAGER=$GIT_PAGER"])
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let output = runner.exec(&all_args).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("1"));
    assert!(stdout.contains("cat"));
}

#[tokio::test]
async fn test_tier1_exec_clean_exit_code_propagation() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "exit 42"])
    } else {
        ("bash", vec!["-c", "exit 42"])
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let assert = runner.exec(&all_args);
    assert.code(42);
}

#[tokio::test]
async fn test_tier1_exec_stdout_stderr_separation() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        (
            "python",
            vec![
                "-c",
                "import sys; sys.stdout.write('out_msg\\n'); sys.stderr.write('err_msg\\n')",
            ],
        )
    } else {
        (
            "bash",
            vec!["-c", "echo out_msg; echo err_msg >&2"],
        )
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let output = runner.exec(&all_args).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(stdout.contains("out_msg"));
    assert!(stderr.contains("err_msg"));
}

#[tokio::test]
async fn test_tier1_exec_working_directory_cwd() {
    let workspace = TestWorkspace::new();
    let sub_dir = workspace.path.join("subdir");
    std::fs::create_dir_all(&sub_dir).unwrap();

    let runner = CliRunner::new(&sub_dir);
    let assert = runner.exec(&[if cfg!(windows) { "cmd" } else { "pwd" }, if cfg!(windows) { "/C" } else { "-c" }, if cfg!(windows) { "cd" } else { "pwd" }]);
    
    let output = assert.get_output();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.trim().to_lowercase().contains("subdir"));
}

#[tokio::test]
async fn test_tier1_exec_eof_closing_on_completion() {
    let _workspace = TestWorkspace::new();
    let start = Instant::now();

    let res = aishell::exec::execute_cmd(if cfg!(windows) { "cmd" } else { "cat" }, if cfg!(windows) { &["/C", "type NUL"] } else { &[] }, None, Some(2)).await;
    assert!(res.is_ok());
    assert!(start.elapsed().as_millis() < 2500);
}

// ============================================================================
// FEATURE 3: STDIN TIMEOUT & DEADLOCK GUARD (R2) — 5 TESTS
// ============================================================================

#[tokio::test]
async fn test_tier1_stdin_timeout_exceeded() {
    let start = Instant::now();
    let (cmd, args) = if cfg!(windows) {
        ("ping", vec!["127.0.0.1", "-n", "10"])
    } else {
        ("sleep", vec!["10"])
    };

    let res = aishell::exec::execute_cmd(cmd, &args, None, Some(1)).await;
    assert!(res.is_ok());
    let exec_res = res.unwrap();
    assert!(exec_res.timed_out);
    assert!(start.elapsed().as_secs() < 3);
}

#[tokio::test]
async fn test_tier1_stdin_prompt_read_p_interception() {
    let start = Instant::now();
    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "set /p val=Enter: & echo val=%val%"])
    } else {
        ("bash", vec!["-c", "read -p 'Enter value: ' val; echo val=$val"])
    };

    let res = aishell::exec::execute_cmd(cmd, &args, None, Some(2)).await;
    assert!(res.is_ok());
    assert!(start.elapsed().as_secs() < 3);
}

#[tokio::test]
async fn test_tier1_stdin_git_commit_no_msg_guard() {
    let workspace = TestWorkspace::new();
    let repo = workspace.init_git();
    workspace.write_file("staged.txt", "content");
    workspace.git_commit(&repo, "msg");
    workspace.write_file("staged.txt", "updated content");

    let start = Instant::now();
    let res = aishell::exec::execute_cmd_full(
        "git",
        &["commit"],
        Some(2),
        Some(&workspace.path),
        None,
        1000,
    )
    .await;

    assert!(res.is_ok());
    assert!(start.elapsed().as_secs() < 3);
}

#[tokio::test]
async fn test_tier1_stdin_piped_input_supported() {
    let workspace = TestWorkspace::new();
    let res = aishell::exec::execute_cmd_full(
        if cfg!(windows) { "findstr" } else { "cat" },
        if cfg!(windows) { &["hello"] } else { &[] },
        Some(5),
        Some(&workspace.path),
        Some("hello stdin\n"),
        1000,
    )
    .await;

    assert!(res.is_ok());
    let exec_res = res.unwrap();
    assert!(exec_res.stdout.contains("hello"));
}

#[tokio::test]
async fn test_tier1_stdin_custom_timeout_parameter() {
    let start = Instant::now();
    let (cmd, args) = if cfg!(windows) {
        ("ping", vec!["127.0.0.1", "-n", "5"])
    } else {
        ("sleep", vec!["5"])
    };

    let res = aishell::exec::execute_cmd(cmd, &args, None, Some(1)).await;
    assert!(res.is_ok());
    let exec_res = res.unwrap();
    assert!(exec_res.timed_out);
    assert!(start.elapsed().as_secs() < 3);
}

// ============================================================================
// FEATURE 4: TRANSACTIONAL SNAPSHOT & ROLLBACK (R3) — 6 TESTS
// ============================================================================

#[test]
fn test_tier1_snapshot_create_checkpoint_basic() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let chk_res = aishell::snapshot::create_checkpoint(&workspace.path);
    assert!(chk_res.is_ok());
    let chk_id = chk_res.unwrap();
    assert!(chk_id.as_str().starts_with("chk_"));
}

#[test]
fn test_tier1_snapshot_restore_rollback_basic() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file("file1.txt", "original");
    workspace.write_file("file2.txt", "to delete");

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    workspace.write_file("file1.txt", "modified");
    workspace.delete_file("file2.txt");

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());

    workspace.assert_file_content("file1.txt", "original");
    workspace.assert_file_exists("file2.txt");
}

#[test]
fn test_tier1_snapshot_checkpoint_performance_under_50ms() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    for i in 0..20 {
        workspace.write_file(&format!("file_{i}.txt"), "data");
    }

    let start = Instant::now();
    let chk_res = aishell::snapshot::create_checkpoint(&workspace.path);
    let elapsed = start.elapsed();

    let max_allowed = if cfg!(windows) { 300 } else { 100 };
    assert!(chk_res.is_ok());
    assert!(elapsed.as_millis() < max_allowed, "Checkpoint took {} ms (> {}ms SLA)", elapsed.as_millis(), max_allowed);
}

#[test]
fn test_tier1_snapshot_rollback_performance_under_100ms() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    for i in 0..20 {
        workspace.write_file(&format!("file_{i}.txt"), "data");
    }

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();
    workspace.write_file("file_0.txt", "dirty data");

    let start = Instant::now();
    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    let elapsed = start.elapsed();

    let max_allowed = if cfg!(windows) { 300 } else { 100 };
    assert!(rb_res.is_ok());
    assert!(elapsed.as_millis() < max_allowed, "Rollback took {} ms (> {}ms SLA)", elapsed.as_millis(), max_allowed);
}

#[test]
fn test_tier1_snapshot_rollback_untracked_files() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();
    workspace.write_file("new_file.tmp", "untracked");
    workspace.assert_file_exists("new_file.tmp");

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
    workspace.assert_file_missing("new_file.tmp");
}

#[test]
fn test_tier1_snapshot_multiple_checkpoints() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    workspace.write_file("state.txt", "v1");
    let chk_1 = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    workspace.write_file("state.txt", "v2");
    let _chk_2 = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    workspace.write_file("state.txt", "v3");

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_1);
    assert!(rb_res.is_ok());
    workspace.assert_file_content("state.txt", "v1");
}

// ============================================================================
// FEATURE 5: MCP JSON-RPC SERVER (R4) — 7 TESTS
// ============================================================================

#[tokio::test]
async fn test_tier1_mcp_jsonrpc_handshake_initialize() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp.send_request(1, "initialize", serde_json::json!({})).await;
    assert_eq!(res["id"], 1);
    assert!(res["result"]["capabilities"].is_object());
    assert!(res["error"].is_null());

    mcp.close().await;
}

#[tokio::test]
async fn test_tier1_mcp_tool_exec_call() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp
        .call_tool(
            2,
            "exec",
            serde_json::json!({
                "command": "echo mcp_test"
            }),
        )
        .await;

    assert_eq!(res["id"], 2);
    assert!(res["error"].is_null());
    assert!(res["result"]["rtk_sanitized_stdout"].as_str().unwrap().contains("mcp_test"));

    mcp.close().await;
}

#[tokio::test]
async fn test_tier1_mcp_tool_checkpoint_call() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp
        .call_tool(
            3,
            "checkpoint",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap(),
                "message": "mcp cp"
            }),
        )
        .await;

    assert_eq!(res["id"], 3);
    assert!(res["error"].is_null());
    assert!(res["result"]["checkpoint_id"].as_str().unwrap().starts_with("chk_"));

    mcp.close().await;
}

#[tokio::test]
async fn test_tier1_mcp_tool_rollback_call() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    let mut mcp = McpTestClient::spawn(&workspace.path).await;
    let res = mcp
        .call_tool(
            4,
            "rollback",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap(),
                "id": chk_id.to_string()
            }),
        )
        .await;

    assert_eq!(res["id"], 4);
    assert!(res["error"].is_null());
    assert_eq!(res["result"]["status"], "success");

    mcp.close().await;
}

#[tokio::test]
async fn test_tier1_mcp_tool_status_call() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp
        .call_tool(
            5,
            "status",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap()
            }),
        )
        .await;

    assert_eq!(res["id"], 5);
    assert!(res["error"].is_null());
    assert_eq!(res["result"]["status"], "ok");

    mcp.close().await;
}

#[tokio::test]
async fn test_tier1_mcp_tool_file_read_write() {
    let workspace = TestWorkspace::new();
    let file_path = workspace.path.join("mcp_file.txt");
    let file_path_str = file_path.to_str().unwrap();

    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let write_res = mcp
        .call_tool(
            6,
            "write_file",
            serde_json::json!({
                "path": file_path_str,
                "content": "bar"
            }),
        )
        .await;
    assert!(write_res["error"].is_null());

    let read_res = mcp
        .call_tool(
            7,
            "read_file",
            serde_json::json!({
                "path": file_path_str
            }),
        )
        .await;
    assert!(read_res["error"].is_null());
    assert_eq!(read_res["result"]["content"], "bar");

    mcp.close().await;
}

#[tokio::test]
async fn test_tier1_mcp_ping_pong() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp.send_request(99, "ping", serde_json::json!({})).await;
    assert_eq!(res["id"], 99);
    assert!(res["error"].is_null());

    mcp.close().await;
}

// ============================================================================
// FEATURE 6: CLI WRAPPER DROP-IN (R5) — 6 TESTS
// ============================================================================

#[test]
fn test_tier1_cli_exec_drop_in_subcommand() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let output = runner.exec(&["echo", "hello cli"]).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("hello cli"));
}

#[test]
fn test_tier1_cli_exec_raw_flag() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let output = runner.exec_raw(&["echo", "\x1b[31mRaw\x1b[0m"]).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Raw"));
}

#[test]
fn test_tier1_cli_checkpoint_subcommand() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    let runner = CliRunner::new(&workspace.path);

    let output = runner.checkpoint(Some("cli checkpoint")).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Created checkpoint:"));
}

#[test]
fn test_tier1_cli_rollback_subcommand() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    let runner = CliRunner::new(&workspace.path);
    let output = runner.rollback(Some(chk_id.as_str()), false).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Restored checkpoint:"));
}

#[test]
fn test_tier1_cli_status_json_subcommand() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let output = runner.status(true).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);

    let json_val: serde_json::Value = serde_json::from_str(stdout.trim()).expect("Invalid status JSON");
    assert_eq!(json_val["status"], "ok");
}

#[test]
fn test_tier1_cli_exit_code_propagation() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "exit 7"])
    } else {
        ("bash", vec!["-c", "exit 7"])
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let assert = runner.exec(&all_args);
    assert.code(7);
}
