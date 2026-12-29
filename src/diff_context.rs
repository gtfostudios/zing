//! Signature-anchored, line-numbered git diff formatter (`zing diff-context`).
//!
//! Built for Antigravity 1.6.1+ (where `read_file` omits `<line>:` prefixes by default):
//! annotates each changed hunk with its exact new-file `L<start>-L<end>` range, enclosing
//! function/class signature (reusing `zing::map`), and per-line numbers for lossless review.

use crate::map::{detect_lang, extract_symbols};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const DEFAULT_UNIFIED: usize = 3;
const DEFAULT_MAX_LINES: usize = 280;

pub fn run(args: &[String]) -> ExitCode {
    let (code, out) = run_captured(args);
    if code == ExitCode::from(2) || code == ExitCode::from(1) {
        eprint!("{out}");
    } else {
        print!("{out}");
    }
    code
}

pub(crate) fn run_captured(args: &[String]) -> (ExitCode, String) {
    let mut staged = false;
    let mut rev: Option<String> = None;
    let mut unified = DEFAULT_UNIFIED;
    let mut max_lines = DEFAULT_MAX_LINES;
    let mut project_dir = PathBuf::from(".");
    let mut saw_project_dir = false;
    let mut pathspecs: Vec<String> = Vec::new();
    let mut after_double_dash = false;

    let mut i = 0;
    while i < args.len() {
        if after_double_dash {
            pathspecs.push(args[i].clone());
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "--" => after_double_dash = true,
            "--staged" | "--cached" => staged = true,
            "--rev" => {
                i += 1;
                if let Some(r) = args.get(i) {
                    rev = Some(r.clone());
                } else {
                    return (
                        ExitCode::from(2),
                        "zing diff-context: --rev requires a git revision\n".to_string(),
                    );
                }
            }
            "--unified" | "-U" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    unified = n.min(20);
                } else {
                    return (
                        ExitCode::from(2),
                        "zing diff-context: --unified requires an integer\n".to_string(),
                    );
                }
            }
            "--max-lines" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_lines = n.max(30);
                } else {
                    return (
                        ExitCode::from(2),
                        "zing diff-context: --max-lines requires an integer\n".to_string(),
                    );
                }
            }
            "-h" | "--help" => {
                return (
                    ExitCode::SUCCESS,
                    "Usage: zing diff-context [--staged] [--rev <rev>] [--unified <N>] [--max-lines <N>] [project_dir] [-- <paths...>]\n".to_string(),
                );
            }
            other if other.starts_with('-') => {
                return (
                    ExitCode::from(2),
                    format!("zing diff-context: unknown option '{other}'\n"),
                );
            }
            other => {
                if !saw_project_dir && Path::new(other).is_dir() {
                    project_dir = PathBuf::from(other);
                    saw_project_dir = true;
                } else {
                    pathspecs.push(other.to_string());
                }
            }
        }
        i += 1;
    }

    let u_flag = format!("-U{unified}");
    let mut git_args: Vec<&str> = vec!["diff", "--no-color", "--no-ext-diff", &u_flag, "--"];
    if staged {
        git_args.insert(1, "--cached");
    }
    if let Some(ref r) = rev {
        git_args.insert(1, r.as_str());
    }
    if pathspecs.is_empty() {
        // Remove trailing "--" when no pathspecs are provided
        git_args.pop();
    } else {
        for p in &pathspecs {
            git_args.push(p.as_str());
        }
    }

    let out = match Command::new("git")
        .current_dir(&project_dir)
        .args(&git_args)
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            return (
                ExitCode::from(1),
                format!("zing diff-context: failed launching git: {e}\n"),
            );
        }
    };

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return (
            ExitCode::from(1),
            format!("zing diff-context: git diff failed: {}\n", stderr.trim()),
        );
    }

    let raw_diff = String::from_utf8_lossy(&out.stdout);
    if raw_diff.trim().is_empty() {
        return (
            ExitCode::SUCCESS,
            "[zing diff-context] clean (0 diff hunks)\n".to_string(),
        );
    }

    let mut symbol_cache: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    let formatted = format_annotated_diff(&raw_diff, max_lines, |rel_path| {
        if let Some(cached) = symbol_cache.get(rel_path) {
            return cached.clone();
        }
        let syms = load_file_symbols(&project_dir, rel_path, staged);
        symbol_cache.insert(rel_path.to_string(), syms.clone());
        syms
    });

    (ExitCode::SUCCESS, formatted)
}

fn load_file_symbols(project_dir: &Path, rel_path: &str, staged: bool) -> Vec<(usize, String)> {
    let lang = detect_lang(Path::new(rel_path));
    let content = if staged {
        let spec = format!(":{rel_path}");
        Command::new("git")
            .current_dir(project_dir)
            .args(["show", &spec])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .or_else(|| fs::read_to_string(project_dir.join(rel_path)).ok())
    } else {
        fs::read_to_string(project_dir.join(rel_path)).ok()
    };

    let Some(src) = content else {
        return Vec::new();
    };
    extract_symbols(&src, lang, None)
        .into_iter()
        .map(|(ln, _indent, sig)| (ln, sig))
        .collect()
}

fn parse_hunk_new_range(header: &str) -> Option<(usize, usize)> {
    // Format: @@ -10,5 +20,8 @@ optional git context
    let after_at = header.strip_prefix("@@ ")?;
    let (ranges, _) = after_at.split_once(" @@")?;
    let plus_part = ranges.split_whitespace().find(|p| p.starts_with('+'))?;
    let nums = &plus_part[1..];
    if let Some((s, c)) = nums.split_once(',') {
        let start: usize = s.parse().ok()?;
        let count: usize = c.parse().ok()?;
        Some((start, count))
    } else {
        let start: usize = nums.parse().ok()?;
        Some((start, 1))
    }
}

fn find_enclosing_symbol(symbols: &[(usize, String)], target_line: usize) -> Option<String> {
    let mut best: Option<&(usize, String)> = None;
    for item in symbols {
        if item.0 <= target_line {
            best = Some(item);
        } else {
            break;
        }
    }
    best.map(|(ln, sig)| format!("{} [L{}]", sig, ln))
}

fn format_annotated_diff<F>(raw_diff: &str, max_lines: usize, mut get_syms: F) -> String
where
    F: FnMut(&str) -> Vec<(usize, String)>,
{
    let mut out_lines: Vec<String> = Vec::new();
    let mut current_file = String::new();
    let mut current_new_line: usize = 0;
    let mut in_hunk = false;
    let mut total_files = 0usize;
    let mut total_hunks = 0usize;
    let mut omitted_hunks = 0usize;

    for line in raw_diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            in_hunk = false;
            total_files += 1;
            // Parse `a/foo b/foo`
            current_file = rest
                .rsplit_once(" b/")
                .map(|(_, b)| b.to_string())
                .unwrap_or_else(|| rest.to_string());
            continue;
        }
        if line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("new file mode")
            || line.starts_with("deleted file mode")
        {
            if line.starts_with("new file mode") && out_lines.len() < max_lines {
                out_lines.push(format!("--- {current_file} (new file) ---"));
            } else if line.starts_with("deleted file mode") && out_lines.len() < max_lines {
                out_lines.push(format!("--- {current_file} (deleted file) ---"));
            }
            continue;
        }

        if line.starts_with("@@ ") {
            total_hunks += 1;
            if out_lines.len() >= max_lines {
                in_hunk = false;
                omitted_hunks += 1;
                continue;
            }
            if let Some((start, count)) = parse_hunk_new_range(line) {
                current_new_line = start;
                in_hunk = true;
                let end = if count == 0 { start } else { start + count - 1 };
                let syms = get_syms(&current_file);
                let enclosing = find_enclosing_symbol(&syms, start)
                    .or_else(|| {
                        line.split_once(" @@ ")
                            .map(|(_, ctx)| ctx.trim().to_string())
                            .filter(|s| !s.is_empty())
                    })
                    .unwrap_or_else(|| "top-level".to_string());
                out_lines.push(format!(
                    "=== {current_file} [L{start}-L{end}] (in: {enclosing}) ==="
                ));
            } else {
                in_hunk = false;
            }
            continue;
        }

        if !in_hunk {
            continue;
        }
        if out_lines.len() >= max_lines {
            continue;
        }

        if let Some(added) = line.strip_prefix('+') {
            out_lines.push(format!("+{current_new_line:>5}: {added}"));
            current_new_line += 1;
        } else if let Some(removed) = line.strip_prefix('-') {
            out_lines.push(format!("-     : {removed}"));
        } else if let Some(ctx) = line.strip_prefix(' ') {
            out_lines.push(format!(" {current_new_line:>5}: {ctx}"));
            current_new_line += 1;
        } else if line.starts_with('\\') {
            // `\ No newline at end of file`
        }
    }

    let mut header = format!("[zing diff-context] {total_files} file(s), {total_hunks} hunk(s)\n");
    for l in &out_lines {
        header.push_str(l);
        header.push('\n');
    }
    if out_lines.len() >= max_lines || omitted_hunks > 0 {
        header.push_str(&format!(
            "... [capped at {max_lines} lines ({omitted_hunks} hunk(s) omitted); pass --max-lines <N> or -- <path>]\n"
        ));
    }
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotates_hunk_with_exact_line_numbers_and_enclosing_symbol() {
        let sample_diff = "\
diff --git a/src/auth.rs b/src/auth.rs
index 1111111..2222222 100644
--- a/src/auth.rs
+++ b/src/auth.rs
@@ -14,3 +14,4 @@
     let ok = check_header(req);
-    if !ok { return false; }
+    if !ok {
+        return false;
+    }
";
        let syms = vec![
            (1, "pub struct AuthGuard".to_string()),
            (
                10,
                "pub fn verify_request(req: &Request) -> bool".to_string(),
            ),
            (40, "pub fn logout()".to_string()),
        ];
        let rendered = format_annotated_diff(sample_diff, 100, |_| syms.clone());
        assert!(rendered.contains("=== src/auth.rs [L14-L17] (in: pub fn verify_request(req: &Request) -> bool [L10]) ==="));
        assert!(rendered.contains("    14:     let ok = check_header(req);"));
        assert!(rendered.contains("-     :     if !ok { return false; }"));
        assert!(rendered.contains("+   15:     if !ok {"));
        assert!(rendered.contains("+   16:         return false;"));
        assert!(rendered.contains("+   17:     }"));
    }
}
