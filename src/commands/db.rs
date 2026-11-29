use anyhow::Result;
use colored::*;

use lontar::cli::DbCommands;
use lontar::config::Config;
use lontar::db::Database;

pub fn handle_db_command(action: &DbCommands) -> Result<()> {
    let db = Database::open_default()?;
    match action {
        DbCommands::Stats => {
            let sessions = db.list_sessions()?;
            let providers = db.list_providers()?;
            let logs = db.list_test_logs()?;
            println!("{}", "═══════════════════════════════════════════".cyan());
            println!("{}", "      📊 Lontar SQLite Database Stats      ".bold().cyan());
            println!("{}", "═══════════════════════════════════════════".cyan());
            println!("Path DB            : {:?}", Config::config_dir().join("lontar.db"));
            println!("Total Sessions     : {}", sessions.len().to_string().green());
            println!("Registered Providers: {}", providers.len().to_string().cyan());
            println!("Recent Test Logs   : {}", logs.len().to_string().yellow());
            println!("{}", "═══════════════════════════════════════════".cyan());
        }
        DbCommands::Providers => {
            let providers = db.list_providers()?;
            println!("{}", "Registered Providers in SQLite:".bold().cyan());
            println!("{:<14} {:<32} {:<6} {}", "ID", "DISPLAY NAME", "FREE", "DEFAULT MODEL");
            println!("{}", "─".repeat(70).dimmed());
            for p in providers {
                println!(
                    "{:<14} {:<32} {:<6} {}",
                    p.id.cyan(),
                    p.display_name,
                    if p.is_free { "YES".green() } else { "NO".dimmed() },
                    p.default_model.yellow()
                );
            }
        }
        DbCommands::Logs => {
            let logs = db.list_test_logs()?;
            if logs.is_empty() {
                println!("{}", "Belum ada riwayat test log tercatat di SQLite.".yellow());
                return Ok(());
            }
            println!("{}", "🧪 50 Riwayat Test Terakhir:".bold().cyan());
            for log in logs {
                let status_badge = if log.status == "PASS" {
                    "PASS".green().bold()
                } else {
                    "FAIL".red().bold()
                };
                println!(
                    "[{}] {} - {} ({} ms) | {}",
                    status_badge,
                    log.test_name.bold(),
                    log.session_id.dimmed(),
                    log.duration_ms,
                    log.timestamp.dimmed()
                );
            }
        }
    }
    Ok(())
}
