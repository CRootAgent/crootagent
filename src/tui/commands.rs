use super::state::TuiApp;

pub struct PaletteItem {
    pub group: &'static str,
    pub name: &'static str,
    pub shortcut: &'static str,
    pub action: &'static str,
}

pub const PALETTE_ITEMS: &[PaletteItem] = &[
    PaletteItem { group: "Suggested", name: "New session", shortcut: "ctrl+n", action: "new_session" },
    PaletteItem { group: "Suggested", name: "Switch model", shortcut: "ctrl+x m", action: "model_ui" },
    PaletteItem { group: "Suggested", name: "Switch session", shortcut: "ctrl+x l", action: "session_ui" },
    PaletteItem { group: "Suggested", name: "Local Permissions", shortcut: "ctrl+o", action: "permissions_ui" },
    PaletteItem { group: "Suggested", name: "Endpoints & Token Usage", shortcut: "ctrl+u", action: "usage_ui" },
    PaletteItem { group: "Suggested", name: "Switch mode (Build/Plan/Study)", shortcut: "tab", action: "mode" },
    PaletteItem { group: "AI Providers", name: "Tutorial: Cara dapat API Key Gratis", shortcut: "/guide", action: "guide" },
    PaletteItem { group: "AI Providers", name: "Tambah Custom Provider API", shortcut: "/custom", action: "custom_provider" },
    PaletteItem { group: "AI Providers", name: "Ekspor Paket Kunci & QR Code (Web/Android)", shortcut: "/qr", action: "export_keys_hint" },
    PaletteItem { group: "AI Providers", name: "Auto-detect Model dari API", shortcut: "/models fetch", action: "fetch_models" },
    PaletteItem { group: "Skills & Web", name: "Kelola Skills (Auto/Manual & Install)", shortcut: "/skills", action: "skills_list" },
    PaletteItem { group: "Skills & Web", name: "MCP Servers status & tools", shortcut: "/mcp", action: "mcp_sync" },
    PaletteItem { group: "NotebookLM", name: "Ingest document", shortcut: "/context add", action: "context_add" },
    PaletteItem { group: "Media & Dokumen", name: "Unggah / lampirkan berkas (dokumen, foto, video, audio)", shortcut: "/attach", action: "unified_attach" },
    PaletteItem { group: "Media & Dokumen", name: "Tempel screenshot dari clipboard", shortcut: "ctrl+v", action: "paste_image" },
    PaletteItem { group: "Suggested", name: "Pin / lepas pin sesi aktif", shortcut: "/pin", action: "pin_session" },
    PaletteItem { group: "Suggested", name: "Ekspor sesi aktif ke Markdown", shortcut: "/export", action: "export_session" },
    PaletteItem { group: "NotebookLM", name: "Compact context window", shortcut: "/compact", action: "compact_ctx" },
    PaletteItem { group: "NotebookLM", name: "Inspect sources & tasks", shortcut: "ctrl+t", action: "sources" },
    PaletteItem { group: "Media & Video", name: "Media Inspector & Preview", shortcut: "ctrl+g", action: "media_ui" },
    PaletteItem { group: "Media & Video", name: "Attach image/audio/video", shortcut: "/media attach", action: "media_attach" },
    PaletteItem { group: "NotebookLM", name: "Generate Study Guide", shortcut: "/study-guide", action: "study_guide" },
    PaletteItem { group: "NotebookLM", name: "Generate PRD", shortcut: "/prd", action: "prd" },
    PaletteItem { group: "NotebookLM", name: "Generate Tasklist", shortcut: "/tasklist", action: "tasklist" },
    PaletteItem { group: "System", name: "Pengaturan Lontar (Reasoning, Temp, Failover)", shortcut: "/settings", action: "settings_ui" },
    PaletteItem { group: "System", name: "Language (Bahasa / UI)", shortcut: "/language", action: "language_ui" },
    PaletteItem { group: "System", name: "Retry / regenerate last response", shortcut: "/retry", action: "retry_last" },
    PaletteItem { group: "System", name: "Edit last user prompt", shortcut: "/edit", action: "edit_last" },
    PaletteItem { group: "System", name: "Undo last AI file edit", shortcut: "/undo", action: "undo_file" },
    PaletteItem { group: "System", name: "Run unit tests (cargo test)", shortcut: "/test", action: "run_tests" },
    PaletteItem { group: "System", name: "Git diff status", shortcut: "/diff", action: "diff" },
    PaletteItem { group: "System", name: "Clear conversation", shortcut: "ctrl+l", action: "clear" },
    PaletteItem { group: "System", name: "Exit Lontar", shortcut: "ctrl+c", action: "exit" },
];

#[derive(Clone, Debug)]
pub struct SlashCommandDef {
    pub name: &'static str,
    pub description: &'static str,
    pub example: &'static str,
}

pub const SLASH_COMMANDS: &[SlashCommandDef] = &[
    SlashCommandDef {
        name: "/permissions",
        description: "Atur izin eksekusi lokal (Request Review / Default / Auto / Turbo)",
        example: "/permissions [mode]",
    },
    SlashCommandDef {
        name: "/usage",
        description: "Lihat endpoint aktif, status model tersedia/habis & token usage",
        example: "/usage",
    },
    SlashCommandDef {
        name: "/skill",
        description: "Install (/skill install <url>), atur mode Auto/Manual, atau jalankan skill",
        example: "/skill [install|mode|list|<nama>]",
    },
    SlashCommandDef {
        name: "/skills",
        description: "Buka panel interaktif kelola Skill (toggle Auto/Manual & hapus)",
        example: "/skills",
    },
    SlashCommandDef {
        name: "/retry",
        description: "Ulangi prompt terakhir atau buat ulang jawaban AI terakhir",
        example: "/retry",
    },
    SlashCommandDef {
        name: "/regenerate",
        description: "Buat ulang jawaban AI terakhir pada sesi aktif",
        example: "/regenerate",
    },
    SlashCommandDef {
        name: "/edit",
        description: "Muat kembali prompt user terakhir ke kotak input untuk diedit",
        example: "/edit",
    },
    SlashCommandDef {
        name: "/queue",
        description: "Lihat, edit (/queue edit [no] [teks]), atau hapus prompt dalam antrean",
        example: "/queue [edit|del|clear]",
    },
    SlashCommandDef {
        name: "/pin",
        description: "Pin atau lepas pin sesi aktif agar selalu tampil di paling atas",
        example: "/pin",
    },
    SlashCommandDef {
        name: "/rename",
        description: "Ubah judul sesi aktif",
        example: "/rename <judul_baru>",
    },
    SlashCommandDef {
        name: "/export",
        description: "Ekspor riwayat percakapan sesi aktif ke berkas Markdown (.md)",
        example: "/export [path.md]",
    },
    SlashCommandDef {
        name: "/paste-image",
        description: "Tempel screenshot gambar dari clipboard OS sebagai lampiran (Ctrl+V)",
        example: "/paste-image",
    },
    SlashCommandDef {
        name: "/attach",
        description: "Unggah/lampirkan file (PDF, DOCX, kode, foto, video, audio)",
        example: "/attach <path_file> [pertanyaan]",
    },
    SlashCommandDef {
        name: "/context add",
        description: "Ingest file dokumen (PDF/MD/code) ke context NotebookLM",
        example: "/context add <path_file> [pertanyaan]",
    },
    SlashCommandDef {
        name: "/context list",
        description: "Lihat daftar dokumen yang aktif di sesi ini",
        example: "/context list",
    },
    SlashCommandDef {
        name: "/context remove",
        description: "Hapus satu dokumen dari konteks sesi ini",
        example: "/context remove <nama_file/id>",
    },
    SlashCommandDef {
        name: "/test",
        description: "Jalankan cargo test & simpan log hasil ke SQLite",
        example: "/test",
    },
    SlashCommandDef {
        name: "/media attach",
        description: "Lampirkan gambar, audio, atau video ke prompt aktif",
        example: "/media attach <path_file>",
    },
    SlashCommandDef {
        name: "/media preview",
        description: "Buka Media Inspector & preview thumbnail half-block (Ctrl+G)",
        example: "/media preview [path]",
    },
    SlashCommandDef {
        name: "/media list",
        description: "Lihat daftar lampiran media & aset sesi aktif",
        example: "/media list",
    },
    SlashCommandDef {
        name: "/media clear",
        description: "Bersihkan seluruh lampiran media yang tertunda di prompt",
        example: "/media clear",
    },
    SlashCommandDef {
        name: "/media frames",
        description: "Ekstrak keyframe PNG dari file video via ffmpeg",
        example: "/media frames <video.mp4> [jumlah]",
    },
    SlashCommandDef {
        name: "/media audio",
        description: "Ekstrak track audio (MP3) dari file video via ffmpeg",
        example: "/media audio <video.mp4>",
    },
    SlashCommandDef {
        name: "/media generate",
        description: "Generate gambar (Imagen/DALL-E), video (Veo), atau audio TTS",
        example: "/media generate <image|video|audio> <prompt>",
    },
    SlashCommandDef {
        name: "/model",
        description: "Ganti model atau provider aktif (e.g. /model deepseek-flash)",
        example: "/model <nama_model/provider>",
    },
    SlashCommandDef {
        name: "/model remove",
        description: "Hapus model AI tertentu dari daftar / recent",
        example: "/model remove <provider> <model>",
    },
    SlashCommandDef {
        name: "/models fetch",
        description: "Sinkronkan daftar model aktif (tambah baru & hapus usang) dari API",
        example: "/models fetch [provider]",
    },
    SlashCommandDef {
        name: "/custom",
        description: "Sambungkan provider preset/custom (huggingface, bytez, deepseek, dll)",
        example: "/custom huggingface <api_key>  |  /guide url",
    },
    SlashCommandDef {
        name: "/disconnect",
        description: "Hapus koneksi API & kredensial provider (built-in / custom)",
        example: "/disconnect <provider>",
    },
    SlashCommandDef {
        name: "/guide",
        description: "Tutorial dan panduan dapat API key gratis",
        example: "/guide [provider]",
    },
    SlashCommandDef {
        name: "/copy",
        description: "Salin jawaban terakhir atau ketik `/copy all` untuk salin semua",
        example: "/copy [all]",
    },
    SlashCommandDef {
        name: "/study-guide",
        description: "Generate Study Guide terstruktur dari dokumen grounded",
        example: "/study-guide [topik]",
    },
    SlashCommandDef {
        name: "/prd",
        description: "Generate Product Requirement Document (PRD.md)",
        example: "/prd [fitur]",
    },
    SlashCommandDef {
        name: "/tasklist",
        description: "Generate checklist roadmap tugas (TASKLIST.md)",
        example: "/tasklist [roadmap]",
    },
    SlashCommandDef {
        name: "/diff",
        description: "Tampilkan Git diff visual perubahan kode",
        example: "/diff",
    },
    SlashCommandDef {
        name: "/session",
        description: "Kelola & beralih sesi percakapan",
        example: "/session",
    },
    SlashCommandDef {
        name: "/config set",
        description: "Ubah pengaturan konfigurasi Lontar",
        example: "/config set <key> <val>",
    },
    SlashCommandDef {
        name: "/language",
        description: "Pilih bahasa antarmuka & respons AI (Indonesia, English, 中文, dll)",
        example: "/language [id|en|ja|zh|...]",
    },
    SlashCommandDef {
        name: "/settings",
        description: "Buka pengaturan reasoning, temperature, orchestrator, failover, & bahasa",
        example: "/settings",
    },
    SlashCommandDef {
        name: "/compact",
        description: "Ringkas riwayat percakapan panjang agar hemat token & bebas overflow",
        example: "/compact",
    },
    SlashCommandDef {
        name: "/failover",
        description: "Aktifkan atau matikan auto-failover ke provider cadangan (on/off)",
        example: "/failover [on|off]",
    },
    SlashCommandDef {
        name: "/undo",
        description: "Kembalikan file terakhir sebelum diubah AI (/undo tanpa wajib Git)",
        example: "/undo",
    },
    SlashCommandDef {
        name: "/mcp",
        description: "Cek koneksi & sinkronkan tool server MCP stdio dari config.toml",
        example: "/mcp",
    },
    SlashCommandDef {
        name: "/qr",
        description: "Tampilkan QR Code ringkas (lontar1z.) untuk dipindai Lontar Android",
        example: "/qr <pin_min_4> [active]",
    },
    SlashCommandDef {
        name: "/export-keys",
        description: "Ekspor API key & custom URL ke paket lontar1., QR code, atau file .lontar ber-PIN",
        example: "/export-keys <pin> [keys.lontar]",
    },
    SlashCommandDef {
        name: "/import-keys",
        description: "Impor API key & endpoint dari teks lontar1. atau berkas .lontar",
        example: "/import-keys <teks_atau_file> <pin> [--replace]",
    },
    SlashCommandDef {
        name: "/clear",
        description: "Bersihkan layar percakapan saat ini",
        example: "/clear",
    },
    SlashCommandDef {
        name: "/help",
        description: "Bantuan dan daftar shortcut perintah",
        example: "/help",
    },
    SlashCommandDef {
        name: "/exit",
        description: "Keluar dari Lontar CLI",
        example: "/exit",
    },
];


impl TuiApp {
    pub fn get_filtered_palette(&self) -> Vec<&'static PaletteItem> {
        let q = self.command_search.to_lowercase();
        if q.is_empty() {
            PALETTE_ITEMS.iter().collect()
        } else {
            PALETTE_ITEMS
                .iter()
                .filter(|item| {
                    item.name.to_lowercase().contains(&q)
                        || item.shortcut.to_lowercase().contains(&q)
                        || item.group.to_lowercase().contains(&q)
                })
                .collect()
        }
    }

    pub fn get_matching_slash_commands(&self) -> Vec<&'static SlashCommandDef> {
        let input_trimmed = self.input.trim_start();
        if !input_trimmed.starts_with('/') {
            return Vec::new();
        }

        let query = input_trimmed.to_lowercase();
        let query_tokens: Vec<&str> = query.split_whitespace().collect();

        let matches: Vec<&'static SlashCommandDef> = SLASH_COMMANDS
            .iter()
            .filter(|cmd| {
                let cmd_lower = cmd.name.to_lowercase();
                let cmd_tokens: Vec<&str> = cmd_lower.split_whitespace().collect();

                // If user typed more tokens than the command itself, they are typing arguments
                if query_tokens.len() > cmd_tokens.len() {
                    return false;
                }

                if query == "/" {
                    true
                } else if cmd_lower.starts_with(&query) {
                    true
                } else if query_tokens.len() <= cmd_tokens.len() {
                    query_tokens.iter().enumerate().all(|(i, qtok)| {
                        if i == query_tokens.len() - 1 {
                            cmd_tokens[i].starts_with(qtok)
                        } else {
                            cmd_tokens[i] == *qtok
                        }
                    })
                } else {
                    false
                }
            })
            .collect();

        matches
    }
}
