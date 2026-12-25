use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const DEFAULT_MAX_BYTES: usize = 1400;

pub fn run(args: &[String]) -> ExitCode {
    let mut hook_mode = false;
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut dir_arg: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--hook" => hook_mode = true,
            "--max-bytes" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = val.max(256);
                }
            }
            "-h" | "--help" => {
                eprintln!("Usage: zing snap [--hook] [--max-bytes <N>] [dir]");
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

/// Minimal zero-dep extractor for `"workspacePaths":["/path/to/ws", ...]` from hook stdin.
fn read_workspace_from_hook_stdin() -> Option<PathBuf> {
    let mut buf = String::new();
    let _ = io::stdin().read_to_string(&mut buf);
    extract_first_workspace_path(&buf).map(PathBuf::from)
}

fn extract_first_workspace_path(json: &str) -> Option<String> {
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

fn build_snapshot(dir: &Path, max_bytes: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!("[zing snap] {}\n", dir.display()));

    // 1. Git branch + grouped dirty summary (never dumps 700 filenames)
    if let Some(branch) = run_git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]) {
        if let Some(status) = run_git(dir, &["status", "--porcelain"]) {
            let lines: Vec<&str> = status.lines().filter(|l| !l.trim().is_empty()).collect();
            if lines.is_empty() {
                out.push_str(&format!("Git: {branch} (clean)\n"));
            } else {
                let mut by_top: BTreeMap<String, usize> = BTreeMap::new();
                for line in &lines {
                    let path_part = line.get(3..).unwrap_or("").trim();
                    let top = path_part
                        .split('/')
                        .next()
                        .unwrap_or(path_part)
                        .trim_matches('"')
                        .to_string();
                    *by_top.entry(top).or_insert(0) += 1;
                }
                let mut counts: Vec<(String, usize)> = by_top.into_iter().collect();
                counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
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
                    "Git: {branch} ({} changed: {}{extra})\n",
                    lines.len(),
                    summary.join(", ")
                ));
            }
        } else {
            out.push_str(&format!("Git: {branch}\n"));
        }

        if let Some(log) = run_git(dir, &["log", "-n", "3", "--oneline"]) {
            if !log.is_empty() {
                out.push_str("Recent:\n");
                for l in log.lines() {
                    let short: String = l.chars().take(78).collect();
                    out.push_str(&format!("  {short}\n"));
                }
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

fn json_escape(s: &str) -> String {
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
}
