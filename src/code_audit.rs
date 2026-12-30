// Deterministic, token-lean best-practice & anti-slop codebase compliance auditor (`zing code-audit`).
// Maps detected workspace stacks (15 stack skills) to comment/string/test-aware structural checks,
// optional `ast-grep` project rules, `--diff` git hunk scoping, and `.agents/audit-baseline.json` ratcheting.

use crate::ai;
use crate::env_audit::{detect_workspace_stacks, is_runner_scaffolding_rel_path, SKIP_DIRS};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::thread;
use std::time::{Instant, UNIX_EPOCH};

const DEFAULT_EXAMPLES_PER_RULE: usize = 3;
const MAX_FILE_BYTES: u64 = 1_500_000;
const AUDIT_CACHE_SCHEMA_VER: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Severity {
    Error,
    Warn,
}

impl Severity {
    fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warn => "warn",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Severity::Error => "ERROR",
            Severity::Warn => "WARN",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Finding {
    pub rule_id: Cow<'static, str>,
    pub severity: Severity,
    pub skill: Cow<'static, str>,
    pub summary: Cow<'static, str>,
    pub rel_path: String,
    pub line: usize,
    pub snippet: String,
}

impl Finding {
    fn fingerprint(&self) -> String {
        let norm: String = self
            .snippet
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let capped: String = norm.chars().take(120).collect();
        format!("{}|{}|{}", self.rule_id, self.rel_path, capped)
    }
}

#[derive(Clone, Copy)]
enum CommentStyle {
    CStyle,
    Hash,
    Sql,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut target_dir: Option<PathBuf> = None;
    let mut diff_only = false;
    let mut strict = false;
    let mut show_all = false;
    let mut as_json = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut errors_only = false;
    let mut write_baseline = false;
    let mut no_baseline = false;
    let mut no_cache = env::var("ZING_NO_CACHE")
        .map(|v| matches!(v.as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);
    let mut include_scaffolding = false;
    let mut baseline_override: Option<PathBuf> = None;
    let mut stack_filter: BTreeSet<String> = BTreeSet::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--diff" => diff_only = true,
            "--strict" => strict = true,
            "--all" => show_all = true,
            "--json" => as_json = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("code-audit", msg, None);
                        } else {
                            eprintln!("zing code-audit: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "--write-baseline" => write_baseline = true,
            "--no-baseline" => no_baseline = true,
            "--no-cache" => no_cache = true,
            "--include-scaffolding" => include_scaffolding = true,
            "--baseline" => {
                i += 1;
                let Some(p) = args.get(i) else {
                    if ai_early {
                        ai::eprint_err("code-audit", "--baseline requires a file path", None);
                    } else {
                        eprintln!("zing code-audit: --baseline requires a file path");
                    }
                    return ExitCode::from(2);
                };
                baseline_override = Some(PathBuf::from(p));
            }
            "--stack" => {
                i += 1;
                let Some(raw) = args.get(i) else {
                    if ai_early {
                        ai::eprint_err(
                            "code-audit",
                            "--stack requires comma-separated stack names",
                            None,
                        );
                    } else {
                        eprintln!("zing code-audit: --stack requires comma-separated stack names");
                    }
                    return ExitCode::from(2);
                };
                for part in raw.split(',') {
                    let s = part.trim();
                    if !s.is_empty() {
                        stack_filter.insert(s.to_string());
                    }
                }
            }
            "--severity" => {
                i += 1;
                match args.get(i).map(|s| s.as_str()) {
                    Some("error") => errors_only = true,
                    Some("warn") => errors_only = false,
                    _ => {
                        if ai_early {
                            ai::eprint_err(
                                "code-audit",
                                "--severity expects 'warn' or 'error'",
                                None,
                            );
                        } else {
                            eprintln!("zing code-audit: --severity expects 'warn' or 'error'");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing code-audit [--diff] [--stack <s1,s2>] [--severity warn|error] [--strict] [--all] [--json | --ai] [--top <N>] [--baseline <file>] [--write-baseline] [--no-baseline] [--no-cache] [--include-scaffolding] [project_dir]"
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                if ai_early {
                    ai::eprint_err(
                        "code-audit",
                        &format!("unknown flag '{other}'"),
                        Some("run 'zing code-audit --help'"),
                    );
                } else {
                    eprintln!("zing code-audit: unknown flag '{other}'");
                }
                return ExitCode::from(2);
            }
            other => target_dir = Some(PathBuf::from(other)),
        }
        i += 1;
    }

    let root = target_dir
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    if !root.is_dir() {
        if ai_early {
            ai::eprint_err(
                "code-audit",
                &format!("'{}' is not a directory", root.display()),
                None,
            );
        } else {
            eprintln!("zing code-audit: '{}' is not a directory", root.display());
        }
        return ExitCode::from(2);
    }

    let t0 = Instant::now();

    // 1. Detect active primary stacks and (in --diff mode) collect git diff ranges concurrently.
    let ((mut active_stacks, scaffolding), diff_map) = if diff_only {
        thread::scope(|s| {
            let root_ref = &root;
            let stacks_h = s.spawn(move || detect_workspace_stacks(root_ref));
            let diff_h = s.spawn(move || collect_git_diff_ranges(root_ref));
            let stacks = stacks_h
                .join()
                .unwrap_or_else(|_| (BTreeSet::new(), BTreeSet::new()));
            let diff = diff_h.join().ok().flatten();
            (stacks, diff)
        })
    } else {
        (detect_workspace_stacks(&root), None)
    };
    if include_scaffolding {
        for sc in &scaffolding {
            active_stacks.insert(sc.clone());
        }
    }
    if !stack_filter.is_empty() {
        active_stacks.retain(|s| stack_filter.contains(s));
    }
    let is_flutter = active_stacks.contains("flutter-dart") || root.join("pubspec.yaml").is_file();

    // 2. Enumerate candidate files (git diff hunks in --diff mode, else rg --files / std walk)
    let files = collect_candidate_files(&root, is_flutter, include_scaffolding, diff_map.as_ref());

    // 3. Load mtime+size+binary-fingerprint per-file cache and scan only dirty/uncached files.
    let canon_root = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    let cache_ctx = if no_cache {
        None
    } else {
        AuditCache::load(&canon_root, &active_stacks, include_scaffolding)
    };

    let mut all_findings: Vec<Finding> = Vec::new();
    let mut to_scan: Vec<(String, FileStamp)> = Vec::new();
    let mut fresh_entries: BTreeMap<String, CachedFileEntry> = BTreeMap::new();
    let mut cache_dirty = false;

    for rel in &files {
        let full = root.join(rel);
        let Some(stamp) = file_stamp(&full) else {
            continue;
        };
        if let Some(ref cache) = cache_ctx {
            if let Some(entry) = cache.entries.get(rel) {
                if entry.stamp == stamp {
                    let ranges = diff_map
                        .as_ref()
                        .and_then(|m| m.get(rel).and_then(|opt| opt.as_deref()));
                    for f in &entry.findings {
                        if line_in_ranges(f.line, ranges) {
                            all_findings.push(f.clone());
                        }
                    }
                    if diff_map.is_none() {
                        fresh_entries.insert(rel.clone(), entry.clone());
                    }
                    continue;
                }
            }
        }
        cache_dirty = true;
        to_scan.push((rel.clone(), stamp));
    }

    if !to_scan.is_empty() {
        let scanned_mutex: Mutex<Vec<(String, FileStamp, Vec<Finding>)>> = Mutex::new(Vec::new());
        let worker_count = thread::available_parallelism()
            .map(|n| n.get().min(8))
            .unwrap_or(4)
            .max(1);
        let chunk_size = to_scan.len().div_ceil(worker_count).max(1);

        thread::scope(|s| {
            for chunk in to_scan.chunks(chunk_size) {
                let root_ref = &root;
                let stacks_ref = &active_stacks;
                let out_ref = &scanned_mutex;
                s.spawn(move || {
                    let mut local_scanned = Vec::with_capacity(chunk.len());
                    for (rel, stamp) in chunk {
                        let mut file_findings = Vec::new();
                        // Scan whole file so cache entries are reusable across both full and --diff runs.
                        audit_single_file(root_ref, rel, stacks_ref, None, &mut file_findings);
                        local_scanned.push((rel.clone(), *stamp, file_findings));
                    }
                    if let Ok(mut guard) = out_ref.lock() {
                        guard.extend(local_scanned);
                    }
                });
            }
        });

        let scanned_results = scanned_mutex.into_inner().unwrap_or_default();
        for (rel, stamp, file_findings) in scanned_results {
            let ranges = diff_map
                .as_ref()
                .and_then(|m| m.get(&rel).and_then(|opt| opt.as_deref()));
            for f in &file_findings {
                if line_in_ranges(f.line, ranges) {
                    all_findings.push(f.clone());
                }
            }
            fresh_entries.insert(
                rel,
                CachedFileEntry {
                    stamp,
                    findings: file_findings,
                },
            );
        }
    }

    if let Some(mut cache) = cache_ctx {
        if diff_map.is_none() {
            if cache_dirty || cache.entries.len() != fresh_entries.len() {
                cache.entries = fresh_entries;
                cache.save();
            }
        } else if cache_dirty {
            for (k, v) in fresh_entries {
                cache.entries.insert(k, v);
            }
            cache.save();
        }
    }

    if !diff_only || !files.is_empty() {
        collect_ast_grep_findings(&root, diff_map.as_ref(), &files, &mut all_findings);
    }
    all_findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.rule_id.cmp(&b.rule_id))
            .then_with(|| a.rel_path.cmp(&b.rel_path))
            .then_with(|| a.line.cmp(&b.line))
    });

    // 4. Write or apply optional ratchet baseline (.agents/audit-baseline.json)
    let baseline_path =
        baseline_override.unwrap_or_else(|| root.join(".agents").join("audit-baseline.json"));

    if write_baseline {
        if let Err(e) = save_baseline(&baseline_path, &all_findings) {
            eprintln!(
                "zing code-audit: failed writing baseline {}: {e}",
                baseline_path.display()
            );
            return ExitCode::from(1);
        }
        println!(
            "[zing code-audit] Wrote {} finding fingerprint(s) to {}",
            all_findings.len(),
            baseline_path.display()
        );
        return ExitCode::SUCCESS;
    }

    let baseline_set = if !no_baseline && baseline_path.is_file() {
        load_baseline(&baseline_path)
    } else {
        BTreeSet::new()
    };

    let mut suppressed_baseline = 0usize;
    let mut active_findings: Vec<Finding> = Vec::new();
    for f in all_findings {
        if !baseline_set.is_empty() && baseline_set.contains(&f.fingerprint()) {
            suppressed_baseline += 1;
            continue;
        }
        if errors_only && f.severity != Severity::Error {
            continue;
        }
        active_findings.push(f);
    }

    let elapsed_ms = t0.elapsed().as_millis();
    let err_count = active_findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warn_count = active_findings
        .iter()
        .filter(|f| f.severity == Severity::Warn)
        .count();

    // 5. Render AI-compact, JSON, or grouped human scorecard
    if as_ai {
        let effective_top = if show_all && top.is_none() {
            Some(0)
        } else {
            top
        };
        print!(
            "{}",
            render_ai_report(
                files.len(),
                elapsed_ms,
                diff_only,
                &active_stacks,
                err_count,
                warn_count,
                suppressed_baseline,
                &active_findings,
                effective_top,
            )
        );
    } else if as_json {
        print_json_output(
            &root,
            files.len(),
            elapsed_ms,
            &active_stacks,
            err_count,
            warn_count,
            suppressed_baseline,
            &active_findings,
        );
    } else {
        print_grouped_report(
            &root,
            files.len(),
            elapsed_ms,
            diff_only,
            &active_stacks,
            err_count,
            warn_count,
            suppressed_baseline,
            show_all,
            &active_findings,
        );
    }

    if err_count > 0 || (strict && warn_count > 0) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

#[allow(clippy::too_many_arguments)]
fn render_ai_report(
    files_scanned: usize,
    elapsed_ms: u128,
    diff_only: bool,
    stacks: &BTreeSet<String>,
    err_count: usize,
    warn_count: usize,
    suppressed_baseline: usize,
    findings: &[Finding],
    top: Option<usize>,
) -> String {
    let total = findings.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
    let stacks_str = if stacks.is_empty() {
        "none".to_string()
    } else {
        stacks.iter().cloned().collect::<Vec<_>>().join(",")
    };
    let mut out = String::with_capacity(128 + shown * 112);
    ai::write_header(
        &mut out,
        "code-audit",
        &[
            (
                "mode",
                if diff_only { "diff" } else { "workspace" }.to_string(),
            ),
            ("files", files_scanned.to_string()),
            ("stacks", stacks_str),
            ("errors", err_count.to_string()),
            ("warns", warn_count.to_string()),
            ("baseline_suppressed", suppressed_baseline.to_string()),
            ("ms", elapsed_ms.to_string()),
        ],
    );
    if total > 0 {
        ai::write_section(
            &mut out,
            "findings",
            shown,
            total,
            None,
            &["sev", "rule", "file", "line", "skill", "summary"],
        );
        for f in findings.iter().take(shown) {
            let line_s = f.line.to_string();
            ai::write_row(
                &mut out,
                &[
                    (f.severity.as_str(), 0),
                    (&f.rule_id, 32),
                    (&f.rel_path, ai::PATH_CAP),
                    (&line_s, 0),
                    (&f.skill, 32),
                    (&f.summary, ai::TEXT_CAP),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total} | --severity error"),
        );
    }
    out
}

type DiffRangeMap = BTreeMap<String, Option<Vec<(usize, usize)>>>;

/// Parse `git diff --unified=0 HEAD` + untracked files concurrently into changed line intervals.
fn collect_git_diff_ranges(root: &Path) -> Option<DiffRangeMap> {
    let mut map: DiffRangeMap = BTreeMap::new();
    let (diff_out, untracked_out) = thread::scope(|s| {
        let diff_h = s.spawn(move || {
            Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["diff", "--unified=0", "HEAD", "--"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .or_else(|| {
                    Command::new("git")
                        .arg("-C")
                        .arg(root)
                        .args(["diff", "--unified=0", "--"])
                        .output()
                        .ok()
                })
        });
        let untracked_h = s.spawn(move || {
            Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["ls-files", "--others", "--exclude-standard"])
                .output()
                .ok()
        });
        (
            diff_h.join().ok().flatten(),
            untracked_h.join().ok().flatten(),
        )
    });

    let diff_out = diff_out?;
    let txt = String::from_utf8_lossy(&diff_out.stdout);
    let mut current_file: Option<String> = None;
    for ln in txt.lines() {
        if let Some(rest) = ln.strip_prefix("+++ b/") {
            let clean = rest.trim().to_string();
            map.entry(clean.clone()).or_insert_with(|| Some(Vec::new()));
            current_file = Some(clean);
        } else if ln.starts_with("+++ /dev/null") {
            current_file = None;
        } else if ln.starts_with("@@ ") {
            if let (Some(f), Some((start, end))) = (&current_file, parse_hunk_plus_range(ln)) {
                if let Some(Some(vec)) = map.get_mut(f) {
                    vec.push((start.saturating_sub(2), end.saturating_add(2)));
                }
            }
        }
    }

    if let Some(untracked) = untracked_out {
        if untracked.status.success() {
            for ln in String::from_utf8_lossy(&untracked.stdout).lines() {
                let rel = ln.trim();
                if !rel.is_empty() {
                    map.insert(rel.to_string(), None);
                }
            }
        }
    }
    Some(map)
}

fn parse_hunk_plus_range(line: &str) -> Option<(usize, usize)> {
    let plus_idx = line.find('+')?;
    let after = &line[plus_idx + 1..];
    let end_idx = after.find(' ')?;
    let spec = &after[..end_idx];
    if let Some((s, c)) = spec.split_once(',') {
        let start: usize = s.parse().ok()?;
        let count: usize = c.parse().ok()?;
        if count == 0 {
            return None;
        }
        Some((start, start + count.saturating_sub(1)))
    } else {
        let start: usize = spec.parse().ok()?;
        Some((start, start))
    }
}

fn is_auditable_rel_path(rel: &str, is_flutter: bool, include_scaffolding: bool) -> bool {
    if rel.is_empty() {
        return false;
    }
    for comp in rel.split('/') {
        if SKIP_DIRS.contains(&comp) {
            return false;
        }
    }
    if !include_scaffolding && is_runner_scaffolding_rel_path(rel, is_flutter) {
        return false;
    }
    let lower = rel.to_ascii_lowercase();
    const GENERATED_SUFFIXES: &[&str] = &[
        ".min.js",
        ".min.css",
        ".g.dart",
        ".freezed.dart",
        ".gr.dart",
        ".pb.go",
        ".pb.cc",
        ".pb.h",
        ".lock",
        "package-lock.json",
    ];
    if GENERATED_SUFFIXES.iter().any(|s| lower.ends_with(s)) || lower.contains("_generated.") {
        return false;
    }
    let fname = rel.rsplit('/').next().unwrap_or(rel);
    if fname == "AndroidManifest.xml" || fname == ".htaccess" {
        return true;
    }
    let ext = fname.rsplit('.').next().unwrap_or("");
    matches!(
        ext,
        "php"
            | "phtml"
            | "sql"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "css"
            | "html"
            | "rs"
            | "go"
            | "py"
            | "c"
            | "cc"
            | "cpp"
            | "h"
            | "hpp"
            | "dart"
            | "kt"
            | "java"
            | "swift"
            | "sh"
            | "service"
            | "conf"
    )
}

fn collect_candidate_files(
    root: &Path,
    is_flutter: bool,
    include_scaffolding: bool,
    diff_map: Option<&DiffRangeMap>,
) -> Vec<String> {
    if let Some(dm) = diff_map {
        return dm
            .keys()
            .filter(|rel| {
                is_auditable_rel_path(rel, is_flutter, include_scaffolding)
                    && root.join(rel.as_str()).is_file()
            })
            .cloned()
            .collect();
    }

    // Prefer `rg --files` when installed for fast `.gitignore`-aware enumeration
    if let Ok(out) = Command::new("rg")
        .args(["--files", "--no-messages"])
        .current_dir(root)
        .output()
    {
        if out.status.success() || !out.stdout.is_empty() {
            let mut list: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|s| s.trim().replace('\\', "/"))
                .filter(|rel| is_auditable_rel_path(rel, is_flutter, include_scaffolding))
                .collect();
            list.sort();
            return list;
        }
    }

    let mut fallback = Vec::new();
    walk_files_std(
        root,
        root,
        0,
        is_flutter,
        include_scaffolding,
        &mut fallback,
    );
    fallback.sort();
    fallback
}

fn walk_files_std(
    root: &Path,
    dir: &Path,
    depth: usize,
    is_flutter: bool,
    include_scaffolding: bool,
    out: &mut Vec<String>,
) {
    if depth > 10 || out.len() >= 40_000 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(ft) = e.file_type() else {
            continue;
        };
        let path = e.path();
        if ft.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) || (depth > 0 && name.starts_with('.')) {
                continue;
            }
            walk_files_std(root, &path, depth + 1, is_flutter, include_scaffolding, out);
        } else if ft.is_file() {
            if let Ok(rel_p) = path.strip_prefix(root) {
                let rel = rel_p.to_string_lossy().replace('\\', "/");
                if is_auditable_rel_path(&rel, is_flutter, include_scaffolding) {
                    out.push(rel);
                }
            }
        }
    }
}

fn is_test_rel_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if lower.starts_with("tests/")
        || lower.starts_with("test/")
        || lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/__tests__/")
    {
        return true;
    }
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    fname.ends_with("_test.go")
        || fname.ends_with("_test.rs")
        || fname.ends_with("_test.dart")
        || fname.ends_with("_test.py")
        || fname.starts_with("test_")
        || fname.ends_with("test.kt")
        || fname.ends_with("tests.swift")
        || fname.contains(".test.")
        || fname.contains(".spec.")
}

fn line_in_ranges(line_no: usize, ranges: Option<&[(usize, usize)]>) -> bool {
    let Some(r) = ranges else {
        return true;
    };
    r.iter().any(|(s, e)| line_no >= *s && line_no <= *e)
}

fn has_inline_ignore(raw_line: &str) -> bool {
    raw_line.contains("code-audit: ignore")
        || raw_line.contains("code-audit:ignore")
        || raw_line.contains("// nolint")
        || raw_line.contains("# noqa")
}

/// Produce `(comment_stripped_line, strings_and_comments_blanked_line)` while tracking
/// multi-line `/* ... */` block comments and Python `"""` / `'''` triple-quoted strings.
fn sanitize_code_line(
    raw: &str,
    in_block_comment: &mut bool,
    in_triple_quote: &mut Option<u8>,
    style: CommentStyle,
) -> (String, String) {
    let bytes = raw.as_bytes();
    let mut no_comment = Vec::with_capacity(bytes.len());
    let mut no_str = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        if let Some(q) = *in_triple_quote {
            if i + 2 < bytes.len() && bytes[i] == q && bytes[i + 1] == q && bytes[i + 2] == q {
                *in_triple_quote = None;
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        // Check comment starts outside strings
        match style {
            CommentStyle::CStyle => {
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                    break;
                }
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    *in_block_comment = true;
                    i += 2;
                    continue;
                }
            }
            CommentStyle::Hash => {
                if bytes[i] == b'#' {
                    break;
                }
            }
            CommentStyle::Sql => {
                if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
                    break;
                }
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    *in_block_comment = true;
                    i += 2;
                    continue;
                }
            }
        }

        // Python triple-quoted strings (`"""` or `'''`)
        if matches!(style, CommentStyle::Hash)
            && i + 2 < bytes.len()
            && (bytes[i] == b'"' || bytes[i] == b'\'')
            && bytes[i + 1] == bytes[i]
            && bytes[i + 2] == bytes[i]
        {
            let q = bytes[i];
            i += 3;
            let mut closed = false;
            while i + 2 < bytes.len() {
                if bytes[i] == q && bytes[i + 1] == q && bytes[i + 2] == q {
                    i += 3;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                *in_triple_quote = Some(q);
                break;
            }
            continue;
        }

        // Standard single-line string literals (`"..."`, `'...'`, `` `...` ``)
        if bytes[i] == b'"' || bytes[i] == b'\'' || bytes[i] == b'`' {
            // Avoid treating Rust lifetimes `'a` as char/string literals!
            if bytes[i] == b'\''
                && matches!(style, CommentStyle::CStyle)
                && i + 1 < bytes.len()
                && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
                && (i + 2 >= bytes.len() || bytes[i + 2] != b'\'')
            {
                no_comment.push(bytes[i]);
                no_str.push(bytes[i]);
                i += 1;
                continue;
            }

            let quote = bytes[i];
            no_comment.push(quote);
            no_str.push(quote);
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                no_comment.push(c);
                if c == b'\\' && i + 1 < bytes.len() {
                    no_comment.push(bytes[i + 1]);
                    no_str.push(b' ');
                    no_str.push(b' ');
                    i += 2;
                    continue;
                }
                if c == quote {
                    no_str.push(quote);
                    i += 1;
                    break;
                }
                no_str.push(b' ');
                i += 1;
            }
            continue;
        }

        no_comment.push(bytes[i]);
        no_str.push(bytes[i]);
        i += 1;
    }

    (
        String::from_utf8_lossy(&no_comment).to_string(),
        String::from_utf8_lossy(&no_str).to_string(),
    )
}

#[allow(clippy::too_many_arguments)]
fn push_hit(
    out: &mut Vec<Finding>,
    ranges: Option<&[(usize, usize)]>,
    rule_id: &'static str,
    severity: Severity,
    skill: &'static str,
    summary: &'static str,
    rel_path: &str,
    line: usize,
    raw_line: &str,
) {
    if !line_in_ranges(line, ranges) || has_inline_ignore(raw_line) {
        return;
    }
    let snippet: String = raw_line.trim().chars().take(140).collect();
    out.push(Finding {
        rule_id: Cow::Borrowed(rule_id),
        severity,
        skill: Cow::Borrowed(skill),
        summary: Cow::Borrowed(summary),
        rel_path: rel_path.to_string(),
        line,
        snippet,
    });
}

/// Optional structural AST pass: runs `ast-grep scan --json` when `sgconfig.yml` or `.agents/ast-grep/sgconfig.yml` exists.
fn collect_ast_grep_findings(
    root: &Path,
    diff_map: Option<&DiffRangeMap>,
    candidate_files: &[String],
    out: &mut Vec<Finding>,
) {
    let cfg = [
        root.join("sgconfig.yml"),
        root.join("sgconfig.yaml"),
        root.join(".agents/ast-grep/sgconfig.yml"),
        root.join(".agents/ast-grep/sgconfig.yaml"),
    ]
    .into_iter()
    .find(|p| p.is_file());
    let Some(cfg_path) = cfg else {
        return;
    };
    let mut cmd = Command::new("ast-grep");
    cmd.args(["scan", "-c"])
        .arg(&cfg_path)
        .arg("--json=compact")
        .current_dir(root);
    // In --diff mode, pass changed files explicitly instead of scanning the entire repository.
    if diff_map.is_some() && !candidate_files.is_empty() && candidate_files.len() <= 200 {
        for rel in candidate_files {
            cmd.arg(rel);
        }
    }
    let Ok(res) = cmd.output() else {
        return;
    };
    let raw = String::from_utf8_lossy(&res.stdout);
    for obj in raw.split("},{") {
        let Some(rule_id) = extract_json_str(obj, "ruleId") else {
            continue;
        };
        let Some(file) = extract_json_str(obj, "file") else {
            continue;
        };
        let rel = file.trim_start_matches("./").replace('\\', "/");
        let line = extract_json_line(obj).unwrap_or(1);
        if let Some(dm) = diff_map {
            let Some(ranges_opt) = dm.get(&rel) else {
                continue;
            };
            if !line_in_ranges(line, ranges_opt.as_deref()) {
                continue;
            }
        }
        let sev = match extract_json_str(obj, "severity").as_deref() {
            Some("error") => Severity::Error,
            _ => Severity::Warn,
        };
        let msg = extract_json_str(obj, "message")
            .unwrap_or_else(|| "ast-grep structural match".to_string());
        let snippet = extract_json_str(obj, "lines")
            .unwrap_or_default()
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(140)
            .collect();
        out.push(Finding {
            rule_id: Cow::Owned(rule_id),
            severity: sev,
            skill: Cow::Borrowed("ast-grep"),
            summary: Cow::Owned(msg),
            rel_path: rel,
            line,
            snippet,
        });
    }
}

fn extract_json_str(chunk: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let start = chunk.find(&pat)? + pat.len();
    let rest = &chunk[start..];
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(nxt) = chars.next() {
                match nxt {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            }
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

fn extract_json_line(chunk: &str) -> Option<usize> {
    let idx = chunk.find("\"start\":")?;
    let after = &chunk[idx..];
    let l_idx = after.find("\"line\":")? + 7;
    let digits: String = after[l_idx..]
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits
        .parse::<usize>()
        .ok()
        .map(|zero_based| zero_based + 1)
}

pub(crate) fn audit_single_file(
    root: &Path,
    rel: &str,
    stacks: &BTreeSet<String>,
    ranges: Option<&[(usize, usize)]>,
    out: &mut Vec<Finding>,
) {
    let full = root.join(rel);
    let Ok(meta) = fs::metadata(&full) else {
        return;
    };
    if meta.len() > MAX_FILE_BYTES {
        return;
    }
    let Ok(content) = fs::read_to_string(&full) else {
        return;
    };

    let fname = rel.rsplit('/').next().unwrap_or(rel);
    let ext = fname.rsplit('.').next().unwrap_or("");
    let is_test_file = is_test_rel_path(rel);
    let lines: Vec<&str> = content.lines().collect();

    // Special manifest check: Android TV banner
    if fname == "AndroidManifest.xml" && stacks.contains("android-tv") {
        if content.contains("android.software.leanback") && !content.contains("android:banner") {
            push_hit(
                out,
                ranges,
                "TV001",
                Severity::Warn,
                "android-tv-standards",
                "Android TV manifest declares leanback without `android:banner` (320x180dp)",
                rel,
                1,
                "<manifest ... android.software.leanback without android:banner>",
            );
        }
        return;
    }

    // systemd .service unit sandboxing check
    if ext == "service" && stacks.contains("shell-systemd") {
        if content.contains("[Service]")
            && (!content.contains("NoNewPrivileges=true") || !content.contains("ProtectSystem="))
        {
            push_hit(
                out,
                ranges,
                "SYS001",
                Severity::Warn,
                "shell-systemd-standards",
                "systemd [Service] unit missing `NoNewPrivileges=true` or `ProtectSystem=` sandboxing",
                rel,
                1,
                "[Service] (missing NoNewPrivileges=true / ProtectSystem=)",
            );
        }
        return;
    }

    // Bash strict-mode header check
    if ext == "sh" && stacks.contains("shell-systemd") {
        let head: String = lines
            .iter()
            .take(15)
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        let is_bash = head.contains("bash");
        if is_bash && !content.contains("pipefail") {
            push_hit(
                out,
                ranges,
                "SH001",
                Severity::Warn,
                "shell-systemd-standards",
                "Bash script missing strict `set -euo pipefail` header",
                rel,
                1,
                lines.first().copied().unwrap_or("#!/usr/bin/env bash"),
            );
        }
    }

    // PHP strict_types header check (skip templates/configs)
    if ext == "php"
        && stacks.contains("php")
        && !is_test_file
        && !rel.contains("Views/")
        && !rel.contains("views/")
        && !rel.contains("config/")
    {
        let has_decl_or_class = content.contains("namespace ") || content.contains("class ");
        let head: String = lines
            .iter()
            .take(25)
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        if has_decl_or_class && !head.contains("strict_types") {
            push_hit(
                out,
                ranges,
                "PHP001",
                Severity::Warn,
                "php-standards",
                "PHP class/module missing `declare(strict_types=1);` near file header",
                rel,
                1,
                lines.first().copied().unwrap_or("<?php"),
            );
        }
    }

    let style = match ext {
        "py" | "sh" | "conf" => CommentStyle::Hash,
        "sql" => CommentStyle::Sql,
        _ => CommentStyle::CStyle,
    };

    let mut in_block_comment = false;
    let mut in_triple_quote: Option<u8> = None;
    let mut in_rust_cfg_test = false;
    let mut rust_brace_depth: i32 = 0;
    let mut rust_mutex_lock: Option<(usize, i32)> = None;
    let mut react_effect_window: usize = 0;
    let file_has_dvh = content.contains("100dvh");

    for (idx, &raw_ln) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed_raw = raw_ln.trim();
        if ext == "rs" && trimmed_raw.starts_with("#[cfg(test)]") {
            in_rust_cfg_test = true;
        }
        let is_prod = !is_test_file && !in_rust_cfg_test;

        let (no_comment, no_str) =
            sanitize_code_line(raw_ln, &mut in_block_comment, &mut in_triple_quote, style);
        let nc = no_comment.trim();
        let ns = no_str.trim();
        if nc.is_empty() {
            continue;
        }

        match ext {
            "php" | "phtml" if stacks.contains("php") => {
                if ext == "php"
                    && ns.contains("json_decode(")
                    && !ns.contains("JSON_THROW_ON_ERROR")
                {
                    push_hit(
                        out,
                        ranges,
                        "PHP002",
                        Severity::Warn,
                        "php-standards",
                        "`json_decode()` without `JSON_THROW_ON_ERROR` flag",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if nc.contains("echo $_GET")
                    || nc.contains("echo $_POST")
                    || nc.contains("<?= $_GET")
                    || nc.contains("<?= $_POST")
                    || (nc.contains("->query(") && (nc.contains("$_GET") || nc.contains("$_POST")))
                {
                    push_hit(
                        out,
                        ranges,
                        "PHP003",
                        Severity::Error,
                        "php-standards",
                        "Unescaped `$_GET`/`$_POST` superglobal in output or raw SQL query",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "sql" if stacks.contains("sql-database") => {
                let upper = nc.to_ascii_uppercase();
                if upper.contains("ENGINE=MYISAM") || upper.contains("CHARSET=LATIN1") {
                    push_hit(
                        out,
                        ranges,
                        "SQL001",
                        Severity::Error,
                        "sql-database-standards",
                        "Legacy `ENGINE=MyISAM` or `CHARSET=latin1` (require InnoDB + utf8mb4)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if (upper.contains(" FLOAT") || upper.contains(" DOUBLE"))
                    && [
                        "price", "amount", "balance", "cost", "fee", "payout", "revenue",
                    ]
                    .iter()
                    .any(|m| nc.to_ascii_lowercase().contains(m))
                {
                    push_hit(
                        out,
                        ranges,
                        "SQL002",
                        Severity::Error,
                        "sql-database-standards",
                        "Approximate `FLOAT`/`DOUBLE` on financial column (use `DECIMAL` or integer cents)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "rs" if stacks.contains("rust") => {
                if is_prod && ns.contains(".unwrap()") {
                    push_hit(
                        out,
                        ranges,
                        "RUST001",
                        Severity::Warn,
                        "rust-standards",
                        "`.unwrap()` in production Rust path (prefer `?` or startup `.expect(\"why\")`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if ns.contains("unsafe {")
                    || ns.starts_with("unsafe fn ")
                    || ns.contains(" unsafe fn ")
                {
                    let start = idx.saturating_sub(5);
                    let has_safety_doc = lines[start..=idx]
                        .iter()
                        .any(|l| l.to_ascii_uppercase().contains("SAFETY:"));
                    if !has_safety_doc {
                        push_hit(
                            out,
                            ranges,
                            "RUST002",
                            Severity::Error,
                            "rust-standards",
                            "`unsafe` block/fn missing preceding `// SAFETY:` invariant comment",
                            rel,
                            line_no,
                            raw_ln,
                        );
                    }
                }
                let open_braces = ns.bytes().filter(|&b| b == b'{').count() as i32;
                let close_braces = ns.bytes().filter(|&b| b == b'}').count() as i32;
                let depth_after = (rust_brace_depth + open_braces - close_braces).max(0);
                // Reset tracked MutexGuard when exiting its block or switching `} else {` branches.
                if let Some((_, lock_depth)) = rust_mutex_lock {
                    if depth_after < lock_depth || ns.starts_with("} else") || ns.contains("drop(")
                    {
                        rust_mutex_lock = None;
                    }
                }
                if is_prod
                    && ns.starts_with("let ")
                    && ns.contains(".lock()")
                    && !is_inline_dropped_lock(ns)
                {
                    rust_mutex_lock = Some((line_no, rust_brace_depth));
                }
                if is_prod {
                    if let Some((lock_ln, _)) = rust_mutex_lock {
                        if line_no > lock_ln && ns.contains(".await") {
                            push_hit(
                                out,
                                ranges,
                                "RUST003",
                                Severity::Error,
                                "rust-standards",
                                "`MutexGuard` potentially held across `.await` (drop guard before awaiting)",
                                rel,
                                line_no,
                                raw_ln,
                            );
                            rust_mutex_lock = None;
                        }
                    }
                }
                rust_brace_depth = depth_after;
            }
            "go" if stacks.contains("go") => {
                if is_prod
                    && (ns.contains("http.ListenAndServe(")
                        || ns.contains("http.ListenAndServeTLS("))
                {
                    push_hit(
                        out,
                        ranges,
                        "GO001",
                        Severity::Error,
                        "go-standards",
                        "`http.ListenAndServe` uses zero timeouts (configure `http.Server{ReadHeaderTimeout: ...}`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if is_prod
                    && (ns.contains("http.Get(")
                        || ns.contains("http.Post(")
                        || ns.contains("http.DefaultClient"))
                {
                    push_hit(
                        out,
                        ranges,
                        "GO002",
                        Severity::Warn,
                        "go-standards",
                        "Unbounded `http.DefaultClient` / `http.Get` without explicit `http.Client{Timeout}`",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if is_prod
                    && nc.contains("fmt.Errorf(")
                    && nc.contains("err)")
                    && (nc.contains("%v") || nc.contains("%s"))
                    && !nc.contains("%w")
                {
                    push_hit(
                        out,
                        ranges,
                        "GO003",
                        Severity::Warn,
                        "go-standards",
                        "`fmt.Errorf` formats `err` with `%v`/`%s` instead of `%w` error-chain wrapping",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "py" if stacks.contains("python") => {
                if ns.contains("datetime.utcnow(") || ns.contains("datetime.utcfromtimestamp(") {
                    push_hit(
                        out,
                        ranges,
                        "PY001",
                        Severity::Error,
                        "python-standards",
                        "Deprecated `datetime.utcnow()` (use timezone-aware `datetime.now(datetime.UTC)`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if is_prod && (ns.contains("shell=True") || ns.contains("os.system(")) {
                    push_hit(
                        out,
                        ranges,
                        "PY002",
                        Severity::Error,
                        "python-standards",
                        "`shell=True` / `os.system()` shell injection hazard (pass argument list)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if ns == "except:" || ns.starts_with("except: ") {
                    push_hit(
                        out,
                        ranges,
                        "PY003",
                        Severity::Warn,
                        "python-standards",
                        "Bare `except:` swallows `KeyboardInterrupt` and `asyncio.CancelledError`",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "c" | "cc" | "cpp" | "h" | "hpp" if stacks.contains("cpp") => {
                for bad_fn in ["strcpy(", "strcat(", "sprintf(", "gets("] {
                    if ns.contains(bad_fn) {
                        let pre = ns.split(bad_fn).next().unwrap_or("");
                        let prev_ch = pre.chars().last().unwrap_or(' ');
                        if !prev_ch.is_ascii_alphanumeric() && prev_ch != '_' {
                            push_hit(
                                out,
                                ranges,
                                "CPP001",
                                Severity::Error,
                                "cpp-standards",
                                "Unbounded C buffer write (`strcpy`/`strcat`/`sprintf`/`gets`)",
                                rel,
                                line_no,
                                raw_ln,
                            );
                            break;
                        }
                    }
                }
                if is_prod
                    && ext != "c"
                    && (ns.contains("= new ")
                        || ns.starts_with("delete ")
                        || ns.contains(" delete "))
                    && !ns.contains("= delete")
                {
                    push_hit(
                        out,
                        ranges,
                        "CPP002",
                        Severity::Warn,
                        "cpp-standards",
                        "Raw owning `new`/`delete` (prefer RAII `std::make_unique` / Rule of Zero)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "dart" if stacks.contains("flutter-dart") => {
                if ns.contains("WillPopScope") {
                    push_hit(
                        out,
                        ranges,
                        "FLUT001",
                        Severity::Error,
                        "flutter-dart-standards",
                        "Deprecated `WillPopScope` breaks predictive back (migrate to `PopScope`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if ns.contains("MediaQuery.of(")
                    && (ns.contains(").size")
                        || ns.contains(").padding")
                        || ns.contains(").viewInsets")
                        || ns.contains(").viewPadding"))
                {
                    push_hit(
                        out,
                        ranges,
                        "FLUT002",
                        Severity::Warn,
                        "flutter-dart-standards",
                        "`MediaQuery.of(context)` causes full-tree rebuilds (use `sizeOf`/`viewPaddingOf`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "kt" | "java" if stacks.contains("android") => {
                if is_prod
                    && (ns.contains("GlobalScope.launch")
                        || ns.contains("GlobalScope.async")
                        || ns.contains(".fallbackToDestructiveMigration()"))
                {
                    push_hit(
                        out,
                        ranges,
                        "AND001",
                        Severity::Error,
                        "android-kotlin-standards",
                        "`GlobalScope` leak or `fallbackToDestructiveMigration()` in production Android code",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if nc.contains("UnusedMaterial3ScaffoldPaddingParameter") {
                    push_hit(
                        out,
                        ranges,
                        "AND002",
                        Severity::Warn,
                        "android-kotlin-standards",
                        "Discarded `Scaffold` `innerPadding` breaks Android 15+ edge-to-edge insets",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if ns.contains("BackHandler(enabled = true)") || ns.starts_with("BackHandler {") {
                    push_hit(
                        out,
                        ranges,
                        "AND003",
                        Severity::Warn,
                        "android-kotlin-standards",
                        "Unconditional `BackHandler` blocks Android 15+ predictive-back swipe previews",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if stacks.contains("android-auto") && ns.contains(".setMaxItems(6)") {
                    push_hit(
                        out,
                        ranges,
                        "AUTO001",
                        Severity::Warn,
                        "android-auto-standards",
                        "Hardcoded `.setMaxItems(6)` (query dynamic `ConstraintManager.getContentLimit`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "swift" if stacks.contains("swift") => {
                if ns.contains(": ObservableObject")
                    || ns.contains("@Published ")
                    || ns.contains("@StateObject ")
                {
                    push_hit(
                        out,
                        ranges,
                        "SWIFT001",
                        Severity::Warn,
                        "swift-apple-standards",
                        "Legacy `ObservableObject`/`@Published` (prefer Swift `@Observable` + `@State`/`@Bindable`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if is_prod && (ns.contains("Task.detached") || ns.contains("try! ")) {
                    push_hit(
                        out,
                        ranges,
                        "SWIFT002",
                        Severity::Warn,
                        "swift-apple-standards",
                        "`Task.detached` or `try!` in production Swift code",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "ts" | "tsx" | "js" | "jsx" | "css" | "html"
                if stacks.contains("web-bun") || stacks.contains("web-spa") =>
            {
                let web_skill = if stacks.contains("web-spa") {
                    "typescript-react-standards"
                } else {
                    "web-bun-standards"
                };
                if (nc.contains("<div ") || nc.contains("<span "))
                    && (nc.contains("onClick=") || nc.contains("onclick="))
                    && !nc.contains("role=")
                    && !nc.to_ascii_lowercase().contains("tabindex=")
                {
                    push_hit(
                        out,
                        ranges,
                        "WEB001",
                        Severity::Warn,
                        web_skill,
                        "`<div>`/`<span>` click handler without keyboard/ARIA semantics (use `<button type=\"button\">`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if ns.contains("dangerouslySetInnerHTML") || ns.contains(".innerHTML =") {
                    push_hit(
                        out,
                        ranges,
                        "WEB002",
                        Severity::Error,
                        web_skill,
                        "Raw HTML injection sink (`dangerouslySetInnerHTML` / `innerHTML`)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if !file_has_dvh && nc.contains("100vh") {
                    push_hit(
                        out,
                        ranges,
                        "WEB003",
                        Severity::Warn,
                        web_skill,
                        "`100vh` without `100dvh` clips under mobile browser chrome",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
                if stacks.contains("web-spa") {
                    if ns.contains("useEffect(") {
                        react_effect_window = 8;
                    } else if react_effect_window > 0 {
                        react_effect_window -= 1;
                        if (ns.contains("fetch(") || ns.contains("axios."))
                            && !content.contains("AbortController")
                        {
                            push_hit(
                                out,
                                ranges,
                                "REACT001",
                                Severity::Warn,
                                "typescript-react-standards",
                                "`useEffect` client fetch waterfall without `AbortController` (prefer RSC/Actions or TanStack Query)",
                                rel,
                                line_no,
                                raw_ln,
                            );
                            react_effect_window = 0;
                        }
                    }
                    if is_prod
                        && (ext == "ts" || ext == "tsx")
                        && (ns.contains(": any") || ns.contains(" as any"))
                    {
                        push_hit(
                            out,
                            ranges,
                            "REACT002",
                            Severity::Warn,
                            "typescript-react-standards",
                            "Explicit TypeScript `any` escape hatch (use `unknown` + narrowing or discriminated unions)",
                            rel,
                            line_no,
                            raw_ln,
                        );
                    }
                }
            }
            "sh" if stacks.contains("shell-systemd") => {
                if (nc.starts_with("local ") || nc.starts_with("export ")) && nc.contains("=$(") {
                    push_hit(
                        out,
                        ranges,
                        "SH002",
                        Severity::Warn,
                        "shell-systemd-standards",
                        "`local/export var=$(cmd)` masks subshell exit code under `set -e` (declare then assign)",
                        rel,
                        line_no,
                        raw_ln,
                    );
                }
            }
            "conf"
                if stacks.contains("apache-isolation")
                    && (nc.contains("chmod 777") || nc.contains("www-data ALL=")) =>
            {
                push_hit(
                    out,
                    ranges,
                    "OPS001",
                    Severity::Error,
                    "linux-web-hardening",
                    "Unsafe `chmod 777` or `www-data` sudo grant",
                    rel,
                    line_no,
                    raw_ln,
                );
            }
            _ => {}
        }
    }
}

fn is_inline_dropped_lock(ns: &str) -> bool {
    let Some(idx) = ns.find(".lock()") else {
        return false;
    };
    let tail = &ns[idx + ".lock()".len()..];
    let after_await = tail.strip_prefix(".await").unwrap_or(tail);
    let after_unwrap = if let Some(rest) = after_await.strip_prefix(".unwrap()") {
        rest
    } else if let Some(pos) = after_await.find(".expect(") {
        if pos == 0 {
            after_await
                .find(')')
                .map(|p| &after_await[p + 1..])
                .unwrap_or("")
        } else {
            after_await
        }
    } else {
        after_await
    };
    let t = after_unwrap.trim();
    t.starts_with('.') || t.starts_with('[')
}

fn save_baseline(path: &Path, findings: &[Finding]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut fps: BTreeSet<String> = BTreeSet::new();
    for f in findings {
        fps.insert(f.fingerprint());
    }
    let mut json = String::from("{\n  \"schemaVersion\": 1,\n  \"fingerprints\": [\n");
    for (idx, fp) in fps.iter().enumerate() {
        let comma = if idx + 1 < fps.len() { "," } else { "" };
        json.push_str(&format!("    \"{}\"{comma}\n", escape_json(fp)));
    }
    json.push_str("  ]\n}\n");
    fs::write(path, json).map_err(|e| e.to_string())
}

fn load_baseline(path: &Path) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let Ok(txt) = fs::read_to_string(path) else {
        return set;
    };
    for ln in txt.lines() {
        let t = ln.trim().trim_end_matches(',');
        if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 && t.contains('|') {
            let unescaped = t[1..t.len() - 1]
                .replace("\\\"", "\"")
                .replace("\\\\", "\\");
            set.insert(unescaped);
        }
    }
    set
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn print_grouped_report(
    root: &Path,
    files_scanned: usize,
    elapsed_ms: u128,
    diff_only: bool,
    stacks: &BTreeSet<String>,
    err_count: usize,
    warn_count: usize,
    suppressed_baseline: usize,
    show_all: bool,
    findings: &[Finding],
) {
    let scope_label = if diff_only { "git-diff" } else { "workspace" };
    let stack_list = if stacks.is_empty() {
        "(none)".to_string()
    } else {
        stacks.iter().cloned().collect::<Vec<_>>().join(", ")
    };
    println!(
        "[zing code-audit] {} ({} files scanned in {}ms | mode: {} | stacks: {})",
        root.display(),
        files_scanned,
        elapsed_ms,
        scope_label,
        stack_list
    );

    let baseline_note = if suppressed_baseline > 0 {
        format!("; {suppressed_baseline} baselined legacy hit(s) suppressed")
    } else {
        String::new()
    };

    if findings.is_empty() {
        println!("  Status: CLEAN (0 errors, 0 warnings{baseline_note})");
        return;
    }

    let status = if err_count > 0 {
        "ACTION_REQUIRED"
    } else {
        "NEEDS_REVIEW"
    };
    println!("  Status: {status} ({err_count} error(s), {warn_count} warning(s){baseline_note})");

    // Group findings by rule_id preserving severity order
    let mut groups: Vec<(String, Vec<&Finding>)> = Vec::new();
    for f in findings {
        if let Some((_, bucket)) = groups.iter_mut().find(|(id, _)| id == f.rule_id.as_ref()) {
            bucket.push(f);
        } else {
            groups.push((f.rule_id.to_string(), vec![f]));
        }
    }

    for (_, group) in groups {
        let first = group[0];
        let unique_files: BTreeSet<&str> = group.iter().map(|g| g.rel_path.as_str()).collect();
        println!(
            "  [{}] {} ({}) — {} ({} hit(s) across {} file(s)):",
            first.severity.tag(),
            first.rule_id,
            first.skill,
            first.summary,
            group.len(),
            unique_files.len()
        );
        let limit = if show_all {
            group.len()
        } else {
            DEFAULT_EXAMPLES_PER_RULE
        };
        for item in group.iter().take(limit) {
            println!("    - {}:{}  {}", item.rel_path, item.line, item.snippet);
        }
        if group.len() > limit {
            println!(
                "    (+{} more hit(s); pass --all to list every location)",
                group.len() - limit
            );
        }
    }
    println!(
        "  Next: Inspect +/-10-line slices via `read_file(StartLine, EndLine)` to verify context before proposing fixes."
    );
}

#[allow(clippy::too_many_arguments)]
fn print_json_output(
    root: &Path,
    files_scanned: usize,
    elapsed_ms: u128,
    stacks: &BTreeSet<String>,
    err_count: usize,
    warn_count: usize,
    suppressed_baseline: usize,
    findings: &[Finding],
) {
    let stacks_json: Vec<String> = stacks
        .iter()
        .map(|s| format!("\"{}\"", escape_json(s)))
        .collect();
    let items_json: Vec<String> = findings
        .iter()
        .map(|f| {
            format!(
                "{{\"ruleId\":\"{}\",\"severity\":\"{}\",\"skill\":\"{}\",\"summary\":\"{}\",\"file\":\"{}\",\"line\":{},\"snippet\":\"{}\"}}",
                escape_json(&f.rule_id),
                f.severity.as_str(),
                escape_json(&f.skill),
                escape_json(&f.summary),
                escape_json(&f.rel_path),
                f.line,
                escape_json(&f.snippet)
            )
        })
        .collect();
    println!(
        "{{\"workspace\":\"{}\",\"filesScanned\":{},\"elapsedMs\":{},\"stacks\":[{}],\"errors\":{},\"warnings\":{},\"baselinedSuppressed\":{},\"findings\":[{}]}}",
        escape_json(&root.display().to_string()),
        files_scanned,
        elapsed_ms,
        stacks_json.join(","),
        err_count,
        warn_count,
        suppressed_baseline,
        items_json.join(",")
    );
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct FileStamp {
    mtime_secs: u64,
    mtime_nanos: u32,
    len: u64,
}

#[derive(Clone, Debug)]
struct CachedFileEntry {
    stamp: FileStamp,
    findings: Vec<Finding>,
}

struct AuditCache {
    path: PathBuf,
    exe_stamp: FileStamp,
    entries: BTreeMap<String, CachedFileEntry>,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(FileStamp {
        mtime_secs: mtime.as_secs(),
        mtime_nanos: mtime.subsec_nanos(),
        len: meta.len(),
    })
}

fn fnv1a_64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn tsv_sanitize(s: &str) -> String {
    if !s.bytes().any(|b| matches!(b, b'\t' | b'\n' | b'\r')) {
        return s.to_string();
    }
    s.chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => ' ',
            other => other,
        })
        .collect()
}

fn cache_base_dir() -> Option<PathBuf> {
    crate::config::user_cache_dir()
}

impl AuditCache {
    fn load(root: &Path, stacks: &BTreeSet<String>, include_scaffolding: bool) -> Option<Self> {
        let exe_stamp = env::current_exe().ok().and_then(|p| file_stamp(&p))?;
        let base_dir = cache_base_dir()?;
        let mut key_buf = String::new();
        key_buf.push_str(&root.to_string_lossy());
        key_buf.push('|');
        for s in stacks {
            key_buf.push_str(s);
            key_buf.push(',');
        }
        key_buf.push('|');
        key_buf.push(if include_scaffolding { '1' } else { '0' });
        let hash = fnv1a_64(key_buf.as_bytes());
        let path = base_dir.join(format!("code-audit-{hash:016x}.tsv"));

        let entries = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| Self::parse_tsv(&raw, exe_stamp))
            .unwrap_or_default();

        Some(Self {
            path,
            exe_stamp,
            entries,
        })
    }

    fn parse_tsv(raw: &str, expected_exe: FileStamp) -> Option<BTreeMap<String, CachedFileEntry>> {
        let mut lines = raw.lines();
        let header = lines.next()?;
        let mut hparts = header.split('\t');
        if hparts.next()? != "HEADER" {
            return None;
        }
        let ver: u32 = hparts.next()?.parse().ok()?;
        let exe_s: u64 = hparts.next()?.parse().ok()?;
        let exe_ns: u32 = hparts.next()?.parse().ok()?;
        let exe_len: u64 = hparts.next()?.parse().ok()?;
        if ver != AUDIT_CACHE_SCHEMA_VER
            || exe_s != expected_exe.mtime_secs
            || exe_ns != expected_exe.mtime_nanos
            || exe_len != expected_exe.len
        {
            return None;
        }

        let mut map = BTreeMap::new();
        while let Some(line) = lines.next() {
            let mut parts = line.split('\t');
            if parts.next()? != "F" {
                return None;
            }
            let rel_path = parts.next()?.to_string();
            let mtime_secs: u64 = parts.next()?.parse().ok()?;
            let mtime_nanos: u32 = parts.next()?.parse().ok()?;
            let len: u64 = parts.next()?.parse().ok()?;
            let count: usize = parts.next()?.parse().ok()?;

            let mut findings = Vec::with_capacity(count);
            for _ in 0..count {
                let hline = lines.next()?;
                let mut hp = hline.splitn(7, '\t');
                if hp.next()? != "H" {
                    return None;
                }
                let sev = match hp.next()? {
                    "E" => Severity::Error,
                    "W" => Severity::Warn,
                    _ => return None,
                };
                let line_no: usize = hp.next()?.parse().ok()?;
                let rule_id = hp.next()?.to_string();
                let skill = hp.next()?.to_string();
                let summary = hp.next()?.to_string();
                let snippet = hp.next()?.to_string();
                findings.push(Finding {
                    rule_id: Cow::Owned(rule_id),
                    severity: sev,
                    skill: Cow::Owned(skill),
                    summary: Cow::Owned(summary),
                    rel_path: rel_path.clone(),
                    line: line_no,
                    snippet,
                });
            }
            map.insert(
                rel_path,
                CachedFileEntry {
                    stamp: FileStamp {
                        mtime_secs,
                        mtime_nanos,
                        len,
                    },
                    findings,
                },
            );
        }
        Some(map)
    }

    fn encode_tsv(&self) -> String {
        let mut out = String::with_capacity(self.entries.len() * 64 + 64);
        out.push_str(&format!(
            "HEADER\t{}\t{}\t{}\t{}\n",
            AUDIT_CACHE_SCHEMA_VER,
            self.exe_stamp.mtime_secs,
            self.exe_stamp.mtime_nanos,
            self.exe_stamp.len
        ));
        for (rel, entry) in &self.entries {
            out.push_str(&format!(
                "F\t{}\t{}\t{}\t{}\t{}\n",
                tsv_sanitize(rel),
                entry.stamp.mtime_secs,
                entry.stamp.mtime_nanos,
                entry.stamp.len,
                entry.findings.len()
            ));
            for f in &entry.findings {
                let sev = match f.severity {
                    Severity::Error => 'E',
                    Severity::Warn => 'W',
                };
                out.push_str(&format!(
                    "H\t{}\t{}\t{}\t{}\t{}\t{}\n",
                    sev,
                    f.line,
                    tsv_sanitize(&f.rule_id),
                    tsv_sanitize(&f.skill),
                    tsv_sanitize(&f.summary),
                    tsv_sanitize(&f.snippet)
                ));
            }
        }
        out
    }

    fn save(&self) {
        if let Some(parent) = self.path.parent() {
            if fs::create_dir_all(parent).is_err() {
                return;
            }
        }
        let tmp = self
            .path
            .with_extension(format!("tsv.tmp.{}", std::process::id()));
        if fs::write(&tmp, self.encode_tsv().as_bytes()).is_ok() {
            let _ = fs::rename(&tmp, &self.path);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = env::temp_dir().join(format!("zing-code-audit-{label}-{nanos}"));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn detects_multi_stack_antipatterns_and_ignores_comments_strings_and_tests() {
        let ws = make_temp_dir("multistack");
        let _ = fs::write(
            ws.join("app.py"),
            "# datetime.utcnow() in comment must be ignored\n\
             MSG = \"avoid datetime.utcnow() in docs\"\n\
             now = datetime.utcnow()\n",
        );
        let _ = fs::write(
            ws.join("screen.dart"),
            "// WillPopScope comment ignored\n\
             Widget build(BuildContext ctx) { return WillPopScope(child: Box()); }\n",
        );
        let _ = fs::write(
            ws.join("lib.rs"),
            "pub fn prod() -> i32 { Some(1).unwrap() }\n\
             #[cfg(test)]\n\
             mod tests {\n\
                 #[test]\n\
                 fn ok_in_test() { assert_eq!(Some(1).unwrap(), 1); }\n\
             }\n",
        );

        let mut stacks = BTreeSet::new();
        stacks.insert("python".to_string());
        stacks.insert("flutter-dart".to_string());
        stacks.insert("rust".to_string());

        let mut hits = Vec::new();
        audit_single_file(&ws, "app.py", &stacks, None, &mut hits);
        audit_single_file(&ws, "screen.dart", &stacks, None, &mut hits);
        audit_single_file(&ws, "lib.rs", &stacks, None, &mut hits);

        assert_eq!(hits.len(), 3);
        assert!(hits.iter().any(|h| h.rule_id == "PY001" && h.line == 3));
        assert!(hits.iter().any(|h| h.rule_id == "FLUT001" && h.line == 2));
        assert!(hits.iter().any(|h| h.rule_id == "RUST001" && h.line == 1));
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn baseline_ratchet_suppresses_known_hits_and_catches_new_ones() {
        let ws = make_temp_dir("baseline");
        let baseline = ws.join(".agents/audit-baseline.json");
        let existing = Finding {
            rule_id: Cow::Borrowed("GO001"),
            severity: Severity::Error,
            skill: Cow::Borrowed("go-standards"),
            summary: Cow::Borrowed("zero timeout"),
            rel_path: "main.go".to_string(),
            line: 10,
            snippet: "http.ListenAndServe(\":8080\", nil)".to_string(),
        };
        save_baseline(&baseline, std::slice::from_ref(&existing)).expect("write baseline");
        let loaded = load_baseline(&baseline);
        assert!(loaded.contains(&existing.fingerprint()));

        let newer = Finding {
            rel_path: "admin.go".to_string(),
            ..existing
        };
        assert!(!loaded.contains(&newer.fingerprint()));
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn rust003_ignores_inline_drop_and_sibling_else_branch_but_catches_real_await() {
        let ws = make_temp_dir("rust003");
        let _ = fs::write(
            ws.join("svc.rs"),
            "async fn safe_inline(st: &AppState) {\n\
                 let snap = st.active.lock().await.clone();\n\
                 let _ = fetch(&snap).await;\n\
             }\n\
             async fn safe_branch(st: &AppState, ok: bool) {\n\
                 if ok {\n\
                     let mut s = st.status.lock().await;\n\
                     s.ready = true;\n\
                 } else {\n\
                     let _ = resp().await;\n\
                 }\n\
             }\n\
             async fn real_bug(st: &AppState) {\n\
                 let guard = st.status.lock().await;\n\
                 let _ = resp().await;\n\
                 drop(guard);\n\
             }\n",
        );
        let mut stacks = BTreeSet::new();
        stacks.insert("rust".to_string());
        let mut hits = Vec::new();
        audit_single_file(&ws, "svc.rs", &stacks, None, &mut hits);
        let r3: Vec<&Finding> = hits.iter().filter(|h| h.rule_id == "RUST003").collect();
        assert_eq!(r3.len(), 1);
        assert_eq!(r3[0].line, 15);
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn audit_cache_tsv_roundtrip_and_exe_invalidation() {
        let exe_stamp = FileStamp {
            mtime_secs: 1_700_000_000,
            mtime_nanos: 123_456,
            len: 987_654,
        };
        let mut entries = BTreeMap::new();
        entries.insert(
            "app/foo.rs".to_string(),
            CachedFileEntry {
                stamp: FileStamp {
                    mtime_secs: 1_700_000_111,
                    mtime_nanos: 99,
                    len: 420,
                },
                findings: vec![Finding {
                    rule_id: Cow::Borrowed("RUST001"),
                    severity: Severity::Warn,
                    skill: Cow::Borrowed("rust-standards"),
                    summary: Cow::Borrowed("avoid unwrap"),
                    rel_path: "app/foo.rs".to_string(),
                    line: 12,
                    snippet: "x.unwrap()\t# tab".to_string(),
                }],
            },
        );
        let cache = AuditCache {
            path: PathBuf::from("/tmp/unused.tsv"),
            exe_stamp,
            entries,
        };
        let encoded = cache.encode_tsv();
        let parsed = AuditCache::parse_tsv(&encoded, exe_stamp).expect("parse matching exe");
        assert_eq!(parsed.len(), 1);
        let item = &parsed["app/foo.rs"];
        assert_eq!(item.findings.len(), 1);
        assert_eq!(item.findings[0].rule_id, "RUST001");
        assert_eq!(item.findings[0].line, 12);

        // Changing binary stamp must invalidate the entire cache.
        let other_exe = FileStamp {
            len: exe_stamp.len + 1,
            ..exe_stamp
        };
        assert!(AuditCache::parse_tsv(&encoded, other_exe).is_none());
    }

    #[test]
    fn code_audit_ai_report_emits_tsv_omission_and_clean_receipt() {
        let mut stacks = BTreeSet::new();
        stacks.insert("rust".to_string());

        let clean = render_ai_report(4, 3, true, &stacks, 0, 0, 0, &[], None);
        assert_eq!(
            clean.trim(),
            "@zing cmd=code-audit mode=diff files=4 stacks=rust errors=0 warns=0 baseline_suppressed=0 ms=3"
        );

        let findings = vec![
            Finding {
                rule_id: Cow::Borrowed("RUST001"),
                severity: Severity::Error,
                skill: Cow::Borrowed("rust-standards"),
                summary: Cow::Borrowed("bad\tcall\nfound"),
                rel_path: "src/lib.rs".to_string(),
                line: 10,
                snippet: String::new(),
            },
            Finding {
                rule_id: Cow::Borrowed("RUST002"),
                severity: Severity::Warn,
                skill: Cow::Borrowed("rust-standards"),
                summary: Cow::Borrowed("second warning"),
                rel_path: "src/main.rs".to_string(),
                line: 22,
                snippet: String::new(),
            },
        ];
        let out = render_ai_report(4, 7, false, &stacks, 1, 1, 0, &findings, Some(1));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(
            lines[0],
            "@zing cmd=code-audit mode=workspace files=4 stacks=rust errors=1 warns=1 baseline_suppressed=0 ms=7"
        );
        assert_eq!(
            lines[1],
            "#findings[1/2]\tsev\trule\tfile\tline\tskill\tsummary"
        );
        assert_eq!(lines[2].split('\t').count(), 6);
        assert_eq!(
            lines[2],
            "error\tRUST001\tsrc/lib.rs\t10\trust-standards\tbad call found"
        );
        assert_eq!(lines[3], "> omitted=1 next=\"--top 2 | --severity error\"");
    }
}
