use anyhow::Result;
use colored::*;

use lontar::cli::ConfigCommands;
use lontar::config::Config;

use super::mask_key;

pub fn handle_config_command(action: Option<ConfigCommands>, config: &mut Config) -> Result<()> {
    match action.unwrap_or(ConfigCommands::Show) {
        ConfigCommands::Show => {
            println!("{}", "═══════════════════════════════════════════════════════════".cyan());
            println!("{}", "               🔧 Konfigurasi LONTAR CLI                   ".bold().cyan());
            println!("{}", "═══════════════════════════════════════════════════════════".cyan());
            println!("Path Config       : {:?}", Config::config_path());
            println!("Provider Default  : {}", config.default_provider.green().bold());
            println!(
                "Auto Confirm (HITL): {}",
                if config.auto_confirm {
                    "Ya".green()
                } else {
                    "Tidak (Diff Preview Aktif)".yellow()
                }
            );
            println!("Max Iterations    : {}", config.max_iterations);
            println!("───────────────────────────────────────────────────────────");
            println!("{}", "GRATIS / ZERO-COST PROVIDERS:".bold().magenta());
            println!("1. Groq (Llama-3.3 70B) : Key: {} | Model: {}", mask_key(&config.groq_api_key), config.groq_model);
            println!("2. Google Gemini Flash  : Key: {} | Model: {}", mask_key(&config.gemini_api_key), config.gemini_model);
            println!("3. OpenRouter Free (:free): Key: {} | Model: {}", mask_key(&config.openrouter_api_key), config.openrouter_model);
            println!("4. DeepSeek (V3/R1)     : Key: {} | Model: {}", mask_key(&config.deepseek_api_key), config.deepseek_model);
            println!("5. GitHub Models        : Key: {} | Model: {}", mask_key(&config.github_token), config.github_model);
            println!("6. SambaNova Cloud      : Key: {} | Model: {}", mask_key(&config.sambanova_api_key), config.sambanova_model);
            println!("7. Mistral NeMo         : Key: {} | Model: {}", mask_key(&config.mistral_api_key), config.mistral_model);
            println!("8. Ollama Local Offline : Host: {:?} | Model: {}", config.ollama_base_url, config.ollama_model);
            println!("───────────────────────────────────────────────────────────");
            println!("{}", "KOMERSIAL (OPSIONAL):".bold().dimmed());
            println!("OpenAI GPT-4o           : Key: {} | Model: {}", mask_key(&config.openai_api_key), config.openai_model);
            println!("Anthropic Claude Sonnet : Key: {} | Model: {}", mask_key(&config.anthropic_api_key), config.anthropic_model);
            println!("{}", "═══════════════════════════════════════════════════════════".cyan());
        }
        ConfigCommands::Set { key, value } => {
            config.set_value(&key, &value)?;
            println!("{} Berhasil menyetel {} = {}", "✔".green().bold(), key.bold(), value);
        }
        ConfigCommands::Init => {
            let def = Config::default();
            def.save()?;
            println!("{} Berhasil menginisialisasi config baru di {:?}", "✔".green().bold(), Config::config_path());
        }
    }
    Ok(())
}
