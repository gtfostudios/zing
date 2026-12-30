//! Optional tool registry, passive missed-tool tracker, and 24h GitHub update checker.
//!
//! Public-safe and zero-dependency: checks `HEAD /releases/latest` `Location:` headers (no REST
//! API rate limits), never blocks foreground hooks, never rewrites incompatible shell commands,
//! and refuses to overwrite package-manager-owned (`Apt`/`Homebrew`) binaries.

use crate::ai;
use crate::config::{
    parse_toml_string, parse_toml_string_array, strip_inline_comment, user_config_dir,
};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_UPDATE_REPO: &str = "gtfostudios/zing";
const DEFAULT_UPDATE_INTERVAL_SECS: u64 = 24 * 60 * 60;
const MISSED_TOOL_THRESHOLD: u64 = 3;
const CACHE_UPDATE_FILE: &str = "update_check.json";
const CACHE_MISSED_FILE: &str = "missed_tools.txt";
const CACHE_MISSED_NOTIFIED_FILE: &str = "missed_notified.txt";

/// User-declared tool entry loaded from `~/.config/zing/tools.toml` under `[tool.<name>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSpec {
    pub name: String,
    pub bin: String,
    pub repo: Option<String>,
    pub replaces: Vec<String>,
    pub install: Option<String>,
    pub when: Option<String>,
}

/// Built-in public companion CLI descriptor used by `zing tools` and passive miss tracking.
#[derive(Debug, Clone, Copy)]
pub struct BuiltinTool {
    pub name: &'static str,
    pub bin: &'static str,
    pub alt_bin: Option<&'static str>,
    pub replaces: &'static [&'static str],
    pub when: &'static str,
    pub repo: Option<&'static str>,
}

pub const BUILTIN_TOOLS: &[BuiltinTool] = &[
    BuiltinTool {
        name: "rg",
        bin: "rg",
        alt_bin: None,
        replaces: &["grep"],
        when: "Fast recursive text search",
        repo: Some("BurntSushi/ripgrep"),
    },
    BuiltinTool {
        name: "fd",
        bin: "fd",
        alt_bin: Some("fdfind"),
        replaces: &["find"],
        when: "Fast gitignore-aware file discovery",
        repo: Some("sharkdp/fd"),
    },
    BuiltinTool {
        name: "ast-grep",
        bin: "ast-grep",
        alt_bin: None,
        replaces: &[],
        when: "Structural AST search and rewrites",
        repo: Some("ast-grep/ast-grep"),
    },
    BuiltinTool {
        name: "jaq",
        bin: "jaq",
        alt_bin: Some("jq"),
        replaces: &["jq"],
        when: "Fast JSON querying and slicing",
        repo: Some("01mf02/jaq"),
    },
    BuiltinTool {
        name: "rtk",
        bin: "rtk",
        alt_bin: None,
        replaces: &[],
        when: "Verbose CLI output compression",
        repo: Some("rtk-ai/rtk"),
    },
    BuiltinTool {
        name: "dust",
        bin: "dust",
        alt_bin: None,
        replaces: &["du"],
        when: "Instant directory disk usage breakdown",
        repo: Some("bootandy/dust"),
    },
    BuiltinTool {
        name: "procs",
        bin: "procs",
        alt_bin: None,
        replaces: &["ps"],
        when: "Modern process listing",
        repo: Some("dalance/procs"),
    },
    BuiltinTool {
        name: "tokei",
        bin: "tokei",
        alt_bin: None,
        replaces: &[],
        when: "Fast repository LOC statistics",
        repo: Some("XAMPPRocky/tokei"),
    },
    BuiltinTool {
        name: "papz",
        bin: "papz",
        alt_bin: None,
        replaces: &["playwright", "puppeteer"],
        when: "Lightweight browser automation and web QA",
        repo: Some("gtfostudios/papz"),
    },
    BuiltinTool {
        name: "squiz",
        bin: "squiz",
        alt_bin: None,
        replaces: &[],
        when: "Local PDF/OCR extraction for agent workflows",
        repo: Some("gtfostudios/squiz"),
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMethod {
    Apt,
    Homebrew,
    Standalone,
}

impl InstallMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            InstallMethod::Apt => "apt",
            InstallMethod::Homebrew => "homebrew",
            InstallMethod::Standalone => "standalone",
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct UpdateState {
    checked_at: u64,
    latest_version: String,
    notified_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MissedMapping {
    legacy: String,
    replacement: String,
    install: Option<String>,
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Resolve the platform cache directory for `zing` via `config::user_cache_dir`.
pub fn cache_dir() -> Option<PathBuf> {
    crate::config::user_cache_dir()
}

/// Load user-defined `[tool.<name>]` entries from `~/.config/zing/tools.toml`.
pub fn load_user_tools() -> Vec<ToolSpec> {
    let Some(dir) = user_config_dir() else {
        return Vec::new();
    };
    let path = dir.join("tools.toml");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_user_tools_toml(&raw)
}

/// Parse `[tool.<name>]` sections using the shared minimal TOML helpers from `config.rs`.
pub fn parse_user_tools_toml(raw: &str) -> Vec<ToolSpec> {
    let mut entries: BTreeMap<String, ToolSpec> = BTreeMap::new();
    let mut current: Option<String> = None;

    for line in raw.lines() {
        let stripped = strip_inline_comment(line).trim();
        if stripped.is_empty() {
            continue;
        }
        if stripped.starts_with('[') && stripped.ends_with(']') {
            let hdr = stripped[1..stripped.len() - 1].trim();
            if let Some(name) = hdr.strip_prefix("tool.") {
                let clean = name.trim().trim_matches('"').trim_matches('\'');
                if !clean.is_empty() {
                    entries
                        .entry(clean.to_string())
                        .or_insert_with(|| ToolSpec {
                            name: clean.to_string(),
                            bin: clean.to_string(),
                            repo: None,
                            replaces: Vec::new(),
                            install: None,
                            when: None,
                        });
                    current = Some(clean.to_string());
                    continue;
                }
            }
            current = None;
            continue;
        }
        let Some(ref name) = current else {
            continue;
        };
        let Some((k, v)) = stripped.split_once('=') else {
            continue;
        };
        let Some(spec) = entries.get_mut(name) else {
            continue;
        };
        match k.trim() {
            "bin" => {
                if let Some(s) = parse_toml_string(v).filter(|s| !s.is_empty()) {
                    spec.bin = s;
                }
            }
            "repo" => {
                if let Some(s) = parse_toml_string(v).filter(|s| !s.is_empty()) {
                    spec.repo = Some(s);
                }
            }
            "replaces" => {
                spec.replaces = parse_toml_string_array(v)
                    .into_iter()
                    .map(|s| s.to_ascii_lowercase())
                    .collect();
            }
            "install" => {
                if let Some(s) = parse_toml_string(v).filter(|s| !s.is_empty()) {
                    spec.install = Some(s);
                }
            }
            "when" => {
                if let Some(s) = parse_toml_string(v).filter(|s| !s.is_empty()) {
                    spec.when = Some(s);
                }
            }
            _ => {}
        }
    }
    entries.into_values().collect()
}

/// Parse `major.minor.patch` (allowing leading `v`/`V` and ignoring `-pre`/`+build` suffixes).
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw
        .trim()
        .strip_prefix('v')
        .or_else(|| raw.trim().strip_prefix('V'))
        .unwrap_or_else(|| raw.trim());
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let maj = parts.next()?.parse::<u64>().ok()?;
    let min = parts.next()?.parse::<u64>().ok()?;
    let pat = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((maj, min, pat))
}

/// Return true when `latest` parses as a strictly newer SemVer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

/// Extract release tag from HTTP response headers containing `Location: .../releases/tag/<tag>`.
pub fn parse_github_location_tag(headers: &str) -> Option<String> {
    for line in headers.lines() {
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("location") {
            continue;
        }
        let url = val.trim().trim_end_matches('\r');
        let Some((_, tail)) = url.split_once("/releases/tag/") else {
            continue;
        };
        let tag = tail.split(['?', '#', '/']).next().unwrap_or("").trim();
        if !tag.is_empty() {
            return Some(tag.to_string());
        }
    }
    None
}

/// Detect whether `exe` is owned by APT, Homebrew, or a standalone install.
pub fn detect_install_method(exe: &Path) -> InstallMethod {
    let canonical = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let lower = canonical.to_string_lossy().to_ascii_lowercase();
    if lower.contains("/cellar/") || lower.contains("/homebrew/") || lower.contains("/linuxbrew/") {
        return InstallMethod::Homebrew;
    }
    if cfg!(target_os = "linux") && Path::new("/usr/bin/dpkg").is_file() {
        if let Ok(status) = Command::new("dpkg")
            .args(["-S", &canonical.to_string_lossy()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            if status.success() {
                return InstallMethod::Apt;
            }
        }
    }
    InstallMethod::Standalone
}

/// Resolve a binary on `PATH` (plus common user/local bin dirs) without spawning a shell.
pub fn find_binary(bin: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = env::var("PATH") {
        dirs.extend(env::split_paths(&path_var));
    }
    if let Ok(home) = env::var("HOME") {
        let h = PathBuf::from(home);
        dirs.push(h.join(".local/bin"));
        dirs.push(h.join(".bun/bin"));
        dirs.push(h.join(".cargo/bin"));
    }
    dirs.push(PathBuf::from("/usr/local/bin"));
    let exe_name = format!("{bin}.exe");
    for d in dirs {
        let p = d.join(bin);
        if p.is_file() {
            return Some(p);
        }
        let pe = d.join(&exe_name);
        if pe.is_file() {
            return Some(pe);
        }
    }
    None
}

fn is_disabled_env(
    zing_no_update: Option<&str>,
    no_notifier: Option<&str>,
    ci: Option<&str>,
    hook_disable: Option<&str>,
) -> bool {
    let is_on =
        |v: Option<&str>| matches!(v.map(str::trim), Some("1") | Some("true") | Some("TRUE"));
    is_on(zing_no_update) || is_on(no_notifier) || is_on(ci) || is_on(hook_disable)
}

fn update_checks_disabled() -> bool {
    is_disabled_env(
        env::var("ZING_NO_UPDATE_CHECK").ok().as_deref(),
        env::var("NO_UPDATE_NOTIFIER").ok().as_deref(),
        env::var("CI").ok().as_deref(),
        env::var("ZING_HOOK_DISABLE").ok().as_deref(),
    )
}

fn tool_hints_disabled() -> bool {
    let is_on =
        |v: Option<&str>| matches!(v.map(str::trim), Some("1") | Some("true") | Some("TRUE"));
    is_on(env::var("ZING_NO_TOOL_HINTS").ok().as_deref())
        || is_on(env::var("CI").ok().as_deref())
        || is_on(env::var("ZING_HOOK_DISABLE").ok().as_deref())
}

fn update_interval_secs() -> u64 {
    env::var("ZING_UPDATE_INTERVAL_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_UPDATE_INTERVAL_SECS)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn read_update_state(dir: &Path) -> UpdateState {
    let path = dir.join(CACHE_UPDATE_FILE);
    let Ok(raw) = fs::read_to_string(path) else {
        return UpdateState::default();
    };
    UpdateState {
        checked_at: extract_flat_u64(&raw, "checked_at").unwrap_or(0),
        latest_version: extract_flat_str(&raw, "latest_version").unwrap_or_default(),
        notified_version: extract_flat_str(&raw, "notified_version").unwrap_or_default(),
    }
}

fn write_update_state(dir: &Path, state: &UpdateState) {
    let _ = fs::create_dir_all(dir);
    let json = format!(
        "{{\"checked_at\":{},\"latest_version\":\"{}\",\"notified_version\":\"{}\"}}\n",
        state.checked_at,
        escape_flat_json(&state.latest_version),
        escape_flat_json(&state.notified_version)
    );
    let _ = fs::write(dir.join(CACHE_UPDATE_FILE), json);
}

fn escape_flat_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn extract_flat_u64(raw: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{key}\"");
    let pos = raw.find(&pat)?;
    let rest = raw[pos + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u64>().ok()
    }
}

fn extract_flat_str(raw: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let pos = raw.find(&pat)?;
    let rest = raw[pos + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut escaped = false;
    for ch in rest.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => return Some(out),
            other => out.push(other),
        }
    }
    None
}

/// Spawn a detached `zing update --bg-check` at most once every 24h (0 ms foreground wait).
pub fn maybe_spawn_bg_update_check() {
    if update_checks_disabled() {
        return;
    }
    let Some(dir) = cache_dir() else {
        return;
    };
    let mut state = read_update_state(&dir);
    let now = now_unix_secs();
    if state.checked_at > 0 && now.saturating_sub(state.checked_at) < update_interval_secs() {
        return;
    }
    // Stamp before spawning to prevent parallel hook calls from spawning duplicate checks.
    state.checked_at = now;
    write_update_state(&dir, &state);
    let Ok(exe) = env::current_exe() else {
        return;
    };
    let _ = Command::new(exe)
        .args(["update", "--bg-check"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Return a one-time 0-token markdown update banner when a newer release was cached.
pub fn pending_update_notice() -> Option<String> {
    if update_checks_disabled() {
        return None;
    }
    let dir = cache_dir()?;
    let mut state = read_update_state(&dir);
    if state.latest_version.is_empty()
        || state.notified_version == state.latest_version
        || !is_newer_version(env!("CARGO_PKG_VERSION"), &state.latest_version)
    {
        return None;
    }
    state.notified_version = state.latest_version.clone();
    write_update_state(&dir, &state);
    let cur = env!("CARGO_PKG_VERSION");
    let latest = state.latest_version.trim_start_matches('v');
    Some(format!(
        "> **Update available:** `zing` v{cur} -> v{latest}. Run `zing update` when ready (`ZING_NO_UPDATE_CHECK=1` to silence)."
    ))
}

fn build_missed_mappings() -> Vec<MissedMapping> {
    let mut out = Vec::new();
    for b in BUILTIN_TOOLS {
        for legacy in b.replaces {
            out.push(MissedMapping {
                legacy: (*legacy).to_string(),
                replacement: b.bin.to_string(),
                install: None,
            });
        }
    }
    for u in load_user_tools() {
        for legacy in u.replaces {
            out.push(MissedMapping {
                legacy,
                replacement: u.bin.clone(),
                install: u.install.clone(),
            });
        }
    }
    out
}

/// Extract command basenames at the start of a shell command and after pipes/`&&`/`||`/`;`.
fn extract_command_heads(cmd: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if escaped {
            cur.push(ch);
            escaped = false;
            i += 1;
            continue;
        }
        match ch {
            '\\' if !in_single => {
                cur.push(ch);
                escaped = true;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                cur.push(ch);
            }
            '"' if !in_single => {
                in_double = !in_double;
                cur.push(ch);
            }
            '|' if !in_single && !in_double => {
                segments.push(std::mem::take(&mut cur));
                if i + 1 < chars.len() && chars[i + 1] == '|' {
                    i += 1;
                }
            }
            '&' if !in_single && !in_double && i + 1 < chars.len() && chars[i + 1] == '&' => {
                segments.push(std::mem::take(&mut cur));
                i += 1;
            }
            ';' if !in_single && !in_double => {
                segments.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
        i += 1;
    }
    segments.push(cur);

    let mut heads = Vec::new();
    for seg in segments {
        for tok in seg.split_whitespace() {
            if tok.contains('=') && !tok.starts_with('/') && !tok.starts_with('.') {
                continue;
            }
            let base = tok.rsplit('/').next().unwrap_or(tok);
            if matches!(
                base,
                "sudo"
                    | "env"
                    | "command"
                    | "time"
                    | "exec"
                    | "nice"
                    | "nohup"
                    | "npx"
                    | "bunx"
                    | "pnpx"
            ) {
                continue;
            }
            // Strip wrapper flags (e.g. `npx -y playwright`) before picking the command head.
            if tok.starts_with('-') {
                continue;
            }
            let clean = base
                .trim_matches(|c| c == '"' || c == '\'')
                .to_ascii_lowercase();
            if !clean.is_empty() {
                heads.push(clean);
            }
            break;
        }
    }
    heads
}

fn read_missed_counts(dir: &Path) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    let Ok(raw) = fs::read_to_string(dir.join(CACHE_MISSED_FILE)) else {
        return map;
    };
    for line in raw.lines() {
        let mut parts = line.split('\t');
        let Some(key) = parts.next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(val) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        map.insert(key.to_string(), val);
    }
    map
}

fn write_missed_counts(dir: &Path, map: &BTreeMap<String, u64>) {
    let _ = fs::create_dir_all(dir);
    let mut buf = String::new();
    for (k, v) in map {
        buf.push_str(&format!("{k}\t{v}\n"));
    }
    let _ = fs::write(dir.join(CACHE_MISSED_FILE), buf);
}

fn read_notified_tools(dir: &Path) -> BTreeSet<String> {
    fs::read_to_string(dir.join(CACHE_MISSED_NOTIFIED_FILE))
        .ok()
        .map(|raw| {
            raw.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn record_missed_tool_with<F>(dir: &Path, cmd: &str, mappings: &[MissedMapping], has_bin: F)
where
    F: Fn(&str) -> bool,
{
    let heads = extract_command_heads(cmd);
    if heads.is_empty() {
        return;
    }
    let mut counts = read_missed_counts(dir);
    let mut changed = false;
    let mut seen_this_cmd = BTreeSet::new();

    for head in heads {
        for m in mappings {
            if head != m.legacy {
                continue;
            }
            // Only track missing replacements; never nag when the preferred tool is installed.
            if has_bin(&m.replacement) {
                continue;
            }
            let key = format!("{}:{}", m.legacy, m.replacement);
            if seen_this_cmd.insert(key.clone()) {
                *counts.entry(key).or_insert(0) += 1;
                changed = true;
            }
        }
    }
    if changed {
        write_missed_counts(dir, &counts);
    }
}

/// Passively count legacy commands when their replacement binary is missing (never rewrites/blocks).
pub fn record_missed_tool_if_applicable(cmd: &str) {
    if tool_hints_disabled() {
        return;
    }
    let Some(dir) = cache_dir() else {
        return;
    };
    let mappings = build_missed_mappings();
    record_missed_tool_with(&dir, cmd, &mappings, |bin| {
        if bin == "jaq" {
            find_binary("jaq").is_some() || find_binary("jq").is_some()
        } else if bin == "fd" {
            find_binary("fd").is_some() || find_binary("fdfind").is_some()
        } else {
            find_binary(bin).is_some()
        }
    });
}

fn pending_missed_tool_notice_with(dir: &Path, mappings: &[MissedMapping]) -> Option<String> {
    let counts = read_missed_counts(dir);
    if counts.is_empty() {
        return None;
    }
    let mut notified = read_notified_tools(dir);
    let mut notes = Vec::new();
    let mut updated = false;

    for (key, count) in counts {
        if count < MISSED_TOOL_THRESHOLD || notified.contains(&key) {
            continue;
        }
        let Some((legacy, replacement)) = key.split_once(':') else {
            continue;
        };
        notified.insert(key.clone());
        updated = true;
        let hint = mappings
            .iter()
            .find(|m| m.legacy == legacy && m.replacement == replacement)
            .and_then(|m| m.install.as_deref());
        let suffix = match hint {
            Some(cmd) => format!(" Install: `{cmd}`."),
            None => " Run `zing tools` for install hints.".to_string(),
        };
        notes.push(format!(
            "`{legacy}` ({count}x) -> `{replacement}` is not installed.{suffix}"
        ));
    }
    if !updated {
        return None;
    }
    let _ = fs::create_dir_all(dir);
    let mut buf = String::new();
    for item in notified {
        buf.push_str(&item);
        buf.push('\n');
    }
    let _ = fs::write(dir.join(CACHE_MISSED_NOTIFIED_FILE), buf);
    Some(format!("> **Faster tool available:** {}", notes.join(" ")))
}

/// Return a debounced 0-token banner once a tracked legacy command hits >= 3 misses.
pub fn pending_missed_tool_notice() -> Option<String> {
    if tool_hints_disabled() {
        return None;
    }
    let dir = cache_dir()?;
    let mappings = build_missed_mappings();
    pending_missed_tool_notice_with(&dir, &mappings)
}

fn valid_github_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !name.is_empty()
        && !name.contains('/')
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn fetch_latest_tag(repo: &str) -> Result<String, String> {
    if !valid_github_repo(repo) {
        return Err(format!("invalid GitHub repo slug '{repo}'"));
    }
    let url = format!("https://github.com/{repo}/releases/latest");
    let out = Command::new("curl")
        .args(["-fsSI", "--max-time", "3", &url])
        .output()
        .map_err(|e| format!("failed to invoke curl: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("curl failed for {repo}: {}", stderr.trim()));
    }
    let headers = String::from_utf8_lossy(&out.stdout);
    parse_github_location_tag(&headers)
        .ok_or_else(|| format!("no /releases/tag/ Location header returned for {repo}"))
}

fn upgrade_advice(method: InstallMethod) -> &'static str {
    match method {
        InstallMethod::Apt => "sudo apt-get update && sudo apt-get install --only-upgrade zing",
        InstallMethod::Homebrew => "brew upgrade zing",
        InstallMethod::Standalone => "zing update --apply",
    }
}

fn apply_standalone_update(exe: &Path, latest_tag: &str) -> ExitCode {
    let ver = latest_tag.trim_start_matches(['v', 'V']);
    let deb_arch = match env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => {
            eprintln!(
                "zing update: automatic standalone update is unsupported on arch '{other}'. Download from https://github.com/{DEFAULT_UPDATE_REPO}/releases/tag/{latest_tag}"
            );
            return ExitCode::from(2);
        }
    };
    if !cfg!(target_os = "linux") || !Path::new("/usr/bin/dpkg-deb").is_file() {
        eprintln!(
            "zing update: automatic standalone apply requires Linux with dpkg-deb. Download from https://github.com/{DEFAULT_UPDATE_REPO}/releases/tag/{latest_tag}"
        );
        return ExitCode::from(2);
    }
    let parent = exe.parent().unwrap_or_else(|| Path::new("."));
    let tmp_dir = parent.join(format!(".zing-update-{}", std::process::id()));
    if let Err(e) = fs::create_dir_all(&tmp_dir) {
        eprintln!(
            "zing update: cannot write to '{}' ({e}). Re-run with sudo or upgrade manually from https://github.com/{DEFAULT_UPDATE_REPO}/releases/tag/{latest_tag}",
            parent.display()
        );
        return ExitCode::from(1);
    }
    let _guard = TempDirGuard(tmp_dir.clone());

    let asset = format!("zing_{ver}_{deb_arch}.deb");
    let base_url =
        format!("https://github.com/{DEFAULT_UPDATE_REPO}/releases/download/{latest_tag}");
    let deb_path = tmp_dir.join(&asset);
    let sums_path = tmp_dir.join("SHA256SUMS");

    // 1. Download package and SHA256SUMS
    for (url, dest) in [
        (format!("{base_url}/{asset}"), &deb_path),
        (format!("{base_url}/SHA256SUMS"), &sums_path),
    ] {
        let status = Command::new("curl")
            .args(["-fsSL", "--max-time", "30", "-o"])
            .arg(dest)
            .arg(&url)
            .status();
        match status {
            Ok(s) if s.success() => {}
            _ => {
                eprintln!("zing update: download failed for {url}");
                return ExitCode::from(1);
            }
        }
    }

    // 2. Verify SHA-256 against release SHA256SUMS before extracting
    let Ok(sums_raw) = fs::read_to_string(&sums_path) else {
        eprintln!("zing update: could not read SHA256SUMS");
        return ExitCode::from(1);
    };
    let expected = sums_raw.lines().find_map(|line| {
        let mut it = line.split_whitespace();
        let hash = it.next()?;
        let fname = it.next()?.trim_start_matches('*');
        if fname == asset {
            Some(hash.to_ascii_lowercase())
        } else {
            None
        }
    });
    let Some(expected_hash) = expected else {
        eprintln!("zing update: '{asset}' missing from SHA256SUMS");
        return ExitCode::from(1);
    };
    let Ok(sum_out) = Command::new("sha256sum").arg(&deb_path).output() else {
        eprintln!("zing update: sha256sum unavailable");
        return ExitCode::from(1);
    };
    if !sum_out.status.success() {
        eprintln!("zing update: sha256sum failed");
        return ExitCode::from(1);
    }
    let actual_hash = String::from_utf8_lossy(&sum_out.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if actual_hash != expected_hash {
        eprintln!("zing update: SHA-256 mismatch for {asset}; aborting");
        return ExitCode::from(1);
    }

    // 3. Extract binary into temp dir, smoke-test --version, then atomically rename into place
    let extract_dir = tmp_dir.join("pkg");
    let _ = fs::create_dir_all(&extract_dir);
    let Ok(ext_status) = Command::new("dpkg-deb")
        .arg("-x")
        .arg(&deb_path)
        .arg(&extract_dir)
        .status()
    else {
        eprintln!("zing update: dpkg-deb failed to start");
        return ExitCode::from(1);
    };
    if !ext_status.success() {
        eprintln!("zing update: dpkg-deb extraction failed");
        return ExitCode::from(1);
    }
    let extracted_bin = [
        extract_dir.join("usr/bin/zing"),
        extract_dir.join("usr/local/bin/zing"),
    ]
    .into_iter()
    .find(|p| p.is_file());
    let Some(new_bin) = extracted_bin else {
        eprintln!("zing update: extracted package did not contain zing binary");
        return ExitCode::from(1);
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&new_bin, fs::Permissions::from_mode(0o755));
    }
    let Ok(smoke) = Command::new(&new_bin).arg("--version").output() else {
        eprintln!("zing update: failed to smoke-test new binary");
        return ExitCode::from(1);
    };
    if !smoke.status.success() {
        eprintln!("zing update: new binary failed --version check; aborting");
        return ExitCode::from(1);
    }
    if let Err(e) = fs::rename(&new_bin, exe) {
        eprintln!("zing update: atomic replace failed ({e})");
        return ExitCode::from(1);
    }
    println!(
        "Updated zing v{} -> {latest_tag} at {} (SHA-256 verified)",
        env!("CARGO_PKG_VERSION"),
        exe.display()
    );
    ExitCode::SUCCESS
}

/// Handle `zing update [--bg-check | --check | --apply]`.
pub fn run_update(args: &[String]) -> ExitCode {
    let mut bg_check = false;
    let mut check_only = false;
    let mut apply = false;
    for a in args {
        match a.as_str() {
            "--bg-check" => bg_check = true,
            "--check" => check_only = true,
            "--apply" => apply = true,
            "-h" | "--help" => {
                eprintln!("Usage: zing update [--check | --apply | --bg-check]");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("zing update: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let cur = env!("CARGO_PKG_VERSION");
    if bg_check {
        if update_checks_disabled() {
            return ExitCode::SUCCESS;
        }
        let Some(dir) = cache_dir() else {
            return ExitCode::SUCCESS;
        };
        let mut state = read_update_state(&dir);
        state.checked_at = now_unix_secs();
        if let Ok(tag) = fetch_latest_tag(DEFAULT_UPDATE_REPO) {
            state.latest_version = tag;
        }
        write_update_state(&dir, &state);
        return ExitCode::SUCCESS;
    }

    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("zing"));
    let method = detect_install_method(&exe);

    let latest_tag = if check_only || apply {
        match fetch_latest_tag(DEFAULT_UPDATE_REPO) {
            Ok(tag) => {
                if let Some(dir) = cache_dir() {
                    let mut state = read_update_state(&dir);
                    state.checked_at = now_unix_secs();
                    state.latest_version = tag.clone();
                    write_update_state(&dir, &state);
                }
                tag
            }
            Err(err) => {
                eprintln!("zing update: {err}");
                return ExitCode::from(1);
            }
        }
    } else if let Some(dir) = cache_dir() {
        let mut state = read_update_state(&dir);
        let stale = state.checked_at == 0
            || now_unix_secs().saturating_sub(state.checked_at) >= update_interval_secs();
        if stale || state.latest_version.is_empty() {
            match fetch_latest_tag(DEFAULT_UPDATE_REPO) {
                Ok(tag) => {
                    state.checked_at = now_unix_secs();
                    state.latest_version = tag.clone();
                    write_update_state(&dir, &state);
                    tag
                }
                Err(err) => {
                    eprintln!("zing update: {err}");
                    return ExitCode::from(1);
                }
            }
        } else {
            state.latest_version
        }
    } else {
        match fetch_latest_tag(DEFAULT_UPDATE_REPO) {
            Ok(tag) => tag,
            Err(err) => {
                eprintln!("zing update: {err}");
                return ExitCode::from(1);
            }
        }
    };

    let newer = is_newer_version(cur, &latest_tag);
    if apply {
        match method {
            InstallMethod::Apt | InstallMethod::Homebrew => {
                eprintln!(
                    "zing update: refusing to overwrite {}-managed binary at {}.\nUpgrade with: {}",
                    method.as_str(),
                    exe.display(),
                    upgrade_advice(method)
                );
                return ExitCode::from(2);
            }
            InstallMethod::Standalone => {
                if !newer {
                    println!(
                        "zing v{cur} is already up to date (latest: {latest_tag}, install: standalone)."
                    );
                    return ExitCode::SUCCESS;
                }
                return apply_standalone_update(&exe, &latest_tag);
            }
        }
    }

    println!(
        "zing v{cur} (install: {}, path: {})",
        method.as_str(),
        exe.display()
    );
    println!("latest release: {latest_tag}");
    if newer {
        println!("status: update available -> {}", upgrade_advice(method));
    } else {
        println!("status: up to date");
    }
    ExitCode::SUCCESS
}

/// Handle `zing tools [--check] [--ai] [--top <N>]`.
pub fn run_tools(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut check_remote = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => check_remote = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("tools", msg, None);
                        } else {
                            eprintln!("zing tools: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "-h" | "--help" => {
                eprintln!("Usage: zing tools [--check] [--ai] [--top <N>]");
                return ExitCode::SUCCESS;
            }
            other => {
                if ai_early {
                    ai::eprint_err("tools", &format!("unknown option '{other}'"), None);
                } else {
                    eprintln!("zing tools: unknown option '{other}'");
                }
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    if as_ai {
        struct ToolRow {
            name: String,
            source: &'static str,
            status: &'static str,
            bin: String,
            replaces: String,
            latest: String,
        }
        let mut rows: Vec<ToolRow> = Vec::new();
        for b in BUILTIN_TOOLS {
            let found = find_binary(b.bin).or_else(|| b.alt_bin.and_then(find_binary));
            let (status, bin) = match found {
                Some(p) => ("ok", p.display().to_string()),
                None => ("missing", b.bin.to_string()),
            };
            let latest = if check_remote {
                b.repo
                    .map(|r| fetch_latest_tag(r).unwrap_or_else(|_| "unreachable".to_string()))
                    .unwrap_or_else(|| "-".to_string())
            } else {
                "-".to_string()
            };
            rows.push(ToolRow {
                name: b.name.to_string(),
                source: "builtin",
                status,
                bin,
                replaces: b.replaces.join(","),
                latest,
            });
        }
        for u in load_user_tools() {
            let found = find_binary(&u.bin);
            let (status, bin) = match found {
                Some(p) => ("ok", p.display().to_string()),
                None => ("missing", u.bin.clone()),
            };
            let latest = if check_remote {
                u.repo
                    .as_deref()
                    .map(|r| fetch_latest_tag(r).unwrap_or_else(|_| "unreachable".to_string()))
                    .unwrap_or_else(|| "-".to_string())
            } else {
                "-".to_string()
            };
            rows.push(ToolRow {
                name: u.name,
                source: "user",
                status,
                bin,
                replaces: u.replaces.join(","),
                latest,
            });
        }
        let total = rows.len();
        let ok = rows.iter().filter(|r| r.status == "ok").count();
        let missing = total - ok;
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        let mut out = String::new();
        ai::write_header(
            &mut out,
            "tools",
            &[
                ("total", total.to_string()),
                ("ok", ok.to_string()),
                ("missing", missing.to_string()),
            ],
        );
        if total > 0 {
            ai::write_section(
                &mut out,
                "tools",
                shown,
                total,
                None,
                &["name", "source", "status", "bin", "replaces", "latest"],
            );
            for r in rows.iter().take(shown) {
                ai::write_row(
                    &mut out,
                    &[
                        (&r.name, 24),
                        (r.source, 0),
                        (r.status, 0),
                        (&r.bin, ai::PATH_CAP),
                        (&r.replaces, 40),
                        (&r.latest, 24),
                    ],
                );
            }
            ai::write_omitted(
                &mut out,
                total.saturating_sub(shown),
                &format!("--top {total}"),
            );
        }
        print!("{out}");
        return ExitCode::SUCCESS;
    }

    let missed = cache_dir()
        .map(|d| read_missed_counts(&d))
        .unwrap_or_default();

    println!("[zing tools] Built-in companion CLIs:");
    for b in BUILTIN_TOOLS {
        let found = find_binary(b.bin).or_else(|| b.alt_bin.and_then(find_binary));
        let status = match found {
            Some(ref p) => format!("[ok] {}", p.display()),
            None => "[missing]".to_string(),
        };
        let mut extras = Vec::new();
        if !b.replaces.is_empty() {
            extras.push(format!("replaces: {}", b.replaces.join(", ")));
        }
        let miss_sum: u64 = b
            .replaces
            .iter()
            .filter_map(|leg| missed.get(&format!("{leg}:{}", b.bin)))
            .sum();
        if found.is_none() && miss_sum > 0 {
            extras.push(format!("seen {miss_sum}x"));
        }
        if check_remote {
            if let Some(repo) = b.repo {
                match fetch_latest_tag(repo) {
                    Ok(tag) => extras.push(format!("latest: {tag}")),
                    Err(_) => extras.push("latest: (unreachable)".to_string()),
                }
            }
        }
        let suffix = if extras.is_empty() {
            String::new()
        } else {
            format!(" ({})", extras.join("; "))
        };
        println!("  {:<10} {} — {}{}", b.name, status, b.when, suffix);
    }

    let user_tools = load_user_tools();
    if user_tools.is_empty() {
        let cfg_path = user_config_dir()
            .map(|d| d.join("tools.toml").display().to_string())
            .unwrap_or_else(|| "~/.config/zing/tools.toml".to_string());
        println!("\n[zing tools] User registry ({cfg_path}): none configured.");
        return ExitCode::SUCCESS;
    }

    println!("\n[zing tools] User registry (tools.toml):");
    for u in user_tools {
        let found = find_binary(&u.bin);
        let status = match found {
            Some(ref p) => format!("[ok] {}", p.display()),
            None => "[missing]".to_string(),
        };
        let mut extras = Vec::new();
        if !u.replaces.is_empty() {
            extras.push(format!("replaces: {}", u.replaces.join(", ")));
        }
        if let Some(ref repo) = u.repo {
            extras.push(format!("repo: {repo}"));
            if check_remote {
                match fetch_latest_tag(repo) {
                    Ok(tag) => extras.push(format!("latest: {tag}")),
                    Err(_) => extras.push("latest: (unreachable)".to_string()),
                }
            }
        }
        if found.is_none() {
            if let Some(ref inst) = u.install {
                extras.push(format!("install: {inst}"));
            }
        }
        let when = u.when.as_deref().unwrap_or("custom tool");
        let suffix = if extras.is_empty() {
            String::new()
        } else {
            format!(" ({})", extras.join("; "))
        };
        println!("  {:<12} {} — {}{}", u.name, status, when, suffix);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_semver_and_compare() {
        assert_eq!(parse_semver("0.1.0"), Some((0, 1, 0)));
        assert_eq!(parse_semver("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("V2.0.1-rc.1+build5"), Some((2, 0, 1)));
        assert_eq!(parse_semver("1.2"), None);
        assert_eq!(parse_semver("latest"), None);

        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.9", "0.2.0"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_version("0.3.0", "0.2.9"));
        assert!(!is_newer_version("0.1.0", "bad"));
    }

    #[test]
    fn parse_github_location_tag_extracts_version() {
        let headers = "HTTP/2 302 \r\nLocation: https://github.com/org/app/releases/tag/v1.4.2\r\nCache-Control: no-cache\r\n";
        assert_eq!(
            parse_github_location_tag(headers).as_deref(),
            Some("v1.4.2")
        );
        let lower = "location: https://github.com/org/app/releases/tag/2.0.0?foo=bar\n";
        assert_eq!(parse_github_location_tag(lower).as_deref(), Some("2.0.0"));
        assert_eq!(
            parse_github_location_tag("Location: https://github.com/org/app/releases\r\n"),
            None
        );
    }

    #[test]
    fn parse_user_tools_toml_reads_sections() {
        let raw = r#"
# Custom registry
[tool.fastcopy]
bin = "fcp"
repo = "example/fastcopy"
replaces = ["cp", "rsync"]
install = "brew install example/tap/fastcopy"
when = "Large directory copies"

[tool.viewer]
when = "Terminal viewer"
"#;
        let tools = parse_user_tools_toml(raw);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "fastcopy");
        assert_eq!(tools[0].bin, "fcp");
        assert_eq!(tools[0].repo.as_deref(), Some("example/fastcopy"));
        assert_eq!(tools[0].replaces, vec!["cp", "rsync"]);
        assert_eq!(
            tools[0].install.as_deref(),
            Some("brew install example/tap/fastcopy")
        );
        assert_eq!(tools[1].name, "viewer");
        assert_eq!(tools[1].bin, "viewer");
        assert!(tools[1].replaces.is_empty());
    }

    #[test]
    fn missed_tool_tracks_and_debounces_at_three() {
        let tmp = env::temp_dir().join(format!("zing-tools-miss-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let mappings = vec![
            MissedMapping {
                legacy: "grep".to_string(),
                replacement: "rg".to_string(),
                install: None,
            },
            MissedMapping {
                legacy: "playwright".to_string(),
                replacement: "papz".to_string(),
                install: Some("install papz".to_string()),
            },
        ];

        // When replacement is present, nothing is recorded.
        record_missed_tool_with(&tmp, "grep -rn foo src/", &mappings, |b| b == "rg");
        assert!(read_missed_counts(&tmp).is_empty());

        // Pipe segment + npx wrapper count only when missing.
        record_missed_tool_with(&tmp, "cat a.txt | grep foo", &mappings, |_| false);
        record_missed_tool_with(&tmp, "npx -y playwright test", &mappings, |_| false);
        assert!(pending_missed_tool_notice_with(&tmp, &mappings).is_none());

        record_missed_tool_with(&tmp, "/usr/bin/grep bar .", &mappings, |_| false);
        record_missed_tool_with(&tmp, "grep baz src/", &mappings, |_| false);

        let notice = pending_missed_tool_notice_with(&tmp, &mappings).unwrap();
        assert!(notice.contains("`grep` (3x) -> `rg`"));
        // Debounced on subsequent calls.
        assert!(pending_missed_tool_notice_with(&tmp, &mappings).is_none());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn update_checks_respect_opt_out_env() {
        assert!(is_disabled_env(Some("1"), None, None, None));
        assert!(is_disabled_env(None, Some("1"), None, None));
        assert!(is_disabled_env(None, None, Some("true"), None));
        assert!(is_disabled_env(None, None, None, Some("1")));
        assert!(!is_disabled_env(None, Some("0"), None, None));
        assert!(!is_disabled_env(None, None, None, None));
    }

    #[test]
    fn detect_install_method_identifies_homebrew() {
        assert_eq!(
            detect_install_method(Path::new("/opt/homebrew/Cellar/zing/0.1.0/bin/zing")),
            InstallMethod::Homebrew
        );
        assert_eq!(
            detect_install_method(Path::new("/tmp/definitely-not-apt-zing-bin")),
            InstallMethod::Standalone
        );
    }
}
