//! Zero-dependency local library registry, agent mentor cards, vendoring, drift & hygiene checker (`zing libs`).
//!
//! Reads `<user_config_dir>/libs.toml` containing `[[lib]]` entries with `tier = "public"|"private"`.
//! Supports:
//! - `list` / `search` (with `--json`, `--lang` matching `bindings`, and `synonyms`)
//! - `show <lib>` (agent-ready mentor card with verified features, profiles, recipes & `docs_refs`)
//! - `blueprint <kind>` (starter crate/config/profile checklist for new apps)
//! - `sync <projects_dir>` (auto-generates `libs.toml` from `.zing-lib.toml` + real `Cargo.toml`s)
//! - `vendor <lib> --dest <dir>` + `drift [dir]` (provenance-tracked `.zing-vendor.toml` snapshots)
//! - `check [--public] [--strict] [--hygiene]` (blocks private leaks, nudges replacements, flags personalized defaults)

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::ai;
use crate::config::{
    expand_tilde, load_project_config, parse_toml_string, parse_toml_string_array,
    strip_inline_comment, user_config_dir,
};

#[derive(Debug, Default, Clone)]
pub struct LibEntry {
    pub name: String,
    pub tier: String,
    pub lang: String,
    pub version: String,
    pub path: Option<PathBuf>,
    pub bindings: Vec<String>,
    pub features: Vec<String>,
    pub capabilities: Vec<String>,
    pub synonyms: Vec<String>,
    pub replaces: Vec<String>,
    pub docs_refs: Vec<String>,
    pub notes: String,
}

#[derive(Debug, Default, Clone)]
struct LibMetaExtras {
    profiles: BTreeMap<String, Vec<String>>,
    recipes: BTreeMap<String, String>,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut config_override: Option<PathBuf> = None;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut forwarded = Vec::with_capacity(args.len());

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                let Some(p) = args.get(i + 1) else {
                    if ai_early {
                        ai::eprint_err("libs", "--config requires a file path", None);
                    } else {
                        eprintln!("zing libs: --config requires a file path");
                    }
                    return ExitCode::from(2);
                };
                config_override = Some(expand_tilde(p));
                i += 2;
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
                            ai::eprint_err("libs", msg, None);
                        } else {
                            eprintln!("zing libs: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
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
                "libs",
                "missing subcommand",
                Some("use list|search|check|drift"),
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
        .or_else(|| env::var("ZING_LIBS_CONFIG").ok().map(|s| expand_tilde(&s)))
        .or_else(|| user_config_dir().map(|d| d.join("libs.toml")));
    let libs = cfg_path
        .as_deref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|raw| parse_libs_toml(&raw))
        .unwrap_or_default();

    match forwarded[0].as_str() {
        "list" => cmd_list(&libs, &forwarded[1..], as_ai, top),
        "search" => cmd_search(&libs, &forwarded[1..], as_ai, top),
        "show" => cmd_show(&libs, &forwarded[1..]),
        "blueprint" => cmd_blueprint(&libs, &forwarded[1..]),
        "sync" => cmd_sync(&libs, cfg_path.as_deref(), &forwarded[1..]),
        "vendor" => cmd_vendor(&libs, &forwarded[1..]),
        "drift" => cmd_drift(&libs, &forwarded[1..], as_ai, top),
        "check" => cmd_check(&libs, &forwarded[1..], as_ai, top),
        other => {
            if as_ai {
                ai::eprint_err(
                    "libs",
                    &format!("unknown subcommand '{other}'"),
                    Some("use list|search|check|drift"),
                );
            } else {
                eprintln!("zing libs: unknown subcommand '{other}'");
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
  zing libs [--config <libs.toml>] [--ai] [--top <N>] <subcommand> [args...]

SUBCOMMANDS:
  list [--tier public|private] [--lang <l>]              List registered reusable libraries
  search [--json] <query...>                             Search capabilities, synonyms, and replacements
  show <lib> [--lang <l>] [--profile <p>]                Print agent mentor card (features, recipes, docs)
  blueprint <daemon|cli|php-ext|parser|mobile>           Starter library & profile checklist for new apps
  sync <projects_dir> [--out <file>] [--dry-run]         Auto-sync libs.toml from .zing-lib.toml + Cargo.toml
  vendor <lib> --dest <dir> [--as <name>] [--modules a,b] Snapshot an app-owned copy with .zing-vendor.toml
  drift [dir]                                            Detect vendored-copy & floating-git drift
  check [--public] [--strict] [--hygiene] [project_dir]  Block private deps, nudge replacements & hygiene"
    );
}

pub fn parse_libs_toml(raw: &str) -> Vec<LibEntry> {
    let mut entries = Vec::new();
    let mut cur: Option<LibEntry> = None;

    for line in raw.lines() {
        let clean = strip_inline_comment(line).trim();
        if clean.is_empty() {
            continue;
        }
        if clean == "[[lib]]" {
            if let Some(e) = cur.take() {
                if !e.name.is_empty() {
                    entries.push(e);
                }
            }
            cur = Some(LibEntry {
                tier: "private".to_string(),
                lang: "rust".to_string(),
                ..LibEntry::default()
            });
            continue;
        }
        if clean.starts_with('[') && clean.ends_with(']') {
            if let Some(e) = cur.take() {
                if !e.name.is_empty() {
                    entries.push(e);
                }
            }
            continue;
        }
        let Some(entry) = cur.as_mut() else {
            continue;
        };
        let Some((k, v)) = clean.split_once('=') else {
            continue;
        };
        let val = v.trim();
        apply_lib_kv(entry, k.trim(), val);
    }
    if let Some(e) = cur {
        if !e.name.is_empty() {
            entries.push(e);
        }
    }
    entries
}

fn apply_lib_kv(entry: &mut LibEntry, key: &str, val: &str) {
    match key {
        "name" => {
            if let Some(s) = parse_toml_string(val) {
                entry.name = s;
            }
        }
        "tier" => {
            if let Some(s) = parse_toml_string(val) {
                entry.tier = s.to_ascii_lowercase();
            }
        }
        "lang" => {
            if let Some(s) = parse_toml_string(val) {
                entry.lang = s.to_ascii_lowercase();
            }
        }
        "version" => {
            if let Some(s) = parse_toml_string(val) {
                entry.version = s;
            }
        }
        "path" => {
            if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                entry.path = Some(expand_tilde(&s));
            }
        }
        "bindings" => entry.bindings = parse_toml_string_array(val),
        "features" => entry.features = parse_toml_string_array(val),
        "capabilities" => entry.capabilities = parse_toml_string_array(val),
        "synonyms" => entry.synonyms = parse_toml_string_array(val),
        "replaces" => entry.replaces = parse_toml_string_array(val),
        "docs_refs" => entry.docs_refs = parse_toml_string_array(val),
        "notes" => {
            if let Some(s) = parse_toml_string(val) {
                entry.notes = s;
            }
        }
        _ => {}
    }
}

/// Parses a per-library `.zing-lib.toml` file (including `[profiles]` and multiline `[recipes]`).
fn parse_zing_lib_manifest(raw: &str, lib_dir: &Path) -> (LibEntry, LibMetaExtras) {
    let mut entry = LibEntry {
        tier: "private".to_string(),
        lang: "rust".to_string(),
        path: Some(lib_dir.to_path_buf()),
        ..LibEntry::default()
    };
    let mut extras = LibMetaExtras::default();
    let mut section = String::new();
    let mut multiline_key: Option<String> = None;
    let mut multiline_buf = String::new();
    let mut array_key: Option<(String, String)> = None;
    let mut array_buf = String::new();

    for line in raw.lines() {
        if let Some(ref mkey) = multiline_key {
            if let Some(end_idx) = line.find("\"\"\"") {
                multiline_buf.push_str(&line[..end_idx]);
                extras
                    .recipes
                    .insert(mkey.clone(), multiline_buf.trim().to_string());
                multiline_key = None;
                multiline_buf.clear();
            } else {
                multiline_buf.push_str(line);
                multiline_buf.push('\n');
            }
            continue;
        }

        if let Some((ref asec, ref akey)) = array_key {
            let chunk = strip_inline_comment(line).trim();
            if !chunk.is_empty() {
                array_buf.push(' ');
                array_buf.push_str(chunk);
            }
            if chunk.contains(']') {
                match asec.as_str() {
                    "" => apply_lib_kv(&mut entry, akey, &array_buf),
                    "profiles" => {
                        extras
                            .profiles
                            .insert(akey.clone(), parse_toml_string_array(&array_buf));
                    }
                    _ => {}
                }
                array_key = None;
                array_buf.clear();
            }
            continue;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
            continue;
        }

        let Some((k_raw, v_raw)) = line.split_once('=') else {
            continue;
        };
        let key = k_raw.trim();
        let val_trimmed = v_raw.trim();

        if section == "recipes" && val_trimmed.starts_with("\"\"\"") {
            let after_open = &val_trimmed[3..];
            if let Some(end_idx) = after_open.find("\"\"\"") {
                extras
                    .recipes
                    .insert(key.to_string(), after_open[..end_idx].trim().to_string());
            } else {
                multiline_key = Some(key.to_string());
                multiline_buf.clear();
                if !after_open.is_empty() {
                    multiline_buf.push_str(after_open);
                    multiline_buf.push('\n');
                }
            }
            continue;
        }

        let clean_val = strip_inline_comment(val_trimmed).trim();
        if (section.is_empty() || section == "profiles")
            && clean_val.starts_with('[')
            && !clean_val.contains(']')
        {
            array_key = Some((section.clone(), key.to_string()));
            array_buf.clear();
            array_buf.push_str(clean_val);
            continue;
        }
        match section.as_str() {
            "" => apply_lib_kv(&mut entry, key, clean_val),
            "profiles" => {
                // Support both `lean = ["fast"]` and `lean = { features = ["fast"], notes = "..." }`.
                let feat_slice = if clean_val.starts_with('{') {
                    clean_val
                        .find('[')
                        .and_then(|s| clean_val[s..].find(']').map(|e| &clean_val[s..=s + e]))
                        .unwrap_or("[]")
                } else {
                    clean_val
                };
                extras
                    .profiles
                    .insert(key.to_string(), parse_toml_string_array(feat_slice));
            }
            "recipes" => {
                if let Some(s) = parse_toml_string(clean_val) {
                    extras.recipes.insert(key.to_string(), s);
                }
            }
            _ => {}
        }
    }

    // Hydrate exact version & features from sibling `Cargo.toml` so metadata never lies.
    let cargo_path = lib_dir.join("Cargo.toml");
    if let Ok(cargo_raw) = fs::read_to_string(&cargo_path) {
        let (pkg_name, version, features) = parse_cargo_package_meta(&cargo_raw);
        if entry.name.is_empty() {
            if let Some(n) = pkg_name {
                entry.name = n;
            }
        }
        if let Some(v) = version {
            entry.version = v;
        }
        entry.features = features;
    }

    (entry, extras)
}

fn parse_cargo_package_meta(raw: &str) -> (Option<String>, Option<String>, Vec<String>) {
    let mut name = None;
    let mut version = None;
    let mut features = Vec::new();
    let mut sec = String::new();

    for line in raw.lines() {
        let clean = strip_inline_comment(line).trim();
        if clean.is_empty() {
            continue;
        }
        if clean.starts_with('[') && clean.ends_with(']') {
            sec = clean[1..clean.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = clean.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match sec.as_str() {
            "package" | "workspace.package" => {
                if key == "name" && name.is_none() {
                    name = parse_toml_string(val);
                } else if key == "version" && version.is_none() {
                    if let Some(s) = parse_toml_string(val) {
                        version = Some(s);
                    }
                }
            }
            "features"
                if key != "default" && !key.is_empty() && !features.iter().any(|f| f == key) =>
            {
                features.push(key.to_string());
            }
            _ => {}
        }
    }
    (name, version, features)
}

fn render_list_ai(shown_libs: &[&LibEntry], top: Option<usize>) -> String {
    let total = shown_libs.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "libs",
        &[("sub", "list".to_string()), ("total", total.to_string())],
    );
    if total > 0 {
        ai::write_section(
            &mut out,
            "libs",
            shown,
            total,
            None,
            &["name", "tier", "lang", "ver", "capabilities"],
        );
        for lib in shown_libs.iter().take(shown) {
            let caps = if lib.capabilities.is_empty() {
                lib.notes.clone()
            } else {
                lib.capabilities.join(",")
            };
            let lang_col = if lib.bindings.is_empty() {
                lib.lang.clone()
            } else {
                lib.bindings.join("/")
            };
            ai::write_row(
                &mut out,
                &[
                    (&lib.name, 32),
                    (&lib.tier, 16),
                    (&lang_col, 24),
                    (&lib.version, 16),
                    (&caps, ai::TEXT_CAP),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total} | --tier public|private"),
        );
    }
    out
}

fn cmd_list(libs: &[LibEntry], args: &[String], as_ai: bool, top: Option<usize>) -> ExitCode {
    let mut tier_filter: Option<String> = None;
    let mut lang_filter: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tier" => {
                let Some(v) = args.get(i + 1) else {
                    if as_ai {
                        ai::eprint_err("libs list", "--tier requires public or private", None);
                    } else {
                        eprintln!("zing libs list: --tier requires public or private");
                    }
                    return ExitCode::from(2);
                };
                tier_filter = Some(v.to_ascii_lowercase());
                i += 2;
            }
            "--lang" => {
                let Some(v) = args.get(i + 1) else {
                    if as_ai {
                        ai::eprint_err("libs list", "--lang requires a language name", None);
                    } else {
                        eprintln!("zing libs list: --lang requires a language name");
                    }
                    return ExitCode::from(2);
                };
                lang_filter = Some(v.to_ascii_lowercase());
                i += 2;
            }
            _ => i += 1,
        }
    }

    let shown: Vec<&LibEntry> = libs
        .iter()
        .filter(|l| {
            tier_filter
                .as_deref()
                .is_none_or(|t| l.tier.eq_ignore_ascii_case(t))
                && lang_filter.as_deref().is_none_or(|lg| {
                    l.lang.eq_ignore_ascii_case(lg)
                        || l.bindings.iter().any(|b| b.eq_ignore_ascii_case(lg))
                })
        })
        .collect();

    if as_ai {
        print!("{}", render_list_ai(&shown, top));
        return ExitCode::SUCCESS;
    }

    if shown.is_empty() {
        println!("0 libraries registered");
        return ExitCode::SUCCESS;
    }

    for lib in shown {
        let caps = if lib.capabilities.is_empty() {
            lib.notes.as_str()
        } else {
            &lib.capabilities.join(", ")
        };
        let lang_col = if lib.bindings.is_empty() {
            lib.lang.clone()
        } else {
            lib.bindings.join("/")
        };
        println!(
            "{:<18} [{:<7}] {:<14} {}",
            lib.name, lib.tier, lang_col, caps
        );
    }
    ExitCode::SUCCESS
}

fn render_search_ai(query: &str, hits: &[(usize, &LibEntry)], top: Option<usize>) -> String {
    let total = hits.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "libs",
        &[
            ("sub", "search".to_string()),
            ("query", query.to_string()),
            ("hits", total.to_string()),
        ],
    );
    if total > 0 {
        ai::write_section(
            &mut out,
            "libs",
            shown,
            total,
            None,
            &[
                "name",
                "score",
                "tier",
                "lang",
                "ver",
                "capabilities",
                "replaces",
            ],
        );
        for &(score, lib) in hits.iter().take(shown) {
            let score_s = score.to_string();
            let lang_col = if lib.bindings.is_empty() {
                lib.lang.clone()
            } else {
                lib.bindings.join("/")
            };
            let caps = if lib.capabilities.is_empty() {
                lib.notes.clone()
            } else {
                lib.capabilities.join(",")
            };
            let replaces = lib.replaces.join(",");
            ai::write_row(
                &mut out,
                &[
                    (&lib.name, 32),
                    (&score_s, 0),
                    (&lib.tier, 16),
                    (&lang_col, 24),
                    (&lib.version, 16),
                    (&caps, ai::TEXT_CAP),
                    (&replaces, 48),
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

fn cmd_search(libs: &[LibEntry], args: &[String], as_ai: bool, top: Option<usize>) -> ExitCode {
    let mut as_json = false;
    let mut terms = Vec::new();
    for a in args {
        if a == "--json" {
            as_json = true;
        } else {
            terms.push(a.to_ascii_lowercase());
        }
    }
    if terms.is_empty() {
        if as_ai {
            ai::eprint_err(
                "libs search",
                "missing search query",
                Some("zing libs search --ai <query>"),
            );
        } else {
            eprintln!("usage: zing libs search [--json] <query...>");
        }
        return ExitCode::from(2);
    }
    let query = terms.join(" ");
    let mut hits = Vec::new();
    for lib in libs {
        let hay = format!(
            "{} {} {} {} {} {} {} {} {}",
            lib.name,
            lib.tier,
            lib.lang,
            lib.bindings.join(" "),
            lib.features.join(" "),
            lib.capabilities.join(" "),
            lib.synonyms.join(" "),
            lib.replaces.join(" "),
            lib.notes
        )
        .to_ascii_lowercase();
        let score = terms.iter().filter(|t| hay.contains(t.as_str())).count();
        if score > 0 {
            hits.push((score, lib));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));

    if as_ai {
        print!("{}", render_search_ai(&query, &hits, top));
        return ExitCode::SUCCESS;
    }

    if as_json {
        print!("[");
        for (idx, (_score, lib)) in hits.iter().enumerate() {
            if idx > 0 {
                print!(",");
            }
            print!(
                "{{\"name\":{},\"tier\":{},\"lang\":{},\"version\":{},\"path\":{},\"features\":[{}],\"capabilities\":[{}],\"notes\":{}}}",
                json_escape(&lib.name),
                json_escape(&lib.tier),
                json_escape(&lib.lang),
                json_escape(&lib.version),
                json_escape(&lib.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()),
                lib.features.iter().map(|s| json_escape(s)).collect::<Vec<_>>().join(","),
                lib.capabilities.iter().map(|s| json_escape(s)).collect::<Vec<_>>().join(","),
                json_escape(&lib.notes),
            );
        }
        println!("]");
        return ExitCode::SUCCESS;
    }

    if hits.is_empty() {
        println!("0 matching libraries");
        return ExitCode::SUCCESS;
    }
    for (_score, lib) in hits {
        let ver = if lib.version.is_empty() {
            String::new()
        } else {
            format!(" v{}", lib.version)
        };
        println!("{}{} [{}] ({})", lib.name, ver, lib.tier, lib.lang);
        if let Some(ref p) = lib.path {
            println!("  path:         {}", p.display());
        }
        if !lib.bindings.is_empty() {
            println!("  bindings:     {}", lib.bindings.join(", "));
        }
        if !lib.features.is_empty() {
            println!("  features:     {}", lib.features.join(", "));
        }
        if !lib.capabilities.is_empty() {
            println!("  capabilities: {}", lib.capabilities.join(", "));
        }
        if !lib.replaces.is_empty() {
            println!("  replaces:     {}", lib.replaces.join(", "));
        }
        if !lib.docs_refs.is_empty() {
            println!("  docs:         {}", lib.docs_refs.join(", "));
        }
        if !lib.notes.is_empty() {
            println!("  notes:        {}", lib.notes);
        }
    }
    ExitCode::SUCCESS
}

fn cmd_show(libs: &[LibEntry], args: &[String]) -> ExitCode {
    let mut name: Option<String> = None;
    let mut lang_opt: Option<String> = None;
    let mut profile_opt: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--lang" => {
                lang_opt = args.get(i + 1).map(|s| s.to_ascii_lowercase());
                i += 2;
            }
            "--profile" => {
                profile_opt = args.get(i + 1).cloned();
                i += 2;
            }
            other => {
                if name.is_none() {
                    name = Some(other.to_string());
                }
                i += 1;
            }
        }
    }

    let Some(target) = name else {
        eprintln!("usage: zing libs show <lib> [--lang <l>] [--profile <p>]");
        return ExitCode::from(2);
    };

    let Some(lib) = libs
        .iter()
        .find(|l| normalize_crate_name(&l.name) == normalize_crate_name(&target))
    else {
        eprintln!("zing libs show: library '{target}' not found in registry");
        return ExitCode::FAILURE;
    };

    let extras = lib
        .path
        .as_ref()
        .and_then(|p| {
            fs::read_to_string(p.join(".zing-lib.toml"))
                .ok()
                .map(|r| (r, p))
        })
        .map(|(raw, p)| parse_zing_lib_manifest(&raw, p).1)
        .unwrap_or_default();

    let ver = if lib.version.is_empty() {
        "unversioned".to_string()
    } else {
        format!("v{}", lib.version)
    };
    println!("=== {} ({}) [{}] ===", lib.name, ver, lib.tier);
    if !lib.notes.is_empty() {
        println!("{}", lib.notes);
    }
    if let Some(ref p) = lib.path {
        println!("path:         {}", p.display());
    }
    if !lib.bindings.is_empty() {
        println!("bindings:     {}", lib.bindings.join(", "));
    } else {
        println!("lang:         {}", lib.lang);
    }
    if !lib.features.is_empty() {
        println!("features:     {}", lib.features.join(", "));
    }
    if !lib.capabilities.is_empty() {
        println!("capabilities: {}", lib.capabilities.join(", "));
    }
    if !lib.replaces.is_empty() {
        println!("replaces:     {}", lib.replaces.join(", "));
    }
    if !lib.docs_refs.is_empty() {
        println!("docs_refs:    {}", lib.docs_refs.join(", "));
    }
    if !extras.profiles.is_empty() {
        println!("profiles:");
        for (pname, feats) in &extras.profiles {
            if profile_opt.as_deref().is_none_or(|want| want == pname) {
                println!(
                    "  {pname:<12} -> default-features = false, features = [{}]",
                    feats
                        .iter()
                        .map(|f| format!("\"{f}\""))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
    }
    let want_lang = lang_opt.as_deref().unwrap_or(&lib.lang);
    if let Some(recipe) = extras
        .recipes
        .get(want_lang)
        .or_else(|| extras.recipes.values().next())
    {
        println!("recipe ({want_lang}):");
        for line in recipe.lines() {
            println!("  {line}");
        }
    } else if lib.lang == "rust" {
        let p = lib
            .path
            .as_ref()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|| format!("../{}", lib.name));
        println!("recipe (rust):");
        println!("  {} = {{ path = \"{}\" }}", lib.name, p);
    }
    ExitCode::SUCCESS
}

fn cmd_blueprint(libs: &[LibEntry], args: &[String]) -> ExitCode {
    let kind = args
        .first()
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if kind.is_empty() {
        eprintln!("usage: zing libs blueprint <daemon|cli|php-ext|parser|mobile>");
        return ExitCode::from(2);
    }

    let (title, rec_libs, docs, notes): (&str, &[&str], &[&str], &[&str]) = match kind.as_str() {
        "daemon" => (
            "Rust Long-Running Daemon",
            &["gtfo-sec", "gtfo-net", "gtfo-math", "sqwsh", "jarrah-json", "dinkydb"],
            &[
                "RUST_OPTIMIZATION_AND_BEST_PRACTICES.md",
                "TOML_CONFIGURATION_STANDARD.md",
                "SECURITY_AND_SANDBOX_STANDARD.md",
                "HARDWARE_ACCELERATION_STANDARD.md",
            ],
            &[
                "Use #![forbid(unsafe_code)] in engine/protocol crates; quarantine SIMD/FFI in leaf crates",
                "Use mimalloc + panic = \"abort\" + lto = \"thin\" (lto = \"fat\" in release-dist)",
                "Use TOML v1.1 (toml = \"1\") with Config::from_toml_str() + immediate .validate()",
                "Drop std::sync::Mutex before every .await; enable clippy::await_holding_lock",
                "Validate DNS-resolved SocketAddrs via gtfo-net::validate_connect_addrs (no DNS rebinding)",
            ],
        ),
        "cli" => (
            "Lean Zero/Low-Dep Rust CLI",
            &["sqwsh", "jarrah-json", "gtfo-sec", "gtfo-math", "piccy"],
            &[
                "RUST_OPTIMIZATION_AND_BEST_PRACTICES.md#4.1",
                "TOML_CONFIGURATION_STANDARD.md",
                "HARDWARE_ACCELERATION_STANDARD.md",
            ],
            &[
                "Skip tokio/hyper/serde if synchronous std I/O over a reusable buffer suffices",
                "Never compile distributed binaries with -C target-cpu=native (use runtime SIMD dispatch)",
                "Avoid GPU/Vulkan init on single-shot turns (20-100ms cold-start crossover law)",
            ],
        ),
        "php-ext" => (
            "Native Rust Zend PHP 8.5+ Extension (.so)",
            &["gtfo-php", "sqwsh", "jarrah-json", "gtfo-math", "gtfo-sec", "gtfo-net"],
            &[
                "PHP_EXTENSIONS_STANDARD.md",
                "RUST_OPTIMIZATION_AND_BEST_PRACTICES.md#1.5",
            ],
            &[
                "Split pure #![forbid(unsafe_code)] protocol crate from thin cdylib Zend binding crate",
                "Wrap every zif_handler in gtfo_php::zend::catch_zend_panic",
                "Use ShapeTemplate for associative rows (never overwrite Bucket.val.u2)",
                "Use gtfo_php::shm::SealedShmMapping for >= 64 KiB AF_UNIX payloads",
                "Reset persistent worker state deterministically in RSHUTDOWN",
            ],
        ),
        "parser" => (
            "Zero-Copy Parser / Document Engine",
            &["jarrah-json", "yabby-xml", "gander-mime", "scribbly-md", "kooks-feed", "sqwsh"],
            &[
                "RUST_OPTIMIZATION_AND_BEST_PRACTICES.md#1",
                "HARDWARE_ACCELERATION_STANDARD.md#2",
            ],
            &[
                "Use flat Vec<Slot> arenas with u32 IDs + 16B inline ByteView strings",
                "Enforce hard depth, byte, and expansion-ratio caps; zero .unwrap() on untrusted bytes",
                "Use reusable TapeBuf / jump-table dispatch + fast-path bailout",
            ],
        ),
        "mobile" => (
            "Android / Cross-Platform Mobile App",
            &["gtfo-android-core", "dinkydb", "scribbly-md", "piccy"],
            &[
                "LIBRARY_AND_VIBE_CODING_STANDARD.md",
                "SECURITY_AND_SANDBOX_STANDARD.md",
            ],
            &[
                "Store tokens/secrets in GtfoStrongBoxVault (never raw SharedPreferences)",
                "Bridge heavy Rust engines via panic-guarded JNI cdylibs (dinkydb-ffi, scribbly-md)",
            ],
        ),
        other => {
            eprintln!("zing libs blueprint: unknown kind '{other}' (expected daemon|cli|php-ext|parser|mobile)");
            return ExitCode::from(2);
        }
    };

    println!("=== Blueprint: {title} ===");
    println!("Recommended libraries (run `zing libs show <name>` for recipes):");
    for &lname in rec_libs {
        if let Some(lib) = libs.iter().find(|l| l.name == lname) {
            println!("  - {:<18} [{}] {}", lib.name, lib.tier, lib.notes);
        } else {
            println!("  - {lname:<18} (not yet in libs.toml)");
        }
    }
    println!("Studio docs (projects/docs/):");
    for d in docs {
        println!("  - {d}");
    }
    println!("Non-negotiable guardrails:");
    for n in notes {
        println!("  * {n}");
    }
    ExitCode::SUCCESS
}

fn cmd_sync(existing: &[LibEntry], default_cfg: Option<&Path>, args: &[String]) -> ExitCode {
    let mut scan_dir: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = default_cfg.map(Path::to_path_buf);
    let mut dry_run = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                out_path = args.get(i + 1).map(|s| expand_tilde(s));
                i += 2;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            other => {
                if scan_dir.is_none() {
                    scan_dir = Some(expand_tilde(other));
                }
                i += 1;
            }
        }
    }

    let Some(root) = scan_dir else {
        eprintln!("usage: zing libs sync <projects_dir> [--out <libs.toml>] [--dry-run]");
        return ExitCode::from(2);
    };

    let mut discovered_files = Vec::new();
    collect_named_files(&root, ".zing-lib.toml", 0, 3, &mut discovered_files);
    discovered_files.sort();

    let mut merged: BTreeMap<String, LibEntry> = BTreeMap::new();
    // Seed existing entries first, hydrating real Cargo.toml version/features when path exists.
    for old in existing {
        let mut hydrated = old.clone();
        if let Some(ref p) = hydrated.path {
            if let Ok(cargo_raw) = fs::read_to_string(p.join("Cargo.toml")) {
                let (_n, ver, feats) = parse_cargo_package_meta(&cargo_raw);
                if let Some(v) = ver {
                    hydrated.version = v;
                }
                if !feats.is_empty() || hydrated.lang == "rust" {
                    hydrated.features = feats;
                }
            }
        }
        merged.insert(hydrated.name.clone(), hydrated);
    }

    // Override/add every `.zing-lib.toml` source of truth.
    for manifest in &discovered_files {
        let Ok(raw) = fs::read_to_string(manifest) else {
            continue;
        };
        let lib_dir = manifest.parent().unwrap_or(&root);
        let (entry, _extras) = parse_zing_lib_manifest(&raw, lib_dir);
        if !entry.name.is_empty() {
            merged.insert(entry.name.clone(), entry);
        }
    }

    let rendered = render_libs_toml(&merged);
    if dry_run {
        print!("{rendered}");
        return ExitCode::SUCCESS;
    }

    let Some(dest) = out_path else {
        eprintln!("zing libs sync: could not resolve output path (pass --out <file>)");
        return ExitCode::from(2);
    };
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(e) = fs::write(&dest, rendered) {
        eprintln!("zing libs sync: failed writing {}: {e}", dest.display());
        return ExitCode::FAILURE;
    }
    println!(
        "libs sync: {} library entries written to {} ({} from .zing-lib.toml)",
        merged.len(),
        dest.display(),
        discovered_files.len()
    );
    ExitCode::SUCCESS
}

fn render_libs_toml(entries: &BTreeMap<String, LibEntry>) -> String {
    let mut out = String::from(
        "# Dual-Tier Library Registry for `zing libs` (auto-synced via `zing libs sync`)\n\
         # Tier-1 (`public`): safe to depend on from public repos.\n\
         # Tier-2 (`private`): blocked in public repos (`zing libs check --public`).\n\n",
    );
    // Group public first, then private, sorted alphabetically within each tier.
    for tier in ["public", "private"] {
        for lib in entries.values().filter(|e| e.tier == tier) {
            out.push_str("[[lib]]\n");
            out.push_str(&format!("name = {}\n", toml_quote(&lib.name)));
            out.push_str(&format!("tier = {}\n", toml_quote(&lib.tier)));
            out.push_str(&format!("lang = {}\n", toml_quote(&lib.lang)));
            if !lib.version.is_empty() {
                out.push_str(&format!("version = {}\n", toml_quote(&lib.version)));
            }
            if let Some(ref p) = lib.path {
                out.push_str(&format!(
                    "path = {}\n",
                    toml_quote(&p.display().to_string())
                ));
            }
            if !lib.bindings.is_empty() {
                out.push_str(&format!("bindings = {}\n", toml_array(&lib.bindings)));
            }
            out.push_str(&format!("features = {}\n", toml_array(&lib.features)));
            out.push_str(&format!(
                "capabilities = {}\n",
                toml_array(&lib.capabilities)
            ));
            if !lib.synonyms.is_empty() {
                out.push_str(&format!("synonyms = {}\n", toml_array(&lib.synonyms)));
            }
            out.push_str(&format!("replaces = {}\n", toml_array(&lib.replaces)));
            if !lib.docs_refs.is_empty() {
                out.push_str(&format!("docs_refs = {}\n", toml_array(&lib.docs_refs)));
            }
            out.push_str(&format!("notes = {}\n\n", toml_quote(&lib.notes)));
        }
    }
    out
}

fn cmd_vendor(libs: &[LibEntry], args: &[String]) -> ExitCode {
    let mut lib_name: Option<String> = None;
    let mut dest_dir: Option<PathBuf> = None;
    let mut local_name: Option<String> = None;
    let mut modules: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dest" => {
                dest_dir = args.get(i + 1).map(|s| expand_tilde(s));
                i += 2;
            }
            "--as" => {
                local_name = args.get(i + 1).cloned();
                i += 2;
            }
            "--modules" => {
                if let Some(m) = args.get(i + 1) {
                    modules = m
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                i += 2;
            }
            other => {
                if lib_name.is_none() {
                    lib_name = Some(other.to_string());
                }
                i += 1;
            }
        }
    }

    let (Some(target), Some(dest)) = (lib_name, dest_dir) else {
        eprintln!("usage: zing libs vendor <lib> --dest <dir> [--as <local_name>] [--modules a,b]");
        return ExitCode::from(2);
    };

    let Some(lib) = libs
        .iter()
        .find(|l| normalize_crate_name(&l.name) == normalize_crate_name(&target))
    else {
        eprintln!("zing libs vendor: library '{target}' not found in registry");
        return ExitCode::FAILURE;
    };
    let Some(ref src_root) = lib.path else {
        eprintln!("zing libs vendor: library '{}' has no local path", lib.name);
        return ExitCode::FAILURE;
    };

    let src_dir = src_root.join("src");
    let dst_src = dest.join("src");
    if let Err(e) = fs::create_dir_all(&dst_src) {
        eprintln!(
            "zing libs vendor: failed creating {}: {e}",
            dst_src.display()
        );
        return ExitCode::FAILURE;
    }

    let mut copied_files: Vec<(String, u64)> = Vec::new();
    let mut rs_files = Vec::new();
    collect_rs_files(&src_dir, 0, &mut rs_files);
    rs_files.sort();

    for file in rs_files {
        let rel = file.strip_prefix(&src_dir).unwrap_or(&file);
        let rel_str = rel.display().to_string().replace('\\', "/");
        if !modules.is_empty() && rel_str != "lib.rs" {
            let stem = rel_str.trim_end_matches(".rs");
            if !modules
                .iter()
                .any(|m| stem == m || stem.starts_with(&format!("{m}/")))
            {
                continue;
            }
        }
        let target_file = dst_src.join(rel);
        if let Some(p) = target_file.parent() {
            let _ = fs::create_dir_all(p);
        }
        let Ok(bytes) = fs::read(&file) else {
            continue;
        };
        if let Err(e) = fs::write(&target_file, &bytes) {
            eprintln!(
                "zing libs vendor: failed writing {}: {e}",
                target_file.display()
            );
            return ExitCode::FAILURE;
        }
        copied_files.push((format!("src/{rel_str}"), fnv1a_64(&bytes)));
    }

    // Copy Cargo.toml (renaming `[package].name` if `--as` was specified).
    if let Ok(mut cargo_raw) = fs::read_to_string(src_root.join("Cargo.toml")) {
        if let Some(ref alias) = local_name {
            cargo_raw = cargo_raw.replacen(
                &format!("name = \"{}\"", lib.name),
                &format!("name = \"{alias}\""),
                1,
            );
        }
        let _ = fs::write(dest.join("Cargo.toml"), cargo_raw);
    }

    let rev = git_head_short(src_root).unwrap_or_else(|| "unknown".to_string());
    let mut prov = format!(
        "# Auto-generated by `zing libs vendor` — tracks upstream provenance for `zing libs drift`\n\
         upstream = {}\n\
         upstream_version = {}\n\
         upstream_rev = {}\n\
         upstream_path = {}\n",
        toml_quote(&lib.name),
        toml_quote(&lib.version),
        toml_quote(&rev),
        toml_quote(&src_root.display().to_string()),
    );
    if !modules.is_empty() {
        prov.push_str(&format!("modules = {}\n", toml_array(&modules)));
    }
    prov.push_str("\n[files]\n");
    for (rel, h) in &copied_files {
        prov.push_str(&format!("{} = \"{h:016x}\"\n", toml_quote(rel)));
    }
    if let Err(e) = fs::write(dest.join(".zing-vendor.toml"), prov) {
        eprintln!("zing libs vendor: failed writing provenance: {e}");
        return ExitCode::FAILURE;
    }

    println!(
        "libs vendor: snapshotted '{}' ({}@{}) -> {} ({} file(s))",
        lib.name,
        lib.version,
        rev,
        dest.display(),
        copied_files.len()
    );
    ExitCode::SUCCESS
}

#[derive(Debug, Default)]
struct VendorProvenance {
    upstream: String,
    upstream_version: String,
    upstream_rev: String,
    upstream_path: Option<PathBuf>,
    file_hashes: BTreeMap<String, String>,
}

fn parse_vendor_provenance(raw: &str) -> VendorProvenance {
    let mut p = VendorProvenance::default();
    let mut in_files = false;
    for line in raw.lines() {
        let clean = strip_inline_comment(line).trim();
        if clean.is_empty() {
            continue;
        }
        if clean.starts_with('[') && clean.ends_with(']') {
            in_files = clean == "[files]";
            continue;
        }
        let Some((k, v)) = clean.split_once('=') else {
            continue;
        };
        let key = k.trim().trim_matches('"');
        let Some(val) = parse_toml_string(v.trim()) else {
            continue;
        };
        if in_files {
            p.file_hashes.insert(key.to_string(), val);
        } else {
            match key {
                "upstream" => p.upstream = val,
                "upstream_version" => p.upstream_version = val,
                "upstream_rev" => p.upstream_rev = val,
                "upstream_path" => p.upstream_path = Some(expand_tilde(&val)),
                _ => {}
            }
        }
    }
    p
}

fn cmd_drift(libs: &[LibEntry], args: &[String], as_ai: bool, top: Option<usize>) -> ExitCode {
    let root = args
        .first()
        .map(|s| expand_tilde(s))
        .unwrap_or_else(|| PathBuf::from("."));

    let mut vendor_files = Vec::new();
    collect_named_files(&root, ".zing-vendor.toml", 0, 4, &mut vendor_files);
    vendor_files.sort();

    struct VendorRow {
        rel: String,
        upstream: String,
        rev: String,
        local_edits: usize,
        upstream_edits: usize,
    }
    let mut vendor_rows: Vec<VendorRow> = Vec::new();
    let mut drifted = 0usize;
    for vf in &vendor_files {
        let Ok(raw) = fs::read_to_string(vf) else {
            continue;
        };
        let prov = parse_vendor_provenance(&raw);
        let crate_dir = vf.parent().unwrap_or(&root);
        let rel = crate_dir.strip_prefix(&root).unwrap_or(crate_dir);

        let upstream_root = libs
            .iter()
            .find(|l| l.name == prov.upstream)
            .and_then(|l| l.path.clone())
            .or(prov.upstream_path.clone());

        let mut local_edits = 0usize;
        let mut upstream_edits = 0usize;
        for (f_rel, snap_hash) in &prov.file_hashes {
            if let Ok(lb) = fs::read(crate_dir.join(f_rel)) {
                if format!("{:016x}", fnv1a_64(&lb)) != *snap_hash {
                    local_edits += 1;
                }
            }
            if let Some(ref up) = upstream_root {
                if let Ok(ub) = fs::read(up.join(f_rel)) {
                    if format!("{:016x}", fnv1a_64(&ub)) != *snap_hash {
                        upstream_edits += 1;
                    }
                }
            }
        }

        if local_edits > 0 || upstream_edits > 0 {
            drifted += 1;
        }
        vendor_rows.push(VendorRow {
            rel: rel.display().to_string(),
            upstream: prov.upstream,
            rev: prov.upstream_rev,
            local_edits,
            upstream_edits,
        });
    }

    // Also inspect Cargo.toml manifests for floating git deps without tag/rev.
    let mut manifests = Vec::new();
    collect_cargo_manifests(&root, 0, &mut manifests);
    manifests.sort();
    let mut floating_rows: Vec<(String, String)> = Vec::new();
    for m in &manifests {
        let Ok(raw) = fs::read_to_string(m) else {
            continue;
        };
        let rel = m.strip_prefix(&root).unwrap_or(m);
        for line in raw.lines() {
            let clean = strip_inline_comment(line).trim();
            if clean.contains("git =") && !clean.contains("tag =") && !clean.contains("rev =") {
                floating_rows.push((rel.display().to_string(), clean.to_string()));
            }
        }
    }

    if as_ai {
        let mut out = String::new();
        ai::write_header(
            &mut out,
            "libs",
            &[
                ("sub", "drift".to_string()),
                ("vendored", vendor_rows.len().to_string()),
                ("drifted", drifted.to_string()),
                ("floating", floating_rows.len().to_string()),
            ],
        );
        if !vendor_rows.is_empty() {
            let total = vendor_rows.len();
            let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
            ai::write_section(
                &mut out,
                "vendor",
                shown,
                total,
                None,
                &[
                    "path",
                    "upstream",
                    "rev",
                    "status",
                    "local_edits",
                    "upstream_edits",
                ],
            );
            for r in vendor_rows.iter().take(shown) {
                let st = if r.local_edits == 0 && r.upstream_edits == 0 {
                    "in-sync"
                } else {
                    "drift"
                };
                let le = r.local_edits.to_string();
                let ue = r.upstream_edits.to_string();
                ai::write_row(
                    &mut out,
                    &[
                        (&r.rel, ai::PATH_CAP),
                        (&r.upstream, 32),
                        (&r.rev, 16),
                        (st, 0),
                        (&le, 0),
                        (&ue, 0),
                    ],
                );
            }
            ai::write_omitted(
                &mut out,
                total.saturating_sub(shown),
                &format!("--top {total}"),
            );
        }
        if !floating_rows.is_empty() {
            let total = floating_rows.len();
            let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
            ai::write_section(
                &mut out,
                "floating",
                shown,
                total,
                None,
                &["manifest", "dep"],
            );
            for (rel, dep) in floating_rows.iter().take(shown) {
                ai::write_row(&mut out, &[(rel, ai::PATH_CAP), (dep, ai::TEXT_CAP)]);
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

    for r in &vendor_rows {
        let status = if r.local_edits == 0 && r.upstream_edits == 0 {
            "IN-SYNC".to_string()
        } else {
            format!(
                "DRIFT (local_edits={}, upstream_updates={})",
                r.local_edits, r.upstream_edits
            )
        };
        println!(
            "VENDOR {:<32} <- {}@{} : {status}",
            r.rel, r.upstream, r.rev
        );
    }
    for (rel, clean) in &floating_rows {
        println!("FLOATING-GIT {rel}: {clean}");
    }

    println!(
        "libs drift: {} vendored snapshot(s) ({} drifted), {} floating git dep(s)",
        vendor_rows.len(),
        drifted,
        floating_rows.len()
    );
    ExitCode::SUCCESS
}

struct DepUse {
    name: String,
    path_val: Option<String>,
    is_dev: bool,
}

fn render_check_ai(
    repo_kind: &str,
    manifests: usize,
    errors: &[String],
    tips: &[String],
    failed: bool,
    top: Option<usize>,
) -> String {
    let mut rows: Vec<(&str, &str)> = Vec::with_capacity(errors.len() + tips.len());
    for e in errors {
        rows.push(("error", e.as_str()));
    }
    for t in tips {
        rows.push(("tip", t.as_str()));
    }
    let total = rows.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);

    let mut out = String::new();
    ai::write_header(
        &mut out,
        "libs",
        &[
            ("sub", "check".to_string()),
            ("repo", repo_kind.to_string()),
            ("manifests", manifests.to_string()),
            ("errors", errors.len().to_string()),
            ("tips", tips.len().to_string()),
            ("status", if failed { "fail" } else { "pass" }.to_string()),
        ],
    );
    if total > 0 {
        ai::write_section(&mut out, "findings", shown, total, None, &["sev", "msg"]);
        for (sev, msg) in rows.iter().take(shown) {
            ai::write_row(&mut out, &[(sev, 0), (msg, ai::TEXT_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    out
}

fn cmd_check(libs: &[LibEntry], args: &[String], as_ai: bool, top: Option<usize>) -> ExitCode {
    let mut force_public = false;
    let mut strict = false;
    let mut hygiene = false;
    let mut project_dir = PathBuf::from(".");

    for arg in args {
        match arg.as_str() {
            "--public" => force_public = true,
            "--strict" => strict = true,
            "--hygiene" => hygiene = true,
            other => project_dir = PathBuf::from(other),
        }
    }

    let zcfg = load_project_config(&project_dir);
    let is_public = force_public || zcfg.public;

    let mut manifests = Vec::new();
    collect_cargo_manifests(&project_dir, 0, &mut manifests);
    manifests.sort();

    let (mut errors, tips) = evaluate_manifests(&manifests, &project_dir, libs, is_public);
    if hygiene {
        let hygiene_errs = evaluate_public_hygiene(&manifests, &project_dir, is_public);
        errors.extend(hygiene_errs);
    }

    let repo_kind = if is_public { "public" } else { "private" };
    let failed = !errors.is_empty() || (strict && !tips.is_empty());

    if as_ai {
        print!(
            "{}",
            render_check_ai(repo_kind, manifests.len(), &errors, &tips, failed, top)
        );
        return if failed {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }

    for msg in &errors {
        eprintln!("{msg}");
    }
    for msg in &tips {
        println!("{msg}");
    }

    println!(
        "libs check ({repo_kind}): {} manifest(s), {} error(s), {} tip(s)",
        manifests.len(),
        errors.len(),
        tips.len()
    );

    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn evaluate_public_hygiene(manifests: &[PathBuf], root: &Path, is_public: bool) -> Vec<String> {
    let mut errors = Vec::new();
    let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());

    // 1. Flag out-of-workspace sibling `../` path deps in public repos.
    if is_public {
        for manifest in manifests {
            let Ok(raw) = fs::read_to_string(manifest) else {
                continue;
            };
            let rel = manifest
                .strip_prefix(root)
                .unwrap_or(manifest)
                .display()
                .to_string();
            let manifest_dir = manifest.parent().unwrap_or(root);
            let (_pkg, deps) = parse_cargo_manifest(&raw);
            for dep in deps {
                if let Some(ref pv) = dep.path_val {
                    let resolved = fs::canonicalize(manifest_dir.join(pv))
                        .unwrap_or_else(|_| manifest_dir.join(pv));
                    if !resolved.starts_with(&canon_root) {
                        errors.push(format!(
                            "ERROR [external-path-dep]: {rel}: '{}' points outside repo ('{pv}')",
                            dep.name
                        ));
                    }
                }
            }
        }
    }

    // 2. Scan non-test source & doc files for personalized local paths and hardcoded LAN CIDRs.
    let mut files = Vec::new();
    collect_hygiene_files(root, 0, &mut files);
    for file in files {
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let rel = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .display()
            .to_string();
        let is_test_file = rel.contains("/tests/") || rel.starts_with("tests/");
        let is_rs = file.extension().and_then(|e| e.to_str()) == Some("rs");
        let mut in_cfg_test = false;
        for (idx, line) in raw.lines().enumerate() {
            let lno = idx + 1;
            if is_rs && line.trim() == "#[cfg(test)]" {
                in_cfg_test = true;
            }
            if in_cfg_test {
                continue;
            }
            if contains_local_home_or_webroot(line) {
                errors.push(format!(
                    "ERROR [hygiene-path]: {rel}:{lno}: hardcoded local home/webroot path"
                ));
            }
            if !is_test_file && contains_hardcoded_lan_ip(line) {
                errors.push(format!(
                    "ERROR [hygiene-lan-ip]: {rel}:{lno}: hardcoded RFC 1918 LAN IP/CIDR (use loopback default or RFC 5737 test IP)"
                ));
            }
        }
    }
    errors
}

fn contains_local_home_or_webroot(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.contains("/home/<user>")
        || lower.contains("/home/user")
        || lower.contains("/home/dev")
        || lower.contains("/users/you")
        || lower.contains("/var/www/html")
        || lower.contains("/var/www/app")
        || lower.contains("/var/www/example")
    {
        return false;
    }
    for marker in ["/home/", "/users/", "/var/www/"] {
        if let Some(pos) = lower.find(marker) {
            let after = &lower[pos + marker.len()..];
            let next_char = after.chars().next();
            if next_char.is_some_and(|c| c.is_ascii_alphanumeric()) {
                return true;
            }
        }
    }
    false
}

fn contains_hardcoded_lan_ip(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    // Skip RFC classifier comments/guards and explicit example placeholders.
    if lower.contains("rfc 1918")
        || lower.contains("rfc1918")
        || lower.contains("bogon")
        || lower.contains("is_private")
        || lower.contains("192.168.x")
        || lower.contains("192.168.0.0/16")
        || lower.contains("192.168.1.")
    {
        return false;
    }
    // Flag specific non-generic 192.168.<subnet>.<host> literals (e.g. home/office subnets).
    if let Some(pos) = lower.find("192.168.") {
        let rest = &lower[pos + 8..];
        let mut parts = rest.split('.');
        if let (Some(third), Some(fourth)) = (parts.next(), parts.next()) {
            let ok3 = !third.is_empty() && third.bytes().all(|b| b.is_ascii_digit());
            let fourth_digits: String = fourth.chars().take_while(|c| c.is_ascii_digit()).collect();
            if ok3 && !fourth_digits.is_empty() && third != "0" && third != "1" {
                return true;
            }
        }
    }
    false
}

fn evaluate_manifests(
    manifests: &[PathBuf],
    root: &Path,
    libs: &[LibEntry],
    is_public: bool,
) -> (Vec<String>, Vec<String>) {
    let mut errors = Vec::new();
    let mut tips = Vec::new();

    for manifest in manifests {
        let Ok(raw) = fs::read_to_string(manifest) else {
            continue;
        };
        let rel = manifest
            .strip_prefix(root)
            .unwrap_or(manifest)
            .display()
            .to_string();
        // Read optional `.zing-vendor.toml` provenance to suppress self-tips on vendored forks.
        let vendored_upstream = manifest
            .parent()
            .and_then(|d| fs::read_to_string(d.join(".zing-vendor.toml")).ok())
            .map(|vraw| normalize_crate_name(&parse_vendor_provenance(&vraw).upstream));

        let (pkg_name, deps) = parse_cargo_manifest(&raw);
        let pkg_norm = pkg_name.as_deref().map(normalize_crate_name);
        for dep in deps {
            if is_public {
                for lib in libs.iter().filter(|l| l.tier == "private") {
                    let name_hit = dep.name.eq_ignore_ascii_case(&lib.name)
                        || dep.name.eq_ignore_ascii_case(&lib.name.replace('-', "_"));
                    let path_hit = dep.path_val.as_deref().is_some_and(|pv| {
                        let norm = pv.replace('\\', "/");
                        norm.split('/').any(|seg| seg == lib.name)
                    });
                    if name_hit || path_hit {
                        errors.push(format!(
                            "ERROR [public-leak]: {rel}: depends on private library '{}'",
                            lib.name
                        ));
                    }
                }
            }
            if dep.is_dev {
                continue;
            }
            for lib in libs {
                if is_public && lib.tier == "private" {
                    continue;
                }
                let lib_norm = normalize_crate_name(&lib.name);
                // Never recommend a library to itself or to a vendored snapshot of itself.
                if pkg_norm.as_deref() == Some(lib_norm.as_str())
                    || vendored_upstream.as_deref() == Some(lib_norm.as_str())
                {
                    continue;
                }
                if lib
                    .replaces
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case(&dep.name))
                {
                    let detail = if lib.notes.is_empty() {
                        lib.capabilities.join(", ")
                    } else {
                        lib.notes.clone()
                    };
                    tips.push(format!(
                        "TIP [{}]: {rel}: '{}' can use '{}' ({detail})",
                        lib.tier, dep.name, lib.name
                    ));
                }
            }
        }
    }
    (errors, tips)
}

fn collect_cargo_manifests(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let cargo = dir.join("Cargo.toml");
    if cargo.is_file() {
        out.push(cargo);
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(
            name.as_str(),
            ".git" | "target" | "node_modules" | "dist" | "build" | "retired"
        ) {
            continue;
        }
        collect_cargo_manifests(&p, depth + 1, out);
    }
}

fn collect_named_files(
    dir: &Path,
    target_name: &str,
    depth: usize,
    max_depth: usize,
    out: &mut Vec<PathBuf>,
) {
    if depth > max_depth {
        return;
    }
    let candidate = dir.join(target_name);
    if candidate.is_file() {
        out.push(candidate);
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(
            name.as_str(),
            ".git" | "target" | "node_modules" | "dist" | "build" | "retired" | "research"
        ) {
            continue;
        }
        collect_named_files(&p, target_name, depth + 1, max_depth, out);
    }
}

fn collect_rs_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_rs_files(&p, depth + 1, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

fn collect_hygiene_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 5 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if matches!(
                name.as_str(),
                ".git" | "target" | "node_modules" | "dist" | "build" | "retired"
            ) {
                continue;
            }
            collect_hygiene_files(&p, depth + 1, out);
        } else if matches!(
            p.extension().and_then(|e| e.to_str()),
            Some("rs" | "md" | "toml" | "sh" | "php" | "kt" | "dart")
        ) && name != "Cargo.lock"
        {
            out.push(p);
        }
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn git_head_short(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(dir)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn toml_quote(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn toml_array(items: &[String]) -> String {
    let inner = items
        .iter()
        .map(|s| toml_quote(s))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{inner}]")
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn normalize_crate_name(s: &str) -> String {
    s.to_ascii_lowercase().replace('-', "_")
}

fn parse_cargo_manifest(raw: &str) -> (Option<String>, Vec<DepUse>) {
    let mut pkg_name: Option<String> = None;
    let mut deps = Vec::new();
    let mut in_package = false;
    let mut in_deps = false;
    let mut is_dev = false;

    for line in raw.lines() {
        let clean = strip_inline_comment(line).trim();
        if clean.is_empty() {
            continue;
        }
        if clean.starts_with('[') && clean.ends_with(']') {
            let sec = clean[1..clean.len() - 1].trim().to_ascii_lowercase();
            in_package = sec == "package";
            is_dev = sec == "dev-dependencies" || sec.ends_with(".dev-dependencies");
            in_deps = sec == "dependencies"
                || sec == "dev-dependencies"
                || sec == "build-dependencies"
                || sec == "workspace.dependencies"
                || sec.ends_with(".dependencies")
                || sec.ends_with(".dev-dependencies")
                || sec.ends_with(".build-dependencies");
            continue;
        }
        let Some((k, v)) = clean.split_once('=') else {
            continue;
        };
        if in_package {
            if k.trim() == "name" {
                if let Some(s) = parse_toml_string(v.trim()) {
                    pkg_name = Some(s);
                }
            }
            continue;
        }
        if !in_deps {
            continue;
        }
        let key = k.trim().trim_matches('"');
        if key.is_empty() {
            continue;
        }
        let val = v.trim();
        let path_val = extract_inline_str(val, "path");
        let alias_pkg = extract_inline_str(val, "package");
        let name = alias_pkg.unwrap_or_else(|| key.split('.').next().unwrap_or(key).to_string());
        deps.push(DepUse {
            name,
            path_val,
            is_dev,
        });
    }
    (pkg_name, deps)
}

#[cfg(test)]
fn parse_cargo_deps(raw: &str) -> Vec<DepUse> {
    parse_cargo_manifest(raw).1
}

fn extract_inline_str(val: &str, key: &str) -> Option<String> {
    let mut search_from = 0usize;
    while let Some(rel) = val[search_from..].find(key) {
        let idx = search_from + rel;
        let boundary_ok = idx == 0
            || val[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c == '{' || c == ',' || c.is_whitespace());
        if boundary_ok {
            let after = val[idx + key.len()..].trim_start();
            if let Some(after_eq) = after.strip_prefix('=').map(str::trim_start) {
                let quote = after_eq.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let rest = &after_eq[1..];
                    let end = rest.find(quote)?;
                    return Some(rest[..end].to_string());
                }
            }
        }
        search_from = idx + key.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_libs_toml_entries() {
        let raw = r#"
[[lib]]
name = "alpha-sec"
tier = "private"
lang = "rust"
version = "0.3.0"
path = "~/libs/alpha-sec"
bindings = ["rust", "cli"]
features = ["ct", "hash"]
capabilities = ["constant-time compare", "blake3"]
synonyms = ["crypto", "encryption"]
replaces = ["sha2", "md-5"]
docs_refs = ["SECURITY_AND_SANDBOX_STANDARD.md"]
notes = "Use instead of direct hash crates"

[[lib]]
name = "beta-zip"
tier = "public"
lang = "rust"
replaces = ["zip"]
"#;
        let libs = parse_libs_toml(raw);
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[0].name, "alpha-sec");
        assert_eq!(libs[0].tier, "private");
        assert_eq!(libs[0].version, "0.3.0");
        assert_eq!(libs[0].bindings, vec!["rust", "cli"]);
        assert_eq!(libs[0].synonyms, vec!["crypto", "encryption"]);
        assert_eq!(libs[0].replaces, vec!["sha2", "md-5"]);
        assert_eq!(libs[1].tier, "public");
    }

    #[test]
    fn check_public_blocks_private_deps_and_emits_tips() {
        let tmp = env::temp_dir().join(format!(
            "zing-libs-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();
        let manifest = tmp.join("Cargo.toml");
        fs::write(
            &manifest,
            "[package]\nname = \"demo\"\n[dependencies]\nalpha-sec = { path = \"../alpha-sec\" }\nzip = \"2\"\n",
        )
        .unwrap();

        let libs = parse_libs_toml(
            "[[lib]]\nname = \"alpha-sec\"\ntier = \"private\"\n[[lib]]\nname = \"beta-zip\"\ntier = \"public\"\nreplaces = [\"zip\"]\nnotes = \"bounded zip reader\"\n",
        );

        let (errs, tips) = evaluate_manifests(std::slice::from_ref(&manifest), &tmp, &libs, true);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("public-leak"));
        assert_eq!(tips.len(), 1);
        assert!(tips[0].contains("beta-zip"));

        let (priv_errs, priv_tips) = evaluate_manifests(&[manifest], &tmp, &libs, false);
        assert!(priv_errs.is_empty());
        assert_eq!(priv_tips.len(), 1);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn skips_self_vendored_and_dev_dep_tips_while_catching_leaks_and_hygiene() {
        let tmp = env::temp_dir().join(format!(
            "zing-libs-edge-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();
        let libs = parse_libs_toml(
            "[[lib]]\nname = \"alpha-sec\"\ntier = \"private\"\nreplaces = [\"sha2\"]\nnotes = \"crypto helper\"\n\
             [[lib]]\nname = \"beta-zip\"\ntier = \"public\"\nreplaces = [\"zip\"]\nnotes = \"bounded zip\"\n",
        );

        // (a) Library depending on its own replaced crate emits no self-tip.
        let self_m = tmp.join("self.toml");
        fs::write(
            &self_m,
            "[package]\nname = \"alpha-sec\"\n[dependencies]\nsha2 = \"0.10\"\n",
        )
        .unwrap();
        let (errs, tips) = evaluate_manifests(&[self_m], &tmp, &libs, false);
        assert!(errs.is_empty());
        assert!(tips.is_empty());

        // (b) Vendored fork with `.zing-vendor.toml` suppresses false-positive self-tips.
        let vend_dir = tmp.join("vendored-sec");
        fs::create_dir_all(&vend_dir).unwrap();
        let vend_m = vend_dir.join("Cargo.toml");
        fs::write(
            &vend_m,
            "[package]\nname = \"demo-sec\"\n[dependencies]\nsha2 = \"0.10\"\n",
        )
        .unwrap();
        fs::write(
            vend_dir.join(".zing-vendor.toml"),
            "upstream = \"alpha-sec\"\nupstream_version = \"0.3.0\"\n",
        )
        .unwrap();
        let (v_errs, v_tips) = evaluate_manifests(&[vend_m], &tmp, &libs, false);
        assert!(v_errs.is_empty());
        assert!(v_tips.is_empty());

        // (c) dev-dependencies skip replacement tips but still fail public-leak checks.
        let dev_m = tmp.join("dev.toml");
        fs::write(
            &dev_m,
            "[package]\nname = \"demo\"\n[dev-dependencies]\nzip = \"2\"\nalpha-sec = \"0.1\"\n",
        )
        .unwrap();
        let (errs, tips) = evaluate_manifests(&[dev_m], &tmp, &libs, true);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("alpha-sec"));
        assert!(tips.is_empty());

        // (d) Cargo package rename alias without path still triggers public-leak.
        let alias_m = tmp.join("alias.toml");
        fs::write(
            &alias_m,
            "[package]\nname = \"demo\"\n[dependencies]\nmy_db = { package = \"alpha-sec\", version = \"0.1\" }\n",
        )
        .unwrap();
        let (errs, tips) = evaluate_manifests(&[alias_m], &tmp, &libs, true);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("alpha-sec"));
        assert!(tips.is_empty());

        // (e) Hygiene helper catches hardcoded non-generic LAN IP & local user paths, ignores RFC 5737 & RFC 1918 comments.
        assert!(contains_hardcoded_lan_ip("let cidr = \"192.168.42.0/24\";"));
        assert!(!contains_hardcoded_lan_ip(
            "// 192.168.0.0/16 RFC 1918 private"
        ));
        assert!(!contains_hardcoded_lan_ip("let test = \"198.51.100.1\";"));
        assert!(contains_local_home_or_webroot(
            "cd /home/alice/projects/app"
        ));
        assert!(!contains_local_home_or_webroot(
            "cd /home/<user>/projects/app"
        ));

        let deps =
            parse_cargo_deps("[dependencies]\nfoo = { foo_path = \"x\", path = \"../bar\" }\n");
        assert_eq!(deps[0].path_val.as_deref(), Some("../bar"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_zing_lib_manifest_with_profiles_and_recipes() {
        let tmp = env::temp_dir().join(format!(
            "zing-lib-meta-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();
        fs::write(
            tmp.join("Cargo.toml"),
            "[package]\nname = \"demo-lib\"\nversion = \"0.4.1\"\n[features]\ndefault = [\"fast\"]\nfast = []\nsimd = []\n",
        )
        .unwrap();
        let meta_raw = r#"
name = "demo-lib"
tier = "public"
lang = "rust"
bindings = ["rust", "php"]
capabilities = [
    "fast-scan",
    "simd-probe",
]
synonyms = ["simd"]
docs_refs = ["HARDWARE_ACCELERATION_STANDARD.md"]
notes = "Fast demo lib"

[profiles]
lean = { features = ["fast"], notes = "Minimal fast path" }

[recipes]
rust = """
demo-lib = { version = "0.4", features = ["fast"] }
"""
"#;
        let (entry, extras) = parse_zing_lib_manifest(meta_raw, &tmp);
        assert_eq!(entry.version, "0.4.1");
        assert_eq!(entry.features, vec!["fast", "simd"]);
        assert_eq!(entry.capabilities, vec!["fast-scan", "simd-probe"]);
        assert_eq!(
            extras.profiles.get("lean").unwrap(),
            &vec!["fast".to_string()]
        );
        assert!(extras.recipes.get("rust").unwrap().contains("demo-lib"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn libs_ai_renderers_emit_header_tsv_omission_and_empty_receipts() {
        let a = LibEntry {
            name: "alpha".to_string(),
            tier: "public".to_string(),
            lang: "rust".to_string(),
            version: "0.2.0".to_string(),
            capabilities: vec!["codec".to_string(), "fast".to_string()],
            replaces: vec!["old-codec".to_string()],
            ..LibEntry::default()
        };
        let b = LibEntry {
            name: "beta".to_string(),
            tier: "private".to_string(),
            lang: "rust".to_string(),
            version: "0.1.0".to_string(),
            capabilities: vec!["vault".to_string()],
            ..LibEntry::default()
        };

        let list = render_list_ai(&[&a, &b], Some(1));
        let lines: Vec<&str> = list.lines().collect();
        assert_eq!(lines[0], "@zing cmd=libs sub=list total=2");
        assert_eq!(lines[1], "#libs[1/2]\tname\ttier\tlang\tver\tcapabilities");
        assert_eq!(lines[2], "alpha\tpublic\trust\t0.2.0\tcodec,fast");
        assert_eq!(
            lines[3],
            "> omitted=1 next=\"--top 2 | --tier public|private\""
        );

        let search = render_search_ai("codec", &[(2, &a)], None);
        assert!(search.starts_with("@zing cmd=libs sub=search query=codec hits=1\n"));
        assert!(
            search.contains("#libs[1/1]\tname\tscore\ttier\tlang\tver\tcapabilities\treplaces\n")
        );
        assert!(search.contains("alpha\t2\tpublic\trust\t0.2.0\tcodec,fast\told-codec"));

        let check_clean = render_check_ai("public", 1, &[], &[], false, None);
        assert_eq!(
            check_clean.trim(),
            "@zing cmd=libs sub=check repo=public manifests=1 errors=0 tips=0 status=pass"
        );

        let check_err = render_check_ai(
            "public",
            1,
            &["ERROR [hygiene]: bad\tpath".to_string()],
            &["TIP: use alpha".to_string()],
            true,
            Some(1),
        );
        assert!(check_err.contains("status=fail"));
        assert!(check_err.contains("#findings[1/2]\tsev\tmsg\n"));
        assert!(check_err.contains("error\tERROR [hygiene]: bad path"));
        assert!(check_err.contains("> omitted=1 next=\"--top 2\""));
    }
}
