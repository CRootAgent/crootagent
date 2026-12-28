use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use flate2::{read::DeflateDecoder, write::DeflateEncoder, Compression};
use pbkdf2::pbkdf2_hmac;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::io::{Read, Write};

use crate::config::{Config, CustomProviderConfig, RecentModelEntry};

pub const SYNC_PREFIX: &str = "lontar1";
pub const SYNC_PREFIX_Z: &str = "lontar1z";
pub const SYNC_AAD: &[u8] = b"lontar-sync-v1";
pub const SYNC_AAD_Z: &[u8] = b"lontar-sync-v1z";
pub const SYNC_PBKDF2_ITERATIONS: u32 = 210_000;
pub const MAX_BUNDLE_INPUT_BYTES: usize = 1_048_576;
pub const MIN_PIN_CHARS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMode {
    Merge,
    Replace,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SyncProviderEntry {
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncPayloadV1 {
    pub v: u32,
    pub exported_at: String,
    pub source: String,
    pub default_provider: String,
    pub providers: BTreeMap<String, SyncProviderEntry>,
    pub custom_providers: BTreeMap<String, CustomProviderConfig>,
    pub exa_api_key: Option<String>,
    pub recent_models: Vec<RecentModelEntry>,
    pub synced_models: BTreeMap<String, Vec<String>>,
    pub hidden_models: Vec<RecentModelEntry>,
}

#[derive(Serialize)]
struct CompactProviderEntry<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    api_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_url: Option<&'a str>,
}

#[derive(Serialize)]
struct CompactSyncPayloadV1<'a> {
    v: u32,
    source: &'a str,
    default_provider: &'a str,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    providers: BTreeMap<String, CompactProviderEntry<'a>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    custom_providers: &'a BTreeMap<String, CustomProviderConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exa_api_key: Option<&'a str>,
}

#[derive(Debug, Clone, Default)]
pub struct SyncImportSummary {
    pub imported_providers: usize,
    pub custom_providers_count: usize,
    pub default_provider: String,
    pub source: String,
}

fn non_empty(opt: &Option<String>) -> Option<String> {
    opt.as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn non_empty_str(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

pub fn validate_pin(pin: &str) -> Result<()> {
    if pin.chars().count() < MIN_PIN_CHARS {
        bail!("PIN/passphrase minimal {} karakter.", MIN_PIN_CHARS);
    }
    Ok(())
}

fn builtin_entry(
    key: &Option<String>,
    model: &str,
    base_url: &Option<String>,
    is_ollama: bool,
    is_default_provider: bool,
) -> SyncProviderEntry {
    let clean_key = non_empty(key);
    let clean_url = non_empty(base_url).map(|u| {
        if is_ollama {
            Config::normalize_ollama_base_url(&u)
        } else {
            u
        }
    });

    let configured = if is_ollama {
        let custom_url = clean_url
            .as_deref()
            .map(|u| u != "http://localhost:11434/v1")
            .unwrap_or(false);
        let custom_model = model.trim() != "llama3.2";
        is_default_provider || custom_url || custom_model
    } else {
        clean_key.is_some() || clean_url.is_some()
    };

    if !configured {
        return SyncProviderEntry::default();
    }

    SyncProviderEntry {
        api_key: clean_key,
        model: non_empty_str(model),
        base_url: clean_url,
    }
}

pub fn payload_from_config(config: &Config, source: &str) -> SyncPayloadV1 {
    let def_canon = Config::canonical_provider_name(&config.default_provider);
    let mut providers = BTreeMap::new();

    let builtin_specs: [(&str, &Option<String>, &str, &Option<String>, bool); 10] = [
        ("groq", &config.groq_api_key, &config.groq_model, &config.groq_base_url, false),
        ("gemini", &config.gemini_api_key, &config.gemini_model, &config.gemini_base_url, false),
        ("openrouter", &config.openrouter_api_key, &config.openrouter_model, &config.openrouter_base_url, false),
        ("deepseek", &config.deepseek_api_key, &config.deepseek_model, &config.deepseek_base_url, false),
        ("github", &config.github_token, &config.github_model, &config.github_base_url, false),
        ("sambanova", &config.sambanova_api_key, &config.sambanova_model, &config.sambanova_base_url, false),
        ("mistral", &config.mistral_api_key, &config.mistral_model, &config.mistral_base_url, false),
        ("ollama", &None, &config.ollama_model, &config.ollama_base_url, true),
        ("openai", &config.openai_api_key, &config.openai_model, &config.openai_base_url, false),
        ("anthropic", &config.anthropic_api_key, &config.anthropic_model, &config.anthropic_base_url, false),
    ];

    for (id, key, model, url, is_ollama) in builtin_specs {
        providers.insert(
            id.to_string(),
            builtin_entry(key, model, url, is_ollama, def_canon == id),
        );
    }

    let mut custom_providers = BTreeMap::new();
    for (k, v) in &config.custom_providers {
        let canon = Config::canonical_provider_name(k);
        custom_providers.insert(
            canon.clone(),
            CustomProviderConfig {
                name: canon,
                base_url: Config::normalize_custom_base_url(&v.base_url),
                api_key: non_empty(&v.api_key),
                model: v.model.trim().to_string(),
            },
        );
    }

    let mut synced_models = BTreeMap::new();
    for (k, list) in &config.synced_models {
        synced_models.insert(Config::canonical_provider_name(k), list.clone());
    }

    SyncPayloadV1 {
        v: 1,
        exported_at: Utc::now().to_rfc3339(),
        source: source.to_string(),
        default_provider: def_canon,
        providers,
        custom_providers,
        exa_api_key: non_empty(&config.exa_api_key),
        recent_models: config.recent_models.clone(),
        synced_models,
        hidden_models: config.hidden_models.clone(),
    }
}

fn derive_aes_key(pin: &str, salt: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(pin.as_bytes(), salt, SYNC_PBKDF2_ITERATIONS, &mut key);
    key
}

pub fn export_bundle_with_nonce(
    payload: &SyncPayloadV1,
    pin: &str,
    salt: &[u8; 16],
    iv: &[u8; 12],
) -> Result<String> {
    validate_pin(pin)?;
    let json_bytes = serde_json::to_vec(payload).context("Gagal serialize payload sinkronisasi")?;
    let key = derive_aes_key(pin, salt);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| anyhow::anyhow!("Gagal menginisialisasi cipher AES-256-GCM: {}", e))?;
    let nonce = Nonce::from_slice(iv);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: &json_bytes,
                aad: SYNC_AAD,
            },
        )
        .map_err(|_| anyhow::anyhow!("Gagal mengenkripsi paket konfigurasi"))?;

    Ok(format!(
        "{}.{}.{}.{}",
        SYNC_PREFIX,
        URL_SAFE_NO_PAD.encode(salt),
        URL_SAFE_NO_PAD.encode(iv),
        URL_SAFE_NO_PAD.encode(&ciphertext)
    ))
}

pub fn export_bundle_from_config(config: &Config, pin: &str, source: &str) -> Result<String> {
    validate_pin(pin)?;
    let payload = payload_from_config(config, source);
    let mut salt = [0u8; 16];
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut iv);
    export_bundle_with_nonce(&payload, pin, &salt, &iv)
}

/// Export a deflate-compressed compact `lontar1z.` bundle containing only configured credentials
/// & custom endpoints (omitting cached `/models` lists and empty metadata) so terminal QR codes
/// stay small, low-density, and scan cleanly without zooming out.
pub fn export_compact_qr_bundle(
    config: &Config,
    pin: &str,
    source: &str,
    only_active: bool,
) -> Result<String> {
    validate_pin(pin)?;
    let mut payload = payload_from_config(config, source);
    let active_id = Config::canonical_provider_name(&payload.default_provider);
    payload.exported_at.clear();
    payload.providers.retain(|id, entry| {
        let has_cred = entry.api_key.is_some() || entry.base_url.is_some();
        has_cred && (!only_active || *id == active_id)
    });
    if only_active {
        payload.custom_providers.retain(|id, _| *id == active_id);
        payload.exa_api_key = None;
    }
    payload.synced_models.clear();
    payload.recent_models.clear();
    payload.hidden_models.clear();

    let mut compact_providers = BTreeMap::new();
    for (id, entry) in &payload.providers {
        compact_providers.insert(
            id.clone(),
            CompactProviderEntry {
                api_key: entry.api_key.as_deref(),
                model: entry.model.as_deref(),
                base_url: entry.base_url.as_deref(),
            },
        );
    }
    let compact_payload = CompactSyncPayloadV1 {
        v: payload.v,
        source: &payload.source,
        default_provider: &payload.default_provider,
        providers: compact_providers,
        custom_providers: &payload.custom_providers,
        exa_api_key: payload.exa_api_key.as_deref(),
    };

    let json_bytes = serde_json::to_vec(&compact_payload).context("Gagal serialize payload QR ringkas")?;
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(&json_bytes)?;
    let compressed = encoder.finish()?;

    let mut salt = [0u8; 16];
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut iv);

    let key = derive_aes_key(pin, &salt);
    let cipher = Aes256Gcm::new_from_slice(&key).context("Gagal inisialisasi cipher AES-256-GCM")?;
    let nonce = Nonce::from_slice(&iv);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: &compressed,
                aad: SYNC_AAD_Z,
            },
        )
        .map_err(|_| anyhow::anyhow!("Gagal mengenkripsi paket QR Lontar"))?;

    Ok(format!(
        "{}.{}.{}.{}",
        SYNC_PREFIX_Z,
        URL_SAFE_NO_PAD.encode(salt),
        URL_SAFE_NO_PAD.encode(iv),
        URL_SAFE_NO_PAD.encode(&ciphertext)
    ))
}

pub fn export_compact_qr_bundle_from_persisted_path(
    cfg_path: &std::path::Path,
    pin: &str,
    source: &str,
    only_active: bool,
) -> Result<String> {
    let cfg = Config::load_persisted_from(cfg_path)?;
    export_compact_qr_bundle(&cfg, pin, source, only_active)
}

pub fn decode_bundle_to_payload(bundle: &str, pin: &str) -> Result<SyncPayloadV1> {
    validate_pin(pin)?;
    if bundle.len() > MAX_BUNDLE_INPUT_BYTES {
        bail!("Ukuran paket Lontar melebihi batas maksimum 1 MiB.");
    }
    let trimmed = bundle.trim();
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() != 4 || (parts[0] != SYNC_PREFIX && parts[0] != SYNC_PREFIX_Z) {
        bail!("PIN salah atau format paket Lontar tidak valid.");
    }
    let is_compressed = parts[0] == SYNC_PREFIX_Z;

    let salt = URL_SAFE_NO_PAD
        .decode(parts[1])
        .map_err(|_| anyhow::anyhow!("PIN salah atau format paket Lontar tidak valid."))?;
    let iv = URL_SAFE_NO_PAD
        .decode(parts[2])
        .map_err(|_| anyhow::anyhow!("PIN salah atau format paket Lontar tidak valid."))?;
    let ciphertext = URL_SAFE_NO_PAD
        .decode(parts[3])
        .map_err(|_| anyhow::anyhow!("PIN salah atau format paket Lontar tidak valid."))?;

    if salt.len() != 16 || iv.len() != 12 || ciphertext.len() < 16 {
        bail!("PIN salah atau format paket Lontar tidak valid.");
    }

    let key = derive_aes_key(pin, &salt);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|_| anyhow::anyhow!("PIN salah atau format paket Lontar tidak valid."))?;
    let nonce = Nonce::from_slice(&iv);
    let aad = if is_compressed { SYNC_AAD_Z } else { SYNC_AAD };
    let decrypted = cipher
        .decrypt(
            nonce,
            Payload {
                msg: &ciphertext,
                aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("PIN salah atau format paket Lontar tidak valid."))?;

    let plaintext = if is_compressed {
        let mut decoder = DeflateDecoder::new(&decrypted[..]);
        let mut out = Vec::new();
        decoder
            .by_ref()
            .take((MAX_BUNDLE_INPUT_BYTES + 1) as u64)
            .read_to_end(&mut out)
            .map_err(|_| anyhow::anyhow!("Data terkompresi paket Lontar rusak."))?;
        if out.len() > MAX_BUNDLE_INPUT_BYTES {
            bail!("Payload hasil dekompresi melebihi batas 1 MiB.");
        }
        out
    } else {
        decrypted
    };

    let payload: SyncPayloadV1 = serde_json::from_slice(&plaintext)
        .map_err(|_| anyhow::anyhow!("Payload konfigurasi di dalam paket Lontar rusak."))?;
    if payload.v != 1 {
        bail!("Versi paket Lontar (v{}) belum didukung.", payload.v);
    }
    Ok(payload)
}

fn apply_builtin_entry(
    dst_key: &mut Option<String>,
    dst_model: &mut String,
    dst_url: &mut Option<String>,
    entry: &SyncProviderEntry,
    is_ollama: bool,
    mode: ImportMode,
) -> bool {
    let mut touched = false;

    if let Some(k) = non_empty(&entry.api_key) {
        *dst_key = Some(k);
        touched = true;
    } else if mode == ImportMode::Replace {
        *dst_key = None;
    }

    if let Some(m) = non_empty(&entry.model) {
        *dst_model = m;
        touched = true;
    }

    if let Some(u) = non_empty(&entry.base_url) {
        *dst_url = Some(if is_ollama {
            Config::normalize_ollama_base_url(&u)
        } else {
            u
        });
        touched = true;
    } else if mode == ImportMode::Replace {
        *dst_url = if is_ollama {
            Some("http://localhost:11434/v1".to_string())
        } else {
            None
        };
    } else if is_ollama {
        if let Some(existing) = non_empty(dst_url) {
            *dst_url = Some(Config::normalize_ollama_base_url(&existing));
        }
    }

    touched
}

pub fn apply_payload_to_config(
    config: &mut Config,
    payload: SyncPayloadV1,
    mode: ImportMode,
) -> SyncImportSummary {
    if mode == ImportMode::Replace {
        let mut reset = Config::default_without_env();
        reset.permission_mode = config.permission_mode;
        reset.auto_confirm = config.auto_confirm;
        reset.max_iterations = config.max_iterations;
        reset.system_prompt = config.system_prompt.clone();
        reset.skill_modes = config.skill_modes.clone();
        *config = reset;
    }

    let mut imported_providers = 0usize;

    for (raw_id, entry) in &payload.providers {
        let canon = Config::canonical_provider_name(raw_id);
        let changed = match canon.as_str() {
            "groq" => apply_builtin_entry(
                &mut config.groq_api_key,
                &mut config.groq_model,
                &mut config.groq_base_url,
                entry,
                false,
                mode,
            ),
            "gemini" => apply_builtin_entry(
                &mut config.gemini_api_key,
                &mut config.gemini_model,
                &mut config.gemini_base_url,
                entry,
                false,
                mode,
            ),
            "openrouter" => apply_builtin_entry(
                &mut config.openrouter_api_key,
                &mut config.openrouter_model,
                &mut config.openrouter_base_url,
                entry,
                false,
                mode,
            ),
            "deepseek" => apply_builtin_entry(
                &mut config.deepseek_api_key,
                &mut config.deepseek_model,
                &mut config.deepseek_base_url,
                entry,
                false,
                mode,
            ),
            "github" => apply_builtin_entry(
                &mut config.github_token,
                &mut config.github_model,
                &mut config.github_base_url,
                entry,
                false,
                mode,
            ),
            "sambanova" => apply_builtin_entry(
                &mut config.sambanova_api_key,
                &mut config.sambanova_model,
                &mut config.sambanova_base_url,
                entry,
                false,
                mode,
            ),
            "mistral" => apply_builtin_entry(
                &mut config.mistral_api_key,
                &mut config.mistral_model,
                &mut config.mistral_base_url,
                entry,
                false,
                mode,
            ),
            "ollama" => {
                let mut ignored_key = None;
                apply_builtin_entry(
                    &mut ignored_key,
                    &mut config.ollama_model,
                    &mut config.ollama_base_url,
                    entry,
                    true,
                    mode,
                )
            }
            "openai" => apply_builtin_entry(
                &mut config.openai_api_key,
                &mut config.openai_model,
                &mut config.openai_base_url,
                entry,
                false,
                mode,
            ),
            "anthropic" => apply_builtin_entry(
                &mut config.anthropic_api_key,
                &mut config.anthropic_model,
                &mut config.anthropic_base_url,
                entry,
                false,
                mode,
            ),
            _ => false,
        };
        if changed {
            imported_providers += 1;
        }
    }

    if let Some(exa) = non_empty(&payload.exa_api_key) {
        config.exa_api_key = Some(exa);
    }

    let mut custom_count = 0usize;
    for (raw_id, cp) in payload.custom_providers {
        let canon = Config::canonical_provider_name(&raw_id);
        let clean_url = Config::normalize_custom_base_url(&cp.base_url);
        if clean_url.is_empty() {
            continue;
        }
        let clean_model = non_empty_str(&cp.model).unwrap_or_else(|| "default-model".to_string());
        config.custom_providers.insert(
            canon.clone(),
            CustomProviderConfig {
                name: canon,
                base_url: clean_url,
                api_key: non_empty(&cp.api_key),
                model: clean_model,
            },
        );
        custom_count += 1;
        imported_providers += 1;
    }

    for (raw_id, models) in payload.synced_models {
        let canon = Config::canonical_provider_name(&raw_id);
        let entry = config.synced_models.entry(canon).or_default();
        for m in models {
            let trimmed = m.trim();
            if !trimmed.is_empty() && !entry.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
                entry.push(trimmed.to_string());
            }
        }
    }

    // Merge recent models keeping imported recency order on top
    let mut merged_recent = Vec::new();
    for item in payload.recent_models.into_iter().chain(config.recent_models.clone()) {
        let pid = Config::canonical_provider_name(&item.provider_id);
        let mid = item.model_id.trim().to_string();
        if pid.is_empty() || mid.is_empty() {
            continue;
        }
        if !merged_recent
            .iter()
            .any(|r: &RecentModelEntry| r.provider_id == pid && r.model_id.eq_ignore_ascii_case(&mid))
        {
            merged_recent.push(RecentModelEntry {
                provider_id: pid,
                model_id: mid,
            });
        }
    }
    merged_recent.truncate(8);
    config.recent_models = merged_recent;

    for h in payload.hidden_models {
        let pid = Config::canonical_provider_name(&h.provider_id);
        let mid = h.model_id.trim().to_string();
        if !pid.is_empty()
            && !mid.is_empty()
            && !config.is_model_hidden(&pid, &mid)
        {
            config.hidden_models.push(RecentModelEntry {
                provider_id: pid,
                model_id: mid,
            });
        }
    }

    let target_def = Config::canonical_provider_name(&payload.default_provider);
    if !target_def.is_empty()
        && (config.has_configured_provider(&target_def) || mode == ImportMode::Replace)
    {
        config.default_provider = target_def;
    }

    SyncImportSummary {
        imported_providers,
        custom_providers_count: custom_count,
        default_provider: config.default_provider.clone(),
        source: payload.source,
    }
}

pub fn read_bundle_source(source_or_file: &str) -> Result<String> {
    let trimmed = source_or_file.trim();
    if trimmed.is_empty() {
        bail!("Sumber paket Lontar tidak boleh kosong.");
    }
    if trimmed.starts_with(&format!("{}.", SYNC_PREFIX)) {
        return Ok(trimmed.to_string());
    }
    let path = std::path::Path::new(trimmed);
    if path.exists() {
        if !path.is_file() {
            bail!("Path '{}' bukan merupakan berkas reguler.", trimmed);
        }
        let meta = std::fs::metadata(path)
            .with_context(|| format!("Gagal memeriksa ukuran berkas {:?}", path))?;
        if meta.len() > MAX_BUNDLE_INPUT_BYTES as u64 {
            bail!("Ukuran berkas paket Lontar melebihi batas maksimum 1 MiB.");
        }
        return std::fs::read_to_string(path)
            .with_context(|| format!("Gagal membaca berkas paket Lontar {:?}", path));
    }
    let lower = trimmed.to_lowercase();
    if lower.ends_with(".lontar")
        || lower.ends_with(".txt")
        || trimmed.contains('/')
        || trimmed.contains('\\')
    {
        bail!("Berkas paket Lontar '{}' tidak ditemukan.", trimmed);
    }
    Ok(trimmed.to_string())
}

pub fn export_bundle_from_persisted_path(
    cfg_path: &std::path::Path,
    pin: &str,
    source: &str,
) -> Result<String> {
    let persisted = Config::load_persisted_from(cfg_path)?;
    export_bundle_from_config(&persisted, pin, source)
}

pub fn import_bundle_source_to_config(
    config: &mut Config,
    source_or_file: &str,
    pin: &str,
    replace: bool,
) -> Result<SyncImportSummary> {
    let bundle = read_bundle_source(source_or_file)?;
    let payload = decode_bundle_to_payload(&bundle, pin)?;
    let mode = if replace {
        ImportMode::Replace
    } else {
        ImportMode::Merge
    };
    Ok(apply_payload_to_config(config, payload, mode))
}

pub fn import_bundle_source_to_path(
    source_or_file: &str,
    pin: &str,
    cfg_path: &std::path::Path,
    replace: bool,
) -> Result<SyncImportSummary> {
    let mut cfg = Config::load_persisted_from(cfg_path)?;
    let summary = import_bundle_source_to_config(&mut cfg, source_or_file, pin, replace)?;
    cfg.save_to(cfg_path)?;
    Ok(summary)
}

/// Render a compact Unicode half-block QR code scannable directly from terminal by mobile cameras.
pub fn render_qr_unicode(data: &str) -> Result<String> {
    use qrcode::{Color as QrColor, EcLevel, QrCode};
    let trimmed = data.trim();
    if trimmed.is_empty() {
        bail!("Data QR kosong.");
    }
    let code = QrCode::with_error_correction_level(trimmed.as_bytes(), EcLevel::L)
        .map_err(|e| anyhow::anyhow!("Paket terlalu panjang untuk QR code ({})", e))?;
    let width = code.width();
    let is_dark = |x: isize, y: isize| -> bool {
        if x < 0 || y < 0 || x >= width as isize || y >= width as isize {
            false
        } else {
            code[(x as usize, y as usize)] == QrColor::Dark
        }
    };

    let mut out = String::new();
    let quiet: isize = 2;
    let mut y: isize = -quiet;
    while y <= width as isize + quiet - 1 {
        for x in -quiet..=(width as isize + quiet - 1) {
            let top = is_dark(x, y);
            let bot = is_dark(x, y + 1);
            let ch = match (top, bot) {
                (true, true) => ' ',
                (true, false) => '▄',
                (false, true) => '▀',
                (false, false) => '█',
            };
            out.push(ch);
        }
        out.push('\n');
        y += 2;
    }
    Ok(out.trim_end_matches('\n').to_string())
}

/// Render a standalone crisp 260x260 HTML/SVG QR card for local browser viewing when a terminal window is too small.
pub fn render_qr_html_card(data: &str, subtitle: &str) -> Result<String> {
    use qrcode::{Color as QrColor, EcLevel, QrCode};
    let trimmed = data.trim();
    if trimmed.is_empty() {
        bail!("Data QR kosong.");
    }
    let code = QrCode::with_error_correction_level(trimmed.as_bytes(), EcLevel::L)
        .map_err(|e| anyhow::anyhow!("Paket terlalu panjang untuk QR code ({})", e))?;
    let w = code.width();
    let quiet = 4usize;
    let total = w + quiet * 2;
    let mut rects = String::with_capacity(w * w * 18);
    for y in 0..w {
        for x in 0..w {
            if code[(x, y)] == QrColor::Dark {
                rects.push_str(&format!(
                    "<rect x=\"{}\" y=\"{}\" width=\"1\" height=\"1\"/>",
                    x + quiet,
                    y + quiet
                ));
            }
        }
    }
    Ok(format!(
        "<!doctype html><html lang=\"id\"><head><meta charset=\"utf-8\"><title>Lontar Sync QR</title><style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#111215;color:#f5efe6;font-family:system-ui,-apple-system,sans-serif}}.card{{background:#1b1d22;border:1px solid #2e323c;border-radius:18px;padding:24px 28px;text-align:center;max-width:340px}}svg{{display:block;margin:14px auto;background:#fff;border-radius:12px}}h1{{font-size:17px;margin:0 0 6px}}p{{font-size:12px;color:#b8b0a4;margin:8px 0 0;line-height:1.45}}</style></head><body><div class=\"card\"><h1>Lontar Sync QR</h1><svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {t} {t}\" width=\"260\" height=\"260\" shape-rendering=\"crispEdges\"><rect width=\"{t}\" height=\"{t}\" fill=\"#fff\"/><g fill=\"#111215\">{rects}</g></svg><p>{sub}</p></div></body></html>",
        t = total,
        rects = rects,
        sub = subtitle
    ))
}

#[cfg(test)]
mod qr_tests {
    use super::*;

    #[test]
    fn renders_scannable_unicode_qr_for_lontar_bundle() {
        let qr = render_qr_unicode("lontar1.test-salt.test-nonce.test-ciphertext").unwrap();
        assert!(qr.contains('█'));
        assert!(qr.lines().count() >= 10);
        assert!(render_qr_unicode("   ").is_err());
    }

    #[test]
    fn compact_qr_bundle_compresses_strips_synced_models_and_roundtrips() {
        let mut cfg = Config::default();
        cfg.default_provider = "groq".to_string();
        cfg.groq_api_key = Some("gsk_test_123456".to_string());
        cfg.gemini_api_key = Some("AIza_test_654321".to_string());
        cfg.synced_models.insert(
            "openrouter".to_string(),
            (0..150).map(|i| format!("vendor/model-long-name-{}", i)).collect(),
        );
        let full = export_bundle_from_config(&cfg, "2468", "cli").unwrap();
        let compact = export_compact_qr_bundle(&cfg, "2468", "cli", false).unwrap();
        let active_only = export_compact_qr_bundle(&cfg, "2468", "cli", true).unwrap();
        assert!(compact.starts_with("lontar1z."));
        assert!(compact.len() < full.len());
        assert!(active_only.len() < compact.len());

        let decoded = decode_bundle_to_payload(&compact, "2468").unwrap();
        assert_eq!(
            decoded.providers.get("groq").and_then(|p| p.api_key.as_deref()),
            Some("gsk_test_123456")
        );
        assert!(decoded.synced_models.is_empty());

        let decoded_active = decode_bundle_to_payload(&active_only, "2468").unwrap();
        assert!(decoded_active.providers.contains_key("groq"));
        assert!(!decoded_active.providers.contains_key("gemini"));
        assert!(render_qr_unicode(&compact).is_ok());
    }
}
