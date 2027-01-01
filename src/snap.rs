//! Compact workspace/git snapshot (`zing snap`).
//!
//! Uses a single `git status --porcelain=v2 --branch` call (run in parallel with `git log` in
//! full mode). In `--hook` micro-pulse mode, emits `{}` (0 model tokens) when clean or non-git,
//! and a single ~25-token line only when uncommitted changes exist (unless `--full` is passed).

use crate::ai;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;

const DEFAULT_MAX_BYTES: usize = 1400;

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut hook_mode = false;
    let mut full_mode = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut dir_arg: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--hook" => hook_mode = true,
            "--full" => full_mode = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("snap", msg, None);
                        } else {
                            eprintln!("zing snap: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "--max-bytes" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = val.max(256);
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing snap [--hook] [--full] [--max-bytes <N>] [--ai] [--top <N>] [dir]"
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                if ai_early {
                    ai::eprint_err("snap", &format!("unknown option '{other}'"), None);
                    return ExitCode::from(2);
                }
                dir_arg = Some(other.to_string());
            }
            other => dir_arg = Some(other.to_string()),
        }
        i += 1;
    }

    let workspace = if let Some(d) = dir_arg {
        PathBuf::from(d)
    } else if hook_mode {
        read_workspace_from_hook_stdin()
            .or_else(|| env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    };

    if as_ai && !hook_mode {
        print!("{}", build_ai_snapshot(&workspace, top));
        return ExitCode::SUCCESS;
    }

    if hook_mode && !full_mode {
        let pulse = build_hook_micro_pulse(&workspace);
        if pulse.is_empty() {
            println!("{{}}");
        } else {
            println!(
                "{{\"injectSteps\":[{{\"systemMessage\":{{\"systemMessage\":\"{}\"}}}}]}}",
                json_escape(&pulse)
            );
        }
        return ExitCode::SUCCESS;
    }

    let snapshot = build_snapshot(&workspace, max_bytes);

    if hook_mode {
        if snapshot.is_empty() {
            println!("{{}}");
        } else {
            println!(
                "{{\"injectSteps\":[{{\"systemMessage\":{{\"systemMessage\":\"{}\"}}}}]}}",
                json_escape(&snapshot)
            );
        }
    } else {
        print!("{snapshot}");
    }

    ExitCode::SUCCESS
}

/// Non-hook in-process snapshot capture for `zing batch`.
pub(crate) fn run_captured(args: &[String]) -> (ExitCode, String) {
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut dir_arg: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--hook" => {
                return (
                    ExitCode::from(2),
                    "zing snap: --hook is not allowed inside zing batch\n".to_string(),
                );
            }
            "--full" => {}
            "--max-bytes" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = val.max(256);
                } else {
                    return (
                        ExitCode::from(2),
                        "zing snap: --max-bytes requires an integer\n".to_string(),
                    );
                }
            }
            other if other.starts_with('-') => {
                return (
                    ExitCode::from(2),
                    format!("zing snap: unknown option '{other}'\n"),
                );
            }
            other => dir_arg = Some(other.to_string()),
        }
        i += 1;
    }
    let workspace = dir_arg
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    (ExitCode::SUCCESS, build_snapshot(&workspace, max_bytes))
}

/// Minimal zero-dep extractor for `"workspacePaths":["/path/to/ws", ...]` from hook stdin.
fn read_workspace_from_hook_stdin() -> Option<PathBuf> {
    let mut buf = String::new();
    let _ = io::stdin().read_to_string(&mut buf);
    extract_first_workspace_path(&buf).map(PathBuf::from)
}

pub(crate) fn extract_first_workspace_path(json: &str) -> Option<String> {
    let key_idx = json.find("\"workspacePaths\"")?;
    let rest = &json[key_idx + "\"workspacePaths\"".len()..];
    let bracket = rest.find('[')?;
    let after_bracket = &rest[bracket + 1..];
    let first_quote = after_bracket.find('"')?;
    let after_quote = &after_bracket[first_quote + 1..];

    let mut out = String::new();
    let mut chars = after_quote.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return if out.is_empty() { None } else { Some(out) },
            '\\' => {
                if let Some(esc) = chars.next() {
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        other => out.push(other),
                    }
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn run_git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        // Read-only: avoids .git/index.lock contention with concurrent agents running git commit
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    if output.status.success() {
        Some(
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_string(),
        )
    } else {
        None
    }
}

struct PorcelainSummary {
    branch: String,
    oid_initial: bool,
    has_upstream: bool,
    ahead: usize,
    behind: usize,
    total_dirty: usize,
    counts: Vec<(String, usize)>,
}

/// Parse `git status --porcelain=v2 --branch` into branch sync + dirty counts.
fn parse_porcelain_v2_full(raw: &str) -> PorcelainSummary {
    let mut branch = String::new();
    let mut oid_initial = false;
    let mut has_upstream = false;
    let mut ahead = 0usize;
    let mut behind = 0usize;
    let mut total_dirty = 0usize;
    let mut by_top: BTreeMap<String, usize> = BTreeMap::new();

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            oid_initial = rest.trim() == "(initial)";
            continue;
        }
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            branch = rest.trim().to_string();
            continue;
        }
        if line.starts_with("# branch.upstream ") {
            has_upstream = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for tok in rest.split_whitespace() {
                if let Some(a) = tok.strip_prefix('+') {
                    ahead = a.parse().unwrap_or(0);
                } else if let Some(b) = tok.strip_prefix('-') {
                    behind = b.parse().unwrap_or(0);
                }
            }
            continue;
        }
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let path_part = if let Some(rest) = line.strip_prefix("? ") {
            rest.trim()
        } else if line.starts_with("1 ") || line.starts_with("2 ") || line.starts_with("u ") {
            // Porcelain v2 fields are space-delimited; path is the last field (for renames `orig\tnew` take new).
            let mut candidate = line.rsplit(' ').next().unwrap_or("");
            if let Some((_, new_p)) = candidate.split_once('\t') {
                candidate = new_p;
            }
            candidate.trim()
        } else {
            continue;
        };
        total_dirty += 1;
        let top = path_part
            .split('/')
            .next()
            .unwrap_or(path_part)
            .trim_matches('"')
            .to_string();
        *by_top.entry(top).or_insert(0) += 1;
    }

    if branch.is_empty() {
        branch = "HEAD".to_string();
    }
    let mut counts: Vec<(String, usize)> = by_top.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    PorcelainSummary {
        branch,
        oid_initial,
        has_upstream,
        ahead,
        behind,
        total_dirty,
        counts,
    }
}

#[cfg(test)]
fn parse_porcelain_v2(raw: &str) -> (String, usize, Vec<(String, usize)>) {
    let s = parse_porcelain_v2_full(raw);
    (s.branch, s.total_dirty, s.counts)
}

fn format_sync_tag(s: &PorcelainSummary) -> Option<String> {
    let mut parts = Vec::new();
    if s.ahead > 0 {
        parts.push(format!("+{}", s.ahead));
    }
    if s.behind > 0 {
        parts.push(format!("-{}", s.behind));
    }
    if !s.has_upstream && !s.oid_initial && s.branch != "(detached)" {
        parts.push("no-upstream".to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

/// Break-even micro-pulse for `SessionStart`: 0 tokens when clean+synced or non-git; 1-line summary otherwise.
pub(crate) fn build_hook_micro_pulse(dir: &Path) -> String {
    let Some(status_raw) = run_git(dir, &["status", "--porcelain=v2", "--branch"]) else {
        return String::new();
    };
    let s = parse_porcelain_v2_full(&status_raw);
    let sync_tag = format_sync_tag(&s);
    if s.total_dirty == 0 && sync_tag.is_none() {
        return String::new();
    }
    let mut segments = Vec::new();
    let head = match sync_tag {
        Some(tag) => format!("{} ({tag})", s.branch),
        None => s.branch.clone(),
    };
    segments.push(head);
    if s.total_dirty > 0 {
        let summary: Vec<String> = s
            .counts
            .iter()
            .take(4)
            .map(|(k, v)| format!("{k}:{v}"))
            .collect();
        let extra = if s.counts.len() > 4 {
            format!(" +{}", s.counts.len() - 4)
        } else {
            String::new()
        };
        segments.push(format!(
            "{} dirty: {}{extra}",
            s.total_dirty,
            summary.join(", ")
        ));
    }
    format!("[zing snap] {}", segments.join(" | "))
}

fn build_ai_snapshot(dir: &Path, top: Option<usize>) -> String {
    let Some(status_raw) = run_git(dir, &["status", "--porcelain=v2", "--branch"]) else {
        let mut out = String::new();
        ai::write_header(
            &mut out,
            "snap",
            &[("git", "no".to_string()), ("dirty", "0".to_string())],
        );
        return out;
    };

    let mut branch = "HEAD".to_string();
    let mut ahead = 0usize;
    let mut behind = 0usize;
    let mut staged = 0usize;
    let mut unstaged = 0usize;
    let mut untracked = 0usize;
    let mut dirty_rows: Vec<(&'static str, String)> = Vec::new();

    for line in status_raw.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            branch = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for tok in rest.split_whitespace() {
                if let Some(a) = tok.strip_prefix('+') {
                    ahead = a.parse().unwrap_or(0);
                } else if let Some(b) = tok.strip_prefix('-') {
                    behind = b.parse().unwrap_or(0);
                }
            }
        } else if let Some(rest) = line.strip_prefix("? ") {
            untracked += 1;
            dirty_rows.push(("untracked", rest.trim().to_string()));
        } else if line.starts_with("1 ") || line.starts_with("2 ") || line.starts_with("u ") {
            let xy = line.split_whitespace().nth(1).unwrap_or("..");
            let x = xy.as_bytes().first().copied().unwrap_or(b'.');
            let y = xy.as_bytes().get(1).copied().unwrap_or(b'.');
            if x != b'.' {
                staged += 1;
            }
            if y != b'.' {
                unstaged += 1;
            }
            let st = match (x != b'.', y != b'.') {
                (true, true) => "both",
                (true, false) => "staged",
                _ => "unstaged",
            };
            let mut path = line.rsplit(' ').next().unwrap_or("");
            if let Some((_, new_p)) = path.split_once('\t') {
                path = new_p;
            }
            dirty_rows.push((st, path.trim().to_string()));
        }
    }

    let total = dirty_rows.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "snap",
        &[
            ("git", "yes".to_string()),
            ("branch", branch),
            ("ahead", ahead.to_string()),
            ("behind", behind.to_string()),
            ("dirty", total.to_string()),
            ("staged", staged.to_string()),
            ("unstaged", unstaged.to_string()),
            ("untracked", untracked.to_string()),
        ],
    );
    if total > 0 {
        ai::write_section(&mut out, "dirty", shown, total, None, &["st", "path"]);
        for (st, path) in dirty_rows.iter().take(shown) {
            ai::write_row(&mut out, &[(st, 0), (path, ai::PATH_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    out
}

fn build_snapshot(dir: &Path, max_bytes: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!("[zing snap] {}\n", dir.display()));

    // 1. Run single porcelain=v2 status and recent log concurrently
    let (status_opt, log_opt) = thread::scope(|s| {
        let h_status = s.spawn(|| run_git(dir, &["status", "--porcelain=v2", "--branch"]));
        let h_log = s.spawn(|| run_git(dir, &["log", "-n", "3", "--oneline"]));
        (h_status.join().ok().flatten(), h_log.join().ok().flatten())
    });

    if let Some(status_raw) = status_opt {
        let s = parse_porcelain_v2_full(&status_raw);
        let head = match format_sync_tag(&s) {
            Some(tag) => format!("{} [{tag}]", s.branch),
            None => s.branch.clone(),
        };
        if s.total_dirty == 0 {
            out.push_str(&format!("Git: {head} (clean)\n"));
        } else {
            let summary: Vec<String> = s
                .counts
                .iter()
                .take(6)
                .map(|(k, v)| format!("{k}:{v}"))
                .collect();
            let extra = if s.counts.len() > 6 {
                format!(" +{} more", s.counts.len() - 6)
            } else {
                String::new()
            };
            out.push_str(&format!(
                "Git: {head} ({} changed: {}{extra})\n",
                s.total_dirty,
                summary.join(", ")
            ));
        }
        if let Some(log) = log_opt.filter(|l| !l.is_empty()) {
            out.push_str("Recent:\n");
            for l in log.lines() {
                let short: String = l.chars().take(78).collect();
                out.push_str(&format!("  {short}\n"));
            }
        }
    }

    // 2. Top-level directory layout (compact single line)
    if let Ok(entries) = fs::read_dir(dir) {
        let mut dirs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.')
                || matches!(name.as_str(), "node_modules" | "target" | "vendor" | "tmp")
            {
                continue;
            }
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                dirs.push(format!("{name}/"));
            }
        }
        dirs.sort();
        if !dirs.is_empty() {
            let shown: Vec<String> = dirs.iter().take(14).cloned().collect();
            let suffix = if dirs.len() > 14 {
                format!(" (+{})", dirs.len() - 14)
            } else {
                String::new()
            };
            out.push_str(&format!("Dirs: {}{suffix}\n", shown.join(" ")));
        }
    }

    // 3. Project manifests (compact hint)
    let mut manifests = Vec::new();
    for f in [
        "package.json",
        "Cargo.toml",
        "composer.json",
        "build.gradle.kts",
    ] {
        if dir.join(f).exists() {
            manifests.push(f);
        }
    }
    if !manifests.is_empty() {
        out.push_str(&format!("Manifests: {}\n", manifests.join(", ")));
    }

    if out.len() > max_bytes {
        let mut cut = max_bytes.saturating_sub(16);
        while cut > 0 && !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("\n... [capped]\n");
    }

    out
}

/// Read-only multi-repo git hygiene scan (`zing repos`).
pub fn run_repos(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut as_ai = false;
    let mut show_all = false;
    let mut top: Option<usize> = None;
    let mut dir_arg: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ai" => as_ai = true,
            "--all" => show_all = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("repos", msg, None);
                        } else {
                            eprintln!("zing repos: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "-h" | "--help" => {
                eprintln!("Usage: zing repos [--all] [--ai] [--top <N>] [parent_dir]");
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                let msg = format!("unknown option '{other}'");
                if ai_early {
                    ai::eprint_err("repos", &msg, None);
                } else {
                    eprintln!("zing repos: {msg}");
                }
                return ExitCode::from(2);
            }
            other => dir_arg = Some(other.to_string()),
        }
        i += 1;
    }

    let parent = dir_arg
        .map(PathBuf::from)
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));

    let mut git_dirs: Vec<PathBuf> = match fs::read_dir(&parent) {
        Ok(rd) => rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_dir() && p.join(".git").exists() {
                    Some(p)
                } else {
                    None
                }
            })
            .collect(),
        Err(err) => {
            let msg = format!("cannot read '{}': {err}", parent.display());
            if ai_early {
                ai::eprint_err("repos", &msg, None);
            } else {
                eprintln!("zing repos: {msg}");
            }
            return ExitCode::from(1);
        }
    };
    git_dirs.sort();

    let rows = scan_repos_parallel(&git_dirs);
    let total_scanned = rows.len();
    let dirty_repos = rows.iter().filter(|r| r.dirty > 0).count();
    let ahead_repos = rows.iter().filter(|r| r.ahead > 0).count();
    let no_up_repos = rows.iter().filter(|r| r.no_upstream).count();
    let no_remote_repos = rows.iter().filter(|r| r.remote_kind == "no-remote").count();

    let filtered: Vec<&RepoStatusRow> = rows
        .iter()
        .filter(|r| {
            show_all
                || r.dirty > 0
                || r.ahead > 0
                || r.behind > 0
                || r.no_upstream
                || r.remote_kind == "no-remote"
        })
        .collect();

    if as_ai {
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, filtered.len());
        let mut out = String::new();
        ai::write_header(
            &mut out,
            "repos",
            &[
                ("scanned", total_scanned.to_string()),
                ("flagged", filtered.len().to_string()),
                ("dirty", dirty_repos.to_string()),
                ("ahead", ahead_repos.to_string()),
                ("no_upstream", no_up_repos.to_string()),
                ("no_remote", no_remote_repos.to_string()),
            ],
        );
        if !filtered.is_empty() {
            ai::write_section(
                &mut out,
                "repos",
                shown,
                filtered.len(),
                None,
                &[
                    "repo", "branch", "dirty", "ahead", "behind", "upstream", "remote",
                ],
            );
            for r in filtered.iter().take(shown) {
                let up = if r.no_upstream { "no" } else { "yes" };
                let dirty_s = r.dirty.to_string();
                let ahead_s = r.ahead.to_string();
                let behind_s = r.behind.to_string();
                ai::write_row(
                    &mut out,
                    &[
                        (&r.name, 40),
                        (&r.branch, 32),
                        (&dirty_s, 0),
                        (&ahead_s, 0),
                        (&behind_s, 0),
                        (up, 0),
                        (r.remote_kind, 0),
                    ],
                );
            }
            ai::write_omitted(
                &mut out,
                filtered.len().saturating_sub(shown),
                &format!("--top {}", filtered.len()),
            );
        }
        print!("{out}");
        return ExitCode::SUCCESS;
    }

    if filtered.is_empty() {
        println!("{total_scanned} repos clean and synced.");
        return ExitCode::SUCCESS;
    }
    let shown = top.unwrap_or(filtered.len()).min(filtered.len());
    println!(
        "{total_scanned} scanned | {} flagged (dirty:{dirty_repos} ahead:{ahead_repos} no-upstream:{no_up_repos} no-remote:{no_remote_repos})",
        filtered.len()
    );
    for r in filtered.iter().take(shown) {
        let mut flags = Vec::new();
        if r.dirty > 0 {
            flags.push(format!("dirty={}", r.dirty));
        }
        if r.ahead > 0 {
            flags.push(format!("+{}", r.ahead));
        }
        if r.behind > 0 {
            flags.push(format!("-{}", r.behind));
        }
        if r.no_upstream {
            flags.push("no-upstream".to_string());
        }
        if r.remote_kind == "no-remote" {
            flags.push("no-remote".to_string());
        }
        println!(
            "  {:<28} [{:<22}] {:<10} {}",
            r.name,
            r.branch,
            r.remote_kind,
            flags.join(" ")
        );
    }
    if filtered.len() > shown {
        println!(
            "  ... {} more (--top {})",
            filtered.len() - shown,
            filtered.len()
        );
    }
    ExitCode::SUCCESS
}

struct RepoStatusRow {
    name: String,
    branch: String,
    dirty: usize,
    ahead: usize,
    behind: usize,
    no_upstream: bool,
    remote_kind: &'static str,
}

fn classify_remote_url(url: &str) -> &'static str {
    let u = url.trim();
    if u.is_empty() {
        "no-remote"
    } else if u.contains("github.com") {
        "github"
    } else if u.starts_with("ssh://")
        || u.starts_with("git@")
        || u.starts_with("file://")
        || u.starts_with('/')
    {
        "ssh-or-local"
    } else {
        "remote"
    }
}

fn probe_single_repo(path: &Path) -> RepoStatusRow {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo")
        .to_string();
    let status_raw = run_git(path, &["status", "--porcelain=v2", "--branch"]).unwrap_or_default();
    let s = parse_porcelain_v2_full(&status_raw);
    let remote_url = run_git(path, &["remote", "get-url", "origin"])
        .or_else(|| {
            let first = run_git(path, &["remote"])?
                .lines()
                .next()?
                .trim()
                .to_string();
            if first.is_empty() {
                None
            } else {
                run_git(path, &["remote", "get-url", &first])
            }
        })
        .unwrap_or_default();
    let no_upstream = !s.has_upstream && !s.oid_initial && s.branch != "(detached)";
    RepoStatusRow {
        name,
        branch: s.branch,
        dirty: s.total_dirty,
        ahead: s.ahead,
        behind: s.behind,
        no_upstream,
        remote_kind: classify_remote_url(&remote_url),
    }
}

fn scan_repos_parallel(dirs: &[PathBuf]) -> Vec<RepoStatusRow> {
    if dirs.is_empty() {
        return Vec::new();
    }
    let chunk_size = dirs.len().div_ceil(8).max(1);
    let mut rows = Vec::with_capacity(dirs.len());
    thread::scope(|scope| {
        let handles: Vec<_> = dirs
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|p| probe_single_repo(p))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for h in handles {
            if let Ok(mut part) = h.join() {
                rows.append(&mut part);
            }
        }
    });
    rows
}

pub(crate) fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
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
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_workspace_path_from_hook_json() {
        let input = r#"{"conversationId":"abc","workspacePaths":["/srv/projects/demo-app"]}"#;
        assert_eq!(
            extract_first_workspace_path(input).as_deref(),
            Some("/srv/projects/demo-app")
        );
    }

    #[test]
    fn escapes_json_strings() {
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }

    #[test]
    fn parses_porcelain_v2_clean_and_dirty() {
        let clean = "# branch.oid abc\n# branch.head main\n";
        let (br, cnt, grouped) = parse_porcelain_v2(clean);
        assert_eq!(br, "main");
        assert_eq!(cnt, 0);
        assert!(grouped.is_empty());

        let dirty = "# branch.head feat/fast\n1 .M N... 100644 100644 100644 a b src/main.rs\n1 .M N... 100644 100644 100644 a b src/lib.rs\n? docs/notes.md\n";
        let (br2, cnt2, grouped2) = parse_porcelain_v2(dirty);
        assert_eq!(br2, "feat/fast");
        assert_eq!(cnt2, 3);
        assert_eq!(grouped2[0], ("src".to_string(), 2));
        assert_eq!(grouped2[1], ("docs".to_string(), 1));
    }

    #[test]
    fn hook_micro_pulse_is_empty_for_clean_and_non_git() {
        let tmp = env::temp_dir().join("zing-snap-micro-pulse-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        assert!(build_hook_micro_pulse(&tmp).is_empty());

        let _ = Command::new("git")
            .args(["-C", tmp.to_str().unwrap(), "init", "-q", "-b", "main"])
            .status();
        assert!(build_hook_micro_pulse(&tmp).is_empty());

        fs::write(tmp.join("dirty.rs"), "fn main() {}\n").unwrap();
        let pulse = build_hook_micro_pulse(&tmp);
        assert!(pulse.contains("main"));
        assert!(pulse.contains("1 dirty: dirty.rs:1"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn snap_ai_emits_non_git_clean_and_dirty_receipts() {
        let tmp = env::temp_dir().join("zing-snap-ai-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let non_git = build_ai_snapshot(&tmp, None);
        assert_eq!(non_git.trim(), "@zing cmd=snap git=no dirty=0");

        let _ = Command::new("git")
            .args(["-C", tmp.to_str().unwrap(), "init", "-q", "-b", "main"])
            .status();
        let clean = build_ai_snapshot(&tmp, None);
        assert_eq!(
            clean.trim(),
            "@zing cmd=snap git=yes branch=main ahead=0 behind=0 dirty=0 staged=0 unstaged=0 untracked=0"
        );

        fs::write(tmp.join("a.rs"), "fn a() {}\n").unwrap();
        fs::write(tmp.join("b.rs"), "fn b() {}\n").unwrap();
        let dirty = build_ai_snapshot(&tmp, Some(1));
        assert!(dirty.contains("dirty=2"));
        assert!(dirty.contains("#dirty[1/2]\tst\tpath\n"));
        assert!(dirty.contains("> omitted=1 next=\"--top 2\"\n"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hook_micro_pulse_reports_ahead_behind_and_no_upstream() {
        let ahead_raw = "# branch.oid abc123\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +3 -1\n";
        let s = parse_porcelain_v2_full(ahead_raw);
        assert_eq!(s.ahead, 3);
        assert_eq!(s.behind, 1);
        assert!(s.has_upstream);
        assert_eq!(format_sync_tag(&s).as_deref(), Some("+3 -1"));

        let no_up_raw = "# branch.oid abc123\n# branch.head feat/demo\n";
        let s2 = parse_porcelain_v2_full(no_up_raw);
        assert!(!s2.has_upstream);
        assert!(!s2.oid_initial);
        assert_eq!(format_sync_tag(&s2).as_deref(), Some("no-upstream"));

        assert_eq!(classify_remote_url(""), "no-remote");
        assert_eq!(
            classify_remote_url("https://github.com/org/repo.git"),
            "github"
        );
        assert_eq!(
            classify_remote_url("ssh://user@host/srv/git/repo.git"),
            "ssh-or-local"
        );
    }
}
