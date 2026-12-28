pub fn format_api_error(raw: &str) -> String {
    let lower = raw.to_lowercase();

    // Extract explicit provider prefix before scanning body text (so HTML error bodies
    // mentioning e.g. Google OAuth won't be misattributed to Gemini).
    let explicit_provider = if let Some(rest) = raw.strip_prefix("Provider ") {
        rest.split_whitespace()
            .next()
            .map(|p| p.trim_end_matches(':').to_string())
    } else if let Some(rest) = raw.strip_prefix("Error dari provider ") {
        rest.split_whitespace()
            .next()
            .map(|p| p.trim_end_matches(':').to_string())
    } else if let Some(rest) = raw.strip_prefix("koneksi timeout pada provider ") {
        rest.split_whitespace()
            .next()
            .map(|p| p.trim_end_matches(':').to_string())
    } else if let Some(rest) = raw.strip_prefix("Gagal memanggil API provider ") {
        rest.split_whitespace()
            .next()
            .map(|p| p.trim_end_matches(':').to_string())
    } else if let Some(rest) = raw.strip_prefix("Gagal membaca stream dari provider ") {
        rest.split_whitespace()
            .next()
            .map(|p| p.trim_end_matches(':').to_string())
    } else if let Some(rest) = raw.strip_prefix("Gagal memanggil endpoint /models provider ") {
        rest.split(':').next().map(|s| s.trim().to_string())
    } else if raw.starts_with("Error dari Google Gemini API") {
        Some("Gemini".to_string())
    } else if raw.starts_with("Error dari Anthropic") {
        Some("Anthropic".to_string())
    } else if let Some(after) = raw.strip_prefix("Gagal fetch model dari '") {
        after.split('\'').next().map(|s| s.trim().to_string())
    } else {
        None
    };

    let provider_prefix_owned = explicit_provider.unwrap_or_else(|| {
        if lower.contains("gemini") || lower.contains("google") {
            "Gemini".to_string()
        } else if lower.contains("groq") {
            "Groq".to_string()
        } else if lower.contains("deepseek") {
            "DeepSeek".to_string()
        } else if lower.contains("openrouter") {
            "OpenRouter".to_string()
        } else if lower.contains("sambanova") {
            "SambaNova".to_string()
        } else if lower.contains("mistral") {
            "Mistral".to_string()
        } else if lower.contains("github") {
            "GitHub Models".to_string()
        } else if lower.contains("anthropic") || lower.contains("claude") {
            "Anthropic".to_string()
        } else if lower.contains("openai") {
            "OpenAI".to_string()
        } else if lower.contains("ollama") {
            "Ollama".to_string()
        } else {
            "Provider".to_string()
        }
    });
    let provider_prefix = provider_prefix_owned.as_str();

    if lower.contains("halaman web html") {
        return format!(
            "✖ {}: Base URL mengarah ke halaman web HTML, bukan JSON API OpenAI-compatible (cek `/guide url`).",
            provider_prefix
        );
    }
    if lower.contains("tidak menyediakan endpoint listing `/models`") {
        return format!(
            "ℹ {}: Provider ini tidak menyediakan daftar `/models` otomatis, namun endpoint chat tetap siap dipakai langsung dengan `/model {} <model_id>`.",
            provider_prefix, provider_prefix
        );
    }

    // 1. Check for Unauthorized / Invalid Key
    if lower.contains("401")
        || lower.contains("unauthorized")
        || lower.contains("unauthenticated")
        || lower.contains("api_key_invalid")
        || lower.contains("invalid api key")
        || lower.contains("api key not valid")
        || lower.contains("invalid_api_key")
        || lower.contains("authentication failed")
    {
        return format!("✖ {}: API key tidak valid atau salah (HTTP 401)", provider_prefix);
    }

    // 2. Check for Quota / Rate Limit
    if lower.contains("429")
        || lower.contains("resource_exhausted")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("quota exceeded")
        || lower.contains("too many requests")
        || lower.contains("free usage limit reached")
    {
        return format!("✖ {}: Kuota habis atau batas rate limit tercapai (HTTP 429)", provider_prefix);
    }

    // 3. Check for Model Not Found / Deprecated
    if lower.contains("404")
        || lower.contains("not_found")
        || lower.contains("model not found")
        || lower.contains("model_not_found")
        || lower.contains("does not exist")
        || lower.contains("is not available")
    {
        return format!("✖ {}: Model tidak ditemukan / tidak tersedia di tier ini (HTTP 404)", provider_prefix);
    }

    // 4. Check for Forbidden / Region Block
    if lower.contains("403")
        || lower.contains("forbidden")
        || lower.contains("permission_denied")
        || lower.contains("country, region, or territory")
        || lower.contains("not supported in your country")
    {
        return format!("✖ {}: Wilayah/negara tidak didukung atau akses ditolak (HTTP 403)", provider_prefix);
    }

    // 5. Server Errors (500, 502, 503, 504)
    if lower.contains("500") || lower.contains("502") || lower.contains("503") || lower.contains("504") || lower.contains("overloaded") {
        return format!("✖ {}: Server sedang mengalami gangguan / overload (HTTP 5xx)", provider_prefix);
    }

    // 6. Network / DNS / Timeout (preserve concise real cause so user knows what actually timed out)
    if lower.contains("timeout")
        || lower.contains("timed out")
        || lower.contains("connection refused")
        || lower.contains("connection reset")
        || lower.contains("error sending request")
        || lower.contains("failed to lookup address")
    {
        let compact: String = raw
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(110)
            .collect();
        return format!(
            "✖ {}: Gagal terhubung ke jaringan provider (Timeout / Jaringan: {})",
            provider_prefix, compact
        );
    }

    // 7. Try parsing JSON error message if present: {"error": {"message": "..."}}
    if let Some(start) = raw.find('{') {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw[start..]) {
            if let Some(msg) = val.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()) {
                return format!("✖ {}: {}", provider_prefix, msg);
            }
        }
    }

    // Cleaned fallback message
    let first_line = raw.lines().next().unwrap_or(raw).trim();
    if first_line.len() > 80 {
        format!("✖ {}: {}...", provider_prefix, &first_line[..75])
    } else {
        format!("✖ {}: {}", provider_prefix, first_line)
    }
}


pub fn get_provider_guide(filter: Option<&str>) -> String {
    let f = filter.unwrap_or("").trim().to_lowercase();
    if f == "deepseek" {
        return r#"### Panduan DeepSeek API (Resmi V4)

1. Buka link: [platform.deepseek.com/api_keys](https://platform.deepseek.com/api_keys)
2. Login dan klik **Create API Key**, lalu salin key (`sk-...`).
3. Cara pasang di Lontar:
   - Tekan `ctrl+x m`, pilih **DeepSeek V4.1 Flash**, lalu paste key.
   - Atau jalankan `/custom deepseek sk-...` atau `/config set deepseek_api_key sk-...`.

**Model Resmi Aktif (V4):**
- `deepseek-flash` (DeepSeek-V4.1-Flash, cepat & default)
- `deepseek-v4-pro` (DeepSeek-V4-Pro, kemampuan coding tertinggi)
- `deepseek-reasoner` (DeepSeek-R1, penalaran mendalam)
- `deepseek-chat` (Legacy V3)

Ganti model instan: `/model deepseek-flash` atau `/model deepseek-v4-pro`"#.to_string();
    }

    if f == "gemini" || f == "google" {
        return r#"### Panduan Google Gemini (Gratis Free Tier)

1. Buka link: [aistudio.google.com/apikey](https://aistudio.google.com/apikey)
2. Login akun Google lalu klik **Create API Key**.
3. Salin API Key (format `AIzaSy...`).
4. Pasang di Lontar: `/config set gemini_api_key AIzaSy...` atau tekan `ctrl+x m`.

**Model Tier Gratis Aktif:**
- `gemini-3.5-flash-lite` (Free Tier, latensi sangat rendah)
- `gemini-3.5-flash` (Next-gen reasoning)
- `gemini-3.8-flash` (Advanced reasoning)
- `gemini-flash-latest` (Otomatis model flash terbaru)"#.to_string();
    }

    if f == "groq" {
        return r#"### Panduan Groq Cloud (Inference Cepat 300+ tok/s)

1. Buka link: [console.groq.com/keys](https://console.groq.com/keys)
2. Sign up / Login, lalu klik **Create API Key**.
3. Salin key (`gsk_...`) lalu jalankan `/config set groq_api_key gsk_...` atau `/custom groq gsk_...`.

**1 API Key berlaku untuk seluruh model Groq:**
- `llama-3.3-70b-versatile`
- `llama-3.1-8b-instant`"#.to_string();
    }

    if f == "openrouter" {
        return r#"### Panduan OpenRouter (Akses Model Gratis `:free`)

1. Buka link: [openrouter.ai/settings/keys](https://openrouter.ai/settings/keys)
2. Klik **Create Key** (tanpa kartu kredit).
3. Pasang di Lontar: `/config set openrouter_api_key sk-or-v1-...` atau `/custom openrouter sk-or-v1-...`.

**Model Gratis:**
- `nvidia/nemotron-3.5-lightning:free`
- `deepseek/deepseek-r1:free`
- `meta-llama/llama-3.3-70b-instruct:free`
- `google/gemma-4-26b-a4b-it:free`"#.to_string();
    }

    if f == "sambanova" || f == "samba" {
        return r#"### Panduan SambaNova Cloud

1. Buka link: [cloud.sambanova.ai/apis](https://cloud.sambanova.ai/apis)
2. Buat API key gratis, lalu pasang lewat `/custom sambanova <api_key>` atau `/config set sambanova_api_key <api_key>`.

**Model Aktif:**
- `Meta-Llama-3.3-70B-Instruct`
- `Qwen2.5-72B-Instruct`"#.to_string();
    }

    if f == "z.ai" || f == "zai" || f == "zhipu" {
        return r#"### Panduan Z.AI / Zhipu GLM

1. Buka link: [open.bigmodel.cn](https://open.bigmodel.cn) atau [z.ai](https://z.ai)
2. Dapatkan API Key lalu pasang: `/custom z.ai <api_key>`.

**Model Gratis:**
- `glm-4.5-flash` (Gratis tanpa biaya kuota)"#.to_string();
    }

    if f == "nvidia" || f == "nim" {
        return r#"### Panduan NVIDIA NIM (Free 1000 Credits)

1. Kunjungi: [build.nvidia.com](https://build.nvidia.com)
2. Generate API key (`nvapi-...`), lalu pasang via `/custom nvidia <api_key>`."#.to_string();
    }

    if f == "cerebras" {
        return r#"### Panduan Cerebras Cloud (1 Juta Token/Hari Gratis)

1. Buka link: [cloud.cerebras.ai](https://cloud.cerebras.ai)
2. Buat API key (`csk-...`), lalu sambungkan via `/custom cerebras <api_key>`."#.to_string();
    }

    if f == "huggingface" || f == "hf" {
        return r#"### Panduan Hugging Face Inference Providers

1. Buat Token di [huggingface.co/settings/tokens](https://huggingface.co/settings/tokens) (aktifkan izin **Make calls to Inference Providers**).
2. Cukup jalankan satu baris (Base URL sudah otomatis):
   `/custom huggingface hf_TOKEN_KAMU`
3. Base URL resmi: `https://router.huggingface.co/v1` (model contoh: `meta-llama/Llama-3.1-8B-Instruct`)."#.to_string();
    }

    if f == "bytez" {
        return r#"### Panduan Bytez API

1. Ambil key di [bytez.com/api/key](https://bytez.com/api/key) (itu halaman ambil key, **bukan** Base URL).
2. Cukup jalankan satu baris (Base URL sudah otomatis):
   `/custom bytez BYTEZ_KEY_KAMU`
3. Base URL OpenAI-compatible resmi: `https://api.bytez.com/models/v2/openai/v1` (model default preset: `Qwen/Qwen3-4B`)."#.to_string();
    }

    if f == "url" || f == "custom" || f == "baseurl" || f == "base_url" {
        return r#"### Cara Memakai `/custom` & Mencari Base URL Provider AI

**1. Gunakan Preset Otomatis (Tidak Perlu Cari URL):**
Ketik `/custom <preset> <api_key>`:
- `/custom huggingface <hf_token>` → `https://router.huggingface.co/v1`
- `/custom bytez <api_key>` → `https://api.bytez.com/models/v2/openai/v1`
- `/custom deepseek <api_key>` → `https://api.deepseek.com`
- `/custom groq <api_key>` → `https://api.groq.com/openai/v1`
- `/custom openrouter <api_key>` → `https://openrouter.ai/api/v1`
- `/custom gemini <api_key>` → `https://generativelanguage.googleapis.com`
- `/custom z.ai <api_key>` → `https://api.z.ai/api/paas/v4`
- `/custom cerebras <api_key>` → `https://api.cerebras.ai/v1`
- `/custom together <api_key>` → `https://api.together.xyz/v1`
- `/custom nvidia <api_key>` → `https://integrate.api.nvidia.com/v1`
- `/custom fireworks <api_key>` → `https://api.fireworks.ai/inference/v1`
- `/custom siliconflow <api_key>` → `https://api.siliconflow.com/v1`
- `/custom deepinfra <api_key>` → `https://api.deepinfra.com/v1/openai`
- `/custom hyperbolic <api_key>` → `https://api.hyperbolic.xyz/v1`
- `/custom moonshot <api_key>` → `https://api.moonshot.ai/v1`
- `/custom xai <api_key>` → `https://api.x.ai/v1`

**2. Jika Provider Baru Belum Ada di Preset (Cara Cari Base URL Sendiri):**
- **Jangan pakai link halaman dashboard API Key** (seperti `.../api/key` atau `.../settings/keys`).
- Buka halaman **Docs / Quickstart → OpenAI SDK / cURL** di situs provider tersebut.
- Salin nilai `base_url` / `baseURL` (biasanya berakhiran `/v1`, contoh `OpenAI(base_url="https://api.contoh.com/v1")`), lalu jalankan:
  `/custom <nama> <base_url> <api_key> [model]`
- Jika URL yang tersalin berakhiran `/chat/completions`, Lontar akan memotongnya otomatis. Setelah tersambung, jalankan `/models fetch <nama>` untuk menarik daftar model aktif."#.to_string();
    }

    r#"### Panduan Mendapatkan API Key AI Gratis

**Konsep Utama:** 1 API Key berlaku untuk **seluruh model** di provider tersebut (contoh: 1 key DeepSeek berlaku untuk `deepseek-chat` dan `deepseek-reasoner`). Klik langsung tautan biru di bawah untuk membuka halaman pendaftaran.

1. **DeepSeek Direct**
   - Link: [platform.deepseek.com/api_keys](https://platform.deepseek.com/api_keys)
   - Model: `deepseek-chat` (V3), `deepseek-reasoner` (R1)
   - Setup: `/custom deepseek <KEY>` atau tekan `ctrl+x m`
2. **Google Gemini (Google AI Studio)**
   - Link: [aistudio.google.com/apikey](https://aistudio.google.com/apikey)
   - Model: `gemini-3.5-flash-lite`, `gemini-3.5-flash`, `gemini-3.8-flash`
   - Setup: `/config set gemini_api_key <KEY>`
3. **Groq Cloud (300+ tok/s)**
   - Link: [console.groq.com/keys](https://console.groq.com/keys)
   - Model: `llama-3.3-70b-versatile`, `llama-3.1-8b-instant`
   - Setup: `/custom groq <KEY>` atau `/config set groq_api_key <KEY>`
4. **OpenRouter (Koleksi `:free`)**
   - Link: [openrouter.ai/settings/keys](https://openrouter.ai/settings/keys)
   - Model: `nvidia/nemotron-3.5-lightning:free`, `deepseek/deepseek-r1:free`
   - Setup: `/custom openrouter <KEY>`
5. **SambaNova Cloud**
   - Link: [cloud.sambanova.ai/apis](https://cloud.sambanova.ai/apis)
   - Model: `Meta-Llama-3.3-70B-Instruct`
   - Setup: `/custom sambanova <KEY>`
6. **Z.AI / Zhipu GLM**
   - Link: [open.bigmodel.cn](https://open.bigmodel.cn)
   - Setup: `/custom z.ai <KEY>`
7. **Katalog API Gratis Komunitas**
   - [github.com/mnfst/awesome-free-llm-apis](https://github.com/mnfst/awesome-free-llm-apis)
   - [github.com/OuterSpacee/free-ai-apis](https://github.com/OuterSpacee/free-ai-apis)

**Tips Cepat:**
- Bingung Base URL custom API? Ketik `/guide url` (HuggingFace, Bytez, Cerebras, dll cukup `/custom <nama> <api_key>`).
- Deteksi model aktif langsung dari API: `/models fetch`
- Ganti model aktif: `/config set <provider>_model <nama_model>`
- Buka menu pilih model visual: tekan `ctrl+x m`"#
        .to_string()
}
