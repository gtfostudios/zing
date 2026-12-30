//! Antigravity Plugin, Skill, Hook & MCP Discovery + Conflict Detection (`zing plugins`).
//!
//! Scans all 5 Antigravity customization layers (workspace `.agents/`, workspace JSON
//! declarations, global `~/.gemini/config/`, installed marketplace plugins under
//! `~/.gemini/antigravity-cli/`, and built-ins) using pure Rust `std` so `zing` never
//! installs duplicate skills, shadows active plugins, or double-injects `SessionStart` hooks.

use crate::ai;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone)]
pub struct DiscoveredPlugin {
    pub id: String,
    pub name: String,
    pub layer: String,
    pub path: PathBuf,
    pub skills: Vec<String>,
    pub mcp_servers: Vec<String>,
    pub has_session_start_hook: bool,
    pub domains: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct SkillOrigin {
    pub name: String,
    pub layer: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerEntry {
    pub name: String,
    pub source: String,
    pub command: Option<String>,
    pub is_remote: bool,
    pub uses_node: bool,
}

#[derive(Debug, Default, Clone)]
pub struct PluginInventory {
    pub plugins: Vec<DiscoveredPlugin>,
    pub skills: Vec<SkillOrigin>,
    pub duplicate_skills: BTreeMap<String, Vec<String>>,
    pub session_start_hooks: Vec<String>,
    pub mcp_servers: BTreeSet<String>,
    pub mcp_entries: Vec<McpServerEntry>,
    /// Map of domain/stack tag (e.g. "cloudflare", "browser-qa", "rust") -> plugin IDs covering it.
    pub covered_domains: BTreeMap<String, Vec<String>>,
}

/// Conservative per-server token overhead estimate for lazy MCP tool summaries
/// that share Antigravity's 20k customization budget (evicting skills first on overflow).
pub const EST_TOKENS_PER_MCP_SERVER: usize = 350;

impl PluginInventory {
    /// Return all skill names already mounted anywhere (workspace, plugin, global, built-in).
    pub fn all_mounted_skill_names(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for s in &self.skills {
            out.insert(s.name.clone());
        }
        for p in &self.plugins {
            for s in &p.skills {
                out.insert(s.clone());
            }
        }
        out
    }

    /// Return the first active plugin covering `stack_or_domain`, if any (excluding `zing` itself).
    #[cfg(feature = "audit")]
    pub fn plugin_covering_domain(&self, domain: &str) -> Option<&str> {
        let key = normalize_domain_key(domain);
        self.covered_domains.get(&key).and_then(|list| {
            list.iter()
                .find(|id| !id.eq_ignore_ascii_case("zing"))
                .map(String::as_str)
        })
    }

    /// Estimate shared customization-budget tokens consumed by configured MCP servers.
    pub fn estimated_mcp_budget_tokens(&self) -> usize {
        self.mcp_servers.len() * EST_TOKENS_PER_MCP_SERVER
    }

    /// Return runtime/budget warnings for discovered MCP servers (including agy-node -> node fallback).
    pub fn mcp_runtime_warnings(&self) -> Vec<String> {
        self.mcp_runtime_warnings_with(has_node_or_agy_node_runtime())
    }

    fn mcp_runtime_warnings_with(&self, node_available: bool) -> Vec<String> {
        let mut warns = Vec::new();
        if !node_available {
            let node_servers: Vec<&str> = self
                .mcp_entries
                .iter()
                .filter(|e| e.uses_node)
                .map(|e| e.name.as_str())
                .collect();
            if !node_servers.is_empty() {
                warns.push(format!(
                    "Node-based MCP server(s) [{}] require `agy-node` or `node` on PATH (neither found)",
                    node_servers.join(", ")
                ));
            }
        }
        if self.mcp_servers.len() >= 6 {
            warns.push(format!(
                "{} MCP servers configured (~{} tok est. in shared 20k budget; Antigravity evicts skills before MCP tools on overflow)",
                self.mcp_servers.len(),
                self.estimated_mcp_budget_tokens()
            ));
        }
        warns
    }
}

/// Discover all installed Antigravity plugins, skills, hooks, and MCP configs for `workspace`.
pub fn discover_inventory(workspace: &Path) -> PluginInventory {
    let mut inv = PluginInventory::default();
    let home = env::var("HOME").ok().map(PathBuf::from);

    // 1. Workspace customizations (`.agents/`, `.agent/`, `_agents/`, `_agent/`)
    for dir_name in [".agents", ".agent", "_agents", "_agent"] {
        let base = workspace.join(dir_name);
        if !base.is_dir() {
            continue;
        }
        scan_skills_dir(&base.join("skills"), "workspace", &mut inv);
        scan_plugins_dir(&base.join("plugins"), "workspace-plugin", &mut inv);
        scan_hooks_file(&base.join("hooks.json"), "workspace", &mut inv);
        scan_mcp_file(&base.join("mcp_config.json"), &mut inv);
    }
    scan_hooks_file(&workspace.join("hooks.json"), "workspace-root", &mut inv);
    scan_mcp_file(&workspace.join("mcp_config.json"), &mut inv);

    if let Some(ref h) = home {
        // 2. Global Antigravity customizations (`~/.gemini/config/`)
        let gcfg = h.join(".gemini").join("config");
        if gcfg.is_dir() {
            scan_skills_dir(&gcfg.join("skills"), "global", &mut inv);
            scan_plugins_dir(&gcfg.join("plugins"), "global-plugin", &mut inv);
            scan_hooks_file(&gcfg.join("hooks.json"), "global", &mut inv);
            scan_mcp_file(&gcfg.join("mcp_config.json"), &mut inv);
        }

        // 3. Antigravity CLI installed marketplace plugins & built-in skills (`~/.gemini/antigravity-cli/`)
        let agy_dir = h.join(".gemini").join("antigravity-cli");
        if agy_dir.is_dir() {
            scan_plugins_dir(&agy_dir.join("plugins"), "marketplace-plugin", &mut inv);
            scan_skills_dir(&agy_dir.join("builtin").join("skills"), "builtin", &mut inv);
            scan_mcp_dir(&agy_dir.join("mcp"), &mut inv);
            scan_settings_enabled_plugins(&agy_dir.join("settings.json"), &mut inv);
        }
    }

    // 4. Compute duplicate skill collisions across layers
    let mut by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in &inv.skills {
        by_name.entry(s.name.clone()).or_default().push(format!(
            "{} ({})",
            s.layer,
            s.path.display()
        ));
    }
    for p in &inv.plugins {
        for sk in &p.skills {
            by_name
                .entry(sk.clone())
                .or_default()
                .push(format!("plugin:{} ({})", p.id, p.layer));
        }
        for dom in &p.domains {
            let entry = inv.covered_domains.entry(dom.clone()).or_default();
            if !entry.contains(&p.id) {
                entry.push(p.id.clone());
            }
        }
    }
    for (name, origins) in by_name {
        if origins.len() > 1 {
            inv.duplicate_skills.insert(name, origins);
        }
    }

    inv
}

fn scan_skills_dir(dir: &Path, layer: &str, inv: &mut PluginInventory) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if !p.is_dir() {
            continue;
        }
        let skill_md = p.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let fallback_name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        let name = extract_skill_frontmatter_name(&skill_md).unwrap_or(fallback_name);
        inv.skills.push(SkillOrigin {
            name,
            layer: layer.to_string(),
            path: skill_md,
        });
    }
}

fn scan_plugins_dir(dir: &Path, layer: &str, inv: &mut PluginInventory) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if !p.is_dir() {
            continue;
        }
        // Marketplace cache may nest publisher/plugin-name/plugin.json
        if p.join("plugin.json").is_file() || p.join("skills").is_dir() {
            register_plugin_dir(&p, layer, inv);
        } else if let Ok(sub_rd) = fs::read_dir(&p) {
            for sub in sub_rd.flatten() {
                let sp = sub.path();
                if sp.is_dir() && (sp.join("plugin.json").is_file() || sp.join("skills").is_dir()) {
                    register_plugin_dir(&sp, layer, inv);
                }
            }
        }
    }
}

fn register_plugin_dir(p: &Path, layer: &str, inv: &mut PluginInventory) {
    let dir_name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();
    let manifest_path = p.join("plugin.json");
    let manifest_raw = fs::read_to_string(&manifest_path).unwrap_or_default();

    let id = extract_json_string(&manifest_raw, "id")
        .or_else(|| extract_json_string(&manifest_raw, "name"))
        .unwrap_or_else(|| dir_name.clone());
    let name = extract_json_string(&manifest_raw, "name").unwrap_or_else(|| id.clone());
    let desc = extract_json_string(&manifest_raw, "description").unwrap_or_default();

    let mut skills = Vec::new();
    let skills_dir = p.join("skills");
    if let Ok(rd) = fs::read_dir(&skills_dir) {
        for ent in rd.flatten() {
            let sp = ent.path();
            let smd = sp.join("SKILL.md");
            if smd.is_file() {
                let fname = sp
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let sname = extract_skill_frontmatter_name(&smd).unwrap_or(fname);
                if !sname.is_empty() {
                    skills.push(sname);
                }
            }
        }
    }
    skills.sort();

    let mut mcp_servers = Vec::new();
    let mcp_path = p.join("mcp_config.json");
    if let Ok(raw) = fs::read_to_string(&mcp_path) {
        let src = mcp_path.display().to_string();
        for entry in extract_mcp_server_entries(&raw, &src) {
            inv.mcp_servers.insert(entry.name.clone());
            mcp_servers.push(entry.name.clone());
            inv.mcp_entries.push(entry);
        }
    }

    let hooks_path = p.join("hooks.json");
    let has_session_start_hook = fs::read_to_string(&hooks_path)
        .map(|s| s.contains("SessionStart"))
        .unwrap_or(false);
    if has_session_start_hook {
        inv.session_start_hooks
            .push(format!("plugin:{id} ({})", hooks_path.display()));
    }

    let domains = infer_plugin_domains(&id, &name, &desc, &skills, &mcp_servers);

    inv.plugins.push(DiscoveredPlugin {
        id,
        name,
        layer: layer.to_string(),
        path: p.to_path_buf(),
        skills,
        mcp_servers,
        has_session_start_hook,
        domains,
    });
}

fn scan_hooks_file(path: &Path, label: &str, inv: &mut PluginInventory) {
    if let Ok(raw) = fs::read_to_string(path) {
        if raw.contains("SessionStart") {
            inv.session_start_hooks
                .push(format!("{label} ({})", path.display()));
        }
    }
}

fn scan_mcp_file(path: &Path, inv: &mut PluginInventory) {
    if let Ok(raw) = fs::read_to_string(path) {
        let src = path.display().to_string();
        for entry in extract_mcp_server_entries(&raw, &src) {
            inv.mcp_servers.insert(entry.name.clone());
            inv.mcp_entries.push(entry);
        }
    }
}

fn scan_mcp_dir(dir: &Path, inv: &mut PluginInventory) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                inv.mcp_servers.insert(name.to_string());
                let lower = name.to_ascii_lowercase();
                if lower.contains("cdp") || lower.contains("playwright") || lower.contains("chrome")
                {
                    inv.covered_domains
                        .entry("browser-qa".into())
                        .or_default()
                        .push(format!("mcp:{name}"));
                }
            }
        }
    }
}

fn scan_settings_enabled_plugins(path: &Path, inv: &mut PluginInventory) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    // Lightweight scan for `"plugin-id": true` entries inside settings.json
    let Some(pos) = raw.find("\"enabledPlugins\"") else {
        return;
    };
    let rest = &raw[pos..];
    let Some(open) = rest.find('{') else {
        return;
    };
    let mut depth = 0usize;
    let mut end = rest.len();
    for (i, ch) in rest[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = open + i + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    let block = &rest[open..end];
    for line in block.lines() {
        let t = line.trim();
        if !t.contains(": true") {
            continue;
        }
        if let Some(q1) = t.find('"') {
            if let Some(q2) = t[q1 + 1..].find('"') {
                let pid = &t[q1 + 1..q1 + 1 + q2];
                if !inv.plugins.iter().any(|p| p.id == pid) {
                    let domains = infer_plugin_domains(pid, pid, "", &[], &[]);
                    inv.plugins.push(DiscoveredPlugin {
                        id: pid.to_string(),
                        name: pid.to_string(),
                        layer: "settings-enabled".to_string(),
                        path: path.to_path_buf(),
                        skills: vec![],
                        mcp_servers: vec![],
                        has_session_start_hook: false,
                        domains,
                    });
                }
            }
        }
    }
}

fn infer_plugin_domains(
    id: &str,
    name: &str,
    desc: &str,
    skills: &[String],
    mcps: &[String],
) -> BTreeSet<String> {
    let mut hay = format!("{id} {name} {desc}");
    for s in skills {
        hay.push(' ');
        hay.push_str(s);
    }
    for m in mcps {
        hay.push(' ');
        hay.push_str(m);
    }
    let low = hay.to_ascii_lowercase();
    let mut domains = BTreeSet::new();

    let rules: &[(&str, &[&str])] = &[
        (
            "browser-qa",
            &[
                "chrome-devtools",
                "playwright",
                "papz",
                "cdp-mcp",
                "puppeteer",
            ],
        ),
        ("cloudflare", &["cloudflare"]),
        ("github", &["github"]),
        ("flutter-dart", &["flutter", "dart"]),
        ("android", &["android", "jetpack-compose", "kotlin-android"]),
        ("rust", &["rust-standards", "cargo-"]),
        ("php", &["php-standards", "laravel", "symfony"]),
        ("python", &["python-standards", "ruff", "pytest"]),
        (
            "sql-database",
            &["sql-database", "postgres", "mariadb", "sqlite"],
        ),
        ("web-spa", &["react", "nextjs", "typescript-react", "figma"]),
        ("linux-web-hardening", &["hardening", "apache-isolation"]),
        ("gemini-api", &["gemini-api"]),
    ];

    for (dom, needles) in rules {
        if needles.iter().any(|n| low.contains(n)) {
            domains.insert((*dom).to_string());
        }
    }
    domains
}

#[cfg(feature = "audit")]
fn normalize_domain_key(s: &str) -> String {
    match s {
        "apache-isolation" => "linux-web-hardening".to_string(),
        other => other.to_ascii_lowercase(),
    }
}

fn extract_skill_frontmatter_name(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let mut in_fm = false;
    for (idx, line) in raw.lines().enumerate() {
        let t = line.trim();
        if idx == 0 && t == "---" {
            in_fm = true;
            continue;
        }
        if in_fm {
            if t == "---" {
                break;
            }
            if let Some(rest) = t.strip_prefix("name:") {
                let val = rest.trim().trim_matches('"').trim_matches('\'');
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn extract_json_string(raw: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = raw.find(&needle)?;
    let rest = &raw[pos + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    if !after.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for ch in after[1..].chars() {
        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => return Some(out),
            c => out.push(c),
        }
    }
    None
}

fn extract_mcp_server_entries(raw: &str, source: &str) -> Vec<McpServerEntry> {
    let Some(pos) = raw.find("\"mcpServers\"") else {
        return vec![];
    };
    let rest = &raw[pos..];
    let Some(open) = rest.find('{') else {
        return vec![];
    };
    let mut out = Vec::new();
    let mut depth = 0usize;
    let bytes = rest.as_bytes();
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            b'"' if depth == 1 => {
                let start = i + 1;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                if i < bytes.len() {
                    let key = &rest[start..i];
                    let after = &rest[i + 1..];
                    let trimmed = after.trim_start();
                    if let Some(after_colon) = trimmed.strip_prefix(':') {
                        let val_slice = after_colon.trim_start();
                        let block = extract_balanced_object(val_slice).unwrap_or("");
                        let command = extract_json_string(block, "command");
                        let is_remote = extract_json_string(block, "url").is_some()
                            || extract_json_string(block, "serverUrl").is_some();
                        let uses_node = command.as_deref().is_some_and(command_uses_node);
                        out.push(McpServerEntry {
                            name: key.to_string(),
                            source: source.to_string(),
                            command,
                            is_remote,
                            uses_node,
                        });
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn extract_balanced_object(s: &str) -> Option<&str> {
    if !s.starts_with('{') {
        return None;
    }
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
        } else {
            match b {
                b'"' => in_str = true,
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(&s[..=i]);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn command_uses_node(cmd: &str) -> bool {
    let first = cmd.split_whitespace().next().unwrap_or("");
    let base = Path::new(first)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(first)
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "node" | "node.exe" | "npx" | "npx.cmd" | "agy-node" | "agy-node.exe"
    ) || base.ends_with(".js")
        || base.ends_with(".mjs")
        || base.ends_with(".cjs")
}

/// Check whether `agy-node` (Antigravity bundled/managed runtime) or fallback `node` exists on PATH.
pub fn has_node_or_agy_node_runtime() -> bool {
    let candidates: &[&str] = if cfg!(windows) {
        &["agy-node.exe", "node.exe", "agy-node", "node"]
    } else {
        &["agy-node", "node"]
    };
    if let Ok(home) = env::var("HOME") {
        let agy_bin = PathBuf::from(home).join(".gemini/antigravity-cli/bin");
        for bin in candidates {
            if agy_bin.join(bin).is_file() {
                return true;
            }
        }
    }
    if let Some(path_os) = env::var_os("PATH") {
        for dir in env::split_paths(&path_os) {
            for bin in candidates {
                if dir.join(bin).is_file() {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
fn extract_mcp_server_names(raw: &str) -> Vec<String> {
    extract_mcp_server_entries(raw, "test")
        .into_iter()
        .map(|e| e.name)
        .collect()
}

/// CLI entrypoint for `zing plugins [--json | --ai] [--top <N>] [project_dir]`.
pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut as_json = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut target: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("plugins", msg, None);
                        } else {
                            eprintln!("zing plugins: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "-h" | "--help" => {
                eprintln!("Usage: zing plugins [--json | --ai] [--top <N>] [project_dir]");
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                if ai_early {
                    ai::eprint_err(
                        "plugins",
                        &format!("unknown option '{other}'"),
                        Some("run 'zing plugins --help'"),
                    );
                } else {
                    eprintln!("zing plugins: unknown option '{other}'");
                }
                return ExitCode::from(2);
            }
            other => target = Some(PathBuf::from(other)),
        }
        i += 1;
    }
    let root = target
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let inv = discover_inventory(&root);

    if as_ai {
        print!("{}", render_ai_plugins(&inv, top));
        return ExitCode::SUCCESS;
    }
    if as_json {
        print_json(&root, &inv);
        return ExitCode::SUCCESS;
    }

    println!("[zing plugins] {}", root.display());
    println!(
        "  Plugins discovered: {}  |  Mounted skills: {}  |  MCP servers: {}  |  SessionStart hooks: {}",
        inv.plugins.len(),
        inv.skills.len(),
        inv.mcp_servers.len(),
        inv.session_start_hooks.len()
    );
    if !inv.plugins.is_empty() {
        println!("  Active Plugins:");
        for p in &inv.plugins {
            let doms = if p.domains.is_empty() {
                "-".to_string()
            } else {
                p.domains.iter().cloned().collect::<Vec<_>>().join(", ")
            };
            println!(
                "    - {} [{}] skills={} mcps={} domains=[{}] ({})",
                p.id,
                p.layer,
                p.skills.len(),
                p.mcp_servers.len(),
                doms,
                p.path.display()
            );
        }
    }
    if !inv.duplicate_skills.is_empty() {
        println!(
            "  Skill Collisions / Overrides ({}):",
            inv.duplicate_skills.len()
        );
        for (name, origins) in &inv.duplicate_skills {
            println!("    ! {name}: {}", origins.join(" vs "));
        }
    } else {
        println!("  Skill Collisions: none");
    }
    if inv.session_start_hooks.len() > 1 {
        println!("  [WARN] Multiple SessionStart hooks detected (context bloat risk):");
        for h in &inv.session_start_hooks {
            println!("    - {h}");
        }
    }
    if !inv.mcp_servers.is_empty() {
        println!(
            "  MCP Budget Note: {} server(s) (~{} tok est. in shared 20k budget; skills evict before MCP tools)",
            inv.mcp_servers.len(),
            inv.estimated_mcp_budget_tokens()
        );
    }
    for warn in inv.mcp_runtime_warnings() {
        println!("  [WARN] {warn}");
    }
    ExitCode::SUCCESS
}

fn json_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn print_json(root: &Path, inv: &PluginInventory) {
    print!(
        "{{\"workspace\":{},\"plugins\":[",
        json_esc(&root.display().to_string())
    );
    for (i, p) in inv.plugins.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        print!(
            "{{\"id\":{},\"name\":{},\"layer\":{},\"skills\":[",
            json_esc(&p.id),
            json_esc(&p.name),
            json_esc(&p.layer)
        );
        for (j, s) in p.skills.iter().enumerate() {
            if j > 0 {
                print!(",");
            }
            print!("{}", json_esc(s));
        }
        print!("],\"domains\":[");
        for (j, d) in p.domains.iter().enumerate() {
            if j > 0 {
                print!(",");
            }
            print!("{}", json_esc(d));
        }
        print!(
            "],\"has_session_start_hook\":{}}}",
            p.has_session_start_hook
        );
    }
    print!("],\"mounted_skills\":[");
    for (i, s) in inv.all_mounted_skill_names().iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        print!("{}", json_esc(s));
    }
    print!("],\"duplicate_skills\":{{");
    for (i, (k, v)) in inv.duplicate_skills.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        print!("{}:[", json_esc(k));
        for (j, o) in v.iter().enumerate() {
            if j > 0 {
                print!(",");
            }
            print!("{}", json_esc(o));
        }
        print!("]");
    }
    print!("}},\"covered_domains\":{{");
    for (i, (k, v)) in inv.covered_domains.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        print!("{}:[", json_esc(k));
        for (j, o) in v.iter().enumerate() {
            if j > 0 {
                print!(",");
            }
            print!("{}", json_esc(o));
        }
        print!("]");
    }
    print!("}},\"session_start_hooks\":[");
    for (i, h) in inv.session_start_hooks.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        print!("{}", json_esc(h));
    }
    println!("]}}");
}

fn render_ai_plugins(inv: &PluginInventory, top: Option<usize>) -> String {
    let mut warns: Vec<(&str, String)> = Vec::new();
    if inv.session_start_hooks.len() > 1 {
        warns.push((
            "hook",
            format!(
                "{} SessionStart hooks active (double-inject risk)",
                inv.session_start_hooks.len()
            ),
        ));
    }
    for w in inv.mcp_runtime_warnings() {
        warns.push(("mcp", w));
    }

    let mut out = String::new();
    ai::write_header(
        &mut out,
        "plugins",
        &[
            ("plugins", inv.plugins.len().to_string()),
            ("skills", inv.skills.len().to_string()),
            ("mcps", inv.mcp_servers.len().to_string()),
            ("mcp_est_tok", inv.estimated_mcp_budget_tokens().to_string()),
            ("hooks", inv.session_start_hooks.len().to_string()),
            ("collisions", inv.duplicate_skills.len().to_string()),
            ("warns", warns.len().to_string()),
        ],
    );

    if !inv.plugins.is_empty() {
        let total = inv.plugins.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(
            &mut out,
            "plugins",
            shown,
            total,
            None,
            &["id", "layer", "skills", "mcps", "domains", "path"],
        );
        for p in inv.plugins.iter().take(shown) {
            let sk = p.skills.len().to_string();
            let mc = p.mcp_servers.len().to_string();
            let doms = p.domains.iter().cloned().collect::<Vec<_>>().join(",");
            let path_s = p.path.display().to_string();
            ai::write_row(
                &mut out,
                &[
                    (&p.id, 32),
                    (&p.layer, 20),
                    (&sk, 0),
                    (&mc, 0),
                    (&doms, 48),
                    (&path_s, ai::PATH_CAP),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }

    if !inv.duplicate_skills.is_empty() {
        let total = inv.duplicate_skills.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(
            &mut out,
            "collisions",
            shown,
            total,
            None,
            &["skill", "origins"],
        );
        for (name, origins) in inv.duplicate_skills.iter().take(shown) {
            let joined = origins.join(" vs ");
            ai::write_row(&mut out, &[(name, 40), (&joined, ai::TEXT_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }

    if !warns.is_empty() {
        let total = warns.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(&mut out, "warnings", shown, total, None, &["kind", "msg"]);
        for (kind, msg) in warns.iter().take(shown) {
            ai::write_row(&mut out, &[(kind, 16), (msg, ai::TEXT_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_plugin_domains_and_extracts_mcp_names() {
        let doms = infer_plugin_domains(
            "chrome-devtools-plugin",
            "Chrome DevTools",
            "Playwright and Chrome DevTools automation",
            &[],
            &["chrome-devtools".into()],
        );
        assert!(doms.contains("browser-qa"));

        let mcp_json = r#"{"mcpServers": {"papz": {"command": "papz"}, "github": {"command": "npx", "args": ["-y", "gh-mcp"]}, "cloud": {"url": "https://mcp.example.com"}}}"#;
        let names = extract_mcp_server_names(mcp_json);
        assert_eq!(names, vec!["papz", "github", "cloud"]);

        let entries = extract_mcp_server_entries(mcp_json, "mcp_config.json");
        assert_eq!(entries.len(), 3);
        assert!(!entries[0].uses_node);
        assert!(entries[1].uses_node);
        assert!(entries[2].is_remote);

        let mut inv = PluginInventory {
            mcp_entries: entries,
            ..Default::default()
        };
        for n in &names {
            inv.mcp_servers.insert(n.clone());
        }
        let warns = inv.mcp_runtime_warnings_with(false);
        assert_eq!(warns.len(), 1);
        assert!(warns[0].contains("github"));
        assert!(inv.mcp_runtime_warnings_with(true).is_empty());

        let ai_out = render_ai_plugins(&inv, None);
        assert!(ai_out.starts_with("@zing cmd=plugins plugins=0 skills=0 mcps=3 "));
    }
}
