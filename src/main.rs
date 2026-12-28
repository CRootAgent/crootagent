mod commands;

use anyhow::Result;
use clap::Parser;
use std::io::{IsTerminal, Read, Write};

use lontar::cli::{Cli, Commands, ConfigCommands};
use lontar::config::Config;
use lontar::i18n::UiLang;

fn prompt_first_run_language_if_unset(config: &mut Config, skip_prompt: bool) {
    if skip_prompt
        || config.language.is_some()
        || std::env::var_os("LONTAR_LANG").is_some()
        || !std::io::stdin().is_terminal()
        || !std::io::stdout().is_terminal()
    {
        return;
    }

    println!("\nPilih bahasa Lontar / Choose Lontar language (ubah kapan saja via /language):");
    let langs = UiLang::all();
    for (idx, item) in langs.iter().enumerate() {
        let default_note = if *item == UiLang::Id { " [Default]" } else { "" };
        println!("  {:>2}. {:<24} [{}]{}", idx + 1, item.menu_label(), item.code(), default_note);
    }
    print!("Pilihan [1-{} atau kode, Enter = 1]: ", langs.len());
    let _ = std::io::stdout().flush();

    let mut input = String::new();
    let chosen = if std::io::stdin().read_line(&mut input).is_ok() {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            UiLang::Id
        } else if let Ok(num) = trimmed.parse::<usize>() {
            if (1..=langs.len()).contains(&num) {
                langs[num - 1]
            } else {
                UiLang::Id
            }
        } else {
            UiLang::from_code(trimmed).unwrap_or(UiLang::Id)
        }
    } else {
        UiLang::Id
    };

    let _ = config.set_value("language", chosen.code());
    println!("✔ Bahasa disimpan: {} ({})\n", chosen.menu_label(), chosen.code());
}

fn read_piped_stdin() -> Option<String> {
    if std::io::stdin().is_terminal() {
        return None;
    }
    const MAX_STDIN_BYTES: usize = 1024 * 1024;
    let mut raw = Vec::new();
    let stdin = std::io::stdin();
    let mut limited = stdin.lock().take((MAX_STDIN_BYTES + 1) as u64);
    if limited.read_to_end(&mut raw).is_err() || raw.is_empty() {
        return None;
    }
    let truncated = raw.len() > MAX_STDIN_BYTES;
    if truncated {
        raw.truncate(MAX_STDIN_BYTES);
    }
    // Trim cleanly at UTF-8 boundary instead of discarding all input
    let mut decoded = String::from_utf8_lossy(&raw).into_owned();
    if truncated {
        decoded.push_str("\n...[input stdin dipotong pada 1 MiB]");
    }
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn combine_prompt_with_stdin(prompt: &str, piped: Option<String>) -> String {
    match (prompt.trim(), piped) {
        ("", Some(stdin_text)) => stdin_text,
        (p, Some(stdin_text)) => format!("{}\n\n[Input Stdin]:\n```\n{}\n```", p, stdin_text),
        (p, None) => p.to_string(),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    if let Some(Commands::Config(args)) = &cli.command {
        let mut config = match &args.action {
            Some(ConfigCommands::Export { .. }) | Some(ConfigCommands::Import { .. }) => {
                Config::load_persisted().unwrap_or_else(|_| Config::default_without_env())
            }
            _ => Config::load().unwrap_or_else(|_| Config::default_without_env()),
        };
        commands::config::handle_config_command(args.action.clone(), &mut config)?;
        return Ok(());
    }

    let mut config = Config::load().unwrap_or_default();

    match &cli.command {
        Some(Commands::Config(_)) => unreachable!(),
        Some(Commands::Auth(args)) => {
            commands::auth::handle_auth_command(args.action.clone(), &mut config)?;
            return Ok(());
        }
        Some(Commands::Guide(args)) => {
            let guide_text = lontar::tui::get_provider_guide(args.provider.as_deref());
            println!("{}", guide_text);
            return Ok(());
        }
        Some(Commands::Skill(args)) => {
            commands::skill::handle_skill_command(args.action.clone(), &mut config)?;
            return Ok(());
        }
        Some(Commands::Media(args)) => {
            commands::media::handle_media_command(&args.action, &cli, &config).await?;
            return Ok(());
        }
        Some(Commands::Doctor) => {
            commands::doctor::handle_doctor_command(&config)?;
            return Ok(());
        }
        Some(Commands::Qr) => {
            let mut persisted = Config::load_persisted().unwrap_or_else(|_| Config::default_without_env());
            commands::config::handle_config_command(
                Some(lontar::cli::ConfigCommands::Export {
                    out: None,
                    pin: None,
                    copy: true,
                    qr: true,
                    active: false,
                    open: true,
                }),
                &mut persisted,
            )?;
            return Ok(());
        }
        Some(Commands::Usage) => {
            let db = lontar::db::Database::open_default()?;
            let rows = db.get_token_usage_summary()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else if rows.is_empty() {
                println!("Belum ada catatan pemakaian token lokal di lontar.db.");
            } else {
                println!("Pemakaian Token Lokal (Lontar CLI):");
                println!("{:<14} {:<32} {:>6} {:>10} {:>10} {:>10}", "Provider", "Model", "Req", "Prompt", "Output", "Total");
                println!("{}", "-".repeat(86));
                let (mut sum_req, mut sum_p, mut sum_c, mut sum_t) = (0i64, 0i64, 0i64, 0i64);
                for r in &rows {
                    println!(
                        "{:<14} {:<32} {:>6} {:>10} {:>10} {:>10}",
                        r.provider, r.model, r.requests, r.prompt_tokens, r.completion_tokens, r.total_tokens
                    );
                    sum_req += r.requests;
                    sum_p += r.prompt_tokens;
                    sum_c += r.completion_tokens;
                    sum_t += r.total_tokens;
                }
                println!("{}", "-".repeat(86));
                println!("{:<14} {:<32} {:>6} {:>10} {:>10} {:>10}", "TOTAL", "", sum_req, sum_p, sum_c, sum_t);
            }
            return Ok(());
        }
        Some(Commands::Serve(args)) => {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let token = args
                .token
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let addr = format!("127.0.0.1:{}", args.port);
            let listener = tokio::net::TcpListener::bind(&addr).await?;
            println!("Lontar local bridge aktif di http://{}", addr);
            println!("Bearer Token: {}", token);
            println!("Endpoint: /health | /api/usage | /api/config/public");
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    continue;
                };
                let expected = format!("Bearer {}", token);
                let cfg_snap = config.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = match tokio::time::timeout(
                        std::time::Duration::from_secs(5),
                        stream.read(&mut buf),
                    )
                    .await
                    {
                        Ok(Ok(n)) => n,
                        _ => return,
                    };
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("/");
                    let ct_eq = |a: &[u8], b: &[u8]| -> bool {
                        if a.len() != b.len() {
                            return false;
                        }
                        a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
                    };
                    let auth_ok = req.lines().any(|l| {
                        l.len() >= 14
                            && l[..14].eq_ignore_ascii_case("authorization:")
                            && ct_eq(l[14..].trim().as_bytes(), expected.as_bytes())
                    });
                    let req_origin = req.lines().find_map(|l| {
                        if l.len() >= 7 && l[..7].eq_ignore_ascii_case("origin:") {
                            Some(l[7..].trim())
                        } else {
                            None
                        }
                    });
                    let allowed_origin = req_origin.filter(|o| {
                        o.starts_with("http://localhost:")
                            || *o == "http://localhost"
                            || o.starts_with("http://127.0.0.1:")
                            || *o == "http://127.0.0.1"
                            || *o == "https://crootagent.github.io"
                            || *o == "https://lontar.github.io"
                    });
                    let cors_header = match allowed_origin {
                        Some(o) => format!("Access-Control-Allow-Origin: {o}\r\nVary: Origin\r\n"),
                        None => String::new(),
                    };

                    let (status, body) = if method == "OPTIONS" {
                        ("204 No Content", String::new())
                    } else if path == "/health" {
                        (
                            "200 OK",
                            serde_json::json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }).to_string(),
                        )
                    } else if !auth_ok {
                        ("401 Unauthorized", serde_json::json!({ "error": "Unauthorized" }).to_string())
                    } else if path == "/api/usage" {
                        let data = lontar::db::Database::open_default()
                            .and_then(|db| db.get_token_usage_summary())
                            .unwrap_or_default();
                        ("200 OK", serde_json::to_string(&data).unwrap_or_else(|_| "[]".to_string()))
                    } else if path == "/api/config/public" {
                        (
                            "200 OK",
                            serde_json::json!({
                                "default_provider": cfg_snap.default_provider,
                                "reasoning_effort": cfg_snap.normalized_reasoning_effort().unwrap_or("off"),
                                "orchestrator_enabled": cfg_snap.orchestrator_enabled
                            })
                            .to_string(),
                        )
                    } else {
                        ("404 Not Found", serde_json::json!({ "error": "Not found" }).to_string())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{cors_header}Access-Control-Allow-Headers: Authorization, Content-Type\r\nAccess-Control-Allow-Methods: GET, OPTIONS\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        }
        Some(Commands::Update(args)) => {
            commands::doctor::handle_update_command(args.check).await?;
            return Ok(());
        }
        Some(Commands::Models) => {
            commands::print_supported_models(&config);
            return Ok(());
        }
        Some(Commands::Session(args)) => {
            commands::session::handle_session_command(&args.action, &config)?;
            return Ok(());
        }
        Some(Commands::Context(args)) => {
            commands::context::handle_context_command(&args.action, &cli, &config)?;
            return Ok(());
        }
        Some(Commands::StudyGuide(args)) => {
            commands::synth::handle_study_guide_command(args, &cli, &config).await?;
            return Ok(());
        }
        Some(Commands::Prd(args)) => {
            commands::synth::handle_prd_command(args, &cli, &config).await?;
            return Ok(());
        }
        Some(Commands::Tasklist(args)) => {
            commands::synth::handle_tasklist_command(args, &cli, &config).await?;
            return Ok(());
        }
        Some(Commands::Db(args)) => {
            commands::db::handle_db_command(&args.action)?;
            return Ok(());
        }
        Some(Commands::Test(args)) => {
            commands::repl::handle_test_command(args, &cli, &config).await?;
            return Ok(());
        }
        Some(Commands::Run(args)) => {
            let prompt = combine_prompt_with_stdin(&args.prompt.join(" "), read_piped_stdin());
            commands::repl::run_single_task(&prompt, &cli, &config).await?;
            return Ok(());
        }
        Some(Commands::Chat(args)) => {
            prompt_first_run_language_if_unset(&mut config, cli.yes);
            if args.classic {
                commands::repl::run_interactive_session(args.initial_prompt.clone(), &cli, &config)
                    .await?;
            } else {
                let session = commands::get_or_create_session(&cli, &config)?;
                lontar::tui::run_tui_with_media(session, config.clone(), cli.yes, &cli.media)
                    .await?;
            }
            return Ok(());
        }
        None => {}
    }

    let piped_stdin = read_piped_stdin();
    if !cli.prompt.is_empty() || piped_stdin.is_some() {
        let prompt = combine_prompt_with_stdin(&cli.prompt.join(" "), piped_stdin);
        commands::repl::run_single_task(&prompt, &cli, &config).await?;
        return Ok(());
    }

    prompt_first_run_language_if_unset(&mut config, cli.yes);
    let session = commands::get_or_create_session(&cli, &config)?;
    lontar::tui::run_tui_with_media(session, config.clone(), cli.yes, &cli.media).await?;
    Ok(())
}
