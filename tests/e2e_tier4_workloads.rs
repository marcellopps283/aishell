mod common;

use common::{McpTestClient, RtkAssert, TestWorkspace};
use std::time::Instant;

/// T4-01: SWE-bench Pytest runner simulation (1200-line log, ANSI removal, >75% reduction, traceback extraction, rollback)
#[tokio::test]
async fn test_tier4_swe_bench_pytest_runner() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file("src/core.py", "def add(a, b):\n    return a + b\n");
    workspace.write_file("tests/test_core.py", "def test_add():\n    assert add(1, 2) == 3\n");

    let max_cp = if cfg!(windows) { 300 } else { 100 };
    let start_cp = Instant::now();
    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();
    assert!(start_cp.elapsed().as_millis() < max_cp);

    // Modify files introducing failure
    workspace.write_file("src/core.py", "def add(a, b):\n    return a - b\n");

    let mut mock_pytest_output = String::new();
    mock_pytest_output.push_str("\x1b[1m=== Pytest Test Session Starts ===\x1b[0m\n");
    for i in 0..1200 {
        mock_pytest_output.push_str(&format!(
            "\x1b[31mtests/test_core.py::{i}: FAILED - AssertionError: 1 - 2 != 3\x1b[0m\n"
        ));
    }
    mock_pytest_output.push_str("\x1b[31m=== 1200 failed in 1.45s ===\x1b[0m\n");

    let sanitized = aishell::rtk::sanitize_output(&mock_pytest_output, 200);

    RtkAssert::assert_no_ansi(&sanitized.cleaned_text);
    RtkAssert::assert_token_reduction(&mock_pytest_output, &sanitized.cleaned_text, 75.0);
    assert!(!sanitized.extracted_errors.is_empty());

    let start_rb = Instant::now();
    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
    assert!(start_rb.elapsed().as_millis() < max_cp);

    workspace.assert_file_content("src/core.py", "def add(a, b):\n    return a + b\n");
}

/// T4-02: SWE-bench Cargo test runner (2500-line cargo build log, \r collapse, rustc error E0308 extraction)
#[tokio::test]
async fn test_tier4_swe_bench_rust_cargo_test() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    let mut cargo_log = String::new();
    for i in 0..2500 {
        cargo_log.push_str(&format!(
            "Building crate_{i} v0.1.0... \rCompiling crate_{i} v0.1.0...\n"
        ));
    }
    cargo_log.push_str("error[E0308]: mismatched types\n  --> src/lib.rs:42:5\n");

    let sanitized = aishell::rtk::sanitize_output(&cargo_log, 300);

    RtkAssert::assert_no_carriage_return(&sanitized.cleaned_text);
    assert!(sanitized.extracted_errors.iter().any(|e| e.contains("E0308")));

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
}

/// T4-03: SWE-bench 3-step repair loop (fail -> hang timeout kill -> rollback -> success)
#[tokio::test]
async fn test_tier4_swe_bench_multistep_repair_loop() {
    let workspace = TestWorkspace::new();
    let repo = workspace.init_git();
    workspace.write_file("solver.py", "def solve(): return True\n");
    workspace.git_commit(&repo, "Add solver.py");

    let cp_0 = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    // Step 1: Attempt 1 (Failed execution)
    workspace.write_file("solver.py", "def solve(): return False\n");
    let res_1 = aishell::exec::execute_cmd_full(
        if cfg!(windows) { "cmd" } else { "bash" },
        if cfg!(windows) { &["/C", "exit 1"] } else { &["-c", "exit 1"] },
        Some(5),
        Some(&workspace.path),
        None,
        1000,
    )
    .await
    .unwrap();
    assert_eq!(res_1.exit_code, 1);

    // Step 2: Attempt 2 (Infinite loop hang -> timeout kill -> rollback)
    workspace.write_file("solver.py", "while True: pass\n");
    let start_timeout = Instant::now();
    let res_2 = aishell::exec::execute_cmd_full(
        if cfg!(windows) { "ping" } else { "sleep" },
        if cfg!(windows) { &["127.0.0.1", "-n", "10"] } else { &["10"] },
        Some(1),
        Some(&workspace.path),
        None,
        1000,
    )
    .await
    .unwrap();
    assert!(res_2.timed_out);
    assert!(start_timeout.elapsed().as_secs() < 3);

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &cp_0);
    assert!(rb_res.is_ok());
    workspace.assert_file_content("solver.py", "def solve(): return True\n");

    // Step 3: Attempt 3 (Correct fix)
    let res_3 = aishell::exec::execute_cmd_full(
        if cfg!(windows) { "cmd" } else { "bash" },
        if cfg!(windows) { &["/C", "echo OK"] } else { &["-c", "echo OK"] },
        Some(5),
        Some(&workspace.path),
        None,
        1000,
    )
    .await
    .unwrap();
    assert_eq!(res_3.exit_code, 0);
}

/// T4-04: CI Git prompt interception (git diff pager bypass, git commit no -m guard)
#[tokio::test]
async fn test_tier4_ci_git_prompt_interception() {
    let workspace = TestWorkspace::new();
    let repo = workspace.init_git();
    workspace.write_file("test.txt", "line 1\n");
    workspace.git_commit(&repo, "initial");
    workspace.write_file("test.txt", "line 1\nmodified\n");

    let start = Instant::now();

    // 1. git diff pager bypass
    let diff_res = aishell::exec::execute_cmd_full(
        "git",
        &["diff"],
        Some(5),
        Some(&workspace.path),
        None,
        1000,
    )
    .await
    .unwrap();
    RtkAssert::assert_no_ansi(&diff_res.rtk_sanitized_stdout);

    // 2. git commit (no -m) guard
    let commit_res = aishell::exec::execute_cmd_full(
        "git",
        &["commit"],
        Some(2),
        Some(&workspace.path),
        None,
        1000,
    )
    .await
    .unwrap();
    assert!(commit_res.exit_code != 0 || commit_res.timed_out);

    assert!(start.elapsed().as_secs() < 5);
}

/// T4-05: Full MCP evaluation episode (initialize -> checkpoint -> write_file -> exec -> rollback -> read_file)
#[tokio::test]
async fn test_tier4_mcp_server_full_swe_episode() {
    let workspace = TestWorkspace::new();
    workspace.init_git();

    let mut mcp = McpTestClient::spawn(&workspace.path).await;

    // 1. Handshake
    let init_res = mcp.send_request(1, "initialize", serde_json::json!({})).await;
    assert!(init_res["error"].is_null());

    // 2. Checkpoint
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

    // 3. Edit Code
    let app_path = workspace.path.join("src/app.py");
    let app_str = app_path.to_str().unwrap();

    let _write_res = mcp
        .call_tool(
            3,
            "write_file",
            serde_json::json!({
                "path": app_str,
                "content": "print('updated')"
            }),
        )
        .await;

    // 4. Run Exec
    let exec_res = mcp
        .call_tool(
            4,
            "exec",
            serde_json::json!({
                "command": "python -c \"print('testing')\""
            }),
        )
        .await;
    assert!(exec_res["error"].is_null());

    // 5. Rollback
    let rb_res = mcp
        .call_tool(
            5,
            "rollback",
            serde_json::json!({
                "path": workspace.path.to_str().unwrap(),
                "checkpoint_id": chk_id
            }),
        )
        .await;
    assert!(rb_res["error"].is_null());

    // 6. Post-rollback file verification
    workspace.assert_file_missing("src/app.py");

    mcp.close().await;
}

/// T4-06: Polyglot monorepo benchmark (Node.js, Python, Rust log sanitization & transaction integrity)
#[tokio::test]
async fn test_tier4_polyglot_monorepo_benchmark() {
    let workspace = TestWorkspace::new();
    workspace.init_git();
    workspace.write_file("package.json", "{\"name\": \"monorepo\"}");

    let chk_id = aishell::snapshot::create_checkpoint(&workspace.path).unwrap();

    // Simulate Node.js log
    let npm_log = "npm WARN deprecated\r\x1b[32mPASS\x1b[0m test/index.js\n";
    let npm_sanitized = aishell::rtk::sanitize_output(npm_log, 100);
    RtkAssert::assert_no_ansi(&npm_sanitized.cleaned_text);
    RtkAssert::assert_no_carriage_return(&npm_sanitized.cleaned_text);

    // Simulate Python log
    let pytest_log = "AssertionError: test failed\n";
    let pytest_sanitized = aishell::rtk::sanitize_output(pytest_log, 100);
    assert!(!pytest_sanitized.extracted_errors.is_empty());

    // Simulate Rust log
    let cargo_log = "Compiling crate... \rerror[E0308]: mismatched types\n";
    let cargo_sanitized = aishell::rtk::sanitize_output(cargo_log, 100);
    RtkAssert::assert_no_carriage_return(&cargo_sanitized.cleaned_text);

    let rb_res = aishell::snapshot::restore_rollback(&workspace.path, &chk_id);
    assert!(rb_res.is_ok());
}
