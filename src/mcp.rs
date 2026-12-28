use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::config::Config;
use crate::tools::Tool;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct McpServerConfig {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct McpRemoteToolMeta {
    pub server_name: String,
    pub tool_name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only: bool,
}

#[derive(Debug, Clone)]
pub struct McpServerStatus {
    pub name: String,
    pub enabled: bool,
    pub connected: bool,
    pub tool_count: usize,
    pub error: Option<String>,
}

struct McpProcessClient {
    server_name: String,
    cfg: McpServerConfig,
    child: Option<Child>,
    stdin: Option<BufWriter<ChildStdin>>,
    stdout: Option<BufReader<ChildStdout>>,
    next_id: u64,
}

impl McpProcessClient {
    fn new(server_name: String, cfg: McpServerConfig) -> Self {
        Self {
            server_name,
            cfg,
            child: None,
            stdin: None,
            stdout: None,
            next_id: 1,
        }
    }

    async fn ensure_connected(&mut self) -> Result<()> {
        if let Some(ref mut ch) = self.child {
            if let Ok(None) = ch.try_wait() {
                if self.stdin.is_some() && self.stdout.is_some() {
                    return Ok(());
                }
            }
        }

        self.child = None;
        self.stdin = None;
        self.stdout = None;

        let cmd_str = self.cfg.command.trim();
        if cmd_str.is_empty() {
            bail!("MCP server '{}': command kosong", self.server_name);
        }

        let mut cmd = Command::new(cmd_str);
        cmd.args(&self.cfg.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for (k, v) in &self.cfg.env {
            cmd.env(k, v);
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("Gagal menjalankan MCP server '{}' ({})", self.server_name, cmd_str))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("MCP '{}' tidak membuka stdin", self.server_name))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("MCP '{}' tidak membuka stdout", self.server_name))?;

        self.child = Some(child);
        self.stdin = Some(BufWriter::new(stdin));
        self.stdout = Some(BufReader::new(stdout));

        let _ = self
            .send_request(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {
                        "name": "lontar",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
                Duration::from_secs(10),
            )
            .await?;

        self.send_notification("notifications/initialized", json!({})).await?;
        Ok(())
    }

    async fn send_notification(&mut self, method: &str, params: Value) -> Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            bail!("MCP stdin tertutup");
        };
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        });
        let mut line = serde_json::to_string(&msg)?;
        line.push('\n');
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }

    async fn send_request(&mut self, method: &str, params: Value, wait: Duration) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;

        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        let mut line = serde_json::to_string(&req)?;
        line.push('\n');

        {
            let stdin = self
                .stdin
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("MCP '{}' stdin tertutup", self.server_name))?;
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await?;
        }

        let stdout = self
            .stdout
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("MCP '{}' stdout tertutup", self.server_name))?;

        let server = self.server_name.clone();
        timeout(wait, async {
            let mut raw = String::new();
            loop {
                raw.clear();
                let n = stdout.read_line(&mut raw).await?;
                if n == 0 {
                    bail!("MCP server '{}' menutup koneksi stdout.", server);
                }
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if val.get("id").and_then(|v| v.as_u64()) == Some(id) {
                    if let Some(err) = val.get("error") {
                        bail!("MCP '{}' error pada '{}': {}", server, method, err);
                    }
                    return Ok(val.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        })
        .await
        .with_context(|| format!("Timeout memanggil '{}' pada MCP '{}'", method, self.server_name))?
    }

    async fn list_tools(&mut self) -> Result<Vec<McpRemoteToolMeta>> {
        self.ensure_connected().await?;
        let mut list = Vec::new();
        let mut cursor: Option<String> = None;
        for _page in 0..20 {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self
                .send_request("tools/list", params, Duration::from_secs(15))
                .await?;
            if let Some(arr) = res.get("tools").and_then(|v| v.as_array()) {
                for item in arr {
                    let Some(tool_name) = item.get("name").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let description = item
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("MCP external tool")
                        .to_string();
                    let input_schema = item
                        .get("inputSchema")
                        .cloned()
                        .filter(|v| v.is_object())
                        .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
                    let read_only = item
                        .pointer("/annotations/readOnlyHint")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    list.push(McpRemoteToolMeta {
                        server_name: self.server_name.clone(),
                        tool_name: tool_name.to_string(),
                        description,
                        input_schema,
                        read_only,
                    });
                }
            }
            match res.get("nextCursor").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        Ok(list)
    }

    async fn call_tool(&mut self, tool_name: &str, args: Value) -> Result<String> {
        self.ensure_connected().await?;
        let res = self
            .send_request(
                "tools/call",
                json!({
                    "name": tool_name,
                    "arguments": args
                }),
                Duration::from_secs(90),
            )
            .await?;

        let is_err = res.get("isError").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut text_blocks = Vec::new();
        if let Some(arr) = res.get("content").and_then(|v| v.as_array()) {
            for block in arr {
                if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                    text_blocks.push(t.to_string());
                } else {
                    text_blocks.push(block.to_string());
                }
            }
        }
        let body = if text_blocks.is_empty() {
            serde_json::to_string_pretty(&res).unwrap_or_else(|_| res.to_string())
        } else {
            text_blocks.join("\n")
        };

        if is_err {
            bail!("MCP tool error: {}", body);
        }
        const MAX_MCP_CHARS: usize = 48_000;
        if body.chars().count() > MAX_MCP_CHARS {
            let clipped: String = body.chars().take(MAX_MCP_CHARS).collect();
            return Ok(format!(
                "{}\n... [Output MCP dipotong pada {} dari {} karakter]",
                clipped,
                MAX_MCP_CHARS,
                body.chars().count()
            ));
        }
        Ok(body)
    }
}

pub struct McpToolAdapter {
    exposed_name: &'static str,
    tool_name: String,
    description: &'static str,
    parameters: Value,
    read_only: bool,
    client: Arc<Mutex<McpProcessClient>>,
}

#[async_trait]
impl Tool for McpToolAdapter {
    fn name(&self) -> &'static str {
        self.exposed_name
    }

    fn description(&self) -> &'static str {
        self.description
    }

    fn parameters(&self) -> Value {
        self.parameters.clone()
    }

    fn is_destructive(&self) -> bool {
        !self.read_only
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let mut guard = self.client.lock().await;
        guard.call_tool(&self.tool_name, args.clone()).await
    }
}

fn sanitize_mcp_ident(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect()
}

pub async fn discover_mcp_tools(config: &Config) -> (Vec<Arc<dyn Tool>>, Vec<McpServerStatus>) {
    if config.mcp_servers.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let mut statuses = Vec::new();
    let mut set = JoinSet::new();

    for (name, srv) in &config.mcp_servers {
        if !srv.enabled {
            statuses.push(McpServerStatus {
                name: name.clone(),
                enabled: false,
                connected: false,
                tool_count: 0,
                error: None,
            });
            continue;
        }
        let srv_name = name.clone();
        let srv_cfg = srv.clone();
        set.spawn(async move {
            let client = Arc::new(Mutex::new(McpProcessClient::new(srv_name.clone(), srv_cfg)));
            let res = {
                let mut guard = client.lock().await;
                guard.list_tools().await
            };
            (srv_name, client, res)
        });
    }

    let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
    while let Some(joined) = set.join_next().await {
        let Ok((srv_name, client, res)) = joined else {
            continue;
        };
        match res {
            Ok(metas) => {
                let count = metas.len();
                for meta in metas {
                    let exposed_name = format!(
                        "mcp__{}__{}",
                        sanitize_mcp_ident(&meta.server_name),
                        sanitize_mcp_ident(&meta.tool_name)
                    );
                    let desc = format!("[MCP:{}] {}", meta.server_name, meta.description);
                    tools.push(Arc::new(McpToolAdapter {
                        exposed_name: Box::leak(exposed_name.into_boxed_str()),
                        tool_name: meta.tool_name,
                        description: Box::leak(desc.into_boxed_str()),
                        parameters: meta.input_schema,
                        read_only: meta.read_only,
                        client: client.clone(),
                    }));
                }
                statuses.push(McpServerStatus {
                    name: srv_name,
                    enabled: true,
                    connected: true,
                    tool_count: count,
                    error: None,
                });
            }
            Err(e) => {
                statuses.push(McpServerStatus {
                    name: srv_name,
                    enabled: true,
                    connected: false,
                    tool_count: 0,
                    error: Some(format!("{:#}", e)),
                });
            }
        }
    }

    statuses.sort_by(|a, b| a.name.cmp(&b.name));
    (tools, statuses)
}
