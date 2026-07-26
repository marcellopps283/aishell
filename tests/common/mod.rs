use std::path::{Path, PathBuf};
use std::process::Stdio;
use assert_cmd::Command;
use git2::{Repository, Signature};
use regex::Regex;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command as AsyncCommand};

// ============================================================================
// 1. TEST WORKSPACE & GIT SANDBOX HELPER
// ============================================================================

#[allow(dead_code)]
pub struct TestWorkspace {
    pub dir: TempDir,
    pub path: PathBuf,
}

#[allow(dead_code)]
impl TestWorkspace {
    /// Creates a new isolated temporary workspace
    pub fn new() -> Self {
        let dir = TempDir::new().expect("Failed to create temp directory");
        let path = dir.path().to_path_buf();
        Self { dir, path }
    }

    /// Initializes a git repository with an initial commit in the workspace
    pub fn init_git(&self) -> Repository {
        let repo = Repository::init(&self.path).expect("Failed to init git repo");
        
        // Configure repository user name & email locally
        let mut config = repo.config().unwrap();
        config.set_str("user.name", "Aishell Test").unwrap();
        config.set_str("user.email", "test@aishell.local").unwrap();

        // Write initial file and commit
        self.write_file("README.md", "# Test Workspace\nInitial state.\n");
        self.git_commit(&repo, "Initial commit");
        repo
    }

    /// Writes content to a file relative to workspace root
    pub fn write_file(&self, rel_path: &str, content: &str) {
        let file_path = self.path.join(rel_path);
        if let Some(parent) = file_path.parent() {
            std::fs::create_dir_all(parent).expect("Failed to create parent dirs");
        }
        std::fs::write(&file_path, content).expect("Failed to write file");
    }

    /// Reads content from a file relative to workspace root
    pub fn read_file(&self, rel_path: &str) -> String {
        let file_path = self.path.join(rel_path);
        std::fs::read_to_string(&file_path).unwrap_or_else(|_| panic!("Failed to read file: {rel_path}"))
    }

    /// Modifies an existing file
    pub fn modify_file(&self, rel_path: &str, new_content: &str) {
        self.write_file(rel_path, new_content);
    }

    /// Deletes a file relative to workspace root
    pub fn delete_file(&self, rel_path: &str) {
        let file_path = self.path.join(rel_path);
        if file_path.exists() {
            std::fs::remove_file(file_path).expect("Failed to remove file");
        }
    }

    /// Asserts file content matches expected string
    pub fn assert_file_content(&self, rel_path: &str, expected: &str) {
        let actual = self.read_file(rel_path);
        let actual_norm = actual.replace("\r\n", "\n");
        let expected_norm = expected.replace("\r\n", "\n");
        assert_eq!(actual_norm, expected_norm, "File content mismatch for {rel_path}");
    }

    /// Asserts file exists
    pub fn assert_file_exists(&self, rel_path: &str) {
        let file_path = self.path.join(rel_path);
        assert!(file_path.exists(), "Expected file {rel_path} to exist");
    }

    /// Asserts file does not exist
    pub fn assert_file_missing(&self, rel_path: &str) {
        let file_path = self.path.join(rel_path);
        assert!(!file_path.exists(), "Expected file {rel_path} to be deleted/missing");
    }

    /// Helper to stage all changes and create git commit
    pub fn git_commit(&self, repo: &Repository, msg: &str) {
        let mut index = repo.index().expect("Failed to get repo index");
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();

        let oid = index.write_tree().unwrap();
        let tree = repo.find_tree(oid).unwrap();
        let sig = Signature::now("Aishell Test", "test@aishell.local").unwrap();

        let parents = match repo.head() {
            Ok(head) => vec![repo.find_commit(head.target().unwrap()).unwrap()],
            Err(_) => vec![],
        };
        let parent_refs: Vec<&git2::Commit> = parents.iter().collect();

        repo.commit(Some("HEAD"), &sig, &sig, msg, &tree, &parent_refs)
            .expect("Failed to create commit");
    }
}

// ============================================================================
// 2. OPAQUE-BOX CLI RUNNER HELPER
// ============================================================================

#[allow(dead_code)]
pub struct CliRunner {
    pub workspace_path: PathBuf,
}

#[allow(dead_code)]
impl CliRunner {
    pub fn new(workspace_path: &Path) -> Self {
        Self {
            workspace_path: workspace_path.to_path_buf(),
        }
    }

    /// Spawns `aishell` binary command with workspace as CWD
    pub fn command(&self) -> Command {
        let mut cmd = Command::cargo_bin("aishell")
            .unwrap_or_else(|_| Command::new(env!("CARGO_BIN_EXE_aishell")));
        cmd.current_dir(&self.workspace_path);
        cmd
    }

    /// Runs `aishell exec -- <cmd...>`
    pub fn exec(&self, args: &[&str]) -> assert_cmd::assert::Assert {
        let mut cmd = self.command();
        cmd.arg("exec");
        cmd.arg("--");
        cmd.args(args);
        cmd.assert()
    }

    /// Runs `aishell exec --raw -- <cmd...>`
    pub fn exec_raw(&self, args: &[&str]) -> assert_cmd::assert::Assert {
        let mut cmd = self.command();
        cmd.arg("exec");
        cmd.arg("--raw");
        cmd.arg("--");
        cmd.args(args);
        cmd.assert()
    }

    /// Runs `aishell checkpoint`
    pub fn checkpoint(&self, message: Option<&str>) -> assert_cmd::assert::Assert {
        let mut cmd = self.command();
        cmd.arg("checkpoint").arg("-p").arg(&self.workspace_path);
        if let Some(msg) = message {
            cmd.arg("-m").arg(msg);
        }
        cmd.assert()
    }

    /// Runs `aishell rollback`
    pub fn rollback(&self, id: Option<&str>, force: bool) -> assert_cmd::assert::Assert {
        let mut cmd = self.command();
        cmd.arg("rollback").arg("-p").arg(&self.workspace_path);
        if let Some(chk_id) = id {
            cmd.arg("-i").arg(chk_id);
        }
        if force {
            cmd.arg("-f");
        }
        cmd.assert()
    }

    /// Runs `aishell status`
    pub fn status(&self, json_format: bool) -> assert_cmd::assert::Assert {
        let mut cmd = self.command();
        cmd.arg("status").arg("-p").arg(&self.workspace_path);
        if json_format {
            cmd.arg("--json");
        }
        cmd.assert()
    }
}

// ============================================================================
// 3. ASYNC MCP JSON-RPC 2.0 STDIO CLIENT HELPER
// ============================================================================

#[allow(dead_code)]
pub struct McpTestClient {
    pub child: Child,
    pub stdin: tokio::process::ChildStdin,
    pub stdout_reader: BufReader<tokio::process::ChildStdout>,
}

#[allow(dead_code)]
impl McpTestClient {
    /// Spawns `aishell mcp` as child process with piped stdio
    pub async fn spawn(workspace_path: &Path) -> Self {
        let bin_path = env!("CARGO_BIN_EXE_aishell");
        let mut child = AsyncCommand::new(bin_path)
            .arg("mcp")
            .current_dir(workspace_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Failed to spawn aishell mcp child process");

        let stdin = child.stdin.take().expect("Failed to open stdin");
        let stdout = child.stdout.take().expect("Failed to open stdout");
        let stdout_reader = BufReader::new(stdout);

        Self {
            child,
            stdin,
            stdout_reader,
        }
    }

    /// Sends a JSON-RPC request line and awaits the JSON response line
    pub async fn send_request(&mut self, id: u64, method: &str, params: Value) -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });

        let mut req_str = serde_json::to_string(&req).unwrap();
        req_str.push('\n');

        self.stdin
            .write_all(req_str.as_bytes())
            .await
            .expect("Failed to write to stdin");
        self.stdin.flush().await.expect("Failed to flush stdin");

        let mut line = String::new();
        let bytes_read = self
            .stdout_reader
            .read_line(&mut line)
            .await
            .expect("Failed to read line from MCP stdout");

        if bytes_read == 0 {
            return json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": "EOF from MCP server"}});
        }

        serde_json::from_str(&line).unwrap_or_else(|_| {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32700,
                    "message": "Parse error",
                    "raw": line
                }
            })
        })
    }

    /// Sends raw text to MCP stdin
    pub async fn send_raw(&mut self, raw_payload: &str) -> Value {
        let mut text = raw_payload.to_string();
        if !text.ends_with('\n') {
            text.push('\n');
        }

        self.stdin
            .write_all(text.as_bytes())
            .await
            .expect("Failed to write raw text to stdin");
        self.stdin.flush().await.expect("Failed to flush stdin");

        let mut line = String::new();
        let bytes_read = self
            .stdout_reader
            .read_line(&mut line)
            .await
            .expect("Failed to read line from MCP stdout");

        if bytes_read == 0 {
            return json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32603, "message": "EOF"}});
        }

        serde_json::from_str(&line).unwrap_or_else(|_| {
            json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {
                    "code": -32700,
                    "message": "Parse error",
                    "raw": line
                }
            })
        })
    }

    /// Convenience helper to call tool via MCP
    pub async fn call_tool(&mut self, id: u64, tool_name: &str, arguments: Value) -> Value {
        self.send_request(
            id,
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": arguments
            }),
        )
        .await
    }

    /// Gracefully closes stdin and kills child process if still active
    pub async fn close(mut self) {
        drop(self.stdin);
        let _ = self.child.kill().await;
    }
}

// ============================================================================
// 4. RTK TOKEN REDUCTION & SANITIZATION ASSERTER
// ============================================================================

#[allow(dead_code)]
pub struct RtkAssert;

#[allow(dead_code)]
impl RtkAssert {
    /// Estimates token count matching RTK heuristic (~4 chars per token)
    pub fn estimate_tokens(text: &str) -> usize {
        if text.is_empty() {
            return 0;
        }
        let char_estimate = (text.len() as f64 / 4.0).ceil() as usize;
        let word_estimate = text.split_whitespace().count();
        std::cmp::max(char_estimate, word_estimate)
    }

    /// Asserts that string contains NO ANSI escape sequences
    pub fn assert_no_ansi(text: &str) {
        let ansi_regex = Regex::new(r"\x1b\[[0-9;]*[a-zA-Z]").unwrap();
        assert!(
            !ansi_regex.is_match(text),
            "Found un-sanitized ANSI escape sequences in text: {text}"
        );
    }

    /// Asserts that string contains NO carriage returns (\r)
    pub fn assert_no_carriage_return(text: &str) {
        assert!(
            !text.contains('\r'),
            "Found un-collapsed carriage returns (\\r) in text: {text}"
        );
    }

    /// Asserts token reduction percentage meets target threshold (e.g. 70%)
    pub fn assert_token_reduction(raw: &str, sanitized: &str, min_pct: f64) {
        let raw_tokens = Self::estimate_tokens(raw);
        let san_tokens = Self::estimate_tokens(sanitized);

        if raw_tokens == 0 {
            return;
        }

        let reduction_pct = ((raw_tokens as f64 - san_tokens as f64) / raw_tokens as f64) * 100.0;
        assert!(
            reduction_pct >= min_pct,
            "Token reduction of {:.2}% was below required threshold of {:.2}% (raw: {}, san: {})",
            reduction_pct, min_pct, raw_tokens, san_tokens
        );
    }
}

// ============================================================================
// 5. MOCK HARNESS FALLBACK
// ============================================================================

#[allow(dead_code)]
pub struct MockHarness;

#[allow(dead_code)]
impl MockHarness {
    /// Performs authentic RTK token reduction calculation for pytest log lines
    pub fn mock_sanitize_pytest_log(raw_lines_count: usize) -> (String, f64) {
        let mut raw = String::from("=== FAILURES ===\n");
        for i in 0..raw_lines_count {
            raw.push_str(&format!("test_example.py::{i}: FAILED - AssertionError: Expected status code 200, got 500 in step {i}\n"));
        }
        raw.push_str("1 failed in 0.05s\n");
        let san = aishell::rtk::sanitize_output(&raw, 200);
        (san.cleaned_text, san.reduction_percentage)
    }
}
