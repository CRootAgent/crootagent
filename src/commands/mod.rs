pub mod auth;
pub mod config;
pub mod context;
pub mod db;
pub mod doctor;
pub mod media;
pub mod repl;
pub mod session;
pub mod skill;
pub mod synth;

use anyhow::Result;
use colored::*;

use lontar::cli::Cli;
use lontar::config::Config;
use lontar::db::{Database, DbSession};
use lontar::router::SUPPORTED_PROVIDERS;
use lontar::session::{Session, SessionStore};

pub fn print_lontar_banner() {
    let banner = r#"
 ╔═════════════════════════════════════════════════════════════════════╗
 ║   🌴 LONTAR CLI - Zero-Cost AI Agent & Document Intelligence        ║
 ║   Kiro & OpenCode Terminal UX │ NotebookLM Grounding │ 100% Rust    ║
 ╚═════════════════════════════════════════════════════════════════════╝"#;
    println!("{}", banner.bold().cyan());
}

pub fn print_supported_models(config: &Config) {
    println!("{}", "═══════════════════════════════════════════════════════════════════════".cyan());
    println!("{}", "        🚀 Provider & Model AI yang Didukung LONTAR CLI                 ".bold().cyan());
    println!("{}", "═══════════════════════════════════════════════════════════════════════".cyan());
    println!("{:<12} {:<32} {:<8} {}", "PROVIDER", "MODEL DEFAULT", "STATUS", "GRATIS?");
    println!("{}", "─".repeat(72).dimmed());

    for spec in SUPPORTED_PROVIDERS {
        let has_key = config.get_api_key(spec.id).is_some() || spec.id == "ollama";
        let status = if has_key {
            "SIAP".green().bold()
        } else {
            "BELUM SET".yellow()
        };
        let free_badge = if spec.is_free {
            "GRATIS".green().bold()
        } else {
            "Berbayar".dimmed()
        };

        println!(
            "{:<12} {:<32} {:<8} {}",
            spec.id.cyan(),
            spec.default_model.bold(),
            status,
            free_badge
        );
    }
    println!("{}", "═══════════════════════════════════════════════════════════════════════".cyan());
    println!("💡 Tip: Set API key dengan: lontar config set <provider>_api_key <KEY>");
}

pub fn get_or_create_session(cli: &Cli, config: &Config) -> Result<Session> {
    let mut provider = cli
        .provider
        .as_deref()
        .map(Config::canonical_provider_name)
        .unwrap_or_else(|| Config::canonical_provider_name(&config.default_provider));
    let mut model = cli
        .model
        .clone()
        .unwrap_or_else(|| config.get_model(&provider));

    if !config.has_configured_provider(&provider) {
        if let Some(first) = config.first_configured_provider() {
            model = config.get_model(&first);
            provider = first;
        }
    }

    let sess = if let Some(id_or_prefix) = &cli.session {
        SessionStore::load(id_or_prefix)?
    } else if cli.r#continue {
        let list = SessionStore::list().unwrap_or_default();
        if let Some(recent) = list.first() {
            if let Ok(sess) = SessionStore::load(&recent.id) {
                ensure_session_in_db(&sess);
                return Ok(sess);
            }
        }
        return create_and_register_session(provider, model);
    } else {
        return create_and_register_session(provider, model);
    };
    ensure_session_in_db(&sess);
    Ok(sess)
}

fn ensure_session_in_db(sess: &Session) {
    if let Ok(db) = Database::open_default() {
        let _ = db.ensure_session(&DbSession {
            id: sess.id.clone(),
            name: sess.name.clone(),
            created_at: sess.created_at.to_rfc3339(),
            updated_at: sess.updated_at.to_rfc3339(),
            provider: sess.provider.clone(),
            model: sess.model.clone(),
            total_tokens: 0,
        });
    }
}

fn create_and_register_session(provider: String, model: String) -> Result<Session> {
    let sess = SessionStore::create(None, provider, model)?;
    ensure_session_in_db(&sess);
    Ok(sess)
}

pub fn mask_key(key: &Option<String>) -> String {
    match key {
        Some(k) if k.chars().count() > 8 => {
            let head: String = k.chars().take(4).collect();
            let tail: String = k.chars().rev().take(4).collect::<String>().chars().rev().collect();
            format!("{}...{}", head, tail)
        }
        Some(_) => "********".to_string(),
        None => "(belum diset)".dimmed().to_string(),
    }
}
