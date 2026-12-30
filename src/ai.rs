//! Shared zero-dependency formatter for GTFO Agent-Readable CLI Output (`--ai`, v1.0).
//!
//! Enforces all 6 mandatory invariants across every `zing` subcommand:
//! 1. Single-line `@zing cmd=<subcmd> ...` summary scalar header (affirmative receipt even on 0 items).
//! 2. Schema-once `#<section>[shown/total]\tc1\tc2...` TSV tables (tab before first column name).
//! 3. Bounded default row cap (`--top <N>`, `0` = all) and 60/40 middle-truncation (`head~tail`) with
//!    path/`argv[0]` compaction (`.../bin`) and explicit `> omitted=N next="..."` receipts when clipped.
//! 4. Explicit units in headers/scalars and rounded finite floats (1 or 2 decimals).
//! 5. Single-line sanitization: strips ANSI CSI/OSC escapes and collapses `\t`, `\r`, `\n`, and
//!    control characters to a single ASCII space; empty cells emit `-`.
//! 6. Zero ANSI/chrome on stdout, and single-line `!err zing:` on stderr when `--ai` is active.

use std::fmt::Write;

/// Default row cap for `--ai` TSV tables when `--top` is omitted (`--top 0` disables the cap).
pub const DEFAULT_TOP: usize = 15;

/// Default max character width for path/file cells before middle-truncation.
pub const PATH_CAP: usize = 72;

/// Default max character width for free-text/message/snippet cells before middle-truncation.
pub const TEXT_CAP: usize = 96;

/// Default max character width for command-line cells before middle-truncation.
pub const CMD_CAP: usize = 96;

/// Returns true if `--ai` appears anywhere in `args` (used to route early parse errors to `!err zing:`).
pub fn has_ai_flag(args: &[String]) -> bool {
    args.iter().any(|a| a == "--ai")
}

/// Parses a `--top <N>` value (`0` means all rows).
pub fn parse_top(val: Option<&String>) -> Result<usize, &'static str> {
    val.and_then(|s| s.parse::<usize>().ok())
        .ok_or("--top requires a non-negative integer (0 = all)")
}

/// Computes how many rows to show given an optional `--top` value (`Some(0)` = all).
pub fn effective_limit(top: Option<usize>, default_cap: usize, total: usize) -> usize {
    match top {
        Some(0) => total,
        Some(n) => n.min(total),
        None => default_cap.min(total),
    }
}

/// Sanitizes a single-line error message into the standard `!err zing: ...` wire format.
pub fn format_err(subcmd: &str, cause: &str, hint: Option<&str>) -> String {
    let clean_cause = sanitize_single_line(cause, 200);
    let mut out = String::with_capacity(32 + subcmd.len() + clean_cause.len());
    out.push_str("!err zing: ");
    if !subcmd.is_empty() {
        out.push_str(subcmd);
        out.push_str(": ");
    }
    out.push_str(&clean_cause);
    if let Some(h) = hint {
        let clean_hint = sanitize_single_line(h, 120);
        if clean_hint != "-" {
            let _ = write!(out, " [hint: {clean_hint}]");
        }
    }
    out
}

/// Prints a single-line `!err zing: ...` diagnostic to `stderr`.
pub fn eprint_err(subcmd: &str, cause: &str, hint: Option<&str>) {
    eprintln!("{}", format_err(subcmd, cause, hint));
}

/// Strips ANSI CSI (`ESC[...X`) and OSC (`ESC]...BEL` / `ESC]...ESC\`) sequences from `s`.
pub fn strip_ansi(s: &str) -> String {
    if !s.as_bytes().contains(&0x1b) {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                i += 2;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                i += 1;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b']' {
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
            // Drop standalone ESC + optional following byte
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Collapses ANSI escapes, `\t`, `\r`, `\n`, and all control characters to a single ASCII space,
/// trims outer whitespace, compacts overlong `/a/b/.../bin` prefixes when exceeding `max_chars`,
/// and applies 60/40 middle-truncation (`head~tail`). Empty inputs emit `"-"`.
pub fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    let stripped = strip_ansi(raw);
    let mut clean = String::with_capacity(stripped.len());
    let mut prev_was_ctrl_space = false;

    for ch in stripped.chars() {
        if ch == '\t' || ch == '\r' || ch == '\n' || ch.is_control() {
            if !prev_was_ctrl_space {
                clean.push(' ');
                prev_was_ctrl_space = true;
            }
        } else {
            clean.push(ch);
            prev_was_ctrl_space = false;
        }
    }

    let trimmed = clean.trim();
    if trimmed.is_empty() {
        return "-".to_string();
    }

    if max_chars == 0 {
        return trimmed.to_string();
    }

    middle_truncate(trimmed, max_chars)
}

/// Compacts overlong absolute `/a/b/.../bin` leading paths/argv0 to `.../bin` when `s` exceeds
/// `max_chars`, then applies UTF-8-safe 60/40 middle-truncation (`head~tail`).
pub fn middle_truncate(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return s.to_string();
    }
    let raw_chars = s.chars().count();
    if raw_chars <= max_chars {
        return s.to_string();
    }

    // 1. Compact overlong leading absolute path (`/a/b/.../bin ...` -> `.../bin ...`) first.
    let compacted: String;
    let working = {
        let first_end = s.find(' ').unwrap_or(s.len());
        let first = &s[..first_end];
        if first.starts_with('/') {
            if let Some(slash) = first.rfind('/') {
                if slash > 12 && slash + 1 < first.len() {
                    compacted = format!(".../{}", &s[slash + 1..]);
                    compacted.as_str()
                } else {
                    s
                }
            } else {
                s
            }
        } else {
            s
        }
    };

    let total_chars = working.chars().count();
    if total_chars <= max_chars {
        return working.to_string();
    }

    if max_chars == 1 {
        return "~".to_string();
    }

    // 2. Apply 60/40 middle-truncation (`head~tail`) preserving both prefix and trailing target.
    let budget = max_chars - 1;
    let head_len = (budget * 6) / 10;
    let tail_len = budget - head_len;
    let skip_len = total_chars - head_len - tail_len;

    let mut out = String::with_capacity(working.len().min(max_chars * 4));
    let mut iter = working.chars();
    for _ in 0..head_len {
        if let Some(ch) = iter.next() {
            out.push(ch);
        }
    }
    out.push('~');
    for ch in iter.skip(skip_len) {
        out.push(ch);
    }
    out
}

/// Formats a scalar value for the `@zing cmd=... k=v` header line.
/// Quotes multi-word values cleanly and emits `-` if empty.
pub fn scalar_val(raw: &str, max_chars: usize) -> String {
    let clean = sanitize_single_line(raw, max_chars);
    if clean.contains(' ') {
        format!("\"{}\"", clean.replace('"', "'"))
    } else {
        clean
    }
}

/// Formats a finite `f64` rounded to 1 decimal place (`0.0` for NaN/Inf).
pub fn round1(v: f64) -> String {
    let f = if v.is_finite() { v } else { 0.0 };
    format!("{f:.1}")
}

/// Formats a finite `f64` rounded to 2 decimal places (`0.00` for NaN/Inf).
pub fn round2(v: f64) -> String {
    let f = if v.is_finite() { v } else { 0.0 };
    format!("{f:.2}")
}

/// Writes the `@zing cmd=<subcmd> k1=v1 ...` single-line summary scalar header.
pub fn write_header(out: &mut String, cmd: &str, scalars: &[(&str, String)]) {
    let _ = write!(out, "@zing cmd={cmd}");
    for (k, v) in scalars {
        let _ = write!(out, " {k}={}", scalar_val(v, 64));
    }
    out.push('\n');
}

/// Writes a schema-once `#<section>[<shown>/<total>]\tc1\tc2...` TSV header line.
pub fn write_section(
    out: &mut String,
    name: &str,
    shown: usize,
    total: usize,
    meta: Option<&str>,
    cols: &[&str],
) {
    let _ = write!(out, "#{name}[{shown}/{total}");
    if let Some(m) = meta.filter(|s| !s.is_empty()) {
        let _ = write!(out, " {}", sanitize_single_line(m, 64));
    }
    out.push(']');
    for col in cols {
        out.push('\t');
        out.push_str(col);
    }
    out.push('\n');
}

/// Writes a strictly N-column tab-separated row where each `(value, max_chars)` pair is
/// single-line-sanitized (`0` = no truncation; empty cells emit `-`).
pub fn write_row(out: &mut String, cells: &[(&str, usize)]) {
    for (idx, &(val, cap)) in cells.iter().enumerate() {
        if idx > 0 {
            out.push('\t');
        }
        out.push_str(&sanitize_single_line(val, cap));
    }
    out.push('\n');
}

/// Writes an explicit `> omitted=<N> next="<hint>"` receipt only when `omitted > 0`.
pub fn write_omitted(out: &mut String, omitted: usize, next_hint: &str) {
    if omitted == 0 {
        return;
    }
    let clean = sanitize_single_line(next_hint, 120).replace('"', "'");
    let _ = writeln!(out, "> omitted={omitted} next=\"{clean}\"");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_ansi_and_collapses_control_chars_to_single_space() {
        let dirty = "\x1b[31mERROR\x1b[0m\tbad\r\nfile\x07name.rs";
        assert_eq!(sanitize_single_line(dirty, 0), "ERROR bad file name.rs");
    }

    #[test]
    fn sanitize_empty_or_whitespace_emits_dash() {
        assert_eq!(sanitize_single_line("", 40), "-");
        assert_eq!(sanitize_single_line("  \t\r\n  ", 40), "-");
        assert_eq!(sanitize_single_line("\x1b[32m\x1b[0m", 40), "-");
    }

    #[test]
    fn middle_truncate_preserves_head_and_tail_60_40_and_compacts_long_paths() {
        // 60/40 split on 21-char budget: budget=20, head=12, tail=8
        let long = "abcdefghijklmnopqrstuvwxyz0123456789";
        let cut = middle_truncate(long, 21);
        assert_eq!(cut.chars().count(), 21);
        assert!(cut.starts_with("abcdefghijkl~"));
        assert!(cut.ends_with("23456789"));

        // Overlong absolute path prefix gets compacted to .../bin before middle-truncation
        let cmd = "/very/deeply/nested/toolchain/bin/rustc --edition 2021 src/main.rs";
        let compact = middle_truncate(cmd, 45);
        assert!(compact.starts_with(".../rustc"));
        assert!(compact.ends_with("src/main.rs"));
        assert!(compact.chars().count() <= 45);
    }

    #[test]
    fn middle_truncate_is_utf8_safe() {
        let unicode = "αβγδεζηθικλμνξοπρστυφχψω";
        let cut = middle_truncate(unicode, 11);
        assert_eq!(cut.chars().count(), 11);
        assert!(cut.contains('~'));
    }

    #[test]
    fn header_section_row_and_omitted_follow_wire_grammar() {
        let mut out = String::new();
        write_header(
            &mut out,
            "code-audit",
            &[
                ("mode", "diff".to_string()),
                ("errors", "2".to_string()),
                ("query", "foo bar".to_string()),
            ],
        );
        write_section(
            &mut out,
            "findings",
            1,
            2,
            None,
            &["sev", "rule", "file", "line", "msg"],
        );
        write_row(
            &mut out,
            &[
                ("error", 0),
                ("RS-01", 0),
                ("src/a\tb\nc.rs", PATH_CAP),
                ("42", 0),
                ("", TEXT_CAP),
            ],
        );
        write_omitted(&mut out, 0, "--top 2");
        write_omitted(&mut out, 1, "--top 2 | --severity error");

        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(
            lines[0],
            "@zing cmd=code-audit mode=diff errors=2 query=\"foo bar\""
        );
        assert_eq!(lines[1], "#findings[1/2]\tsev\trule\tfile\tline\tmsg");
        assert_eq!(lines[2], "error\tRS-01\tsrc/a b c.rs\t42\t-");
        assert_eq!(lines[2].split('\t').count(), 5);
        assert_eq!(lines[3], "> omitted=1 next=\"--top 2 | --severity error\"");
    }

    #[test]
    fn effective_limit_handles_default_zero_and_explicit_top() {
        assert_eq!(effective_limit(None, 15, 40), 15);
        assert_eq!(effective_limit(None, 15, 5), 5);
        assert_eq!(effective_limit(Some(0), 15, 40), 40);
        assert_eq!(effective_limit(Some(3), 15, 40), 3);
        assert_eq!(effective_limit(Some(99), 15, 40), 40);
    }

    #[test]
    fn format_err_emits_single_line_prefixed_with_bang_err_zing() {
        assert_eq!(
            format_err("map", "missing\nfile\tpath", Some("pass <file>")),
            "!err zing: map: missing file path [hint: pass <file>]"
        );
        assert_eq!(
            format_err("", "unknown subcommand 'foo'", None),
            "!err zing: unknown subcommand 'foo'"
        );
    }

    #[test]
    fn round_helpers_handle_non_finite_values() {
        assert_eq!(round1(12.345), "12.3");
        assert_eq!(round1(f64::NAN), "0.0");
        assert_eq!(round2(1.236), "1.24");
        assert_eq!(round2(f64::INFINITY), "0.00");
    }
}
