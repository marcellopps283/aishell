# Test Infrastructure & Harness Architecture Specification (`TEST_INFRA.md`)

## 1. Architectural Principles

- **Requirement-Driven Opaque-Box Execution**: All E2E test targets invoke compiled `aishell` binary targets (`CARGO_BIN_EXE_aishell`) via `assert_cmd` or async stdio IPC (`aishell mcp`), ensuring complete opaque-box testing without reliance on private internals.
- **Hermetic Workspace Isolation**: Every test operates within a dedicated `tempfile::TempDir` sandbox with programmatically initialized Git repository state via `git2`.
- **Quantitative SLA & Correctness Assertions**: Enforces strict performance budgets (<50ms checkpoint creation, <100ms rollback restoration, >70% RTK token reduction on large logs) and exact pattern verification (100% ANSI escape sequence stripping, `\r` carriage return collapse).
- **Dual-Interface Stdio IPC Testing**: Supports both command-line drop-in interface subcommands (`aishell exec`, `checkpoint`, `rollback`, `status`) and JSON-RPC 2.0 stdio server interaction (`aishell mcp`).

## 2. Dev-Dependencies & Cargo Manifest

The test framework relies on standard Rust dev-dependencies configured in `Cargo.toml`:

```toml
[dev-dependencies]
assert_cmd = "2.0"
predicates = "3.1"
tempfile = "3.17"
tokio = { version = "1.43", features = ["full"] }
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
git2 = "0.19"
regex = "1.11"
serial_test = "3.1"
```

## 3. Shared Test Helpers (`tests/common/mod.rs`)

`tests/common/mod.rs` exports five core helper components used across all test tiers:

1. `TestWorkspace`: Manages temporary directories, file creation/read/modify/delete, and git repository initialization & committing.
2. `CliRunner`: Wraps `assert_cmd::Command` for opaque-box binary subcommand execution (`exec`, `checkpoint`, `rollback`, `status`).
3. `McpTestClient`: Async stdio IPC client for spawning `aishell mcp` as a subprocess and sending JSON-RPC 2.0 requests (`tools/call` for `exec`, `checkpoint`, `rollback`, `read_file`, `write_file`, `status`, `initialize`, `ping`).
4. `RtkAssert`: Computes token length estimates (~4 chars per token heuristic), asserts non-presence of ANSI sequences (`\x1b\[...`) or `\r` carriage returns, and checks token reduction percentages.
5. `MockHarness`: In-process fallback helper for simulated log reduction calculations.

## 4. Test Tier Directory & Feature Inventory

The test suite is organized into 4 distinct tier targets under `tests/`:

- **Tier 1: Feature Coverage** (`tests/e2e_tier1_features.rs`): 35 concrete test cases covering requirements R1 to R5:
  - R1: RTK Output Engine (6 tests)
  - R2: Non-Interactive Guard & PTY/Pipe Executor (5 tests)
  - R2: Stdin Timeout & Deadlock Guard (5 tests)
  - R3: Transactional Workspace Snapshot & Rollback (6 tests)
  - R4: MCP JSON-RPC 2.0 Server (7 tests)
  - R5: CLI Drop-in Wrapper Interface (6 tests)

- **Tier 2: Boundary & Corner Cases** (`tests/e2e_tier2_boundaries.rs`): 33 concrete test cases covering edge conditions:
  - RTK Boundary Cases: nested/malformed ANSI, 1000-line logs, binary data, UTF-8 surrogate/multibyte chars, rapid `\r` updates (6 tests)
  - Non-Interactive Guard Boundary Cases: `read -p`, `git diff` pager bypass, missing binary error, 10MB buffer throughput, env var conflict (5 tests)
  - Stdin Timeout & Deadlock Boundary Cases: zero timeout, orphan processes, sudo password prompts, rapid stdin drop races, high-concurrency tokio timeouts (5 tests)
  - Snapshot & Rollback Boundary Cases: corrupt git index, non-git dir handling, deep directory trees & symlinks, open file handles, invalid checkpoint ID, 50MB binary blobs (6 tests)
  - MCP Server Boundary Cases: JSON-RPC parse errors (-32700), unknown tools (-32601), invalid params (-32602), 5MB payload, pipelined requests, stdin EOF shutdown (6 tests)
  - CLI Wrapper Boundary Cases: clap flag errors, `--` double dash arg parsing, non-existent path, signal forwarding, env var passthrough (5 tests)

- **Tier 3: Cross-Feature Combinations** (`tests/e2e_tier3_combinations.rs`): 12 multi-module integration scenarios (T3-01 to T3-12) combining MCP, Snapshot, Non-Interactive Guard, RTK, and CLI drop-in execution.

- **Tier 4: Real-World Workload Scenarios** (`tests/e2e_tier4_workloads.rs`): 6 end-to-end benchmark runner workloads (T4-01 to T4-06) simulating SWE-bench Python/Rust runners, repair loops, CI prompt interceptions, full MCP episodes, and polyglot monorepos.

Total test coverage: **86 test cases**.

## 5. SLAs & Pass/Fail Criteria Matrix

| Metric / Requirement | Target SLA | Verification Method |
|----------------------|------------|---------------------|
| Checkpoint Creation | `< 50 ms` | Stopwatch / Instant elapsed timer in `snapshot` tests |
| Workspace Rollback | `< 100 ms` | Stopwatch / Instant elapsed timer in `snapshot` tests |
| Log Token Reduction | `> 70%` reduction on logs $\ge 1000$ lines | `RtkAssert::assert_token_reduction` |
| ANSI Stripping | 0 ANSI escape sequences remaining | `RtkAssert::assert_no_ansi` regex match |
| Carriage Return Collapse | 0 `\r` characters remaining | `RtkAssert::assert_no_carriage_return` |
| Non-Interactive Timeout | Process terminated within specified budget | `ExecutionResult.timed_out == true` |
| JSON-RPC 2.0 Conformance | Correct error codes (`-32700`, `-32601`, `-32602`) | JSON response envelope inspection |

## 6. Execution Commands

All commands MUST be prefixed with `rtk` per project guidelines:

```bash
# 1. Type check and verify test target compilation
rtk cargo check --tests

# 2. Run full test suite across all targets
rtk cargo test

# 3. Run individual tier test targets
rtk cargo test --test e2e_tier1_features
rtk cargo test --test e2e_tier2_boundaries
rtk cargo test --test e2e_tier3_combinations
rtk cargo test --test e2e_tier4_workloads

# 4. Run a single specific test with output capturing disabled
rtk cargo test --test e2e_tier1_features -- test_tier1_rtk_ansi_strip_basic --nocapture
```
