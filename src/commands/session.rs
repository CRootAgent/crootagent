use anyhow::Result;
use colored::*;

use lontar::cli::SessionCommands;
use lontar::config::Config;
use lontar::db::{Database, DbSession};
use lontar::session::SessionStore;

pub fn handle_session_command(action: &SessionCommands, config: &Config) -> Result<()> {
    match action {
        SessionCommands::List => {
            let list = SessionStore::list()?;
            if list.is_empty() {
                println!("{}", "Belum ada sesi tersimpan.".yellow());
                return Ok(());
            }
            println!("{}", "📋 Daftar Sesi Lontar Tersimpan:".bold().cyan());
            println!("{:<38} {:<24} {:<12} {:<10} {}", "ID", "NAMA", "PROVIDER", "PESAN", "TERAKHIR DIPERBARUI");
            println!("{}", "─".repeat(95).dimmed());
            for s in list {
                let display_title = if s.pinned {
                    format!("[PIN] {}", SessionStore::display_name(&s.name))
                } else {
                    SessionStore::display_name(&s.name).to_string()
                };
                println!(
                    "{:<38} {:<24} {:<12} {:<10} {}",
                    s.id.cyan(),
                    display_title.bold(),
                    s.provider.green(),
                    s.message_count.to_string().yellow(),
                    s.updated_at.format("%Y-%m-%d %H:%M").to_string().dimmed()
                );
            }
        }
        SessionCommands::New { name } => {
            let provider = config.default_provider.clone();
            let model = config.get_model(&provider);
            let sess = SessionStore::create(name.clone(), provider, model)?;
            if let Ok(db) = Database::open_default() {
                let _ = db.insert_session(&DbSession {
                    id: sess.id.clone(),
                    name: sess.name.clone(),
                    created_at: sess.created_at.to_rfc3339(),
                    updated_at: sess.updated_at.to_rfc3339(),
                    provider: sess.provider.clone(),
                    model: sess.model.clone(),
                    total_tokens: 0,
                });
            }
            println!("{} Sesi baru berhasil dibuat: {} ({})", "✔".green().bold(), sess.name.bold(), sess.id.cyan());
        }
        SessionCommands::Show { id } => {
            let sess = SessionStore::load(id)?;
            println!("═══════════════════════════════════════════");
            println!("Sesi      : {} ({})", sess.name.bold(), sess.id.cyan());
            println!("Provider  : {} ({})", sess.provider.green(), sess.model.yellow());
            println!("Total Pesan: {}", sess.messages.len());
            println!("───────────────────────────────────────────");
            for (idx, msg) in sess.messages.iter().enumerate() {
                let badge = match msg.role.as_str() {
                    "user" => "👤 User".blue().bold(),
                    "assistant" => "🤖 Lontar".green().bold(),
                    "system" => "⚙️ System".dimmed(),
                    "tool" => "🔧 Tool".magenta(),
                    _ => msg.role.normal(),
                };
                println!("[#{}] {}", idx + 1, badge);
                if let Some(content) = &msg.content {
                    println!("    {}", content.trim());
                }
            }
            println!("═══════════════════════════════════════════");
        }
        SessionCommands::Delete { id } => {
            SessionStore::delete(id)?;
            if let Ok(db) = Database::open_default() {
                let _ = db.delete_session(id);
            }
            println!("{} Sesi '{}' berhasil dihapus.", "✔".green().bold(), id);
        }
        SessionCommands::Pin { id } => {
            let sess = SessionStore::toggle_pin(id)?;
            let status = if sess.pinned { "dipin ke atas" } else { "pin dilepas" };
            println!("{} Sesi '{}' ({}) {}.", "✔".green().bold(), SessionStore::display_name(&sess.name), sess.id.cyan(), status);
        }
        SessionCommands::Rename { id, name } => {
            let new_title = name.join(" ");
            let sess = SessionStore::rename(id, &new_title)?;
            println!("{} Sesi '{}' diubah namanya menjadi '{}'.", "✔".green().bold(), sess.id.cyan(), sess.name.bold());
        }
        SessionCommands::Export { id, output } => {
            let sess = SessionStore::load(id)?;
            let path = SessionStore::export_markdown(&sess, output.clone())?;
            println!("{} Sesi berhasil diekspor ke: {:?}", "✔".green().bold(), path);
        }
    }
    Ok(())
}
