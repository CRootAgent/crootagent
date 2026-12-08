use anyhow::{Context, Result};
use colored::*;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use std::io::{self, IsTerminal, Write};

use lontar::cli::ConfigCommands;
use lontar::config::Config;
use lontar::sync::{
    export_bundle_from_persisted_path, export_compact_qr_bundle_from_persisted_path,
    import_bundle_source_to_path, render_qr_unicode, validate_pin,
};

use super::mask_key;

fn read_secret_pin(prompt_label: &str) -> Result<String> {
    if !io::stdin().is_terminal() {
        let mut buf = String::new();
        io::stdin().read_line(&mut buf)?;
        return Ok(buf.trim_end_matches(&['\r', '\n'][..]).to_string());
    }

    print!("{}", prompt_label);
    io::stdout().flush()?;
    enable_raw_mode().context("Gagal masuk mode raw terminal")?;

    let mut pin = String::new();
    let res: Result<String> = loop {
        match event::read() {
            Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => match k.code {
                KeyCode::Enter => {
                    println!();
                    break Ok(pin);
                }
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                    println!();
                    break Err(anyhow::anyhow!("Dibatalkan pengguna."));
                }
                KeyCode::Backspace => {
                    pin.pop();
                }
                KeyCode::Char(c) => {
                    pin.push(c);
                }
                _ => {}
            },
            Ok(_) => {}
            Err(e) => break Err(anyhow::anyhow!("Gagal membaca input PIN: {}", e)),
        }
    };

    let _ = disable_raw_mode();
    res
}

fn resolve_pin(explicit: Option<String>, confirm_new: bool) -> Result<String> {
    match explicit {
        Some(p) => {
            validate_pin(&p)?;
            Ok(p)
        }
        None => {
            let is_tty = io::stdin().is_terminal();
            let p1 = read_secret_pin("Masukkan PIN enkripsi Lontar (min 4 karakter): ")?;
            validate_pin(&p1)?;
            if confirm_new && is_tty {
                let p2 = read_secret_pin("Ulangi PIN: ")?;
                if p1 != p2 {
                    anyhow::bail!("Konfirmasi PIN tidak cocok.");
                }
            }
            Ok(p1)
        }
    }
}

pub fn handle_config_command(action: Option<ConfigCommands>, config: &mut Config) -> Result<()> {
    match action.unwrap_or(ConfigCommands::Show) {
        ConfigCommands::Show => {
            println!("{}", "═══════════════════════════════════════════════════════════".cyan());
            println!("{}", "               🔧 Konfigurasi LONTAR CLI                   ".bold().cyan());
            println!("{}", "═══════════════════════════════════════════════════════════".cyan());
            println!("Path Config       : {:?}", Config::config_path());
            println!("Bahasa / Language : {} ({})", config.effective_language().menu_label(), config.effective_language().code());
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
            println!(
                "Temperature       : {}",
                config
                    .temperature
                    .map(|t| format!("{:.2}", t))
                    .unwrap_or_else(|| "default".to_string())
            );
            if let Some(ref sp) = config.system_prompt {
                println!("System Prompt     : {}", sp);
            }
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
        ConfigCommands::Language { code } => {
            if let Some(raw) = code {
                config.set_value("language", &raw)?;
                let lang = config.effective_language();
                println!("{} {} ({})", "✔".green().bold(), lang.menu_label(), lang.code());
            } else {
                println!(
                    "Bahasa aktif: {} ({})",
                    config.effective_language().menu_label().bold(),
                    config.effective_language().code()
                );
                println!("\nBahasa populer tersedia:");
                for (idx, l) in lontar::i18n::UiLang::all().iter().enumerate() {
                    let marker = if *l == config.effective_language() { "*" } else { " " };
                    println!("  {} {:>2}. {:<4}  {}", marker, idx + 1, l.code(), l.menu_label());
                }
                println!("\nGunakan: lontar config language <kode>  (contoh: lontar config language id)");
            }
        }
        ConfigCommands::Export { out, pin, copy, qr } => {
            let resolved_pin = resolve_pin(pin, true)?;
            let bundle = export_bundle_from_persisted_path(&Config::config_path(), &resolved_pin, "cli")?;
            if let Some(ref path) = out {
                std::fs::write(path, &bundle)
                    .with_context(|| format!("Gagal menyimpan paket kunci ke {:?}", path))?;
                println!(
                    "{} Paket kunci Lontar berhasil disimpan ke {:?}",
                    "✔".green().bold(),
                    path
                );
            }
            if copy {
                let _ = lontar::tui::clipboard::copy_to_clipboard(&bundle);
                println!("{} Teks paket `lontar1.` disalin ke clipboard.", "✔".green().bold());
            }
            if qr {
                let (qr_payload, is_compact) = if bundle.len() > 750 {
                    match export_compact_qr_bundle_from_persisted_path(
                        &Config::config_path(),
                        &resolved_pin,
                        "cli",
                    ) {
                        Ok(c) => (c, true),
                        Err(_) => (bundle.clone(), false),
                    }
                } else {
                    (bundle.clone(), false)
                };
                match render_qr_unicode(&qr_payload) {
                    Ok(ascii_qr) => {
                        let note = if is_compact { " (mode ringkas kunci API)" } else { "" };
                        println!(
                            "\n{}",
                            format!("Pindai QR ini dari Lontar Android (Impor lontar1. -> Pindai QR){}:", note)
                                .bold()
                                .cyan()
                        );
                        println!("{}", ascii_qr);
                    }
                    Err(e) => {
                        println!("{} QR tidak dapat ditampilkan: {}", "!".yellow().bold(), e);
                    }
                }
            }
            if out.is_none() {
                println!("{}", bundle);
            }
        }
        ConfigCommands::Import { source, pin, replace } => {
            let resolved_pin = resolve_pin(pin, false)?;
            let summary = import_bundle_source_to_path(
                &source,
                &resolved_pin,
                &Config::config_path(),
                replace,
            )?;
            println!(
                "{} Paket kunci Lontar dari '{}' berhasil diimpor ({} provider aktif, default: {}).",
                "✔".green().bold(),
                summary.source,
                summary.imported_providers,
                summary.default_provider.cyan().bold()
            );
        }
    }
    Ok(())
}
