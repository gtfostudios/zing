//! Lightweight zero-dependency loader for repo-local `.zing.toml` and
//! user-local `~/.config/zing/{config,offload}.toml` plus `public-blocklist.txt`.
//!
//! Keeps `zing` 100% free of hardcoded personal, organization, or framework strings
//! while allowing teams to configure repo-specific probes, verification gates,
//! remote build offload targets, skill catalogs, and privacy blocklists.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct OffloadConfig {
    /// SSH destination (e.g. `user@build-host`).
    pub host: Option<String>,
    /// Remote ext4/Linux build root (e.g. `/home/builder/offload`).
    pub remote_root: Option<String>,
    /// Shell env prefix prepended to remote commands (non-interactive SSH skips `.bashrc`).
    pub env_prefix: Option<String>,
    /// Optional default remote/local build command.
    pub default_cmd: Option<String>,
    /// Optional relative artifact paths to pull back after success.
    pub pull_paths: Vec<String>,
    /// Optional Cargo `-j` parallelism cap.
    pub cargo_jobs: Option<u32>,
    /// Optional Gradle `--max-workers` cap.
    pub gradle_workers: Option<u32>,
    /// Extra rsync exclude patterns appended to the mandatory safety excludes.
    pub extra_excludes: Vec<String>,
}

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
    /// Marks this repository as public (used by `zing libs check` to block private library deps).
    pub public: bool,
    /// Verification commands keyed by changed file category (`{files}` placeholder supported).
    pub verify_php: Vec<String>,
    pub verify_phtml: Vec<String>,
    pub verify_rust: Vec<String>,
    pub verify_sql: Vec<String>,
    pub verify_js: Vec<String>,
    pub verify_skill: Vec<String>,
    pub verify_always: Vec<String>,
    /// Optional remote build offload settings (`~/.config/zing/offload.toml` + `.zing.toml` + env).
    pub offload: OffloadConfig,
}

/// Resolve the user's home directory across Unix, macOS, and Windows.
pub fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(p) = env_non_empty("USERPROFILE") {
            return Some(PathBuf::from(p));
        }
        if let (Some(drive), Some(path)) = (env_non_empty("HOMEDRIVE"), env_non_empty("HOMEPATH")) {
            return Some(PathBuf::from(format!("{drive}{path}")));
        }
        env_non_empty("HOME").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        env_non_empty("HOME").map(PathBuf::from)
    }
}

/// Resolve the user's config directory for `zing` across Linux, macOS, and Windows:
/// `$ZING_CONFIG_DIR` -> Windows `%APPDATA%\zing` -> `$XDG_CONFIG_HOME/zing` ->
/// macOS `~/Library/Application Support/zing` -> Unix `~/.config/zing`.
pub fn user_config_dir() -> Option<PathBuf> {
    if let Some(dir) = env_non_empty("ZING_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = env_non_empty("APPDATA") {
            return Some(PathBuf::from(appdata).join("zing"));
        }
        return user_home_dir().map(|h| h.join("AppData").join("Roaming").join("zing"));
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = env_non_empty("XDG_CONFIG_HOME") {
            return Some(PathBuf::from(xdg).join("zing"));
        }
        #[cfg(target_os = "macos")]
        {
            return user_home_dir()
                .map(|h| h.join("Library").join("Application Support").join("zing"));
        }
        #[cfg(not(target_os = "macos"))]
        {
            user_home_dir().map(|h| h.join(".config").join("zing"))
        }
    }
}

/// Resolve the user's cache directory for `zing` across Linux, macOS, and Windows:
/// `$ZING_CACHE_DIR` -> Windows `%LOCALAPPDATA%\zing\cache` -> `$XDG_CACHE_HOME/zing` ->
/// macOS `~/Library/Caches/zing` -> Unix `~/.cache/zing`.
pub fn user_cache_dir() -> Option<PathBuf> {
    if let Some(dir) = env_non_empty("ZING_CACHE_DIR") {
        return Some(PathBuf::from(dir));
    }
    #[cfg(windows)]
    {
        if let Some(local) = env_non_empty("LOCALAPPDATA") {
            return Some(PathBuf::from(local).join("zing").join("cache"));
        }
        return env_non_empty("TEMP").map(|t| PathBuf::from(t).join("zing"));
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = env_non_empty("XDG_CACHE_HOME") {
            return Some(PathBuf::from(xdg).join("zing"));
        }
        #[cfg(target_os = "macos")]
        {
            return user_home_dir().map(|h| h.join("Library").join("Caches").join("zing"));
        }
        #[cfg(not(target_os = "macos"))]
        {
            user_home_dir().map(|h| h.join(".cache").join("zing"))
        }
    }
}

/// Resolve the user's data directory for `zing` across Linux, macOS, and Windows:
/// `$ZING_DATA_DIR` -> Windows `%LOCALAPPDATA%\zing\data` -> `$XDG_DATA_HOME/zing` ->
/// macOS `~/Library/Application Support/zing` -> Unix `~/.local/share/zing`.
#[allow(dead_code)]
pub fn user_data_dir() -> Option<PathBuf> {
    if let Some(dir) = env_non_empty("ZING_DATA_DIR") {
        return Some(PathBuf::from(dir));
    }
    #[cfg(windows)]
    {
        if let Some(local) = env_non_empty("LOCALAPPDATA") {
            return Some(PathBuf::from(local).join("zing").join("data"));
        }
        return user_home_dir().map(|h| h.join("AppData").join("Local").join("zing").join("data"));
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = env_non_empty("XDG_DATA_HOME") {
            return Some(PathBuf::from(xdg).join("zing"));
        }
        #[cfg(target_os = "macos")]
        {
            return user_home_dir()
                .map(|h| h.join("Library").join("Application Support").join("zing"));
        }
        #[cfg(not(target_os = "macos"))]
        {
            user_home_dir().map(|h| h.join(".local").join("share").join("zing"))
        }
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Load `.zing.toml` from `project_dir` (layered over `~/.config/zing/config.toml` and
/// `~/.config/zing/offload.toml`, plus env overrides for offload), parsing flat `key = value`
/// and simple `[offload]` / `[verify]` section headers with zero external deps.
pub fn load_project_config(project_dir: &Path) -> ZingConfig {
    let mut cfg = ZingConfig::default();

    // 1. User-global defaults first (`~/.config/zing/config.toml` and `offload.toml`)
    if let Some(udir) = user_config_dir() {
        for (fname, section) in [("config.toml", ""), ("offload.toml", "offload")] {
            let p = udir.join(fname);
            if p.is_file() {
                if let Ok(raw) = fs::read_to_string(&p) {
                    apply_kv_toml(&raw, section, &mut cfg);
                }
            }
        }
    }

    // 2. Repo-local `.zing.toml` overrides global defaults
    let repo_cfg = project_dir.join(".zing.toml");
    if repo_cfg.is_file() {
        if let Ok(raw) = fs::read_to_string(&repo_cfg) {
            apply_kv_toml(&raw, "", &mut cfg);
        }
    }

    // 3. Explicit environment overrides for offload
    if let Ok(v) = env::var("ZING_OFFLOAD_HOST") {
        let t = v.trim();
        if !t.is_empty() {
            cfg.offload.host = Some(t.to_string());
        }
    }
    if let Ok(v) = env::var("ZING_OFFLOAD_ROOT") {
        let t = v.trim();
        if !t.is_empty() {
            cfg.offload.remote_root = Some(t.to_string());
        }
    }
    if let Ok(v) = env::var("ZING_OFFLOAD_ENV_PREFIX") {
        let t = v.trim();
        if !t.is_empty() {
            cfg.offload.env_prefix = Some(t.to_string());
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

fn apply_kv_toml(raw: &str, default_section: &str, cfg: &mut ZingConfig) {
    let mut section = default_section.to_string();
    for line in raw.lines() {
        let stripped = strip_inline_comment(line).trim();
        if stripped.is_empty() {
            continue;
        }
        if stripped.starts_with('[') && stripped.ends_with(']') {
            section = stripped[1..stripped.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = stripped.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match (section.as_str(), key) {
            (_, "probe_cmd") => {
                if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                    cfg.probe_cmd = Some(s);
                }
            }
            (_, "guest_probe_cmd") => {
                if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                    cfg.guest_probe_cmd = Some(s);
                }
            }
            (_, "blocklist_file") => {
                if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                    cfg.blocklist_file = Some(expand_tilde(&s));
                }
            }
            (_, "public") => {
                if let Some(b) = parse_toml_bool(val) {
                    cfg.public = b;
                }
            }
            (_, "skills_catalog" | "skills_catalogs") => {
                for item in parse_toml_string_array(val) {
                    let p = expand_tilde(&item);
                    if !cfg.skills_catalogs.contains(&p) {
                        cfg.skills_catalogs.push(p);
                    }
                }
            }
            (_, "verify_php") | ("verify", "php") => {
                cfg.verify_php = parse_toml_string_array(val);
            }
            (_, "verify_phtml") | ("verify", "phtml") => {
                cfg.verify_phtml = parse_toml_string_array(val);
            }
            (_, "verify_rust") | ("verify", "rust") => {
                cfg.verify_rust = parse_toml_string_array(val);
            }
            (_, "verify_sql") | ("verify", "sql") => {
                cfg.verify_sql = parse_toml_string_array(val);
            }
            (_, "verify_js") | ("verify", "js") => {
                cfg.verify_js = parse_toml_string_array(val);
            }
            (_, "verify_skill") | ("verify", "skill") => {
                cfg.verify_skill = parse_toml_string_array(val);
            }
            (_, "verify_always") | ("verify", "always") => {
                cfg.verify_always = parse_toml_string_array(val);
            }
            ("offload", "host") | (_, "offload_host") => {
                if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                    cfg.offload.host = Some(s);
                }
            }
            ("offload", "remote_root") | (_, "offload_root") => {
                if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                    cfg.offload.remote_root = Some(s);
                }
            }
            ("offload", "env_prefix") | (_, "offload_env_prefix") => {
                if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                    cfg.offload.env_prefix = Some(s);
                }
            }
            ("offload", "cmd" | "default_cmd") | (_, "offload_cmd") => {
                if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                    cfg.offload.default_cmd = Some(s);
                }
            }
            ("offload", "pull" | "pull_paths") | (_, "offload_pull") => {
                cfg.offload.pull_paths = parse_toml_string_array(val);
            }
            ("offload", "extra_excludes") | (_, "offload_excludes") => {
                cfg.offload.extra_excludes = parse_toml_string_array(val);
            }
            ("offload", "cargo_jobs") => {
                if let Ok(n) = val.parse::<u32>() {
                    cfg.offload.cargo_jobs = Some(n.max(1));
                }
            }
            ("offload", "gradle_workers") => {
                if let Ok(n) = val.parse::<u32>() {
                    cfg.offload.gradle_workers = Some(n.max(1));
                }
            }
            _ => {}
        }
    }
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if path == "~" {
        if let Some(home) = user_home_dir() {
            return home;
        }
    } else if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        if let Some(home) = user_home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

pub(crate) fn parse_toml_bool(val: &str) -> Option<bool> {
    match val.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

pub(crate) fn strip_inline_comment(line: &str) -> &str {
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

pub(crate) fn parse_toml_string(val: &str) -> Option<String> {
    let v = val.trim();
    if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        let inner = &v[1..v.len() - 1];
        if v.starts_with('"') {
            return Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"));
        }
        return Some(inner.to_string());
    }
    None
}

pub(crate) fn parse_toml_string_array(val: &str) -> Vec<String> {
    let v = val.trim();
    if !(v.starts_with('[') && v.ends_with(']')) {
        return parse_toml_string(v).into_iter().collect();
    }
    let inner = &v[1..v.len() - 1];
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => {
                cur.push(ch);
                escaped = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                cur.push(ch);
            }
            '\'' if !in_double => {
                in_single = !in_single;
                cur.push(ch);
            }
            ',' if !in_double && !in_single => {
                if let Some(s) = parse_toml_string(&cur).filter(|s| !s.is_empty()) {
                    out.push(s);
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if let Some(s) = parse_toml_string(&cur).filter(|s| !s.is_empty()) {
        out.push(s);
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
public = true
skills_catalog = ["/opt/skills", "~/my-skills"]
blocklist_file = "~/custom-deny.txt"
verify_php = ["php -l {files}", "zing code-audit --diff ."]
[offload]
host = "builder@example-host"
remote_root = "/home/builder/offload"
env_prefix = "PATH=\"$HOME/.cargo/bin:$PATH\""
cargo_jobs = 16
"#;
        let mut cfg = ZingConfig::default();
        apply_kv_toml(raw, "", &mut cfg);
        assert_eq!(cfg.probe_cmd.as_deref(), Some("my-cli probe --static"));
        assert_eq!(cfg.guest_probe_cmd.as_deref(), Some("my-cli probe --guest"));
        assert!(cfg.public);
        assert_eq!(cfg.skills_catalogs.len(), 2);
        assert!(cfg.blocklist_file.is_some());
        assert_eq!(cfg.verify_php.len(), 2);
        assert_eq!(cfg.offload.host.as_deref(), Some("builder@example-host"));
        assert_eq!(
            cfg.offload.env_prefix.as_deref(),
            Some("PATH=\"$HOME/.cargo/bin:$PATH\"")
        );
        assert_eq!(cfg.offload.cargo_jobs, Some(16));
    }

    #[test]
    fn resolves_os_dirs_and_expands_tilde_variants() {
        assert_eq!(parse_toml_bool("true"), Some(true));
        assert_eq!(parse_toml_bool("false"), Some(false));
        assert_eq!(parse_toml_bool("maybe"), None);
        if let Some(home) = user_home_dir() {
            assert_eq!(expand_tilde("~"), home);
            assert_eq!(expand_tilde("~/notes"), home.join("notes"));
            assert_eq!(expand_tilde("~\\notes"), home.join("notes"));
        }
        assert_eq!(expand_tilde("/abs/path"), PathBuf::from("/abs/path"));
        assert!(user_config_dir().is_some());
        assert!(user_cache_dir().is_some());
        assert!(user_data_dir().is_some());
    }
}
