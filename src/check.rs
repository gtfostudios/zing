// Parallel lint/test gate runner with zero-dep semantic output folding (strips ANSI/spinners,
// collapses passing test suites & build progress, and deduplicates repeated diagnostics).

use crate::ai;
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
    run_named(args, "check", &[])
}

pub(crate) fn run_named(
    args: &[String],
    ai_cmd: &str,
    extra_scalars: &[(&str, String)],
) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut max_lines = DEFAULT_MAX_LINES;
    let mut raw_mode = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut cmds: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--max-bytes" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = val.max(256);
                } else {
                    if ai_early {
                        ai::eprint_err(ai_cmd, "--max-bytes requires an integer", None);
                    } else {
                        eprintln!("zing {ai_cmd}: --max-bytes requires an integer");
                    }
                    return ExitCode::from(2);
                }
            }
            "--max-lines" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_lines = val.max(5);
                } else {
                    if ai_early {
                        ai::eprint_err(ai_cmd, "--max-lines requires an integer", None);
                    } else {
                        eprintln!("zing {ai_cmd}: --max-lines requires an integer");
                    }
                    return ExitCode::from(2);
                }
            }
            "--raw" => raw_mode = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err(ai_cmd, msg, None);
                        } else {
                            eprintln!("zing {ai_cmd}: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing check [--max-bytes <N>] [--max-lines <N>] [--raw] [--ai] [--top <N>] <cmd1> [cmd2 ...]"
                );
                return ExitCode::SUCCESS;
            }
            other => cmds.push(other.to_string()),
        }
        i += 1;
    }

    if cmds.is_empty() {
        if ai_early {
            ai::eprint_err(
                ai_cmd,
                "specify at least one command",
                Some("zing check --ai \"<cmd>\""),
            );
        } else {
            eprintln!("zing check: specify at least one command");
        }
        return ExitCode::from(2);
    }

    // 1. Spawn all verification commands concurrently
    let wall_t0 = Instant::now();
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

    // 2. Join threads in deterministic command order
    let mut results: Vec<CheckResult> = Vec::with_capacity(handles.len());
    for h in handles {
        match h.join() {
            Ok(r) => results.push(r),
            Err(_) => results.push(CheckResult {
                cmd: "<panic>".to_string(),
                ok: false,
                code: -1,
                ms: 0,
                detail: "thread panic".to_string(),
            }),
        }
    }
    let wall_ms = wall_t0.elapsed().as_millis();
    let failed = results.iter().any(|r| !r.ok);

    if as_ai {
        let out = render_ai_checks(
            ai_cmd,
            extra_scalars,
            &results,
            wall_ms,
            raw_mode,
            max_lines,
            top,
        );
        print!("{out}");
        return if failed {
            ExitCode::from(1)
        } else {
            ExitCode::SUCCESS
        };
    }

    // 3. Human folded output
    let mut out = String::new();
    for r in &results {
        if r.ok {
            out.push_str(&format!("PASS ({}ms) {}\n", r.ms, r.cmd));
        } else {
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

    // 4. Enforce hard UTF-8 byte ceiling across total output using empirically validated 50/50 head+tail split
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

fn render_ai_checks(
    ai_cmd: &str,
    extra_scalars: &[(&str, String)],
    results: &[CheckResult],
    wall_ms: u128,
    raw_mode: bool,
    max_lines: usize,
    top: Option<usize>,
) -> String {
    let total = results.len();
    let pass = results.iter().filter(|r| r.ok).count();
    let fail = total - pass;
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);

    let mut scalars: Vec<(&str, String)> = extra_scalars.to_vec();
    scalars.push(("total", total.to_string()));
    scalars.push(("pass", pass.to_string()));
    scalars.push(("fail", fail.to_string()));
    scalars.push(("ms", wall_ms.to_string()));

    let mut out = String::with_capacity(128 + shown * 96);
    ai::write_header(&mut out, ai_cmd, &scalars);

    let mut err_lines: Vec<(&str, String)> = Vec::new();
    if total > 0 {
        ai::write_section(
            &mut out,
            "checks",
            shown,
            total,
            None,
            &["status", "code", "ms", "cmd", "detail"],
        );
        for r in results.iter().take(shown) {
            let folded = if r.ok || r.detail.is_empty() {
                String::new()
            } else if raw_mode {
                r.detail
                    .lines()
                    .take(max_lines)
                    .map(strip_ansi_and_cr)
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                fold_diagnostic_output(&r.detail, max_lines)
            };
            let first_line = folded.lines().next().unwrap_or("");
            if !r.ok {
                for line in folded.lines().filter(|l| !l.trim().is_empty()) {
                    err_lines.push((&r.cmd, line.to_string()));
                }
            }
            let status = if r.ok { "pass" } else { "fail" };
            let code_s = r.code.to_string();
            let ms_s = r.ms.to_string();
            ai::write_row(
                &mut out,
                &[
                    (status, 0),
                    (&code_s, 0),
                    (&ms_s, 0),
                    (&r.cmd, ai::CMD_CAP),
                    (first_line, ai::TEXT_CAP),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }

    if !err_lines.is_empty() {
        let total_errs = err_lines.len();
        let shown_errs = ai::effective_limit(top, ai::DEFAULT_TOP, total_errs);
        ai::write_section(
            &mut out,
            "errors",
            shown_errs,
            total_errs,
            None,
            &["cmd", "msg"],
        );
        for (cmd, msg) in err_lines.iter().take(shown_errs) {
            ai::write_row(&mut out, &[(cmd, ai::CMD_CAP), (msg, ai::TEXT_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total_errs.saturating_sub(shown_errs),
            &format!("--top {total_errs} | --raw"),
        );
    }

    out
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

    #[test]
    fn render_ai_checks_strips_ansi_and_emits_omission_receipt() {
        let results = vec![
            CheckResult {
                cmd: "cargo test".to_string(),
                ok: true,
                code: 0,
                ms: 42,
                detail: String::new(),
            },
            CheckResult {
                cmd: "cargo clippy".to_string(),
                ok: false,
                code: 101,
                ms: 88,
                detail: "\x1b[31merror\x1b[0m: unused\tvar\nline two".to_string(),
            },
        ];
        let out = render_ai_checks("check", &[], &results, 90, false, 10, Some(1));
        assert!(!out.contains('\x1b'));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "@zing cmd=check total=2 pass=1 fail=1 ms=90");
        assert_eq!(lines[1], "#checks[1/2]\tstatus\tcode\tms\tcmd\tdetail");
        assert_eq!(lines[2], "pass\t0\t42\tcargo test\t-");
        assert_eq!(lines[3], "> omitted=1 next=\"--top 2\"");

        let full = render_ai_checks("check", &[], &results, 90, false, 10, Some(0));
        assert!(full.contains("#checks[2/2]\tstatus\tcode\tms\tcmd\tdetail"));
        assert!(full.contains("fail\t101\t88\tcargo clippy\terror: unused var"));
        assert!(full.contains("#errors[2/2]\tcmd\tmsg"));
    }
}
