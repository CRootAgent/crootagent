# Lontar Phase 3 (Android Kotlin App) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Memperbarui aplikasi Android `crootagent-mobile` menjadi klien **Lontar Mobile** import-only: mendekripsi paket `lontar1.` dengan PIN ke `EncryptedSharedPreferences`, mengunci chat sebelum impor berhasil, menghapus simulasi ReAct/shell palsu, dan mengeksekusi langsung semua provider + endpoint kustom tanpa kendala CORS.

**Architecture:** Menambahkan modul murni JVM `SyncBundleCodec.kt` (PBKDF2WithHmacSHA256 `210.000` iterasi + AES/GCM/NoPadding + AAD `lontar-sync-v1`), penyimpanan terenkripsi `SecureConfigStore.kt`, ekstensi `LlmApiService.kt` (Gemini via header `x-goog-api-key`, Anthropic `/v1/messages`, OpenAI-compatible dinamis), dan merombak `MainActivity.kt` + XML menjadi antarmuka Lontar Mobile import-only.

**Tech Stack:** Kotlin 1.9, AndroidX AppCompat/ConstraintLayout, `androidx.security:security-crypto`, Retrofit 2, OkHttp 4, Gson, JUnit 4 + Kotlin Coroutines Test.

**Spec:** [2026-12-02-lontar-ecosystem-sync-design.md](../specs/2026-12-02-lontar-ecosystem-sync-design.md)

## Global Constraints
- Android **tidak boleh** menyediakan form input API key atau base URL manual.
- Sebelum ada konfigurasi terimpor di `SecureConfigStore`, ruang chat terkunci dan langsung mengarahkan pengguna ke layar/modal **Impor Paket Lontar** (tempel teks `lontar1.` atau pilih berkas `.lontar` + masukkan PIN).
- `SharedPreferences("crootagent_prefs")` plaintext lama wajib dibersihkan saat aplikasi dijalankan.
- Hapus simulasi ReAct fallback dan tombol cepat palsu (`git status`, `cargo test`, `crootagent models`, `session list`).
- API key Gemini wajib dikirim melalui header `x-goog-api-key`, bukan query URL `?key=`.
- Header sensitif (`Authorization`, `x-api-key`, `x-goog-api-key`) dilarang tercatat di Logcat (`HttpLoggingInterceptor` aman atau dinonaktifkan di body).
- Vektor deterministik `lontar1.` dari Rust Fase 1 wajib lulus dekripsi di JVM unit test Android.

## Review Focus
- Mengganti ke `PBKDF2WithHmacSHA256` di unit test JVM maupun Android API 26+ harus menangani kasus PIN salah (`AEADBadTagException`) menjadi pesan terstandar tanpa crash `MainActivity`.
- Menghapus seluruh kredensial via tombol "Hapus Kredensial Lokal" segera mengosongkan memory state di `AgentViewModel` dan kembali mengunci input chat hingga paket baru diimpor.
- Membuka endpoint custom URL yang diimpor dari CLI tanpa trailing slash (misal `https://router.huggingface.co/v1`) maupun dengan trailing slash (`.../v1/`) harus menghasilkan URL `.../v1/chat/completions` yang tepat tanpa double slash.
- Mengimpor file `.lontar` melalui `OpenDocument` SAF URI yang berisi whitespace/newline di awal atau akhir string harus di-trim bersih sebelum dekripsi.
- Memilih provider aktif dan mengganti model dari daftar **Recent Models** hasil impor harus bertahan setelah aplikasi ditutup dan dibuka ulang (`SecureConfigStore`).

---

### Task 1: Dependensi Security-Crypto & Model Sinkronisasi + Codec `SyncBundleCodec.kt`

**Files:**
- Modify: `crootagent-mobile/app/build.gradle.kts`
- Create: `crootagent-mobile/app/src/main/java/com/crootagent/mobile/data/model/SyncModels.kt`
- Create: `crootagent-mobile/app/src/main/java/com/crootagent/mobile/data/crypto/SyncBundleCodec.kt`
- Create: `crootagent-mobile/app/src/test/java/com/crootagent/mobile/SyncBundleCodecTest.kt`

**Interfaces:**
- Consumes: Golden token vector from Phase 1 Rust test
- Produces:
  - `data class SyncPayloadV1(...)`, `data class StoredLontarConfig(...)`
  - `object SyncBundleCodec { fun decrypt(bundle: String, pin: String): SyncPayloadV1; fun encrypt(payload: SyncPayloadV1, pin: String): String; fun toStoredConfig(payload: SyncPayloadV1): StoredLontarConfig }`

- [ ] **Step 1: Add `androidx.security:security-crypto:1.1.0-alpha06` to `app/build.gradle.kts`**

- [ ] **Step 2: Write the failing unit test (`SyncBundleCodecTest.kt`)**

Uji dekripsi golden token dari Rust Fase 1 (`"lontar2026"`), roundtrip encrypt/decrypt di JVM (`java.util.Base64` URL encoder tanpa padding), kegagalan PIN salah, whitespace/newline trim dari `.lontar`, serta validasi panjang payload.

- [ ] **Step 3: Run test to verify it fails**

Run: `./gradlew test --tests "com.crootagent.mobile.SyncBundleCodecTest"`
Expected: FAIL (`Unresolved reference: SyncBundleCodec`).

- [ ] **Step 4: Implement `SyncModels.kt` dan `SyncBundleCodec.kt`**

Pastikan memakai `java.util.Base64.getUrlDecoder()` / `getUrlEncoder().withoutPadding()` agar kompilasi dan test JVM jalan murni tanpa ketergantungan `android.util.Base64` mock, `SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256")`, `Cipher.getInstance("AES/GCM/NoPadding")`, `GCMParameterSpec(128, iv)`, serta `cipher.updateAAD("lontar-sync-v1".toByteArray(Charsets.UTF_8))`.

- [ ] **Step 5: Run test to verify it passes**

Run: `./gradlew test --tests "com.crootagent.mobile.SyncBundleCodecTest"`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add app/build.gradle.kts app/src/main/java/com/crootagent/mobile/data/model/SyncModels.kt app/src/main/java/com/crootagent/mobile/data/crypto/SyncBundleCodec.kt app/src/test/java/com/crootagent/mobile/SyncBundleCodecTest.kt
git commit -m "feat(sync): add AES-GCM lontar1 bundle decoder and models"
```

---

### Task 2: `SecureConfigStore.kt` & Penghapusan Prefs Plaintext Lama

**Files:**
- Create: `crootagent-mobile/app/src/main/java/com/crootagent/mobile/data/storage/SecureConfigStore.kt`
- Test: `crootagent-mobile/app/src/test/java/com/crootagent/mobile/SecureConfigStoreTest.kt`

**Interfaces:**
- Consumes: `StoredLontarConfig`
- Produces:
  - `interface ConfigStorage { fun load(): StoredLontarConfig?; fun save(config: StoredLontarConfig); fun clear() }`
  - `class SecureConfigStore(context: Context) : ConfigStorage`

- [ ] **Step 1: Write the failing test (`SecureConfigStoreTest.kt`)**

Gunakan `ConfigStorage` interface / memory double serta verifikasi kontrak pembersihan `crootagent_prefs` lama dan pemilihan provider aktif + model terbaru (`selectActiveProviderModel`).

- [ ] **Step 2: Run test to verify it fails**

Run: `./gradlew test --tests "com.crootagent.mobile.SecureConfigStoreTest"`
Expected: FAIL.

- [ ] **Step 3: Implement `SecureConfigStore.kt`**

Gunakan `EncryptedSharedPreferences` + `MasterKey` untuk menyimpan `StoredLontarConfig` terenkripsi JSON dan menghapus `"crootagent_prefs"` plaintext lama secara eksplisit di `wipeLegacyPlaintextPrefs()`.

- [ ] **Step 4: Run test to verify it passes**

Run: `./gradlew test --tests "com.crootagent.mobile.SecureConfigStoreTest"`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add app/src/main/java/com/crootagent/mobile/data/storage/SecureConfigStore.kt app/src/test/java/com/crootagent/mobile/SecureConfigStoreTest.kt
git commit -m "feat(security): store imported Lontar config in EncryptedSharedPreferences and wipe legacy prefs"
```

---

### Task 3: Perbaikan Keamanan Jaringan & Router Multi-Provider di `LlmApiService.kt` + `AgentRepository.kt`

**Files:**
- Modify: `crootagent-mobile/app/src/main/java/com/crootagent/mobile/data/api/LlmApiService.kt`
- Modify: `crootagent-mobile/app/src/main/java/com/crootagent/mobile/data/model/ApiSchemas.kt` (jika ada; cek nama file schema di `data/model/`)
- Modify: `crootagent-mobile/app/src/main/java/com/crootagent/mobile/data/repository/AgentRepository.kt`
- Modify: `crootagent-mobile/app/src/main/java/com/crootagent/mobile/ui/viewmodel/AgentViewModel.kt`
- Modify: `crootagent-mobile/app/src/test/java/com/crootagent/mobile/AgentViewModelTest.kt`

**Interfaces:**
- Produces:
  - `AgentRepository.execute(prompt, history, storedConfig)` (menghapus fallback ReAct palsu & shell mock)
  - `AgentViewModel`: state `isConfigured: LiveData<Boolean>`, `storedConfig: LiveData<StoredLontarConfig?>`, `importBundle(bundleText, pin)`, `selectProviderModel(providerId, modelId)`, `clearCredentials()`

- [ ] **Step 1: Read schema file(s) in `data/model/` and update `AgentViewModelTest.kt` with failing assertions**

Pastikan test baru menguji: `sendMessage` ditolak/mengembalikan status belum terkonfigurasi bila `storedConfig == null`, `importBundle` dengan vektor valid membuka chat state, `selectProviderModel` memperbarui `activeModel` & `recentModels`, dan `clearCredentials` mengunci kembali chat.

- [ ] **Step 2: Run test to verify it fails**

Run: `./gradlew test --tests "com.crootagent.mobile.AgentViewModelTest"`
Expected: FAIL.

- [ ] **Step 3: Update `LlmApiService.kt`, `AgentRepository.kt`, dan `AgentViewModel.kt`**

Pindahkan `apiKey` Gemini dari `@Query("key")` ke `@Header("x-goog-api-key")`, tambahkan endpoint `@POST` untuk Anthropic `/v1/messages`, normalkan builder URL OpenAI-compatible untuk seluruh provider (`groq`, `openrouter`, `deepseek`, `github`, `sambanova`, `mistral`, `openai`, `custom_providers`), dan atur `HttpLoggingInterceptor.redactHeader(...)` + matikan body logging.

- [ ] **Step 4: Run test to verify it passes**

Run: `./gradlew test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add app/src/main/java/com/crootagent/mobile/data/ app/src/main/java/com/crootagent/mobile/ui/ app/src/test/
git commit -m "feat(network): route all Lontar providers securely and enforce import-only config"
```

---

### Task 4: Rebrand & UI Import-Only Onboarding di `MainActivity.kt` + Layout XML

**Files:**
- Modify: `crootagent-mobile/app/src/main/java/com/crootagent/mobile/MainActivity.kt`
- Modify: `crootagent-mobile/app/src/main/res/layout/activity_main.xml`
- Modify: `crootagent-mobile/app/src/main/res/values/strings.xml`
- Create: `crootagent-mobile/app/src/main/res/layout/dialog_import_bundle.xml`
- Modify: `crootagent-mobile/app/src/main/AndroidManifest.xml` (cek label/tema bila perlu, pertahankan `usesCleartextTraffic` atau hapus jika Ollama lokal LAN tetap didukung — pertahankan sesuai manifest)

**Interfaces:**
- Consumes: `AgentViewModel`, `SecureConfigStore`, `ActivityResultContracts.OpenDocument`

- [ ] **Step 1: Update `strings.xml`, `activity_main.xml`, dan buat `dialog_import_bundle.xml`**

Ubah branding menjadi **Lontar Mobile**, hapus tombol `git status / cargo test / crootagent models / session list` dan ganti strip atas dengan pemilih **Model / Provider Aktif & Recent** + kartu/banner kunci saat belum ada konfigurasi. Pada `dialog_import_bundle.xml`, sediakan kolom paste `lontar1.`, tombol pilih file `.lontar`, input PIN (password masked), dan **tidak ada** input manual API key.

- [ ] **Step 2: Wire `MainActivity.kt` ke `SecureConfigStore` dan SAF `.lontar` picker**

Kunci tombol Kirim dan tampilkan dialog/tombol impor bila `!isConfigured`. Pastikan dialog model switcher memuat daftar `Recent Models` paling atas sesuai urutan CLI/Web.

- [ ] **Step 3: Verify unit test and APK Debug compilation**

Run: `./gradlew test assembleDebug`
Expected: PASS, menghasilkan `app/build/outputs/apk/debug/app-debug.apk`.

- [ ] **Step 4: Commit**

```bash
git add app/src/main/
git commit -m "feat(android): implement Lontar Mobile import-only onboarding UI"
```
