#[derive(Debug, thiserror::Error)]
pub enum AiShellError {
    #[error("Execution error: {0}")]
    Exec(#[from] crate::exec::ExecError),

    #[error("Snapshot error: {0}")]
    Snapshot(#[from] crate::snapshot::SnapshotError),

    #[error("RTK engine error: {0}")]
    Rtk(#[from] crate::rtk::RtkError),

    #[error("MCP error: {0}")]
    Mcp(#[from] crate::mcp::McpError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Other error: {0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, AiShellError>;
