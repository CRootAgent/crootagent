use anyhow::Result;
use colored::*;
use std::process::Command;

use lontar::agent::Agent;
use lontar::config::Config;
use lontar::db::Database;
use lontar::router::SUPPORTED_PROVIDERS;
use lontar::session::SessionStore;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

fn binary_available(cmd: &str, arg: &str) -> bool {
    Command::new(cmd)
        .arg(arg)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn handle_doctor_command(config: &Config) -> Result<()> {
    println!("{}", "═══════════════════════════════════════════════════════════".cyan());
    println!("{}", format!("         🩺 LONTAR CLI Doctor (v{})", CURRENT_VERSION).bold().cyan());
    println!("{}", "═══════════════════════════════════════════════════════════".cyan());

    // 1. Config check
    let cfg_path = Config::config_path();
    if cfg_path.exists() {
        println!("{} Config file        : {:?}", "✔".green().bold(), cfg_path);
    } else {
        println!("{} Config file        : belum ada (akan dibuat otomatis di {:?})", "!".yellow().bold(), cfg_path);
    }

    // 2. Configured providers
    let configured_builtins: Vec<&str> = SUPPORTED_PROVIDERS
        .iter()
        .filter(|p| p.id != "ollama" && config.get_api_key(p.id).is_some())
        .map(|p| p.id)
        .collect();
    let custom_count = config.custom_providers.len();
    if !configured_builtins.is_empty() || custom_count > 0 {
        println!(
            "{} Provider aktif     : {} bawaan ({}) + {} endpoint kustom",
            "✔".green().bold(),
            configured_builtins.len(),
            if configured_builtins.is_empty() { "-".to_string() } else { configured_builtins.join(", ") },
            custom_count
        );
    } else {
        println!(
            "{} Provider aktif     : belum ada API key (jalankan `lontar auth login` atau `lontar config import`)",
            "!".yellow().bold()
        );
    }
    println!(
        "{} Default / Bahasa   : {} ({}) · lang={} · temp={}",
        "✔".green().bold(),
        config.default_provider,
        config.get_model(&config.default_provider),
        config.effective_language().code(),
        config
            .temperature
            .map(|t| format!("{:.2}", t))
            .unwrap_or_else(|| "default".to_string())
    );

    // 3. SQLite DB health
    match Database::open_default() {
        Ok(db) => {
            let db_sessions = db.list_sessions().map(|v| v.len()).unwrap_or(0);
            let db_providers = db.list_providers().map(|v| v.len()).unwrap_or(0);
            println!(
                "{} SQLite RAG DB      : sehat ({} sesi tercatat, {} katalog provider)",
                "✔".green().bold(),
                db_sessions,
                db_providers
            );
        }
        Err(e) => {
            println!("{} SQLite RAG DB      : gagal dibuka ({})", "✘".red().bold(), e);
        }
    }

    // 4. Saved sessions
    let sess_count = SessionStore::list().map(|v| v.len()).unwrap_or(0);
    println!("{} Sesi tersimpan     : {} sesi", "✔".green().bold(), sess_count);

    // 5. Workspace instructions & ignore
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    match Agent::load_project_instructions(&cwd) {
        Some((name, body)) => println!(
            "{} Instruksi proyek   : {} ({} karakter)",
            "✔".green().bold(),
            name,
            body.chars().count()
        ),
        None => println!(
            "{} Instruksi proyek   : belum ada LONTAR.md / AGENTS.md di direktori kerja",
            "·".dimmed()
        ),
    }
    if cwd.join(".lontarignore").exists() {
        println!("{} Workspace ignore   : .lontarignore aktif", "✔".green().bold());
    }

    // 6. Media & clipboard tools
    let has_ffmpeg = binary_available("ffmpeg", "-version");
    let has_ffprobe = binary_available("ffprobe", "-version");
    if has_ffmpeg && has_ffprobe {
        println!("{} Media toolchain    : ffmpeg & ffprobe siap", "✔".green().bold());
    } else {
        println!(
            "{} Media toolchain    : ffmpeg={} ffprobe={} (opsional untuk proses video/audio)",
            "!".yellow().bold(),
            if has_ffmpeg { "ada" } else { "tidak ada" },
            if has_ffprobe { "ada" } else { "tidak ada" }
        );
    }

    println!("{}", "═══════════════════════════════════════════════════════════".cyan());
    Ok(())
}

pub fn normalize_semver(tag: &str) -> (u32, u32, u32) {
    let clean = tag.trim().trim_start_matches('v').trim_start_matches('V');
    let mut parts = clean.split('.').map(|s| s.parse::<u32>().unwrap_or(0));
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    (major, minor, patch)
}

pub async fn handle_update_command(check_only: bool) -> Result<()> {
    println!("Memeriksa rilis terbaru Lontar CLI di GitHub...");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(format!("lontar-cli/{}", CURRENT_VERSION))
        .build()?;
    let resp = client
        .get("https://api.github.com/repos/CRootAgent/crootagent/releases/latest")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;
    if !resp.status().is_success() {
        anyhow::bail!("GitHub API mengembalikan HTTP {}", resp.status());
    }
    let json: serde_json::Value = resp.json().await?;
    let latest_tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let html_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("https://github.com/CRootAgent/crootagent/releases");
    let body = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    let cur_ver = normalize_semver(CURRENT_VERSION);
    let lat_ver = normalize_semver(latest_tag);
    println!("Versi terpasang : v{}", CURRENT_VERSION);
    println!("Rilis terbaru   : {}", latest_tag.cyan().bold());
    println!("Halaman rilis   : {}", html_url);

    if lat_ver <= cur_ver {
        println!("{} Lontar CLI Anda sudah versi terbaru!", "✔".green().bold());
        return Ok(());
    }

    println!("\n{}", "Catatan rilis terbaru:".bold());
    for line in body.lines().take(12) {
        println!("  {}", line);
    }

    if check_only {
        println!("\nJalankan `lontar update` untuk melihat perintah pembaruan otomatis.");
        return Ok(());
    }

    println!("\n{}", "Perintah pembaruan resmi:".bold().yellow());
    #[cfg(target_os = "windows")]
    println!("  irm https://raw.githubusercontent.com/CRootAgent/crootagent/main/install.ps1 | iex");
    #[cfg(not(target_os = "windows"))]
    println!("  curl -fsSL https://raw.githubusercontent.com/CRootAgent/crootagent/main/install.sh | bash");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_accurately() {
        assert!(normalize_semver("v4.0") > normalize_semver("v3.3"));
        assert_eq!(normalize_semver("v4.0.0"), normalize_semver("4.0"));
        assert!(normalize_semver("v4.0.1") > normalize_semver("v4.0"));
    }
}
