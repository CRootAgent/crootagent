mod commands;

use anyhow::Result;
use clap::Parser;

use lontar::cli::{Cli, Commands};
use lontar::config::Config;

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut config = Config::load().unwrap_or_default();

    match &cli.command {
        Some(Commands::Config(args)) => {
            commands::config::handle_config_command(args.action.clone(), &mut config)?;
            return Ok(());
        }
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
        Some(Commands::Run(args)) => {
            let prompt = args.prompt.join(" ");
            commands::repl::run_single_task(&prompt, &cli, &config).await?;
            return Ok(());
        }
        Some(Commands::Chat(args)) => {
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

    if !cli.prompt.is_empty() {
        let prompt = cli.prompt.join(" ");
        commands::repl::run_single_task(&prompt, &cli, &config).await?;
        return Ok(());
    }

    let session = commands::get_or_create_session(&cli, &config)?;
    lontar::tui::run_tui_with_media(session, config.clone(), cli.yes, &cli.media).await?;
    Ok(())
}
