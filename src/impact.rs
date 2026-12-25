//! Fast zero-dependency cross-repo blast-radius & shared-contract mapper (`zing impact`).
//!
//! Collapses multi-turn `rg` exploration loops across a workspace and optional sibling repositories
//! into a single categorized `file:L<line>` map (Definitions, Schemas, Callers, Tests, Specs).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const DEFAULT_MAX_HITS: usize = 60;
const DEFAULT_MAX_BYTES: usize = 6144;
const MAX_CALLER_HITS_PER_FILE: usize = 4;
const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "build",
    ".gradle",
    ".dart_tool",
    ".idea",
    "vendor",
    "__pycache__",
    ".ruff_cache",
];

const ROOT_SKIP_DIRS: &[&str] = &["private", "storage", "tmp", "reports"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ImpactBucket {
    Definitions,
    Schemas,
    Callers,
    Tests,
    Specs,
}

impl ImpactBucket {
    fn label(self) -> &'static str {
        match self {
            ImpactBucket::Definitions => "DEFINITIONS & ROUTES",
            ImpactBucket::Schemas => "SCHEMAS & MIGRATIONS",
            ImpactBucket::Callers => "CALLERS & REFERENCES",
            ImpactBucket::Tests => "TESTS",
            ImpactBucket::Specs => "SPECS & SKILLS",
        }
    }
}

#[derive(Debug, Clone)]
struct ImpactHit {
    display_path: String,
    line: usize,
    snippet: String,
    bucket: ImpactBucket,
}

pub fn run(args: &[String]) -> ExitCode {
    let mut also_dirs: Vec<PathBuf> = Vec::new();
    let mut max_hits = DEFAULT_MAX_HITS;
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--also" | "-a" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    also_dirs.push(PathBuf::from(p));
                } else {
                    eprintln!("zing impact: --also requires a directory path");
                    return ExitCode::from(2);
                }
            }
            "--max-hits" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_hits = n.clamp(5, 500);
                } else {
                    eprintln!("zing impact: --max-hits requires an integer");
                    return ExitCode::from(2);
                }
            }
            "--max-bytes" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = n.max(512);
                } else {
                    eprintln!("zing impact: --max-bytes requires an integer");
                    return ExitCode::from(2);
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing impact [--also <dir>...] [--max-hits <N>] [--max-bytes <N>] <symbol|route|table> [project_dir]"
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("zing impact: unknown option '{other}'");
                return ExitCode::from(2);
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }

    let Some(query) = positional.first().map(|s| s.trim().to_string()) else {
        eprintln!("zing impact: specify a <symbol|route|table> query");
        return ExitCode::from(2);
    };
    if query.is_empty() {
        eprintln!("zing impact: query must not be empty");
        return ExitCode::from(2);
    }

    let primary_dir = positional
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    // Optional colon-separated sibling repos via ZING_IMPACT_REPOS
    if let Ok(extra_env) = env::var("ZING_IMPACT_REPOS") {
        for raw in extra_env
            .split(':')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            also_dirs.push(PathBuf::from(raw));
        }
    }

    let mut roots: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    for candidate in std::iter::once(primary_dir).chain(also_dirs) {
        if !candidate.exists() {
            continue;
        }
        let canon = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon.clone());
            roots.push(canon);
        }
    }

    if roots.is_empty() {
        eprintln!("zing impact: no valid search directories found");
        return ExitCode::from(2);
    }

    let multi_root = roots.len() > 1;
    let mut raw_hits: Vec<ImpactHit> = Vec::new();
    if multi_root {
        let per_root: Vec<Vec<ImpactHit>> = std::thread::scope(|s| {
            let handles: Vec<_> = roots
                .iter()
                .map(|root| {
                    let q = query.as_str();
                    s.spawn(move || {
                        let prefix = root
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        search_root(root, q, &prefix)
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for found in per_root {
            raw_hits.extend(found);
        }
    } else if let Some(root) = roots.first() {
        raw_hits.extend(search_root(root, &query, ""));
    }

    let total_hits = raw_hits.len();
    let mut unique_files = std::collections::BTreeSet::new();
    for h in &raw_hits {
        unique_files.insert(h.display_path.as_str());
    }

    println!(
        "[zing impact] '{}' -> {} hit(s) across {} file(s) ({} root{})",
        query,
        total_hits,
        unique_files.len(),
        roots.len(),
        if roots.len() == 1 { "" } else { "s" }
    );

    if raw_hits.is_empty() {
        return ExitCode::SUCCESS;
    }

    let mut grouped: BTreeMap<ImpactBucket, Vec<&ImpactHit>> = BTreeMap::new();
    for h in &raw_hits {
        grouped.entry(h.bucket).or_default().push(h);
    }

    let mut out = String::new();
    let mut printed_hits = 0usize;
    let mut truncated = false;

    'outer: for (bucket, list) in &grouped {
        let hdr = format!("\n[{}] ({})\n", bucket.label(), list.len());
        if out.len() + hdr.len() > max_bytes {
            truncated = true;
            break;
        }
        out.push_str(&hdr);

        let mut per_file_counts: BTreeMap<&str, usize> = BTreeMap::new();
        let mut suppressed_per_file: BTreeMap<&str, usize> = BTreeMap::new();

        for h in list {
            if *bucket == ImpactBucket::Callers {
                let c = per_file_counts.entry(h.display_path.as_str()).or_insert(0);
                if *c >= MAX_CALLER_HITS_PER_FILE {
                    *suppressed_per_file
                        .entry(h.display_path.as_str())
                        .or_insert(0) += 1;
                    continue;
                }
                *c += 1;
            }
            if printed_hits >= max_hits {
                truncated = true;
                break 'outer;
            }
            let line_str = format!("  {}:L{}  {}\n", h.display_path, h.line, h.snippet);
            if out.len() + line_str.len() > max_bytes {
                truncated = true;
                break 'outer;
            }
            out.push_str(&line_str);
            printed_hits += 1;
        }

        for (fp, extra) in suppressed_per_file {
            let note = format!("  {fp}: (+{extra} more caller line(s) in file)\n");
            if out.len() + note.len() <= max_bytes {
                out.push_str(&note);
            }
        }
    }

    print!("{out}");
    if truncated {
        println!(
            "... [capped at {printed_hits}/{total_hits} hits; narrow query or pass --max-hits <N>]"
        );
    }

    ExitCode::SUCCESS
}

fn classify_hit(rel_path: &str, snippet: &str, query: &str) -> ImpactBucket {
    let plow = rel_path.to_ascii_lowercase();
    let slow = snippet.to_ascii_lowercase();
    let qlow = query.to_ascii_lowercase();

    // 1. Specs, docs & skills
    if plow.ends_with(".md")
        || plow.contains("/docs/")
        || plow.starts_with("docs/")
        || plow.ends_with(".txt")
    {
        return ImpactBucket::Specs;
    }

    // 2. Tests
    if plow.contains("/tests/")
        || plow.starts_with("tests/")
        || plow.contains("/test/")
        || plow.ends_with("_test.rs")
        || plow.ends_with("_test.go")
        || plow.ends_with("_test.py")
        || plow.starts_with("test_")
        || plow.contains(".test.")
        || plow.contains(".spec.")
        || plow.ends_with("test.kt")
        || plow.ends_with("test.php")
    {
        return ImpactBucket::Tests;
    }

    // 3. Migrations & JSON/SQL schemas
    if plow.ends_with(".sql")
        || plow.ends_with(".schema.json")
        || plow.contains("migration")
        || plow.contains("/schemas/")
        || slow.contains("create table")
        || slow.contains("alter table")
        || slow.contains("create index")
    {
        return ImpactBucket::Schemas;
    }

    // 4. Definitions & route declarations
    let is_def = slow.contains(&format!("fn {qlow}"))
        || slow.contains(&format!("function {qlow}"))
        || slow.contains(&format!("class {qlow}"))
        || slow.contains(&format!("struct {qlow}"))
        || slow.contains(&format!("enum {qlow}"))
        || slow.contains(&format!("trait {qlow}"))
        || slow.contains(&format!("interface {qlow}"))
        || slow.contains(&format!("type {qlow}"))
        || slow.contains(&format!("const {qlow}"))
        || slow.contains(&format!("def {qlow}"))
        || ((slow.contains("->get(")
            || slow.contains("->post(")
            || slow.contains("->put(")
            || slow.contains("->delete(")
            || slow.contains("router->")
            || slow.contains(".route(")
            || slow.contains("url ==")
            || slow.contains("@get(")
            || slow.contains("@post("))
            && slow.contains(&qlow));

    if is_def {
        return ImpactBucket::Definitions;
    }

    ImpactBucket::Callers
}

fn compact_snippet(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= 130 {
        trimmed.to_string()
    } else {
        let mut s: String = trimmed.chars().take(129).collect();
        s.push('…');
        s
    }
}

fn search_root(root: &Path, query: &str, root_label: &str) -> Vec<ImpactHit> {
    if let Some(hits) = try_rg_search(root, query, root_label) {
        return hits;
    }
    let mut hits = Vec::new();
    walk_fallback(root, root, query, root_label, &mut hits);
    hits
}

fn format_display_path(rel: &str, root_label: &str) -> String {
    let clean = rel.trim_start_matches("./");
    if root_label.is_empty() {
        clean.to_string()
    } else {
        format!("{root_label}/{clean}")
    }
}

fn try_rg_search(root: &Path, query: &str, root_label: &str) -> Option<Vec<ImpactHit>> {
    let out = Command::new("rg")
        .current_dir(root)
        .args([
            "--no-messages",
            "--line-number",
            "--no-heading",
            "--color=never",
            "--smart-case",
            "--fixed-strings",
            "--max-filesize=2M",
            "--glob=!.git/**",
            "--glob=!target/**",
            "--glob=!node_modules/**",
            "--glob=!vendor/**",
            "--glob=!build/**",
            "--glob=!/private/**",
            "--glob=!/public/uploads/**",
            "--glob=!/public/assets/uploads/**",
            "--glob=!/storage/**",
            "--glob=!/tmp/**",
            "--glob=!/reports/**",
            "--glob=!*.min.js",
            "--glob=!output.css",
            "--",
            query,
            ".",
        ])
        .output()
        .ok()?;

    // rg exits 0 on matches, 1 on zero matches, and 2 on partial I/O errors (e.g. an unreadable
    // file like root-owned scripts) even when every readable source file was searched cleanly.
    // Only fall back to walk_fallback if rg failed with a fatal CLI/path error and empty stdout.
    if out.status.code() == Some(2) && out.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stderr.contains("unrecognized")
            || stderr.contains("unexpected argument")
            || stderr.contains("invalid")
        {
            return None;
        }
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut hits = Vec::new();
    for line in stdout.lines() {
        // Format: ./path/to/file:123:snippet
        let Some((file_part, rest)) = line.split_once(':') else {
            continue;
        };
        let Some((line_part, text_part)) = rest.split_once(':') else {
            continue;
        };
        let Ok(line_no) = line_part.parse::<usize>() else {
            continue;
        };
        let disp = format_display_path(file_part, root_label);
        let snip = compact_snippet(text_part);
        let bucket = classify_hit(&disp, &snip, query);
        hits.push(ImpactHit {
            display_path: disp,
            line: line_no,
            snippet: snip,
            bucket,
        });
    }
    Some(hits)
}

fn walk_fallback(
    root: &Path,
    dir: &Path,
    query: &str,
    root_label: &str,
    hits: &mut Vec<ImpactHit>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let case_sensitive = query.chars().any(|c| c.is_ascii_uppercase());
    let q_lower = query.to_ascii_lowercase();

    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if p.is_dir() {
            if SKIP_DIRS.contains(&name)
                || (dir == root && ROOT_SKIP_DIRS.contains(&name))
                || (name == "uploads" && dir.file_name().and_then(|s| s.to_str()) == Some("public"))
            {
                continue;
            }
            walk_fallback(root, &p, query, root_label, hits);
        } else if p.is_file() {
            if name.ends_with(".min.js") || name == "output.css" {
                continue;
            }
            let Ok(meta) = p.metadata() else {
                continue;
            };
            if meta.len() > 2_000_000 {
                continue;
            }
            let Ok(content) = fs::read_to_string(&p) else {
                continue;
            };
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let disp = format_display_path(&rel, root_label);
            for (idx, ln) in content.lines().enumerate() {
                let matched = if case_sensitive {
                    ln.contains(query)
                } else {
                    ln.to_ascii_lowercase().contains(&q_lower)
                };
                if matched {
                    let snip = compact_snippet(ln);
                    let bucket = classify_hit(&disp, &snip, query);
                    hits.push(ImpactHit {
                        display_path: disp.clone(),
                        line: idx + 1,
                        snippet: snip,
                        bucket,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_definitions_schemas_callers_tests_and_specs() {
        assert_eq!(
            classify_hit(
                "src/sysadmin_scheduler.rs",
                "pub fn run_agy_headless(req: AgyRunRequest)",
                "run_agy_headless"
            ),
            ImpactBucket::Definitions
        );
        assert_eq!(
            classify_hit(
                "src/gateway.rs",
                "if url == \"/v1/agy/run\" {",
                "/v1/agy/run"
            ),
            ImpactBucket::Definitions
        );
        assert_eq!(
            classify_hit(
                "config/schemas/fleet_ai_advisory.schema.json",
                "\"should_test\": { \"type\": \"boolean\" }",
                "should_test"
            ),
            ImpactBucket::Schemas
        );
        assert_eq!(
            classify_hit(
                "app/Services/OrderSyncService.php",
                "$ch = curl_init(GatewayClient::GATEWAY_BASE . '/v1/jobs/run');",
                "/v1/jobs/run"
            ),
            ImpactBucket::Callers
        );
        assert_eq!(
            classify_hit(
                "tests/scheduler_test.rs",
                "let r = run_worker_headless(req);",
                "run_worker_headless"
            ),
            ImpactBucket::Tests
        );
        assert_eq!(
            classify_hit(
                ".agents/skills/job-scheduler/SKILL.md",
                "- POST /v1/jobs/run",
                "/v1/jobs/run"
            ),
            ImpactBucket::Specs
        );
    }

    #[test]
    fn pure_rust_fallback_finds_matches() {
        let tmp = env::temp_dir().join("zing-impact-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("src")).unwrap();
        fs::create_dir_all(tmp.join("docs")).unwrap();
        fs::write(
            tmp.join("src/lib.rs"),
            "pub fn verify_token(tok: &str) -> bool {\n    !tok.is_empty()\n}\n",
        )
        .unwrap();
        fs::write(tmp.join("docs/spec.md"), "Calls `verify_token`.\n").unwrap();

        let mut hits = Vec::new();
        walk_fallback(&tmp, &tmp, "verify_token", "", &mut hits);
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.bucket == ImpactBucket::Definitions));
        assert!(hits.iter().any(|h| h.bucket == ImpactBucket::Specs));
    }
}
