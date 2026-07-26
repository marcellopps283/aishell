use serde_json::{json, Value};
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error("IPC error: {0}")]
    IpcError(String),

    #[error("Protocol error: {0}")]
    ProtocolError(String),
}

pub async fn run_server() -> Result<(), McpError> {
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin);
    let mut line = String::new();

    while let Ok(bytes_read) = reader.read_line(&mut line).await {
        if bytes_read == 0 {
            break;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            line.clear();
            continue;
        }

        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_jsonrpc_request(req).await,
            Err(_) => json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {
                    "code": -32700,
                    "message": "Parse error"
                }
            }),
        };

        if !response.is_null() {
            let mut out_str = serde_json::to_string(&response).unwrap();
            out_str.push('\n');
            let _ = stdout.write_all(out_str.as_bytes()).await;
            let _ = stdout.flush().await;
        }

        line.clear();
    }

    Ok(())
}

async fn handle_jsonrpc_request(req: Value) -> Value {
    let id = req.get("id").cloned();
    let method = match req.get("method").and_then(|m| m.as_str()) {
        Some(m) => m,
        None => {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32600, "message": "Invalid Request" }
            });
        }
    };

    let params = req.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "aishell", "version": "0.1.0" }
                }
            })
        }
        "ping" => {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            })
        }
        "tools/call" => {
            let tool_name = match params.get("name").and_then(|n| n.as_str()) {
                Some(n) => n,
                None => {
                    return json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": "Missing tool name" }
                    });
                }
            };
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            handle_tool_call(id, tool_name, args).await
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": "Method not found" }
        }),
    }
}

async fn handle_tool_call(id: Option<Value>, name: &str, args: Value) -> Value {
    match name {
        "exec" => {
            let command_str = match args.get("command").and_then(|c| c.as_str()) {
                Some(c) => c,
                None => {
                    return json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": "Missing required argument 'command'" }
                    });
                }
            };
            let timeout_secs = args.get("timeout_secs").and_then(|t| t.as_u64());
            let max_tokens = args.get("max_tokens").and_then(|m| m.as_u64()).unwrap_or(1000) as usize;

            let (cmd, cmd_args) = if command_str.starts_with("cmd /C ") || command_str.starts_with("cmd /c ") {
                let rest = &command_str[7..];
                ("cmd", vec!["/C", rest])
            } else if command_str.starts_with("sh -c ") || command_str.starts_with("bash -c ") {
                let prefix_len = if command_str.starts_with("sh -c ") { 6 } else { 8 };
                let rest = &command_str[prefix_len..];
                ("sh", vec!["-c", rest])
            } else {
                let parts: Vec<&str> = command_str.split_whitespace().collect();
                if parts.is_empty() {
                    (command_str, vec![])
                } else {
                    (parts[0], parts[1..].to_vec())
                }
            };

            match crate::exec::execute_cmd_full(cmd, &cmd_args, timeout_secs, None, None, max_tokens).await {
                Ok(res) => {
                    let orig_t = crate::rtk::estimate_tokens(&res.stdout);
                    let red_t = crate::rtk::estimate_tokens(&res.rtk_sanitized_stdout);
                    let reduction_percentage = if orig_t > 0 && orig_t > red_t {
                        ((orig_t as f64 - red_t as f64) / orig_t as f64) * 100.0
                    } else {
                        0.0
                    };
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": res.rtk_sanitized_stdout,
                            "exit_code": res.exit_code,
                            "stdout": res.stdout,
                            "stderr": res.stderr,
                            "rtk_sanitized_stdout": res.rtk_sanitized_stdout,
                            "rtk_sanitized_stderr": res.rtk_sanitized_stderr,
                            "timed_out": res.timed_out,
                            "reduction_percentage": reduction_percentage
                        }
                    })
                }
                Err(e) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32603, "message": e.to_string() }
                }),
            }
        }
        "checkpoint" => {
            let path_str = args.get("path").and_then(|p| p.as_str()).unwrap_or(".");
            let path = PathBuf::from(path_str);
            match crate::snapshot::create_checkpoint(&path) {
                Ok(chk_id) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "checkpoint_id": chk_id.to_string() }
                }),
                Err(e) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32603, "message": e.to_string() }
                }),
            }
        }
        "rollback" => {
            let path_str = args.get("path").and_then(|p| p.as_str()).unwrap_or(".");
            let path = PathBuf::from(path_str);
            let chk_str = args.get("id")
                .or_else(|| args.get("checkpoint_id"))
                .and_then(|i| i.as_str())
                .unwrap_or("chk_001");

            let chk_id = crate::snapshot::CheckpointId(chk_str.to_string());
            match crate::snapshot::restore_rollback(&path, &chk_id) {
                Ok(()) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "status": "success" }
                }),
                Err(e) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32603, "message": e.to_string() }
                }),
            }
        }
        "read_file" => {
            let path_str = match args.get("path").and_then(|p| p.as_str()) {
                Some(p) => p,
                None => {
                    return json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": "Missing required argument 'path'" }
                    });
                }
            };
            match std::fs::read_to_string(path_str) {
                Ok(content) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "content": content }
                }),
                Err(e) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32603, "message": e.to_string() }
                }),
            }
        }
        "write_file" => {
            let path_str = match args.get("path").and_then(|p| p.as_str()) {
                Some(p) => p,
                None => {
                    return json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": "Missing required argument 'path'" }
                    });
                }
            };
            let content = match args.get("content").and_then(|c| c.as_str()) {
                Some(c) => c,
                None => "",
            };
            if let Some(parent) = std::path::Path::new(path_str).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::write(path_str, content) {
                Ok(()) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "status": "ok" }
                }),
                Err(e) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32603, "message": e.to_string() }
                }),
            }
        }
        "status" => {
            let path_str = args.get("path").and_then(|p| p.as_str()).unwrap_or(".");
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "status": "ok", "path": path_str }
            })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Unknown tool '{name}'") }
        }),
    }
}
