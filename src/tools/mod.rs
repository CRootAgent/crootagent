pub mod document_search;
pub mod edit_file;
pub mod find_files;
pub mod grep_search;
pub mod list_dir;
pub mod media;
pub mod read_file;
pub mod repo_outline;
pub mod run_command;
pub mod web_examine;
pub mod workspace_ignore;
pub mod write_file;

use crate::config::PermissionMode;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

pub use document_search::DocumentSearchTool;
pub use edit_file::EditFileTool;
pub use find_files::FindFilesTool;
pub use grep_search::GrepSearchTool;
pub use list_dir::ListDirTool;
pub use media::{MediaGenerateTool, MediaInspectTool, MediaProcessTool};
pub use read_file::ReadFileTool;
pub use repo_outline::RepoOutlineTool;
pub use run_command::RunCommandTool;
pub use web_examine::{WebFetchTool, WebSearchTool};
pub use write_file::WriteFileTool;

#[derive(Debug, Clone)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn parameters(&self) -> Value;
    fn is_destructive(&self) -> bool {
        false
    }
    async fn execute(&self, args: &Value) -> Result<String>;
}

#[derive(Clone)]
pub struct ToolRegistry {
    tools: HashMap<String, Arc<dyn Tool>>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        let mut registry = Self {
            tools: HashMap::new(),
        };
        registry.register(Arc::new(ReadFileTool));
        registry.register(Arc::new(WriteFileTool));
        registry.register(Arc::new(EditFileTool));
        registry.register(Arc::new(RunCommandTool));
        registry.register(Arc::new(ListDirTool));
        registry.register(Arc::new(GrepSearchTool));
        registry.register(Arc::new(FindFilesTool));
        registry.register(Arc::new(WebSearchTool));
        registry.register(Arc::new(WebFetchTool));
        registry.register(Arc::new(MediaInspectTool));
        registry.register(Arc::new(MediaProcessTool));
        registry.register(Arc::new(MediaGenerateTool));
        registry.register(Arc::new(RepoOutlineTool));
        registry.register(Arc::new(DocumentSearchTool));
        registry
    }
}

impl ToolRegistry {
    #[allow(dead_code)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        self.tools.insert(tool.name().to_string(), tool);
    }

    #[allow(dead_code)]
    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    pub fn unregister_prefix(&mut self, prefix: &str) {
        self.tools.retain(|name, _| !name.starts_with(prefix));
    }

    pub fn is_destructive(&self, name: &str) -> bool {
        self.tools.get(name).map(|t| t.is_destructive()).unwrap_or(false)
    }

    /// Evaluate whether a tool call requires interactive user approval under the active PermissionMode.
    pub fn requires_approval(&self, name: &str, args: &Value, perm: PermissionMode) -> bool {
        match perm {
            PermissionMode::RequestReview => true,
            PermissionMode::Default => self.is_destructive(name),
            PermissionMode::Auto => {
                if name == "run_command" {
                    let cmd = args
                        .get("command")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                    is_risky_shell_command(&cmd)
                } else if name == "write_file" || name == "edit_file" {
                    let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    is_outside_workspace_path(p)
                } else if name == "media_process" || name == "media_generate" {
                    let out = args.get("output").and_then(|v| v.as_str()).unwrap_or("");
                    let fmt = args.get("format").and_then(|v| v.as_str()).unwrap_or("");
                    is_outside_workspace_path(out) || is_outside_workspace_path(fmt)
                } else {
                    false
                }
            }
            PermissionMode::Turbo => false,
        }
    }

    /// Read-only & web inspection tools safe for Plan and Study modes.
    pub fn read_only_definitions(&self) -> Vec<ToolDefinition> {
        let mut defs: Vec<ToolDefinition> = self
            .tools
            .values()
            .filter(|t| !t.is_destructive())
            .map(|t| ToolDefinition {
                name: t.name().to_string(),
                description: t.description().to_string(),
                parameters: t.parameters(),
            })
            .collect();
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let mut defs: Vec<ToolDefinition> = self
            .tools
            .values()
            .map(|t| ToolDefinition {
                name: t.name().to_string(),
                description: t.description().to_string(),
                parameters: t.parameters(),
            })
            .collect();
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    /// Context-aware tool list: omit media/document schemas when unused to cut per-turn token overhead.
    pub fn definitions_for_context(
        &self,
        allow_destructive: bool,
        include_docs: bool,
        include_media: bool,
    ) -> Vec<ToolDefinition> {
        let mut defs: Vec<ToolDefinition> = self
            .tools
            .values()
            .filter(|t| {
                if !allow_destructive && t.is_destructive() {
                    return false;
                }
                let name = t.name();
                if !include_docs && name == "document_search" {
                    return false;
                }
                if !include_media
                    && matches!(name, "media_inspect" | "media_process" | "media_generate")
                {
                    return false;
                }
                true
            })
            .map(|t| ToolDefinition {
                name: t.name().to_string(),
                description: t.description().to_string(),
                parameters: t.parameters(),
            })
            .collect();
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    pub async fn execute(&self, name: &str, args: &Value) -> Result<String> {
        let tool = self
            .tools
            .get(name)
            .ok_or_else(|| anyhow!("Tool '{}' tidak ditemukan dalam registry", name))?;
        tool.execute(args).await
    }
}

fn is_risky_shell_command(cmd_lower: &str) -> bool {
    let risky_tokens = [
        "rm ",
        "rm\t",
        "rm -",
        "rmdir ",
        "sudo ",
        "mkfs",
        "dd ",
        "dd if=",
        "chmod ",
        "chown ",
        "shutdown",
        "reboot",
        "kill ",
        "pkill ",
        "git push",
        "git reset --hard",
        "git clean -f",
        "| sh",
        "| bash",
        "| zsh",
        "eval ",
        "base64 -d",
        "$(",
        "`",
        "curl ",
        "wget ",
        "python -c",
        "python3 -c",
        "node -e",
        "launchctl",
        "systemctl",
        "invoke-expression",
        "del /",
        "format ",
    ];
    risky_tokens.iter().any(|tok| cmd_lower.contains(tok))
}

fn is_outside_workspace_path(raw: &str) -> bool {
    let p = raw.trim();
    if p.is_empty() {
        return false;
    }
    let has_windows_drive = p.len() >= 2
        && p.as_bytes()[0].is_ascii_alphabetic()
        && p.as_bytes()[1] == b':';
    std::path::Path::new(p).is_absolute()
        || p.starts_with('/')
        || p.starts_with('\\')
        || p.contains("..")
        || p.starts_with('~')
        || has_windows_drive
}
