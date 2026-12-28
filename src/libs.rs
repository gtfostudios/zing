//! Zero-dependency local library registry and anti-leak checker (`zing libs`).
//!
//! Reads `<user_config_dir>/libs.toml` containing `[[lib]]` entries with `tier = "public"|"private"`.
//! Blocks `tier = "private"` dependencies inside public repositories (`--public` or `.zing.toml`
//! `public = true`) and emits `TIP:` nudges when manifests use crates listed under `replaces`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::config::{
    expand_tilde, load_project_config, parse_toml_string, parse_toml_string_array,
    strip_inline_comment, user_config_dir,
};

#[derive(Debug, Default, Clone)]
pub struct LibEntry {
    pub name: String,
    pub tier: String,
    pub lang: String,
    pub path: Option<PathBuf>,
    pub features: Vec<String>,
    pub capabilities: Vec<String>,
    pub replaces: Vec<String>,
    pub notes: String,
}

pub fn run(args: &[String]) -> ExitCode {
    let mut config_override: Option<PathBuf> = None;
    let mut forwarded = Vec::with_capacity(args.len());

    let mut i = 0;
    while i < args.len() {
        if args[i] == "--config" {
            let Some(p) = args.get(i + 1) else {
                eprintln!("zing libs: --config requires a file path");
                return ExitCode::from(2);
            };
            config_override = Some(expand_tilde(p));
            i += 2;
        } else {
            forwarded.push(args[i].clone());
            i += 1;
        }
    }

    if forwarded.is_empty() || matches!(forwarded[0].as_str(), "-h" | "--help" | "help") {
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
        "list" => cmd_list(&libs, &forwarded[1..]),
        "search" => cmd_search(&libs, &forwarded[1..]),
        "check" => cmd_check(&libs, &forwarded[1..]),
        other => {
            eprintln!("zing libs: unknown subcommand '{other}'");
            print_usage();
            ExitCode::from(2)
        }
    }
}

fn print_usage() {
    eprintln!(
        "\
USAGE:
  zing libs [--config <libs.toml>] <subcommand> [args...]

SUBCOMMANDS:
  list [--tier public|private] [--lang <l>]   List registered reusable libraries
  search <query...>                           Search capabilities, features, and replacements
  check [--public] [--strict] [project_dir]   Block private deps in public repos & nudge replacements"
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
        match k.trim() {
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
            "path" => {
                if let Some(s) = parse_toml_string(val).filter(|s| !s.is_empty()) {
                    entry.path = Some(expand_tilde(&s));
                }
            }
            "features" => entry.features = parse_toml_string_array(val),
            "capabilities" => entry.capabilities = parse_toml_string_array(val),
            "replaces" => entry.replaces = parse_toml_string_array(val),
            "notes" => {
                if let Some(s) = parse_toml_string(val) {
                    entry.notes = s;
                }
            }
            _ => {}
        }
    }
    if let Some(e) = cur {
        if !e.name.is_empty() {
            entries.push(e);
        }
    }
    entries
}

fn cmd_list(libs: &[LibEntry], args: &[String]) -> ExitCode {
    let mut tier_filter: Option<String> = None;
    let mut lang_filter: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tier" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("zing libs list: --tier requires public or private");
                    return ExitCode::from(2);
                };
                tier_filter = Some(v.to_ascii_lowercase());
                i += 2;
            }
            "--lang" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("zing libs list: --lang requires a language name");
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
                && lang_filter
                    .as_deref()
                    .is_none_or(|lg| l.lang.eq_ignore_ascii_case(lg))
        })
        .collect();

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
        println!(
            "{:<18} [{:<7}] {:<7} {}",
            lib.name, lib.tier, lib.lang, caps
        );
    }
    ExitCode::SUCCESS
}

fn cmd_search(libs: &[LibEntry], args: &[String]) -> ExitCode {
    if args.is_empty() {
        eprintln!("usage: zing libs search <query...>");
        return ExitCode::from(2);
    }
    let terms: Vec<String> = args.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut hits = Vec::new();
    for lib in libs {
        let hay = format!(
            "{} {} {} {} {} {} {}",
            lib.name,
            lib.tier,
            lib.lang,
            lib.features.join(" "),
            lib.capabilities.join(" "),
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
    if hits.is_empty() {
        println!("0 matching libraries");
        return ExitCode::SUCCESS;
    }
    for (_score, lib) in hits {
        println!("{} [{}] ({})", lib.name, lib.tier, lib.lang);
        if let Some(ref p) = lib.path {
            println!("  path:         {}", p.display());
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
        if !lib.notes.is_empty() {
            println!("  notes:        {}", lib.notes);
        }
    }
    ExitCode::SUCCESS
}

struct DepUse {
    name: String,
    path_val: Option<String>,
    is_dev: bool,
}

fn cmd_check(libs: &[LibEntry], args: &[String]) -> ExitCode {
    let mut force_public = false;
    let mut strict = false;
    let mut project_dir = PathBuf::from(".");

    for arg in args {
        match arg.as_str() {
            "--public" => force_public = true,
            "--strict" => strict = true,
            other => project_dir = PathBuf::from(other),
        }
    }

    let zcfg = load_project_config(&project_dir);
    let is_public = force_public || zcfg.public;

    let mut manifests = Vec::new();
    collect_cargo_manifests(&project_dir, 0, &mut manifests);
    manifests.sort();

    let (errors, tips) = evaluate_manifests(&manifests, &project_dir, libs, is_public);
    for msg in &errors {
        eprintln!("{msg}");
    }
    for msg in &tips {
        println!("{msg}");
    }

    let repo_kind = if is_public { "public" } else { "private" };
    println!(
        "libs check ({repo_kind}): {} manifest(s), {} error(s), {} tip(s)",
        manifests.len(),
        errors.len(),
        tips.len()
    );

    if !errors.is_empty() || (strict && !tips.is_empty()) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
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
                // Never recommend a library to itself (e.g. crypto/archive crate internals).
                if pkg_norm
                    .as_deref()
                    .is_some_and(|p| p == normalize_crate_name(&lib.name))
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
            ".git" | "target" | "node_modules" | "dist" | "build"
        ) {
            continue;
        }
        collect_cargo_manifests(&p, depth + 1, out);
    }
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
path = "~/libs/alpha-sec"
features = ["ct", "hash"]
capabilities = ["constant-time compare", "blake3"]
replaces = ["sha2", "md-5"]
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

        // Private repos allow private libraries cleanly while keeping replacement tips.
        let (priv_errs, priv_tips) = evaluate_manifests(&[manifest], &tmp, &libs, false);
        assert!(priv_errs.is_empty());
        assert_eq!(priv_tips.len(), 1);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn skips_self_and_dev_dep_tips_while_catching_dev_and_alias_leaks() {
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

        // (b) dev-dependencies skip replacement tips but still fail public-leak checks.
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

        // (c) Cargo package rename alias without path still triggers public-leak.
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

        // Ensure helper parses alias and ignores substring key false positives.
        let deps =
            parse_cargo_deps("[dependencies]\nfoo = { foo_path = \"x\", path = \"../bar\" }\n");
        assert_eq!(deps[0].path_val.as_deref(), Some("../bar"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
