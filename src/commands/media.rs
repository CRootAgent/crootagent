use anyhow::Result;
use chrono::Utc;
use colored::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use lontar::cli::{Cli, MediaCommands};
use lontar::config::Config;
use lontar::db::{Database, DbMediaAsset};
use lontar::media::MediaEngine;
use lontar::session::MediaAttachment;
use lontar::tools::{MediaGenerateTool, Tool};

use super::get_or_create_session;

pub fn build_media_attachments_from_paths(paths: &[String]) -> Result<Vec<MediaAttachment>> {
    let mut out = Vec::new();
    for p in paths {
        let path = Path::new(p);
        let meta = MediaEngine::probe(path)?;
        out.push(MediaAttachment {
            path: p.clone(),
            mime_type: meta.mime_type.clone(),
            kind: meta.kind,
            metadata: Some(meta),
            caption: None,
        });
    }
    Ok(out)
}

pub fn register_media_asset_in_db(db: &Database, session_id: &str, path: &Path) -> Result<DbMediaAsset> {
    let meta = MediaEngine::probe(path)?;
    let asset = DbMediaAsset {
        id: Uuid::new_v4().to_string(),
        session_id: session_id.to_string(),
        file_path: meta.file_path.clone(),
        media_kind: meta.kind.as_str().to_string(),
        mime_type: meta.mime_type.clone(),
        file_size: meta.size_bytes as i64,
        duration_secs: meta.duration_secs,
        width: meta.width.map(|w| w as i64),
        height: meta.height.map(|h| h as i64),
        created_at: Utc::now().to_rfc3339(),
    };
    db.insert_media_asset(&asset)?;
    Ok(asset)
}

pub async fn handle_media_command(action: &MediaCommands, cli: &Cli, config: &Config) -> Result<()> {
    match action {
        MediaCommands::Inspect { path } => {
            let meta = MediaEngine::probe(Path::new(path))?;
            println!("{}", meta.summary_line().bold().cyan());
            println!("{}", serde_json::to_string_pretty(&meta)?);
        }
        MediaCommands::Preview { path, width, height } => {
            let meta = MediaEngine::probe(Path::new(path))?;
            println!("{}", meta.summary_line().bold().cyan());
            let ansi = MediaEngine::render_ansi_halfblock(Path::new(path), *width, *height)?;
            print!("{}", ansi);
        }
        MediaCommands::ExtractFrames { path, count, output } => {
            let src = Path::new(path);
            let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
            let out_dir = output
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(format!("{}_frames", stem)));
            let frames = MediaEngine::extract_video_keyframes(src, *count, &out_dir)?;
            println!("{} Diekstrak {} keyframe ke `{}`:", "✔".green().bold(), frames.len(), out_dir.display());
            for f in frames {
                println!("  • {}", f.display());
            }
        }
        MediaCommands::ExtractAudio { path, format, output } => {
            let src = Path::new(path);
            let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
            let out_path = output
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(format!("{}_audio.{}", stem, format)));
            let saved = MediaEngine::extract_audio(src, &out_path, format)?;
            println!("{} Audio disimpan ke `{}`", "✔".green().bold(), saved.display());
        }
        MediaCommands::Trim { path, start, duration, output } => {
            let src = Path::new(path);
            let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
            let out_path = output
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(format!("{}_trimmed.mp4", stem)));
            let saved = MediaEngine::trim_video(src, start, duration, &out_path)?;
            println!("{} Video dipotong ke `{}`", "✔".green().bold(), saved.display());
        }
        MediaCommands::Convert { path, output, width, fps } => {
            let saved = MediaEngine::convert_media(Path::new(path), Path::new(output), *width, *fps)?;
            println!("{} Media dikonversi ke `{}`", "✔".green().bold(), saved.display());
        }
        MediaCommands::Generate { kind, prompt, output, provider, model, aspect_ratio, voice } => {
            println!("{} Membuat {} via AI...", "🎬".cyan(), kind);
            let tool = MediaGenerateTool;
            let res = tool
                .execute(&json!({
                    "kind": kind,
                    "prompt": prompt,
                    "output": output,
                    "provider": provider,
                    "model": model,
                    "aspect_ratio": aspect_ratio,
                    "voice": voice,
                }))
                .await?;
            println!("{}", res);
        }
        MediaCommands::List => {
            let db = Database::open_default()?;
            let session = get_or_create_session(cli, config)?;
            let assets = db.list_media_assets(&session.id)?;
            if assets.is_empty() {
                println!("{}", "Belum ada aset media terdaftar di sesi ini.".yellow());
                return Ok(());
            }
            println!("🎞 Aset Media pada Sesi: {} ({})", session.name.bold(), session.id.cyan());
            for (i, a) in assets.iter().enumerate() {
                println!(
                    "{}. [{}] {} ({}, {} byte)",
                    i + 1,
                    a.media_kind.yellow(),
                    a.file_path.cyan(),
                    a.mime_type,
                    a.file_size
                );
            }
        }
    }
    Ok(())
}
