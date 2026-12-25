//! Lightweight zero-dependency loader for repo-local `.zing.toml` and
//! user-local `~/.config/zing/public-blocklist.txt`.
//!
//! Keeps `zing` 100% free of hardcoded personal, organization, or framework strings
//! while allowing teams to configure repo-specific security probes, skill catalogs,
//! and custom privacy blocklists.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct ZingConfig {
    /// Optional command run by `zing sec-audit` for framework-specific static route checks.
    pub probe_cmd: Option<String>,
    /// Optional command run by `zing sec-audit --guest-probe` for unauthenticated auth-leak checks.
    pub guest_probe_cmd: Option<String>,
    /// Extra skill catalog directories scanned by `zing env-audit`.
    pub skills_catalogs: Vec<PathBuf>,
    /// Optional custom path to a public-leak blocklist file for `zing skill-audit --public`.
    pub blocklist_file: Option<PathBuf>,
}

/// Resolve the user's XDG/home config directory for `zing` (`$XDG_CONFIG_HOME/zing` or `~/.config/zing`).
pub fn user_config_dir() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("zing"));
        }
    }
    env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".config").join("zing"))
}

/// Load `.zing.toml` from `project_dir` (and fallback `~/.config/zing/config.toml`),
/// parsing simple `key = "value"` and `key = ["a", "b"]` lines with zero external deps.
pub fn load_project_config(project_dir: &Path) -> ZingConfig {
    let mut cfg = ZingConfig::default();

    // 1. User-global defaults first (`~/.config/zing/config.toml`)
    if let Some(udir) = user_config_dir() {
        let global_cfg = udir.join("config.toml");
        if global_cfg.is_file() {
            if let Ok(raw) = fs::read_to_string(&global_cfg) {
                apply_kv_toml(&raw, &mut cfg);
            }
        }
    }

    // 2. Repo-local `.zing.toml` overrides global defaults
    let repo_cfg = project_dir.join(".zing.toml");
    if repo_cfg.is_file() {
        if let Ok(raw) = fs::read_to_string(&repo_cfg) {
            apply_kv_toml(&raw, &mut cfg);
        }
    }

    cfg
}

/// Load custom private-leak terms for `zing skill-audit --public` from:
/// 1. Explicit `--blocklist <path>` CLI argument
/// 2. `$ZING_PUBLIC_BLOCKLIST` environment variable
/// 3. `~/.config/zing/public-blocklist.txt`
pub fn load_public_blocklist(explicit: Option<&Path>) -> Vec<String> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(p) = explicit {
        paths.push(p.to_path_buf());
    }
    if let Ok(env_p) = env::var("ZING_PUBLIC_BLOCKLIST") {
        let t = env_p.trim();
        if !t.is_empty() {
            paths.push(PathBuf::from(t));
        }
    }
    if let Some(udir) = user_config_dir() {
        let def = udir.join("public-blocklist.txt");
        if def.is_file() {
            paths.push(def);
        }
    }

    let mut terms = Vec::new();
    for p in paths {
        if let Ok(raw) = fs::read_to_string(&p) {
            for line in raw.lines() {
                let clean = line.split('#').next().unwrap_or("").trim();
                if !clean.is_empty() {
                    terms.push(clean.to_ascii_lowercase());
                }
            }
        }
    }
    terms.sort();
    terms.dedup();
    terms
}

fn apply_kv_toml(raw: &str, cfg: &mut ZingConfig) {
    for line in raw.lines() {
        let stripped = strip_inline_comment(line).trim();
        if stripped.is_empty() || stripped.starts_with('[') {
            continue;
        }
        let Some((k, v)) = stripped.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "probe_cmd" => {
                if let Some(s) = parse_toml_string(val) {
                    if !s.is_empty() {
                        cfg.probe_cmd = Some(s);
                    }
                }
            }
            "guest_probe_cmd" => {
                if let Some(s) = parse_toml_string(val) {
                    if !s.is_empty() {
                        cfg.guest_probe_cmd = Some(s);
                    }
                }
            }
            "blocklist_file" => {
                if let Some(s) = parse_toml_string(val) {
                    if !s.is_empty() {
                        cfg.blocklist_file = Some(expand_tilde(&s));
                    }
                }
            }
            "skills_catalog" | "skills_catalogs" => {
                for item in parse_toml_string_array(val) {
                    let p = expand_tilde(&item);
                    if !cfg.skills_catalogs.contains(&p) {
                        cfg.skills_catalogs.push(p);
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}

fn strip_inline_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_toml_string(val: &str) -> Option<String> {
    let v = val.trim();
    if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        return Some(v[1..v.len() - 1].to_string());
    }
    None
}

fn parse_toml_string_array(val: &str) -> Vec<String> {
    let v = val.trim();
    if !(v.starts_with('[') && v.ends_with(']')) {
        return parse_toml_string(v).into_iter().collect();
    }
    let inner = &v[1..v.len() - 1];
    let mut out = Vec::new();
    for part in inner.split(',') {
        if let Some(s) = parse_toml_string(part) {
            if !s.is_empty() {
                out.push(s);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_zing_toml_keys() {
        let raw = r#"
# Example repo config
probe_cmd = "my-cli probe --static" # inline comment
guest_probe_cmd = "my-cli probe --guest"
skills_catalog = ["/opt/skills", "~/my-skills"]
blocklist_file = "~/custom-deny.txt"
"#;
        let mut cfg = ZingConfig::default();
        apply_kv_toml(raw, &mut cfg);
        assert_eq!(cfg.probe_cmd.as_deref(), Some("my-cli probe --static"));
        assert_eq!(cfg.guest_probe_cmd.as_deref(), Some("my-cli probe --guest"));
        assert_eq!(cfg.skills_catalogs.len(), 2);
        assert!(cfg.blocklist_file.is_some());
    }
}
