use crate::config::{Config, SkillActivation};
use anyhow::{anyhow, Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct AgentSkill {
    pub name: String,
    pub description: String,
    pub source: &'static str,
    pub base_dir: Option<PathBuf>,
    pub instructions: String,
}

#[derive(Debug, Clone)]
pub struct SkillInstallOutcome {
    pub name: String,
    pub description: String,
    pub install_dir: PathBuf,
    pub mode: SkillActivation,
    pub has_scripts: bool,
}

pub fn builtin_skills() -> Vec<AgentSkill> {
    vec![
        AgentSkill {
            name: "web-examine".to_string(),
            description: "Riset web langsung (web_search + web_fetch) dan sintesis sitasi URL terverifikasi.".to_string(),
            source: "built-in",
            base_dir: None,
            instructions: "Saat pengguna meminta data terkini, dokumentasi API, rilis model baru, atau verifikasi URL:\n1. Gunakan `web_search` terlebih dahulu untuk menemukan sumber otoritatif.\n2. Buka halaman relevan memakai `web_fetch` dan ekstrak fakta nyata beserta sitasi URL.\n3. Jangan menebak konten halaman yang gagal dimuat.".to_string(),
        },
        AgentSkill {
            name: "code-architect".to_string(),
            description: "Investigasi kode sebelum modifikasi: find_files + grep_search + read_file lalu edit bedah.".to_string(),
            source: "built-in",
            base_dir: None,
            instructions: "Saat menganalisis atau mengubah codebase:\n1. Selalu temukan lokasi simbol lewat `find_files` dan `grep_search` sebelum membuka file.\n2. Baca konteks dengan `read_file` sebelum memanggil `edit_file` atau `write_file`.\n3. Verifikasi perubahan dengan menjalankan tes via `run_command`.".to_string(),
        },
        AgentSkill {
            name: "bug-investigator".to_string(),
            description: "Diagnosis bug berbasis bukti: reproduksi, telusuri akar masalah, patch minimal, verifikasi.".to_string(),
            source: "built-in",
            base_dir: None,
            instructions: "Saat memperbaiki bug:\n1. Baca stack trace atau log error yang ada terlebih dulu.\n2. Lacak pemanggil dan data flow dengan `grep_search` dan `read_file`.\n3. Perbaiki akar masalah secara bedah dan verifikasi dengan unit/integration test.".to_string(),
        },
        AgentSkill {
            name: "prd-synthesis".to_string(),
            description: "Susun PRD dan Tasklist teknis terstruktur dengan arsitektur, edge case, dan checklist verifikasi.".to_string(),
            source: "built-in",
            base_dir: None,
            instructions: "Saat menyusun PRD atau Tasklist:\n1. Periksa dokumen konteks atau workspace jika ada.\n2. Rinci masalah, kebutuhan fungsional & non-fungsional, model data, endpoint, edge case, dan checklist implementasi bertahap.".to_string(),
        },
        AgentSkill {
            name: "lontar-self".to_string(),
            description: "Panduan kapabilitas internal Lontar CLI (grounding @file, /skill, permissions, multi-provider).".to_string(),
            source: "built-in",
            base_dir: None,
            instructions: "Lontar CLI mendukung multi-provider LLM, @file grounding (PDF/Markdown/Code), web_search & web_fetch, manajemen sesi SQLite, mode Build/Plan/Study, dan 4 tingkat Local Permissions (Request Review, Default, Auto, Turbo).".to_string(),
        },
    ]
}

pub fn parse_skill_markdown(
    dir_name: &str,
    raw: &str,
    source: &'static str,
    base_dir: Option<PathBuf>,
) -> AgentSkill {
    let mut name = dir_name.to_string();
    let mut description = String::new();
    let mut body = raw.trim().to_string();

    if let Some(after_start) = raw.strip_prefix("---") {
        if let Some(end_idx) = after_start.find("\n---") {
            let frontmatter = &after_start[..end_idx];
            for line in frontmatter.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim();
                    let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
                    if key == "name" && !val.is_empty() {
                        name = val.to_string();
                    } else if key == "description" && !val.is_empty() {
                        description = val.to_string();
                    }
                }
            }
            body = after_start[end_idx + 4..].trim().to_string();
        }
    }

    if description.is_empty() {
        description = body
            .lines()
            .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .unwrap_or("Custom Lontar skill")
            .chars()
            .take(120)
            .collect();
    }

    AgentSkill {
        name,
        description,
        source,
        base_dir,
        instructions: body,
    }
}

pub fn load_skills_from_dir(dir: PathBuf, source: &'static str, out: &mut Vec<AgentSkill>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for p in paths {
        if p.is_dir() {
            let skill_file = p.join("SKILL.md");
            if skill_file.exists() {
                if let Ok(raw) = fs::read_to_string(&skill_file) {
                    let dir_name = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("custom-skill");
                    let parsed = parse_skill_markdown(dir_name, &raw, source, Some(p.clone()));
                    if let Some(existing) = out.iter_mut().find(|s| s.name.eq_ignore_ascii_case(&parsed.name)) {
                        *existing = parsed;
                    } else {
                        out.push(parsed);
                    }
                }
            }
        }
    }
}

pub fn load_all_skills() -> Vec<AgentSkill> {
    let mut skills = builtin_skills();
    load_skills_from_dir(Config::config_dir().join("skills"), "global", &mut skills);
    load_skills_from_dir(PathBuf::from(".lontar").join("skills"), "workspace", &mut skills);
    skills
}

pub fn find_skill(name: &str) -> Option<AgentSkill> {
    let target = name.trim().trim_start_matches('/').to_lowercase();
    if target.is_empty() {
        return None;
    }
    load_all_skills()
        .into_iter()
        .find(|s| s.name.to_lowercase() == target)
}

pub fn build_skill_prompt_payload(skill: &AgentSkill, user_task: &str) -> String {
    let dir_line = skill
        .base_dir
        .as_ref()
        .map(|p| {
            format!(
                "Skill Directory: {}\n(Catatan: Jika instruksi SKILL.md merujuk path relatif seperti `scripts/...` atau `data/...`, jalankan dari atau rujuk langsung ke direktori skill di atas.)\n\n",
                p.display()
            )
        })
        .unwrap_or_default();

    format!(
        "[SKILL AKTIF: {}]\n{}{}\n\nTugas Pengguna:\n{}",
        skill.name, dir_line, skill.instructions, user_task
    )
}

fn tokenize_keywords(text: &str) -> HashSet<String> {
    const STOPWORDS: &[&str] = &[
        "the", "and", "for", "with", "when", "use", "this", "that", "from", "into", "your",
        "are", "you", "can", "will", "not", "all", "how", "what", "why", "dan", "untuk",
        "yang", "dengan", "dari", "pada", "saat", "jika", "bila", "atau", "ini", "itu",
        "buat", "buatkan", "tolong", "coba", "cari", "pakai", "gunakan", "skill", "mode",
        "agent", "file", "code", "pro", "max",
    ];
    let stop: HashSet<&str> = STOPWORDS.iter().copied().collect();

    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .flat_map(|tok| {
            let mut parts: Vec<String> = Vec::new();
            if tok.len() >= 3 && !stop.contains(tok) {
                parts.push(tok.to_string());
            }
            for sub in tok.split('-') {
                if sub.len() >= 3 && !stop.contains(sub) {
                    parts.push(sub.to_string());
                }
            }
            parts
        })
        .collect()
}

/// Find installed/configured Auto-mode skills relevant to a prompt.
pub fn matching_auto_skills(user_prompt: &str, config: &Config) -> Vec<AgentSkill> {
    let prompt_lower = user_prompt.to_lowercase();
    if prompt_lower.contains("[skill aktif:") {
        return Vec::new();
    }
    let prompt_tokens = tokenize_keywords(user_prompt);
    let mut matched = Vec::new();

    for skill in load_all_skills() {
        if config.get_skill_mode(&skill.name) != SkillActivation::Auto {
            continue;
        }
        let name_lower = skill.name.to_lowercase();
        let name_spaced = name_lower.replace('-', " ");
        let explicit_name = prompt_lower.contains(&name_lower) || prompt_lower.contains(&name_spaced);

        // Built-in skills already live in the core system prompt unless named directly
        if skill.source == "built-in" {
            if explicit_name {
                matched.push(skill);
            }
            continue;
        }

        if explicit_name {
            matched.push(skill);
            continue;
        }

        let skill_tokens = tokenize_keywords(&format!("{} {}", skill.name, skill.description));
        let overlap_count = prompt_tokens
            .iter()
            .filter(|tok| skill_tokens.contains(*tok))
            .count();

        if overlap_count >= 2
            || (prompt_tokens.len() <= 4 && overlap_count >= 1 && prompt_tokens.iter().any(|t| t.len() >= 4 && skill_tokens.contains(t)))
        {
            matched.push(skill);
        }
    }

    matched
}

fn should_skip_repo_entry(name: &str) -> bool {
    matches!(name, ".git" | "node_modules" | "target" | ".next" | "dist" | "build")
}

fn skill_path_priority(repo_root: &Path, skill_dir: &Path) -> u8 {
    let rel = skill_dir
        .strip_prefix(repo_root)
        .unwrap_or(skill_dir)
        .to_string_lossy()
        .replace('\\', "/");
    if rel.starts_with(".claude/skills") {
        0
    } else if rel.starts_with(".agents/skills") {
        1
    } else if rel.starts_with("skills/") {
        2
    } else if rel.is_empty() {
        3
    } else if rel.contains("assets/") {
        5
    } else {
        4
    }
}

fn collect_skill_dirs_recursive(
    repo_root: &Path,
    cur: &Path,
    depth: usize,
    found: &mut Vec<(PathBuf, u8)>,
) {
    if depth > 4 {
        return;
    }
    let skill_md = cur.join("SKILL.md");
    if skill_md.is_file() {
        found.push((cur.to_path_buf(), skill_path_priority(repo_root, cur)));
        return;
    }
    let Ok(entries) = fs::read_dir(cur) else {
        return;
    };
    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();
    for d in subdirs {
        let name = d.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if should_skip_repo_entry(name) && name != ".claude" && name != ".agents" {
            continue;
        }
        collect_skill_dirs_recursive(repo_root, &d, depth + 1, found);
    }
}

fn sanitize_skill_dir_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "custom-skill".to_string()
    } else {
        trimmed
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        if should_skip_repo_entry(&name_str) {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&file_name);
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn looks_like_git_source(source: &str) -> bool {
    let s = source.trim();
    s.starts_with("https://")
        || s.starts_with("http://")
        || s.starts_with("git@")
        || s.starts_with("ssh://")
        || s.ends_with(".git")
}

/// Discover skills inside a local directory (supporting root `SKILL.md`, `skills/*`, `.claude/skills/*`, `.agents/skills/*`)
/// and install them into `dest_skills_root` while persisting their `SkillActivation` mode in `config`.
pub fn install_skills_from_dir_into(
    source_root: &Path,
    dest_skills_root: &Path,
    mode: SkillActivation,
    config: &mut Config,
    persist_config: bool,
) -> Result<Vec<SkillInstallOutcome>> {
    if !source_root.exists() || !source_root.is_dir() {
        anyhow::bail!("Direktori sumber skill '{}' tidak ditemukan.", source_root.display());
    }

    let mut raw_candidates = Vec::new();
    collect_skill_dirs_recursive(source_root, source_root, 0, &mut raw_candidates);
    if raw_candidates.is_empty() {
        anyhow::bail!(
            "Tidak ditemukan berkas `SKILL.md` di '{}' (dicek di root, `skills/*/`, `.claude/skills/*/`, `.agents/skills/*/`).",
            source_root.display()
        );
    }

    // Sort by path priority so canonical `.claude/skills` / `skills/` wins over mirrored copies
    raw_candidates.sort_by_key(|(_, prio)| *prio);

    let fallback_repo_name = source_root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("custom-skill");

    let mut chosen_by_name: HashMap<String, (PathBuf, AgentSkill)> = HashMap::new();
    for (dir, _) in raw_candidates {
        let skill_md = dir.join("SKILL.md");
        let Ok(raw) = fs::read_to_string(&skill_md) else {
            continue;
        };
        let dir_name = if dir == source_root {
            fallback_repo_name
        } else {
            dir.file_name().and_then(|n| n.to_str()).unwrap_or(fallback_repo_name)
        };
        let parsed = parse_skill_markdown(dir_name, &raw, "global", None);
        let canon = sanitize_skill_dir_name(&parsed.name);
        chosen_by_name.entry(canon).or_insert((dir, parsed));
    }

    fs::create_dir_all(dest_skills_root)?;
    let mut outcomes = Vec::new();

    let mut sorted: Vec<_> = chosen_by_name.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    for (safe_dir_name, (src_dir, parsed)) in sorted {
        let dest_dir = dest_skills_root.join(&safe_dir_name);
        if dest_dir.exists() {
            let _ = fs::remove_dir_all(&dest_dir);
        }
        copy_dir_recursive(&src_dir, &dest_dir).with_context(|| {
            format!("Gagal menyalin aset skill '{}' ke '{}'", parsed.name, dest_dir.display())
        })?;

        config.set_skill_mode_in_memory(&parsed.name, mode);
        let has_scripts = dest_dir.join("scripts").exists();
        outcomes.push(SkillInstallOutcome {
            name: parsed.name,
            description: parsed.description,
            install_dir: dest_dir,
            mode,
            has_scripts,
        });
    }

    if persist_config {
        config.save()?;
    }

    Ok(outcomes)
}

/// Install third-party skill(s) from a Git URL or local path into Lontar's global or workspace skills folder.
pub fn install_skills_from_source(
    source: &str,
    workspace_local: bool,
    mode: SkillActivation,
    config: &mut Config,
) -> Result<Vec<SkillInstallOutcome>> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Sumber skill (Git URL atau path direktori lokal) wajib diisi.");
    }

    let dest_root = if workspace_local {
        PathBuf::from(".lontar").join("skills")
    } else {
        Config::config_dir().join("skills")
    };

    if looks_like_git_source(trimmed) {
        let temp_clone_dir = std::env::temp_dir().join(format!("lontar-skill-{}", Uuid::new_v4()));
        let output = Command::new("git")
            .args(["clone", "--depth", "1", trimmed])
            .arg(&temp_clone_dir)
            .output()
            .with_context(|| "Gagal menjalankan `git clone`. Pastikan `git` terpasang di PATH.")?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            let _ = fs::remove_dir_all(&temp_clone_dir);
            anyhow::bail!("`git clone` gagal untuk '{}': {}", trimmed, err.trim());
        }

        let res = install_skills_from_dir_into(&temp_clone_dir, &dest_root, mode, config, true);
        let _ = fs::remove_dir_all(&temp_clone_dir);
        res
    } else {
        let local_path = Path::new(trimmed);
        install_skills_from_dir_into(local_path, &dest_root, mode, config, true)
    }
}

pub fn remove_installed_skill(name: &str, config: &mut Config) -> Result<Vec<PathBuf>> {
    let target = name.trim().trim_start_matches('/').to_lowercase();
    if builtin_skills().iter().any(|b| b.name.eq_ignore_ascii_case(&target)) {
        anyhow::bail!("Skill '{}' adalah skill built-in Lontar dan tidak bisa dihapus.", name);
    }

    let mut removed_paths = Vec::new();
    for root in [Config::config_dir().join("skills"), PathBuf::from(".lontar").join("skills")] {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let dir_matches = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case(&target))
                .unwrap_or(false);
            let md_matches = p
                .join("SKILL.md")
                .exists()
                .then(|| fs::read_to_string(p.join("SKILL.md")).ok())
                .flatten()
                .map(|raw| {
                    parse_skill_markdown("", &raw, "global", None)
                        .name
                        .eq_ignore_ascii_case(&target)
                })
                .unwrap_or(false);

            if dir_matches || md_matches {
                fs::remove_dir_all(&p)?;
                removed_paths.push(p);
            }
        }
    }

    if removed_paths.is_empty() {
        anyhow::bail!("Skill terpasang '{}' tidak ditemukan di direktori skill global/workspace.", name);
    }

    config.skill_modes.remove(&target);
    let _ = config.save();
    Ok(removed_paths)
}
