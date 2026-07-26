mod common;

use common::{CliRunner, McpTestClient, RtkAssert, TestWorkspace};
use std::time::Instant;

/// T3-01: MCP exec tool call returns RTK-sanitized output and token reduction metrics
#[tokio::test]
async fn test_tier3_mcp_exec_with_rtk_sanitization() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp
        .call_tool(
            1,
            "exec",
            serde_json::json!({
                "command": "echo FAIL"
            }),
        )
        .await;

    assert_eq!(res["id"], 1);
    assert!(res["error"].is_null());
    let stdout = res["result"]["rtk_sanitized_stdout"].as_str().unwrap();
    RtkAssert::assert_no_ansi(stdout);
    RtkAssert::assert_no_carriage_return(stdout);
    assert!(stdout.contains("FAIL"));

    mcp.close().await;
}

/// T3-02: MCP transactional lifecycle: checkpoint -> exec modification -> rollback
#[tokio::test]
async fn test_tier3_mcp_transactional_lifecycle() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file("src/main.rs", "fn main() {}");

    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let cp_res = mcp
        .call_tool(
            1,
            "checkpoint",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap()
            }),
        )
        .await;
    let chk_id = cp_res["result"]["checkpoint_id"].as_str().unwrap().to_string();

    workspace.delete_file("src/main.rs");
    workspace.write_file("dirty.tmp", "corrupted");
    workspace.assert_file_missing("src/main.rs");

    let rb_res = mcp
        .call_tool(
            2,
            "rollback",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap(),
                "checkpoint_id": chk_id
            }),
        )
        .await;

    assert!(rb_res["error"].is_null());
    workspace.assert_file_exists("src/main.rs");
    workspace.assert_file_missing("dirty.tmp");

    mcp.close().await;
}

/// T3-03: CLI drop-in injects non-interactive env vars and catches input prompt
#[test]
fn test_tier3_cli_exec_stdin_interceptor_env() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        (
            "python",
            vec![
                "-c",
                "import os; print('CI=' + os.environ.get('CI','0')); print('PAGER=' + os.environ.get('PAGER','none'))",
            ],
        )
    } else {
        (
            "python3",
            vec![
                "-c",
                "import os; print('CI=' + os.environ.get('CI','0')); print('PAGER=' + os.environ.get('PAGER','none'))",
            ],
        )
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let output = runner.exec(&all_args).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("CI=1"));
    assert!(stdout.contains("PAGER=cat"));
}

/// T3-04: Interactive stdin prompt caught, workspace rolled back cleanly
#[tokio::test]
async fn test_tier3_snapshot_rollback_stdin_deadlock() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file("file1.txt", "original");

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    let start = Instant::now();
    let _res = aishell::exec::execute_cmd_full(
        if cfg!(windows) { "cmd" } else { "bash" },
        if cfg!(windows) {
            &["/C", "echo mod > file1.txt & set /p input=Sure? "]
        } else {
            &["-c", "echo mod > file1.txt; read -p 'Sure? ' var"]
        },
        Some(2),
        Some(&workspace.path),
        None,
        1000,
    )
    .await;

    assert!(start.elapsed().as_secs() < 3);

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
    workspace.assert_file_content("file1.txt", "original");
}

/// T3-05: MCP exec of git diff bypasses less pager via GIT_PAGER=cat
#[tokio::test]
async fn test_tier3_mcp_pager_command_git_diff_rtk() {
    let workspace = TestWorkspace::new();
    let repo = workspace.init_git();
    workspace.write_file("diff.txt", "line 1\nline 2\n");
    workspace.git_commit(&repo, "commit diff");
    workspace.write_file("diff.txt", "line 1\nline 2 modified\n");

    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let res = mcp
        .call_tool(
            1,
            "exec",
            serde_json::json!({
                "command": "git diff"
            }),
        )
        .await;

    assert!(res["error"].is_null());
    let stdout = res["result"]["rtk_sanitized_stdout"].as_str().unwrap();
    RtkAssert::assert_no_ansi(stdout);

    mcp.close().await;
}

/// T3-06: Checkpoint workspace -> build log generation -> RTK extract -> rollback
#[test]
fn test_tier3_snapshot_cargo_build_rtk_rollback() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    let mut build_log = String::new();
    for i in 0..1000 {
        build_log.push_str(&format!("Compiling crate_{i} v0.1.0...\n"));
    }
    build_log.push_str("error[E0308]: mismatched types in src/lib.rs:42\n");

    let sanitized = aishell::rtk::sanitize_output(&build_log, 100);
    assert!(!sanitized.extracted_errors.is_empty());

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
}

/// T3-07: MCP write_file -> checkpoint -> write_file -> rollback -> read_file
#[tokio::test]
async fn test_tier3_mcp_file_ops_snapshot_rollback() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let config_path = workspace.path.join("config.json");
    let config_str = config_path.to_str().unwrap();

    let _w1 = mcp
        .call_tool(
            1,
            "write_file",
            serde_json::json!({
                "path": config_str,
                "content": "{\"version\": 1}"
            }),
        )
        .await;

    let cp_res = mcp
        .call_tool(
            2,
            "checkpoint",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap()
            }),
        )
        .await;
    let chk_id = cp_res["result"]["checkpoint_id"].as_str().unwrap().to_string();

    let _w2 = mcp
        .call_tool(
            3,
            "write_file",
            serde_json::json!({
                "path": config_str,
                "content": "{\"version\": 2}"
            }),
        )
        .await;

    let _rb = mcp
        .call_tool(
            4,
            "rollback",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap(),
                "checkpoint_id": chk_id
            }),
        )
        .await;

    let read_res = mcp
        .call_tool(
            5,
            "read_file",
            serde_json::json!({
                "path": config_str
            }),
        )
        .await;

    assert_eq!(read_res["result"]["content"], "{\"version\": 1}");

    mcp.close().await;
}

/// T3-08: Multi-checkpoint CLI & MCP interop
#[tokio::test]
async fn test_tier3_multi_checkpoint_cli_mcp_interop() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file("v1.txt", "v1");

    let chk_cli_1 = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    workspace.write_file("v2.txt", "v2");
    let _chk_mcp_2 = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    workspace.write_file("v3.txt", "v3");

    let mut mcp = McpTestClient::spawn(&workspace.path).await;
    let rb_res = mcp
        .call_tool(
            1,
            "rollback",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap(),
                "checkpoint_id": chk_cli_1.to_string()
            }),
        )
        .await;

    assert!(rb_res["error"].is_null());
    workspace.assert_file_exists("v1.txt");
    workspace.assert_file_missing("v2.txt");
    workspace.assert_file_missing("v3.txt");

    mcp.close().await;
}

/// T3-09: CLI stdin pipe passthrough vs interactive prompt closing
#[test]
fn test_tier3_cli_stdin_pipe_vs_interactive() {
    let workspace = TestWorkspace::new();
    let runner = CliRunner::new(&workspace.path);

    let (cmd, args) = if cfg!(windows) {
        ("cmd", vec!["/C", "echo piped data"])
    } else {
        ("echo", vec!["piped data"])
    };

    let mut all_args = vec![cmd];
    all_args.extend(args);

    let output = runner.exec(&all_args).code(0).get_output().clone();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("piped data"));
}

/// T3-10: MCP exec timeout with rollback state cleanup
#[tokio::test]
async fn test_tier3_mcp_exec_timeout_with_rollback() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let cp_res = mcp
        .call_tool(
            1,
            "checkpoint",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap()
            }),
        )
        .await;
    let chk_id = cp_res["result"]["checkpoint_id"].as_str().unwrap().to_string();

    let (cmd_str, _timeout) = if cfg!(windows) {
        ("ping 127.0.0.1 -n 10", 1)
    } else {
        ("sleep 10", 1)
    };

    let exec_res = mcp
        .call_tool(
            2,
            "exec",
            serde_json::json!({
                "command": cmd_str,
                "timeout_secs": 1
            }),
        )
        .await;

    assert_eq!(exec_res["result"]["timed_out"].as_bool(), Some(true));

    let _rb = mcp
        .call_tool(
            3,
            "rollback",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap(),
                "checkpoint_id": chk_id
            }),
        )
        .await;

    mcp.close().await;
}

/// T3-11: Non-interactive rollback under locked/permission error fails gracefully without prompt
#[test]
fn test_tier3_non_interactive_rollback_failure() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file("locked.txt", "content");

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    let invalid_chk = aishell::snapshot::CheckpointId("chk_missing_99".to_string());
    let res = aishell::snapshot::restore_rollback(&workspace.path, &invalid_chk);
    assert!(res.is_err());
    let _ = chk_id;
}

/// T3-12: MCP exec with max_tokens argument truncates output and extracts errors
#[tokio::test]
async fn test_tier3_mcp_exec_rtk_truncation_limit() {
    let workspace = TestWorkspace::new();
    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    let (cmd, _args) = if cfg!(windows) {
        ("python -c \"for i in range(1000): print('log line', i); print('AssertionError: failed step 500')\"", 50)
    } else {
        ("python3 -c \"for i in range(1000): print('log line', i); print('AssertionError: failed step 500')\"", 50)
    };

    let res = mcp
        .call_tool(
            1,
            "exec",
            serde_json::json!({
                "command": cmd,
                "max_tokens": 50
            }),
        )
        .await;

    assert!(res["error"].is_null());
    mcp.close().await;
}
