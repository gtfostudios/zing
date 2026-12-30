// Unified zero-dependency, zero-sudo security posture orchestrator for `zing sec-audit`.
// Fans out read-only secret, dependency/CVE, RustSec, and optional repo-configured
// route/auth probe checks in parallel using only Rust `std`.

use crate::ai;
use crate::config::load_project_config;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Pass,
    Warn,
    Fail,
    Skip,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Warn => "WARN",
            Status::Fail => "FAIL",
            Status::Skip => "SKIP",
        }
    }
}

struct CheckResult {
    id: &'static str,
    label: &'static str,
    status: Status,
    duration_ms: u128,
    summary: String,
    details: Vec<String>,
}

struct Options {
    dir: PathBuf,
    diff: bool,
    probe_cmd: Option<String>,
    guest_probe: bool,
    strict: bool,
    json: bool,
    ai: bool,
    top: Option<usize>,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let opts = match parse_args(args) {
        Ok(Some(o)) => o,
        Ok(None) => return ExitCode::SUCCESS,
        Err(msg) => {
            if ai_early {
                ai::eprint_err("sec-audit", &msg, None);
            } else {
                eprintln!("zing sec-audit: {msg}");
            }
            return ExitCode::from(2);
        }
    };

    if !opts.dir.is_dir() {
        if opts.ai {
            ai::eprint_err(
                "sec-audit",
                &format!("directory not found: {}", opts.dir.display()),
                None,
            );
        } else {
            eprintln!(
                "zing sec-audit: directory not found: {}",
                opts.dir.display()
            );
        }
        return ExitCode::from(2);
    }

    let t0 = Instant::now();
    let cfg = load_project_config(&opts.dir);
    let probe_cmd = opts.probe_cmd.clone().or(cfg.probe_cmd);
    let guest_probe_cmd = if opts.guest_probe {
        cfg.guest_probe_cmd
    } else {
        None
    };
    let has_cargo_lock = opts.dir.join("Cargo.lock").is_file();
    let has_deny_toml = opts.dir.join("deny.toml").is_file();

    // 1. Run independent read-only security checks concurrently.
    let mut results: Vec<CheckResult> = thread::scope(|s| {
        let mut handles = Vec::new();
        handles.push(s.spawn(|| run_gitleaks(&opts.dir, opts.diff)));
        handles.push(s.spawn(|| run_osv(&opts.dir)));
        if has_cargo_lock && !(has_deny_toml && find_tool("cargo-deny").is_some()) {
            handles.push(s.spawn(|| run_cargo_audit(&opts.dir)));
        }
        if has_deny_toml {
            handles.push(s.spawn(|| run_cargo_deny(&opts.dir)));
        }
        if let Some(ref cmd) = probe_cmd {
            let cmd_s = cmd.clone();
            let dir_p = opts.dir.clone();
            handles.push(s.spawn(move || {
                run_custom_probe(&dir_p, "routes_static", "routes (static)", &cmd_s)
            }));
        }
        if let Some(ref cmd) = guest_probe_cmd {
            let cmd_s = cmd.clone();
            let dir_p = opts.dir.clone();
            handles.push(
                s.spawn(move || run_custom_probe(&dir_p, "routes_guest", "auth (guest)", &cmd_s)),
            );
        }
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    // Keep deterministic output order matching registration above.
    let order = [
        "secrets",
        "deps_osv",
        "deps_rust",
        "policy_rust",
        "routes_static",
        "routes_guest",
    ];
    results.sort_by_key(|r| order.iter().position(|k| *k == r.id).unwrap_or(order.len()));

    let total_ms = t0.elapsed().as_millis();
    let fails = results.iter().filter(|r| r.status == Status::Fail).count();
    let warns = results.iter().filter(|r| r.status == Status::Warn).count();
    let passes = results.iter().filter(|r| r.status == Status::Pass).count();
    let skips = results.iter().filter(|r| r.status == Status::Skip).count();

    // 2. Emit compact report (AI, JSON, or human).
    if opts.ai {
        print!(
            "{}",
            render_ai_report(opts.diff, total_ms, passes, warns, fails, skips, &results, opts.top)
        );
    } else if opts.json {
        print_json(&opts.dir, total_ms, passes, warns, fails, skips, &results);
    } else {
        println!(
            "[zing sec-audit] {} ({}ms | mode: {})",
            opts.dir.display(),
            total_ms,
            if opts.diff { "diff" } else { "workspace" }
        );
        for r in &results {
            println!(
                "  [{:<4}] {:<18} {} ({}ms)",
                r.status.as_str(),
                r.label,
                r.summary,
                r.duration_ms
            );
            for d in &r.details {
                println!("         - {d}");
            }
        }
        println!("  Summary: {passes} pass, {warns} warn, {fails} fail, {skips} skip");
    }

    if fails > 0 || (opts.strict && warns > 0) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn parse_args(args: &[String]) -> Result<Option<Options>, String> {
    let mut dir: Option<PathBuf> = None;
    let mut diff = false;
    let mut probe_cmd: Option<String> = None;
    let mut guest_probe = false;
    let mut strict = false;
    let mut json = false;
    let mut ai_mode = false;
    let mut top: Option<usize> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--diff" => diff = true,
            "--probe-cmd" => {
                i += 1;
                if let Some(c) = args.get(i) {
                    probe_cmd = Some(c.clone());
                } else {
                    return Err("--probe-cmd requires a command string".into());
                }
            }
            "--guest-probe" => guest_probe = true,
            "--no-telemetry" => {}
            "--strict" => strict = true,
            "--json" => json = true,
            "--ai" => ai_mode = true,
            "--top" => {
                i += 1;
                top = Some(ai::parse_top(args.get(i)).map_err(str::to_string)?);
            }
            "-h" | "--help" | "help" => {
                eprintln!(
                    "Usage: zing sec-audit [--diff] [--probe-cmd <cmd>] [--guest-probe] [--strict] [--json | --ai] [--top <N>] [project_dir]"
                );
                return Ok(None);
            }
            s if s.starts_with('-') => return Err(format!("unknown flag '{s}'")),
            other => {
                if dir.is_some() {
                    return Err(format!("unexpected extra argument '{other}'"));
                }
                dir = Some(PathBuf::from(other));
            }
        }
        i += 1;
    }

    Ok(Some(Options {
        dir: dir.unwrap_or_else(|| PathBuf::from(".")),
        diff,
        probe_cmd,
        guest_probe,
        strict,
        json,
        ai: ai_mode,
        top,
    }))
}

/// Locate a tool on PATH, falling back to ~/.local/bin, ~/.cargo/bin, and /usr/local/bin
/// so non-login shells still discover user-installed scanners.
fn find_tool(name: &str) -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for p in env::split_paths(&path_var) {
            let cand = p.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Ok(home) = env::var("HOME") {
        let h = PathBuf::from(home);
        for rel in [".local/bin", ".cargo/bin", ".bun/bin"] {
            let cand = h.join(rel).join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for sys in ["/usr/local/bin", "/usr/bin", "/usr/sbin"] {
        let cand = PathBuf::from(sys).join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn run_gitleaks(dir: &Path, diff: bool) -> CheckResult {
    let t = Instant::now();
    let Some(bin) = find_tool("gitleaks") else {
        return CheckResult {
            id: "secrets",
            label: "secrets",
            status: Status::Skip,
            duration_ms: t.elapsed().as_millis(),
            summary: "gitleaks not installed".into(),
            details: vec![],
        };
    };

    let has_git = dir.join(".git").exists();
    let mut cmd = Command::new(bin);
    // Always redact matched secret values so findings never leak into logs or agent context.
    if diff && has_git {
        cmd.args(["protect", "--source"]).arg(dir).args([
            "--no-banner",
            "--redact",
            "--log-level",
            "error",
        ]);
    } else {
        cmd.args(["detect", "--source"]).arg(dir).args([
            "--no-git",
            "--no-banner",
            "--redact",
            "--log-level",
            "error",
        ]);
    }

    match cmd.output() {
        Ok(out) => {
            let ms = t.elapsed().as_millis();
            if out.status.success() {
                CheckResult {
                    id: "secrets",
                    label: "secrets",
                    status: Status::Pass,
                    duration_ms: ms,
                    summary: "no secrets detected".into(),
                    details: vec![],
                }
            } else {
                let text = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                let details = compact_lines(&text, 5);
                let code = out.status.code().unwrap_or(1);
                CheckResult {
                    id: "secrets",
                    label: "secrets",
                    status: Status::Fail,
                    duration_ms: ms,
                    summary: format!("gitleaks reported finding(s) (exit {code})"),
                    details,
                }
            }
        }
        Err(e) => CheckResult {
            id: "secrets",
            label: "secrets",
            status: Status::Warn,
            duration_ms: t.elapsed().as_millis(),
            summary: format!("gitleaks exec failed: {e}"),
            details: vec![],
        },
    }
}

fn run_osv(dir: &Path) -> CheckResult {
    let t = Instant::now();
    let Some(bin) = find_tool("osv-scanner") else {
        return CheckResult {
            id: "deps_osv",
            label: "deps (osv)",
            status: Status::Skip,
            duration_ms: t.elapsed().as_millis(),
            summary: "osv-scanner not installed".into(),
            details: vec![],
        };
    };

    let out = Command::new(bin)
        .args(["scan", "source", "-r", "--format", "json"])
        .arg(dir)
        .output();

    match out {
        Ok(o) => {
            let ms = t.elapsed().as_millis();
            let stdout = String::from_utf8_lossy(&o.stdout);
            let stderr = String::from_utf8_lossy(&o.stderr);
            // osv-scanner exits 128 when no supported lockfiles are found in target dir.
            if o.status.code() == Some(128) || stderr.contains("No package sources found") {
                return CheckResult {
                    id: "deps_osv",
                    label: "deps (osv)",
                    status: Status::Skip,
                    duration_ms: ms,
                    summary: "no supported lockfiles found".into(),
                    details: vec![],
                };
            }
            let vuln_count = count_occurrences(&stdout, "\"aliases\":")
                .max(count_occurrences(&stdout, "\"id\": \"GHSA-"))
                .max(count_occurrences(&stdout, "\"id\":\"GHSA-"));
            if o.status.success() {
                CheckResult {
                    id: "deps_osv",
                    label: "deps (osv)",
                    status: Status::Pass,
                    duration_ms: ms,
                    summary: "0 known CVEs across scanned lockfiles".into(),
                    details: vec![],
                }
            } else if o.status.code() == Some(1) {
                let ids = extract_json_vuln_ids(&stdout, 6);
                CheckResult {
                    id: "deps_osv",
                    label: "deps (osv)",
                    status: Status::Fail,
                    duration_ms: ms,
                    summary: format!(
                        "{} vulnerability group(s) detected",
                        if vuln_count > 0 {
                            vuln_count
                        } else {
                            ids.len().max(1)
                        }
                    ),
                    details: ids,
                }
            } else {
                CheckResult {
                    id: "deps_osv",
                    label: "deps (osv)",
                    status: Status::Warn,
                    duration_ms: ms,
                    summary: format!("osv-scanner exited {}", o.status.code().unwrap_or(-1)),
                    details: compact_lines(&stderr, 4),
                }
            }
        }
        Err(e) => CheckResult {
            id: "deps_osv",
            label: "deps (osv)",
            status: Status::Warn,
            duration_ms: t.elapsed().as_millis(),
            summary: format!("osv-scanner exec failed: {e}"),
            details: vec![],
        },
    }
}

fn run_cargo_audit(dir: &Path) -> CheckResult {
    let t = Instant::now();
    let Some(bin) = find_tool("cargo-audit") else {
        return CheckResult {
            id: "deps_rust",
            label: "deps (rustsec)",
            status: Status::Skip,
            duration_ms: t.elapsed().as_millis(),
            summary: "cargo-audit not installed".into(),
            details: vec![],
        };
    };

    let lock = dir.join("Cargo.lock");
    let out = Command::new(bin)
        .args(["audit", "--file"])
        .arg(&lock)
        .args(["--color", "never"])
        .output();

    match out {
        Ok(o) => {
            let ms = t.elapsed().as_millis();
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            if o.status.success() {
                CheckResult {
                    id: "deps_rust",
                    label: "deps (rustsec)",
                    status: Status::Pass,
                    duration_ms: ms,
                    summary: "0 RustSec advisories".into(),
                    details: vec![],
                }
            } else {
                let details: Vec<String> = combined
                    .lines()
                    .map(str::trim)
                    .filter(|l| {
                        l.starts_with("Crate:")
                            || l.starts_with("Title:")
                            || l.starts_with("ID:")
                            || l.starts_with("error:")
                    })
                    .take(6)
                    .map(String::from)
                    .collect();
                CheckResult {
                    id: "deps_rust",
                    label: "deps (rustsec)",
                    status: Status::Fail,
                    duration_ms: ms,
                    summary: "RustSec advisory finding(s)".into(),
                    details: if details.is_empty() {
                        compact_lines(&combined, 4)
                    } else {
                        details
                    },
                }
            }
        }
        Err(e) => CheckResult {
            id: "deps_rust",
            label: "deps (rustsec)",
            status: Status::Warn,
            duration_ms: t.elapsed().as_millis(),
            summary: format!("cargo-audit exec failed: {e}"),
            details: vec![],
        },
    }
}

fn run_cargo_deny(dir: &Path) -> CheckResult {
    let t = Instant::now();
    let Some(bin) = find_tool("cargo-deny") else {
        return CheckResult {
            id: "policy_rust",
            label: "policy (deny)",
            status: Status::Skip,
            duration_ms: t.elapsed().as_millis(),
            summary: "cargo-deny not installed".into(),
            details: vec![],
        };
    };

    let out = Command::new(bin)
        .current_dir(dir)
        .args(["--color", "never", "check", "advisories"])
        .output();

    match out {
        Ok(o) => {
            let ms = t.elapsed().as_millis();
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            if o.status.success() {
                CheckResult {
                    id: "policy_rust",
                    label: "policy (deny)",
                    status: Status::Pass,
                    duration_ms: ms,
                    summary: "advisories policy clean".into(),
                    details: vec![],
                }
            } else {
                CheckResult {
                    id: "policy_rust",
                    label: "policy (deny)",
                    status: Status::Fail,
                    duration_ms: ms,
                    summary: "cargo-deny policy violation(s)".into(),
                    details: compact_lines(&combined, 5),
                }
            }
        }
        Err(e) => CheckResult {
            id: "policy_rust",
            label: "policy (deny)",
            status: Status::Warn,
            duration_ms: t.elapsed().as_millis(),
            summary: format!("cargo-deny exec failed: {e}"),
            details: vec![],
        },
    }
}

fn run_custom_probe(dir: &Path, id: &'static str, label: &'static str, cmd: &str) -> CheckResult {
    let t = Instant::now();
    let out = Command::new("sh")
        .current_dir(dir)
        .args(["-c", cmd])
        .output();
    match out {
        Ok(o) => {
            let ms = t.elapsed().as_millis();
            let text = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let first = text.lines().next().unwrap_or("ok").to_string();
            let status = if o.status.success() {
                Status::Pass
            } else {
                Status::Fail
            };
            CheckResult {
                id,
                label,
                status,
                duration_ms: ms,
                summary: first,
                details: text
                    .lines()
                    .skip(1)
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .take(5)
                    .collect(),
            }
        }
        Err(e) => CheckResult {
            id,
            label,
            status: Status::Warn,
            duration_ms: t.elapsed().as_millis(),
            summary: format!("probe command failed: {e}"),
            details: vec![],
        },
    }
}

fn compact_lines(text: &str, max: usize) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(max)
        .map(|l| {
            if l.chars().count() > 160 {
                format!("{}…", l.chars().take(157).collect::<String>())
            } else {
                l.to_string()
            }
        })
        .collect()
}

fn count_occurrences(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

fn extract_json_vuln_ids(body: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    for prefix in ["\"GHSA-", "\"CVE-", "\"RUSTSEC-", "\"PYSEC-"] {
        let mut idx = 0usize;
        while out.len() < max {
            let Some(rel) = body[idx..].find(prefix) else {
                break;
            };
            idx += rel + 1;
            let id: String = body[idx..].chars().take_while(|c| *c != '"').collect();
            if !id.is_empty() && !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

fn json_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn print_json(
    dir: &Path,
    duration_ms: u128,
    passes: usize,
    warns: usize,
    fails: usize,
    skips: usize,
    results: &[CheckResult],
) {
    print!(
        "{{\"dir\":\"{}\",\"duration_ms\":{},\"summary\":{{\"pass\":{},\"warn\":{},\"fail\":{},\"skip\":{}}},\"checks\":[",
        json_esc(&dir.display().to_string()),
        duration_ms,
        passes,
        warns,
        fails,
        skips
    );
    for (i, r) in results.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        print!(
            "{{\"id\":\"{}\",\"label\":\"{}\",\"status\":\"{}\",\"duration_ms\":{},\"summary\":\"{}\",\"details\":[",
            json_esc(r.id),
            json_esc(r.label),
            r.status.as_str(),
            r.duration_ms,
            json_esc(&r.summary)
        );
        for (j, d) in r.details.iter().enumerate() {
            if j > 0 {
                print!(",");
            }
            print!("\"{}\"", json_esc(d));
        }
        print!("]}}");
    }
    println!("]}}");
}

#[allow(clippy::too_many_arguments)]
fn render_ai_report(
    diff: bool,
    total_ms: u128,
    passes: usize,
    warns: usize,
    fails: usize,
    skips: usize,
    results: &[CheckResult],
    top: Option<usize>,
) -> String {
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "sec-audit",
        &[
            ("mode", if diff { "diff" } else { "workspace" }.to_string()),
            ("pass", passes.to_string()),
            ("warn", warns.to_string()),
            ("fail", fails.to_string()),
            ("skip", skips.to_string()),
            ("ms", total_ms.to_string()),
        ],
    );
    if !results.is_empty() {
        let total = results.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(
            &mut out,
            "checks",
            shown,
            total,
            None,
            &["id", "status", "ms", "summary"],
        );
        for r in results.iter().take(shown) {
            let st = r.status.as_str().to_ascii_lowercase();
            let ms_s = r.duration_ms.to_string();
            ai::write_row(
                &mut out,
                &[(r.id, 24), (&st, 0), (&ms_s, 0), (&r.summary, ai::TEXT_CAP)],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }

    let details: Vec<(&str, &str)> = results
        .iter()
        .flat_map(|r| r.details.iter().map(move |d| (r.id, d.as_str())))
        .collect();
    if !details.is_empty() {
        let total = details.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(&mut out, "details", shown, total, None, &["id", "detail"]);
        for &(id, det) in details.iter().take(shown) {
            ai::write_row(&mut out, &[(id, 24), (det, ai::TEXT_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_audit_ai_report_emits_checks_and_details_tsv() {
        let results = vec![
            CheckResult {
                id: "secrets",
                label: "secrets",
                status: Status::Pass,
                duration_ms: 12,
                summary: "0 leaks".into(),
                details: vec![],
            },
            CheckResult {
                id: "deps_osv",
                label: "deps (osv)",
                status: Status::Fail,
                duration_ms: 40,
                summary: "2 advisories".into(),
                details: vec!["CVE-2026-0001\tin pkg".into(), "CVE-2026-0002".into()],
            },
        ];
        let out = render_ai_report(true, 45, 1, 0, 1, 0, &results, Some(1));
        assert!(
            out.starts_with("@zing cmd=sec-audit mode=diff pass=1 warn=0 fail=1 skip=0 ms=45\n")
        );
        assert!(out.contains("#checks[1/2]\tid\tstatus\tms\tsummary\n"));
        assert!(out.contains("secrets\tpass\t12\t0 leaks\n"));
        assert!(out.contains("#details[1/2]\tid\tdetail\n"));
        assert!(out.contains("deps_osv\tCVE-2026-0001 in pkg\n"));
    }
}
