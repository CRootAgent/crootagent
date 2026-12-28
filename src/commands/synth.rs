use anyhow::Result;
use colored::*;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use lontar::agent::Agent;
use lontar::cli::{Cli, PrdArgs, StudyGuideArgs, TasklistArgs};
use lontar::config::Config;
use lontar::db::Database;
use lontar::document::DocumentEngine;
use lontar::router::LlmRouter;
use lontar::tools::ToolRegistry;

use super::get_or_create_session;

pub async fn handle_study_guide_command(args: &StudyGuideArgs, cli: &Cli, config: &Config) -> Result<()> {
    let db = Database::open_default()?;
    let mut session = get_or_create_session(cli, config)?;

    if let Some(file_path) = &args.file {
        println!("{} Meng-ingest file rujukan: {}...", "📄".cyan(), file_path);
        let _ = DocumentEngine::ingest_file(&db, &session.id, file_path)?;
    }

    let eff_cw = config.effective_context_window(
        cli.provider.as_deref().unwrap_or(&config.default_provider),
        cli.model.as_deref().unwrap_or(""),
    );
    let max_chunks = if eff_cw >= 200_000 { 16 } else if eff_cw >= 64_000 { 10 } else { 6 };
    let grounded_context = DocumentEngine::retrieve_context(&db, &session.id, &args.topic, max_chunks)?;
    let prompt = DocumentEngine::build_study_guide_prompt(&args.topic, &grounded_context);

    let provider_name = cli.provider.as_deref().unwrap_or(&config.default_provider);
    let router = LlmRouter::new(provider_name, cli.model.as_deref(), config)?;
    let agent = Agent::new(Arc::new(router), ToolRegistry::new(), config.clone(), cli.yes);

    println!("{}", format!("📚 Menyintesis Study Guide untuk: '{}'...", args.topic).bold().cyan());
    let response = agent.step(&mut session, &prompt).await?;

    let out_path = args.output.clone().unwrap_or_else(|| "STUDY_GUIDE.md".to_string());
    DocumentEngine::write_artifact_file(Path::new(&out_path), &response)?;
    println!("\n{} Study Guide berhasil disimpan ke: {}", "✔".green().bold(), out_path.bold().cyan());

    Ok(())
}

pub async fn handle_prd_command(args: &PrdArgs, cli: &Cli, config: &Config) -> Result<()> {
    let db = Database::open_default()?;
    let mut session = get_or_create_session(cli, config)?;

    if let Some(file_path) = &args.file {
        println!("{} Meng-ingest file rujukan: {}...", "📄".cyan(), file_path);
        let _ = DocumentEngine::ingest_file(&db, &session.id, file_path)?;
    }

    let eff_cw = config.effective_context_window(
        cli.provider.as_deref().unwrap_or(&config.default_provider),
        cli.model.as_deref().unwrap_or(""),
    );
    let max_chunks = if eff_cw >= 200_000 { 16 } else if eff_cw >= 64_000 { 10 } else { 6 };
    let grounded_context = DocumentEngine::retrieve_context(&db, &session.id, &args.idea, max_chunks)?;
    let prompt = DocumentEngine::build_prd_prompt(&args.idea, &grounded_context);

    let provider_name = cli.provider.as_deref().unwrap_or(&config.default_provider);
    let router = LlmRouter::new(provider_name, cli.model.as_deref(), config)?;
    let agent = Agent::new(Arc::new(router), ToolRegistry::new(), config.clone(), cli.yes);

    println!("{}", format!("📋 Menyintesis Product Requirements Document (PRD) untuk: '{}'...", args.idea).bold().cyan());
    let response = agent.step(&mut session, &prompt).await?;

    let out_path = args.output.clone().unwrap_or_else(|| "PRD.md".to_string());
    DocumentEngine::write_artifact_file(Path::new(&out_path), &response)?;
    println!("\n{} Dokumen PRD berhasil disimpan ke: {}", "✔".green().bold(), out_path.bold().cyan());

    Ok(())
}

pub async fn handle_tasklist_command(args: &TasklistArgs, cli: &Cli, config: &Config) -> Result<()> {
    let mut session = get_or_create_session(cli, config)?;

    let source_path = Path::new(&args.source);
    let source_content = if source_path.exists() {
        let ext = source_path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        if matches!(
            ext.as_str(),
            "pdf" | "docx" | "pptx" | "xlsx" | "epub" | "doc" | "xls" | "zip" | "rar"
        ) {
            DocumentEngine::extract_text(source_path, &ext)?
        } else {
            fs::read_to_string(source_path)?
        }
    } else {
        args.source.clone()
    };

    let prompt = DocumentEngine::build_tasklist_prompt(&source_content);

    let provider_name = cli.provider.as_deref().unwrap_or(&config.default_provider);
    let router = LlmRouter::new(provider_name, cli.model.as_deref(), config)?;
    let agent = Agent::new(Arc::new(router), ToolRegistry::new(), config.clone(), cli.yes);

    println!("{}", "📝 Menyintesis Actionable Tasklist & Checklist...".bold().cyan());
    let response = agent.step(&mut session, &prompt).await?;

    let out_path = args.output.clone().unwrap_or_else(|| "TASKLIST.md".to_string());
    DocumentEngine::write_artifact_file(Path::new(&out_path), &response)?;
    println!("\n{} Tasklist berhasil disimpan ke: {}", "✔".green().bold(), out_path.bold().cyan());

    Ok(())
}
