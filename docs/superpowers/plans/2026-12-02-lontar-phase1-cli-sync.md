# Lontar Phase 1 (CLI Sync Bundle) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Menambahkan format paket kunci portabel terenkripsi `lontar1.` / `.lontar` beserta perintah CLI (`lontar config export` & `lontar config import`) dan TUI (`/export-keys` & `/import-keys`) di `crootagent`.

**Architecture:** Modul kripto mandiri `src/sync.rs` mengenkripsi `SyncPayloadV1` menggunakan PBKDF2-HMAC-SHA256 (`210.000` iterasi) + AES-256-GCM dengan AAD `"lontar-sync-v1"`. Pembacaan dan penulisan disk memakai loader murni `config.toml` (`Config::load_persisted_from`) agar variabel env shell tidak ikut diekspor atau ditulis plaintext ke disk.

**Tech Stack:** Rust (`aes-gcm`, `pbkdf2`, `sha2`, `hmac`, `base64`, `rand`), `serde_json`, `clap`, `ratatui`.

**Spec:** [2026-12-02-lontar-ecosystem-sync-design.md](../specs/2026-12-02-lontar-ecosystem-sync-design.md)

## Global Constraints
- Format wire wajib `lontar1.<salt_b64url>.<iv_b64url>.<ciphertext_tag_b64url>` (Base64URL tanpa padding, `RFC 4648 §5`).
- KDF: `PBKDF2-HMAC-SHA256`, `210_000` iterasi, key `32 byte`; Salt acak `16 byte`; Nonce/IV acak `12 byte`; Cipher `AES-256-GCM` dengan AAD tetap `b"lontar-sync-v1"` dan tag `16 byte` menempel di akhir ciphertext.
- PIN/passphrase minimal `4` karakter UTF-8.
- Provider yang tidak memiliki `api_key` (dan tidak memiliki `base_url` kustom non-default) tidak boleh mengekspor `model`/`base_url` bawaan.
- Impor default melakukan merge (tidak menimpa kunci yang ada dengan null/kosong), kecuali flag `--replace` diaktifkan.
- `lontar config export` dan `import` hanya membaca/menulis file tersimpan `config.toml`, mengisolasi `std::env::var(...)`.

## Review Focus
- PIN salah, salt/iv korup, atau string bukan berawalan `lontar1.` harus gagal bersih dengan pesan user-friendly tanpa panic atau memodifikasi `config.toml`.
- String berawalan `lontar1.` yang tidak diikuti `.lontar` path yang ada di disk tidak boleh disalahartikan sebagai path file, dan file `.lontar` dengan spasi/newline/CRLF trailing tetap terbaca.
- Mengimpor paket dari CLI/Web yang berisi Ollama `http://localhost:11434` maupun `http://localhost:11434/v1` selalu ternormalisasi ke akhiran `/v1`.
- Menjalankan `lontar config export` saat shell memiliki `GROQ_API_KEY="env-secret"` tetapi `config.toml` kosong tidak boleh membocorkan `env-secret` ke paket ekspor.
- Menolak input paket ekspor yang lebih besar dari `1 MiB` sebelum alokasi base64/dekripsi.

---

### Task 1: Tambah `Config::load_persisted_from` (Isolasi Env Var) & Normalisasi Ollama

**Files:**
- Modify: `src/config.rs:293-395`
- Test: `tests/test_config.rs`

**Interfaces:**
- Produces:
  - `pub fn Config::load_persisted() -> Result<Self>`
  - `pub fn Config::load_persisted_from(path: &std::path::Path) -> Result<Self>`
  - `pub fn Config::normalize_ollama_base_url(raw: &str) -> String`

- [ ] **Step 1: Write the failing test**

Tambahkan ke `tests/test_config.rs`:
```rust
#[test]
fn test_load_persisted_excludes_shell_env_and_normalizes_ollama() {
    let dir = tempdir().unwrap();
    let cfg_path = dir.path().join("config.toml");
    let mut initial = Config::default();
    initial.groq_api_key = None;
    initial.save_to(&cfg_path).unwrap();

    std::env::set_var("GROQ_API_KEY", "gsk-shell-only-secret");
    let persisted = Config::load_persisted_from(&cfg_path).unwrap();
    std::env::remove_var("GROQ_API_KEY");

    assert_eq!(persisted.groq_api_key, None);
    assert_eq!(
        Config::normalize_ollama_base_url("http://localhost:11434/"),
        "http://localhost:11434/v1"
    );
    assert_eq!(
        Config::normalize_ollama_base_url("http://localhost:11434/v1/"),
        "http://localhost:11434/v1"
    );
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test test_config test_load_persisted_excludes_shell_env`
Expected: FAIL (`no function or associated item named load_persisted_from`).

- [ ] **Step 3: Implement `load_persisted_from`, `load_persisted`, and `normalize_ollama_base_url` in `src/config.rs`**

Ekstrak pembacaan TOML + pemulihan `.bak` ke `pub fn load_persisted_from(path)` lalu panggil dari `load_from(path)` sebelum blok override env var; implementasikan `normalize_ollama_base_url` untuk memastikan suffix `/v1`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test --test test_config`
Expected: 5 passed, 0 failed.

- [ ] **Step 5: Commit**

```bash
git add src/config.rs tests/test_config.rs
git commit -m "feat(config): isolate persisted-only loader from shell env vars"
```

---

### Task 2: Modul Kripto & Payload Merge `src/sync.rs` (`lontar1.`)

**Files:**
- Modify: `Cargo.toml`
- Modify: `src/lib.rs`
- Create: `src/sync.rs`
- Create: `tests/test_sync.rs`

**Interfaces:**
- Consumes: `Config` (`src/config.rs`)
- Produces:
  - `pub struct SyncProviderEntry { pub api_key: Option<String>, pub model: Option<String>, pub base_url: Option<String> }`
  - `pub struct SyncPayloadV1 { ... }`
  - `pub enum ImportMode { Merge, Replace }`
  - `pub fn export_bundle_from_config(config: &Config, pin: &str, source: &str) -> Result<String>`
  - `pub fn export_bundle_with_nonce(payload: &SyncPayloadV1, pin: &str, salt: &[u8; 16], iv: &[u8; 12]) -> Result<String>`
  - `pub fn decode_bundle_to_payload(bundle: &str, pin: &str) -> Result<SyncPayloadV1>`
  - `pub fn apply_payload_to_config(config: &mut Config, payload: SyncPayloadV1, mode: ImportMode) -> SyncImportSummary`

- [ ] **Step 1: Add pure-Rust crypto dependencies to `Cargo.toml` and expose `pub mod sync;` in `src/lib.rs`**

Tambahkan dependensi: `aes-gcm = "0.10"`, `pbkdf2 = { version = "0.12", default-features = false, features = ["hmac"] }`, `sha2 = "0.10"`, `hmac = "0.12"`, `base64 = "0.22"`, `rand = "0.8"`.

- [ ] **Step 2: Write the failing test in `tests/test_sync.rs`**

```rust
#[test]
fn test_sync_roundtrip_filter_unconfigured_wrong_pin_and_merge() {
    let mut src_cfg = Config::default();
    src_cfg.groq_api_key = Some("gsk-live-123".into());
    src_cfg.groq_model = "llama-3.3-70b-versatile".into();
    src_cfg.gemini_api_key = None; // must NOT overwrite target gemini_model
    src_cfg.set_custom_provider_in_memory(
        "huggingface",
        "https://router.huggingface.co/v1",
        Some("hf_test_abc"),
        "Qwen/Qwen3-4B",
    );
    src_cfg.default_provider = "groq".into();

    assert!(lontar::sync::export_bundle_from_config(&src_cfg, "123", "cli").is_err());

    let token = lontar::sync::export_bundle_from_config(&src_cfg, "2468", "cli").unwrap();
    assert!(token.starts_with("lontar1."));
    assert!(lontar::sync::decode_bundle_to_payload(&token, "9999").is_err());
    assert!(lontar::sync::decode_bundle_to_payload("not-a-bundle", "2468").is_err());
    assert!(lontar::sync::decode_bundle_to_payload(&"x".repeat(1_100_000), "2468").is_err());

    let decoded = lontar::sync::decode_bundle_to_payload(&token, "2468").unwrap();
    assert_eq!(decoded.providers.get("gemini").unwrap().model, None);
    assert_eq!(
        decoded.providers.get("groq").unwrap().model.as_deref(),
        Some("llama-3.3-70b-versatile")
    );

    let mut dst_cfg = Config::default();
    dst_cfg.gemini_api_key = Some("AIza-keep-existing".into());
    dst_cfg.gemini_model = "gemini-2.5-pro".into();
    lontar::sync::apply_payload_to_config(&mut dst_cfg, decoded, lontar::sync::ImportMode::Merge);

    assert_eq!(dst_cfg.gemini_api_key.as_deref(), Some("AIza-keep-existing"));
    assert_eq!(dst_cfg.gemini_model, "gemini-2.5-pro");
    assert_eq!(dst_cfg.groq_api_key.as_deref(), Some("gsk-live-123"));
    assert!(dst_cfg.has_configured_provider("huggingface"));
}

#[test]
fn test_sync_deterministic_vector_with_fixed_salt_iv() {
    let salt = [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let iv = [16u8, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27];
    let mut cfg = Config::default();
    cfg.groq_api_key = Some("gsk-vector".into());
    let payload = lontar::sync::payload_from_config(&cfg, "cli");
    let token = lontar::sync::export_bundle_with_nonce(&payload, "lontar2026", &salt, &iv).unwrap();
    let rt = lontar::sync::decode_bundle_to_payload(&token, "lontar2026").unwrap();
    assert_eq!(rt.providers.get("groq").unwrap().api_key.as_deref(), Some("gsk-vector"));
}
```

- [ ] **Step 3: Run test to verify it fails**

Run: `cargo test --test test_sync`
Expected: FAIL (`unresolved import lontar::sync`).

- [ ] **Step 4: Implement `src/sync.rs`**

Implementasikan `PBKDF2-HMAC-SHA256` (`pbkdf2_hmac::<Sha256>(pin.as_bytes(), salt, 210_000, &mut key)`), `Aes256Gcm` dengan `Payload { msg, aad: b"lontar-sync-v1" }`, Base64URL (`URL_SAFE_NO_PAD`), filter ekspor provider aktif/kustom, batas payload `<= 1_048_576` bytes, serta logika merge / replace sesuai Aturan 2.4.

- [ ] **Step 5: Run test and inspect generated fixed-vector token**

Run: `cargo test --test test_sync -- --nocapture`
Expected: PASS; cetak 1 golden token dari vektor deterministik lalu pin assertnnya di `tests/test_sync.rs` (serta salin nilai golden token untuk test WebCrypto JS di Fase 2 dan Kotlin di Fase 3).

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml Cargo.lock src/lib.rs src/sync.rs tests/test_sync.rs
git commit -m "feat(sync): add lontar1 PBKDF2-AES-GCM key bundle codec and merge rules"
```

---

### Task 3: Perintah CLI `lontar config export` & `import`

**Files:**
- Modify: `src/cli.rs:146-157`
- Modify: `src/main.rs:15-20`
- Modify: `src/commands/config.rs:1-53`
- Test: `tests/test_config.rs`

**Interfaces:**
- Consumes: `src/sync.rs`, `Config::load_persisted*`, `Config::save_to`
- Produces:
  - `ConfigCommands::Export { out: Option<PathBuf>, pin: Option<String>, copy: bool }`
  - `ConfigCommands::Import { source: String, pin: Option<String>, replace: bool }`

- [ ] **Step 1: Write the failing test**

Tambahkan test di `tests/test_config.rs` untuk fungsi helper `import_bundle_source(source, pin, target_cfg_path, replace)` (membedakan string `lontar1.` vs path file `.lontar` dengan spasi/newline, menulis ke `target_cfg_path` beserta `.bak`, dan tidak menulis env var).

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test test_config test_cli_export_import_file_and_string`
Expected: FAIL.

- [ ] **Step 3: Implement `Export` and `Import` in `src/cli.rs`, `src/main.rs`, and `src/commands/config.rs`**

Saat subcommand `Config` dipilih di `src/main.rs`, muat config memakai `Config::load_persisted().unwrap_or_default()` khusus untuk aksi `Export`/`Import`. Tambahkan pembacaan PIN interaktif dari terminal (sembunyikan echo bila TTY, atau baca `pin` arg) dan dukungan `--out <file.lontar>` + clipboard copy.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test --test test_config`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/cli.rs src/main.rs src/commands/config.rs tests/test_config.rs
git commit -m "feat(cli): add lontar config export and import commands"
```

---

### Task 4: Perintah Slash TUI `/export-keys` & `/import-keys`

**Files:**
- Modify: `src/tui/commands.rs:160-186`
- Modify: `src/tui/events.rs:2018-2065`
- Test: `tests/test_tui_slash_and_scroll.rs`

**Interfaces:**
- Consumes: `src/sync.rs`, `crate::tui::clipboard::copy_to_clipboard`
- Produces:
  - Slash commands `/export-keys <pin> [file.lontar]` dan `/import-keys <lontar1...|file.lontar> <pin> [--replace]`

- [ ] **Step 1: Write the failing test**

Tambahkan test slash command matching dan eksekusi export/import helper pada `tests/test_tui_slash_and_scroll.rs` (verifikasi `/export-keys` menyegarkan `app.agent.config` & status sinkron tanpa menimpa pesan riwayat chat dengan PIN mentah).

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test test_tui_slash_and_scroll test_tui_export_import_keys`
Expected: FAIL.

- [ ] **Step 3: Implement slash definitions and handlers in `src/tui/commands.rs` and `src/tui/events.rs`**

Tambahkan entri di `PALETTE_ITEMS` & `SLASH_COMMANDS`. Untuk `/export-keys <pin> [path]`, salin teks `lontar1.` ke clipboard (`copy_to_clipboard`), simpan file jika `[path]` diberikan, dan tampilkan instruksi di catatan percakapan (tanpa mengulang PIN di chat log).

- [ ] **Step 4: Run full Rust suite & release build check**

Run: `cargo test && cargo build --release`
Expected: seluruh test Rust PASS, `cargo build --release` sukses exit code 0.

- [ ] **Step 5: Commit**

```bash
git add src/tui/commands.rs src/tui/events.rs tests/test_tui_slash_and_scroll.rs
git commit -m "feat(tui): add /export-keys and /import-keys slash commands"
```
