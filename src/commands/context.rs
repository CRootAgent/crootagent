use anyhow::Result;
use colored::*;
use std::path::Path;

use lontar::cli::{Cli, ContextCommands};
use lontar::config::Config;
use lontar::db::Database;
use lontar::document::DocumentEngine;
use lontar::media::MediaEngine;

use super::get_or_create_session;
use super::media::register_media_asset_in_db;

pub fn handle_context_command(action: &ContextCommands, cli: &Cli, config: &Config) -> Result<()> {
    let db = Database::open_default()?;
    let session = get_or_create_session(cli, config)?;

    match action {
        ContextCommands::Add { paths } => {
            println!("{}", "📥 Melakukan ingest dokumen & media ke Konteks Sesi...".bold().cyan());
            for p in paths {
                let path = Path::new(p);
                if MediaEngine::detect_kind(path).is_some() {
                    match register_media_asset_in_db(&db, &session.id, path) {
                        Ok(asset) => {
                            println!(
                                "  {} Media terdaftar: {} [{} | {} byte]",
                                "✔".green().bold(),
                                asset.file_path.bold(),
                                asset.media_kind.cyan(),
                                asset.file_size.to_string().dimmed()
                            );
                        }
                        Err(e) => {
                            eprintln!("  {} Gagal registrasi media '{}': {}", "✖".red().bold(), p, e);
                        }
                    }
                    continue;
                }
                match DocumentEngine::ingest_file(&db, &session.id, p) {
                    Ok(doc) => {
                        println!(
                            "  {} Ingested: {} ({} chunk, {} byte)",
                            "✔".green().bold(),
                            doc.file_path.bold(),
                            doc.chunk_count.to_string().cyan(),
                            doc.file_size.to_string().dimmed()
                        );
                    }
                    Err(e) => {
                        eprintln!("  {} Gagal ingest '{}': {}", "✖".red().bold(), p, e);
                    }
                }
            }
        }
        ContextCommands::List => {
            let docs = db.list_documents(&session.id)?;
            let assets = db.list_media_assets(&session.id).unwrap_or_default();
            if docs.is_empty() && assets.is_empty() {
                println!("{}", "Belum ada dokumen atau media yang di-ingest pada sesi aktif ini.".yellow());
                println!("Gunakan: lontar context add <file.pdf|docx|pptx|xlsx|epub|zip|md|gambar|video>");
                return Ok(());
            }
            if !docs.is_empty() {
                println!("📚 Dokumen Tergrounding pada Sesi: {} ({})", session.name.bold(), session.id.cyan());
                println!("{:<4} {:<40} {:<8} {:<10} {}", "#", "PATH", "TIPE", "CHUNKS", "UKURAN");
                println!("{}", "─".repeat(75).dimmed());
                for (idx, d) in docs.iter().enumerate() {
                    println!(
                        "{:<4} {:<40} {:<8} {:<10} {} byte",
                        idx + 1,
                        d.file_path.cyan(),
                        d.file_type.yellow(),
                        d.chunk_count.to_string().green(),
                        d.file_size
                    );
                }
            }
            if !assets.is_empty() {
                println!("\n🎞 Katalog Media pada Sesi: {}", session.name.bold());
                for (idx, a) in assets.iter().enumerate() {
                    println!(
                        "{:<4} [{}] {} ({}, {} byte)",
                        idx + 1,
                        a.media_kind.yellow(),
                        a.file_path.cyan(),
                        a.mime_type,
                        a.file_size
                    );
                }
            }
        }
        ContextCommands::Remove { target } => {
            if db.delete_document(&session.id, target)? {
                println!(
                    "{} Dokumen '{}' berhasil dihapus dari konteks sesi.",
                    "✔".green().bold(),
                    target
                );
            } else {
                println!(
                    "{} Dokumen '{}' tidak ditemukan di sesi aktif.",
                    "⚠".yellow(),
                    target
                );
            }
        }
        ContextCommands::Clear => {
            db.clear_session_documents(&session.id)?;
            db.clear_session_media(&session.id)?;
            println!("{} Seluruh dokumen dan media konteks sesi aktif berhasil dibersihkan.", "✔".green().bold());
        }
    }
    Ok(())
}
