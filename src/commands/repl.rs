use anyhow::Result;
use colored::*;
use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;
use std::sync::Arc;
use std::time::Instant;

use lontar::agent::Agent;
use lontar::cli::{Cli, TestArgs};
use lontar::config::Config;
use lontar::db::{Database, DbTestLog};
use lontar::document::DocumentEngine;
use lontar::media::MediaEngine;
use lontar::router::LlmRouter;
use lontar::session::SessionStore;
use lontar::tools::ToolRegistry;
use std::fs;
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
    let mut active_provider = if config.has_configured_provider(requested) {
        requested.to_string()
    } else {
        config.first_configured_provider().unwrap_or_else(|| requested.to_string())
    };
    let mut active_model = cli
        .model
        .clone()
        .unwrap_or_else(|| config.get_model(&active_provider));
    let mut local_config = config.clone();
    let router = LlmRouter::new(&active_provider, Some(&active_model), &local_config)?;
    let tools = ToolRegistry::new();
    let mut agent = Agent::new(Arc::new(router), tools, local_config.clone(), cli.yes);
    if !local_config.mcp_servers.is_empty() {
        agent.sync_mcp_tools().await;
    }

    let db = Database::open_default().ok();
    let doc_count = if let Some(d) = &db {
        d.list_documents(&session.id).map(|v| v.len()).unwrap_or(0)
    } else {
        0
    };
    let (tier_badge, cost_badge) = lontar::tui::provider_cost_badge(&active_provider, &active_model);

    println!("╭─────────────────────────────────────────────────────────────────────────╮");
    println!(
        "│ {} {:<56} │",
        "Sesi   :".bold().cyan(),
        SessionStore::display_name(&session.name).white().bold()
    );
    println!(
        "│ {} {:<56} │",
        "Model  :".bold().cyan(),
        format!(
            "{} [{}] ({}) │ Biaya: {}",
            active_model.yellow().bold(),
            active_provider.green().bold(),
            tier_badge.green().bold(),
            cost_badge.cyan().bold()
        )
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
        println!("{} {}", "lontar »".bold().cyan(), prompt);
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
        let prompt_str = format!("{} ", "lontar »".bold().cyan());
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
                            if parts.len() >= 3 {
                                let prov = Config::canonical_provider_name(parts[1]);
                                let mdl = parts[2];
                                active_provider = prov.clone();
                                active_model = mdl.to_string();
                                let _ = local_config.activate_provider_and_save(&prov, Some(mdl));
                                agent.config = local_config.clone();
                                agent.update_provider(&prov, Some(mdl));
                                session.provider = prov.clone();
                                session.model = mdl.to_string();
                                let _ = SessionStore::save(&session);
                                let (tb, cb) = lontar::tui::provider_cost_badge(&prov, mdl);
                                println!(
                                    "{} Model aktif beralih ke: {} [{}] ({} │ {})",
                                    "✔".green().bold(),
                                    mdl.yellow().bold(),
                                    prov.green(),
                                    tb,
                                    cb
                                );
                            } else if parts.len() == 2 {
                                let val = parts[1];
                                let canon = Config::canonical_provider_name(val);
                                if Config::is_builtin_provider(&canon)
                                    || local_config.custom_providers.contains_key(&canon)
                                {
                                    active_provider = canon.clone();
                                    active_model = local_config.get_model(&canon);
                                } else {
                                    active_model = val.to_string();
                                }
                                let _ = local_config
                                    .activate_provider_and_save(&active_provider, Some(&active_model));
                                agent.config = local_config.clone();
                                agent.update_provider(&active_provider, Some(&active_model));
                                session.provider = active_provider.clone();
                                session.model = active_model.clone();
                                let _ = SessionStore::save(&session);
                                let (tb, cb) =
                                    lontar::tui::provider_cost_badge(&active_provider, &active_model);
                                println!(
                                    "{} Model aktif beralih ke: {} [{}] ({} │ {})",
                                    "✔".green().bold(),
                                    active_model.yellow().bold(),
                                    active_provider.green(),
                                    tb,
                                    cb
                                );
                            } else {
                                let (tb, cb) =
                                    lontar::tui::provider_cost_badge(&active_provider, &active_model);
                                println!(
                                    "{} Model aktif saat ini: {} [{}] ({} │ {})",
                                    "●".cyan().bold(),
                                    active_model.yellow().bold(),
                                    active_provider.green().bold(),
                                    tb,
                                    cb
                                );
                                print_supported_models(&local_config);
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
                                            match DocumentEngine::ingest_file(d, &session.id, p) {
                                                Ok(doc) => println!(
                                                    "{} Dokumen '{}' ter-ingest ({} chunk, SHA-256: {}...).",
                                                    "✔".green(),
                                                    doc.file_path,
                                                    doc.chunk_count,
                                                    doc.file_hash.chars().take(12).collect::<String>()
                                                ),
                                                Err(e) => eprintln!("{} Gagal ingest '{}': {}", "✖".red(), p, e),
                                            }
                                        }
                                    }
                                }
                            } else if parts.len() > 2 && parts[1] == "remove" {
                                let target = parts[2..].join(" ");
                                if let Some(d) = &db {
                                    if d.delete_document(&session.id, &target).unwrap_or(false) {
                                        println!("{} Dokumen '{}' dihapus dari konteks.", "✔".green(), target);
                                    } else {
                                        println!("{} Dokumen '{}' tidak ditemukan.", "⚠".yellow(), target);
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
                        "/study-guide" => {
                            let topic = trimmed.trim_start_matches("/study-guide").trim();
                            let topic = if topic.is_empty() { "Ringkasan Dokumen Grounded" } else { topic };
                            let ctx = db
                                .as_ref()
                                .and_then(|d| DocumentEngine::retrieve_context(d, &session.id, topic, 6).ok())
                                .unwrap_or_default();
                            let prompt = DocumentEngine::build_study_guide_prompt(topic, &ctx);
                            if let Ok(reply) = agent.step(&mut session, &prompt).await {
                                if DocumentEngine::write_artifact_file(Path::new("STUDY_GUIDE.md"), &reply).is_ok() {
                                    println!("{} Tersimpan ke STUDY_GUIDE.md", "✔".green().bold());
                                }
                            }
                            continue;
                        }
                        "/prd" => {
                            let idea = trimmed.trim_start_matches("/prd").trim();
                            let idea = if idea.is_empty() { "Fitur Baru Lontar CLI" } else { idea };
                            let ctx = db
                                .as_ref()
                                .and_then(|d| DocumentEngine::retrieve_context(d, &session.id, idea, 6).ok())
                                .unwrap_or_default();
                            let prompt = DocumentEngine::build_prd_prompt(idea, &ctx);
                            if let Ok(reply) = agent.step(&mut session, &prompt).await {
                                if DocumentEngine::write_artifact_file(Path::new("PRD.md"), &reply).is_ok() {
                                    println!("{} Tersimpan ke PRD.md", "✔".green().bold());
                                }
                            }
                            continue;
                        }
                        "/tasklist" => {
                            let src = trimmed.trim_start_matches("/tasklist").trim();
                            let content = if !src.is_empty() && Path::new(src).exists() {
                                fs::read_to_string(src).unwrap_or_else(|_| src.to_string())
                            } else if Path::new("PRD.md").exists() {
                                fs::read_to_string("PRD.md").unwrap_or_else(|_| src.to_string())
                            } else {
                                src.to_string()
                            };
                            let prompt = DocumentEngine::build_tasklist_prompt(&content);
                            if let Ok(reply) = agent.step(&mut session, &prompt).await {
                                if DocumentEngine::write_artifact_file(Path::new("TASKLIST.md"), &reply).is_ok() {
                                    println!("{} Tersimpan ke TASKLIST.md", "✔".green().bold());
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

pub async fn handle_test_command(args: &TestArgs, cli: &Cli, config: &Config) -> Result<()> {
    let session = get_or_create_session(cli, config)?;
    run_workspace_tests(&session.id).await;

    if args.coverage {
        println!("\n{}", "📊 Mengukur Code Coverage dengan cargo-tarpaulin...".bold().cyan());
        match std::process::Command::new("cargo")
            .args(["tarpaulin", "--out", "Stdout"])
            .output()
        {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                if out.status.success() {
                    println!("{}", stdout);
                    if let Ok(db) = Database::open_default() {
                        let _ = db.insert_test_log(&DbTestLog {
                            id: 0,
                            session_id: session.id.clone(),
                            test_name: "cargo_tarpaulin_coverage".to_string(),
                            status: "PASS".to_string(),
                            output: stdout.to_string(),
                            duration_ms: 0,
                            timestamp: chrono::Utc::now().to_rfc3339(),
                        });
                    }
                } else {
                    eprintln!(
                        "{}\n{}",
                        "⚠️ cargo-tarpaulin tidak tersedia atau gagal di platform ini (lihat stderr).".yellow(),
                        stderr.dimmed()
                    );
                }
            }
            Err(e) => {
                eprintln!(
                    "{} Gagal menjalankan cargo tarpaulin: {}. Install dengan: cargo install cargo-tarpaulin",
                    "⚠️".yellow(),
                    e
                );
            }
        }
    }
    Ok(())
}

pub fn print_help() {
    println!("{}", "Perintah Interaktif LONTAR CLI:".bold().cyan());
    println!("  /help                   Tampilkan bantuan ini");
    println!("  /clear                  Bersihkan layar terminal");
    println!("  /model [provider/model] Lihat atau pindah model AI secara instan");
    println!("  /context                Lihat dokumen konteks yang tergrounding");
    println!("  /context add <file>     Ingest file (.pdf, .md, .txt) ke konteks sesi");
    println!("  /context remove <file>  Hapus dokumen tertentu dari konteks sesi");
    println!("  /study-guide [topik]    Generate berkas STUDY_GUIDE.md");
    println!("  /prd [ide]              Generate berkas PRD.md");
    println!("  /tasklist [sumber]      Generate berkas TASKLIST.md");
    println!("  /test                   Jalankan pengujian unit tes & catat ke SQLite");
    println!("  /exit, /quit            Keluar dari sesi interaktif");
    println!();
    println!("{}", "Fitur Pintar:".bold().yellow());
    println!("  Ketik '@nama_file' di pesan untuk otomatis menyertakan konten file/PDF ke prompt.");
}
