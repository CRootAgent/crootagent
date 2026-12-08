use anyhow::Result;
use colored::*;
use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;
use std::sync::Arc;
use std::time::Instant;

use lontar::agent::Agent;
use lontar::cli::Cli;
use lontar::config::Config;
use lontar::db::{Database, DbTestLog};
use lontar::document::DocumentEngine;
use lontar::media::MediaEngine;
use lontar::router::LlmRouter;
use lontar::session::SessionStore;
use lontar::tools::ToolRegistry;
use std::path::Path;

use super::media::{build_media_attachments_from_paths, register_media_asset_in_db};
use super::{get_or_create_session, print_lontar_banner, print_supported_models};

pub async fn run_single_task(prompt: &str, cli: &Cli, config: &Config) -> Result<()> {
    let mut session = get_or_create_session(cli, config)?;
    let requested = cli.provider.as_deref().unwrap_or(&config.default_provider);
    let fallback_prov = if config.has_configured_provider(requested) {
        requested.to_string()
    } else {
        config.first_configured_provider().unwrap_or_else(|| requested.to_string())
    };
    let quiet_mode = cli.quiet || cli.json;
    let router = LlmRouter::new(&fallback_prov, cli.model.as_deref(), config)?;
    let tools = ToolRegistry::new();
    let mut agent = Agent::with_options(Arc::new(router), tools, config.clone(), cli.yes, quiet_mode);
    if !config.mcp_servers.is_empty() {
        agent.sync_mcp_tools().await;
    }
    let attachments = build_media_attachments_from_paths(&cli.media)?;

    if !quiet_mode {
        println!("{}", format!("🚀 Menjalankan task: '{}'", prompt).bold());
    }
    let started = Instant::now();
    let outcome = agent.step_with_attachments(&mut session, prompt, attachments, "build").await?;
    let duration_ms = started.elapsed().as_millis() as u64;

    let final_provider = outcome
        .failover
        .as_ref()
        .map(|f| f.to_provider.clone())
        .unwrap_or_else(|| fallback_prov.clone());
    let final_model = if outcome.model_used.trim().is_empty() {
        cli.model
            .clone()
            .unwrap_or_else(|| config.get_model(&final_provider))
    } else {
        outcome.model_used.clone()
    };

    if cli.json {
        let usage_json = outcome.usage.as_ref().map(|u| {
            serde_json::json!({
                "prompt_tokens": u.prompt_tokens,
                "completion_tokens": u.completion_tokens,
                "total_tokens": u.total_tokens,
            })
        });
        let payload = serde_json::json!({
            "response": outcome.reply,
            "reasoning": outcome.reasoning,
            "provider": final_provider,
            "model": final_model,
            "session_id": session.id,
            "duration_ms": duration_ms,
            "failover_from": outcome.failover.as_ref().map(|f| f.from_provider.clone()),
            "usage": usage_json,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
    } else if cli.quiet {
        println!("{}", outcome.reply);
    }

    let mut updated_cfg = config.clone();
    let _ = updated_cfg.record_recent_model_and_save(&final_provider, &final_model);
    Ok(())
}

pub async fn run_interactive_session(
    initial_prompt: Option<String>,
    cli: &Cli,
    config: &Config,
) -> Result<()> {
    print_lontar_banner();

    let mut session = get_or_create_session(cli, config)?;
    let requested = cli.provider.as_deref().unwrap_or(&config.default_provider);
    let resolved_provider = if config.has_configured_provider(requested) {
        requested.to_string()
    } else {
        config.first_configured_provider().unwrap_or_else(|| requested.to_string())
    };
    let provider_name = resolved_provider.as_str();
    let router = LlmRouter::new(provider_name, cli.model.as_deref(), config)?;
    let tools = ToolRegistry::new();
    let mut agent = Agent::new(Arc::new(router), tools, config.clone(), cli.yes);
    if !config.mcp_servers.is_empty() {
        agent.sync_mcp_tools().await;
    }

    let db = Database::open_default().ok();
    let doc_count = if let Some(d) = &db {
        d.list_documents(&session.id).map(|v| v.len()).unwrap_or(0)
    } else {
        0
    };

    println!("╭─────────────────────────────────────────────────────────────────────────╮");
    println!(
        "│ {} {:<56} │",
        "Sesi   :".bold().cyan(),
        SessionStore::display_name(&session.name).white().bold()
    );
    println!(
        "│ {} {:<56} │",
        "Model  :".bold().cyan(),
        format!("{} [{}]", config.get_model(provider_name).yellow().bold(), provider_name.green().bold())
    );
    println!(
        "│ {} {:<56} │",
        "Konteks:".bold().cyan(),
        format!("{} dokumen tergrounding │ Failover 8 Free AI Ready", doc_count).white()
    );
    println!("╰─────────────────────────────────────────────────────────────────────────╯");
    println!("{}", "Ketik pertanyaan Anda, '@file' untuk lampiran, '/help' untuk bantuan, atau '/exit'.".dimmed());
    println!();

    let initial_media = build_media_attachments_from_paths(&cli.media)?;
    if let Some(prompt) = initial_prompt {
        println!("{}> {}", "lontar".bold().cyan(), prompt);
        let _ = agent
            .step_with_attachments(&mut session, &prompt, initial_media, "build")
            .await?;
    } else if !initial_media.is_empty() {
        if let Some(ref d) = db {
            for att in &initial_media {
                let _ = register_media_asset_in_db(d, &session.id, Path::new(&att.path));
            }
        }
    }

    let mut rl = DefaultEditor::new()?;
    let history_file = Config::config_dir().join("history.txt");
    let _ = rl.load_history(&history_file);

    loop {
        let prompt_str = format!("{}> ", "lontar".bold().cyan());
        match rl.readline(&prompt_str) {
            Ok(line) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let _ = rl.add_history_entry(trimmed);

                if trimmed.starts_with('/') {
                    let parts: Vec<&str> = trimmed.split_whitespace().collect();
                    match parts[0] {
                        "/exit" | "/quit" => {
                            println!("{}", "Sampai jumpa! Sesi Anda telah tersimpan.".green());
                            break;
                        }
                        "/clear" => {
                            print!("\x1B[2J\x1B[1;1H");
                            continue;
                        }
                        "/help" => {
                            print_help();
                            continue;
                        }
                        "/model" => {
                            if parts.len() > 1 {
                                println!("Untuk mengganti model, jalankan: lontar config set default_provider {}", parts[1]);
                            } else {
                                print_supported_models(config);
                            }
                            continue;
                        }
                        "/context" => {
                            if parts.len() > 1 && parts[1] == "add" && parts.len() > 2 {
                                if let Some(d) = &db {
                                    for p in &parts[2..] {
                                        if MediaEngine::detect_kind(Path::new(p)).is_some() {
                                            if register_media_asset_in_db(d, &session.id, Path::new(p)).is_ok() {
                                                println!("{} Media '{}' terdaftar ke katalog sesi.", "✔".green(), p);
                                            }
                                        } else {
                                            let _ = DocumentEngine::ingest_file(d, &session.id, p);
                                            println!("{} Dokumen '{}' ter-ingest ke konteks.", "✔".green(), p);
                                        }
                                    }
                                }
                            } else if let Some(d) = &db {
                                let docs = d.list_documents(&session.id).unwrap_or_default();
                                println!("Grounded docs ({}):", docs.len());
                                for doc in docs {
                                    println!("- {} ({} chunks)", doc.file_path, doc.chunk_count);
                                }
                            }
                            continue;
                        }
                        "/test" => {
                            run_workspace_tests(&session.id).await;
                            continue;
                        }
                        _ => {
                            println!("Perintah '{}' tidak dikenal. Ketik /help untuk daftar perintah.", parts[0]);
                            continue;
                        }
                    }
                }

                if SessionStore::is_unnamed_or_code(&session.name) {
                    session.name = SessionStore::summarize_title_from_prompt(trimmed);
                    let _ = SessionStore::save(&session);
                    if let Some(ref d) = db {
                        let _ = d.update_session_name(&session.id, &session.name);
                    }
                }

                if let Err(err) = agent.step(&mut session, trimmed).await {
                    eprintln!("{}", format!("Terjadi kesalahan: {:#}", err).red());
                }
                println!();
            }
            Err(ReadlineError::Interrupted) | Err(ReadlineError::Eof) => {
                println!("\n{}", "Sesi selesai. Sampai jumpa!".green());
                break;
            }
            Err(err) => {
                eprintln!("Readline error: {:#}", err);
                break;
            }
        }
    }

    let _ = rl.save_history(&history_file);
    Ok(())
}

pub async fn run_workspace_tests(session_id: &str) {
    println!("{}", "🧪 Menjalankan uji verifikasi kode (cargo test)...".bold().cyan());
    let start = Instant::now();
    let output = std::process::Command::new("cargo")
        .arg("test")
        .output();

    let duration = start.elapsed().as_millis() as i64;

    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            let combined = format!("STDOUT:\n{}\nSTDERR:\n{}", stdout, stderr);
            let status = if out.status.success() { "PASS" } else { "FAIL" };

            if out.status.success() {
                println!("{} Seluruh unit test lulus dalam {} ms!", "✔".green().bold(), duration);
            } else {
                eprintln!("{} Pengujian gagal dalam {} ms!\n{}", "✖".red().bold(), duration, stderr);
            }

            if let Ok(db) = Database::open_default() {
                let _ = db.insert_test_log(&DbTestLog {
                    id: 0,
                    session_id: session_id.to_string(),
                    test_name: "cargo_test_workspace".to_string(),
                    status: status.to_string(),
                    output: combined,
                    duration_ms: duration,
                    timestamp: chrono::Utc::now().to_rfc3339(),
                });
            }
        }
        Err(e) => {
            eprintln!("Gagal menjalankan cargo test: {}", e);
        }
    }
}

pub fn print_help() {
    println!("{}", "Perintah Interaktif LONTAR CLI:".bold().cyan());
    println!("  /help               Tampilkan bantuan ini");
    println!("  /clear              Bersihkan layar terminal");
    println!("  /model              Lihat daftar provider & model AI yang tersedia");
    println!("  /context            Lihat dokumen konteks yang tergrounding");
    println!("  /context add <file> Ingest file (.pdf, .md, .txt) ke konteks sesi");
    println!("  /test               Jalankan pengujian unit tes & catat ke SQLite");
    println!("  /exit, /quit        Keluar dari sesi interaktif");
    println!();
    println!("{}", "Fitur Pintar:".bold().yellow());
    println!("  Ketik '@nama_file' di pesan untuk otomatis menyertakan konten file ke prompt.");
}
