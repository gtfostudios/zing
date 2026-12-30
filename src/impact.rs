//! Fast zero-dependency cross-repo blast-radius & shared-contract mapper (`zing impact`).
//!
//! Collapses multi-turn `rg` exploration loops across a workspace and optional sibling repositories
//! into a single categorized `file:L<line>` map (Definitions, Schemas, Callers, Tests, Specs).

use crate::ai;
use crate::map::{detect_lang, extract_symbols, find_block_end, Lang};
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;

const DEFAULT_MAX_HITS: usize = 40;
const DEFAULT_MAX_BYTES: usize = 3200;
const DEFAULT_SLICE_MAX_BYTES: usize = 4096;
const MAX_CALLER_HITS_PER_FILE: usize = 4;
const MAX_CONTEXT_LINES: usize = 5;
const MAX_SLICE_SYMBOL_LINES: usize = 60;
const FALLBACK_SLICE_CONTEXT: usize = 4;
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

    fn slug(self) -> &'static str {
        match self {
            ImpactBucket::Definitions => "def",
            ImpactBucket::Schemas => "schema",
            ImpactBucket::Callers => "caller",
            ImpactBucket::Tests => "test",
            ImpactBucket::Specs => "spec",
        }
    }
}

#[derive(Debug, Clone)]
struct ImpactHit {
    abs_path: PathBuf,
    display_path: String,
    line: usize,
    snippet: String,
    bucket: ImpactBucket,
}

pub fn run(args: &[String]) -> ExitCode {
    let (code, out) = run_captured(args);
    if code == ExitCode::from(2) {
        eprint!("{out}");
    } else {
        let stdout = io::stdout();
        let mut w = BufWriter::new(stdout.lock());
        let _ = w.write_all(out.as_bytes());
        let _ = w.flush();
    }
    code
}

pub(crate) fn run_captured(args: &[String]) -> (ExitCode, String) {
    let ai_early = ai::has_ai_flag(args);
    let err_out = |msg: &str, hint: Option<&str>| -> (ExitCode, String) {
        if ai_early {
            (
                ExitCode::from(2),
                format!("{}\n", ai::format_err("impact", msg, hint)),
            )
        } else {
            (ExitCode::from(2), format!("zing impact: {msg}\n"))
        }
    };

    let mut also_dirs: Vec<PathBuf> = Vec::new();
    let mut max_hits = DEFAULT_MAX_HITS;
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut explicit_max_bytes = false;
    let mut context_lines: usize = 0;
    let mut slice_mode = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--also" | "-a" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    also_dirs.push(PathBuf::from(p));
                } else {
                    return err_out("--also requires a directory path", None);
                }
            }
            "--max-hits" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_hits = n.clamp(5, 500);
                } else {
                    return err_out("--max-hits requires an integer", None);
                }
            }
            "--max-bytes" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = n.max(512);
                    explicit_max_bytes = true;
                } else {
                    return err_out("--max-bytes requires an integer", None);
                }
            }
            "--context" | "-C" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    context_lines = n.min(MAX_CONTEXT_LINES);
                } else {
                    return err_out("--context requires an integer", None);
                }
            }
            "--slice" => slice_mode = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => return err_out(msg, None),
                }
            }
            "-h" | "--help" => {
                return (
                    ExitCode::SUCCESS,
                    "Usage: zing impact [--also <dir>...] [-C|--context <0..5>] [--slice] [--max-hits <N>] [--max-bytes <N>] [--ai] [--top <N>] <symbol|route|table> [project_dir]\n".to_string(),
                );
            }
            other if other.starts_with('-') => {
                return err_out(
                    &format!("unknown option '{other}'"),
                    Some("run 'zing impact --help'"),
                );
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }

    if slice_mode && !explicit_max_bytes {
        max_bytes = DEFAULT_SLICE_MAX_BYTES;
    }

    let Some(query) = positional.first().map(|s| s.trim().to_string()) else {
        return err_out(
            "specify a <symbol|route|table> query",
            Some("zing impact --ai <symbol> [dir]"),
        );
    };
    if query.is_empty() {
        return err_out("query must not be empty", None);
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
        return err_out("no valid search directories found", None);
    }

    let multi_root = roots.len() > 1;
    let mut raw_hits: Vec<ImpactHit> = Vec::new();
    if multi_root {
        let per_root: Vec<Vec<ImpactHit>> = thread::scope(|s| {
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
    let unique_file_count = {
        let mut unique_files = std::collections::BTreeSet::new();
        for h in &raw_hits {
            unique_files.insert(h.display_path.as_str());
        }
        unique_files.len()
    };

    if as_ai {
        raw_hits.sort_by(|a, b| {
            a.bucket
                .cmp(&b.bucket)
                .then_with(|| a.display_path.cmp(&b.display_path))
                .then_with(|| a.line.cmp(&b.line))
        });
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total_hits);
        let mut out = String::with_capacity(128 + shown * 96);
        ai::write_header(
            &mut out,
            "impact",
            &[
                ("query", query),
                ("hits", total_hits.to_string()),
                ("files", unique_file_count.to_string()),
                ("roots", roots.len().to_string()),
            ],
        );
        if total_hits > 0 {
            ai::write_section(
                &mut out,
                "hits",
                shown,
                total_hits,
                None,
                &["bucket", "file", "line", "snippet"],
            );
            for h in raw_hits.iter().take(shown) {
                let line_s = h.line.to_string();
                ai::write_row(
                    &mut out,
                    &[
                        (h.bucket.slug(), 0),
                        (&h.display_path, ai::PATH_CAP),
                        (&line_s, 0),
                        (&h.snippet, ai::TEXT_CAP),
                    ],
                );
            }
            ai::write_omitted(
                &mut out,
                total_hits.saturating_sub(shown),
                &format!("--top {total_hits} | --also <dir>"),
            );
        }
        return (ExitCode::SUCCESS, out);
    }

    let mut full_out = format!(
        "[zing impact] '{}' -> {} hit(s) across {} file(s) ({} root{})\n",
        query,
        total_hits,
        unique_file_count,
        roots.len(),
        if roots.len() == 1 { "" } else { "s" }
    );

    if raw_hits.is_empty() {
        full_out.push_str(
            "  (no fixed-string hits; try 'rg -n' for regex patterns or broaden the query)\n",
        );
        return (ExitCode::SUCCESS, full_out);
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
        let mut selected: Vec<&ImpactHit> = Vec::new();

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
            if printed_hits + selected.len() >= max_hits {
                truncated = true;
                break;
            }
            selected.push(h);
        }

        if slice_mode || context_lines > 0 {
            // Preserve first-seen file order while merging overlapping symbol/context ranges per file
            let mut file_order: Vec<&str> = Vec::new();
            let mut by_file: BTreeMap<&str, (&PathBuf, Vec<usize>)> = BTreeMap::new();
            for h in &selected {
                if !by_file.contains_key(h.display_path.as_str()) {
                    file_order.push(h.display_path.as_str());
                }
                by_file
                    .entry(h.display_path.as_str())
                    .or_insert_with(|| (&h.abs_path, Vec::new()))
                    .1
                    .push(h.line);
            }
            for fp in file_order {
                let Some((abs_path, lines_hit)) = by_file.get(fp) else {
                    continue;
                };
                let Ok(content) = fs::read_to_string(abs_path) else {
                    continue;
                };
                let block = if slice_mode {
                    format_slice_block(fp, &content, detect_lang(abs_path), lines_hit)
                } else {
                    format_context_block(fp, &content, lines_hit, context_lines)
                };
                if out.len() + block.len() > max_bytes {
                    truncated = true;
                    break 'outer;
                }
                out.push_str(&block);
                printed_hits += lines_hit.len();
            }
        } else {
            for h in &selected {
                let line_str = format!("  {}:L{}  {}\n", h.display_path, h.line, h.snippet);
                if out.len() + line_str.len() > max_bytes {
                    truncated = true;
                    break 'outer;
                }
                out.push_str(&line_str);
                printed_hits += 1;
            }
        }

        if printed_hits >= max_hits && selected.len() < list.len() {
            truncated = true;
            break 'outer;
        }

        for (fp, extra) in suppressed_per_file {
            let note = format!("  {fp}: (+{extra} more caller line(s) in file)\n");
            if out.len() + note.len() <= max_bytes {
                out.push_str(&note);
            }
        }
    }

    full_out.push_str(&out);
    if truncated {
        full_out.push_str(&format!(
            "... [capped at {printed_hits}/{total_hits} hits ({max_bytes}B); narrow query or pass --max-bytes <N>]\n"
        ));
    }

    (ExitCode::SUCCESS, full_out)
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
    walk_fallback_parallel(root, query, root_label)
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
        let abs_path = root.join(file_part.trim_start_matches("./"));
        hits.push(ImpactHit {
            abs_path,
            display_path: disp,
            line: line_no,
            snippet: snip,
            bucket,
        });
    }
    Some(hits)
}

fn collect_candidate_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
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
            collect_candidate_files(root, &p, out);
        } else if p.is_file() && !name.ends_with(".min.js") && name != "output.css" {
            out.push(p);
        }
    }
}

/// Zero-allocation ASCII byte search with first+last-byte prefiltering (avoids full slice compares on misses).
fn contains_bytes(haystack: &[u8], needle: &[u8], case_sensitive: bool) -> bool {
    let nlen = needle.len();
    if nlen == 0 {
        return true;
    }
    if haystack.len() < nlen {
        return false;
    }
    let last_idx = nlen - 1;
    let limit = haystack.len() - nlen;
    if case_sensitive {
        let first = needle[0];
        let last = needle[last_idx];
        if nlen == 1 {
            return haystack.contains(&first);
        }
        for i in 0..=limit {
            if haystack[i] == first
                && haystack[i + last_idx] == last
                && haystack[i + 1..i + last_idx] == needle[1..last_idx]
            {
                return true;
            }
        }
        return false;
    }
    let first = needle[0].to_ascii_lowercase();
    let last = needle[last_idx].to_ascii_lowercase();
    if nlen == 1 {
        return haystack.iter().any(|b| b.to_ascii_lowercase() == first);
    }
    for i in 0..=limit {
        if haystack[i].to_ascii_lowercase() == first
            && haystack[i + last_idx].to_ascii_lowercase() == last
            && haystack[i + 1..i + last_idx].eq_ignore_ascii_case(&needle[1..last_idx])
        {
            return true;
        }
    }
    false
}

fn walk_fallback_parallel(root: &Path, query: &str, root_label: &str) -> Vec<ImpactHit> {
    let mut files = Vec::new();
    collect_candidate_files(root, root, &mut files);
    if files.is_empty() {
        return Vec::new();
    }

    let case_sensitive = query.bytes().any(|b| b.is_ascii_uppercase());
    let needle = query.as_bytes();
    let workers = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(files.len())
        .clamp(1, 8);

    if workers == 1 || files.len() < 16 {
        return scan_file_slice(root, &files, query, needle, case_sensitive, root_label);
    }

    let chunk_size = files.len().div_ceil(workers);
    let mut hits = Vec::new();
    let per_worker: Vec<Vec<ImpactHit>> = thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk_size)
            .map(|chunk| {
                s.spawn(move || {
                    scan_file_slice(root, chunk, query, needle, case_sensitive, root_label)
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for w_hits in per_worker {
        hits.extend(w_hits);
    }
    hits
}

fn scan_file_slice(
    root: &Path,
    files: &[PathBuf],
    query: &str,
    needle: &[u8],
    case_sensitive: bool,
    root_label: &str,
) -> Vec<ImpactHit> {
    let mut hits = Vec::new();
    let mut buf: Vec<u8> = Vec::with_capacity(16 * 1024);

    for p in files {
        let Ok(meta) = p.metadata() else {
            continue;
        };
        if meta.len() > 2_000_000 {
            continue;
        }
        let Ok(mut f) = File::open(p) else {
            continue;
        };
        buf.clear();
        if f.read_to_end(&mut buf).is_err() {
            continue;
        }
        // Fast whole-file skip before splitting into lines
        if !contains_bytes(&buf, needle, case_sensitive) {
            continue;
        }
        // Skip binary files containing NUL in first 512 bytes
        if buf.iter().take(512).any(|&b| b == 0) {
            continue;
        }
        let rel = p
            .strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/");
        let disp = format_display_path(&rel, root_label);
        for (idx, line_bytes) in buf.split(|&b| b == b'\n').enumerate() {
            if contains_bytes(line_bytes, needle, case_sensitive) {
                let line_str = String::from_utf8_lossy(line_bytes);
                let snip = compact_snippet(&line_str);
                let bucket = classify_hit(&disp, &snip, query);
                hits.push(ImpactHit {
                    abs_path: p.clone(),
                    display_path: disp.clone(),
                    line: idx + 1,
                    snippet: snip,
                    bucket,
                });
            }
        }
    }
    hits
}

fn merge_context_ranges(
    hit_lines: &[usize],
    ctx: usize,
    total_lines: usize,
) -> Vec<(usize, usize)> {
    if hit_lines.is_empty() || total_lines == 0 {
        return Vec::new();
    }
    let mut ranges: Vec<(usize, usize)> = hit_lines
        .iter()
        .map(|&ln| {
            let s = ln.saturating_sub(ctx).max(1);
            let e = ln.saturating_add(ctx).min(total_lines);
            (s, e.max(s))
        })
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (s, e) in ranges {
        if let Some(last) = merged.last_mut() {
            if s <= last.1.saturating_add(1) {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

/// Emits verbatim un-trimmed surrounding lines so edit_file targets match indentation directly.
fn format_context_block(
    display_path: &str,
    content: &str,
    hit_lines: &[usize],
    ctx: usize,
) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let merged = merge_context_ranges(hit_lines, ctx, lines.len());
    let mut out = String::new();
    for (start, end) in merged {
        out.push_str(&format!("  {display_path}:L{start}-L{end}\n"));
        for ln in start..=end {
            out.push_str(&format!("    {ln}: {}\n", lines[ln - 1]));
        }
    }
    out
}

/// Resolves hit lines to their enclosing symbol blocks (bounded at MAX_SLICE_SYMBOL_LINES so a
/// giant function falls back to tight hit-centered context with its signature header).
fn format_slice_block(
    display_path: &str,
    content: &str,
    lang: Lang,
    hit_lines: &[usize],
) -> String {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() || hit_lines.is_empty() {
        return String::new();
    }
    let total = lines.len();
    let syms = extract_symbols(content, lang, None);

    let mut raw_ranges: Vec<(usize, usize, Option<String>)> = Vec::with_capacity(hit_lines.len());
    for &ln in hit_lines {
        // Pick the tightest enclosing symbol covering `ln`.
        let mut enclosing: Option<(usize, usize, &str)> = None;
        for (sym_start, _indent, sig) in &syms {
            if *sym_start > ln {
                break;
            }
            let sym_end = find_block_end(content, lang, *sym_start).min(total);
            if sym_end >= ln {
                enclosing = Some((*sym_start, sym_end, sig.as_str()));
            }
        }
        if let Some((s, e, sig)) = enclosing {
            if e.saturating_sub(s) < MAX_SLICE_SYMBOL_LINES {
                raw_ranges.push((s, e, Some(sig.to_string())));
            } else {
                let ws = ln.saturating_sub(FALLBACK_SLICE_CONTEXT).max(1);
                let we = ln.saturating_add(FALLBACK_SLICE_CONTEXT).min(total).max(ws);
                raw_ranges.push((ws, we, Some(format!("in: {sig}"))));
            }
        } else {
            let ws = ln.saturating_sub(FALLBACK_SLICE_CONTEXT).max(1);
            let we = ln.saturating_add(FALLBACK_SLICE_CONTEXT).min(total).max(ws);
            raw_ranges.push((ws, we, None));
        }
    }

    raw_ranges.sort_by_key(|&(s, e, _)| (s, e));
    let mut merged: Vec<(usize, usize, Option<String>)> = Vec::with_capacity(raw_ranges.len());
    for (s, e, label) in raw_ranges {
        if let Some(last) = merged.last_mut() {
            if s <= last.1.saturating_add(1) {
                last.1 = last.1.max(e);
                if last.2.is_none() {
                    last.2 = label;
                }
                continue;
            }
        }
        merged.push((s, e, label));
    }

    let mut out = String::new();
    for (start, end, label) in merged {
        if let Some(sig) = label {
            out.push_str(&format!("  {display_path}:L{start}-L{end}  ({sig})\n"));
        } else {
            out.push_str(&format!("  {display_path}:L{start}-L{end}\n"));
        }
        for ln in start..=end {
            out.push_str(&format!("    {ln}: {}\n", lines[ln - 1]));
        }
    }
    out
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

        let hits = walk_fallback_parallel(&tmp, "verify_token", "");
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.bucket == ImpactBucket::Definitions));
        assert!(hits.iter().any(|h| h.bucket == ImpactBucket::Specs));
    }

    #[test]
    fn context_block_preserves_indentation_and_merges_overlaps() {
        let src = "fn demo() {\n    let a = 1;\n    let b = a + 2;\n    let c = b + 3;\n    let d = c + 4;\n    let e = d + 5;\n}\n";
        let block = format_context_block("src/demo.rs", src, &[2, 4], 1);
        assert!(block.contains("  src/demo.rs:L1-L5\n"));
        assert!(block.contains("    2:     let a = 1;\n"));
        assert!(block.contains("    4:     let c = b + 3;\n"));
        assert!(!block.contains("    6:"));
    }

    #[test]
    fn contains_bytes_handles_edge_cases() {
        assert!(contains_bytes(b"abc", b"", true));
        assert!(!contains_bytes(b"a", b"ab", true));
        assert!(contains_bytes(b"xyz", b"z", true));
        assert!(contains_bytes(b"xyz", b"X", false));
        assert!(!contains_bytes(b"xyz", b"X", true));
        assert!(contains_bytes(b"ab", b"ab", true));
        assert!(contains_bytes(b"prefix_Token_end", b"token_end", false));
        assert!(!contains_bytes(b"prefix_Token_end", b"token_end", true));
        assert!(!contains_bytes(b"abcb", b"abce", true));
    }

    #[test]
    fn slice_block_extracts_enclosing_function_and_deduplicates_hits() {
        let src = "\
pub fn helper(a: i32) -> i32 {
    let x = a + 1;
    let y = x + a;
    y
}

pub fn other() -> i32 {
    0
}
";
        let block = format_slice_block("src/lib.rs", src, Lang::Rust, &[2, 3]);
        assert_eq!(block.matches("src/lib.rs:L1-L5").count(), 1);
        assert!(block.contains("(pub fn helper(a: i32) -> i32)"));
        assert!(block.contains("    3:     let y = x + a;"));
        assert!(!block.contains("other"));
    }

    #[test]
    fn slice_block_falls_back_to_window_on_giant_function() {
        let mut src = String::from("pub fn huge() {\n");
        for i in 1..=80 {
            src.push_str(&format!("    let v{i} = {i};\n"));
        }
        src.push_str("}\n");
        let block = format_slice_block("src/huge.rs", &src, Lang::Rust, &[45]);
        assert!(block.contains("src/huge.rs:L41-L49"));
        assert!(block.contains("(in: pub fn huge())"));
        assert!(!block.contains("let v1 = 1;"));
    }

    #[test]
    fn impact_ai_emits_bucketed_tsv_omission_and_empty_receipts() {
        let tmp = std::env::temp_dir().join("zing-impact-ai-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("src")).unwrap();
        fs::write(
            tmp.join("src/lib.rs"),
            "pub fn target_fn() {}\nfn caller_one() { target_fn(); }\nfn caller_two() { target_fn(); }\n",
        )
        .unwrap();

        let (code, out) = run_captured(&[
            "--ai".to_string(),
            "--top".to_string(),
            "2".to_string(),
            "target_fn".to_string(),
            tmp.display().to_string(),
        ]);
        assert_eq!(code, ExitCode::SUCCESS);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(
            lines[0],
            "@zing cmd=impact query=target_fn hits=3 files=1 roots=1"
        );
        assert_eq!(lines[1], "#hits[2/3]\tbucket\tfile\tline\tsnippet");
        assert!(lines[2].starts_with("def\t"));
        assert_eq!(lines[2].split('\t').count(), 4);
        assert_eq!(lines[4], "> omitted=1 next=\"--top 3 | --also <dir>\"");

        // 0 hits emits affirmative 1-line receipt
        let (code_zero, out_zero) = run_captured(&[
            "--ai".to_string(),
            "nonexistent_symbol_xyz".to_string(),
            tmp.display().to_string(),
        ]);
        assert_eq!(code_zero, ExitCode::SUCCESS);
        assert_eq!(
            out_zero.trim(),
            "@zing cmd=impact query=nonexistent_symbol_xyz hits=0 files=0 roots=1"
        );

        // Missing query in --ai mode emits !err zing:
        let (code_err, out_err) = run_captured(&["--ai".to_string()]);
        assert_eq!(code_err, ExitCode::from(2));
        assert!(out_err.starts_with("!err zing: impact: "));

        let _ = fs::remove_dir_all(&tmp);
    }
}
