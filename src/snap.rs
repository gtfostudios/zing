//! Compact workspace/git snapshot (`zing snap`).
//!
//! Uses a single `git status --porcelain=v2 --branch` call (run in parallel with `git log` in
//! full mode). In `--hook` micro-pulse mode, emits `{}` (0 model tokens) when clean or non-git,
//! and a single ~25-token line only when uncommitted changes exist (unless `--full` is passed).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;

const DEFAULT_MAX_BYTES: usize = 1400;

pub fn run(args: &[String]) -> ExitCode {
    let mut hook_mode = false;
    let mut full_mode = false;
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut dir_arg: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--hook" => hook_mode = true,
            "--full" => full_mode = true,
            "--max-bytes" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = val.max(256);
                }
            }
            "-h" | "--help" => {
                eprintln!("Usage: zing snap [--hook] [--full] [--max-bytes <N>] [dir]");
                return ExitCode::SUCCESS;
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

/// Parse `git status --porcelain=v2 --branch` into `(branch, total_dirty, grouped_top_counts)`.
fn parse_porcelain_v2(raw: &str) -> (String, usize, Vec<(String, usize)>) {
    let mut branch = String::new();
    let mut total_dirty = 0usize;
    let mut by_top: BTreeMap<String, usize> = BTreeMap::new();

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            branch = rest.trim().to_string();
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
    (branch, total_dirty, counts)
}

/// Break-even micro-pulse for `SessionStart`: 0 tokens when clean or non-git; 1-line summary when dirty.
pub(crate) fn build_hook_micro_pulse(dir: &Path) -> String {
    let Some(status_raw) = run_git(dir, &["status", "--porcelain=v2", "--branch"]) else {
        return String::new();
    };
    let (branch, dirty_count, counts) = parse_porcelain_v2(&status_raw);
    if dirty_count == 0 {
        return String::new();
    }
    let summary: Vec<String> = counts
        .iter()
        .take(4)
        .map(|(k, v)| format!("{k}:{v}"))
        .collect();
    let extra = if counts.len() > 4 {
        format!(" +{}", counts.len() - 4)
    } else {
        String::new()
    };
    format!(
        "[zing snap] {branch} | {dirty_count} dirty: {}{extra}",
        summary.join(", ")
    )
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
        let (branch, dirty_count, counts) = parse_porcelain_v2(&status_raw);
        if dirty_count == 0 {
            out.push_str(&format!("Git: {branch} (clean)\n"));
        } else {
            let summary: Vec<String> = counts
                .iter()
                .take(6)
                .map(|(k, v)| format!("{k}:{v}"))
                .collect();
            let extra = if counts.len() > 6 {
                format!(" +{} more", counts.len() - 6)
            } else {
                String::new()
            };
            out.push_str(&format!(
                "Git: {branch} ({dirty_count} changed: {}{extra})\n",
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
}
