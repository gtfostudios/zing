// Fast, zero-dependency Flutter UI, responsive & mobile layout static auditor (`zing flutter-audit`).
// Static Flutter/Dart UI, responsive layout, and custom rule-file auditor (`zing flutter-audit`).
// `// ui-audit: ignore <RULE_ID> — <reason>` override governance and optional JSON output.

use crate::ai;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".dart_tool",
    "build",
    "android",
    "ios",
    "linux",
    "macos",
    "windows",
    "web",
    "test",
    "node_modules",
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Severity {
    Error,
    Warn,
    Info,
}

impl Severity {
    fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warn => "warn",
            Severity::Info => "info",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Severity::Error => "ERROR",
            Severity::Warn => "WARN",
            Severity::Info => "INFO",
        }
    }
}

#[derive(Clone, Debug)]
struct Finding {
    rule_id: &'static str,
    severity: Severity,
    file: String,
    line: usize,
    message: &'static str,
    snippet: String,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut targets: Vec<PathBuf> = Vec::new();
    let mut include_info = false;
    let mut strict = false;
    let mut as_json = false;
    let mut as_ai = false;
    let mut diff_only = false;
    let mut max_per_rule: usize = 5;
    let mut ai_top: Option<usize> = None;
    let mut show_all = false;

    // 1. Parse CLI flags
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            "--info" => include_info = true,
            "--strict" => strict = true,
            "--json" => as_json = true,
            "--ai" => as_ai = true,
            "--diff" => diff_only = true,
            "--all" => show_all = true,
            "--top" => {
                i += 1;
                if let Some(v) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    ai_top = Some(v);
                    if v > 0 {
                        max_per_rule = v;
                    }
                } else {
                    if ai_early {
                        ai::eprint_err(
                            "flutter-audit",
                            "--top requires a non-negative integer (0 = all)",
                            None,
                        );
                    } else {
                        eprintln!("zing flutter-audit: --top requires a positive integer");
                    }
                    return ExitCode::from(2);
                }
            }
            "--rules" => {
                // Reserved for external rules path validation (currently built-in + config/flutter-ui-audit-rules.json check)
                i += 1;
                if let Some(p) = args.get(i) {
                    if !Path::new(p).exists() {
                        if ai_early {
                            ai::eprint_err(
                                "flutter-audit",
                                &format!("rules file not found: {p}"),
                                None,
                            );
                        } else {
                            eprintln!("zing flutter-audit: rules file not found: {p}");
                        }
                        return ExitCode::from(2);
                    }
                } else {
                    if ai_early {
                        ai::eprint_err("flutter-audit", "--rules requires a path", None);
                    } else {
                        eprintln!("zing flutter-audit: --rules requires a path");
                    }
                    return ExitCode::from(2);
                }
            }
            other if other.starts_with('-') => {
                if ai_early {
                    ai::eprint_err(
                        "flutter-audit",
                        &format!("unknown flag '{other}'"),
                        Some("run 'zing flutter-audit --help'"),
                    );
                } else {
                    eprintln!("zing flutter-audit: unknown flag '{other}'");
                }
                return ExitCode::from(2);
            }
            path => targets.push(PathBuf::from(path)),
        }
        i += 1;
    }

    let started = Instant::now();
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    if targets.is_empty() {
        let default_ui = root.join("lib").join("ui");
        if default_ui.exists() {
            targets.push(default_ui);
        } else {
            let default_lib = root.join("lib");
            if default_lib.exists() {
                targets.push(default_lib);
            } else {
                targets.push(root.clone());
            }
        }
    }

    // 2. Collect Dart files (optionally restricted to git diff changed files)
    let mut files = Vec::new();
    for t in &targets {
        collect_dart_files(t, &mut files);
    }
    files.sort();
    files.dedup();

    if diff_only {
        let changed = git_changed_dart_files(&root);
        files.retain(|f| {
            let rel = rel_path(&root, f);
            changed.contains(&rel)
        });
    }

    // 3. Scan every file
    let mut findings: Vec<Finding> = Vec::new();
    let mut active_overrides: usize = 0;

    for file in &files {
        let rel = rel_path(&root, file);
        let Ok(content) = fs::read_to_string(file) else {
            continue;
        };
        audit_dart_file(&rel, &content, &mut findings, &mut active_overrides);
    }

    if !include_info {
        findings.retain(|f| f.severity != Severity::Info);
    }

    findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.rule_id.cmp(b.rule_id))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });

    let elapsed_ms = started.elapsed().as_millis();
    let errors = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warns = findings
        .iter()
        .filter(|f| f.severity == Severity::Warn)
        .count();
    let infos = findings
        .iter()
        .filter(|f| f.severity == Severity::Info)
        .count();

    // 4. Emit AI-compact, JSON, or text scorecard
    if as_ai {
        let effective_top = if show_all && ai_top.is_none() {
            Some(0)
        } else {
            ai_top
        };
        print!(
            "{}",
            render_ai_flutter(
                files.len(),
                elapsed_ms,
                errors,
                warns,
                infos,
                active_overrides,
                &findings,
                effective_top,
            )
        );
    } else if as_json {
        print_json(
            files.len(),
            elapsed_ms,
            errors,
            warns,
            infos,
            active_overrides,
            &findings,
        );
    } else {
        print_text(
            files.len(),
            elapsed_ms,
            errors,
            warns,
            infos,
            active_overrides,
            &findings,
            if show_all { usize::MAX } else { max_per_rule },
        );
    }

    if errors > 0 || (strict && warns > 0) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn print_help() {
    eprintln!(
        "\
USAGE:
  zing flutter-audit [--diff] [--info] [--strict] [--all] [--top N] [--json | --ai] [--rules <file>] [dir_or_file...]

RULES:
  FL-RAW-SEARCH-FIELD     Ad-hoc search TextField instead of StandardSearchBar
  FL-FIXED-WIDE-WIDTH     Hardcoded width >= 340dp without responsive constraints
  FL-NEGATIVE-POSITIONED  Negative Positioned offset <= -16dp (mobile overlap risk)
  FL-LARGE-UNBOUNDED-TEXT Large Text (fontSize >= 20) missing maxLines/overflow
  FL-ROW-ACTION-SQUEEZE   AppActionButton in horizontal Row without compact branching
  FL-WIDE-DIALOG-INSET    Dialog insetPadding horizontal >= 24dp without compact check
  FL-HANDLE-NO-ELLIPSIS   Handle/displayName Text missing overflow/maxLines
  FL-TYPE-FLOOR           (--info) Sub-10.5px typography
  FL-SMALL-TAP-TARGET     (--info) Icon action button < 28dp
  FL-INVALID-OVERRIDE     Bare `ui-audit: ignore` without RULE_ID and >=8-char reason

OVERRIDE SYNTAX:
  // ui-audit: ignore <RULE_ID> — <reason >= 8 chars>"
    );
}

fn collect_dart_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        if path.extension().and_then(|e| e.to_str()) == Some("dart") {
            out.push(path.to_path_buf());
        }
        return;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if p.is_dir() {
            if SKIP_DIRS.contains(&name_str.as_ref()) || name_str.starts_with('.') {
                continue;
            }
            collect_dart_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("dart")
            && !name_str.ends_with(".g.dart")
            && !name_str.ends_with(".freezed.dart")
        {
            out.push(p);
        }
    }
}

fn git_changed_dart_files(root: &Path) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for args in [
        &["diff", "--name-only", "HEAD"][..],
        &["ls-files", "--others", "--exclude-standard"][..],
    ] {
        if let Ok(out) = Command::new("git").args(args).current_dir(root).output() {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let trimmed = line.trim();
                    if trimmed.ends_with(".dart") {
                        set.insert(trimmed.to_string());
                    }
                }
            }
        }
    }
    set
}

fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Parses `// ui-audit: ignore <RULE_ID> — <reason>` on the same or previous line.
fn parse_override(line: &str) -> Option<Result<String, ()>> {
    let idx = line.find("ui-audit:")?;
    let rest = line[idx + "ui-audit:".len()..].trim_start();
    if !rest.starts_with("ignore") {
        return None;
    }
    let after_ignore = rest["ignore".len()..].trim_start();
    if after_ignore.is_empty() {
        return Some(Err(()));
    }
    let mut parts = after_ignore.splitn(2, |c: char| c.is_whitespace());
    let rule_id = parts.next().unwrap_or("").trim();
    let remainder = parts.next().unwrap_or("").trim();
    if !rule_id.starts_with("FL-") {
        return Some(Err(()));
    }
    let reason = remainder
        .trim_start_matches('—')
        .trim_start_matches("--")
        .trim_start_matches('-')
        .trim();
    if reason.chars().count() < 8 {
        return Some(Err(()));
    }
    Some(Ok(rule_id.to_string()))
}

fn line_has_override(lines: &[&str], idx: usize, rule_id: &str) -> bool {
    if let Some(Ok(r)) = parse_override(lines[idx]) {
        if r == rule_id {
            return true;
        }
    }
    if idx > 0 {
        if let Some(Ok(r)) = parse_override(lines[idx - 1]) {
            if r == rule_id {
                return true;
            }
        }
    }
    false
}

fn window_text(lines: &[&str], start: usize, end_inclusive: usize) -> String {
    let s = start.min(lines.len().saturating_sub(1));
    let e = end_inclusive.min(lines.len().saturating_sub(1));
    if lines.is_empty() || s > e {
        return String::new();
    }
    lines[s..=e].join("\n")
}

/// Extracts the numeric literal following a key like `width:` or `fontSize:`.
fn extract_number_after(line: &str, key: &str) -> Option<f64> {
    let mut search_from = 0;
    while let Some(pos) = line[search_from..].find(key) {
        let abs = search_from + pos;
        // Require word boundary before key (not `maxWidth:` when looking for `width:`)
        let prev_ok = abs == 0
            || !line[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
        let after = &line[abs + key.len()..];
        search_from = abs + key.len();
        if !prev_ok {
            continue;
        }
        let trimmed = after.trim_start();
        let num_str: String = trimmed
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
            .collect();
        if !num_str.is_empty() {
            if let Ok(val) = num_str.parse::<f64>() {
                return Some(val);
            }
        }
    }
    None
}

fn audit_dart_file(
    rel: &str,
    content: &str,
    findings: &mut Vec<Finding>,
    active_overrides: &mut usize,
) {
    let lines: Vec<&str> = content.lines().collect();
    let is_search_bar_def = rel.ends_with("standard_search_bar.dart");

    for (idx, &line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();

        // Check override syntax first (including inside comments)
        if let Some(res) = parse_override(line) {
            match res {
                Ok(_) => *active_overrides += 1,
                Err(()) => findings.push(Finding {
                    rule_id: "FL-INVALID-OVERRIDE",
                    severity: Severity::Error,
                    file: rel.to_string(),
                    line: line_no,
                    message: "Override must follow `// ui-audit: ignore FL-<RULE> — <reason >= 8 chars>`.",
                    snippet: truncate_snippet(trimmed),
                }),
            }
        }

        if trimmed.starts_with("//") || trimmed.starts_with("///") || trimmed.starts_with('*') {
            continue;
        }

        // Rule 1: FL-RAW-SEARCH-FIELD
        if !is_search_bar_def && (line.contains("TextField(") || line.contains("TextFormField(")) {
            let win = window_text(&lines, idx, idx + 14);
            let looks_like_search = (win.contains("hintText:")
                && win.to_lowercase().contains("search"))
                || win.contains("AppIcons.search")
                || win.contains("Icons.search");
            if looks_like_search && !line_has_override(&lines, idx, "FL-RAW-SEARCH-FIELD") {
                findings.push(Finding {
                    rule_id: "FL-RAW-SEARCH-FIELD",
                    severity: Severity::Error,
                    file: rel.to_string(),
                    line: line_no,
                    message: "Ad-hoc search TextField found; use StandardSearchBar for canonical 36px design parity.",
                    snippet: truncate_snippet(trimmed),
                });
            }
        }

        // Rule 2: FL-FIXED-WIDE-WIDTH
        if let Some(w) = extract_number_after(line, "width:") {
            if w >= 340.0
                && !line.contains("maxWidth")
                && !line.contains("minWidth")
                && !line.contains("MediaQuery")
                && !line.contains("constraints")
            {
                let win = window_text(&lines, idx.saturating_sub(3), idx + 2);
                if !win.contains("ConstrainedBox")
                    && !win.contains("BoxConstraints")
                    && !line_has_override(&lines, idx, "FL-FIXED-WIDE-WIDTH")
                {
                    findings.push(Finding {
                        rule_id: "FL-FIXED-WIDE-WIDTH",
                        severity: if w >= 420.0 {
                            Severity::Error
                        } else {
                            Severity::Warn
                        },
                        file: rel.to_string(),
                        line: line_no,
                        message: "Hardcoded width >= 340dp without ConstrainedBox/MediaQuery risks 360dp phone overflow.",
                        snippet: truncate_snippet(trimmed),
                    });
                }
            }
        }

        // Rule 3: FL-NEGATIVE-POSITIONED
        for key in ["top:", "bottom:", "left:", "right:"] {
            if let Some(v) = extract_number_after(line, key) {
                if v <= -16.0 {
                    let win = window_text(&lines, idx.saturating_sub(4), idx);
                    if win.contains("Positioned(")
                        && !line_has_override(&lines, idx, "FL-NEGATIVE-POSITIONED")
                    {
                        findings.push(Finding {
                            rule_id: "FL-NEGATIVE-POSITIONED",
                            severity: Severity::Warn,
                            file: rel.to_string(),
                            line: line_no,
                            message: "Negative Positioned offset <= -16dp risks overlap on compact mobile viewports.",
                            snippet: truncate_snippet(trimmed),
                        });
                        break;
                    }
                }
            }
        }

        // Rule 4: FL-LARGE-UNBOUNDED-TEXT & FL-TYPE-FLOOR
        if let Some(fs) = extract_number_after(line, "fontSize:") {
            if fs >= 20.0 {
                let win = window_text(&lines, idx.saturating_sub(6), idx + 6);
                let low = win.to_lowercase();
                if !low.contains("emoji")
                    && !low.contains("icon")
                    && !win.contains("overflow")
                    && !win.contains("maxLines")
                    && !line_has_override(&lines, idx, "FL-LARGE-UNBOUNDED-TEXT")
                {
                    findings.push(Finding {
                        rule_id: "FL-LARGE-UNBOUNDED-TEXT",
                        severity: Severity::Warn,
                        file: rel.to_string(),
                        line: line_no,
                        message: "Large Text (fontSize >= 20) missing maxLines or TextOverflow.ellipsis.",
                        snippet: truncate_snippet(trimmed),
                    });
                }
            } else if fs > 0.0 && fs < 10.5 {
                let win = window_text(&lines, idx.saturating_sub(4), idx + 4);
                let low = win.to_lowercase();
                if !low.contains("'live'")
                    && !low.contains("\"live\"")
                    && !low.contains("badge")
                    && !line_has_override(&lines, idx, "FL-TYPE-FLOOR")
                {
                    findings.push(Finding {
                        rule_id: "FL-TYPE-FLOOR",
                        severity: Severity::Info,
                        file: rel.to_string(),
                        line: line_no,
                        message: "Sub-10.5px fontSize may be hard to read on Android phones.",
                        snippet: truncate_snippet(trimmed),
                    });
                }
            }
        }

        // Rule 5: FL-ROW-ACTION-SQUEEZE
        if line.contains("AppActionButton(") {
            let before = window_text(&lines, idx.saturating_sub(18), idx);
            let after = window_text(&lines, idx, idx + 10);
            if before.contains("Row(")
                && !before.contains("isCompact")
                && !before.contains("isMobile")
                && !before.contains("isNarrow")
                && !before.contains("< 600")
                && !before.contains("< 520")
                && !after.contains("expand: true")
                && !line_has_override(&lines, idx, "FL-ROW-ACTION-SQUEEZE")
            {
                findings.push(Finding {
                    rule_id: "FL-ROW-ACTION-SQUEEZE",
                    severity: Severity::Warn,
                    file: rel.to_string(),
                    line: line_no,
                    message: "AppActionButton in horizontal Row without compact/mobile branching.",
                    snippet: truncate_snippet(trimmed),
                });
            }
        }

        // Rule 6: FL-WIDE-DIALOG-INSET
        if line.contains("insetPadding:") {
            let win = window_text(&lines, idx, idx + 2);
            if let Some(h) = extract_number_after(&win, "horizontal:") {
                if h >= 24.0
                    && !win.contains('?')
                    && !line_has_override(&lines, idx, "FL-WIDE-DIALOG-INSET")
                {
                    findings.push(Finding {
                        rule_id: "FL-WIDE-DIALOG-INSET",
                        severity: Severity::Warn,
                        file: rel.to_string(),
                        line: line_no,
                        message: "Dialog insetPadding horizontal >= 24dp without compact mobile branching.",
                        snippet: truncate_snippet(trimmed),
                    });
                }
            }
        }

        // Rule 7: FL-HANDLE-NO-ELLIPSIS
        if line.contains("Text(")
            && (line.contains(".handle") || line.contains("displayName"))
            && !line.contains("RichText")
        {
            let win = window_text(&lines, idx, idx + 7);
            if !win.contains("overflow:")
                && !win.contains("maxLines:")
                && !line_has_override(&lines, idx, "FL-HANDLE-NO-ELLIPSIS")
            {
                findings.push(Finding {
                    rule_id: "FL-HANDLE-NO-ELLIPSIS",
                    severity: Severity::Warn,
                    file: rel.to_string(),
                    line: line_no,
                    message: "Handle/displayName Text widget missing overflow/maxLines guard.",
                    snippet: truncate_snippet(trimmed),
                });
            }
        }

        // Rule 8: FL-SMALL-TAP-TARGET (--info)
        if line.contains("AppIconActionButton(") {
            let win = window_text(&lines, idx, idx + 5);
            if let Some(sz) = extract_number_after(&win, "size:") {
                if sz < 28.0 && !line_has_override(&lines, idx, "FL-SMALL-TAP-TARGET") {
                    findings.push(Finding {
                        rule_id: "FL-SMALL-TAP-TARGET",
                        severity: Severity::Info,
                        file: rel.to_string(),
                        line: line_no,
                        message: "AppIconActionButton size < 28dp may be cramped on touch screens.",
                        snippet: truncate_snippet(trimmed),
                    });
                }
            }
        }
    }
}

fn truncate_snippet(s: &str) -> String {
    let clean: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = clean.chars().take(105).collect();
    if clean.chars().count() > 105 {
        out.push_str("...");
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn print_text(
    files_scanned: usize,
    elapsed_ms: u128,
    errors: usize,
    warns: usize,
    infos: usize,
    active_overrides: usize,
    findings: &[Finding],
    max_per_rule: usize,
) {
    println!(
        "[zing flutter-audit] {files_scanned} Dart files scanned in {elapsed_ms}ms | errors={errors} warns={warns} infos={infos} overrides={active_overrides}"
    );
    if findings.is_empty() {
        println!("  Status: CLEAN");
        return;
    }

    let mut by_rule: BTreeMap<(&'static str, Severity), Vec<&Finding>> = BTreeMap::new();
    for f in findings {
        by_rule.entry((f.rule_id, f.severity)).or_default().push(f);
    }

    for ((rule, sev), list) in by_rule {
        println!("  [{}] {} ({} hits)", sev.tag(), rule, list.len());
        for f in list.iter().take(max_per_rule) {
            println!("    {}:{} — {}", f.file, f.line, f.snippet);
        }
        if list.len() > max_per_rule {
            println!(
                "    ... and {} more (pass --all to inspect all)",
                list.len() - max_per_rule
            );
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn print_json(
    files_scanned: usize,
    elapsed_ms: u128,
    errors: usize,
    warns: usize,
    infos: usize,
    active_overrides: usize,
    findings: &[Finding],
) {
    print!(
        "{{\"filesScanned\":{files_scanned},\"elapsedMs\":{elapsed_ms},\"errors\":{errors},\"warns\":{warns},\"infos\":{infos},\"overrides\":{active_overrides},\"findings\":["
    );
    for (idx, f) in findings.iter().enumerate() {
        if idx > 0 {
            print!(",");
        }
        print!(
            "{{\"ruleId\":\"{}\",\"severity\":\"{}\",\"file\":\"{}\",\"line\":{},\"message\":\"{}\",\"snippet\":\"{}\"}}",
            json_escape(f.rule_id),
            f.severity.as_str(),
            json_escape(&f.file),
            f.line,
            json_escape(f.message),
            json_escape(&f.snippet),
        );
    }
    println!("]}}");
}

#[allow(clippy::too_many_arguments)]
fn render_ai_flutter(
    files: usize,
    elapsed_ms: u128,
    errors: usize,
    warns: usize,
    infos: usize,
    overrides: usize,
    findings: &[Finding],
    top: Option<usize>,
) -> String {
    let total = findings.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "flutter-audit",
        &[
            ("files", files.to_string()),
            ("errors", errors.to_string()),
            ("warns", warns.to_string()),
            ("infos", infos.to_string()),
            ("overrides", overrides.to_string()),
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
            &["sev", "rule", "file", "line", "msg"],
        );
        for f in findings.iter().take(shown) {
            let sev = match f.severity {
                Severity::Error => "error",
                Severity::Warn => "warn",
                Severity::Info => "info",
            };
            let line_s = f.line.to_string();
            ai::write_row(
                &mut out,
                &[
                    (sev, 0),
                    (f.rule_id, 32),
                    (&f.file, ai::PATH_CAP),
                    (&line_s, 0),
                    (f.message, ai::TEXT_CAP),
                ],
            );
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
    fn parses_valid_and_invalid_overrides() {
        assert_eq!(
            parse_override(
                "// ui-audit: ignore FL-FIXED-WIDE-WIDTH — desktop rail guarded by isWide"
            ),
            Some(Ok("FL-FIXED-WIDE-WIDTH".to_string()))
        );
        assert_eq!(parse_override("// ui-audit: ignore"), Some(Err(())));
        assert_eq!(
            parse_override("// ui-audit: ignore FL-TYPE-FLOOR — tiny"),
            Some(Err(()))
        );
    }

    #[test]
    fn flags_raw_search_and_fixed_width_unless_overridden() {
        let dart = r#"
Widget build(BuildContext context) {
  return Column(children: [
    TextField(decoration: InputDecoration(hintText: 'Search users')),
    SizedBox(width: 480, child: Text('Wide')),
    // ui-audit: ignore FL-FIXED-WIDE-WIDTH — guarded by desktop breakpoint
    SizedBox(width: 480, child: Text('Allowed')),
  ]);
}
"#;
        let mut findings = Vec::new();
        let mut overrides = 0;
        audit_dart_file(
            "lib/ui/screens/demo.dart",
            dart,
            &mut findings,
            &mut overrides,
        );
        assert_eq!(overrides, 1);
        assert!(findings.iter().any(|f| f.rule_id == "FL-RAW-SEARCH-FIELD"));
        let width_hits: Vec<_> = findings
            .iter()
            .filter(|f| f.rule_id == "FL-FIXED-WIDE-WIDTH")
            .collect();
        assert_eq!(width_hits.len(), 1);

        let ai_out = render_ai_flutter(1, 5, 0, findings.len(), 0, overrides, &findings, Some(1));
        assert!(ai_out.starts_with("@zing cmd=flutter-audit files=1 errors=0 "));
        assert!(ai_out.contains("#findings[1/2]\tsev\trule\tfile\tline\tmsg\n"));
        assert!(ai_out.contains("> omitted=1 next=\"--top 2\"\n"));

        let ai_clean = render_ai_flutter(1, 2, 0, 0, 0, 0, &[], None);
        assert_eq!(
            ai_clean.trim(),
            "@zing cmd=flutter-audit files=1 errors=0 warns=0 infos=0 overrides=0 ms=2"
        );
    }
}
