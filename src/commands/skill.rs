use anyhow::Result;
use colored::*;

use lontar::cli::SkillCommands;
use lontar::config::{Config, SkillActivation};

pub fn handle_skill_command(action: Option<SkillCommands>, config: &mut Config) -> Result<()> {
    match action.unwrap_or(SkillCommands::List) {
        SkillCommands::List => {
            let all = lontar::skills::load_all_skills();
            println!("{:<24} {:<10} {:<10} {}", "SKILL", "MODE", "SOURCE", "DESCRIPTION");
            println!("{}", "─".repeat(86).dimmed());
            for sk in all {
                let mode = config.get_skill_mode(&sk.name);
                let mode_colored = match mode {
                    SkillActivation::Auto => "Auto".green().bold(),
                    SkillActivation::Manual => "Manual".yellow().bold(),
                };
                println!(
                    "{:<24} {:<10} {:<10} {}",
                    sk.name.cyan().bold(),
                    mode_colored,
                    sk.source.dimmed(),
                    sk.description
                );
            }
        }
        SkillCommands::Install { source, manual, local } => {
            let mode = if manual { SkillActivation::Manual } else { SkillActivation::Auto };
            println!("📦 Menginstall skill dari '{}' (mode: {})...", source, mode.display_name());
            let outcomes = lontar::skills::install_skills_from_source(&source, local, mode, config)?;
            for item in outcomes {
                println!(
                    "  {} {} [{}] -> {}",
                    "✔".green().bold(),
                    item.name.cyan().bold(),
                    item.mode.display_name().yellow(),
                    item.install_dir.display()
                );
                println!(
                    "    Gunakan langsung: /{} <tugas>  (atau ubah mode: lontar skill mode {} manual)",
                    item.name, item.name
                );
            }
        }
        SkillCommands::Mode { name, mode } => {
            let parsed = SkillActivation::from_str_loose(&mode).ok_or_else(|| {
                anyhow::anyhow!("Mode '{}' tidak valid. Gunakan 'auto' atau 'manual'.", mode)
            })?;
            if lontar::skills::find_skill(&name).is_none() {
                anyhow::bail!("Skill '{}' tidak ditemukan.", name);
            }
            config.set_skill_mode_and_save(&name, parsed)?;
            println!(
                "{} Mode skill '{}' diubah ke {} dan disimpan.",
                "✔".green().bold(),
                name.cyan().bold(),
                parsed.display_name().yellow()
            );
        }
        SkillCommands::Remove { name } => {
            let removed = lontar::skills::remove_installed_skill(&name, config)?;
            for p in removed {
                println!("{} Menghapus skill '{}': {}", "✔".green().bold(), name, p.display());
            }
        }
    }
    Ok(())
}
