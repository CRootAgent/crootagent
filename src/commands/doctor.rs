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

pub fn extract_tag_from_release_url(url: &str) -> Option<String> {
    let marker = "/releases/tag/";
    let idx = url.find(marker)?;
    let tail = &url[idx + marker.len()..];
    let clean = tail
        .split(['?', '#', '/'])
        .next()
        .unwrap_or("")
        .trim();
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

pub async fn handle_update_command(check_only: bool) -> Result<()> {
    println!("Memeriksa rilis terbaru Lontar CLI di GitHub...");
    let ua = format!("lontar-cli/{}", CURRENT_VERSION);

    // 1. Primary check via public GitHub redirect (zero API rate-limit, immune to HTTP 403).
    let no_redirect_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(&ua)
        .build()?;

    let mut latest_tag: Option<String> = None;
    let mut html_url = "https://github.com/CRootAgent/crootagent/releases/latest".to_string();
    let mut notes = String::new();

    if let Ok(resp) = no_redirect_client
        .head("https://github.com/CRootAgent/crootagent/releases/latest")
        .send()
        .await
    {
        if let Some(loc) = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) {
            if let Some(tag) = extract_tag_from_release_url(loc) {
                html_url = format!("https://github.com/CRootAgent/crootagent/releases/tag/{}", tag);
                latest_tag = Some(tag);
            }
        }
    }

    let api_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .user_agent(&ua)
        .build()?;

    // Fallback to following web redirect if HEAD didn't give Location directly.
    if latest_tag.is_none() {
        if let Ok(resp) = api_client
            .head("https://github.com/CRootAgent/crootagent/releases/latest")
            .send()
            .await
        {
            let final_url = resp.url().as_str();
            if let Some(tag) = extract_tag_from_release_url(final_url) {
                html_url = format!("https://github.com/CRootAgent/crootagent/releases/tag/{}", tag);
                latest_tag = Some(tag);
            }
        }
    }

    // 2. Best-effort GitHub API lookup for Patch Notes (or final fallback if redirect was blocked).
    let need_api = latest_tag
        .as_deref()
        .map(|t| normalize_semver(t) > normalize_semver(CURRENT_VERSION))
        .unwrap_or(true);

    if need_api {
        let api_url = match latest_tag.as_deref() {
            Some(tag) => format!("https://api.github.com/repos/CRootAgent/crootagent/releases/tags/{}", tag),
            None => "https://api.github.com/repos/CRootAgent/crootagent/releases/latest".to_string(),
        };
        if let Ok(resp) = api_client
            .get(&api_url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(json) = resp.json::<serde_json::Value>().await {
                    if latest_tag.is_none() {
                        latest_tag = json
                            .get("tag_name")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                    }
                    if let Some(u) = json.get("html_url").and_then(|v| v.as_str()) {
                        html_url = u.to_string();
                    }
                    if let Some(b) = json.get("body").and_then(|v| v.as_str()) {
                        notes = b.trim().to_string();
                    }
                }
            } else if latest_tag.is_none() {
                anyhow::bail!("GitHub mengembalikan HTTP {}", resp.status());
            }
        }
    }

    let latest_tag = latest_tag.ok_or_else(|| {
        anyhow::anyhow!("Tidak dapat menghubungi GitHub untuk memeriksa rilis terbaru.")
    })?;

    let cur_ver = normalize_semver(CURRENT_VERSION);
    let lat_ver = normalize_semver(&latest_tag);
    println!("Versi terpasang : v{}", CURRENT_VERSION);
    println!("Rilis terbaru   : {}", latest_tag.cyan().bold());
    println!("Halaman rilis   : {}", html_url);

    if lat_ver <= cur_ver {
        println!("{} Lontar CLI Anda sudah versi terbaru!", "✔".green().bold());
        return Ok(());
    }

    if !notes.is_empty() {
        println!("\n{}", "Catatan rilis terbaru:".bold());
        for line in notes.lines().take(12) {
            println!("  {}", line);
        }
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
        assert!(normalize_semver("v4.2") > normalize_semver("v4.1"));
        assert_eq!(normalize_semver("v4.2.0"), normalize_semver("4.2"));
        assert!(normalize_semver("v4.2.1") > normalize_semver("v4.2"));
    }

    #[test]
    fn extracts_tag_from_github_release_redirect_url() {
        assert_eq!(
            extract_tag_from_release_url("https://github.com/CRootAgent/crootagent/releases/tag/v4.2"),
            Some("v4.2".to_string())
        );
        assert_eq!(
            extract_tag_from_release_url("/CRootAgent/crootagent/releases/tag/v4.2?foo=1"),
            Some("v4.2".to_string())
        );
        assert_eq!(
            extract_tag_from_release_url("https://github.com/CRootAgent/crootagent/releases"),
            None
        );
    }
}
