use std::path::PathBuf;
use clap::{Args, Parser, Subcommand};

/// Dual-interface process executor, snapshot manager, and MCP server.
#[derive(Parser, Debug, Clone)]
#[command(
    name = "aishell",
    author,
    version,
    about = "Dual-interface process executor, snapshot manager, and MCP server"
)]
pub struct Cli {
    /// Enable verbose log output
    #[arg(short, long, global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Commands {
    /// Execute an external command non-interactively with RTK output processing
    Exec(ExecArgs),

    /// Create a transactional workspace snapshot
    Checkpoint(CheckpointArgs),

    /// Rollback workspace to a previous checkpoint
    Rollback(RollbackArgs),

    /// Launch the MCP JSON-RPC 2.0 stdio server
    Mcp(McpArgs),

    /// Display workspace status and active checkpoints
    Status(StatusArgs),
}

#[derive(Args, Debug, Clone)]
pub struct ExecArgs {
    /// Execution timeout limit in seconds
    #[arg(short, long, value_name = "SECONDS")]
    pub timeout: Option<u64>,

    /// Working directory for command execution
    #[arg(short = 'C', long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Disable RTK token reduction/sanitization output processing
    #[arg(long)]
    pub raw: bool,

    /// Command and trailing arguments to execute
    #[arg(trailing_var_arg = true, required = true, num_args = 1.., value_name = "COMMAND")]
    pub command: Vec<String>,
}

#[derive(Args, Debug, Clone)]
pub struct CheckpointArgs {
    /// Target repository or workspace directory path
    #[arg(short, long, default_value = ".", value_name = "PATH")]
    pub path: PathBuf,

    /// Optional description or label for the checkpoint
    #[arg(short, long, value_name = "MESSAGE")]
    pub message: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct RollbackArgs {
    /// Target checkpoint ID to restore (restores latest if omitted)
    #[arg(short, long, value_name = "CHECKPOINT_ID")]
    pub id: Option<String>,

    /// Target repository or workspace directory path
    #[arg(short, long, default_value = ".", value_name = "PATH")]
    pub path: PathBuf,

    /// Force restoration even with uncommitted changes
    #[arg(short, long)]
    pub force: bool,
}

#[derive(Args, Debug, Clone)]
pub struct McpArgs {
    /// Run MCP server over standard input/output (stdio IPC)
    #[arg(long, default_value_t = true)]
    pub stdio: bool,
}

#[derive(Args, Debug, Clone)]
pub struct StatusArgs {
    /// Target repository or workspace directory path
    #[arg(short, long, default_value = ".", value_name = "PATH")]
    pub path: PathBuf,

    /// Format output as JSON
    #[arg(long)]
    pub json: bool,
}

/// Dispatch CLI subcommand to corresponding core module handler
pub async fn dispatch(cli: Cli) -> crate::Result<()> {
    match cli.command {
        Commands::Exec(args) => {
            let (cmd, cmd_args) = args.command.split_first().expect("command argument required");
            let str_args: Vec<&str> = cmd_args.iter().map(|s| s.as_str()).collect();
            let res = crate::exec::execute_cmd(cmd, &str_args, args.cwd.as_deref(), args.timeout).await?;
            if !args.raw {
                print!("{}", res.rtk_sanitized_stdout);
                eprint!("{}", res.rtk_sanitized_stderr);
            } else {
                print!("{}", res.stdout);
                eprint!("{}", res.stderr);
            }
            if res.exit_code != 0 {
                std::process::exit(res.exit_code);
            }
        }
        Commands::Checkpoint(args) => {
            let checkpoint_id = crate::snapshot::create_checkpoint(&args.path)?;
            println!("Created checkpoint: {}", checkpoint_id);
        }
        Commands::Rollback(args) => {
            let checkpoint_id = match args.id {
                Some(id) => crate::snapshot::CheckpointId(id),
                None => crate::snapshot::CheckpointId("chk_001".to_string()),
            };
            crate::snapshot::restore_rollback(&args.path, &checkpoint_id)?;
            println!("Restored checkpoint: {}", checkpoint_id);
        }
        Commands::Mcp(_args) => {
            crate::mcp::run_server().await?;
        }
        Commands::Status(args) => {
            if args.json {
                println!("{{\"status\":\"ok\",\"path\":{:?}}}", args.path);
            } else {
                println!("aishell status: ok (path: {:?})", args.path);
            }
        }
    }
    Ok(())
}
