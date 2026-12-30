//! Zero-dependency Markdown knowledge-base lookup (`zing kb`) with pluggable `backend_cmd`.
//!
//! Reads `<user_config_dir>/kb.toml`. When `backend_cmd` is configured (and `--builtin` is not
//! passed), delegates to the external indexer with `ZING_KB_SOURCES` and `ZING_KB_INDEX`, falling
//! back to the built-in identifier-aware BM25 engine if the external binary is not found.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::ai;
use crate::config::{
    expand_tilde, parse_toml_string, parse_toml_string_array, strip_inline_comment, user_cache_dir,
    user_config_dir, user_home_dir,
};

const DEFAULT_TTL_DAYS: i64 = 180;
const AUTO_FULL_TOKEN_LIMIT: usize = 400;
const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;

#[derive(Debug, Default, Clone)]
pub struct KbConfig {
    pub sources: Vec<PathBuf>,
    pub backend_cmd: Option<String>,
    pub index_path: Option<PathBuf>,
    pub default_ttl_days: i64,
}

#[derive(Debug, Clone)]
struct Section {
    heading: String,
    level: u8,
    start_line: usize,
    end_line: usize,
    body: String,
    est_tokens: usize,
}

#[derive(Debug, Clone)]
struct KbDoc {
    id: String,
    path: PathBuf,
    title: String,
    category: String,
    tags: Vec<String>,
    os: Vec<String>,
    verified_at: Option<String>,
    freshness_days: i64,
    summary: String,
    refs: Vec<String>,
    source_convs: Vec<String>,
    body: String,
    est_tokens: usize,
    sections: Vec<Section>,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut use_builtin = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut config_override: Option<PathBuf> = None;
    let mut forwarded = Vec::with_capacity(args.len());

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--builtin" => {
                use_builtin = true;
                i += 1;
            }
            "--ai" => {
                as_ai = true;
                i += 1;
            }
            "--top" => {
                match ai::parse_top(args.get(i + 1)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("kb", msg, None);
                        } else {
                            eprintln!("zing kb: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
                i += 2;
            }
            "--config" => {
                let Some(p) = args.get(i + 1) else {
                    if ai_early {
                        ai::eprint_err("kb", "--config requires a file path", None);
                    } else {
                        eprintln!("zing kb: --config requires a file path");
                    }
                    return ExitCode::from(2);
                };
                config_override = Some(expand_tilde(p));
                i += 2;
            }
            other => {
                forwarded.push(other.to_string());
                i += 1;
            }
        }
    }

    if forwarded.is_empty() || matches!(forwarded[0].as_str(), "-h" | "--help" | "help") {
        if forwarded.is_empty() && as_ai {
            ai::eprint_err(
                "kb",
                "missing subcommand",
                Some("use search|status|tags|stale|refs|harvest"),
            );
            return ExitCode::from(2);
        }
        print_usage();
        return if forwarded.is_empty() {
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        };
    }

    let cfg_path = config_override
        .or_else(|| env::var("ZING_KB_CONFIG").ok().map(|s| expand_tilde(&s)))
        .or_else(|| user_config_dir().map(|d| d.join("kb.toml")));

    // 0. Zero-token local transcript research harvester bypasses external backend_cmd.
    if forwarded[0] == "harvest" {
        return cmd_harvest(&forwarded[1..], cfg_path.as_deref(), as_ai, top);
    }

    let cfg = load_kb_config(cfg_path.as_deref());

    // 1. Delegate to configured external backend unless --builtin or --ai was requested.
    if !use_builtin && !as_ai {
        if let Some(ref cmd_str) = cfg.backend_cmd {
            if let Some(code) = try_delegate_backend(cmd_str, &cfg, cfg_path.as_deref(), &forwarded)
            {
                return code;
            }
        }
    }

    // 2. Run zero-dependency built-in Markdown BM25 engine.
    let docs = load_all_docs(&cfg.sources, cfg.default_ttl_days);
    let today = current_epoch_day();

    match forwarded[0].as_str() {
        "index" => {
            let section_count: usize = docs.iter().map(|d| d.sections.len()).sum();
            let unique_tags: HashSet<&str> = docs
                .iter()
                .flat_map(|d| d.tags.iter().map(String::as_str))
                .collect();
            if as_ai {
                let mut out = String::new();
                ai::write_header(
                    &mut out,
                    "kb",
                    &[
                        ("sub", "index".to_string()),
                        ("mode", "builtin".to_string()),
                        ("docs", docs.len().to_string()),
                        ("sections", section_count.to_string()),
                        ("tags", unique_tags.len().to_string()),
                    ],
                );
                print!("{out}");
            } else {
                println!(
                    "indexed {} docs ({} sections, {} tags) [mode: builtin]",
                    docs.len(),
                    section_count,
                    unique_tags.len()
                );
            }
            ExitCode::SUCCESS
        }
        "status" => {
            if as_ai {
                print!("{}", render_status_ai(&docs, &cfg, today, top));
            } else {
                let section_count: usize = docs.iter().map(|d| d.sections.len()).sum();
                println!("mode:    builtin");
                println!(
                    "config:  {}",
                    cfg_path
                        .as_deref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "<none>".to_string())
                );
                println!(
                    "backend: {}",
                    cfg.backend_cmd.as_deref().unwrap_or("<builtin>")
                );
                println!(
                    "index:   {}",
                    cfg.index_path
                        .as_deref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "<none>".to_string())
                );
                println!(
                    "sources: {}",
                    cfg.sources
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                println!("docs:    {} ({} sections)", docs.len(), section_count);
            }
            ExitCode::SUCCESS
        }
        "tags" => {
            if as_ai {
                print!("{}", render_tags_ai(&docs, top));
            } else {
                cmd_tags(&docs);
            }
            ExitCode::SUCCESS
        }
        "search" => cmd_search(&docs, &forwarded[1..], today, as_ai, top),
        "peek" => cmd_peek(&docs, &forwarded[1..], today),
        "get" => cmd_get(&docs, &forwarded[1..], today),
        "refs" => cmd_refs(&docs, &forwarded[1..], as_ai, top),
        "stale" => cmd_stale(&docs, &forwarded[1..], today, as_ai, top),
        other => {
            if as_ai {
                ai::eprint_err(
                    "kb",
                    &format!("unknown subcommand '{other}'"),
                    Some("use search|status|tags|stale|refs|harvest"),
                );
            } else {
                eprintln!("zing kb: unknown subcommand '{other}'");
                print_usage();
            }
            ExitCode::from(2)
        }
    }
}

fn print_usage() {
    eprintln!(
        "\
USAGE:
  zing kb [--builtin] [--config <kb.toml>] [--ai] [--top <N>] <subcommand> [args...]

SUBCOMMANDS:
  index                                   Scan/sync configured Markdown sources
  search [--tag <t>] [--cat <c>] [--os <o>] [--limit <N>] [--stale-only] <query...>
  tags                                    List categories and tags with doc counts
  peek <id>                               Print Level-0 card (summary + section line ranges)
  get <id> [--section <name> | --full]    Read a single section slice or full document
  refs <id>                               Print referenced source docs and check existence
  stale [--days <N>]                      List docs exceeding freshness TTL or unverified
  status                                  Show active KB config, backend, and counts
  harvest [--days <N>] [--min-web <N>] [--limit <N>] [--all] [--include-captured] [--json] [--brain-dir <dir>]
                                          Extract research-only shortlist from logs (0 LLM tokens)"
    );
}

fn load_kb_config(path: Option<&Path>) -> KbConfig {
    let mut cfg = KbConfig {
        default_ttl_days: DEFAULT_TTL_DAYS,
        ..KbConfig::default()
    };
    let Some(p) = path else {
        return cfg;
    };
    let Ok(raw) = fs::read_to_string(p) else {
        return cfg;
    };
    for line in raw.lines() {
        let clean = strip_inline_comment(line).trim();
        if clean.is_empty() || clean.starts_with('[') {
            continue;
        }
        let Some((k, v)) = clean.split_once('=') else {
            continue;
        };
        match k.trim() {
            "sources" | "source" => {
                for item in parse_toml_string_array(v.trim()) {
                    let expanded = expand_tilde(&item);
                    if !cfg.sources.contains(&expanded) {
                        cfg.sources.push(expanded);
                    }
                }
            }
            "backend_cmd" => {
                if let Some(s) = parse_toml_string(v.trim()).filter(|s| !s.is_empty()) {
                    cfg.backend_cmd = Some(s);
                }
            }
            "index_path" => {
                if let Some(s) = parse_toml_string(v.trim()).filter(|s| !s.is_empty()) {
                    cfg.index_path = Some(expand_tilde(&s));
                }
            }
            "default_ttl_days" => {
                if let Ok(n) = v.trim().parse::<i64>() {
                    cfg.default_ttl_days = n.max(1);
                }
            }
            _ => {}
        }
    }
    if cfg.index_path.is_none() {
        cfg.index_path = user_cache_dir().map(|d| d.join("kb.idx"));
    }
    cfg
}

fn split_command_line(cmd: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for ch in cmd.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_ascii_whitespace() && !in_single && !in_double => {
                if !cur.is_empty() {
                    parts.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

fn try_delegate_backend(
    cmd_str: &str,
    cfg: &KbConfig,
    cfg_path: Option<&Path>,
    forwarded: &[String],
) -> Option<ExitCode> {
    let parts = split_command_line(cmd_str);
    let (prog, base_args) = parts.split_first()?;
    let mut cmd = Command::new(prog);
    cmd.args(base_args);
    cmd.args(forwarded);
    if !cfg.sources.is_empty() {
        if let Ok(joined) = env::join_paths(&cfg.sources) {
            cmd.env("ZING_KB_SOURCES", joined);
        }
    }
    if let Some(ref idx) = cfg.index_path {
        cmd.env("ZING_KB_INDEX", idx);
    }
    if let Some(cp) = cfg_path {
        cmd.env("ZING_KB_CONFIG", cp);
    }
    match cmd.status() {
        Ok(status) => {
            let code = status.code().unwrap_or(1).clamp(0, 255) as u8;
            Some(ExitCode::from(code))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            eprintln!("zing kb: backend '{prog}' not found; falling back to built-in engine");
            None
        }
        Err(err) => {
            eprintln!("zing kb: failed to run backend '{prog}': {err}");
            Some(ExitCode::FAILURE)
        }
    }
}

fn load_all_docs(sources: &[PathBuf], default_ttl_days: i64) -> Vec<KbDoc> {
    let mut files = Vec::new();
    for root in sources {
        if root.is_dir() {
            collect_md_files(root, root, &mut files);
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));

    let mut docs = Vec::with_capacity(files.len());
    for (root, path) in files {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let id = rel.strip_suffix(".md").unwrap_or(&rel).to_string();
        docs.push(parse_kb_doc(id, path, &raw, default_ttl_days));
    }
    docs
}

fn collect_md_files(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if matches!(name.as_str(), ".git" | "target" | "node_modules" | ".hg") {
                continue;
            }
            collect_md_files(root, &path, out);
        } else if name.ends_with(".md") && !name.eq_ignore_ascii_case("README.md") {
            out.push((root.to_path_buf(), path));
        }
    }
}

fn parse_kb_doc(id: String, path: PathBuf, raw: &str, default_ttl_days: i64) -> KbDoc {
    let lines: Vec<&str> = raw.lines().collect();
    let (fm_end, fm_map, fm_lists) = parse_frontmatter(&lines);

    let default_cat = id
        .split('/')
        .next()
        .filter(|_| id.contains('/'))
        .unwrap_or("general")
        .to_string();
    let title = fm_map
        .get("title")
        .cloned()
        .or_else(|| {
            lines[fm_end..]
                .iter()
                .find_map(|l| l.strip_prefix("# ").map(|s| s.trim().to_string()))
        })
        .unwrap_or_else(|| id.clone());
    let category = fm_map
        .get("category")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or(default_cat);
    let tags = fm_lists.get("tags").cloned().unwrap_or_default();
    let os = fm_lists.get("os").cloned().unwrap_or_default();
    let verified_at = fm_map.get("verified_at").cloned().filter(|s| !s.is_empty());
    let freshness_days = fm_map
        .get("freshness_days")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(default_ttl_days);
    let mut refs = fm_lists.get("refs").cloned().unwrap_or_default();
    let mut source_convs: Vec<String> = Vec::new();
    for raw_sc in fm_map
        .get("source_conv")
        .into_iter()
        .chain(fm_lists.get("source_conv").into_iter().flatten())
        .chain(fm_lists.get("source_convs").into_iter().flatten())
    {
        let norm = raw_sc.trim().to_ascii_lowercase();
        if !norm.is_empty() && !source_convs.contains(&norm) {
            source_convs.push(norm);
        }
    }

    let body_lines = &lines[fm_end..];
    let body = body_lines.join("\n");
    let sections = parse_sections(&lines, fm_end);

    for r in extract_markdown_links(&body) {
        if !refs.contains(&r) {
            refs.push(r);
        }
    }

    let summary = fm_map
        .get("summary")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| derive_summary(body_lines));
    let est_tokens = body.len().div_ceil(4);

    KbDoc {
        id,
        path,
        title,
        category,
        tags,
        os,
        verified_at,
        freshness_days,
        summary,
        refs,
        source_convs,
        body,
        est_tokens,
        sections,
    }
}

fn parse_frontmatter(
    lines: &[&str],
) -> (usize, HashMap<String, String>, HashMap<String, Vec<String>>) {
    let mut scalars = HashMap::new();
    let mut lists: HashMap<String, Vec<String>> = HashMap::new();
    if lines.first().map(|s| s.trim()) != Some("---") {
        return (0, scalars, lists);
    }
    let Some(close_idx) = lines.iter().skip(1).position(|s| s.trim() == "---") else {
        return (0, scalars, lists);
    };
    let end = close_idx + 1;
    let mut current_list_key: Option<String> = None;
    let mut current_folded_key: Option<String> = None;

    for line in &lines[1..end] {
        let is_indented = line.starts_with(' ') || line.starts_with('\t');
        let trimmed = line.trim();
        if let Some(ref fkey) = current_folded_key {
            if is_indented {
                if !trimmed.is_empty() {
                    let entry = scalars.entry(fkey.clone()).or_default();
                    if !entry.is_empty() {
                        entry.push(' ');
                    }
                    entry.push_str(trimmed);
                }
                continue;
            }
            current_folded_key = None;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some(ref key) = current_list_key {
                let clean = unquote(item.trim());
                if !clean.is_empty() {
                    lists.entry(key.clone()).or_default().push(clean);
                }
            }
            continue;
        }
        current_list_key = None;
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if val.is_empty() {
            current_list_key = Some(key);
        } else if matches!(val, ">-" | ">" | "|-" | "|") {
            current_folded_key = Some(key);
        } else if val.starts_with('[') && val.ends_with(']') {
            let items: Vec<String> = val[1..val.len() - 1]
                .split(',')
                .map(|s| unquote(s.trim()))
                .filter(|s| !s.is_empty())
                .collect();
            lists.insert(key, items);
        } else {
            scalars.insert(key, unquote(val));
        }
    }
    (end + 1, scalars, lists)
}

fn unquote(s: &str) -> String {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn derive_summary(body_lines: &[&str]) -> String {
    let mut in_fence = false;
    for line in body_lines {
        let t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.is_empty() || t.starts_with('#') || t.starts_with('|') {
            continue;
        }
        let cleaned = t.trim_start_matches('>').trim();
        if !cleaned.is_empty() {
            return truncate_chars(cleaned, 160);
        }
    }
    String::new()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

fn parse_sections(lines: &[&str], fm_end: usize) -> Vec<Section> {
    let mut heads: Vec<(usize, u8, String)> = Vec::new();
    let mut in_fence = false;

    for (idx, line) in lines.iter().enumerate().skip(fm_end) {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            heads.push((idx + 1, 3, rest.trim().to_string()));
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            heads.push((idx + 1, 2, rest.trim().to_string()));
        }
    }

    let total_lines = lines.len();
    let mut sections = Vec::with_capacity(heads.len());
    for (i, (start_line, level, heading)) in heads.iter().enumerate() {
        let end_line = heads
            .get(i + 1)
            .map(|(next_start, _, _)| next_start.saturating_sub(1))
            .unwrap_or(total_lines)
            .max(*start_line);
        let slice = &lines[start_line.saturating_sub(1)..end_line.min(total_lines)];
        let body = slice.join("\n");
        let est_tokens = body.len().div_ceil(4);
        sections.push(Section {
            heading: heading.clone(),
            level: *level,
            start_line: *start_line,
            end_line,
            body,
            est_tokens,
        });
    }
    sections
}

fn extract_markdown_links(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b']' && bytes[i + 1] == b'(' {
            if let Some(rel_end) = body[i + 2..].find(')') {
                let raw_target = body[i + 2..i + 2 + rel_end].trim();
                let target = raw_target.split('#').next().unwrap_or("").trim();
                if !target.is_empty()
                    && !target.starts_with("http://")
                    && !target.starts_with("https://")
                    && !target.starts_with("mailto:")
                    && !out.iter().any(|x| x == target)
                {
                    out.push(target.to_string());
                }
                i = i + 2 + rel_end + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn cmd_tags(docs: &[KbDoc]) {
    let mut cats: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tags: BTreeMap<&str, usize> = BTreeMap::new();
    for doc in docs {
        *cats.entry(&doc.category).or_default() += 1;
        for t in &doc.tags {
            *tags.entry(t.as_str()).or_default() += 1;
        }
    }
    println!("categories ({}):", cats.len());
    let mut cat_list: Vec<_> = cats.into_iter().collect();
    cat_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (c, n) in cat_list {
        println!("  {c}: {n}");
    }
    println!("tags ({}):", tags.len());
    let mut tag_list: Vec<_> = tags.into_iter().collect();
    tag_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (t, n) in tag_list {
        println!("  {t}: {n}");
    }
}

fn render_status_ai(docs: &[KbDoc], cfg: &KbConfig, today: i64, top: Option<usize>) -> String {
    let section_count: usize = docs.iter().map(|d| d.sections.len()).sum();
    let unique_tags: HashSet<&str> = docs
        .iter()
        .flat_map(|d| d.tags.iter().map(String::as_str))
        .collect();
    let stale_count = docs.iter().filter(|d| is_stale(d, today, None)).count();

    let mut out = String::new();
    ai::write_header(
        &mut out,
        "kb",
        &[
            ("sub", "status".to_string()),
            ("mode", "builtin".to_string()),
            ("docs", docs.len().to_string()),
            ("sections", section_count.to_string()),
            ("tags", unique_tags.len().to_string()),
            ("stale", stale_count.to_string()),
            ("sources", cfg.sources.len().to_string()),
        ],
    );
    if !cfg.sources.is_empty() {
        let total = cfg.sources.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(&mut out, "sources", shown, total, None, &["path"]);
        for src in cfg.sources.iter().take(shown) {
            let s = src.display().to_string();
            ai::write_row(&mut out, &[(&s, ai::PATH_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    out
}

fn render_tags_ai(docs: &[KbDoc], top: Option<usize>) -> String {
    let mut cats: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tags: BTreeMap<&str, usize> = BTreeMap::new();
    for doc in docs {
        *cats.entry(&doc.category).or_default() += 1;
        for t in &doc.tags {
            *tags.entry(t.as_str()).or_default() += 1;
        }
    }
    let mut cat_list: Vec<_> = cats.into_iter().collect();
    cat_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let mut tag_list: Vec<_> = tags.into_iter().collect();
    tag_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

    let mut out = String::new();
    ai::write_header(
        &mut out,
        "kb",
        &[
            ("sub", "tags".to_string()),
            ("docs", docs.len().to_string()),
            ("cats", cat_list.len().to_string()),
            ("tags", tag_list.len().to_string()),
        ],
    );
    if !cat_list.is_empty() {
        let total = cat_list.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(
            &mut out,
            "categories",
            shown,
            total,
            None,
            &["category", "docs"],
        );
        for (c, n) in cat_list.iter().take(shown) {
            let n_s = n.to_string();
            ai::write_row(&mut out, &[(c, 48), (&n_s, 0)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    if !tag_list.is_empty() {
        let total = tag_list.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(&mut out, "tags", shown, total, None, &["tag", "docs"]);
        for (t, n) in tag_list.iter().take(shown) {
            let n_s = n.to_string();
            ai::write_row(&mut out, &[(t, 48), (&n_s, 0)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    out
}

fn render_search_ai(
    query: &str,
    docs_total: usize,
    scored: &[(f64, &KbDoc)],
    today: i64,
    limit: usize,
) -> String {
    let total = scored.len();
    let shown = if limit == 0 { total } else { total.min(limit) };
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "kb",
        &[
            ("sub", "search".to_string()),
            ("mode", "builtin".to_string()),
            ("query", query.to_string()),
            ("hits", total.to_string()),
            ("docs", docs_total.to_string()),
        ],
    );
    if total > 0 {
        ai::write_section(
            &mut out,
            "hits",
            shown,
            total,
            None,
            &["id", "score", "cat", "fresh", "tok", "title", "summary"],
        );
        for &(score, doc) in scored.iter().take(shown) {
            let score_s = ai::round2(score);
            let fresh = freshness_short(doc, today);
            let tok_s = doc.est_tokens.to_string();
            ai::write_row(
                &mut out,
                &[
                    (&doc.id, ai::PATH_CAP),
                    (&score_s, 0),
                    (&doc.category, 32),
                    (&fresh, 24),
                    (&tok_s, 0),
                    (&doc.title, 64),
                    (&doc.summary, ai::TEXT_CAP),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total} | --cat <cat>"),
        );
    }
    out
}

fn freshness_short(doc: &KbDoc, today: i64) -> String {
    match doc.verified_at.as_deref().and_then(parse_iso_day) {
        Some(day) => {
            let age = (today - day).max(0);
            if age > doc.freshness_days {
                format!("stale:{age}d")
            } else {
                format!("fresh:{age}d")
            }
        }
        None => "unverified".to_string(),
    }
}

fn cmd_search(
    docs: &[KbDoc],
    args: &[String],
    today: i64,
    as_ai: bool,
    top: Option<usize>,
) -> ExitCode {
    let mut tag_filter: Option<String> = None;
    let mut cat_filter: Option<String> = None;
    let mut os_filter: Option<String> = None;
    let mut limit: usize = 10;
    let mut explicit_limit = false;
    let mut stale_only = false;
    let mut query_parts = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tag" => {
                let Some(v) = args.get(i + 1) else {
                    if as_ai {
                        ai::eprint_err("kb search", "--tag requires a value", None);
                    } else {
                        eprintln!("zing kb search: --tag requires a value");
                    }
                    return ExitCode::from(2);
                };
                tag_filter = Some(v.to_ascii_lowercase());
                i += 2;
            }
            "--cat" => {
                let Some(v) = args.get(i + 1) else {
                    if as_ai {
                        ai::eprint_err("kb search", "--cat requires a value", None);
                    } else {
                        eprintln!("zing kb search: --cat requires a value");
                    }
                    return ExitCode::from(2);
                };
                cat_filter = Some(v.to_ascii_lowercase());
                i += 2;
            }
            "--os" => {
                let Some(v) = args.get(i + 1) else {
                    if as_ai {
                        ai::eprint_err("kb search", "--os requires a value", None);
                    } else {
                        eprintln!("zing kb search: --os requires a value");
                    }
                    return ExitCode::from(2);
                };
                os_filter = Some(v.to_ascii_lowercase());
                i += 2;
            }
            "--limit" => {
                let Some(v) = args.get(i + 1).and_then(|s| s.parse::<usize>().ok()) else {
                    if as_ai {
                        ai::eprint_err("kb search", "--limit requires a positive integer", None);
                    } else {
                        eprintln!("zing kb search: --limit requires a positive integer");
                    }
                    return ExitCode::from(2);
                };
                limit = v.max(1);
                explicit_limit = true;
                i += 2;
            }
            "--stale-only" => {
                stale_only = true;
                i += 1;
            }
            other => {
                query_parts.push(other.to_string());
                i += 1;
            }
        }
    }

    let query = query_parts.join(" ");
    let q_lower = query.to_ascii_lowercase();
    let q_tokens = tokenize_identifiers(&query);

    let candidates: Vec<&KbDoc> = docs
        .iter()
        .filter(|d| {
            if let Some(ref tf) = tag_filter {
                if !d.tags.iter().any(|t| t.eq_ignore_ascii_case(tf)) {
                    return false;
                }
            }
            if let Some(ref cf) = cat_filter {
                if !d.category.eq_ignore_ascii_case(cf) {
                    return false;
                }
            }
            if let Some(ref of) = os_filter {
                if !d.os.is_empty() && !d.os.iter().any(|o| o.eq_ignore_ascii_case(of)) {
                    return false;
                }
            }
            !(stale_only && !is_stale(d, today, None))
        })
        .collect();

    if candidates.is_empty() {
        if as_ai {
            print!("{}", render_search_ai(&query, docs.len(), &[], today, 0));
        } else {
            println!("0 hits");
        }
        return ExitCode::SUCCESS;
    }

    let scored = if q_tokens.is_empty() {
        candidates.into_iter().map(|d| (1.0_f64, d)).collect()
    } else {
        score_bm25(&candidates, &q_tokens, &q_lower)
    };

    if as_ai {
        let cap = match top {
            Some(n) => n,
            None if explicit_limit => limit,
            None => ai::DEFAULT_TOP,
        };
        print!(
            "{}",
            render_search_ai(&query, docs.len(), &scored, today, cap)
        );
        return ExitCode::SUCCESS;
    }

    if scored.is_empty() {
        println!("0 hits for \"{query}\"");
        return ExitCode::SUCCESS;
    }

    for (score, doc) in scored.into_iter().take(limit) {
        print_hit_card(score, doc, today);
    }
    ExitCode::SUCCESS
}

fn score_bm25<'a>(docs: &[&'a KbDoc], q_tokens: &[String], q_lower: &str) -> Vec<(f64, &'a KbDoc)> {
    let mut tfs: Vec<HashMap<String, f64>> = Vec::with_capacity(docs.len());
    let mut doc_lens: Vec<f64> = Vec::with_capacity(docs.len());
    let mut df: HashMap<String, usize> = HashMap::new();

    for doc in docs {
        let mut counts: HashMap<String, f64> = HashMap::new();
        for (weight, text) in [
            (3.0, doc.title.as_str()),
            (2.0, doc.category.as_str()),
            (2.0, doc.summary.as_str()),
            (1.0, doc.body.as_str()),
        ] {
            for tok in tokenize_identifiers(text) {
                *counts.entry(tok).or_insert(0.0) += weight;
            }
        }
        for tag in &doc.tags {
            for tok in tokenize_identifiers(tag) {
                *counts.entry(tok).or_insert(0.0) += 3.0;
            }
        }
        for sec in &doc.sections {
            for tok in tokenize_identifiers(&sec.heading) {
                *counts.entry(tok).or_insert(0.0) += 2.0;
            }
        }
        let len: f64 = counts.values().sum::<f64>().max(1.0);
        for tok in counts.keys() {
            *df.entry(tok.clone()).or_insert(0) += 1;
        }
        doc_lens.push(len);
        tfs.push(counts);
    }

    let n = docs.len() as f64;
    let avgdl = (doc_lens.iter().sum::<f64>() / n.max(1.0)).max(1.0);

    let mut out = Vec::new();
    for (idx, doc) in docs.iter().enumerate() {
        let mut score = 0.0_f64;
        let dl = doc_lens[idx];
        let norm = BM25_K1 * (1.0 - BM25_B + BM25_B * (dl / avgdl));
        for qt in q_tokens {
            let Some(&tf) = tfs[idx].get(qt) else {
                continue;
            };
            let d = *df.get(qt).unwrap_or(&0) as f64;
            let idf = ((n - d + 0.5) / (d + 0.5) + 1.0).ln();
            score += idf * ((tf * (BM25_K1 + 1.0)) / (tf + norm));
        }
        if !q_lower.is_empty() {
            if doc.title.to_ascii_lowercase().contains(q_lower) {
                score += 2.0;
            }
            if doc.id.to_ascii_lowercase().contains(q_lower) {
                score += 2.5;
            }
            if doc.tags.iter().any(|t| t.eq_ignore_ascii_case(q_lower)) {
                score += 2.5;
            }
        }
        if score > 0.0 {
            out.push((score, *doc));
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    out
}

fn tokenize_identifiers(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in text.char_indices() {
        let is_id = ch.is_alphanumeric() || ch == '_' || ch == '-';
        if is_id {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(s) = start.take() {
            push_id_tokens(&text[s..idx], &mut out);
        }
    }
    if let Some(s) = start {
        push_id_tokens(&text[s..], &mut out);
    }
    out
}

fn push_id_tokens(raw: &str, out: &mut Vec<String>) {
    let lower = raw.to_ascii_lowercase();
    if lower.is_empty() {
        return;
    }
    let trimmed = lower.trim_matches(|c| c == '_' || c == '-');
    if trimmed.len() >= 2 {
        out.push(trimmed.to_string());
    }
    if trimmed.contains('_') || trimmed.contains('-') {
        for part in trimmed.split(['_', '-']) {
            if part.len() >= 2 && part != trimmed {
                out.push(part.to_string());
            }
        }
    }
}

fn print_hit_card(score: f64, doc: &KbDoc, today: i64) {
    println!(
        "[{score:.2}] {}  {}  ~{} tok",
        doc.id,
        freshness_badge(doc, today),
        doc.est_tokens
    );
    println!(
        "  {}  (cat: {} | tags: {})",
        doc.title,
        doc.category,
        doc.tags.join(", ")
    );
    if !doc.summary.is_empty() {
        println!("  {}", doc.summary);
    }
    if !doc.sections.is_empty() {
        let toc: Vec<String> = doc
            .sections
            .iter()
            .take(5)
            .map(|s| {
                format!(
                    "{} (L{}-{}, ~{}t)",
                    s.heading, s.start_line, s.end_line, s.est_tokens
                )
            })
            .collect();
        println!("  sections: {}", toc.join(", "));
    }
}

fn find_doc<'a>(docs: &'a [KbDoc], raw_id: &str) -> Option<&'a KbDoc> {
    let norm = raw_id.trim_end_matches(".md").replace('\\', "/");
    docs.iter()
        .find(|d| d.id == norm)
        .or_else(|| docs.iter().find(|d| d.id.ends_with(&format!("/{norm}"))))
        .or_else(|| docs.iter().find(|d| d.id.eq_ignore_ascii_case(&norm)))
}

fn cmd_peek(docs: &[KbDoc], args: &[String], today: i64) -> ExitCode {
    let Some(id) = args.first() else {
        eprintln!("usage: zing kb peek <id>");
        return ExitCode::from(2);
    };
    let Some(doc) = find_doc(docs, id) else {
        eprintln!("zing kb: doc '{id}' not found");
        return ExitCode::FAILURE;
    };
    print_doc_card(doc, today);
    ExitCode::SUCCESS
}

fn print_doc_card(doc: &KbDoc, today: i64) {
    println!(
        "{}  {}  ~{} tok",
        doc.id,
        freshness_badge(doc, today),
        doc.est_tokens
    );
    println!("title:    {}", doc.title);
    println!("path:     {}", doc.path.display());
    println!("category: {}", doc.category);
    println!("tags:     {}", doc.tags.join(", "));
    if !doc.os.is_empty() {
        println!("os:       {}", doc.os.join(", "));
    }
    if !doc.summary.is_empty() {
        println!("summary:  {}", doc.summary);
    }
    if !doc.refs.is_empty() {
        println!("refs:     {}", doc.refs.join(", "));
    }
    if !doc.sections.is_empty() {
        println!("sections:");
        for sec in &doc.sections {
            let indent = if sec.level == 3 { "    " } else { "  " };
            println!(
                "{indent}{} (L{}-{}, ~{} tok)",
                sec.heading, sec.start_line, sec.end_line, sec.est_tokens
            );
        }
    }
}

fn cmd_get(docs: &[KbDoc], args: &[String], today: i64) -> ExitCode {
    let mut id: Option<String> = None;
    let mut section_q: Option<String> = None;
    let mut full = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--section" => {
                let Some(s) = args.get(i + 1) else {
                    eprintln!("zing kb get: --section requires a heading substring");
                    return ExitCode::from(2);
                };
                section_q = Some(s.to_ascii_lowercase());
                i += 2;
            }
            "--full" => {
                full = true;
                i += 1;
            }
            other => {
                if id.is_none() {
                    id = Some(other.to_string());
                }
                i += 1;
            }
        }
    }

    let Some(id) = id else {
        eprintln!("usage: zing kb get <id> [--section <name> | --full]");
        return ExitCode::from(2);
    };
    let Some(doc) = find_doc(docs, &id) else {
        eprintln!("zing kb: doc '{id}' not found");
        return ExitCode::FAILURE;
    };

    if let Some(ref sq) = section_q {
        let matched: Vec<&Section> = doc
            .sections
            .iter()
            .filter(|s| s.heading.to_ascii_lowercase().contains(sq))
            .collect();
        if matched.is_empty() {
            eprintln!("zing kb: no section matching '{sq}' in '{}'", doc.id);
            return ExitCode::FAILURE;
        }
        for sec in matched {
            println!(
                "=== {} :: {} (L{}-{}, ~{} tok) {} ===",
                doc.id,
                sec.heading,
                sec.start_line,
                sec.end_line,
                sec.est_tokens,
                freshness_badge(doc, today)
            );
            println!("{}", sec.body);
        }
        return ExitCode::SUCCESS;
    }

    if full || doc.est_tokens <= AUTO_FULL_TOKEN_LIMIT {
        println!(
            "=== {}  {}  ~{} tok ===",
            doc.id,
            freshness_badge(doc, today),
            doc.est_tokens
        );
        println!("{}", doc.body);
    } else {
        print_doc_card(doc, today);
        println!(
            "\nhint: doc exceeds {} tok; use `--section <heading>` or `--full`",
            AUTO_FULL_TOKEN_LIMIT
        );
    }
    ExitCode::SUCCESS
}

fn cmd_refs(docs: &[KbDoc], args: &[String], as_ai: bool, top: Option<usize>) -> ExitCode {
    let Some(id) = args.first() else {
        if as_ai {
            ai::eprint_err("kb refs", "missing doc id", Some("zing kb refs --ai <id>"));
        } else {
            eprintln!("usage: zing kb refs <id>");
        }
        return ExitCode::from(2);
    };
    let Some(doc) = find_doc(docs, id) else {
        if as_ai {
            ai::eprint_err("kb refs", &format!("doc '{id}' not found"), None);
        } else {
            eprintln!("zing kb: doc '{id}' not found");
        }
        return ExitCode::FAILURE;
    };
    let parent = doc.path.parent().unwrap_or_else(|| Path::new("."));
    if as_ai {
        let mut rows: Vec<(&str, &str)> = Vec::with_capacity(doc.refs.len());
        let mut ok = 0usize;
        let mut missing = 0usize;
        for r in &doc.refs {
            let p = expand_tilde(r);
            let exists = if p.is_absolute() {
                p.exists()
            } else {
                parent.join(&p).exists() || Path::new(r).exists()
            };
            if exists {
                ok += 1;
                rows.push(("ok", r.as_str()));
            } else {
                missing += 1;
                rows.push(("missing", r.as_str()));
            }
        }
        let total = rows.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        let mut out = String::new();
        ai::write_header(
            &mut out,
            "kb",
            &[
                ("sub", "refs".to_string()),
                ("id", doc.id.clone()),
                ("refs", total.to_string()),
                ("ok", ok.to_string()),
                ("missing", missing.to_string()),
            ],
        );
        if total > 0 {
            ai::write_section(&mut out, "refs", shown, total, None, &["status", "path"]);
            for (st, path) in rows.iter().take(shown) {
                ai::write_row(&mut out, &[(st, 0), (path, ai::PATH_CAP)]);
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

    if doc.refs.is_empty() {
        println!("{}: no refs", doc.id);
        return ExitCode::SUCCESS;
    }
    println!("refs for {} ({}):", doc.id, doc.refs.len());
    for r in &doc.refs {
        let p = expand_tilde(r);
        let exists = if p.is_absolute() {
            p.exists()
        } else {
            parent.join(&p).exists() || Path::new(r).exists()
        };
        let status = if exists { "ok" } else { "missing" };
        println!("  [{status}] {r}");
    }
    ExitCode::SUCCESS
}

fn render_stale_ai(docs: &[KbDoc], stale: &[&KbDoc], today: i64, top: Option<usize>) -> String {
    let total = stale.len();
    let fresh = docs.len().saturating_sub(total);
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "kb",
        &[
            ("sub", "stale".to_string()),
            ("docs", docs.len().to_string()),
            ("stale", total.to_string()),
            ("fresh", fresh.to_string()),
        ],
    );
    if total > 0 {
        ai::write_section(
            &mut out,
            "stale",
            shown,
            total,
            None,
            &["id", "status", "age_d", "ttl_d", "title"],
        );
        for doc in stale.iter().take(shown) {
            let (st, age_s) = match doc.verified_at.as_deref().and_then(parse_iso_day) {
                Some(day) => ("stale", (today - day).max(0).to_string()),
                None => ("unverified", "-".to_string()),
            };
            let ttl_s = doc.freshness_days.to_string();
            ai::write_row(
                &mut out,
                &[
                    (&doc.id, ai::PATH_CAP),
                    (st, 0),
                    (&age_s, 0),
                    (&ttl_s, 0),
                    (&doc.title, 72),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    out
}

fn cmd_stale(
    docs: &[KbDoc],
    args: &[String],
    today: i64,
    as_ai: bool,
    top: Option<usize>,
) -> ExitCode {
    let mut override_days: Option<i64> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--days" {
            let Some(n) = args.get(i + 1).and_then(|s| s.parse::<i64>().ok()) else {
                if as_ai {
                    ai::eprint_err("kb stale", "--days requires an integer", None);
                } else {
                    eprintln!("zing kb stale: --days requires an integer");
                }
                return ExitCode::from(2);
            };
            override_days = Some(n.max(0));
            i += 2;
        } else {
            i += 1;
        }
    }
    let stale: Vec<&KbDoc> = docs
        .iter()
        .filter(|d| is_stale(d, today, override_days))
        .collect();
    if as_ai {
        print!("{}", render_stale_ai(docs, &stale, today, top));
        return ExitCode::SUCCESS;
    }
    if stale.is_empty() {
        println!("all {} docs fresh", docs.len());
        return ExitCode::SUCCESS;
    }
    for doc in stale {
        println!("{}  {}  {}", doc.id, freshness_badge(doc, today), doc.title);
    }
    ExitCode::SUCCESS
}

fn is_stale(doc: &KbDoc, today: i64, override_days: Option<i64>) -> bool {
    let ttl = override_days.unwrap_or(doc.freshness_days);
    match doc.verified_at.as_deref().and_then(parse_iso_day) {
        Some(day) => (today - day) > ttl,
        None => true,
    }
}

fn freshness_badge(doc: &KbDoc, today: i64) -> String {
    match doc.verified_at.as_deref().and_then(parse_iso_day) {
        Some(day) => {
            let age = (today - day).max(0);
            if age > doc.freshness_days {
                format!("[STALE {age}d > {}d]", doc.freshness_days)
            } else {
                format!("[FRESH {age}d]")
            }
        }
        None => "[UNVERIFIED]".to_string(),
    }
}

fn current_epoch_day() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    secs.div_euclid(86_400)
}

fn parse_iso_day(s: &str) -> Option<i64> {
    let date = s.trim().get(..10)?;
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// Howard Hinnant's proleptic Gregorian `days_from_civil` (Unix epoch 1970-01-01 == 0).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400; // [0, 399]
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64; // [0, 11]
    let doy = (153 * mp + 2) / 5 + day as i64 - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant's inverse `civil_from_days` converting Unix epoch days to `(year, month, day)`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d)
}

fn format_utc_minute(epoch_secs: u64) -> String {
    let days = (epoch_secs as i64).div_euclid(86_400);
    let rem = (epoch_secs as i64).rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{min:02}")
}

#[derive(Debug, Clone)]
struct HarvestArtifact {
    name: String,
    bytes: u64,
    title: String,
}

#[derive(Debug, Default, Clone)]
struct HarvestConv {
    conv_id: String,
    mtime_secs: u64,
    prompt: String,
    web_queries: Vec<String>,
    web_seen: HashSet<String>,
    artifacts: Vec<HarvestArtifact>,
    artifact_seen: HashSet<String>,
    subagent_count: usize,
}

struct HarvestOptions {
    days: u64,
    min_web: usize,
    limit: usize,
    include_all: bool,
    include_captured: bool,
    json_out: bool,
    brain_dir: Option<PathBuf>,
}

struct HarvestSummary {
    total_recent: usize,
    kept: usize,
    skipped_captured: usize,
    folded_subagents: usize,
    total_artifacts: usize,
    total_web: usize,
    items: Vec<HarvestConv>,
}

fn resolve_harvest_brain_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p);
    }
    if let Ok(env_p) = env::var("ZING_BRAIN_DIR") {
        let trimmed = env_p.trim();
        if !trimmed.is_empty() {
            return Some(expand_tilde(trimmed));
        }
    }
    let home = user_home_dir()?;
    for candidate in [
        ".gemini/antigravity-cli/brain",
        ".gemini/antigravity/brain",
        ".gemini/antigravity-ide/brain",
    ] {
        let p = home.join(candidate);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn cmd_harvest(
    args: &[String],
    cfg_path: Option<&Path>,
    as_ai: bool,
    top: Option<usize>,
) -> ExitCode {
    let mut opts = HarvestOptions {
        days: 7,
        min_web: 2,
        limit: 30,
        include_all: false,
        include_captured: false,
        json_out: false,
        brain_dir: None,
    };
    let mut min_web_explicit = false;
    let mut limit_explicit = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--days" => {
                let Some(n) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    if as_ai {
                        ai::eprint_err("kb harvest", "--days requires a positive integer", None);
                    } else {
                        eprintln!("zing kb harvest: --days requires a positive integer");
                    }
                    return ExitCode::from(2);
                };
                opts.days = n.max(1);
                i += 2;
            }
            "--min-web" => {
                let Some(n) = args.get(i + 1).and_then(|s| s.parse::<usize>().ok()) else {
                    if as_ai {
                        ai::eprint_err(
                            "kb harvest",
                            "--min-web requires a non-negative integer",
                            None,
                        );
                    } else {
                        eprintln!("zing kb harvest: --min-web requires a non-negative integer");
                    }
                    return ExitCode::from(2);
                };
                opts.min_web = n;
                min_web_explicit = true;
                i += 2;
            }
            "--limit" => {
                let Some(n) = args.get(i + 1).and_then(|s| s.parse::<usize>().ok()) else {
                    if as_ai {
                        ai::eprint_err("kb harvest", "--limit requires a positive integer", None);
                    } else {
                        eprintln!("zing kb harvest: --limit requires a positive integer");
                    }
                    return ExitCode::from(2);
                };
                opts.limit = n.max(1);
                limit_explicit = true;
                i += 2;
            }
            "--brain-dir" => {
                let Some(p) = args.get(i + 1) else {
                    if as_ai {
                        ai::eprint_err("kb harvest", "--brain-dir requires a directory path", None);
                    } else {
                        eprintln!("zing kb harvest: --brain-dir requires a directory path");
                    }
                    return ExitCode::from(2);
                };
                opts.brain_dir = Some(expand_tilde(p));
                i += 2;
            }
            "--all" => {
                opts.include_all = true;
                i += 1;
            }
            "--include-captured" => {
                opts.include_captured = true;
                i += 1;
            }
            "--json" => {
                opts.json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                print_usage();
                return ExitCode::SUCCESS;
            }
            other => {
                if as_ai {
                    ai::eprint_err("kb harvest", &format!("unknown option '{other}'"), None);
                } else {
                    eprintln!("zing kb harvest: unknown option '{other}'");
                }
                return ExitCode::from(2);
            }
        }
    }
    if opts.include_all && !min_web_explicit {
        opts.min_web = 1;
    }

    let Some(brain_dir) = resolve_harvest_brain_dir(opts.brain_dir.clone()) else {
        if as_ai {
            ai::eprint_err(
                "kb harvest",
                "could not locate conversation brain directory",
                None,
            );
        } else {
            eprintln!("zing kb harvest: could not locate conversation brain directory");
        }
        return ExitCode::FAILURE;
    };
    if !brain_dir.is_dir() {
        if as_ai {
            ai::eprint_err(
                "kb harvest",
                &format!("brain directory not found: {}", brain_dir.display()),
                None,
            );
        } else {
            eprintln!(
                "zing kb harvest: brain directory not found: {}",
                brain_dir.display()
            );
        }
        return ExitCode::FAILURE;
    }

    let captured_ids: HashSet<String> = if opts.include_captured {
        HashSet::new()
    } else {
        let cfg = load_kb_config(cfg_path);
        load_all_docs(&cfg.sources, cfg.default_ttl_days)
            .into_iter()
            .flat_map(|d| d.source_convs)
            .collect()
    };

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let cutoff = now_secs.saturating_sub(opts.days.saturating_mul(86_400));
    let summary = harvest_brain_dir(
        &brain_dir,
        cutoff,
        opts.min_web,
        opts.include_all,
        &captured_ids,
    );

    if as_ai {
        let cap = match top {
            Some(n) => Some(n),
            None if limit_explicit => Some(opts.limit),
            None => None,
        };
        print!("{}", render_harvest_ai(&opts, &summary, cap));
    } else if opts.json_out {
        print_harvest_json(&opts, &summary);
    } else {
        print_harvest_text(&opts, &summary);
    }
    ExitCode::SUCCESS
}

fn render_harvest_ai(
    opts: &HarvestOptions,
    summary: &HarvestSummary,
    top: Option<usize>,
) -> String {
    let total = summary.items.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "kb",
        &[
            ("sub", "harvest".to_string()),
            ("days", opts.days.to_string()),
            ("recent", summary.total_recent.to_string()),
            ("candidates", total.to_string()),
            ("skipped_captured", summary.skipped_captured.to_string()),
            ("folded_subagents", summary.folded_subagents.to_string()),
        ],
    );
    if total > 0 {
        ai::write_section(
            &mut out,
            "candidates",
            shown,
            total,
            None,
            &["conv", "updated", "web", "artifacts", "subagents", "topic"],
        );
        for item in summary.items.iter().take(shown) {
            let short_id = item.conv_id.get(..8).unwrap_or(&item.conv_id);
            let ts = format_utc_minute(item.mtime_secs);
            let web_s = item.web_queries.len().to_string();
            let art_s = item.artifacts.len().to_string();
            let sub_s = item.subagent_count.to_string();
            let topic = if !item.prompt.is_empty() {
                item.prompt.as_str()
            } else {
                item.web_queries.first().map(String::as_str).unwrap_or("")
            };
            ai::write_row(
                &mut out,
                &[
                    (short_id, 12),
                    (&ts, 20),
                    (&web_s, 0),
                    (&art_s, 0),
                    (&sub_s, 0),
                    (topic, ai::TEXT_CAP),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total} | --days {}", opts.days),
        );
    }
    out
}

fn is_captured_conv(conv_id: &str, captured: &HashSet<String>) -> bool {
    if captured.is_empty() {
        return false;
    }
    let low = conv_id.to_ascii_lowercase();
    let short = low.get(..8).unwrap_or(&low);
    captured.contains(&low) || captured.contains(short)
}

fn harvest_brain_dir(
    brain_dir: &Path,
    cutoff_secs: u64,
    min_web: usize,
    include_all: bool,
    captured: &HashSet<String>,
) -> HarvestSummary {
    let mut convs: BTreeMap<String, HarvestConv> = BTreeMap::new();
    let mut parent_of: HashMap<String, String> = HashMap::new();

    // 1. Stream each recent conversation's compact transcript and top-level markdown artifacts.
    if let Ok(entries) = fs::read_dir(brain_dir) {
        for entry in entries.flatten() {
            let conv_dir = entry.path();
            if !conv_dir.is_dir() {
                continue;
            }
            let conv_id = entry.file_name().to_string_lossy().to_string();
            if conv_id.starts_with('.') {
                continue;
            }

            let tr_path = conv_dir
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            let tr_mtime = file_mtime_secs(&tr_path);

            let (artifacts, max_art_mtime) = scan_conv_artifacts(&conv_dir, include_all);
            let best_mtime = tr_mtime.unwrap_or(0).max(max_art_mtime);
            if best_mtime == 0 || best_mtime < cutoff_secs {
                continue;
            }

            let mut conv = HarvestConv {
                conv_id: conv_id.clone(),
                mtime_secs: best_mtime,
                ..HarvestConv::default()
            };
            for art in artifacts {
                if conv.artifact_seen.insert(art.name.clone()) {
                    conv.artifacts.push(art);
                }
            }

            if tr_mtime.is_some() {
                scan_transcript_stream(&tr_path, &mut conv, &mut parent_of);
            }
            convs.insert(conv_id, conv);
        }
    }

    let total_recent = convs.len();

    // 2. Fold child subagent research signals into their root parent conversation.
    let child_ids: Vec<String> = parent_of
        .keys()
        .filter(|cid| convs.contains_key(*cid))
        .cloned()
        .collect();
    let mut folded_ids: HashSet<String> = HashSet::new();

    for child_id in child_ids {
        let mut cur = child_id.clone();
        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(cur.clone());
        let mut root: Option<String> = None;
        while let Some(p) = parent_of.get(&cur) {
            if !visited.insert(p.clone()) {
                break;
            }
            if convs.contains_key(p) {
                root = Some(p.clone());
            }
            cur = p.clone();
        }
        let Some(root_id) = root else {
            continue;
        };
        if root_id == child_id {
            continue;
        }
        if let Some(child) = convs.remove(&child_id) {
            if let Some(parent) = convs.get_mut(&root_id) {
                parent.subagent_count += 1 + child.subagent_count;
                parent.mtime_secs = parent.mtime_secs.max(child.mtime_secs);
                for q in child.web_queries {
                    if parent.web_seen.insert(q.clone()) {
                        parent.web_queries.push(q);
                    }
                }
                for art in child.artifacts {
                    if parent.artifact_seen.insert(art.name.clone()) {
                        parent.artifacts.push(art);
                    }
                }
            }
            folded_ids.insert(child_id);
        }
    }

    // 3. Filter out already-captured KB cards, keep real research signals, sort newest-first.
    let mut skipped_captured = 0usize;
    let mut items: Vec<HarvestConv> = convs
        .into_values()
        .filter(|c| !c.artifacts.is_empty() || c.web_queries.len() >= min_web)
        .filter(|c| {
            if is_captured_conv(&c.conv_id, captured) {
                skipped_captured += 1;
                false
            } else {
                true
            }
        })
        .collect();
    items.sort_by(|a, b| {
        b.mtime_secs
            .cmp(&a.mtime_secs)
            .then_with(|| b.artifacts.len().cmp(&a.artifacts.len()))
            .then_with(|| b.web_queries.len().cmp(&a.web_queries.len()))
            .then_with(|| a.conv_id.cmp(&b.conv_id))
    });

    let kept = items.len();
    let total_artifacts: usize = items.iter().map(|c| c.artifacts.len()).sum();
    let total_web: usize = items.iter().map(|c| c.web_queries.len()).sum();

    HarvestSummary {
        total_recent,
        kept,
        skipped_captured,
        folded_subagents: folded_ids.len(),
        total_artifacts,
        total_web,
        items,
    }
}

fn file_mtime_secs(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn is_transient_artifact(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("ticket_")
        || lower.starts_with("ticket-")
        || lower.ends_with("_verification.md")
        || lower.ends_with("-verification.md")
        || lower == "learning_proposal.md"
        || lower == "task.md"
}

fn scan_conv_artifacts(conv_dir: &Path, include_all: bool) -> (Vec<HarvestArtifact>, u64) {
    let mut out = Vec::new();
    let mut max_mtime = 0u64;
    let Ok(entries) = fs::read_dir(conv_dir) else {
        return (out, max_mtime);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || !name.ends_with(".md") {
            continue;
        }
        let mtime = file_mtime_secs(&p).unwrap_or(0);
        max_mtime = max_mtime.max(mtime);
        if !include_all && is_transient_artifact(&name) {
            continue;
        }
        let bytes = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let title = read_first_h1(&p).unwrap_or_default();
        out.push(HarvestArtifact { name, bytes, title });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    (out, max_mtime)
}

fn read_first_h1(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let reader = BufReader::new(file);
    for line in reader.lines().take(20).map_while(Result::ok) {
        if let Some(rest) = line.trim().strip_prefix("# ") {
            let clean = rest.trim().trim_matches('`');
            if !clean.is_empty() {
                return Some(truncate_chars(clean, 80));
            }
        }
    }
    None
}

fn scan_transcript_stream(
    tr_path: &Path,
    conv: &mut HarvestConv,
    parent_of: &mut HashMap<String, String>,
) {
    let Ok(file) = fs::File::open(tr_path) else {
        return;
    };
    let reader = BufReader::new(file);
    for line in reader.lines().map_while(Result::ok) {
        if conv.prompt.is_empty()
            && (line.contains("\"type\":\"USER_INPUT\"")
                || line.contains("\"type\": \"USER_INPUT\""))
        {
            if let Some(content) = extract_json_string_after(&line, "\"content\"") {
                conv.prompt = clean_user_prompt(&content);
            }
        }
        if line.contains("\"search_web\"") {
            for q in extract_search_web_queries(&line) {
                if conv.web_seen.insert(q.clone()) {
                    conv.web_queries.push(q);
                }
            }
        }
        if line.contains("conversationId") || line.contains("conversation_id") {
            for uuid in extract_child_uuids(&line, &conv.conv_id) {
                parent_of
                    .entry(uuid)
                    .or_insert_with(|| conv.conv_id.clone());
            }
        }
    }
}

fn clean_user_prompt(raw: &str) -> String {
    let slice = if let Some(start) = raw.find("<USER_REQUEST>") {
        let after = &raw[start + "<USER_REQUEST>".len()..];
        after.split("</USER_REQUEST>").next().unwrap_or(after)
    } else {
        raw
    };
    let collapsed = slice.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, 110)
}

fn extract_search_web_queries(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = line[search_from..].find("\"search_web\"") {
        let call_pos = search_from + rel + "\"search_web\"".len();
        let next_chunk_end = line[call_pos..]
            .find("{\"name\"")
            .map(|o| call_pos + o)
            .unwrap_or(line.len());
        let chunk = &line[call_pos..next_chunk_end];
        if let Some(raw_q) = extract_json_string_after(chunk, "\"query\"") {
            let cleaned = unwrap_double_quoted_json(&raw_q);
            let norm = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
            if !norm.is_empty() {
                out.push(truncate_chars(&norm, 100));
            }
        }
        search_from = next_chunk_end;
    }
    out
}

fn unwrap_double_quoted_json(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        if let Some((inner, _)) = parse_json_string_literal(t) {
            return inner;
        }
    }
    t.to_string()
}

fn extract_json_string_after(hay: &str, key: &str) -> Option<String> {
    let idx = hay.find(key)?;
    let mut rest = hay[idx + key.len()..].trim_start();
    rest = rest.strip_prefix(':')?.trim_start();
    parse_json_string_literal(rest).map(|(s, _)| s)
}

fn parse_json_string_literal(s: &str) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = 1usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return Some((out, i + 1));
        }
        if b == b'\\' {
            i += 1;
            let esc = *bytes.get(i)?;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000c}'),
                b'u' => {
                    if let Some(hex) = s.get(i + 1..i + 5) {
                        if let Ok(code) = u32::from_str_radix(hex, 16) {
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            } else {
                                out.push(' ');
                            }
                        }
                        i += 4;
                    }
                }
                other => out.push(other as char),
            }
            i += 1;
        } else {
            let ch = s[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    None
}

fn extract_child_uuids(line: &str, self_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["conversationId", "conversation_id"] {
        let mut pos = 0usize;
        while let Some(rel) = line[pos..].find(key) {
            let after = pos + rel + key.len();
            let slice = &line[after..line.len().min(after + 120)];
            for w_start in 0..slice.len().saturating_sub(35) {
                if let Some(cand) = slice.get(w_start..w_start + 36) {
                    if is_uuid_36(cand) && cand != self_id && !out.iter().any(|x| x == cand) {
                        out.push(cand.to_string());
                        break;
                    }
                }
            }
            pos = after;
        }
    }
    out
}

fn is_uuid_36(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (i, &c) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if c != b'-' {
                return false;
            }
        } else if !c.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn print_harvest_text(opts: &HarvestOptions, summary: &HarvestSummary) {
    let shown = summary.items.len().min(opts.limit);
    let captured_note = if summary.skipped_captured > 0 {
        format!(", {} already in KB", summary.skipped_captured)
    } else {
        String::new()
    };
    println!(
        "[zing kb harvest --days {}] scanned {} transcripts -> {}/{} research topics ({} subagents folded{captured_note}, {} artifacts, {} web queries) [0 LLM tokens]",
        opts.days,
        summary.total_recent,
        shown,
        summary.kept,
        summary.folded_subagents,
        summary.total_artifacts,
        summary.total_web
    );
    for item in summary.items.iter().take(opts.limit) {
        let short_id = item.conv_id.get(..8).unwrap_or(&item.conv_id);
        println!(
            "{}  {short_id}  web={} sub={} artifacts={}",
            format_utc_minute(item.mtime_secs),
            item.web_queries.len(),
            item.subagent_count,
            item.artifacts.len()
        );
        if !item.prompt.is_empty() {
            println!("  prompt: {}", item.prompt);
        }
        if !item.artifacts.is_empty() {
            let rendered: Vec<String> = item
                .artifacts
                .iter()
                .map(|a| {
                    let kb = (a.bytes as f64) / 1024.0;
                    if a.title.is_empty() {
                        format!("{} ({kb:.1} KB)", a.name)
                    } else {
                        format!("{} ({kb:.1} KB, \"{}\")", a.name, a.title)
                    }
                })
                .collect();
            println!("  artifacts: {}", rendered.join(", "));
        }
        if !item.web_queries.is_empty() {
            let qs: Vec<&str> = item
                .web_queries
                .iter()
                .take(4)
                .map(String::as_str)
                .collect();
            let more = item.web_queries.len().saturating_sub(qs.len());
            if more > 0 {
                println!("  queries: {} (+{} more)", qs.join(" | "), more);
            } else {
                println!("  queries: {}", qs.join(" | "));
            }
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn print_harvest_json(opts: &HarvestOptions, summary: &HarvestSummary) {
    let shown = &summary.items[..summary.items.len().min(opts.limit)];
    print!(
        "{{\"days\":{},\"scanned\":{},\"kept\":{},\"skipped_captured\":{},\"folded_subagents\":{},\"total_artifacts\":{},\"total_web\":{},\"items\":[",
        opts.days,
        summary.total_recent,
        summary.kept,
        summary.skipped_captured,
        summary.folded_subagents,
        summary.total_artifacts,
        summary.total_web
    );
    for (idx, item) in shown.iter().enumerate() {
        if idx > 0 {
            print!(",");
        }
        print!(
            "{{\"id\":\"{}\",\"updated_utc\":\"{}\",\"web_count\":{},\"subagent_count\":{},\"prompt\":\"{}\",\"artifacts\":[",
            json_escape(&item.conv_id),
            format_utc_minute(item.mtime_secs),
            item.web_queries.len(),
            item.subagent_count,
            json_escape(&item.prompt)
        );
        for (ai, a) in item.artifacts.iter().enumerate() {
            if ai > 0 {
                print!(",");
            }
            print!(
                "{{\"name\":\"{}\",\"bytes\":{},\"title\":\"{}\"}}",
                json_escape(&a.name),
                a.bytes,
                json_escape(&a.title)
            );
        }
        print!("],\"queries\":[");
        for (qi, q) in item.web_queries.iter().take(6).enumerate() {
            if qi > 0 {
                print!(",");
            }
            print!("\"{}\"", json_escape(q));
        }
        print!("]}}");
    }
    println!("]}}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hinnant_days_from_civil_matches_epoch_anchors() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1970, 1, 2), 1);
        assert_eq!(days_from_civil(2000, 1, 1), 10_957);
        assert_eq!(days_from_civil(2026, 1, 1), 20_454);
        assert_eq!(
            parse_iso_day("2026-12-28"),
            Some(days_from_civil(2026, 12, 28))
        );
        assert_eq!(parse_iso_day("bad-date"), None);
    }

    #[test]
    fn parses_frontmatter_sections_and_respects_fences() {
        let raw = r#"---
title: "Handle Lifetime Notes"
category: security
tags: [tpm2, handles]
os:
  - linux
verified_at: 2026-12-01
freshness_days: 30
summary: "Keep device handles open across PCR sessions."
refs:
  - /tmp/spec.md
---

# Ignored H1

## Overview
See [notes](../notes.md) for context.

```sh
## Not a heading inside code fence
echo hi
```

## Landmines
Close handles only after unseal completes.
"#;
        let doc = parse_kb_doc(
            "security/handle-notes".to_string(),
            PathBuf::from("/kb/security/handle-notes.md"),
            raw,
            180,
        );
        assert_eq!(doc.title, "Handle Lifetime Notes");
        assert_eq!(doc.category, "security");
        assert_eq!(doc.tags, vec!["tpm2", "handles"]);
        assert_eq!(doc.os, vec!["linux"]);
        assert_eq!(doc.freshness_days, 30);
        assert_eq!(doc.sections.len(), 2);
        assert_eq!(doc.sections[0].heading, "Overview");
        assert_eq!(doc.sections[1].heading, "Landmines");
        assert!(doc.sections[1].body.contains("Close handles only after"));
        assert!(doc.refs.contains(&"/tmp/spec.md".to_string()));
        assert!(doc.refs.contains(&"../notes.md".to_string()));
        let day_fresh = days_from_civil(2026, 12, 10);
        assert_eq!(freshness_badge(&doc, day_fresh), "[FRESH 9d]");
        let day_stale = days_from_civil(2027, 1, 15);
        assert_eq!(freshness_badge(&doc, day_stale), "[STALE 45d > 30d]");
    }

    #[test]
    fn bm25_ranks_identifier_and_tag_hits_first() {
        let d1 = parse_kb_doc(
            "security/tpm-card".to_string(),
            PathBuf::from("/kb/a.md"),
            "---\ntitle: \"TPM2 Session\"\ntags: [tpm2, pcr_policy]\n---\n## Landmines\nKeep /dev/tpmrm0 open with handle_lifetime.\n",
            180,
        );
        let d2 = parse_kb_doc(
            "net/http-card".to_string(),
            PathBuf::from("/kb/b.md"),
            "---\ntitle: \"HTTP Framing\"\ntags: [http, wire]\n---\n## Body\nChunked transfer encoding notes.\n",
            180,
        );
        let refs = [&d1, &d2];
        let q = tokenize_identifiers("pcr_policy handle_lifetime");
        let hits = score_bm25(&refs, &q, "pcr_policy handle_lifetime");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1.id, "security/tpm-card");
    }

    #[test]
    fn missing_backend_falls_back_cleanly() {
        let cfg = KbConfig {
            backend_cmd: Some("nonexistent-kb-backend-xyz-12345".to_string()),
            ..KbConfig::default()
        };
        let res = try_delegate_backend(
            "nonexistent-kb-backend-xyz-12345",
            &cfg,
            None,
            &["tags".to_string()],
        );
        assert!(res.is_none());
    }

    #[test]
    fn harvest_extracts_prompt_unescapes_queries_folds_subagents_and_filters_noise() {
        let root = env::temp_dir().join(format!(
            "zing-kb-harvest-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let parent_id = "11111111-1111-1111-1111-111111111111";
        let child_id = "22222222-2222-2222-2222-222222222222";
        let noise_id = "33333333-3333-3333-3333-333333333333";

        let p_logs = root.join(parent_id).join(".system_generated/logs");
        let c_logs = root.join(child_id).join(".system_generated/logs");
        let n_logs = root.join(noise_id).join(".system_generated/logs");
        fs::create_dir_all(&p_logs).unwrap();
        fs::create_dir_all(&c_logs).unwrap();
        fs::create_dir_all(&n_logs).unwrap();

        fs::write(
            root.join(parent_id).join("apache2_source_audit.md"),
            "# Apache 2.4 Source Audit\n\nFindings.\n",
        )
        .unwrap();
        fs::write(
            p_logs.join("transcript.jsonl"),
            format!(
                "{{\"type\":\"USER_INPUT\",\"content\":\"<USER_REQUEST>\\nAudit HTTP/2 framing   edge cases\\n</USER_REQUEST>\\n<META/>\"}}\n\
                 {{\"type\":\"GENERIC\",\"content\":\"Created subagent conversationId: \\\"{child_id}\\\"\"}}\n"
            ),
        )
        .unwrap();
        fs::write(
            c_logs.join("transcript.jsonl"),
            r#"{"type":"PLANNER_RESPONSE","tool_calls":[{"name":"search_web","args":{"query":"\"\\\"http2 rapid reset\\\" rfc 9113\""}}]}"#,
        )
        .unwrap();
        fs::write(
            root.join(noise_id).join("ticket_930_verification.md"),
            "# Ticket 930\n",
        )
        .unwrap();
        fs::write(
            n_logs.join("transcript.jsonl"),
            "{\"type\":\"USER_INPUT\",\"content\":\"<USER_REQUEST>Verify ticket 930</USER_REQUEST>\"}\n",
        )
        .unwrap();

        let empty = HashSet::new();
        let filtered = harvest_brain_dir(&root, 0, 2, false, &empty);
        assert_eq!(filtered.total_recent, 3);
        assert_eq!(filtered.folded_subagents, 1);
        assert_eq!(filtered.items.len(), 1);
        let item = &filtered.items[0];
        assert_eq!(item.conv_id, parent_id);
        assert_eq!(item.subagent_count, 1);
        assert_eq!(item.prompt, "Audit HTTP/2 framing edge cases");
        assert_eq!(item.artifacts.len(), 1);
        assert_eq!(item.artifacts[0].title, "Apache 2.4 Source Audit");
        assert_eq!(item.web_queries, vec!["\"http2 rapid reset\" rfc 9113"]);

        let all = harvest_brain_dir(&root, 0, 1, true, &empty);
        assert_eq!(all.items.len(), 2);

        // Filtering via 8-char source_conv prefix skips already-captured conversations.
        let captured: HashSet<String> = ["11111111".to_string()].into_iter().collect();
        let skipped = harvest_brain_dir(&root, 0, 2, false, &captured);
        assert_eq!(skipped.skipped_captured, 1);
        assert!(skipped.items.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_folded_yaml_summary_and_folds_swarm_conversation_id() {
        let raw = "---\ntitle: \"Folded Test\"\nsource_conv: abcdef12\nsummary: >-\n  First line of\n  folded summary.\n---\n## Body\nHi.\n";
        let doc = parse_kb_doc(
            "arch/folded".to_string(),
            PathBuf::from("/kb/arch/folded.md"),
            raw,
            180,
        );
        assert_eq!(doc.summary, "First line of folded summary.");
        assert_eq!(doc.source_convs, vec!["abcdef12"]);

        let root = env::temp_dir().join(format!(
            "zing-kb-swarm-fold-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let coord = "aaaaaaaa-1111-1111-1111-111111111111";
        let worker = "bbbbbbbb-2222-2222-2222-222222222222";
        fs::create_dir_all(root.join(coord).join(".system_generated/logs")).unwrap();
        fs::create_dir_all(root.join(worker).join(".system_generated/logs")).unwrap();
        fs::write(
            root.join(coord)
                .join(".system_generated/logs/transcript.jsonl"),
            format!(
                "{{\"type\":\"USER_INPUT\",\"content\":\"<USER_REQUEST>Research passkeys</USER_REQUEST>\"}}\n\
                 {{\"type\":\"GENERIC\",\"content\":\"{{\\\"status\\\":\\\"added\\\",\\\"conversation_id\\\":\\\"{worker}\\\"}}\"}}\n"
            ),
        )
        .unwrap();
        fs::write(
            root.join(worker)
                .join(".system_generated/logs/transcript.jsonl"),
            r#"{"type":"PLANNER_RESPONSE","tool_calls":[{"name":"search_web","args":{"query":"webauthn prf"}},{"name":"search_web","args":{"query":"ctap2 strongbox"}}]}"#,
        )
        .unwrap();

        let empty = HashSet::new();
        let res = harvest_brain_dir(&root, 0, 2, false, &empty);
        assert_eq!(res.folded_subagents, 1);
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].conv_id, coord);
        assert_eq!(res.items[0].web_queries.len(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn civil_from_days_roundtrips_with_days_from_civil() {
        for (y, m, d) in [(1970, 1, 1), (2000, 2, 29), (2026, 12, 28)] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), (y, m, d));
        }
        assert_eq!(format_utc_minute(0), "1970-01-01 00:00");
    }

    #[test]
    fn kb_ai_renderers_emit_header_tsv_omission_and_empty_receipts() {
        let mut doc1 = parse_kb_doc(
            "standards/http".to_string(),
            PathBuf::from("/kb/standards/http.md"),
            "---\ntitle: \"HTTP\tFraming\"\ncategory: standards\ntags: [http, framing]\nverified_at: 2020-01-01\nfreshness_days: 90\nsummary: \"Keep-alive rules\"\n---\n## Rules\nBody.\n",
            180,
        );
        doc1.summary = "Keep-alive\nrules".to_string();
        let doc2 = parse_kb_doc(
            "standards/tls".to_string(),
            PathBuf::from("/kb/standards/tls.md"),
            "---\ntitle: \"TLS 1.3\"\ncategory: standards\ntags: [tls]\nverified_at: 2099-01-01\nfreshness_days: 180\nsummary: \"Cipher suites\"\n---\n## Notes\nBody.\n",
            180,
        );
        let docs = vec![doc1, doc2];
        let today = days_from_civil(2026, 12, 30);

        let search = render_search_ai(
            "http",
            docs.len(),
            &[(4.567, &docs[0]), (1.2, &docs[1])],
            today,
            1,
        );
        let lines: Vec<&str> = search.lines().collect();
        assert_eq!(
            lines[0],
            "@zing cmd=kb sub=search mode=builtin query=http hits=2 docs=2"
        );
        assert_eq!(
            lines[1],
            "#hits[1/2]\tid\tscore\tcat\tfresh\ttok\ttitle\tsummary"
        );
        assert_eq!(lines[2].split('\t').count(), 7);
        assert!(lines[2].contains("4.57"));
        assert!(lines[2].contains("HTTP Framing"));
        assert!(lines[2].contains("Keep-alive rules"));
        assert_eq!(lines[3], "> omitted=1 next=\"--top 2 | --cat <cat>\"");

        let zero = render_search_ai("nothing", docs.len(), &[], today, 15);
        assert_eq!(zero.lines().count(), 1);
        assert_eq!(
            zero.trim(),
            "@zing cmd=kb sub=search mode=builtin query=nothing hits=0 docs=2"
        );

        let stale = render_stale_ai(&docs, &[&docs[0]], today, None);
        assert!(stale.starts_with("@zing cmd=kb sub=stale docs=2 stale=1 fresh=1\n"));
        assert!(stale.contains("#stale[1/1]\tid\tstatus\tage_d\tttl_d\ttitle\n"));

        let tags = render_tags_ai(&docs, Some(1));
        assert!(tags.starts_with("@zing cmd=kb sub=tags docs=2 cats=1 tags=3\n"));
        assert!(tags.contains("#tags[1/3]\ttag\tdocs\n"));
        assert!(tags.contains("> omitted=2 next=\"--top 3\""));

        let status = render_status_ai(&docs, &KbConfig::default(), today, None);
        assert_eq!(
            status.trim(),
            "@zing cmd=kb sub=status mode=builtin docs=2 sections=2 tags=3 stale=1 sources=0"
        );
    }
}
