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
    const MAX_STDIN_BYTES: u64 = 256 * 1024;
    let mut buf = String::new();
    let stdin = std::io::stdin();
    let mut limited = stdin.lock().take(MAX_STDIN_BYTES);
    if limited.read_to_string(&mut buf).is_err() {
        return None;
    }
    let trimmed = buf.trim();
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
