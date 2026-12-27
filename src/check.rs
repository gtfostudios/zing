// Parallel lint/test gate runner with zero-dep semantic output folding (strips ANSI/spinners,
// collapses passing test suites & build progress, and deduplicates repeated diagnostics).

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::thread;
use std::time::Instant;

const DEFAULT_MAX_BYTES: usize = 4096;
const DEFAULT_MAX_LINES: usize = 30;

struct CheckResult {
    cmd: String,
    ok: bool,
    code: i32,
    ms: u128,
    detail: String,
}

pub fn run(args: &[String]) -> ExitCode {
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut max_lines = DEFAULT_MAX_LINES;
    let mut raw_mode = false;
    let mut cmds: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--max-bytes" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = val.max(256);
                } else {
                    eprintln!("zing check: --max-bytes requires an integer");
                    return ExitCode::from(2);
                }
            }
            "--max-lines" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_lines = val.max(5);
                } else {
                    eprintln!("zing check: --max-lines requires an integer");
                    return ExitCode::from(2);
                }
            }
            "--raw" => raw_mode = true,
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing check [--max-bytes <N>] [--max-lines <N>] [--raw] <cmd1> [cmd2 ...]"
                );
                return ExitCode::SUCCESS;
            }
            other => cmds.push(other.to_string()),
        }
        i += 1;
    }

    if cmds.is_empty() {
        eprintln!("zing check: specify at least one command");
        return ExitCode::from(2);
    }

    // 1. Spawn all verification commands concurrently
    let handles: Vec<_> = cmds
        .into_iter()
        .map(|cmd| {
            thread::spawn(move || {
                let t0 = Instant::now();
                let res = Command::new("sh").arg("-c").arg(&cmd).output();
                let ms = t0.elapsed().as_millis();
                match res {
                    Ok(output) => {
                        let ok = output.status.success();
                        let code = output.status.code().unwrap_or(-1);
                        let detail = if ok {
                            String::new()
                        } else {
                            let mut combined = String::new();
                            let stderr = String::from_utf8_lossy(&output.stderr);
                            let stdout = String::from_utf8_lossy(&output.stdout);
                            if !stderr.trim().is_empty() {
                                combined.push_str(stderr.trim());
                            }
                            if !stdout.trim().is_empty() {
                                if !combined.is_empty() {
                                    combined.push('\n');
                                }
                                combined.push_str(stdout.trim());
                            }
                            combined
                        };
                        CheckResult {
                            cmd,
                            ok,
                            code,
                            ms,
                            detail,
                        }
                    }
                    Err(e) => CheckResult {
                        cmd,
                        ok: false,
                        code: -1,
                        ms,
                        detail: format!("spawn error: {e}"),
                    },
                }
            })
        })
        .collect();

    // 2. Join threads in deterministic command order and fold noisy diagnostics
    let mut out = String::new();
    let mut failed = false;

    for h in handles {
        let r = match h.join() {
            Ok(r) => r,
            Err(_) => {
                failed = true;
                out.push_str("FAIL (thread panic)\n");
                continue;
            }
        };
        if r.ok {
            out.push_str(&format!("PASS ({}ms) {}\n", r.ms, r.cmd));
        } else {
            failed = true;
            out.push_str(&format!("FAIL [{}] ({}ms) {}\n", r.code, r.ms, r.cmd));
            if !r.detail.is_empty() {
                let formatted = if raw_mode {
                    r.detail
                        .lines()
                        .take(max_lines)
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    fold_diagnostic_output(&r.detail, max_lines)
                };
                for line in formatted.lines() {
                    out.push_str("  ");
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
    }

    // 3. Enforce hard UTF-8 byte ceiling across total output using empirically validated 50/50 head+tail split
    if out.len() > max_bytes {
        let spill = env::temp_dir().join(format!("zing-check-{}.log", std::process::id()));
        let spill_ref = fs::write(&spill, &out).ok().map(|()| spill.as_path());
        out = truncate_head_tail_utf8(&out, max_bytes, 50, spill_ref);
    }

    print!("{out}");
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Truncate UTF-8 text keeping `head_pct` at the start and the remainder at the end.
/// Writes no files itself; when `spill_path` is provided, includes it in the middle marker.
pub(crate) fn truncate_head_tail_utf8(
    s: &str,
    max_bytes: usize,
    head_pct: usize,
    spill_path: Option<&Path>,
) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let total_lines = s.lines().count();
    let pct = head_pct.min(100);
    let spill_note = spill_path
        .map(|p| format!("; full log: {}", p.display()))
        .unwrap_or_default();
    let est_marker = format!(
        "\n... [{}B / {total_lines}L truncated{spill_note}] ...\n",
        s.len()
    );
    let Some(avail) = max_bytes.checked_sub(est_marker.len()) else {
        let mut end = max_bytes;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        return s[..end].to_string();
    };
    let head_budget = (avail * pct) / 100;
    let tail_budget = avail - head_budget;

    let mut head_end = head_budget.min(s.len());
    while head_end > 0 && !s.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = s.len().saturating_sub(tail_budget).max(head_end);
    while tail_start < s.len() && !s.is_char_boundary(tail_start) {
        tail_start += 1;
    }

    let omitted_bytes = tail_start.saturating_sub(head_end);
    let omitted_lines = s[head_end..tail_start].lines().count();
    let marker = format!("\n... [{omitted_bytes}B / {omitted_lines}L truncated{spill_note}] ...\n");
    let mut out = String::with_capacity(head_end + marker.len() + (s.len() - tail_start));
    out.push_str(&s[..head_end]);
    out.push_str(&marker);
    out.push_str(&s[tail_start..]);
    out
}

/// Strip ANSI CSI/OSC escape codes and resolve `\r` terminal spinner overwrites.
pub(crate) fn strip_ansi_and_cr(line: &str) -> String {
    let active_seg = if line.contains('\r') {
        line.split('\r')
            .rfind(|seg| !seg.trim().is_empty())
            .unwrap_or("")
    } else {
        line
    };

    let bytes = active_seg.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                // CSI: ESC [ params final_byte (0x40..=0x7E)
                i += 2;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                i += 1;
                continue;
            } else if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                // OSC: ESC ] ... BEL or ESC \
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).trim_end().to_string()
}

fn is_noise_or_passing_line(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }
    // Cargo / Rustc / Gradle / CMake build progress boilerplate
    const PROGRESS_PREFIXES: &[&str] = &[
        "Compiling ",
        "Checking ",
        "Downloading ",
        "Downloaded ",
        "Updating crates.io",
        "Blocking waiting for file lock",
        "Finished `dev`",
        "Finished `test`",
        "Finished `release`",
        "Running unittests ",
        "Doc-tests ",
        "--- PASS:",
        "PASS ",
        "✓ ",
        "✔ ",
    ];
    if PROGRESS_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
        return true;
    }
    if (trimmed.starts_with("ok  \t")
        || trimmed.starts_with("ok \t")
        || trimmed.starts_with("?\t")
        || trimmed.starts_with("?   \t"))
        && !trimmed.contains("FAIL")
    {
        return true;
    }
    if trimmed.starts_with("test ")
        && (trimmed.ends_with(" ... ok") || trimmed.ends_with(" ... ignored"))
    {
        return true;
    }
    if trimmed.starts_with("> Task :")
        && (trimmed.ends_with("UP-TO-DATE")
            || trimmed.ends_with("FROM-CACHE")
            || trimmed.ends_with("NO-SOURCE")
            || trimmed.ends_with("SKIPPED"))
    {
        return true;
    }
    if trimmed.starts_with('[')
        && trimmed.contains("%] Building ")
        && !trimmed.to_ascii_lowercase().contains("error")
    {
        return true;
    }
    if trimmed.ends_with(" PASSED") && !trimmed.contains("FAILED") {
        return true;
    }
    false
}

fn is_high_priority_diagnostic(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("error")
        || lower.contains(" error:")
        || lower.contains("error[")
        || lower.starts_with("fail")
        || lower.contains(" failed")
        || lower.starts_with("panic")
        || lower.contains("panicked at")
        || lower.starts_with("traceback ")
        || lower.contains("assertionerror")
        || lower.contains("exception:")
        || lower.starts_with("fatal:")
        || lower.starts_with("warning:")
        || lower.contains(" warning:")
        || trimmed.starts_with("--> ")
        || trimmed.starts_with("E   ")
    {
        return true;
    }
    // Match `path/file.ext:12:3:` compiler diagnostic headers
    let bytes = trimmed.as_bytes();
    for idx in 1..bytes.len().saturating_sub(3) {
        if bytes[idx] == b':' && bytes[idx + 1].is_ascii_digit() {
            let prefix = &trimmed[..idx];
            if !prefix.contains(' ') && prefix.contains('.') {
                return true;
            }
        }
    }
    false
}

/// Fold build/test output into high-signal, deduplicated failure diagnostics.
pub(crate) fn fold_diagnostic_output(raw: &str, max_lines: usize) -> String {
    let mut cleaned: Vec<String> = Vec::new();
    let mut folded_noise = 0usize;

    for raw_ln in raw.lines() {
        let clean = strip_ansi_and_cr(raw_ln);
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_noise_or_passing_line(trimmed) {
            folded_noise += 1;
            continue;
        }
        cleaned.push(clean);
    }

    let has_priority = cleaned
        .iter()
        .any(|ln| is_high_priority_diagnostic(ln.trim()));
    let mut selected: Vec<String> = Vec::new();
    if has_priority {
        let mut context_budget = 0usize;
        for ln in cleaned {
            if is_high_priority_diagnostic(ln.trim()) {
                selected.push(ln);
                context_budget = 3;
            } else if context_budget > 0 {
                selected.push(ln);
                context_budget -= 1;
            } else {
                folded_noise += 1;
            }
        }
    } else {
        selected = cleaned;
    }

    // Deduplicate identical diagnostic lines while preserving first-seen order
    let mut order: Vec<String> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for ln in selected {
        let key = ln.trim().to_string();
        let entry = counts.entry(key.clone()).or_insert(0);
        if *entry == 0 {
            order.push(ln);
        }
        *entry += 1;
    }

    let total_unique = order.len();
    let mut out_lines: Vec<String> = Vec::new();
    for ln in order.into_iter().take(max_lines) {
        let c = counts.get(ln.trim()).copied().unwrap_or(1);
        if c > 1 {
            out_lines.push(format!("{ln} (x{c})"));
        } else {
            out_lines.push(ln);
        }
    }
    if total_unique > max_lines {
        out_lines.push(format!(
            "... (+{} more diagnostic lines; pass --max-lines or --raw)",
            total_unique - max_lines
        ));
    }
    if folded_noise > 0 {
        out_lines.push(format!("(folded {folded_noise} passing/progress lines)"));
    }
    out_lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_pass_and_fail() {
        let ok = run(&["true".to_string(), "echo ok".to_string()]);
        assert_eq!(ok, ExitCode::SUCCESS);
        let bad = run(&["false".to_string()]);
        assert_eq!(bad, ExitCode::from(1));
    }

    #[test]
    fn strips_ansi_and_cr_spinners() {
        let raw = "10% [==>   ]\r50% [====> ]\r\x1b[31merror[E0308]\x1b[0m: mismatched types";
        assert_eq!(strip_ansi_and_cr(raw), "error[E0308]: mismatched types");
    }

    #[test]
    fn folds_passing_tests_and_deduplicates_warnings() {
        let noisy = "\
   Compiling app v0.1.0 (/tmp/app)
test alpha ... ok
test beta ... ok
warning: unused import `std::fmt`
warning: unused import `std::fmt`
warning: unused import `std::fmt`
test gamma ... FAILED
thread 'gamma' panicked at src/lib.rs:42:5:
assertion `left == right` failed
  left: 1
 right: 2
";
        let folded = fold_diagnostic_output(noisy, 30);
        assert!(!folded.contains("Compiling app"));
        assert!(!folded.contains("test alpha ... ok"));
        assert!(folded.contains("warning: unused import `std::fmt` (x3)"));
        assert!(folded.contains("panicked at src/lib.rs:42:5:"));
        assert!(folded.contains("assertion `left == right` failed"));
        assert!(folded.contains("(folded 3 passing/progress lines)"));
    }

    #[test]
    fn truncates_head_tail_utf8_safely_and_preserves_final_error() {
        let mut raw = String::from("HEADER_LINE_0\n");
        for i in 0..40 {
            raw.push_str(&format!("middle box ─🚀 line {i}\n"));
        }
        raw.push_str("error[E0308]: final root cause at src/main.rs:99:5\n");

        let spill = env::temp_dir().join("zing-check-trunc-test.log");
        fs::write(&spill, &raw).unwrap();
        let trunc = truncate_head_tail_utf8(&raw, 420, 50, Some(&spill));
        let disk = fs::read_to_string(&spill).unwrap();
        let _ = fs::remove_file(&spill);

        assert_eq!(disk, raw);
        assert!(trunc.len() <= 440);
        assert!(trunc.contains("HEADER_LINE_0"));
        assert!(trunc.contains("error[E0308]: final root cause at src/main.rs:99:5"));
        assert!(trunc.contains("zing-check-trunc-test.log"));
    }
}
