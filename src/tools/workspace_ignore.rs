use std::fs;
use std::path::{Path, PathBuf};

/// Default directories always skipped during code navigation & search.
pub fn should_skip_builtin_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "target"
            | "node_modules"
            | ".next"
            | "dist"
            | "build"
            | ".venv"
            | "venv"
            | "__pycache__"
            | ".pytest_cache"
            | ".idea"
            | ".DS_Store"
    )
}

/// Wildcard glob matcher supporting `*`, `?`, and `**` segments without external regex deps.
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            while pi < p.len() && p[pi] == '*' {
                pi += 1;
            }
            star_pi = Some(pi);
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            star_ti += 1;
            ti = star_ti;
            pi = sp;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[derive(Debug, Clone)]
struct IgnoreRule {
    base_dir: PathBuf,
    pattern: String,
    negated: bool,
    dir_only: bool,
    anchored: bool,
}

/// Hierarchical `.gitignore` evaluator for workspace file discovery and grep.
#[derive(Debug, Clone, Default)]
pub struct GitignoreMatcher {
    rules: Vec<IgnoreRule>,
}

impl GitignoreMatcher {
    pub fn from_root(root: &Path) -> Self {
        let mut matcher = Self::default();
        let base = if root.is_dir() {
            root
        } else {
            root.parent().unwrap_or_else(|| Path::new("."))
        };
        // Walk ancestors up to the repo root (`.git`) so subdirectory searches still obey root `.gitignore`
        let mut chain: Vec<PathBuf> = Vec::new();
        let mut cur = base;
        loop {
            chain.push(cur.to_path_buf());
            if cur.join(".git").exists() {
                break;
            }
            match cur.parent() {
                Some(parent) if parent != cur && !parent.as_os_str().is_empty() && chain.len() < 12 => {
                    cur = parent;
                }
                _ => break,
            }
        }
        for dir in chain.into_iter().rev() {
            matcher.load_dir(&dir);
        }
        matcher
    }

    pub fn load_dir(&mut self, dir: &Path) {
        self.load_ignore_file(dir, ".gitignore");
        self.load_ignore_file(dir, ".lontarignore");
    }

    fn load_ignore_file(&mut self, dir: &Path, filename: &str) {
        let ignore_path = dir.join(filename);
        let Ok(content) = fs::read_to_string(&ignore_path) else {
            return;
        };
        for raw in content.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (negated, after_bang) = if let Some(rest) = trimmed.strip_prefix('!') {
                (true, rest.trim())
            } else {
                (false, trimmed)
            };
            if after_bang.is_empty() {
                continue;
            }
            let dir_only = after_bang.ends_with('/');
            let mut pat = after_bang.trim_end_matches('/').to_string();
            let anchored = pat.starts_with('/') || pat.contains('/');
            if let Some(stripped) = pat.strip_prefix('/') {
                pat = stripped.to_string();
            }
            if pat.is_empty() {
                continue;
            }
            self.rules.push(IgnoreRule {
                base_dir: dir.to_path_buf(),
                pattern: pat,
                negated,
                dir_only,
                anchored,
            });
        }
    }

    pub fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if should_skip_builtin_dir(file_name) {
            return true;
        }
        let mut ignored = false;
        for rule in &self.rules {
            if rule.dir_only && !is_dir {
                continue;
            }
            let Ok(rel) = path.strip_prefix(&rule.base_dir) else {
                continue;
            };
            let rel_norm = rel.to_string_lossy().replace('\\', "/");
            if rel_norm.is_empty() {
                continue;
            }
            let matched = if rule.anchored {
                let pat = rule.pattern.trim_start_matches("**/");
                glob_matches(pat, &rel_norm)
                    || (rule.pattern.starts_with("**/")
                        && rel_norm
                            .split('/')
                            .enumerate()
                            .any(|(idx, _)| {
                                let sub: String = rel_norm.split('/').skip(idx).collect::<Vec<_>>().join("/");
                                glob_matches(pat, &sub)
                            }))
            } else {
                glob_matches(&rule.pattern, file_name) || glob_matches(&rule.pattern, &rel_norm)
            };
            if matched {
                ignored = !rule.negated;
            }
        }
        ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn loads_lontarignore_and_supports_negation() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
        fs::write(dir.path().join(".lontarignore"), "secrets/\n!important.log\n").unwrap();

        let matcher = GitignoreMatcher::from_root(dir.path());
        assert!(matcher.is_ignored(&dir.path().join("debug.log"), false));
        assert!(!matcher.is_ignored(&dir.path().join("important.log"), false));
        assert!(matcher.is_ignored(&dir.path().join("secrets"), true));
        assert!(!matcher.is_ignored(&dir.path().join("src/main.rs"), false));
    }
}
