//! Pure-Rust PHP OOP Core & Service symbol registry, fast search, and anti-reinvention guard (`zing php`).
//!
//! Introspects `app/Core/`, `app/Middleware/`, and `app/Services/` in ~20ms with zero PHP boot,
//! emits `docs/php-registry.json`, serves sub-5ms keyword/`@replaces` searches, and ratchets raw PHP anti-patterns.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

const DEFAULT_REGISTRY_REL: &str = "docs/php-registry.json";

#[derive(Clone, Debug)]
struct MethodEntry {
    name: String,
    visibility: String,
    is_static: bool,
    line: usize,
    signature: String,
    summary: String,
    replaces: Vec<String>,
    avoid: Vec<String>,
}

#[derive(Clone, Debug)]
struct SymbolEntry {
    scope: String, // "core" | "helper" | "middleware" | "service"
    kind: String,  // "class" | "interface" | "trait" | "enum" | "function"
    name: String,  // short name (e.g. "FileStore" or "format_human_date")
    fqcn: String,  // e.g. "App\\Core\\FileStore" or "format_human_date"
    file: String,  // relative path from project root
    line: usize,
    category: String,
    summary: String,
    signature: String, // populated for global functions
    replaces: Vec<String>,
    avoid: Vec<String>,
    methods: Vec<MethodEntry>,
}

#[derive(Default)]
struct ParsedDoc {
    summary: String,
    category: Option<String>,
    replaces: Vec<String>,
    avoid: Vec<String>,
}

struct CheckFinding {
    severity: &'static str, // "error" | "warn"
    rule: &'static str,
    file: String,
    line: usize,
    message: String,
    replacement: &'static str,
}

pub fn run(args: &[String]) -> ExitCode {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_php_usage();
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "registry" | "index" | "build" => run_registry(&args[1..]),
        "list" | "ls" => run_list(&args[1..]),
        "search" | "find" | "q" => run_search(&args[1..]),
        "get" | "show" | "info" => run_get(&args[1..]),
        "check" | "lint" => run_check(&args[1..]),
        other => {
            eprintln!("zing php: unknown subcommand '{other}'");
            print_php_usage();
            ExitCode::from(2)
        }
    }
}

fn print_php_usage() {
    eprintln!(
        "\
zing php — Pure-Rust PHP OOP Core/Service symbol map, search & anti-reinvention guard

USAGE:
  zing php registry [--root <dir>] [--out <path>] [--quiet]
  zing php list [--root <dir>] [--cat <cat>] [--scope core|helpers|middleware|services|all] [--json]
  zing php search [--root <dir>] [--scope all|core|services] [--limit <N>] [--json] <query...>
  zing php get [--root <dir>] [--json] <Class|Class::method|function>
  zing php check [--diff | --staged] [--root <dir>] [--strict] [--json] [paths...]

EXAMPLES:
  zing php registry                        # Regenerate docs/php-registry.json (~20ms)
  zing php search upload                   # Find canonical upload/file/image helpers
  zing php search move_uploaded_file       # Match @replaces / @wa-replaces annotations directly
  zing php get FileStore                   # Inspect full signatures, lines, and guardrails
  zing php check --staged                  # Ratchet raw PHP anti-patterns on staged hunks"
    );
}

fn resolve_root(explicit: Option<&str>) -> PathBuf {
    if let Some(r) = explicit {
        return PathBuf::from(r);
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("app/Core").is_dir()
            || cwd.join("app/Services").is_dir()
            || cwd.join("src").is_dir()
        {
            return cwd;
        }
    }
    PathBuf::from(".")
}

// =========================================================================
// 1. REGISTRY GENERATION (`zing php registry`)
// =========================================================================

fn run_registry(args: &[String]) -> ExitCode {
    let mut root_arg: Option<String> = None;
    let mut out_arg: Option<String> = None;
    let mut quiet = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root_arg = args.get(i).cloned();
            }
            "--out" => {
                i += 1;
                out_arg = args.get(i).cloned();
            }
            "--quiet" | "-q" => quiet = true,
            "-h" | "--help" => {
                print_php_usage();
                return ExitCode::SUCCESS;
            }
            other if !other.starts_with('-') && root_arg.is_none() => {
                root_arg = Some(other.to_string());
            }
            other => {
                eprintln!("zing php registry: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let started = Instant::now();
    let root = resolve_root(root_arg.as_deref());
    let entries = scan_workspace(&root);

    let out_path = match out_arg {
        Some(p) => PathBuf::from(p),
        None => root.join(DEFAULT_REGISTRY_REL),
    };
    if let Some(parent) = out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let json = serialize_registry_json(&entries);
    if let Err(e) = fs::write(&out_path, json) {
        eprintln!(
            "zing php registry: failed writing {}: {e}",
            out_path.display()
        );
        return ExitCode::from(1);
    }

    if !quiet {
        let core_n = entries.iter().filter(|e| e.scope == "core").count();
        let helper_n = entries.iter().filter(|e| e.scope == "helper").count();
        let mw_n = entries.iter().filter(|e| e.scope == "middleware").count();
        let svc_n = entries.iter().filter(|e| e.scope == "service").count();
        let methods_n: usize = entries.iter().map(|e| e.methods.len()).sum();
        println!(
            "Wrote {} ({core_n} core, {helper_n} helpers, {mw_n} middleware, {svc_n} services; {methods_n} methods) in {}ms",
            out_path.display(),
            started.elapsed().as_millis()
        );
    }

    ExitCode::SUCCESS
}

// =========================================================================
// 2. LIST (`zing php list`)
// =========================================================================

fn run_list(args: &[String]) -> ExitCode {
    let mut root_arg: Option<String> = None;
    let mut cat_filter: Option<String> = None;
    let mut scope_filter = String::from("default"); // core + helper + middleware
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root_arg = args.get(i).cloned();
            }
            "--cat" | "--category" => {
                i += 1;
                cat_filter = args.get(i).map(|s| s.to_ascii_lowercase());
            }
            "--scope" => {
                i += 1;
                if let Some(s) = args.get(i) {
                    scope_filter = s.to_ascii_lowercase();
                }
            }
            "--json" => as_json = true,
            "-h" | "--help" => {
                print_php_usage();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("zing php list: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let root = resolve_root(root_arg.as_deref());
    let entries = scan_workspace(&root);

    let filtered: Vec<&SymbolEntry> = entries
        .iter()
        .filter(|e| scope_matches(&e.scope, &scope_filter))
        .filter(|e| match &cat_filter {
            Some(c) => e.category.eq_ignore_ascii_case(c),
            None => true,
        })
        .collect();

    if as_json {
        let owned: Vec<SymbolEntry> = filtered.into_iter().cloned().collect();
        println!("{}", serialize_registry_json(&owned));
        return ExitCode::SUCCESS;
    }

    if filtered.is_empty() {
        println!("No PHP symbols matched.");
        return ExitCode::SUCCESS;
    }

    let mut by_cat: BTreeMap<&str, Vec<&SymbolEntry>> = BTreeMap::new();
    for entry in &filtered {
        by_cat.entry(&entry.category).or_default().push(entry);
    }

    println!("PHP Symbols ({} matched):", filtered.len());
    for (cat, list) in by_cat {
        println!("\n[{cat}]");
        for e in list {
            let summary = if e.summary.is_empty() {
                String::new()
            } else {
                format!(" — {}", truncate_str(&e.summary, 92))
            };
            if e.kind == "function" {
                println!("  {}() ({}:{}){summary}", e.name, e.file, e.line);
            } else {
                println!("  {} ({}:{}){summary}", e.fqcn, e.file, e.line);
                if !e.replaces.is_empty() {
                    println!("    replaces: {}", e.replaces.join(", "));
                }
                if !e.methods.is_empty() {
                    let names: Vec<&str> =
                        e.methods.iter().take(10).map(|m| m.name.as_str()).collect();
                    let extra = if e.methods.len() > 10 {
                        format!(" (+{} more)", e.methods.len() - 10)
                    } else {
                        String::new()
                    };
                    println!("    methods: {}{extra}", names.join(", "));
                }
            }
        }
    }

    ExitCode::SUCCESS
}

// =========================================================================
// 3. SEARCH (`zing php search`)
// =========================================================================

struct SearchHit<'a> {
    score: i32,
    entry: &'a SymbolEntry,
    method: Option<&'a MethodEntry>,
}

fn run_search(args: &[String]) -> ExitCode {
    let mut root_arg: Option<String> = None;
    let mut scope_filter = String::from("all");
    let mut limit: usize = 15;
    let mut as_json = false;
    let mut query_terms: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root_arg = args.get(i).cloned();
            }
            "--scope" => {
                i += 1;
                if let Some(s) = args.get(i) {
                    scope_filter = s.to_ascii_lowercase();
                }
            }
            "--limit" | "-n" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    limit = n.clamp(1, 100);
                }
            }
            "--json" => as_json = true,
            "-h" | "--help" => {
                print_php_usage();
                return ExitCode::SUCCESS;
            }
            other => query_terms.push(other.to_ascii_lowercase()),
        }
        i += 1;
    }

    if query_terms.is_empty() {
        eprintln!("zing php search: provide at least one search term");
        return ExitCode::from(2);
    }

    let root = resolve_root(root_arg.as_deref());
    let entries = scan_workspace(&root);

    let mut hits: Vec<SearchHit<'_>> = Vec::new();

    for entry in &entries {
        if !scope_matches(&entry.scope, &scope_filter) {
            continue;
        }
        let scope_boost: i32 = match entry.scope.as_str() {
            "core" | "helper" => 35,
            "middleware" => 20,
            _ => 0,
        };

        let class_score = score_symbol(entry, &query_terms);
        if class_score > 0 {
            hits.push(SearchHit {
                score: class_score + scope_boost,
                entry,
                method: None,
            });
        }

        for m in &entry.methods {
            let m_score = score_method(entry, m, &query_terms);
            if m_score > 0 {
                hits.push(SearchHit {
                    score: m_score + scope_boost + 5,
                    entry,
                    method: Some(m),
                });
            }
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.entry.fqcn.cmp(&b.entry.fqcn))
            .then_with(|| {
                let am = a.method.map(|m| m.name.as_str()).unwrap_or("");
                let bm = b.method.map(|m| m.name.as_str()).unwrap_or("");
                am.cmp(bm)
            })
    });

    // Deduplicate class hit if its methods already dominate top results, keep both concise
    hits.truncate(limit);

    if as_json {
        let mut out = String::from("[\n");
        for (idx, h) in hits.iter().enumerate() {
            if idx > 0 {
                out.push_str(",\n");
            }
            let (sym, line, sig, summary, replaces, avoid) = match h.method {
                Some(m) => (
                    format!("{}::{}", h.entry.fqcn, m.name),
                    m.line,
                    m.signature.as_str(),
                    m.summary.as_str(),
                    if !m.replaces.is_empty() {
                        &m.replaces
                    } else {
                        &h.entry.replaces
                    },
                    if !m.avoid.is_empty() {
                        &m.avoid
                    } else {
                        &h.entry.avoid
                    },
                ),
                None => (
                    h.entry.fqcn.clone(),
                    h.entry.line,
                    h.entry.signature.as_str(),
                    h.entry.summary.as_str(),
                    &h.entry.replaces,
                    &h.entry.avoid,
                ),
            };
            out.push_str(&format!(
                "  {{\"symbol\":{},\"scope\":{},\"category\":{},\"file\":{},\"line\":{},\"signature\":{},\"summary\":{},\"replaces\":{},\"avoid\":{},\"score\":{}}}",
                json_str(&sym),
                json_str(&h.entry.scope),
                json_str(&h.entry.category),
                json_str(&h.entry.file),
                line,
                json_str(sig),
                json_str(summary),
                json_str_array(replaces),
                json_str_array(avoid),
                h.score
            ));
        }
        out.push_str("\n]");
        println!("{out}");
        return ExitCode::SUCCESS;
    }

    if hits.is_empty() {
        println!("No PHP helpers matched '{}'.", query_terms.join(" "));
        return ExitCode::SUCCESS;
    }

    println!(
        "PHP Search '{}' ({} shown):",
        query_terms.join(" "),
        hits.len()
    );
    for h in hits {
        match h.method {
            Some(m) => {
                println!(
                    "  {}::{} [{}] ({}:{})",
                    h.entry.fqcn, m.name, h.entry.category, h.entry.file, m.line
                );
                println!("    Sig: {}", m.signature);
                if !m.summary.is_empty() {
                    println!("    Use: {}", m.summary);
                }
                let rep = if !m.replaces.is_empty() {
                    &m.replaces
                } else {
                    &h.entry.replaces
                };
                if !rep.is_empty() {
                    println!("    Replaces: {}", rep.join(", "));
                }
                for a in &m.avoid {
                    println!("    Avoid: {a}");
                }
            }
            None => {
                let label = if h.entry.kind == "function" {
                    format!("{}()", h.entry.name)
                } else {
                    h.entry.fqcn.clone()
                };
                println!(
                    "  {label} [{}] ({}:{})",
                    h.entry.category, h.entry.file, h.entry.line
                );
                if !h.entry.signature.is_empty() {
                    println!("    Sig: {}", h.entry.signature);
                }
                if !h.entry.summary.is_empty() {
                    println!("    Use: {}", h.entry.summary);
                }
                if !h.entry.replaces.is_empty() {
                    println!("    Replaces: {}", h.entry.replaces.join(", "));
                }
                for a in &h.entry.avoid {
                    println!("    Avoid: {a}");
                }
            }
        }
    }

    ExitCode::SUCCESS
}

fn score_symbol(e: &SymbolEntry, terms: &[String]) -> i32 {
    let name_l = e.name.to_ascii_lowercase();
    let fqcn_l = e.fqcn.to_ascii_lowercase();
    let cat_l = e.category.to_ascii_lowercase();
    let sum_l = e.summary.to_ascii_lowercase();
    let sig_l = e.signature.to_ascii_lowercase();
    let rep_l: Vec<String> = e.replaces.iter().map(|r| r.to_ascii_lowercase()).collect();

    let mut total = 0;
    for term in terms {
        let mut s = 0;
        if name_l == *term || fqcn_l == *term {
            s += 120;
        } else if name_l.contains(term) || fqcn_l.contains(term) {
            s += 70;
        }
        if rep_l.iter().any(|r| r == term) {
            s += 110;
        } else if rep_l.iter().any(|r| r.contains(term)) {
            s += 80;
        }
        if cat_l == *term {
            s += 60;
        }
        if sum_l.contains(term) {
            s += 30;
        }
        if sig_l.contains(term) {
            s += 15;
        }
        if s == 0 {
            return 0; // require all terms to match
        }
        total += s;
    }
    total
}

fn score_method(e: &SymbolEntry, m: &MethodEntry, terms: &[String]) -> i32 {
    let mname_l = m.name.to_ascii_lowercase();
    let cname_l = e.name.to_ascii_lowercase();
    let combined = format!("{cname_l}::{mname_l}");
    let sum_l = m.summary.to_ascii_lowercase();
    let sig_l = m.signature.to_ascii_lowercase();
    let cat_l = e.category.to_ascii_lowercase();
    let rep_l: Vec<String> = m
        .replaces
        .iter()
        .chain(e.replaces.iter())
        .map(|r| r.to_ascii_lowercase())
        .collect();

    let mut total = 0;
    let mut matched_method_specific = false;
    for term in terms {
        let mut s = 0;
        if mname_l == *term || combined == *term {
            s += 130;
            matched_method_specific = true;
        } else if mname_l.contains(term) || combined.contains(term) {
            s += 80;
            matched_method_specific = true;
        }
        if m.replaces
            .iter()
            .any(|r| r.to_ascii_lowercase().contains(term))
        {
            s += 105;
            matched_method_specific = true;
        } else if rep_l.iter().any(|r| r.contains(term)) {
            s += 45;
        }
        if sum_l.contains(term) {
            s += 45;
            matched_method_specific = true;
        }
        if sig_l.contains(term) {
            s += 25;
            matched_method_specific = true;
        }
        if cname_l.contains(term) || cat_l == *term {
            s += 20;
        }
        if s == 0 {
            return 0;
        }
        total += s;
    }
    if matched_method_specific {
        total
    } else {
        0
    }
}

// =========================================================================
// 4. GET (`zing php get`)
// =========================================================================

fn run_get(args: &[String]) -> ExitCode {
    let mut root_arg: Option<String> = None;
    let mut as_json = false;
    let mut target: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root_arg = args.get(i).cloned();
            }
            "--json" => as_json = true,
            "-h" | "--help" => {
                print_php_usage();
                return ExitCode::SUCCESS;
            }
            other => target = Some(other.to_string()),
        }
        i += 1;
    }

    let Some(raw_target) = target else {
        eprintln!("zing php get: specify a class, Class::method, or function name");
        return ExitCode::from(2);
    };

    let root = resolve_root(root_arg.as_deref());
    let entries = scan_workspace(&root);

    let norm = raw_target.trim_start_matches('\\');
    let (class_part, method_part) = match norm.split_once("::") {
        Some((c, m)) => (c, Some(m.trim_end_matches("()"))),
        None => (norm.trim_end_matches("()"), None),
    };

    let matched: Vec<&SymbolEntry> = entries
        .iter()
        .filter(|e| {
            e.fqcn.eq_ignore_ascii_case(class_part) || e.name.eq_ignore_ascii_case(class_part)
        })
        .collect();

    if matched.is_empty() {
        eprintln!(
            "zing php get: symbol '{raw_target}' not found. Try `zing php search {class_part}`."
        );
        return ExitCode::from(1);
    }

    if as_json {
        let owned: Vec<SymbolEntry> = matched.into_iter().cloned().collect();
        println!("{}", serialize_registry_json(&owned));
        return ExitCode::SUCCESS;
    }

    for e in matched {
        if let Some(mname) = method_part {
            if let Some(m) = e
                .methods
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(mname))
            {
                println!("{}::{} [{}]", e.fqcn, m.name, e.category);
                println!("File: {}:{}", e.file, m.line);
                println!("Signature: {}", m.signature);
                if !m.summary.is_empty() {
                    println!("Summary: {}", m.summary);
                }
                if !m.replaces.is_empty() {
                    println!("Replaces: {}", m.replaces.join(", "));
                } else if !e.replaces.is_empty() {
                    println!("Replaces: {}", e.replaces.join(", "));
                }
                for a in m.avoid.iter().chain(e.avoid.iter()) {
                    println!("Avoid: {a}");
                }
            } else {
                eprintln!("Method '{mname}' not found on {}.", e.fqcn);
                return ExitCode::from(1);
            }
            continue;
        }

        println!("{} ({}, {})", e.fqcn, e.kind, e.category);
        println!("File: {}:{}", e.file, e.line);
        if !e.signature.is_empty() {
            println!("Signature: {}", e.signature);
        }
        if !e.summary.is_empty() {
            println!("Summary: {}", e.summary);
        }
        if !e.replaces.is_empty() {
            println!("Replaces: {}", e.replaces.join(", "));
        }
        for a in &e.avoid {
            println!("Avoid: {a}");
        }
        if !e.methods.is_empty() {
            println!("Methods ({}):", e.methods.len());
            for m in &e.methods {
                let sum = if m.summary.is_empty() {
                    String::new()
                } else {
                    format!("\n      {}", m.summary)
                };
                println!("  L{:<4} {}{sum}", m.line, m.signature);
                if !m.replaces.is_empty() {
                    println!("      replaces: {}", m.replaces.join(", "));
                }
                for a in &m.avoid {
                    println!("      avoid: {a}");
                }
            }
        }
    }

    ExitCode::SUCCESS
}

// =========================================================================
// 5. ANTI-REINVENTION RATCHET CHECK (`zing php check`)
// =========================================================================

fn run_check(args: &[String]) -> ExitCode {
    let mut root_arg: Option<String> = None;
    let mut diff_mode = false;
    let mut staged_mode = false;
    let mut strict = false;
    let mut as_json = false;
    let mut explicit_paths: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root_arg = args.get(i).cloned();
            }
            "--diff" => diff_mode = true,
            "--staged" | "--cached" => staged_mode = true,
            "--strict" => strict = true,
            "--json" => as_json = true,
            "-h" | "--help" => {
                print_php_usage();
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("zing php check: unknown option '{other}'");
                return ExitCode::from(2);
            }
            other => explicit_paths.push(other.to_string()),
        }
        i += 1;
    }

    let root = resolve_root(root_arg.as_deref());
    let mut findings: Vec<CheckFinding> = Vec::new();

    if diff_mode || staged_mode {
        let added = collect_git_added_php_lines(&root, staged_mode);
        for (rel_file, line_no, text) in added {
            check_php_line(&rel_file, line_no, &text, &mut findings);
        }
    } else if !explicit_paths.is_empty() {
        for p in &explicit_paths {
            let full = if Path::new(p).is_absolute() {
                PathBuf::from(p)
            } else {
                root.join(p)
            };
            if full.is_file() {
                let rel = make_rel(&root, &full);
                if let Ok(content) = fs::read_to_string(&full) {
                    for (idx, line) in content.lines().enumerate() {
                        check_php_line(&rel, idx + 1, line, &mut findings);
                    }
                }
            } else if full.is_dir() {
                for f in walk_php_files(&full) {
                    let rel = make_rel(&root, &f);
                    if let Ok(content) = fs::read_to_string(&f) {
                        for (idx, line) in content.lines().enumerate() {
                            check_php_line(&rel, idx + 1, line, &mut findings);
                        }
                    }
                }
            }
        }
    } else {
        // Default: scan Controllers, Services, Models
        for dir in ["app/Controllers", "app/Services", "app/Models"] {
            let full = root.join(dir);
            if full.is_dir() {
                for f in walk_php_files(&full) {
                    let rel = make_rel(&root, &f);
                    if let Ok(content) = fs::read_to_string(&f) {
                        for (idx, line) in content.lines().enumerate() {
                            check_php_line(&rel, idx + 1, line, &mut findings);
                        }
                    }
                }
            }
        }
    }

    let error_count = findings.iter().filter(|f| f.severity == "error").count();
    let warn_count = findings.iter().filter(|f| f.severity == "warn").count();

    if as_json {
        let mut out = String::from("[\n");
        for (idx, f) in findings.iter().enumerate() {
            if idx > 0 {
                out.push_str(",\n");
            }
            out.push_str(&format!(
                "  {{\"severity\":{},\"rule\":{},\"file\":{},\"line\":{},\"message\":{},\"replacement\":{}}}",
                json_str(f.severity),
                json_str(f.rule),
                json_str(&f.file),
                f.line,
                json_str(&f.message),
                json_str(f.replacement)
            ));
        }
        out.push_str("\n]");
        println!("{out}");
    } else if findings.is_empty() {
        println!("zing php check: PASS (0 findings)");
    } else {
        for f in &findings {
            println!(
                "[{}] {}:{}: {} ({}) -> {}",
                f.severity.to_uppercase(),
                f.file,
                f.line,
                f.message,
                f.rule,
                f.replacement
            );
        }
        println!("zing php check: {error_count} error(s), {warn_count} warning(s)");
    }

    if error_count > 0 || (strict && warn_count > 0) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn check_php_line(rel_file: &str, line_no: usize, line: &str, out: &mut Vec<CheckFinding>) {
    // Only enforce on app/ PHP code; skip app/Core/ (the canonical primitives themselves) and tests/
    if !rel_file.ends_with(".php")
        || rel_file.starts_with("app/Core/")
        || rel_file.starts_with("tests/")
        || rel_file.starts_with("public/skills/")
    {
        return;
    }

    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with('*')
        || trimmed.starts_with("/*")
        || trimmed.starts_with('#')
    {
        return;
    }

    // Strip trailing inline comment for cleaner matching
    let code = strip_inline_comment(trimmed);

    if code.contains("move_uploaded_file(") {
        out.push(CheckFinding {
            severity: "error",
            rule: "raw-upload",
            file: rel_file.to_string(),
            line: line_no,
            message: "Raw move_uploaded_file() bypasses MIME/size/permission/image guardrails"
                .to_string(),
            replacement: "Use App\\Core\\FileStore::storeUpload() or FileStore::storeImage()",
        });
    }

    if code.contains("->extractTo(") {
        out.push(CheckFinding {
            severity: "error",
            rule: "unsafe-zip-extract",
            file: rel_file.to_string(),
            line: line_no,
            message: "Direct ZipArchive::extractTo() is vulnerable to Zip Slip and Zip Bombs"
                .to_string(),
            replacement: "Use App\\Core\\FileStore::extractZipSafely()",
        });
    }

    if contains_bare_call(code, "readfile") {
        out.push(CheckFinding {
            severity: "warn",
            rule: "raw-readfile",
            file: rel_file.to_string(),
            line: line_no,
            message: "Raw readfile() skips unified containment, CSP sandbox, ETag, and Range handling".to_string(),
            replacement: "Use App\\Core\\FileStreamer::stream()/download() or Controller::streamPrivateFile()",
        });
    }

    if code.contains("HTTP_RANGE") {
        out.push(CheckFinding {
            severity: "warn",
            rule: "raw-range-stream",
            file: rel_file.to_string(),
            line: line_no,
            message: "Hand-rolled HTTP_RANGE byte streaming duplicates RFC 9110 Range logic"
                .to_string(),
            replacement: "Use App\\Core\\FileStreamer::stream() or streamAbsolute()",
        });
    }

    if contains_bare_call(code, "curl_init") {
        out.push(CheckFinding {
            severity: "warn",
            rule: "raw-curl",
            file: rel_file.to_string(),
            line: line_no,
            message: "Raw curl_init() risks missing timeouts, DNS/TLS sharing, or SSRF guards"
                .to_string(),
            replacement: "Use App\\Core\\HttpClient::get()/postJson()/request()/fetchPublic()",
        });
    }

    if (contains_bare_call(code, "shell_exec")
        || contains_bare_call(code, "passthru")
        || contains_bare_call(code, "system"))
        && !code.contains("function ")
    {
        out.push(CheckFinding {
            severity: "warn",
            rule: "raw-shell-exec",
            file: rel_file.to_string(),
            line: line_no,
            message: "Shell-interpolated process execution increases command-injection & hang risk"
                .to_string(),
            replacement: "Use App\\Core\\Process::run([$bin, ...], timeoutSeconds: ...)",
        });
    }

    if contains_bare_call(code, "openssl_encrypt") {
        out.push(CheckFinding {
            severity: "warn",
            rule: "raw-openssl-encrypt",
            file: rel_file.to_string(),
            line: line_no,
            message: "Hand-rolled openssl_encrypt() risks key/nonce inconsistencies across modules"
                .to_string(),
            replacement:
                "Use App\\Core\\Crypto::encrypt()/decrypt() (libsodium XChaCha20-Poly1305 AEAD)",
        });
    }

    if contains_bare_call(code, "apcu_fetch") || contains_bare_call(code, "apcu_store") {
        out.push(CheckFinding {
            severity: "warn",
            rule: "raw-apcu",
            file: rel_file.to_string(),
            line: line_no,
            message: "Raw apcu_fetch()/apcu_store() skips unified prefixing and CLI fallback"
                .to_string(),
            replacement: "Use App\\Core\\Cache::get()/set()/remember()/forgetPrefix()",
        });
    }

    if code.contains("imagecreatefrom") {
        out.push(CheckFinding {
            severity: "warn",
            rule: "raw-gd-decode",
            file: rel_file.to_string(),
            line: line_no,
            message:
                "Direct GD imagecreatefrom*() skips decompression-bomb pixel caps & EXIF stripping"
                    .to_string(),
            replacement:
                "Use App\\Core\\FileStore::storeImage() or App\\Core\\ImageCompressor::compress()",
        });
    }
}

fn contains_bare_call(code: &str, fn_name: &str) -> bool {
    let needle = format!("{fn_name}(");
    let mut start = 0;
    while let Some(pos) = code[start..].find(&needle) {
        let abs = start + pos;
        let prev = code[..abs].chars().next_back();
        let is_bare = match prev {
            None => true,
            Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '>' || c == ':' => false,
            Some(_) => true,
        };
        if is_bare {
            return true;
        }
        start = abs + needle.len();
    }
    false
}

fn strip_inline_comment(line: &str) -> &str {
    // Simple non-string-aware split only when `//` is preceded by whitespace and not `://`
    let bytes = line.as_bytes();
    for i in 1..bytes.len().saturating_sub(1) {
        if bytes[i] == b'/'
            && bytes[i + 1] == b'/'
            && bytes[i - 1] != b':'
            && bytes[i - 1].is_ascii_whitespace()
        {
            return &line[..i];
        }
    }
    line
}

fn collect_git_added_php_lines(root: &Path, staged: bool) -> Vec<(String, usize, String)> {
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-U0"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push("*.php");

    let output = match Command::new("git").current_dir(root).args(&args).output() {
        Ok(o) if o.status.success() => o.stdout,
        _ => return Vec::new(),
    };
    let text = String::from_utf8_lossy(&output);

    let mut current_file = String::new();
    let mut current_line: usize = 0;
    let mut results = Vec::new();

    for raw in text.lines() {
        if let Some(rest) = raw.strip_prefix("+++ b/") {
            current_file = rest.to_string();
            continue;
        }
        if raw.starts_with("@@ ") {
            if let Some(plus_idx) = raw.find('+') {
                let after = &raw[plus_idx + 1..];
                let num_str: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                current_line = num_str.parse::<usize>().unwrap_or(1);
            }
            continue;
        }
        if let Some(added) = raw.strip_prefix('+') {
            if !raw.starts_with("+++") && !current_file.is_empty() {
                results.push((current_file.clone(), current_line, added.to_string()));
                current_line += 1;
            }
        }
    }

    results
}

// =========================================================================
// PHP SOURCE SCANNER & PARSER
// =========================================================================

fn scan_workspace(root: &Path) -> Vec<SymbolEntry> {
    let mut entries = Vec::new();

    // 1. app/Core (excluding Components/)
    let core_dir = root.join("app/Core");
    if core_dir.is_dir() {
        for file in walk_php_files(&core_dir) {
            let rel = make_rel(root, &file);
            if rel.starts_with("app/Core/Components/") {
                continue;
            }
            let scope = if rel == "app/Core/helpers.php" {
                "helper"
            } else {
                "core"
            };
            parse_php_file(&file, &rel, scope, &mut entries);
        }
    }

    // 2. app/Middleware
    let mw_dir = root.join("app/Middleware");
    if mw_dir.is_dir() {
        for file in walk_php_files(&mw_dir) {
            let rel = make_rel(root, &file);
            parse_php_file(&file, &rel, "middleware", &mut entries);
        }
    }

    // 3. app/Services
    let svc_dir = root.join("app/Services");
    if svc_dir.is_dir() {
        for file in walk_php_files(&svc_dir) {
            let rel = make_rel(root, &file);
            parse_php_file(&file, &rel, "service", &mut entries);
        }
    }

    entries.sort_by(|a, b| {
        scope_rank(&a.scope)
            .cmp(&scope_rank(&b.scope))
            .then_with(|| a.fqcn.cmp(&b.fqcn))
            .then_with(|| a.line.cmp(&b.line))
    });

    entries
}

fn scope_rank(scope: &str) -> u8 {
    match scope {
        "core" => 0,
        "helper" => 1,
        "middleware" => 2,
        _ => 3,
    }
}

fn scope_matches(scope: &str, filter: &str) -> bool {
    match filter {
        "all" => true,
        "default" => matches!(scope, "core" | "helper" | "middleware"),
        "helpers" | "helper" => scope == "helper",
        "services" | "service" => scope == "service",
        other => scope == other,
    }
}

fn parse_php_file(path: &Path, rel: &str, scope: &str, out: &mut Vec<SymbolEntry>) {
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let lines: Vec<&str> = content.lines().collect();

    let mut namespace = String::new();
    let mut in_docblock = false;
    let mut doc_lines: Vec<String> = Vec::new();
    let mut pending_doc: Option<ParsedDoc> = None;

    let mut current_class: Option<SymbolEntry> = None;
    let mut brace_depth: i32 = 0;
    let mut class_brace_depth: i32 = 0;
    let mut seen_methods: HashSet<String> = HashSet::new();

    let mut idx = 0;
    while idx < lines.len() {
        let line_no = idx + 1;
        let raw = lines[idx];
        let trimmed = raw.trim();

        // Track docblocks `/** ... */`
        if in_docblock {
            if let Some(end_pos) = trimmed.find("*/") {
                doc_lines.push(trimmed[..end_pos].to_string());
                pending_doc = Some(parse_docblock(&doc_lines));
                doc_lines.clear();
                in_docblock = false;
            } else {
                doc_lines.push(trimmed.to_string());
            }
            idx += 1;
            continue;
        }

        if let Some(after_open) = trimmed.strip_prefix("/**") {
            if let Some(end_pos) = after_open.find("*/") {
                let single = vec![after_open[..end_pos].to_string()];
                pending_doc = Some(parse_docblock(&single));
            } else {
                doc_lines.clear();
                doc_lines.push(after_open.to_string());
                in_docblock = true;
            }
            idx += 1;
            continue;
        }

        // Namespace declaration
        if trimmed.starts_with("namespace ") && trimmed.ends_with(';') {
            namespace = trimmed["namespace ".len()..trimmed.len() - 1]
                .trim()
                .to_string();
            idx += 1;
            continue;
        }

        // Skip attributes / blank lines / single-line comments without clearing docblock
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("#[")
            || trimmed.starts_with('#')
        {
            idx += 1;
            continue;
        }

        // Global functions (app/Core/helpers.php)
        if scope == "helper" && current_class.is_none() {
            if let Some(fn_name) = parse_global_fn_name(trimmed) {
                let (sig, end_idx) = collect_signature(&lines, idx);
                let doc = pending_doc.take().unwrap_or_default();
                let category = doc
                    .category
                    .unwrap_or_else(|| infer_category(&fn_name, rel, scope));
                out.push(SymbolEntry {
                    scope: "helper".to_string(),
                    kind: "function".to_string(),
                    name: fn_name.clone(),
                    fqcn: fn_name,
                    file: rel.to_string(),
                    line: line_no,
                    category,
                    summary: doc.summary,
                    signature: sig,
                    replaces: doc.replaces,
                    avoid: doc.avoid,
                    methods: Vec::new(),
                });
                for line in lines.iter().take(end_idx + 1).skip(idx) {
                    brace_depth += count_braces(line);
                }
                idx = end_idx + 1;
                continue;
            }
        }

        // Class / interface / trait / enum declaration
        if current_class.is_none() {
            if let Some((kind, name)) = parse_type_decl(trimmed) {
                let doc = pending_doc.take().unwrap_or_default();
                let fqcn = if namespace.is_empty() {
                    name.clone()
                } else {
                    format!("{namespace}\\{name}")
                };
                let category = doc
                    .category
                    .unwrap_or_else(|| infer_category(&name, rel, scope));
                current_class = Some(SymbolEntry {
                    scope: scope.to_string(),
                    kind,
                    name,
                    fqcn,
                    file: rel.to_string(),
                    line: line_no,
                    category,
                    summary: doc.summary,
                    signature: String::new(),
                    replaces: doc.replaces,
                    avoid: doc.avoid,
                    methods: Vec::new(),
                });
                seen_methods.clear();
                class_brace_depth = brace_depth;
                brace_depth += count_braces(trimmed);
                idx += 1;
                continue;
            }
        }

        // Methods inside a class
        if let Some(ref mut cls) = current_class {
            let allow_protected = cls.fqcn == "App\\Core\\Controller";
            if let Some((vis, is_static, mname)) = parse_method_header(trimmed, allow_protected) {
                if !mname.starts_with("__") && !seen_methods.contains(&mname) {
                    let (sig, end_idx) = collect_signature(&lines, idx);
                    let doc = pending_doc.take().unwrap_or_default();
                    seen_methods.insert(mname.clone());
                    cls.methods.push(MethodEntry {
                        name: mname,
                        visibility: vis,
                        is_static,
                        line: line_no,
                        signature: sig,
                        summary: doc.summary,
                        replaces: doc.replaces,
                        avoid: doc.avoid,
                    });
                    for line in lines.iter().take(end_idx + 1).skip(idx) {
                        brace_depth += count_braces(line);
                    }
                    idx = end_idx + 1;
                    if brace_depth <= class_brace_depth && idx > 0 {
                        if let Some(done) = current_class.take() {
                            out.push(done);
                        }
                    }
                    continue;
                }
            }
        }

        // Non-declaration statement clears pending docblock unless it's `if (!function_exists(...))`
        if !trimmed.starts_with("if (!function_exists(") {
            pending_doc = None;
        }

        brace_depth += count_braces(trimmed);
        if current_class.is_some() && brace_depth <= class_brace_depth && trimmed.contains('}') {
            if let Some(done) = current_class.take() {
                out.push(done);
            }
        }

        idx += 1;
    }

    if let Some(done) = current_class.take() {
        out.push(done);
    }
}

fn parse_docblock(raw_lines: &[String]) -> ParsedDoc {
    let mut doc = ParsedDoc::default();
    let mut summary_parts: Vec<String> = Vec::new();
    let mut in_summary = true;

    for raw in raw_lines {
        let clean = raw.trim().trim_start_matches('*').trim();
        if clean.is_empty() {
            if !summary_parts.is_empty() {
                in_summary = false;
            }
            continue;
        }
        if let Some(rest) = clean.strip_prefix("@wa-category") {
            let val = rest.trim();
            if !val.is_empty() {
                doc.category = Some(val.to_ascii_lowercase());
            }
            in_summary = false;
            continue;
        }
        if let Some(rest) = clean.strip_prefix("@wa-replaces") {
            for item in rest.split(',') {
                let t = item.trim();
                if !t.is_empty() {
                    doc.replaces.push(t.to_string());
                }
            }
            in_summary = false;
            continue;
        }
        if let Some(rest) = clean.strip_prefix("@wa-avoid") {
            let val = rest.trim();
            if !val.is_empty() {
                doc.avoid.push(val.to_string());
            }
            in_summary = false;
            continue;
        }
        if clean.starts_with('@') {
            in_summary = false;
            continue;
        }
        if in_summary && !clean.starts_with('-') {
            summary_parts.push(clean.to_string());
            if clean.ends_with('.') {
                in_summary = false;
            }
        }
    }

    doc.summary = summary_parts.join(" ");
    doc
}

fn parse_type_decl(line: &str) -> Option<(String, String)> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    let mut pos = 0;
    while pos < tokens.len() && matches!(tokens[pos], "final" | "abstract" | "readonly") {
        pos += 1;
    }
    let kind = *tokens.get(pos)?;
    if !matches!(kind, "class" | "interface" | "trait" | "enum") {
        return None;
    }
    let raw_name = *tokens.get(pos + 1)?;
    let name: String = raw_name
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        return None;
    }
    Some((kind.to_string(), name))
}

fn parse_global_fn_name(line: &str) -> Option<String> {
    let rest = line.strip_prefix("function ")?;
    let name: String = rest
        .trim_start_matches('&')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

fn parse_method_header(line: &str, allow_protected: bool) -> Option<(String, bool, String)> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let fn_pos = tokens.iter().position(|t| *t == "function")?;
    let before = &tokens[..fn_pos];

    let mut vis: Option<&str> = None;
    let mut is_static = false;
    for &t in before {
        match t {
            "public" => vis = Some("public"),
            "protected" if allow_protected => vis = Some("protected"),
            "private" | "protected" => return None,
            "static" => is_static = true,
            "final" | "abstract" => {}
            _ => return None,
        }
    }
    let vis = vis?;
    let raw_name = *tokens.get(fn_pos + 1)?;
    let name: String = raw_name
        .trim_start_matches('&')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        return None;
    }
    Some((vis.to_string(), is_static, name))
}

fn collect_signature(lines: &[&str], start_idx: usize) -> (String, usize) {
    let mut parts = Vec::new();
    let mut end_idx = start_idx;
    let max_idx = (start_idx + 18).min(lines.len().saturating_sub(1));

    for (k, raw) in lines.iter().enumerate().take(max_idx + 1).skip(start_idx) {
        let t = raw.trim();
        end_idx = k;
        if let Some(brace_pos) = t.find('{') {
            let head = t[..brace_pos].trim();
            if !head.is_empty() {
                parts.push(head.to_string());
            }
            break;
        }
        if let Some(semi_pos) = t.find(';') {
            let head = t[..semi_pos].trim();
            if !head.is_empty() {
                parts.push(head.to_string());
            }
            break;
        }
        parts.push(t.to_string());
    }

    let joined = parts.join(" ");
    let compact = collapse_sig_whitespace(&joined);
    (compact, end_idx)
}

fn collapse_sig_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.replace("( ", "(")
        .replace(" )", ")")
        .replace(" ,", ",")
        .trim()
        .to_string()
}

fn count_braces(line: &str) -> i32 {
    let mut delta = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut prev = '\0';
    for ch in line.chars() {
        if ch == '\'' && !in_double && prev != '\\' {
            in_single = !in_single;
        } else if ch == '"' && !in_single && prev != '\\' {
            in_double = !in_double;
        } else if !in_single && !in_double {
            if ch == '{' {
                delta += 1;
            } else if ch == '}' {
                delta -= 1;
            }
        }
        prev = ch;
    }
    delta
}

fn infer_category(name: &str, rel: &str, scope: &str) -> String {
    if scope == "middleware" {
        return "middleware".to_string();
    }
    let n = name.to_ascii_lowercase();
    let r = rel.to_ascii_lowercase();
    if n.contains("cache") || n.contains("apcu") {
        return "cache".to_string();
    }
    if n.contains("file") || n.contains("upload") || n.contains("storage") {
        return "storage".to_string();
    }
    if n.contains("http") || n.contains("gateway") || n.contains("client") {
        return "http".to_string();
    }
    if n.contains("crypto")
        || n.contains("token")
        || n.contains("csrf")
        || n.contains("guard")
        || n.contains("auth")
        || n.contains("session")
    {
        return "security".to_string();
    }
    if n.contains("image")
        || n.contains("media")
        || n.contains("avatar")
        || n.contains("audio")
        || n.contains("video")
    {
        return "media".to_string();
    }
    if n.contains("date") || n.contains("time") || n.contains("duration") {
        return "dates".to_string();
    }
    if n.contains("json") {
        return "json".to_string();
    }
    if n.contains("format") || n.contains("bytes") || n.contains("emoji") {
        return "format".to_string();
    }
    if n.contains("html") || n.contains("markdown") || n == "e" || n == "__" {
        return "html".to_string();
    }
    if n.contains("validat") {
        return "validation".to_string();
    }
    if n.contains("binary") || n.contains("process") {
        return "process".to_string();
    }
    if n.contains("queue") {
        return "queue".to_string();
    }
    if r.contains("/database/")
        || n.contains("database")
        || n.contains("query")
        || n.contains("model")
        || n.contains("migration")
    {
        return "db".to_string();
    }
    if n.contains("route")
        || n.contains("request")
        || n.contains("controller")
        || n.contains("pipeline")
        || n.contains("errorpage")
    {
        return "routing".to_string();
    }
    if n.contains("mail") {
        return "mail".to_string();
    }
    if n.contains("log") {
        return "logging".to_string();
    }
    if n.contains("config")
        || n.contains("setting")
        || n.contains("theme")
        || n.contains("module")
        || n.contains("alert")
        || n.contains("tabs")
    {
        return "core".to_string();
    }
    if scope == "service" {
        return "service".to_string();
    }
    "core".to_string()
}

// =========================================================================
// FILESYSTEM & JSON HELPERS
// =========================================================================

fn walk_php_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk_php_inner(dir, &mut files);
    files.sort();
    files
}

fn walk_php_inner(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_php_inner(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("php") {
            out.push(p);
        }
    }
}

fn make_rel(root: &Path, full: &Path) -> String {
    full.strip_prefix(root)
        .unwrap_or(full)
        .to_string_lossy()
        .replace('\\', "/")
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_str_array(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| json_str(s)).collect();
    format!("[{}]", parts.join(", "))
}

fn serialize_registry_json(entries: &[SymbolEntry]) -> String {
    let mut out = String::from("{\n  \"schema_version\": 1,\n  \"symbols\": [\n");
    for (idx, e) in entries.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        out.push_str("    {\n");
        out.push_str(&format!("      \"scope\": {},\n", json_str(&e.scope)));
        out.push_str(&format!("      \"kind\": {},\n", json_str(&e.kind)));
        out.push_str(&format!("      \"name\": {},\n", json_str(&e.name)));
        out.push_str(&format!("      \"fqcn\": {},\n", json_str(&e.fqcn)));
        out.push_str(&format!("      \"file\": {},\n", json_str(&e.file)));
        out.push_str(&format!("      \"line\": {},\n", e.line));
        out.push_str(&format!("      \"category\": {},\n", json_str(&e.category)));
        out.push_str(&format!("      \"summary\": {},\n", json_str(&e.summary)));
        if !e.signature.is_empty() {
            out.push_str(&format!(
                "      \"signature\": {},\n",
                json_str(&e.signature)
            ));
        }
        out.push_str(&format!(
            "      \"replaces\": {},\n",
            json_str_array(&e.replaces)
        ));
        out.push_str(&format!("      \"avoid\": {},\n", json_str_array(&e.avoid)));
        out.push_str("      \"methods\": [");
        if !e.methods.is_empty() {
            out.push('\n');
            for (mi, m) in e.methods.iter().enumerate() {
                if mi > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&format!(
                    "        {{\"name\": {}, \"visibility\": {}, \"static\": {}, \"line\": {}, \"signature\": {}, \"summary\": {}, \"replaces\": {}, \"avoid\": {}}}",
                    json_str(&m.name),
                    json_str(&m.visibility),
                    m.is_static,
                    m.line,
                    json_str(&m.signature),
                    json_str(&m.summary),
                    json_str_array(&m.replaces),
                    json_str_array(&m.avoid)
                ));
            }
            out.push_str("\n      ");
        }
        out.push_str("]\n    }");
    }
    out.push_str("\n  ]\n}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docblock_annotations() {
        let lines = vec![
            " Safe atomic filesystem and upload helper.".to_string(),
            " * @wa-category storage".to_string(),
            " * @wa-replaces move_uploaded_file, $_FILES, ZipArchive::extractTo".to_string(),
            " * @wa-avoid Never trust client filename extensions.".to_string(),
        ];
        let parsed = parse_docblock(&lines);
        assert_eq!(parsed.summary, "Safe atomic filesystem and upload helper.");
        assert_eq!(parsed.category.as_deref(), Some("storage"));
        assert_eq!(
            parsed.replaces,
            vec!["move_uploaded_file", "$_FILES", "ZipArchive::extractTo"]
        );
        assert_eq!(
            parsed.avoid,
            vec!["Never trust client filename extensions."]
        );
    }

    #[test]
    fn detects_raw_upload_and_zip_slip() {
        let mut findings = Vec::new();
        check_php_line(
            "app/Controllers/DemoController.php",
            42,
            "    if (move_uploaded_file($tmp, $dest)) {",
            &mut findings,
        );
        check_php_line(
            "app/Services/DemoService.php",
            88,
            "    $zip->extractTo($dir);",
            &mut findings,
        );
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].rule, "raw-upload");
        assert_eq!(findings[0].severity, "error");
        assert_eq!(findings[1].rule, "unsafe-zip-extract");
        assert_eq!(findings[1].severity, "error");
    }

    #[test]
    fn detects_raw_crypto_and_apcu_warnings() {
        let mut findings = Vec::new();
        check_php_line(
            "app/Services/SecretService.php",
            12,
            "    $c = openssl_encrypt($plain, 'aes-256-gcm', $k, OPENSSL_RAW_DATA, $iv, $tag);",
            &mut findings,
        );
        check_php_line(
            "app/Services/CacheyService.php",
            25,
            "    $v = apcu_fetch('foo');",
            &mut findings,
        );
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].rule, "raw-openssl-encrypt");
        assert_eq!(findings[1].rule, "raw-apcu");
    }

    #[test]
    fn exempts_core_primitives_from_check() {
        let mut findings = Vec::new();
        check_php_line(
            "app/Core/FileStore.php",
            137,
            "    move_uploaded_file($tmpPath, $destPath);",
            &mut findings,
        );
        assert!(findings.is_empty());
    }
}
