pub mod cli;
pub mod error;
pub mod exec;
pub mod mcp;
pub mod rtk;
pub mod snapshot;

pub use error::{AiShellError, Result};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[tokio::test]
    async fn test_exec_stub() {
        let res = exec::execute_cmd("echo", &["hello"], None, Some(10)).await;
        assert!(res.is_ok());
        let result = res.unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(!result.timed_out);

        let res_cwd = exec::execute_cmd("echo", &["hello"], Some(Path::new(".")), Some(10)).await;
        assert!(res_cwd.is_ok());
    }

    #[test]
    fn test_rtk_stub() {
        let output = rtk::sanitize_output("test string", 100);
        assert_eq!(output.cleaned_text, "test string");
        assert_eq!(output.original_tokens_est, 3);
        assert_eq!(output.reduced_tokens_est, 3);
        assert_eq!(output.reduction_percentage, 0.0);
        assert!(output.extracted_errors.is_empty());
    }

    #[test]
    fn test_snapshot_stubs() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let repo_path = temp_dir.path();
        let chk_res = snapshot::create_checkpoint(repo_path);
        assert!(chk_res.is_ok());
        let chk_id = chk_res.unwrap();
        assert!(chk_id.as_str().starts_with("chk_"));

        let restore_res = snapshot::restore_rollback(repo_path, &chk_id);
        assert!(restore_res.is_ok());
    }

    #[test]
    fn test_mcp_stub() {
        let err = mcp::McpError::IpcError("test".to_string());
        assert_eq!(err.to_string(), "IPC error: test");
    }

    #[test]
    fn test_error_conversions_and_display() {
        let exec_err = exec::ExecError::Timeout(30);
        let ai_err: AiShellError = exec_err.into();
        assert_eq!(
            format!("{ai_err}"),
            "Execution error: Timeout reached after 30 seconds"
        );

        let exec_spawn_err = exec::ExecError::SpawnFailed("spawn failed".to_string());
        let ai_err: AiShellError = exec_spawn_err.into();
        assert_eq!(
            format!("{ai_err}"),
            "Execution error: Process execution failed: spawn failed"
        );

        let snap_err = snapshot::SnapshotError::NotFound("chk_123".to_string());
        let ai_err: AiShellError = snap_err.into();
        assert_eq!(
            format!("{ai_err}"),
            "Snapshot error: Checkpoint not found: chk_123"
        );

        let snap_git_err = snapshot::SnapshotError::GitError("git error".to_string());
        let ai_err: AiShellError = snap_git_err.into();
        assert_eq!(
            format!("{ai_err}"),
            "Snapshot error: Git repository error: git error"
        );

        let snap_rest_err = snapshot::SnapshotError::RestorationFailed("restoration failed".to_string());
        let ai_err: AiShellError = snap_rest_err.into();
        assert_eq!(
            format!("{ai_err}"),
            "Snapshot error: Restoration failed: restoration failed"
        );

        let rtk_err = rtk::RtkError::SanitizationFailed("parse fail".to_string());
        let ai_err: AiShellError = rtk_err.into();
        assert_eq!(
            format!("{ai_err}"),
            "RTK engine error: Sanitization error: parse fail"
        );

        let mcp_err = mcp::McpError::ProtocolError("bad header".to_string());
        let ai_err: AiShellError = mcp_err.into();
        assert_eq!(format!("{ai_err}"), "MCP error: Protocol error: bad header");

        let mcp_ipc_err = mcp::McpError::IpcError("connection lost".to_string());
        let ai_err: AiShellError = mcp_ipc_err.into();
        assert_eq!(format!("{ai_err}"), "MCP error: IPC error: connection lost");

        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file missing");
        let ai_err: AiShellError = io_err.into();
        assert_eq!(format!("{ai_err}"), "I/O error: file missing");

        let other_err = AiShellError::Other("custom error".to_string());
        assert_eq!(format!("{other_err}"), "Other error: custom error");
    }

    #[tokio::test]
    async fn test_cli_dispatch_stubs() {
        use clap::Parser;

        let temp_dir = tempfile::TempDir::new().unwrap();
        let repo_path = temp_dir.path();
        let path_str = repo_path.to_str().unwrap();

        let cli = cli::Cli::try_parse_from(["aishell", "status", "-p", path_str]).unwrap();
        assert!(cli::dispatch(cli).await.is_ok());

        let cli = cli::Cli::try_parse_from(["aishell", "status", "--json", "-p", path_str]).unwrap();
        assert!(cli::dispatch(cli).await.is_ok());

        let chk_id = snapshot::create_checkpoint(repo_path).unwrap();

        let cli =
            cli::Cli::try_parse_from(["aishell", "checkpoint", "-p", path_str, "-m", "test checkpoint"]).unwrap();
        assert!(cli::dispatch(cli).await.is_ok());

        let cli = cli::Cli::try_parse_from(["aishell", "rollback", "-p", path_str, "--id", chk_id.as_str()]).unwrap();
        assert!(cli::dispatch(cli).await.is_ok());

        let cli = cli::Cli::try_parse_from(["aishell", "mcp"]).unwrap();
        assert!(matches!(cli.command, cli::Commands::Mcp(_)));

        let cli = cli::Cli::try_parse_from(["aishell", "exec", "--raw", "--", "echo", "hello"]).unwrap();
        assert!(cli::dispatch(cli).await.is_ok());

        let cli = cli::Cli::try_parse_from(["aishell", "exec", "-C", path_str, "--", "echo", "hello"]).unwrap();
        assert!(cli::dispatch(cli).await.is_ok());
    }
}
