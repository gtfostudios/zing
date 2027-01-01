//! Sub-2ms Antigravity lifecycle hooks (`zing hook`).
//!
//! Strictly follows camelCase protojson hook contracts and fails open (`{}` / `allow`) on errors:
//! - `session-start`: micro-pulse via `snap::build_hook_micro_pulse` (`{}` when clean/non-git).
//! - `pre-invocation`: 0-model-token `metadata.user_markdown` nudge at 120k/200k context tokens.
//! - `pre-tool-use`: verbose-only pure-Rust `rtk` rewrite (single-line `&&` & safe multiline) + single-shot >24 KB code / >20 KB step-log + >48 KB burst `read_file` guard (12 KB per-file floor).
//! - `post-tool-use`: per-conversation `edit_file`/`write_file` path ledger (parallel-safe `O_APPEND`).
//! - `stop`: concurrency-safe uncommitted-edit guard nudging once per turn (`continuationActive` aware).

use crate::map::{detect_lang, extract_symbols};
use crate::skill_audit::{parse_mini_json, JsonVal};
use crate::snap::{build_hook_micro_pulse, extract_first_workspace_path, json_escape};
use std::env;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_CTX_WARN_1: u64 = 120_000;
const DEFAULT_CTX_WARN_2: u64 = 200_000;
const DEFAULT_ORCH_CTX_WARN: u64 = 150_000;
const MID_TURN_GAUGE_STRIDE: u32 = 8;
const CTX_RESET_BELOW: u64 = 80_000;
const MAX_UNBOUNDED_READ_BYTES: u64 = 24 * 1024;
// Emergency brake only: keeps normal 2–4 file parallel reads friction-free (avoids ~10k retry tolls).
const DEFAULT_UNBOUNDED_BURST_BYTES: u64 = 96 * 1024;
const MIN_BURST_DENY_BYTES: u64 = 12 * 1024;
const READ_BURST_WINDOW_SECS: u64 = 15;
const MAX_UNBOUNDED_STEP_LOG_BYTES: u64 = 20 * 1024;
const LARGE_DIR_LS_THRESHOLD: usize = 25;
const MAX_CHAIN_SEGMENTS: usize = 6;
const MAX_MULTILINE_LINES: usize = 12;
const MAX_MAP_HINT_BYTES: usize = 1800;

pub fn run(args: &[String]) -> ExitCode {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("");
    if disabled_response(sub, env::var("ZING_HOOK_DISABLE").ok().as_deref())
        .map(|resp| {
            println!("{resp}");
        })
        .is_some()
    {
        return ExitCode::SUCCESS;
    }
    let mut stdin_bytes = Vec::new();
    let _ = io::stdin().read_to_end(&mut stdin_bytes);

    let out = match sub {
        "session-start" => handle_session_start(&stdin_bytes),
        "pre-invocation" => handle_pre_invocation(&stdin_bytes),
        "pre-tool-use" => handle_pre_tool_use(&stdin_bytes),
        "post-tool-use" => handle_post_tool_use(&stdin_bytes),
        "stop" => handle_stop(&stdin_bytes),
        "-h" | "--help" | "" => {
            eprintln!(
                "Usage: zing hook <session-start|pre-invocation|pre-tool-use|post-tool-use|stop>"
            );
            return ExitCode::SUCCESS;
        }
        _ => "{}".to_string(),
    };
    println!("{out}");
    ExitCode::SUCCESS
}

fn disabled_response(sub: &str, flag: Option<&str>) -> Option<&'static str> {
    if flag != Some("1") {
        return None;
    }
    match sub {
        "pre-tool-use" => Some("{\"decision\":\"allow\"}"),
        "session-start" | "pre-invocation" | "post-tool-use" | "stop" => Some("{}"),
        _ => Some("{}"),
    }
}

fn handle_session_start(stdin_bytes: &[u8]) -> String {
    let stdin_str = String::from_utf8_lossy(stdin_bytes);
    let ws = extract_first_workspace_path(&stdin_str)
        .map(std::path::PathBuf::from)
        .or_else(|| env::current_dir().ok());
    let Some(dir) = ws else {
        return "{}".to_string();
    };
    let pulse = build_hook_micro_pulse(&dir);
    if pulse.is_empty() {
        "{}".to_string()
    } else {
        format!(
            "{{\"injectSteps\":[{{\"systemMessage\":{{\"systemMessage\":\"{}\"}}}}]}}",
            json_escape(&pulse)
        )
    }
}

/// Extract `"invocationNum"` as `u32`; returns `Some(0)` when absent (first call).
fn parse_invocation_num(raw: &[u8]) -> Option<u32> {
    let key = b"\"invocationNum\"";
    let Some(pos) = raw.windows(key.len()).position(|w| w == key) else {
        return Some(0);
    };
    let mut i = pos + key.len();
    while i < raw.len() && matches!(raw[i], b' ' | b'\t' | b'\r' | b'\n' | b':') {
        i += 1;
    }
    let start = i;
    while i < raw.len() && raw[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    std::str::from_utf8(&raw[start..i])
        .ok()?
        .parse::<u32>()
        .ok()
}

fn handle_pre_invocation(stdin_bytes: &[u8]) -> String {
    // 1. Sub-millisecond fast path: skip off-stride mid-turn tool-loop invocations
    let inv = parse_invocation_num(stdin_bytes).unwrap_or(1);
    let is_turn_start = inv == 0;
    let check_gauge_mid_turn = inv > 0 && inv.is_multiple_of(MID_TURN_GAUGE_STRIDE);
    if !is_turn_start && !check_gauge_mid_turn {
        return "{}".to_string();
    }

    let mut notices: Vec<String> = Vec::new();
    // Skip detached spawn and real user cache reads inside unit tests or mid-turn checks.
    if is_turn_start && !cfg!(test) {
        crate::tools::maybe_spawn_bg_update_check();
        if let Some(note) = crate::tools::pending_update_notice() {
            notices.push(note);
        }
        if let Some(note) = crate::tools::pending_missed_tool_notice() {
            notices.push(note);
        }
    }

    // 2. Context-gauge check (bucket 1 = 0-token user_markdown; bucket 2 = once-per-crossing model nudge)
    let mut model_msg = String::new();
    if let Some((gauge, model_note)) = evaluate_context_gauge(stdin_bytes) {
        notices.push(gauge);
        if let Some(note) = model_note {
            model_msg = note;
        }
    }

    if notices.is_empty() && model_msg.is_empty() {
        return "{}".to_string();
    }

    let md = notices.join("\n");
    format!(
        "{{\"injectSteps\":[{{\"systemMessage\":{{\"systemMessage\":\"{}\",\"metadata\":{{\"user_markdown\":\"{}\"}}}}}}]}}",
        json_escape(&model_msg),
        json_escape(&md)
    )
}

fn evaluate_context_gauge(stdin_bytes: &[u8]) -> Option<(String, Option<String>)> {
    let raw_str = std::str::from_utf8(stdin_bytes).ok()?;
    let Ok(JsonVal::Obj(fields)) = parse_mini_json(raw_str.trim()) else {
        return None;
    };
    let tr_path = get_str(&fields, "transcriptPath").filter(|s| !s.is_empty())?;
    let (ctx_tokens, is_orchestrator) = read_latest_context_info(Path::new(tr_path))?;

    let warn_1 = env::var("ZING_CTX_WARN_1")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_CTX_WARN_1);
    let warn_2 = env::var("ZING_CTX_WARN_2")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_CTX_WARN_2);
    let orch_warn = env::var("ZING_ORCH_CTX_WARN")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_ORCH_CTX_WARN);

    let bucket = if ctx_tokens >= warn_2 || (is_orchestrator && ctx_tokens >= orch_warn) {
        2u8
    } else if ctx_tokens >= warn_1 {
        1u8
    } else {
        0u8
    };

    let state_file = state_path(&fields, ".zing_ctx_state");
    let prev_bucket = state_file
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<u8>().ok())
        .unwrap_or(0);

    if ctx_tokens < CTX_RESET_BELOW {
        if let Some(ref p) = state_file {
            if prev_bucket != 0 {
                let _ = fs::write(p, "0");
            }
        }
        return None;
    }

    if bucket == 0 || bucket <= prev_bucket {
        return None;
    }

    if let Some(ref p) = state_file {
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(p, bucket.to_string());
    }

    // Quiet-bucket-1 coordination: when a live statusLine or built-in `context` usageIndicator
    // is active (or ZING_CTX_QUIET_WARN1=1), skip the soft 120k banner while ALWAYS keeping
    // bucket 2 (200k / Orchestrator 150k dual-cache warning + model nudge).
    if bucket == 1 && quiet_warn1_enabled() {
        return None;
    }

    let k = ctx_tokens / 1000;
    if bucket == 2 && is_orchestrator {
        Some((
            format!(
                "> **Context gauge: ~{k}k tokens (Orchestrator).** Dual-cache TTL busts spike above 150k across plan/execute switches — run `/compact` or start a fresh session."
            ),
            Some(format!(
                "[zing] Context ~{k}k (Orchestrator). Dual-cache busts spike >150k: finish current atomic step, distill durable findings to KB if relevant, and advise /compact or fresh session."
            )),
        ))
    } else if bucket == 2 {
        Some((
            format!(
                "> **Context gauge: ~{k}k tokens.** Run `/compact` or start a fresh session before an idle break to avoid large KV-cache rebuilds."
            ),
            Some(format!(
                "[zing] Context ~{k}k. Finish current atomic step and advise /compact or fresh session before idle gaps."
            )),
        ))
    } else {
        Some((
            format!(
                "> **Context gauge: ~{k}k tokens.** Consider `/compact` soon or isolating broad reads in a `research` subagent."
            ),
            None,
        ))
    }
}

/// Returns true when soft bucket-1 (120k) context notices should defer to a live status line
/// or built-in `usageIndicators: ["context"]` gauge.
fn quiet_warn1_enabled() -> bool {
    if let Ok(v) = env::var("ZING_CTX_QUIET_WARN1") {
        let t = v.trim();
        if t == "1" || t.eq_ignore_ascii_case("true") {
            return true;
        }
        if t == "0" || t.eq_ignore_ascii_case("false") {
            return false;
        }
    }
    if cfg!(test) {
        return false;
    }
    let Ok(home) = env::var("HOME") else {
        return false;
    };
    let settings = Path::new(&home).join(".gemini/antigravity-cli/settings.json");
    let Ok(raw) = fs::read_to_string(settings) else {
        return false;
    };
    settings_has_live_context_ui(&raw)
}

fn settings_has_live_context_ui(raw: &str) -> bool {
    let Ok(JsonVal::Obj(fields)) = parse_mini_json(raw.trim()) else {
        return false;
    };
    for (k, v) in fields {
        if k == "usageIndicators" {
            if let JsonVal::Arr(items) = v {
                if items
                    .iter()
                    .any(|i| matches!(i, JsonVal::Str(s) if s == "context"))
                {
                    return true;
                }
            }
        } else if k == "statusLine" {
            if let JsonVal::Obj(sl) = v {
                let enabled = sl
                    .iter()
                    .find(|(sk, _)| sk == "enabled")
                    .and_then(|(_, sv)| match sv {
                        JsonVal::Bool(b) => Some(*b),
                        _ => None,
                    })
                    .unwrap_or(true);
                let has_cmd = sl.iter().any(|(sk, sv)| {
                    sk == "command" && matches!(sv, JsonVal::Str(s) if !s.trim().is_empty())
                });
                if enabled && has_cmd {
                    return true;
                }
            }
        }
    }
    false
}

/// Reverse-seek the trailing 16 KB of `transcriptPath` to read the newest context size and model mode.
fn read_latest_context_info(path: &Path) -> Option<(u64, bool)> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(16 * 1024);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut tail).ok()?;

    for line in tail.rsplit(|&b| b == b'\n') {
        if line.is_empty() || !contains_sub(line, b"\"PLANNER_RESPONSE\"") {
            continue;
        }
        let inp = extract_json_u64_bytes(line, b"\"input_tokens\"").unwrap_or(0);
        let cache = extract_json_u64_bytes(line, b"\"cache_read_tokens\"").unwrap_or(0);
        let total = inp.saturating_add(cache);
        if total > 0 {
            // Inspect only the `"model"` JSON field so prose mentioning "orchestrator" never false-triggers.
            let is_orch = extract_json_str_bytes(line, b"\"model\"")
                .map(|m| {
                    contains_ascii_ci(m, b"orchestrator") || contains_ascii_ci(m, b"flash-worker")
                })
                .unwrap_or(false);
            return Some((total, is_orch));
        }
    }
    None
}

fn contains_sub(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn contains_ascii_ci(hay: &[u8], needle_lower: &[u8]) -> bool {
    hay.windows(needle_lower.len()).any(|w| {
        w.iter()
            .zip(needle_lower)
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
    })
}

fn extract_json_str_bytes<'a>(line: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut offset = 0;
    while offset + key.len() < line.len() {
        let rel = line[offset..].windows(key.len()).position(|w| w == key)?;
        let pos = offset + rel;
        offset = pos + key.len();
        // Skip escaped occurrences inside JSON string values (e.g. `\"model\"`).
        if pos > 0 && line[pos - 1] == b'\\' {
            continue;
        }
        let mut i = offset;
        while i < line.len() && matches!(line[i], b' ' | b'\t') {
            i += 1;
        }
        if i >= line.len() || line[i] != b':' {
            continue;
        }
        i += 1;
        while i < line.len() && matches!(line[i], b' ' | b'\t') {
            i += 1;
        }
        if i >= line.len() || line[i] != b'"' {
            continue;
        }
        i += 1;
        let start = i;
        while i < line.len() {
            if line[i] == b'\\' {
                i += 2;
                continue;
            }
            if line[i] == b'"' {
                return Some(&line[start..i]);
            }
            i += 1;
        }
        return None;
    }
    None
}

fn extract_json_u64_bytes(line: &[u8], key: &[u8]) -> Option<u64> {
    let pos = line.windows(key.len()).position(|w| w == key)?;
    let mut i = pos + key.len();
    while i < line.len() && matches!(line[i], b' ' | b'\t' | b':') {
        i += 1;
    }
    let start = i;
    while i < line.len() && line[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    std::str::from_utf8(&line[start..i])
        .ok()?
        .parse::<u64>()
        .ok()
}

fn handle_pre_tool_use(stdin_bytes: &[u8]) -> String {
    if env::var("ZING_HOOK_RAW").ok().as_deref() == Some("1") {
        return "{\"decision\":\"allow\"}".to_string();
    }
    let Ok(raw_str) = std::str::from_utf8(stdin_bytes) else {
        return "{\"decision\":\"allow\"}".to_string();
    };
    let Ok(JsonVal::Obj(fields)) = parse_mini_json(raw_str.trim()) else {
        return "{\"decision\":\"allow\"}".to_string();
    };
    let Some(JsonVal::Obj(tc)) = get_field(&fields, "toolCall") else {
        return "{\"decision\":\"allow\"}".to_string();
    };
    let name = get_str(tc, "name").unwrap_or("");
    let Some(JsonVal::Obj(args)) = get_field(tc, "args") else {
        return "{\"decision\":\"allow\"}".to_string();
    };

    match name {
        "run_command" => {
            let cmd = get_str(args, "CommandLine").unwrap_or("");
            // Passive miss tracking only; never rewrites or blocks grep/find/cp/jq/ps.
            if !cfg!(test) {
                crate::tools::record_missed_tool_if_applicable(cmd);
            }
            if !rtk_available() {
                return "{\"decision\":\"allow\"}".to_string();
            }
            if let Some(rewritten) = maybe_rewrite_rtk(cmd) {
                return format!(
                    "{{\"decision\":\"allow\",\"overwrite\":{{\"CommandLine\":\"{}\"}}}}",
                    json_escape(&rewritten)
                );
            }
            "{\"decision\":\"allow\"}".to_string()
        }
        "read_file" => {
            // Explicit bounded slice reads always pass untouched
            if get_field(args, "StartLine").is_some() || get_field(args, "EndLine").is_some() {
                return "{\"decision\":\"allow\"}".to_string();
            }
            let target = get_str(args, "Path").unwrap_or("").trim();
            let is_step_log = is_step_output_log(target);
            if target.is_empty() || (!is_step_log && is_exempt_from_read_guard(target)) {
                return "{\"decision\":\"allow\"}".to_string();
            }
            let threshold = if is_step_log {
                MAX_UNBOUNDED_STEP_LOG_BYTES
            } else {
                MAX_UNBOUNDED_READ_BYTES
            };
            let path = Path::new(target);
            let Ok(meta) = fs::metadata(path) else {
                return "{\"decision\":\"allow\"}".to_string();
            };
            // Never block the same path twice in one conversation (retry always forces full read)
            let warn_file = state_path(&fields, ".zing_read_warned");
            if is_path_warned(&warn_file, target) {
                return "{\"decision\":\"allow\"}".to_string();
            }
            if meta.len() > threshold {
                record_path_warned(&warn_file, target);
                let kb = meta.len() / 1024;
                let reason = if is_step_log {
                    format!(
                        "Step output log is {kb} KB (>20 KB) with no StartLine/EndLine. Use `rg` or bounded tail read_file(StartLine,EndLine), or re-run to force full read."
                    )
                } else {
                    let map_hint = build_compact_map_hint(path);
                    format!(
                        "File is {kb} KB (>24 KB) with no StartLine/EndLine. Use targeted read_file(StartLine,EndLine), `zing map --slice`, or `zing slice`, or re-run to force full read.\n{map_hint}"
                    )
                };
                return format!(
                    "{{\"decision\":\"deny\",\"reason\":\"{}\"}}",
                    json_escape(&reason)
                );
            }
            // Cumulative burst guard for parallel mid-size code reads (12..=24 KB each).
            // Files <12 KB are never burst-denied so tiny modules do not burn an extra LLM turn.
            if !is_step_log && meta.len() >= MIN_BURST_DENY_BYTES {
                let burst_limit = env::var("ZING_READ_BURST_BYTES")
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(DEFAULT_UNBOUNDED_BURST_BYTES);
                if burst_limit > 0 {
                    let burst_file = state_path(&fields, ".zing_read_burst");
                    let now_secs = unix_now_secs();
                    if let Some(total_burst) =
                        check_and_record_read_burst(&burst_file, meta.len(), now_secs, burst_limit)
                    {
                        record_path_warned(&warn_file, target);
                        let kb = meta.len() / 1024;
                        let burst_kb = total_burst / 1024;
                        let limit_kb = burst_limit / 1024;
                        let map_hint = build_compact_map_hint(path);
                        let reason = format!(
                            "Unbounded read burst reached {burst_kb} KB (>{limit_kb} KB in {READ_BURST_WINDOW_SECS}s; this file is {kb} KB). Use bounded read_file(StartLine,EndLine), `zing map --slice`, or `zing batch`, or re-run to force full read.\n{map_hint}"
                        );
                        return format!(
                            "{{\"decision\":\"deny\",\"reason\":\"{}\"}}",
                            json_escape(&reason)
                        );
                    }
                }
            }
            "{\"decision\":\"allow\"}".to_string()
        }
        _ => "{\"decision\":\"allow\"}".to_string(),
    }
}

fn rtk_available() -> bool {
    Path::new("/usr/local/bin/rtk").is_file()
        || env::var("PATH")
            .ok()
            .is_some_and(|p| env::split_paths(&p).any(|d| d.join("rtk").is_file()))
}

/// Strict pure-Rust verbose-only `rtk` rewrite allowlist.
/// Supports safe `&&` chains (1..=6 segments) and simple multiline command blocks (<=12 lines,
/// e.g. `set -e` / `export PATH=...` + stacked `cargo` checks), while rejecting pipes, redirects,
/// `||`, `;`, subshells, heredocs, control-flow blocks, line continuations, SSH, and tiny commands.
pub(crate) fn maybe_rewrite_rtk(cmd: &str) -> Option<String> {
    let t = cmd.trim();
    if t.is_empty() || t.contains('\r') {
        return None;
    }
    for banned in ["|", ">", "<", "||", ";", "$(", "`", "<<"] {
        if t.contains(banned) {
            return None;
        }
    }
    if t.contains('\n') {
        return maybe_rewrite_rtk_multiline(t);
    }
    let mut cwd: Option<std::path::PathBuf> = None;
    let (rewritten, changed) = rewrite_and_chain_line(t, &mut cwd)?;
    if changed {
        Some(rewritten)
    } else {
        None
    }
}

fn maybe_rewrite_rtk_multiline(t: &str) -> Option<String> {
    let mut cwd: Option<std::path::PathBuf> = None;
    let mut out_lines: Vec<String> = Vec::new();
    let mut non_empty = 0usize;
    let mut rewritten_any = false;

    for raw_line in t.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            out_lines.push(String::new());
            continue;
        }
        non_empty += 1;
        if non_empty > MAX_MULTILINE_LINES {
            return None;
        }
        if trimmed.starts_with('#') {
            out_lines.push(raw_line.to_string());
            continue;
        }
        // Fail open on backslash continuations or shell control-flow blocks.
        if trimmed.ends_with('\\') || is_shell_control_flow_line(trimmed) {
            return None;
        }
        // Pass through pure setup lines (`set -e`, `export ...`) without parsing as chains.
        if trimmed.starts_with("set ") || trimmed.starts_with("export ") {
            out_lines.push(raw_line.to_string());
            continue;
        }
        let (line_out, changed) = rewrite_and_chain_line(trimmed, &mut cwd)?;
        if changed {
            rewritten_any = true;
            out_lines.push(line_out);
        } else {
            out_lines.push(raw_line.to_string());
        }
    }

    if rewritten_any {
        Some(out_lines.join("\n"))
    } else {
        None
    }
}

fn is_shell_control_flow_line(trimmed: &str) -> bool {
    if trimmed.contains('{') || trimmed.contains('}') {
        return true;
    }
    let first = trimmed.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "if" | "then"
            | "elif"
            | "else"
            | "fi"
            | "for"
            | "while"
            | "until"
            | "do"
            | "done"
            | "case"
            | "esac"
            | "function"
    )
}

fn rewrite_and_chain_line(
    line: &str,
    cwd: &mut Option<std::path::PathBuf>,
) -> Option<(String, bool)> {
    let segments = split_and_chains_unquoted(line)?;
    if segments.is_empty()
        || segments.len() > MAX_CHAIN_SEGMENTS
        || segments.iter().any(|s| s.is_empty())
    {
        return None;
    }
    let mut rewritten_any = false;
    let mut out_segs: Vec<String> = Vec::with_capacity(segments.len());
    for seg in segments {
        if let Some(target) = seg.strip_prefix("cd ") {
            let dir_str = target.trim().trim_matches(|c| c == '"' || c == '\'');
            if !dir_str.is_empty() {
                let p = Path::new(dir_str);
                *cwd = Some(if p.is_absolute() {
                    p.to_path_buf()
                } else if let Some(ref base) = *cwd {
                    base.join(p)
                } else {
                    p.to_path_buf()
                });
            }
            out_segs.push(seg.to_string());
            continue;
        }
        if should_rewrite_segment(seg, cwd.as_deref()) {
            out_segs.push(format!("rtk {seg}"));
            rewritten_any = true;
        } else {
            out_segs.push(seg.to_string());
        }
    }
    Some((out_segs.join(" && "), rewritten_any))
}

/// Split `&&` only outside single/double quotes (fails open with `None` on unbalanced quotes).
fn split_and_chains_unquoted(t: &str) -> Option<Vec<&str>> {
    let bytes = t.as_bytes();
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if in_double {
            match b {
                b'\\' => escaped = true,
                b'"' => in_double = false,
                _ => {}
            }
            i += 1;
            continue;
        }
        match b {
            b'\\' => escaped = true,
            b'\'' => in_single = true,
            b'"' => in_double = true,
            b'&' if i + 1 < bytes.len() && bytes[i + 1] == b'&' => {
                segments.push(t[start..i].trim());
                i += 2;
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }

    if in_single || in_double || escaped {
        return None;
    }
    segments.push(t[start..].trim());
    Some(segments)
}

fn should_rewrite_segment(t: &str, cwd: Option<&Path>) -> bool {
    for prefix in [
        "rtk ", "zing ", "gfast ", "wa ", "sudo ", "ssh ", "rsync ", "scp ", "bash ", "sh ",
    ] {
        if t.starts_with(prefix) {
            return false;
        }
    }

    if matches_subcmd(t, "cargo", &["test", "check", "clippy", "build"]) {
        !t.contains("--message-format") && !has_any_token(t, &["-q", "--quiet"])
    } else if matches_subcmd(t, "git", &["diff", "log"]) {
        !has_any_token(
            t,
            &["--name-only", "--name-status", "--stat", "--shortstat"],
        ) && !has_small_git_limit(t)
    } else if t.starts_with("rg ") {
        !has_any_token(
            t,
            &[
                "-c",
                "--count",
                "-l",
                "--files-with-matches",
                "--files",
                "-m",
                "--max-count",
                "-A",
                "--after-context",
                "-B",
                "--before-context",
                "-C",
                "--context",
            ],
        ) && !is_single_file_rg(t, cwd)
    } else if t.starts_with("ls ") {
        should_rewrite_large_ls(t, cwd)
    } else {
        t.starts_with("./gradlew ")
            || t.starts_with("gradlew ")
            || matches_subcmd(t, "docker", &["logs"])
            || matches_subcmd(t, "bun", &["test"])
            || t == "pytest"
            || t.starts_with("pytest ")
            || t.starts_with("phpstan ")
            || t.starts_with("phpunit ")
            || matches_subcmd(t, "ruff", &["check"])
            || matches_subcmd(t, "gh", &["pr", "run", "issue"])
    }
}

fn split_shell_words(cmd: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut in_word = false;
    for ch in cmd.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                in_word = true;
            }
            None if ch.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            None => {
                cur.push(ch);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    words
}

fn resolve_target_path(raw: &str, cwd: Option<&Path>) -> std::path::PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(base) = cwd {
        base.join(p)
    } else {
        p.to_path_buf()
    }
}

/// Skip `rtk` rewrite when `rg` targets one explicit file (output is usually already tiny).
fn is_single_file_rg(cmd: &str, cwd: Option<&Path>) -> bool {
    let words = split_shell_words(cmd);
    let mut i = 1usize;
    let mut after_sep = false;
    let mut has_explicit_pat = false;
    let mut positionals: Vec<&str> = Vec::new();
    while i < words.len() {
        let tok = words[i].as_str();
        if !after_sep && tok == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if !after_sep && tok.starts_with('-') && tok != "-" {
            if matches!(tok, "-e" | "--regexp" | "-f" | "--file") {
                has_explicit_pat = true;
                i += 2;
                continue;
            }
            if matches!(
                tok,
                "-g" | "--glob"
                    | "-t"
                    | "--type"
                    | "-T"
                    | "--type-not"
                    | "-A"
                    | "-B"
                    | "-C"
                    | "-m"
                    | "--max-count"
                    | "--max-depth"
            ) {
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        positionals.push(tok);
        i += 1;
    }
    let min_pos = if has_explicit_pat { 1 } else { 2 };
    if positionals.len() < min_pos {
        return false;
    }
    let Some(last) = positionals.last() else {
        return false;
    };
    resolve_target_path(last, cwd).is_file()
}

/// Rewrite `ls -l/-la/-al/-lh/-lah` only when the target directory holds >25 entries.
fn should_rewrite_large_ls(cmd: &str, cwd: Option<&Path>) -> bool {
    let words = split_shell_words(cmd);
    let mut has_long = false;
    let mut target: Option<&str> = None;
    for tok in words.iter().skip(1) {
        if tok.starts_with('-') && !tok.starts_with("--") && tok.len() > 1 {
            if tok[1..].contains('l') {
                has_long = true;
            }
        } else if target.is_none() && !tok.starts_with("--") {
            target = Some(tok.as_str());
        }
    }
    if !has_long {
        return false;
    }
    let dir = resolve_target_path(target.unwrap_or("."), cwd);
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.take(LARGE_DIR_LS_THRESHOLD + 1).count() > LARGE_DIR_LS_THRESHOLD
}

fn matches_subcmd(cmd: &str, bin: &str, subs: &[&str]) -> bool {
    let mut parts = cmd.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(second) = parts.next() else {
        return false;
    };
    first == bin && subs.contains(&second)
}

fn has_any_token(cmd: &str, flags: &[&str]) -> bool {
    cmd.split_whitespace().any(|tok| {
        flags.iter().any(|f| {
            tok == *f
                || (f.starts_with("--") && tok.starts_with(&format!("{f}=")))
                || (matches!(*f, "-m" | "-A" | "-B" | "-C")
                    && tok.starts_with(f)
                    && tok.len() > 2
                    && tok[2..].bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

fn has_small_git_limit(cmd: &str) -> bool {
    let parts: Vec<&str> = cmd.split_whitespace().collect();
    for (i, tok) in parts.iter().enumerate() {
        if let Some(n_str) = tok.strip_prefix("-n") {
            let num = if n_str.is_empty() {
                parts.get(i + 1).copied()
            } else {
                Some(n_str)
            };
            if let Some(n) = num.and_then(|s| s.parse::<usize>().ok()) {
                if n <= 10 {
                    return true;
                }
            }
        }
    }
    false
}

fn is_step_output_log(target: &str) -> bool {
    let norm = target.replace('\\', "/");
    norm.contains("/.system_generated/steps/") && norm.ends_with("/output.txt")
}

fn is_exempt_from_read_guard(target: &str) -> bool {
    let fname = Path::new(target)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if matches!(fname, "SKILL.md" | "AGENTS.md" | "GEMINI.md") || fname.starts_with(".env") {
        return true;
    }
    let low = fname.to_ascii_lowercase();
    for ext in [
        ".rs", ".php", ".phtml", ".c", ".h", ".cc", ".cpp", ".hpp", ".go", ".js", ".ts", ".jsx",
        ".tsx", ".py", ".kt", ".java", ".css", ".scss",
    ] {
        if low.ends_with(ext) {
            return false;
        }
    }
    true
}

fn build_compact_map_hint(path: &Path) -> String {
    let Ok(content) = fs::read_to_string(path) else {
        return String::new();
    };
    let lang = detect_lang(path);
    let syms = extract_symbols(&content, lang, None);
    if syms.is_empty() {
        return format!("({} lines)", content.lines().count());
    }
    let mut out = format!("Symbol map ({} lines):\n", content.lines().count());
    for (ln, indent, sig) in syms {
        let pad = if indent > 0 { "  " } else { "" };
        // Collapse tabs/control chars so Antigravity 1.6.7+ approval/error prompts stay clean.
        let clean_sig: String = sig
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let entry = format!("L{ln}: {pad}{}\n", clean_sig.trim());
        if out.len() + entry.len() > MAX_MAP_HINT_BYTES {
            out.push_str("... [run zing map for more]");
            break;
        }
        out.push_str(&entry);
    }
    out
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_path_warned(warn_file: &Option<std::path::PathBuf>, target: &str) -> bool {
    let Some(wf) = warn_file else {
        return false;
    };
    fs::read_to_string(wf)
        .map(|prev| prev.lines().any(|l| l == target))
        .unwrap_or(false)
}

fn record_path_warned(warn_file: &Option<std::path::PathBuf>, target: &str) {
    let Some(wf) = warn_file else {
        return;
    };
    if let Some(parent) = wf.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(wf) {
        use std::io::Write;
        let _ = writeln!(f, "{target}");
    }
}

/// Tracks unbounded code reads over a short rolling window using atomic append records.
/// Returns `Some(cumulative_bytes)` when an additional read would exceed `burst_limit`.
fn check_and_record_read_burst(
    burst_file: &Option<std::path::PathBuf>,
    file_bytes: u64,
    now_secs: u64,
    burst_limit: u64,
) -> Option<u64> {
    let Some(bf) = burst_file else {
        return None;
    };
    let mut recent_sum: u64 = 0;
    let mut fresh_lines: Vec<String> = Vec::new();
    let mut total_lines = 0usize;

    if let Ok(raw) = fs::read_to_string(bf) {
        for line in raw.lines() {
            total_lines += 1;
            let mut parts = line.split_whitespace();
            let Some(ts) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            let Some(sz) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            if now_secs.saturating_sub(ts) <= READ_BURST_WINDOW_SECS {
                recent_sum = recent_sum.saturating_add(sz);
                fresh_lines.push(format!("{ts} {sz}"));
            }
        }
    }

    let projected = recent_sum.saturating_add(file_bytes);
    if recent_sum > 0 && projected > burst_limit {
        return Some(projected);
    }

    if let Some(parent) = bf.parent() {
        let _ = fs::create_dir_all(parent);
    }
    // Prune stale entries once the log grows past 48 lines; otherwise use O_APPEND for parallel safety.
    if total_lines > 48 {
        fresh_lines.push(format!("{now_secs} {file_bytes}"));
        let _ = fs::write(bf, format!("{}\n", fresh_lines.join("\n")));
    } else if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(bf) {
        use std::io::Write;
        let _ = writeln!(f, "{now_secs} {file_bytes}");
    }
    None
}

fn state_path(fields: &[(String, JsonVal)], name: &str) -> Option<std::path::PathBuf> {
    if let Some(art) = get_str(fields, "artifactDirectoryPath").filter(|s| !s.is_empty()) {
        return Some(Path::new(art).join("scratch").join(name));
    }
    let cid = get_str(fields, "conversationId").unwrap_or("default");
    let short: String = cid.chars().take(8).collect();
    Some(env::temp_dir().join(format!("{name}_{short}")))
}

fn get_field<'a>(fields: &'a [(String, JsonVal)], key: &str) -> Option<&'a JsonVal> {
    fields
        .iter()
        .find_map(|(k, v)| if k == key { Some(v) } else { None })
}

fn get_str<'a>(fields: &'a [(String, JsonVal)], key: &str) -> Option<&'a str> {
    match get_field(fields, key)? {
        JsonVal::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn get_bool(fields: &[(String, JsonVal)], key: &str) -> Option<bool> {
    match get_field(fields, key)? {
        JsonVal::Bool(b) => Some(*b),
        _ => None,
    }
}

const TOUCHED_FILES_STATE: &str = ".zing_touched_files";
const MAX_STOP_LISTED_FILES: usize = 12;

fn commit_guard_disabled() -> bool {
    commit_guard_flag_disabled(env::var("ZING_COMMIT_GUARD").ok().as_deref())
}

fn commit_guard_flag_disabled(val: Option<&str>) -> bool {
    matches!(
        val.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "false" | "off" | "no")
    )
}

/// Records file paths modified by `edit_file` / `write_file` in this conversation's scratch ledger.
/// Always emits `{}` (fail-open, never overwrites tool results).
fn handle_post_tool_use(stdin_bytes: &[u8]) -> String {
    if commit_guard_disabled() {
        return "{}".to_string();
    }
    let Ok(raw_str) = std::str::from_utf8(stdin_bytes) else {
        return "{}".to_string();
    };
    let Ok(JsonVal::Obj(fields)) = parse_mini_json(raw_str.trim()) else {
        return "{}".to_string();
    };
    // Skip failed tool invocations so reverted/unapplied edits aren't tracked.
    if get_str(&fields, "error").is_some_and(|e| !e.trim().is_empty()) {
        return "{}".to_string();
    }
    let Some(JsonVal::Obj(tc)) = get_field(&fields, "toolCall") else {
        return "{}".to_string();
    };
    let name = get_str(tc, "name").unwrap_or("");
    if !matches!(name, "edit_file" | "write_file") {
        return "{}".to_string();
    }
    let Some(JsonVal::Obj(args)) = get_field(tc, "args") else {
        return "{}".to_string();
    };
    let raw_target = get_str(args, "Path")
        .or_else(|| get_str(args, "path"))
        .unwrap_or("")
        .trim();
    if raw_target.is_empty() {
        return "{}".to_string();
    }

    let resolved = resolve_touched_path(raw_target, get_str(&fields, "cwd"));
    if is_ignored_touched_path(&resolved, get_str(&fields, "artifactDirectoryPath")) {
        return "{}".to_string();
    }
    let ledger = state_path(&fields, TOUCHED_FILES_STATE);
    record_path_warned(&ledger, &resolved.to_string_lossy());
    "{}".to_string()
}

/// Checks only files edited by *this* conversation across their owning git repos.
/// Nudges at most once per turn (`continuationActive == false`) and returns `{}` (0 tokens) when clean.
fn handle_stop(stdin_bytes: &[u8]) -> String {
    if commit_guard_disabled() {
        return "{}".to_string();
    }
    let Ok(raw_str) = std::str::from_utf8(stdin_bytes) else {
        return "{}".to_string();
    };
    let Ok(JsonVal::Obj(fields)) = parse_mini_json(raw_str.trim()) else {
        return "{}".to_string();
    };

    // 1. Gate on clean normal turn completion (never trap errors, cancellations, busy subagents, or loops)
    if let Some(reason) = get_str(&fields, "terminationReason") {
        if !reason.is_empty() && reason != "NO_TOOL_CALL" {
            return "{}".to_string();
        }
    }
    if get_bool(&fields, "continuationActive") == Some(true) {
        return "{}".to_string();
    }
    if get_bool(&fields, "fullyIdle") == Some(false) {
        return "{}".to_string();
    }

    // 2. Load and deduplicate this conversation's edited file paths
    let Some(ledger) = state_path(&fields, TOUCHED_FILES_STATE) else {
        return "{}".to_string();
    };
    let Ok(raw_ledger) = fs::read_to_string(&ledger) else {
        return "{}".to_string();
    };
    let mut unique_paths: Vec<PathBuf> = Vec::new();
    for line in raw_ledger.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let pb = PathBuf::from(trimmed);
        if !unique_paths.contains(&pb) {
            unique_paths.push(pb);
        }
    }
    if unique_paths.is_empty() {
        let _ = fs::remove_file(&ledger);
        return "{}".to_string();
    }

    // 3. Group edited paths by owning git root (supports multi-repo turns and git worktrees)
    let mut repo_groups: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for p in &unique_paths {
        let Some(root) = find_git_root(p) else {
            continue;
        };
        let Ok(rel) = p.strip_prefix(&root) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            continue;
        }
        if let Some((_, list)) = repo_groups.iter_mut().find(|(r, _)| r == &root) {
            if !list.contains(&rel_str) {
                list.push(rel_str);
            }
        } else {
            repo_groups.push((root, vec![rel_str]));
        }
    }

    // Clear ledger regardless of outcome so intentionally skipped files do not re-nag future Q&A turns;
    // any subsequent edit will re-record cleanly via PostToolUse.
    let _ = fs::remove_file(&ledger);

    if repo_groups.is_empty() {
        return "{}".to_string();
    }

    // 4. Query git read-only per repo for only the paths this conversation touched, plus unpushed commits
    let mut dirty_groups: Vec<(PathBuf, Vec<String>)> = Vec::new();
    let mut ahead_groups: Vec<(PathBuf, String, usize)> = Vec::new();
    for (root, rels) in &repo_groups {
        let dirty = git_dirty_subset(root, rels);
        if !dirty.is_empty() {
            dirty_groups.push((root.clone(), dirty));
        }
        if let Some((branch, ahead)) = git_ahead_count(root) {
            if ahead > 0 {
                ahead_groups.push((root.clone(), branch, ahead));
            }
        }
    }
    if dirty_groups.is_empty() && ahead_groups.is_empty() {
        return "{}".to_string();
    }

    // 5. Emit a single concise continuation nudge listing only this conversation's dirty paths / ahead commits
    let cwd_path = get_str(&fields, "cwd").map(Path::new);
    let mut notes = Vec::new();
    if !dirty_groups.is_empty() {
        let summary = format_dirty_summary(&dirty_groups, cwd_path);
        notes.push(format!(
            "Uncommitted changes remain in files you edited ({summary}). Verify, run secret scan, and commit ONLY these paths (`git add -- <paths> && git commit -m ...`), or briefly explain why they must stay uncommitted."
        ));
    }
    if !ahead_groups.is_empty() {
        let items: Vec<String> = ahead_groups
            .iter()
            .map(|(root, branch, n)| {
                let name = root.file_name().and_then(|s| s.to_str()).unwrap_or("repo");
                format!("{name}: {branch} +{n}")
            })
            .collect();
        notes.push(format!(
            "Unpushed commits remain in repos you edited ({}). Push if permitted by repo policy, or briefly explain why they stay local.",
            items.join("; ")
        ));
    }
    let reason = notes.join(" ");
    format!(
        "{{\"decision\":\"continue\",\"reason\":\"{}\"}}",
        json_escape(&reason)
    )
}

fn resolve_touched_path(raw: &str, cwd: Option<&str>) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(base) = cwd.filter(|s| !s.is_empty()) {
        Path::new(base).join(p)
    } else {
        p.to_path_buf()
    }
}

fn is_ignored_touched_path(path: &Path, artifact_dir: Option<&str>) -> bool {
    if let Some(art) = artifact_dir.filter(|s| !s.is_empty()) {
        if path.starts_with(Path::new(art)) {
            return true;
        }
    }
    path.components().any(|c| c.as_os_str() == ".git")
}

/// Walks ancestors to find the nearest git root (handles both `.git/` directories and `.git` worktree files).
fn find_git_root(path: &Path) -> Option<PathBuf> {
    let start = if path.is_dir() { path } else { path.parent()? };
    for anc in start.ancestors() {
        if anc.join(".git").exists() {
            return Some(anc.to_path_buf());
        }
    }
    None
}

/// Returns `(branch, ahead)` when the current branch tracks an upstream and has unpushed commits.
fn git_ahead_count(repo_root: &Path) -> Option<(String, usize)> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["status", "--porcelain=v2", "--branch"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut branch = "HEAD".to_string();
    let mut ahead = 0usize;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            branch = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for tok in rest.split_whitespace() {
                if let Some(a) = tok.strip_prefix('+') {
                    ahead = a.parse().unwrap_or(0);
                }
            }
        }
    }
    Some((branch, ahead))
}

/// Returns the subset of `rel_paths` that are currently modified, staged, deleted, or untracked.
fn git_dirty_subset(repo_root: &Path, rel_paths: &[String]) -> Vec<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo_root)
        .args(["status", "--porcelain=v1", "-uall", "-z", "--"])
        .args(rel_paths)
        // Read-only: avoids .git/index.lock contention with concurrent agents running git commit
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null());
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    if !out.status.success() || out.stdout.is_empty() {
        return Vec::new();
    }
    parse_porcelain_z_paths(&out.stdout)
}

fn parse_porcelain_z_paths(raw: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut parts = raw.split(|&b| b == 0);
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let xy = &entry[..2];
        // Ignore gitignored entries if ever emitted
        if xy == b"!!" {
            continue;
        }
        let path = String::from_utf8_lossy(&entry[3..]).to_string();
        if !path.is_empty() && !out.contains(&path) {
            out.push(path);
        }
        // Renames/copies emit a trailing NUL-delimited original path token
        if xy[0] == b'R' || xy[0] == b'C' {
            let _ = parts.next();
        }
    }
    out
}

fn format_dirty_summary(groups: &[(PathBuf, Vec<String>)], cwd: Option<&Path>) -> String {
    let show_repo_prefix = groups.len() > 1 || cwd.is_some_and(|c| !c.starts_with(&groups[0].0));
    let mut chunks = Vec::with_capacity(groups.len());
    for (root, files) in groups {
        let shown: Vec<&str> = files
            .iter()
            .take(MAX_STOP_LISTED_FILES)
            .map(String::as_str)
            .collect();
        let mut list = shown.join(", ");
        if files.len() > MAX_STOP_LISTED_FILES {
            list.push_str(&format!(" (+{} more)", files.len() - MAX_STOP_LISTED_FILES));
        }
        if show_repo_prefix {
            let name = root.file_name().and_then(|s| s.to_str()).unwrap_or("repo");
            chunks.push(format!("{name}: {list}"));
        } else {
            chunks.push(list);
        }
    }
    chunks.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_path_invocation_num_gate() {
        assert_eq!(
            parse_invocation_num(br#"{"invocationNum":0,"conversationId":"a"}"#),
            Some(0)
        );
        assert_eq!(parse_invocation_num(br#"{"invocationNum": 0}"#), Some(0));
        assert_eq!(parse_invocation_num(br#"{"invocationNum":1}"#), Some(1));
        assert_eq!(parse_invocation_num(br#"{"invocationNum":12}"#), Some(12));
        assert_eq!(parse_invocation_num(br#"{"conversationId":"a"}"#), Some(0));
    }

    #[test]
    fn rtk_allowlist_positives_and_negatives() {
        // Positives (inherently noisy single commands + safe && chains)
        assert_eq!(
            maybe_rewrite_rtk("cargo test").as_deref(),
            Some("rtk cargo test")
        );
        assert_eq!(
            maybe_rewrite_rtk("cargo check --workspace").as_deref(),
            Some("rtk cargo check --workspace")
        );
        assert_eq!(
            maybe_rewrite_rtk("git diff HEAD~1").as_deref(),
            Some("rtk git diff HEAD~1")
        );
        assert_eq!(
            maybe_rewrite_rtk("rg foo src/").as_deref(),
            Some("rtk rg foo src/")
        );
        assert_eq!(
            maybe_rewrite_rtk("./gradlew assembleDebug").as_deref(),
            Some("rtk ./gradlew assembleDebug")
        );
        assert_eq!(
            maybe_rewrite_rtk("docker logs mybox").as_deref(),
            Some("rtk docker logs mybox")
        );
        assert_eq!(
            maybe_rewrite_rtk("bun test").as_deref(),
            Some("rtk bun test")
        );
        assert_eq!(
            maybe_rewrite_rtk("cargo test && cargo build --release").as_deref(),
            Some("rtk cargo test && rtk cargo build --release")
        );
        assert_eq!(
            maybe_rewrite_rtk("cargo test && ls -lh target/release/app").as_deref(),
            Some("rtk cargo test && ls -lh target/release/app")
        );
        assert_eq!(
            maybe_rewrite_rtk("cargo test && cargo build --release && cargo clippy").as_deref(),
            Some("rtk cargo test && rtk cargo build --release && rtk cargo clippy")
        );

        // Negatives (tiny outputs, pipes, redirects, ||, ;, SSH, already wrapped)
        assert!(maybe_rewrite_rtk("git status").is_none());
        assert!(maybe_rewrite_rtk("git status && ls").is_none());
        assert!(maybe_rewrite_rtk("ls -la").is_none());
        assert!(maybe_rewrite_rtk("php -l index.php").is_none());
        assert!(maybe_rewrite_rtk("git diff --stat").is_none());
        assert!(maybe_rewrite_rtk("git log -n 5 --oneline").is_none());
        assert!(maybe_rewrite_rtk("rg -c foo src/").is_none());
        assert!(maybe_rewrite_rtk("rg foo src/ | head -n 5").is_none());
        assert!(maybe_rewrite_rtk("cargo test || true").is_none());
        assert!(maybe_rewrite_rtk("cargo test; echo done").is_none());
        assert!(maybe_rewrite_rtk("ssh host cargo test").is_none());
        assert!(maybe_rewrite_rtk("rtk cargo test").is_none());
        assert!(maybe_rewrite_rtk("zing check 'cargo test'").is_none());
        assert!(maybe_rewrite_rtk("cargo test --message-format=short").is_none());
        assert!(maybe_rewrite_rtk("cargo test --quiet").is_none());
        assert!(maybe_rewrite_rtk("cargo build -q --release").is_none());
        // 6-segment && chain allowed; 7-segment rejected
        assert_eq!(
            maybe_rewrite_rtk("echo 1 && echo 2 && echo 3 && echo 4 && echo 5 && cargo test")
                .as_deref(),
            Some("echo 1 && echo 2 && echo 3 && echo 4 && echo 5 && rtk cargo test")
        );
        assert!(maybe_rewrite_rtk(
            "echo 1 && echo 2 && echo 3 && echo 4 && echo 5 && echo 6 && cargo test"
        )
        .is_none());
    }

    #[test]
    fn rtk_skips_single_file_rg_and_rewrites_only_large_ls() {
        let tmp = env::temp_dir().join("zing-hook-rg-ls-test");
        let _ = fs::remove_dir_all(&tmp);
        let small = tmp.join("small");
        let large = tmp.join("large");
        fs::create_dir_all(&small).unwrap();
        fs::create_dir_all(&large).unwrap();
        let file = small.join("one.rs");
        fs::write(&file, "fn x() {}\n").unwrap();
        for idx in 0..27 {
            fs::write(large.join(format!("f{idx}.txt")), "x").unwrap();
        }

        assert!(maybe_rewrite_rtk(&format!("rg fn {}", file.display())).is_none());
        assert!(maybe_rewrite_rtk(&format!("rg -e fn {}", file.display())).is_none());
        assert_eq!(
            maybe_rewrite_rtk(&format!("rg fn {}", small.display())).as_deref(),
            Some(format!("rtk rg fn {}", small.display()).as_str())
        );
        assert!(maybe_rewrite_rtk(&format!("ls -la {}", small.display())).is_none());
        assert_eq!(
            maybe_rewrite_rtk(&format!("ls -la {}", large.display())).as_deref(),
            Some(format!("rtk ls -la {}", large.display()).as_str())
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn context_gauge_debounces_and_resets_cleanly() {
        let tmp = env::temp_dir().join("zing-hook-ctx-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let tr = tmp.join("transcript.jsonl");
        let write_tr = |inp: u64, cache: u64| {
            fs::write(
                &tr,
                format!("{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":{inp},\"cache_read_tokens\":{cache}}}\n"),
            )
            .unwrap();
        };

        let make_payload = |inv: u32| {
            format!(
                "{{\"hookEventName\":\"PreInvocation\",\"invocationNum\":{inv},\"transcriptPath\":\"{}\",\"artifactDirectoryPath\":\"{}\"}}",
                tr.display(),
                tmp.display()
            )
        };

        write_tr(50_000, 80_000); // 130k -> bucket 1
        assert_eq!(handle_pre_invocation(make_payload(2).as_bytes()), "{}");
        let first = handle_pre_invocation(make_payload(0).as_bytes());
        assert!(first.contains("\"systemMessage\":\"\""));
        assert!(first.contains("user_markdown"));
        assert!(first.contains("130k"));
        // Repeated turn in same bucket -> silent
        assert_eq!(handle_pre_invocation(make_payload(0).as_bytes()), "{}");

        // Jump to 210k -> bucket 2 emits a single model-visible nudge, then debounces.
        write_tr(10_000, 200_000);
        let second = handle_pre_invocation(make_payload(0).as_bytes());
        assert!(second.contains("210k"));
        assert!(second.contains("\"[zing] Context ~210k."));
        assert_eq!(handle_pre_invocation(make_payload(0).as_bytes()), "{}");

        // After /compact down to 40k -> resets state cleanly
        write_tr(40_000, 0);
        assert_eq!(handle_pre_invocation(make_payload(0).as_bytes()), "{}");
        write_tr(125_000, 0);
        assert!(handle_pre_invocation(make_payload(0).as_bytes()).contains("125k"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn read_guard_denies_once_then_allows_large_code_file() {
        let tmp = env::temp_dir().join("zing-hook-read-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let big = tmp.join("big.rs");
        let mut content = String::new();
        for idx in 0..800 {
            content.push_str(&format!("pub fn func_{idx}() -> usize {{ {idx} }}\n"));
        }
        assert!(content.len() > 24 * 1024 && content.len() < 35 * 1024);
        fs::write(&big, content).unwrap();

        let payload = format!(
            "{{\"toolCall\":{{\"name\":\"read_file\",\"args\":{{\"Path\":\"{}\"}}}},\"artifactDirectoryPath\":\"{}\"}}",
            big.display(),
            tmp.display()
        );
        let first = handle_pre_tool_use(payload.as_bytes());
        assert!(first.contains("\"decision\":\"deny\""));
        assert!(first.contains(">24 KB"));
        assert!(first.contains("Symbol map"));
        let second = handle_pre_tool_use(payload.as_bytes());
        assert_eq!(second, "{\"decision\":\"allow\"}");

        let bounded = format!(
            "{{\"toolCall\":{{\"name\":\"read_file\",\"args\":{{\"Path\":\"{}\",\"StartLine\":1,\"EndLine\":50}}}},\"artifactDirectoryPath\":\"{}\"}}",
            big.display(),
            tmp.display()
        );
        assert_eq!(
            handle_pre_tool_use(bounded.as_bytes()),
            "{\"decision\":\"allow\"}"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn read_guard_catches_large_step_output_log_once() {
        let tmp = env::temp_dir().join("zing-hook-steplog-test");
        let _ = fs::remove_dir_all(&tmp);
        let step_dir = tmp.join(".system_generated/steps/1");
        fs::create_dir_all(&step_dir).unwrap();
        let log = step_dir.join("output.txt");
        fs::write(&log, "x".repeat(21 * 1024)).unwrap();

        let payload = format!(
            "{{\"toolCall\":{{\"name\":\"read_file\",\"args\":{{\"Path\":\"{}\"}}}},\"artifactDirectoryPath\":\"{}\"}}",
            log.display(),
            tmp.display()
        );
        let first = handle_pre_tool_use(payload.as_bytes());
        assert!(first.contains("\"decision\":\"deny\""));
        assert!(first.contains(">20 KB"));
        assert_eq!(
            handle_pre_tool_use(payload.as_bytes()),
            "{\"decision\":\"allow\"}"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pre_tool_use_never_rewrites_or_denies_grep() {
        let payload =
            r#"{"toolCall":{"name":"run_command","args":{"CommandLine":"grep -rn foo src/"}}}"#;
        assert_eq!(
            handle_pre_tool_use(payload.as_bytes()),
            "{\"decision\":\"allow\"}"
        );
    }

    #[test]
    fn context_gauge_fires_mid_turn_on_stride_and_skips_off_stride() {
        let tmp = env::temp_dir().join("zing-hook-ctx-stride-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let tr = tmp.join("transcript.jsonl");
        let write_tr = |inp: u64, cache: u64| {
            fs::write(
                &tr,
                format!("{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":{inp},\"cache_read_tokens\":{cache}}}\n"),
            )
            .unwrap();
        };
        let make_payload = |inv: u32| {
            format!(
                "{{\"hookEventName\":\"PreInvocation\",\"invocationNum\":{inv},\"transcriptPath\":\"{}\",\"artifactDirectoryPath\":\"{}\"}}",
                tr.display(),
                tmp.display()
            )
        };

        write_tr(50_000, 80_000); // 130k -> bucket 1
        assert_eq!(handle_pre_invocation(make_payload(2).as_bytes()), "{}");
        let on_stride = handle_pre_invocation(make_payload(8).as_bytes());
        assert!(on_stride.contains("user_markdown"));
        assert!(on_stride.contains("130k"));
        assert_eq!(handle_pre_invocation(make_payload(16).as_bytes()), "{}");

        write_tr(10_000, 200_000); // 210k -> bucket 2
        let second = handle_pre_invocation(make_payload(16).as_bytes());
        assert!(second.contains("210k"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn context_gauge_warns_earlier_for_orchestrator_models() {
        let tmp = env::temp_dir().join("zing-hook-ctx-orch-test");
        let _ = fs::remove_dir_all(&tmp);
        let orch_dir = tmp.join("orch");
        let std_dir = tmp.join("std");
        fs::create_dir_all(&orch_dir).unwrap();
        fs::create_dir_all(&std_dir).unwrap();

        let orch_tr = orch_dir.join("transcript.jsonl");
        fs::write(
            &orch_tr,
            r#"{"type":"PLANNER_RESPONSE","model":"gemini-pro-orchestrator-neon","input_tokens":60000,"cache_read_tokens":100000}
"#,
        )
        .unwrap();
        let orch_payload = format!(
            "{{\"hookEventName\":\"PreInvocation\",\"invocationNum\":0,\"transcriptPath\":\"{}\",\"artifactDirectoryPath\":\"{}\"}}",
            orch_tr.display(),
            orch_dir.display()
        );
        let orch_out = handle_pre_invocation(orch_payload.as_bytes());
        assert!(orch_out.contains("(Orchestrator)"));
        assert!(orch_out.contains("Dual-cache TTL"));
        assert!(orch_out.contains("Dual-cache busts spike >150k"));
        assert!(orch_out.contains("160k"));

        let std_tr = std_dir.join("transcript.jsonl");
        fs::write(
            &std_tr,
            r#"{"type":"PLANNER_RESPONSE","model":"gemini-4-neon-high","input_tokens":60000,"cache_read_tokens":100000,"content":"Discussed Orchestrator and \"model\":\"orchestrator-neon\" in prose."}
"#,
        )
        .unwrap();
        let std_payload = format!(
            "{{\"hookEventName\":\"PreInvocation\",\"invocationNum\":0,\"transcriptPath\":\"{}\",\"artifactDirectoryPath\":\"{}\"}}",
            std_tr.display(),
            std_dir.display()
        );
        let std_out = handle_pre_invocation(std_payload.as_bytes());
        assert!(!std_out.contains("(Orchestrator)"));
        assert!(std_out.contains("\"systemMessage\":\"\""));
        assert!(std_out.contains("Consider `/compact` soon"));

        // Escaped `\"model\":\"orchestrator\"` before the real `"model"` key must also be ignored.
        let escaped_line = br#"{"type":"PLANNER_RESPONSE","content":"example \"model\":\"orchestrator-neon\"","model":"gemini-4-neon-high"}"#;
        assert_eq!(
            extract_json_str_bytes(escaped_line, b"\"model\""),
            Some(&b"gemini-4-neon-high"[..])
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rtk_skips_rg_context_flags_but_rewrites_plain_rg() {
        assert_eq!(
            maybe_rewrite_rtk("rg -n foo src/").as_deref(),
            Some("rtk rg -n foo src/")
        );
        assert!(maybe_rewrite_rtk("rg -n -A 5 foo src/").is_none());
        assert!(maybe_rewrite_rtk("rg -B 2 foo src/").is_none());
        assert!(maybe_rewrite_rtk("rg -C 2 foo src/").is_none());
        assert!(maybe_rewrite_rtk("rg -C2 foo src/").is_none());
        assert!(maybe_rewrite_rtk("rg -A10 foo src/").is_none());
        assert!(maybe_rewrite_rtk("rg --context=3 foo src/").is_none());
        assert!(maybe_rewrite_rtk("rg --after-context=2 foo src/").is_none());
        assert!(maybe_rewrite_rtk("rg --before-context=2 foo src/").is_none());
    }

    #[test]
    fn rtk_does_not_split_quoted_and_chains() {
        assert!(maybe_rewrite_rtk(
            "zing offload --cmd 'rustfmt --edition 2021 --check src/lib.rs && cargo test -p foo' /tmp/repo"
        )
        .is_none());
        assert!(maybe_rewrite_rtk(
            "rustfmt src/lib.rs && zing offload --cmd 'rustfmt --check src/lib.rs && cargo test' /tmp/repo"
        )
        .is_none());
        assert!(maybe_rewrite_rtk("ssh host 'cd /app && cargo test'").is_none());
        assert!(maybe_rewrite_rtk("bash -lc \"cd /app && git diff\"").is_none());
        assert_eq!(
            maybe_rewrite_rtk(
                "cd /tmp/repo && cargo test && zing offload --cmd 'cargo clippy && cargo test' /tmp/repo"
            )
            .as_deref(),
            Some("cd /tmp/repo && rtk cargo test && zing offload --cmd 'cargo clippy && cargo test' /tmp/repo")
        );
    }

    #[test]
    fn global_disable_switch_bypasses_all_hooks() {
        assert_eq!(
            disabled_response("pre-tool-use", Some("1")),
            Some("{\"decision\":\"allow\"}")
        );
        assert_eq!(disabled_response("session-start", Some("1")), Some("{}"));
        assert_eq!(disabled_response("pre-invocation", Some("1")), Some("{}"));
        assert_eq!(disabled_response("post-tool-use", Some("1")), Some("{}"));
        assert_eq!(disabled_response("stop", Some("1")), Some("{}"));
        assert_eq!(disabled_response("pre-tool-use", None), None);
        assert_eq!(disabled_response("pre-tool-use", Some("0")), None);
        assert!(commit_guard_flag_disabled(Some("0")));
        assert!(commit_guard_flag_disabled(Some("false")));
        assert!(!commit_guard_flag_disabled(Some("1")));
        assert!(!commit_guard_flag_disabled(None));
    }

    #[test]
    fn read_burst_guard_catches_parallel_midsize_code_reads_once() {
        let tmp = env::temp_dir().join("zing-hook-read-burst-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        // Create 5 code files of ~20 KB each (each >=12 KB floor & <24 KB single-file limit; 100 KB total > 96 KB burst)
        let mut files = Vec::new();
        for idx in 0..5 {
            let f = tmp.join(format!("mod_{idx}.rs"));
            let mut src = String::new();
            for j in 0..600 {
                src.push_str(&format!("pub fn f_{idx}_{j}() -> usize {{ {j} }}\n"));
            }
            assert!(src.len() >= 19 * 1024 && src.len() < 24 * 1024);
            fs::write(&f, src).unwrap();
            files.push(f);
        }
        let tiny = tmp.join("tiny.rs");
        fs::write(&tiny, "pub fn tiny() -> usize { 1 }\n").unwrap();

        let make_req = |p: &Path| {
            format!(
                "{{\"toolCall\":{{\"name\":\"read_file\",\"args\":{{\"Path\":\"{}\"}}}},\"artifactDirectoryPath\":\"{}\"}}",
                p.display(),
                tmp.display()
            )
        };

        // First 4 files (~80 KB total) pass; 5th (~100 KB > 96 KB) trips burst guard once, then allows on retry
        for f in &files[..4] {
            assert_eq!(
                handle_pre_tool_use(make_req(f).as_bytes()),
                "{\"decision\":\"allow\"}"
            );
        }
        // Tiny files (<12 KB floor) must NEVER be burst-denied even when burst sum is near limit
        assert_eq!(
            handle_pre_tool_use(make_req(&tiny).as_bytes()),
            "{\"decision\":\"allow\"}"
        );
        let fifth = handle_pre_tool_use(make_req(&files[4]).as_bytes());
        assert!(fifth.contains("\"decision\":\"deny\""));
        assert!(fifth.contains("Unbounded read burst"));
        assert!(fifth.contains("Symbol map"));
        assert_eq!(
            handle_pre_tool_use(make_req(&files[4]).as_bytes()),
            "{\"decision\":\"allow\"}"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rtk_rewrites_safe_multiline_blocks_and_skips_control_flow() {
        let script = "set -e\nexport PATH=\"$HOME/.cargo/bin:$PATH\"\ncargo fmt --all -- --check\ncargo clippy --workspace --all-targets -- -D warnings\ncargo test --workspace";
        assert_eq!(
            maybe_rewrite_rtk(script).as_deref(),
            Some("set -e\nexport PATH=\"$HOME/.cargo/bin:$PATH\"\ncargo fmt --all -- --check\nrtk cargo clippy --workspace --all-targets -- -D warnings\nrtk cargo test --workspace")
        );
        // Control-flow blocks and line continuations fail open
        assert!(maybe_rewrite_rtk("for p in a b\ndo\ncargo test -p $p\ndone").is_none());
        assert!(maybe_rewrite_rtk("if true\nthen\ncargo test\nfi").is_none());
        assert!(maybe_rewrite_rtk("cargo test \\\n  --workspace").is_none());
        assert!(maybe_rewrite_rtk("set -e\ncargo test | tail -n 20").is_none());
    }

    #[test]
    fn read_burst_window_expires_stale_entries() {
        let tmp = env::temp_dir().join("zing-hook-read-burst-expire-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let bf = Some(tmp.join(".zing_read_burst"));

        // Two 20 KB reads at t=1000: second trips >36 KB
        assert_eq!(check_and_record_read_burst(&bf, 20_000, 1000, 36_864), None);
        assert_eq!(
            check_and_record_read_burst(&bf, 20_000, 1005, 36_864),
            Some(40_000)
        );
        // After 20s (>15s window), previous entry expired so 20 KB passes cleanly
        assert_eq!(check_and_record_read_burst(&bf, 20_000, 1020, 36_864), None);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn detects_live_context_ui_in_settings() {
        assert!(settings_has_live_context_ui(
            r#"{"usageIndicators": ["context", "quota"]}"#
        ));
        assert!(settings_has_live_context_ui(
            r#"{"statusLine": {"type": "command", "command": "zing statusline"}}"#
        ));
        assert!(!settings_has_live_context_ui(
            r#"{"statusLine": {"type": "command", "command": "zing statusline", "enabled": false}}"#
        ));
        assert!(!settings_has_live_context_ui(
            r#"{"usageIndicators": ["quota"], "statusLine": null}"#
        ));
    }

    #[test]
    fn post_tool_use_and_stop_guard_are_concurrency_safe() {
        let tmp = env::temp_dir().join("zing-hook-stop-commit-guard-test");
        let _ = fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        let art = tmp.join("art");
        let outside = tmp.join("outside.txt");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&art).unwrap();

        let git_ok = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["init", "-q"])
            .status()
            .is_ok_and(|s| s.success());
        if !git_ok {
            let _ = fs::remove_dir_all(&tmp);
            return;
        }
        let _ = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["config", "user.email", "test@example.com"])
            .status();
        let _ = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["config", "user.name", "Test"])
            .status();

        let mine = repo.join("mine.rs");
        let peer = repo.join("peer.rs");
        fs::write(&mine, "fn v1() {}\n").unwrap();
        fs::write(&peer, "fn peer_v1() {}\n").unwrap();
        assert!(Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["add", "--", "mine.rs", "peer.rs"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["commit", "-q", "-m", "init"])
            .status()
            .unwrap()
            .success());

        // Simulate concurrent peer dirtying peer.rs AND this session editing mine.rs + non-git outside.txt + artifact
        fs::write(&peer, "fn peer_dirty() {}\n").unwrap();
        fs::write(&mine, "fn v2() {}\n").unwrap();
        fs::write(&outside, "not in git\n").unwrap();
        let art_note = art.join("plan.md");
        fs::write(&art_note, "# Plan\n").unwrap();

        let post_payload = |tool: &str, path: &Path, err: &str| {
            format!(
                "{{\"toolCall\":{{\"name\":\"{tool}\",\"args\":{{\"Path\":\"{}\"}}}},\"error\":\"{err}\",\"artifactDirectoryPath\":\"{}\",\"cwd\":\"{}\"}}",
                path.display(),
                art.display(),
                repo.display()
            )
        };
        // Failed edits, non-edit tools, and artifact writes must be ignored
        assert_eq!(
            handle_post_tool_use(post_payload("edit_file", &peer, "boom").as_bytes()),
            "{}"
        );
        assert_eq!(
            handle_post_tool_use(post_payload("read_file", &peer, "").as_bytes()),
            "{}"
        );
        assert_eq!(
            handle_post_tool_use(post_payload("write_file", &art_note, "").as_bytes()),
            "{}"
        );
        // Valid edits recorded
        assert_eq!(
            handle_post_tool_use(post_payload("edit_file", &mine, "").as_bytes()),
            "{}"
        );
        assert_eq!(
            handle_post_tool_use(post_payload("write_file", &outside, "").as_bytes()),
            "{}"
        );

        // Non-normal stop or continuationActive=true or fullyIdle=false must NOT block or wipe ledger
        let err_stop = format!(
            "{{\"terminationReason\":\"ERROR\",\"fullyIdle\":true,\"continuationActive\":false,\"artifactDirectoryPath\":\"{}\",\"cwd\":\"{}\"}}",
            art.display(),
            repo.display()
        );
        assert_eq!(handle_stop(err_stop.as_bytes()), "{}");

        let busy_stop = format!(
            "{{\"terminationReason\":\"NO_TOOL_CALL\",\"fullyIdle\":false,\"continuationActive\":false,\"artifactDirectoryPath\":\"{}\",\"cwd\":\"{}\"}}",
            art.display(),
            repo.display()
        );
        assert_eq!(handle_stop(busy_stop.as_bytes()), "{}");

        let cont_stop = format!(
            "{{\"terminationReason\":\"NO_TOOL_CALL\",\"fullyIdle\":true,\"continuationActive\":true,\"artifactDirectoryPath\":\"{}\",\"cwd\":\"{}\"}}",
            art.display(),
            repo.display()
        );
        assert_eq!(handle_stop(cont_stop.as_bytes()), "{}");

        // Normal Stop catches ONLY mine.rs (ignores peer.rs and non-git outside.txt) and clears ledger
        let normal_stop = format!(
            "{{\"terminationReason\":\"NO_TOOL_CALL\",\"fullyIdle\":true,\"continuationActive\":false,\"artifactDirectoryPath\":\"{}\",\"cwd\":\"{}\"}}",
            art.display(),
            repo.display()
        );
        let resp = handle_stop(normal_stop.as_bytes());
        assert!(resp.contains("\"decision\":\"continue\""), "got: {resp}");
        assert!(resp.contains("mine.rs"), "got: {resp}");
        assert!(
            !resp.contains("peer.rs"),
            "must not flag peer's dirty file: {resp}"
        );
        assert!(
            !resp.contains("outside.txt"),
            "must not flag non-git file: {resp}"
        );

        // Second Stop with no new edits passes cleanly (ledger was cleared)
        assert_eq!(handle_stop(normal_stop.as_bytes()), "{}");

        // Edit + commit mine.rs while peer.rs stays dirty -> Stop passes cleanly with 0 tokens
        fs::write(&mine, "fn v3() {}\n").unwrap();
        assert_eq!(
            handle_post_tool_use(post_payload("edit_file", &mine, "").as_bytes()),
            "{}"
        );
        assert!(Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["add", "--", "mine.rs"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["commit", "-q", "-m", "v3"])
            .status()
            .unwrap()
            .success());
        assert_eq!(handle_stop(normal_stop.as_bytes()), "{}");

        let _ = fs::remove_dir_all(&tmp);
    }
}
