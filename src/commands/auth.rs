use anyhow::Result;
use colored::*;
use rustyline::DefaultEditor;

use lontar::cli::AuthCommands;
use lontar::config::Config;

pub fn handle_auth_command(action: Option<AuthCommands>, config: &mut Config) -> Result<()> {
    match action.unwrap_or(AuthCommands::List) {
        AuthCommands::List => {
            println!("{}", "═══════════════════════════════════════════════════════════".cyan());
            println!("{}", "            🔑 Authenticated Integrations & Status         ".bold().cyan());
            println!("{}", "═══════════════════════════════════════════════════════════".cyan());
            println!("{:<18} {:<24} {}", "INTEGRATION", "CREDENTIAL / MODEL", "STATUS");
            println!("{}", "─".repeat(60).dimmed());

            let providers = [
                ("gemini", "Google Gemini", &config.gemini_model, config.get_api_key("gemini").is_some()),
                ("groq", "Groq Cloud", &config.groq_model, config.get_api_key("groq").is_some()),
                ("deepseek", "DeepSeek", &config.deepseek_model, config.get_api_key("deepseek").is_some()),
                ("openrouter", "OpenRouter", &config.openrouter_model, config.get_api_key("openrouter").is_some()),
                ("github", "GitHub Models", &config.github_model, config.get_api_key("github").is_some()),
                ("sambanova", "SambaNova", &config.sambanova_model, config.get_api_key("sambanova").is_some()),
                ("mistral", "Mistral AI", &config.mistral_model, config.get_api_key("mistral").is_some()),
                ("ollama", "Ollama (Local)", &config.ollama_model, true),
                ("openai", "OpenAI", &config.openai_model, config.get_api_key("openai").is_some()),
                ("anthropic", "Anthropic", &config.anthropic_model, config.get_api_key("anthropic").is_some()),
            ];

            for (_id, name, model, connected) in providers {
                let status = if connected {
                    "connected (stored)".green().bold()
                } else {
                    "not connected".dimmed()
                };
                println!("{:<18} {:<24} {}", name.bold(), model, status);
            }
            if !config.custom_providers.is_empty() {
                println!("───────────────────────────────────────────────────────────");
                println!("{}", "CUSTOM PROVIDERS:".bold().magenta());
                for (name, custom) in &config.custom_providers {
                    let key_stat = if custom.api_key.is_some() {
                        "connected (stored)".green()
                    } else {
                        "no key".dimmed()
                    };
                    println!("{:<18} {:<24} {} (URL: {})", name.bold(), custom.model, key_stat, custom.base_url.dimmed());
                }
            }
            println!("{}", "═══════════════════════════════════════════════════════════".cyan());
            println!("💡 Hubungkan provider baru: lontar auth login");
            println!("💡 Tambah custom provider: lontar auth custom <nama> <url> [-k key] [-m model]");
            println!("💡 Tutorial API gratis: lontar guide");
        }
        AuthCommands::Guide { provider } => {
            let guide_text = lontar::tui::get_provider_guide(provider.as_deref());
            println!("{}", guide_text);
        }
        AuthCommands::Custom { name, base_url, api_key, model } => {
            let preset = Config::preset_provider(&name);
            let canonical_name = Config::canonical_provider_name(&name);
            let (resolved_url, resolved_key) = match base_url {
                Some(ref raw) if raw.starts_with("http://") || raw.starts_with("https://") => {
                    (Config::normalize_custom_base_url(raw), api_key)
                }
                Some(key_or_arg) => {
                    if let Some(p) = preset {
                        (p.base_url.to_string(), api_key.or(Some(key_or_arg)))
                    } else {
                        anyhow::bail!(
                            "Provider '{}' belum ada di preset. Sertakan Base URL lengkap (https://...): lontar auth custom {} <base_url> -k <key>",
                            canonical_name,
                            canonical_name
                        );
                    }
                }
                None => {
                    if let Some(p) = preset {
                        (p.base_url.to_string(), api_key)
                    } else {
                        anyhow::bail!(
                            "Base URL wajib diisi untuk provider non-preset '{}'.",
                            canonical_name
                        );
                    }
                }
            };

            let model_val = model.unwrap_or_else(|| {
                preset
                    .map(|p| p.default_model.to_string())
                    .unwrap_or_else(|| "default".to_string())
            });
            config.set_custom_provider(&canonical_name, &resolved_url, resolved_key.as_deref(), &model_val)?;
            config.default_provider = canonical_name.clone();
            config.save()?;
            println!("{} Berhasil mendaftarkan custom provider '{}'!", "✔".green().bold(), canonical_name.bold());
            println!("   • Base URL : {}", resolved_url.cyan());
            println!("   • Model    : {}", model_val.yellow());
            println!("   • API Key  : {}", if resolved_key.is_some() { "Tersimpan" } else { "None" });
            if Config::looks_like_dashboard_url(&resolved_url) {
                println!(
                    "   {} URL terlihat seperti halaman dashboard web, bukan endpoint API OpenAI SDK.",
                    "⚠️".yellow()
                );
            }
            println!("{} Provider default kini disetel ke: {}", "●".cyan(), canonical_name.green().bold());
        }
        AuthCommands::Login { provider } => {
            let target_prov = match provider {
                Some(p) => p.to_lowercase(),
                None => {
                    println!("{}", "╭─ Connect an integration (OpenCode style) ────────────────╮".bold().cyan());
                    println!("│ Pilih provider AI yang ingin dihubungkan:                │");
                    println!("│   1. Google Gemini (Gemini 2.0 Flash / 2.5 Flash)        │");
                    println!("│   2. Groq Cloud (Llama 3.3 70B Versatile @ 300 t/s)      │");
                    println!("│   3. DeepSeek (DeepSeek V3 / R1)                         │");
                    println!("│   4. OpenRouter (:free / commercial hub)                 │");
                    println!("│   5. GitHub Models (GPT-4o Mini free tier)               │");
                    println!("│   6. OpenAI (GPT-4o, GPT-4o Mini)                        │");
                    println!("│   7. Anthropic (Claude 3.5 Sonnet)                       │");
                    println!("│   8. SambaNova (Llama 3.3 70B Fast RDU)                  │");
                    println!("│   9. Mistral AI (Mistral NeMo 12B)                       │");
                    println!("│  10. Ollama Local (Local Offline host)                   │");
                    println!("│  11. Tambah Custom Provider (Cerebras, Together, vLLM)   │");
                    println!("╰──────────────────────────────────────────────────────────╯");

                    let mut rl = DefaultEditor::new()?;
                    let choice = rl.readline("Pilih nomor [1-11] (default: 1): ")?;
                    match choice.trim() {
                        "1" | "" => "gemini".to_string(),
                        "2" => "groq".to_string(),
                        "3" => "deepseek".to_string(),
                        "4" => "openrouter".to_string(),
                        "5" => "github".to_string(),
                        "6" => "openai".to_string(),
                        "7" => "anthropic".to_string(),
                        "8" => "sambanova".to_string(),
                        "9" => "mistral".to_string(),
                        "10" => "ollama".to_string(),
                        "11" => {
                            let name = rl.readline("Nama Provider (contoh: cerebras, together, vllm): ")?;
                            let name = name.trim().to_lowercase();
                            if name.is_empty() {
                                println!("{}", "✖ Nama provider tidak boleh kosong.".yellow());
                                return Ok(());
                            }
                            let base_url = rl.readline("Base URL (contoh: https://api.cerebras.ai/v1): ")?;
                            let base_url = base_url.trim().to_string();
                            if base_url.is_empty() {
                                println!("{}", "✖ Base URL tidak boleh kosong.".yellow());
                                return Ok(());
                            }
                            let key = rl.readline("API Key (kosongkan jika tanpa auth): ")?;
                            let api_key = if key.trim().is_empty() { None } else { Some(key.trim().to_string()) };
                            let model = rl.readline("Nama Model (default: default): ")?;
                            let model = if model.trim().is_empty() { "default".to_string() } else { model.trim().to_string() };

                            config.set_custom_provider(&name, &base_url, api_key.as_deref(), &model)?;
                            config.default_provider = name.clone();
                            config.save()?;
                            println!("{} Berhasil mendaftarkan custom provider '{}'!", "✔".green().bold(), name.bold());
                            println!("{} Provider default kini disetel ke: {}", "●".cyan(), name.green().bold());
                            return Ok(());
                        }
                        other => other.to_lowercase(),
                    }
                }
            };

            let mut rl = DefaultEditor::new()?;
            if target_prov == "ollama" {
                let host = rl.readline("Masukkan Ollama Host URL (default: http://localhost:11434/v1): ")?;
                let host = if host.trim().is_empty() { "http://localhost:11434/v1" } else { host.trim() };
                config.set_value("ollama_base_url", host)?;
                config.default_provider = "ollama".to_string();
                config.save()?;
                println!("{} Berhasil menghubungkan Ollama di {}", "✔".green().bold(), host.bold());
            } else {
                let prompt_label = format!("Masukkan API Key untuk '{}': ", target_prov);
                let key = rl.readline(&prompt_label)?;
                let key = key.trim();
                if key.is_empty() {
                    println!("{}", "✖ Input dibatalkan (API key kosong).".yellow());
                    return Ok(());
                }

                let key_name = if target_prov == "github" { "github_token" } else { &format!("{}_api_key", target_prov) };
                config.set_value(key_name, key)?;
                config.default_provider = target_prov.clone();
                config.save()?;
                println!("{} Berhasil login & menyimpan kredensial '{}'!", "✔".green().bold(), target_prov.bold());
                println!("{} Provider default kini disetel ke: {}", "●".cyan(), target_prov.green().bold());
            }
        }
        AuthCommands::Logout { provider } => {
            let removed = config.disconnect_provider(&provider)?;
            if removed {
                println!(
                    "{} Berhasil menghapus koneksi API provider '{}' (kredensial, custom URL & cache model).",
                    "✔".green().bold(),
                    provider.bold()
                );
            } else {
                println!(
                    "{} Tidak ada koneksi aktif yang tersimpan untuk '{}'.",
                    "ℹ".yellow(),
                    provider.bold()
                );
            }
        }
        AuthCommands::RemoveModel { provider, model } => {
            config.remove_model(&provider, &model)?;
            println!(
                "{} Model '{}' ({}) berhasil dihapus dari daftar model.",
                "✔".green().bold(),
                model.bold(),
                provider.cyan()
            );
        }
    }
    Ok(())
}
