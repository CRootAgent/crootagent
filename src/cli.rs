use clap::{Args, Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "lontar",
    author = "Ahmad Zakky Nurfauzan (NPM 714250028) & Izat Ibrahimovic Irawan (NPM 714250024)",
    version = "5.1.1",
    about = "Ultra-lightweight CLI AI Agent with NotebookLM document integration, universal free LLM routing, and OpenCode-inspired terminal UX",
    long_about = "LONTAR CLI is an ultra-lightweight, resilient AI Agent built in Rust.\nFeatures deep document grounding (NotebookLM-in-terminal), instant access to universal free LLMs (Groq, Gemini, DeepSeek, OpenRouter, GitHub Models, SambaNova, Mistral, Ollama) with auto-failover, and OpenCode-inspired terminal UI."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Provider to use (groq, gemini, openrouter, deepseek, github, sambanova, mistral, ollama, openai, anthropic)
    #[arg(short, long, global = true)]
    pub provider: Option<String>,

    /// Model name to use (e.g. llama-3.3-70b-versatile, gemini-1.5-flash, deepseek-chat, gpt-4o-mini)
    #[arg(short, long, global = true)]
    pub model: Option<String>,

    /// Session ID or name to resume
    #[arg(short, long, global = true)]
    pub session: Option<String>,

    /// Continue the most recent session
    #[arg(short = 'c', long, global = true)]
    pub r#continue: bool,

    /// Auto-confirm tool executions without prompting (Human-In-The-Loop bypass)
    #[arg(short = 'y', long, global = true)]
    pub yes: bool,

    /// Attach media files (image, audio, video) to the prompt
    #[arg(long = "media", value_name = "PATH", global = true)]
    pub media: Vec<String>,

    /// Output structured JSON response for scripts and CI pipelines (implies quiet one-shot mode)
    #[arg(long, global = true)]
    pub json: bool,

    /// Suppress banners and status chrome; print only the final answer
    #[arg(short = 'q', long, global = true)]
    pub quiet: bool,

    /// One-shot prompt to execute without entering interactive mode
    #[arg(trailing_var_arg = true)]
    pub prompt: Vec<String>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Execute a task directly in one shot
    Run(RunArgs),

    /// Start an interactive chat REPL session (OpenCode / Kiro style TUI)
    Chat(ChatArgs),

    /// Manage multi-API chat sessions
    Session(SessionArgs),

    /// Manage provider authentication and API keys (OpenCode parity: 'lontar auth login')
    Auth(AuthArgs),

    /// View or update Lontar configuration
    Config(ConfigArgs),

    /// List supported free and commercial providers and models
    Models,

    /// Ingest and manage NotebookLM grounded document context
    Context(ContextArgs),

    /// Synthesize a structured Study Guide from grounded documents
    StudyGuide(StudyGuideArgs),

    /// Synthesize a Product Requirement Document (PRD.md)
    Prd(PrdArgs),

    /// Synthesize an actionable technical Tasklist (TASKLIST.md)
    Tasklist(TasklistArgs),

    /// Inspect local SQLite CRUD database
    Db(DbArgs),

    /// Show local token usage summary recorded by Lontar CLI
    Usage,

    /// Start an optional localhost HTTP bridge for Lontar Web Console
    Serve(ServeArgs),

    /// Shortcut to export all configured providers as a scannable 260px QR card
    Qr,

    /// Run project tests (cargo test) and optionally report code coverage
    Test(TestArgs),

    /// View guide and tutorials to obtain free API keys from AI providers
    Guide(GuideArgs),

    /// Manage built-in and third-party skills (install from Git/local, toggle auto/manual mode, remove)
    Skill(SkillArgs),

    /// Inspect, preview, process, and generate media (image, audio, video)
    Media(MediaArgs),

    /// Run local environment diagnostics (config, providers, SQLite, ffmpeg, LONTAR.md)
    Doctor,

    /// Check for new Lontar CLI releases on GitHub and show update instructions
    Update(UpdateArgs),
}

#[derive(Args, Debug)]
pub struct UpdateArgs {
    /// Only check for updates without printing install commands
    #[arg(long)]
    pub check: bool,
}

#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Localhost port for the bridge server (binds 127.0.0.1 only)
    #[arg(long, default_value_t = 11435)]
    pub port: u16,

    /// Optional bearer token (auto-generated when omitted)
    #[arg(long)]
    pub token: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct TestArgs {
    /// Also run cargo-tarpaulin code coverage report if available
    #[arg(long)]
    pub coverage: bool,
}

#[derive(Args, Debug)]
pub struct RunArgs {
    /// The prompt or instruction for the agent
    #[arg(required = true)]
    pub prompt: Vec<String>,
}

#[derive(Args, Debug)]
pub struct ChatArgs {
    /// Initial prompt to start the session with
    pub initial_prompt: Option<String>,

    /// Run in classic terminal REPL mode instead of full Ratatui TUI
    #[arg(long)]
    pub classic: bool,
}

#[derive(Args, Debug)]
pub struct SessionArgs {
    #[command(subcommand)]
    pub action: SessionCommands,
}

#[derive(Subcommand, Debug)]
pub enum SessionCommands {
    /// List all saved sessions
    List,
    /// Create a new session
    New {
        /// Optional name for the new session
        name: Option<String>,
    },
    /// Show details and history of a session
    Show {
        /// Session ID
        id: String,
    },
    /// Delete a session
    Delete {
        /// Session ID
        id: String,
    },
    /// Toggle pin status on a session (keeps pinned sessions on top)
    Pin {
        /// Session ID or name prefix
        id: String,
    },
    /// Rename an existing session
    Rename {
        /// Session ID or name prefix
        id: String,
        /// New session title
        #[arg(required = true)]
        name: Vec<String>,
    },
    /// Export session history as Markdown
    Export {
        /// Session ID
        id: String,
        /// Output file path (defaults to lontar-session-id.md)
        output: Option<String>,
    },
}

#[derive(Args, Debug)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub action: Option<ConfigCommands>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum ConfigCommands {
    /// Show current configuration
    Show,
    /// Set a configuration value (e.g. lontar config set default_provider groq)
    Set {
        key: String,
        value: String,
    },
    /// Initialize or reset configuration
    Init,
    /// Show or switch UI/AI language (id, en, zh, es, hi, ar, pt, ru, ja, fr, de, ko)
    Language {
        /// Language code (optional; lists choices when omitted)
        code: Option<String>,
    },
    /// Export configured API keys & custom endpoints as an encrypted lontar1. bundle
    Export {
        /// Optional output .lontar file path
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        /// PIN/passphrase (minimum 4 chars); prompts securely when omitted
        #[arg(long)]
        pin: Option<String>,
        /// Copy generated bundle string to clipboard
        #[arg(long)]
        copy: bool,
        /// Render a compact scannable Unicode QR code in the terminal for Android import
        #[arg(long)]
        qr: bool,
        /// Export only the currently active provider (produces an even smaller QR code)
        #[arg(long)]
        active: bool,
        /// Open a crisp 260px QR card in the local browser (auto-used when terminal window is too short)
        #[arg(long)]
        open: bool,
    },
    /// Import API keys & endpoints from a lontar1. text bundle or .lontar file
    Import {
        /// Bundle string starting with lontar1. or path to a .lontar file
        source: String,
        /// PIN/passphrase; prompts securely when omitted
        #[arg(long)]
        pin: Option<String>,
        /// Replace all existing API keys instead of merging
        #[arg(long)]
        replace: bool,
    },
}

#[derive(Args, Debug)]
pub struct ContextArgs {
    #[command(subcommand)]
    pub action: ContextCommands,
}

#[derive(Subcommand, Debug)]
pub enum ContextCommands {
    /// Ingest one or more documents (.docx, .pdf, .md, .txt, code files) into active session
    Add {
        /// File paths to ingest
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// List grounded documents and chunks in the active session
    List,
    /// Remove a specific grounded document by ID, path, or filename
    Remove {
        /// Document ID, path, or filename
        target: String,
    },
    /// Clear all grounded documents in the active session
    Clear,
}

#[derive(Args, Debug)]
pub struct StudyGuideArgs {
    /// Topic or learning objective
    #[arg(required = true)]
    pub topic: String,

    /// Optional specific file to ground the study guide on
    #[arg(short, long)]
    pub file: Option<String>,

    /// Output file path (defaults to STUDY_GUIDE.md)
    #[arg(short, long)]
    pub output: Option<String>,
}

#[derive(Args, Debug)]
pub struct PrdArgs {
    /// Feature idea or problem statement
    #[arg(required = true)]
    pub idea: String,

    /// Optional specific file to ground the PRD on
    #[arg(short, long)]
    pub file: Option<String>,

    /// Output file path (defaults to PRD.md)
    #[arg(short, long)]
    pub output: Option<String>,
}

#[derive(Args, Debug)]
pub struct TasklistArgs {
    /// Path to PRD file or prompt
    #[arg(required = true)]
    pub source: String,

    /// Output file path (defaults to TASKLIST.md)
    #[arg(short, long)]
    pub output: Option<String>,
}

#[derive(Args, Debug)]
pub struct DbArgs {
    #[command(subcommand)]
    pub action: DbCommands,
}

#[derive(Subcommand, Debug)]
pub enum DbCommands {
    /// Show SQLite database statistics and record counts
    Stats,
    /// List registered free LLM providers in SQLite
    Providers,
    /// List test execution logs
    Logs,
}

#[derive(Args, Debug)]
pub struct AuthArgs {
    #[command(subcommand)]
    pub action: Option<AuthCommands>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum AuthCommands {
    /// Connect a provider interactively (OpenCode 'auth login' style)
    Login {
        /// Provider name (gemini, groq, openai, anthropic, deepseek, openrouter, etc.)
        provider: Option<String>,
    },
    /// Register a custom OpenAI-compatible provider (or preset like huggingface/bytez)
    Custom {
        /// Provider name or preset (e.g. huggingface, bytez, cerebras, together, vllm)
        name: String,
        /// Base URL (optional if preset) or API key if using a preset
        base_url: Option<String>,
        /// API Key
        #[arg(short = 'k', long)]
        api_key: Option<String>,
        /// Model name (defaults to preset model or 'default')
        #[arg(short = 'm', long)]
        model: Option<String>,
    },
    /// View guide and tutorials to obtain free API keys
    Guide {
        /// Specific provider to view guide for
        provider: Option<String>,
    },
    /// List authenticated providers and credentials
    List,
    /// Disconnect a provider and remove stored API key / custom endpoint
    #[command(visible_alias = "remove", alias = "disconnect")]
    Logout {
        /// Provider name to disconnect (built-in or custom)
        provider: String,
    },
    /// Remove an AI model entry from recent/synced list
    RemoveModel {
        /// Provider name (e.g. groq, gemini, huggingface)
        provider: String,
        /// Model ID to remove
        model: String,
    },
}

#[derive(Args, Debug, Clone)]
pub struct GuideArgs {
    /// Specific provider to view guide for (gemini, groq, openrouter, nvidia, cerebras, etc.)
    pub provider: Option<String>,
}

#[derive(Args, Debug)]
pub struct SkillArgs {
    #[command(subcommand)]
    pub action: Option<SkillCommands>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum SkillCommands {
    /// List installed and built-in skills with their activation mode (auto/manual)
    List,
    /// Install third-party skill(s) from a Git repository URL or local directory path
    Install {
        /// Git repository URL or local path containing SKILL.md
        source: String,
        /// Set activation mode to Manual (only invoked via /skill <name> or /<name>)
        #[arg(long)]
        manual: bool,
        /// Install only into current workspace (.lontar/skills/) instead of global config dir
        #[arg(long)]
        local: bool,
    },
    /// Change skill activation mode (auto or manual)
    Mode {
        /// Skill name
        name: String,
        /// Activation mode: 'auto' or 'manual'
        mode: String,
    },
    /// Remove an installed third-party skill
    Remove {
        /// Installed skill name
        name: String,
    },
}

#[derive(Args, Debug)]
pub struct MediaArgs {
    #[command(subcommand)]
    pub action: MediaCommands,
}

#[derive(Subcommand, Debug, Clone)]
pub enum MediaCommands {
    /// Inspect media metadata (image, audio, video)
    Inspect {
        path: String,
    },
    /// Render ANSI half-block preview of an image or video frame in terminal
    Preview {
        path: String,
        #[arg(long, default_value_t = 48)]
        width: u16,
        #[arg(long, default_value_t = 18)]
        height: u16,
    },
    /// Extract evenly spaced keyframes from a video
    ExtractFrames {
        path: String,
        #[arg(short, long, default_value_t = 4)]
        count: usize,
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Extract audio track from a video
    ExtractAudio {
        path: String,
        #[arg(short, long, default_value = "mp3")]
        format: String,
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Trim a video clip
    Trim {
        path: String,
        #[arg(long, default_value = "00:00:00")]
        start: String,
        #[arg(short, long, default_value = "10")]
        duration: String,
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Convert or resize media using ffmpeg
    Convert {
        path: String,
        output: String,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        fps: Option<u32>,
    },
    /// Generate image (Imagen/DALL-E), video (Veo), or audio (TTS)
    Generate {
        /// Media kind: image, video, or audio
        #[arg(short, long, default_value = "image")]
        kind: String,
        /// Prompt or narration text
        prompt: String,
        #[arg(short, long)]
        output: Option<String>,
        #[arg(short, long)]
        provider: Option<String>,
        #[arg(short, long)]
        model: Option<String>,
        #[arg(long)]
        aspect_ratio: Option<String>,
        #[arg(long)]
        voice: Option<String>,
    },
    /// List media assets registered in the active session
    List,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_and_quiet_scripting_flags() {
        let parsed = Cli::try_parse_from(["lontar", "--json", "-q", "jelaskan", "log"]).unwrap();
        assert!(parsed.json);
        assert!(parsed.quiet);
        assert_eq!(parsed.prompt, vec!["jelaskan", "log"]);
    }
}
