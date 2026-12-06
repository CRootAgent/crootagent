# Desain Ekosistem Sinkronisasi Lontar (CLI, Web, dan Android)

**Tanggal:** 2 Desember 2026
**Status:** Final Draft — Menunggu Persetujuan Implementasi
**Ruang Lingkup Repositori:**
1. `crootagent` (CLI Rust — Fase 1)
2. `lontar` (Aplikasi Web CrootJS — Fase 2)
3. `crootagent-mobile` (Aplikasi Android Kotlin Native — Fase 3)

---

## 1. Tujuan dan Batasan Produk

Ekosistem **Lontar** mencakup tepat **tiga klien** tanpa aplikasi desktop GUI maupun backend akun/login:

1. **CLI (`crootagent`)**: Klien terminal Rust untuk pengembang teknis dengan akses penuh ke sistem berkas lokal, 12 tool bawaan, dan indeks dokumen SQLite.
2. **Web (`lontar`)**: Klien peramban berbasis **CrootJS** untuk pengguna non-CLI. Berjalan **murni direct-browser (tanpa server proxy / CORS relay)**; berkas yang dilampirkan diunggah per permintaan dengan peringatan estimasi ukuran/token sebelum dikirim.
3. **Android (`crootagent-mobile`)**: Klien seluler **Kotlin Native (MVVM)** untuk penggunaan cepat tanpa laptop. Sesuai kesepakatan desain, **Android tidak menyediakan form manual untuk menambah atau mengedit API key**; API hanya aktif setelah mengimpor bundel kunci yang diekspor dari CLI atau Web.

### Non-Goals & Anti-Goals
- Tidak membangun aplikasi desktop terpisah (Electron/Tauri).
- Tidak membangun server autentikasi, database cloud, atau backend proxy relay (termasuk tidak memakai Cloudflare Worker).
- Tidak menyimpan API key dalam bentuk plaintext di URL query parameter (`?key=`) ataupun di log debug (`Logcat`).

---

## 2. Arsitektur Sinkronisasi Tanpa Akun (`lontar1.` Portable Key Bundle)

Karena hash satu arah (seperti SHA-256) tidak dapat dikembalikan menjadi API key asli di perangkat penerima, mekanisme **"text hash / file hash"** diwujudkan sebagai **paket konfigurasi terenkripsi portabel** berformat tunggal lintas platform.

### 2.1 Format Wire & File

- **Bentuk teks (`copy/paste`):**
  ```text
  lontar1.<salt_b64url>.<iv_b64url>.<ciphertext_tag_b64url>
  ```
- **Bentuk berkas (`.lontar`):** Berkas UTF-8 plain text dengan ekstensi `.lontar` (atau `.lontar.txt`) yang berisi tepat string `lontar1....` di atas tanpa BOM maupun metadata tambahan.
- Seluruh encoding base64 menggunakan **Base64URL tanpa padding** (`RFC 4648 §5`, alfabet `-` dan `_`, tanpa `=`).

### 2.2 Spesifikasi Kriptografi Lintas Bahasa (Rust, WebCrypto, Kotlin)

| Parameter | Spesifikasi | Dukungan Native |
|---|---|---|
| **KDF** | `PBKDF2-HMAC-SHA256`, **210.000 iterasi**, output **32 byte (256-bit)** | Rust (`pbkdf2` + `sha2` + `hmac`), Browser (`crypto.subtle`), Android API 26+ (`SecretKeyFactory` `PBKDF2WithHmacSHA256`) |
| **Salt** | `16 byte` acak CSPRNG per ekspor | `rand`/`getrandom`, `crypto.getRandomValues`, `SecureRandom` |
| **Cipher** | **AES-256-GCM** | Rust (`aes-gcm`), Browser (`AES-GCM`), Android (`AES/GCM/NoPadding`) |
| **Nonce / IV** | `12 byte` acak CSPRNG per ekspor | Standar 96-bit GCM IV |
| **Auth Tag** | `16 byte` (128-bit) menempel di akhir ciphertext (`ciphertext \|\| tag`) | Sama persis antara `aes-gcm`, WebCrypto, dan `AES/GCM/NoPadding` |
| **AAD** | Byte ASCII tetap `"lontar-sync-v1"` | Mengikat ciphertext eksklusif ke ekosistem Lontar |
| **PIN / Passphrase** | Wajib diisi minimal **4 karakter** UTF-8 | Dimasukkan pengguna saat ekspor dan impor |

Jika PIN salah, AAD tidak cocok, atau string diubah, dekripsi gagal dengan pesan terstandar: *"PIN salah atau format paket Lontar tidak valid."*

### 2.3 Skema Payload JSON (Setelah Dekripsi)

```json
{
  "v": 1,
  "exported_at": "2026-12-02T01:30:00Z",
  "source": "cli",
  "default_provider": "groq",
  "providers": {
    "groq": { "api_key": "...", "model": "llama-3.3-70b-versatile", "base_url": null },
    "gemini": { "api_key": "...", "model": "gemini-3.5-flash-lite", "base_url": null },
    "openrouter": { "api_key": "...", "model": "meta-llama/llama-3.3-70b-instruct:free", "base_url": null },
    "deepseek": { "api_key": "...", "model": "deepseek-flash", "base_url": null },
    "github": { "api_key": "...", "model": "gpt-4o-mini", "base_url": null },
    "sambanova": { "api_key": "...", "model": "Meta-Llama-3.3-70B-Instruct", "base_url": null },
    "mistral": { "api_key": "...", "model": "mistral-nemo", "base_url": null },
    "openai": { "api_key": "...", "model": "gpt-4o-mini", "base_url": null },
    "anthropic": { "api_key": "...", "model": "claude-3-5-sonnet-20241022", "base_url": null },
    "ollama": { "api_key": null, "model": "llama3.2", "base_url": "http://localhost:11434/v1" }
  },
  "custom_providers": {
    "huggingface": {
      "name": "huggingface",
      "base_url": "https://router.huggingface.co/v1",
      "api_key": "...",
      "model": "Qwen/Qwen3-4B"
    }
  },
  "exa_api_key": null,
  "recent_models": [
    { "provider_id": "groq", "model_id": "llama-3.3-70b-versatile" }
  ],
  "synced_models": {
    "groq": ["llama-3.3-70b-versatile"]
  },
  "hidden_models": []
}
```

### 2.4 Aturan Ekspor & Merge saat Impor
1. **Hanya ekspor provider yang dikonfigurasi/kustom (`Export Filtering`):** Provider bawaan yang belum diisi `api_key` (atau belum diubah URL-nya dari default) tidak ikut mengisi `model`/`base_url` pada payload ekspor (nilainya `null`/dihilangkan). Tujuannya agar paket dari satu perangkat tidak menimpa pilihan model kustom di perangkat penerima.
2. **Isolasi Env Var di CLI:** `lontar config export` dan `lontar config import` membaca/menulis hanya berkas tersimpan `config.toml` (tanpa menggabungkan env var shell seperti `GROQ_API_KEY`) agar kredensial environment shell tidak ikut bocor atau tersimpan permanen plaintext ke `config.toml`.
3. **Normalisasi Ollama URL:** Default URL Ollama diseragamkan menjadi `http://localhost:11434/v1` pada CLI dan Web saat impor/ekspor.
4. Field kunci (`api_key`, `base_url`, `model`, `exa_api_key`) yang bernilai `null` atau string kosong di paket impor **tidak** menimpa kunci yang sudah tersimpan di perangkat penerima (kecuali pengguna memilih mode *Replace All* secara eksplisit).
5. `custom_providers` digabung berdasarkan `id` (entri impor memenangkan konflik `id`).
6. `default_provider` mengikuti nilai dari paket impor selama provider tersebut aktif/terisi di hasil gabungan.
7. `recent_models` dan `synced_models` digabung tanpa duplikasi, urutan `recent_models` dari impor ditempatkan paling atas.
8. Parser pada ketiga klien wajib mengabaikan key JSON baru yang belum dikenal demi kompatibilitas ke depan.

---

## 3. Rancangan Per Klien & Urutan Pengerjaan

### Urutan Pengerjaan Disepakati
1. **Fase 1:** Implementasi modul kripto `sync_bundle` + CLI & TUI export/import di **`crootagent`**.
2. **Fase 2:** Upgrade **`lontar/` Web App** (pure direct-browser, multi-provider lengkap + recent models + lampiran file + export/import `lontar1.`).
3. **Fase 3:** Upgrade **`crootagent-mobile/` Android Kotlin** (import-only key bundle onboarding, encrypted local storage, routing seluruh provider + custom URL).

---

### 3.1 Fase 1 — `crootagent` (Rust CLI & TUI)
- **Modul baru:** `src/sync.rs` (encode/decode `lontar1.`, serialisasi/deserialisasi `SyncPayloadV1`, validasi PIN `>= 4` karakter, dan `apply_sync_payload(&mut Config, SyncPayloadV1, ReplaceMode)`).
- **Antarmuka CLI (`src/cli.rs`, `src/commands/config.rs`):**
  - `lontar config export [--out <path.lontar>] [--pin <pin>]` (jika `--pin` tidak diberikan, prompt interaktif menyembunyikan input).
  - `lontar config import <string-or-file> [--pin <pin>] [--replace]` (otomatis mendeteksi apakah argumen berupa awalan `lontar1.` atau path berkas `.lontar`, lalu menyimpan atomik via `Config::save()` beserta `.bak`).
- **Antarmuka TUI (`src/tui/`):**
  - Perintah slash `/export-keys` dan `/import-keys` (atau akses dari dialog model/provider) untuk membuat teks `lontar1.` + menyalin ke clipboard atau mengekspor berkas `.lontar`.
- **Verifikasi Lintas Bahasa:** Menyertakan test vektor PBKDF2 + AES-GCM tetap di `tests/test_sync.rs` yang juga bisa diuji identik di Web & Android.

### 3.2 Fase 2 — `lontar/` (Web App Pure Direct-Browser)
- **Stack Web:** Tetap berbasis **CrootJS v0.0.28** (`api.min.js`, `storage.min.js`, `toast.min.js`) atau struktur ES module yang kompatibel dengan GitHub Pages tanpa proxy server.
- **Penyimpanan Kunci Lokal:** Tetap langsung terbaca di browser `localStorage` (dengan migrasi otomatis dari skema lama `lontar_config` ke skema v2 multi-provider tanpa memaksa user memasukkan PIN di setiap sesi tab). PIN khusus digunakan saat **Ekspor** dan **Impor** paket `lontar1.`.
- **Dukungan Provider Direct-Browser:**
  - **Aktif langsung di browser:** Gemini (`x-goog-api-key` header, tanpa kunci di query URL), Groq, OpenRouter, Hugging Face Router, OpenAI, Anthropic (menyertakan header resmi `anthropic-dangerous-direct-browser-access: "true"`), serta endpoint `/custom` yang mengizinkan CORS.
  - **Diblokir CORS / Lokal-only (`DeepSeek`, Ollama `localhost` dari HTTPS, atau endpoint ketat lain):** Tetap disimpan di data sinkronisasi agar saat web diekspor ke CLI/Android konfigurasinya tetap utuh, namun pada pemilih model Web ditandai jelas sebagai *"Khusus CLI / Android (diblokir CORS browser)"* disertai pesan terarah bila gagal CORS.
- **Upload File & Dialog Konfirmasi Token:**
  - Mendukung unggah berkas **teks/kode** (`FileReader`), **PDF** (ekstraksi teks di browser lewat CDN `pdfjs-dist`), serta **gambar** (encoding base64 sesuai format masing-masing provider: Gemini `inlineData`, OpenAI/OpenRouter `image_url`, Anthropic `image` block).
  - Setiap lampiran menampilkan estimasi jumlah karakter dan perkiraan token (`~chars / 4`). Jika total lampiran melebihi ambang peringatan (**16.000 karakter / ~4.000 token**) sebelum pesan dikirim, Web menampilkan **dialog konfirmasi** agar user bisa menyetujui pengiriman atau menghapus sebagian lampiran terlebih dahulu.
- **UI Pengaturan & Sinkronisasi:**
  - Pengguna Web bisa mengatur API key manual, mengekspor ke teks `lontar1.` (salin) atau mengunduh berkas `lontar-keys.lontar` dengan PIN, serta mengimpor hasil ekspor dari CLI.

### 3.3 Fase 3 — `crootagent-mobile/` (Android Kotlin Native)
- **Basis kode yang dilanjutkan:** Project MVVM Kotlin (`com.crootagent.mobile`, `compileSdk 34`, `minSdk 26`, Retrofit + OkHttp + Coroutines).
- **Aturan Akses Kunci & Onboarding Ketat (Sesuai Spesifikasi):**
  - **Tidak ada** form input API key atau URL manual per provider di UI Android, serta menghapus mode simulasi ReAct fallback maupun 4 tombol perintah shell palsu (`git status`, `cargo test`, dll.) di `AgentRepository` & `MainActivity`.
  - Saat startup, legacy `SharedPreferences("crootagent_prefs")` plaintext lama dihapus. Selama belum ada paket `lontar1.` yang diimpor, area chat dikunci dan langsung menampilkan alur **Impor Paket Lontar** (tempel teks `lontar1....` atau pilih berkas `.lontar` via `OpenDocument`, lalu masukkan PIN).
  - Halaman Pengaturan Android setelah impor hanya memuat: switcher **Provider / Model / Recent Models**, tombol **Impor Ulang Paket Lontar**, dan **Hapus Kredensial Lokal**. Pintasan UI diganti menjadi preset prompt praktis & pemilihan model cepat.
- **Penyimpanan & Keamanan Jaringan:**
  - Kunci dan endpoint terimpor disimpan terenkripsi lokal (`androidx.security:security-crypto` `EncryptedSharedPreferences`).
  - Interceptor `HttpLoggingInterceptor.Level.BODY` dihapus/diganti agar `Authorization`, `x-api-key`, dan `x-goog-api-key` tidak pernah tercetak ke Logcat.
  - **Routing Multi-Provider Android:** Karena Android tidak dibatasi CORS browser, seluruh provider dari payload (`gemini` via header `x-goog-api-key`, `groq`, `openrouter`, `deepseek`, `github`, `sambanova`, `mistral`, `openai`, `anthropic`, serta semua `custom_providers`) dipanggil langsung melalui `OkHttp` + `Retrofit` dinamis.

---

## 4. Strategi Pengujian Lintas Ekosistem

1. **Test Vektor Enkripsi Bersama:** Vektor uji tetap (`pin`, `salt`, `iv`, `plaintext JSON` -> exact `lontar1....` output) diuji lulus oleh Rust `cargo test`, test unit JS WebCrypto, dan `./gradlew test` di Android sehingga dijamin saling terbaca 3 arah (`CLI <-> Web -> Android` dan `CLI <-> Web`).
2. **Audit Keamanan:** Tidak ada kunci API di query URL (`?key=`), tidak ada logging header kredensial di Android, validasi ukuran maksimum paket impor sebelum dekripsi agar aman terhadap input korup.
3. **Verifikasi Build Per Repo:**
   - CLI: `cargo test` & `cargo build --release`
   - Web: tes unit parser/crypto & verifikasi headless browser
   - Android: `./gradlew test` & `./gradlew assembleDebug`
