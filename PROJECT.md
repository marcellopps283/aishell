# Project: aishell

## Architecture
`aishell` is a high-performance dual-interface Rust binary providing:
1. **RTK (Rust Token Killer) Output Engine**: Async log sanitizer stripping ANSI codes, collapsing `\r`, and truncating long output with stacktrace extraction.
2. **Non-Interactive Guard & PTY/Pipe Hybrid Executor**: Autonomous process manager injecting CI non-interactive env vars and catching stdin deadlocks/timeouts.
3. **Transactional Workspace Snapshot & Rollback**: Fast git2-rs / CoW plumbing for `<50ms` checkpointing and `<100ms` transactional restoration.
4. **MCP JSON-RPC 2.0 Stdio Server**: Standardized IPC server allowing AI agents to call tools without raw shell string escaping.
5. **Drop-in CLI Wrapper**: Single static Rust binary executable via `aishell exec -- <cmd>`.

### Code Layout
```
valiant-fermi/
├── Cargo.toml                  # Workspace manifest
├── src/
│   ├── main.rs                 # CLI entry point & subcommand router
│   ├── lib.rs                  # Core library exports
│   ├── rtk/                    # RTK Output Engine module
│   │   └── mod.rs
│   ├── exec/                   # Non-interactive Process Executor module
│   │   └── mod.rs
│   ├── snapshot/               # Transactional Snapshot & Rollback module
│   │   └── mod.rs
│   ├── mcp/                    # MCP JSON-RPC 2.0 Server module
│   │   └── mod.rs
│   └── cli/                    # CLI wrapper interface module
│       └── mod.rs
├── tests/                      # Integration & E2E tests
│   ├── e2e_tier1_features.rs
│   ├── e2e_tier2_boundaries.rs
│   ├── e2e_tier3_combinations.rs
│   └── e2e_tier4_workloads.rs
└── .agents/                    # Agent metadata working directories
```

## Milestones
| # | Name | Scope | Dependencies | Status | Conversation ID |
|---|------|-------|-------------|--------|-----------------|
| E2E | E2E Testing Track | Requirement-driven test suite (Tiers 1-4) | none | DONE | a9819164-518a-4bd0-aecf-de9600f44d9e |
| M1 | Project Foundation | Cargo workspace, CLI scaffold, error handling | none | DONE | bf926d15-d7b6-4a72-bc52-a32745338495 |
| M2 | RTK Output Engine (R1) | ANSI removal, \r collapse, smart truncation, >70% token reduction | M1 | DONE | bf926d15-d7b6-4a72-bc52-a32745338495 |
| M3 | Non-Interactive Executor (R2) | tokio process, CI env injection, stdin timeout, deadlock guard | M1 | DONE | bf926d15-d7b6-4a72-bc52-a32745338495 |
| M4 | Snapshot & Rollback (R3) | git2 / CoW plumbing, checkpoint (<50ms) and rollback (<100ms) | M1 | IN_PROGRESS | 7381016d-9e19-4ef0-b729-4795735e1550 |
| M5 | MCP Server (R4) | MCP JSON-RPC 2.0 over stdio for exec/checkpoint/rollback | M2, M3, M4 | DONE | bf926d15-d7b6-4a72-bc52-a32745338495 |
| M6 | CLI Wrapper Drop-in (R5) | `aishell exec -- <cmd>` integration and CLI subcommands | M2, M3, M4, M5 | DONE | bf926d15-d7b6-4a72-bc52-a32745338495 |
| M7 | Final E2E & Hardening | 100% E2E test pass + Forensic Integrity Audit Verification | E2E, M6 | IN_PROGRESS | 7381016d-9e19-4ef0-b729-4795735e1550 |

## Interface Contracts

### Module: `rtk`
- `pub fn sanitize_output(raw: &str, max_tokens: usize) -> SanitizedOutput`
- `SanitizedOutput`: `{ cleaned_text: String, original_tokens_est: usize, reduced_tokens_est: usize, reduction_percentage: f64, extracted_errors: Vec<String> }`

### Module: `exec`
- `pub async fn execute_cmd(cmd: &str, args: &[&str], timeout_secs: Option<u64>) -> Result<ExecutionResult, ExecError>`
- `ExecutionResult`: `{ exit_code: i32, stdout: String, stderr: String, rtk_sanitized_stdout: String, rtk_sanitized_stderr: String, timed_out: bool }`
- Non-interactive Environment Variables injected: `CI=1`, `PAGER=cat`, `GIT_PAGER=cat`, `DEBIAN_FRONTEND=noninteractive`, `PIP_NO_INPUT=true`.

### Module: `snapshot`
- `pub fn create_checkpoint(repo_path: &Path) -> Result<CheckpointId, SnapshotError>` (<50ms execution time target)
- `pub fn restore_rollback(repo_path: &Path, checkpoint_id: &CheckpointId) -> Result<(), SnapshotError>` (<100ms execution time target)

### Module: `mcp`
- Standard JSON-RPC 2.0 server reading stdio request lines, processing tools: `exec`, `checkpoint`, `rollback`, `read_file`, `write_file`, `status`.

### Module: `cli`
- Subcommands: `aishell exec -- <cmd>`, `aishell checkpoint`, `aishell rollback`, `aishell mcp`, `aishell status`.
