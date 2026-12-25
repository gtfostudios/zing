//! Antigravity `transcript.jsonl` / `transcript_full.jsonl` profiler (`zing trace-digest`).
//!
//! Streams 50 MB+ conversation transcripts line-by-line in pure Rust (`0` LLM tokens) to report
//! cumulative & peak context tokens, model mix, top cache-busting tool outputs, and errors/denials.

use crate::skill_audit::{parse_mini_json, JsonVal};
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::UNIX_EPOCH;

const DEFAULT_TOP_STEPS: usize = 5;
const DEFAULT_LIST_LIMIT: usize = 12;

struct PendingToolCall {
    name: String,
    preview: String,
}

#[derive(Default)]
struct TraceSummary {
    user_turns: usize,
    planner_calls: usize,
    tool_steps: usize,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    peak_turn_context: u64,
    models: BTreeMap<String, usize>,
    tool_counts: BTreeMap<String, usize>,
    heavy_steps: Vec<(usize, usize, String)>, // (bytes, step_idx, label)
    issues: Vec<String>,
}

pub fn run(args: &[String]) -> ExitCode {
    let mut brain_dir: Option<PathBuf> = None;
    let mut top_n = DEFAULT_TOP_STEPS;
    let mut list_mode = false;
    let mut target: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--brain-dir" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    brain_dir = Some(PathBuf::from(p));
                } else {
                    eprintln!("zing trace-digest: --brain-dir requires a directory");
                    return ExitCode::from(2);
                }
            }
            "--top" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    top_n = n.clamp(1, 50);
                } else {
                    eprintln!("zing trace-digest: --top requires an integer");
                    return ExitCode::from(2);
                }
            }
            "--list" | "-l" => list_mode = true,
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing trace-digest [--list] [--top <N>] [--brain-dir <dir>] [conv_id_prefix | latest | /path/to/transcript.jsonl]"
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("zing trace-digest: unknown option '{other}'");
                return ExitCode::from(2);
            }
            other => target = Some(other.to_string()),
        }
        i += 1;
    }

    // Direct transcript file path shortcut
    if let Some(ref t) = target {
        let p = Path::new(t);
        if p.is_file() {
            return digest_transcript_file(p, t, top_n);
        }
    }

    let Some(bdir) = brain_dir.or_else(resolve_default_brain_dir) else {
        eprintln!("zing trace-digest: could not locate Antigravity brain directory");
        return ExitCode::from(1);
    };

    if list_mode {
        let limit = if top_n == DEFAULT_TOP_STEPS {
            DEFAULT_LIST_LIMIT
        } else {
            top_n
        };
        return list_heaviest_conversations(&bdir, limit);
    }

    let query = target.as_deref().unwrap_or("latest");
    let Some((conv_id, transcript_path)) = find_conversation_transcript(&bdir, query) else {
        eprintln!(
            "zing trace-digest: no conversation transcript matching '{}' in {}",
            query,
            bdir.display()
        );
        return ExitCode::from(1);
    };

    digest_transcript_file(&transcript_path, &conv_id, top_n)
}

fn resolve_default_brain_dir() -> Option<PathBuf> {
    let home = PathBuf::from(env::var("HOME").ok()?);
    for candidate in [
        ".gemini/antigravity-cli/brain",
        ".gemini/antigravity/brain",
        ".gemini/antigravity-ide/brain",
    ] {
        let p = home.join(candidate);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn pick_transcript_file(conv_dir: &Path) -> Option<PathBuf> {
    let logs = conv_dir.join(".system_generated/logs");
    let full = logs.join("transcript_full.jsonl");
    if full.is_file() {
        return Some(full);
    }
    let compact = logs.join("transcript.jsonl");
    if compact.is_file() {
        return Some(compact);
    }
    None
}

fn conv_dir_bytes(conv_dir: &Path, depth_left: u8) -> u64 {
    let Ok(entries) = fs::read_dir(conv_dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else {
            continue;
        };
        if ft.is_file() {
            if let Ok(m) = e.metadata() {
                sum = sum.saturating_add(m.len());
            }
        } else if ft.is_dir() && depth_left > 0 {
            sum = sum.saturating_add(conv_dir_bytes(&e.path(), depth_left - 1));
        }
    }
    sum
}

fn list_heaviest_conversations(brain_dir: &Path, limit: usize) -> ExitCode {
    let Ok(entries) = fs::read_dir(brain_dir) else {
        eprintln!("zing trace-digest: failed reading {}", brain_dir.display());
        return ExitCode::from(1);
    };

    let mut rows: Vec<(u64, u64, String, bool)> = Vec::new();
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        let bytes = conv_dir_bytes(&p, 3);
        total_bytes = total_bytes.saturating_add(bytes);
        let mtime = pick_transcript_file(&p)
            .and_then(|tp| tp.metadata().ok())
            .or_else(|| entry.metadata().ok())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let has_transcript = pick_transcript_file(&p).is_some();
        rows.push((bytes, mtime, id, has_transcript));
    }

    rows.sort_by_key(|a| std::cmp::Reverse(a.0));
    println!(
        "[zing trace-digest --list] {} conversations ({:.2} GB total in {})",
        rows.len(),
        total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        brain_dir.display()
    );
    for (bytes, _mtime, id, has_tr) in rows.into_iter().take(limit) {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        let tag = if has_tr { "" } else { " (no transcript)" };
        println!("  {id}  {mb:>6.1} MB{tag}");
    }
    ExitCode::SUCCESS
}

fn find_conversation_transcript(brain_dir: &Path, query: &str) -> Option<(String, PathBuf)> {
    let entries = fs::read_dir(brain_dir).ok()?;
    let want_latest = query.eq_ignore_ascii_case("latest");
    let mut best_latest: Option<(u64, String, PathBuf)> = None;

    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        let Some(tp) = pick_transcript_file(&p) else {
            continue;
        };
        if !want_latest {
            if id == query || id.starts_with(query) {
                return Some((id, tp));
            }
            continue;
        }
        let mtime = tp
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if best_latest
            .as_ref()
            .is_none_or(|(best_t, ..)| mtime > *best_t)
        {
            best_latest = Some((mtime, id, tp));
        }
    }
    best_latest.map(|(_, id, tp)| (id, tp))
}

fn digest_transcript_file(path: &Path, label: &str, top_n: usize) -> ExitCode {
    let file_bytes = path.metadata().map(|m| m.len()).unwrap_or(0);
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("zing trace-digest: failed opening {}: {e}", path.display());
            return ExitCode::from(1);
        }
    };
    let reader = BufReader::new(file);
    let summary = analyze_transcript_lines(reader.lines().map_while(Result::ok));

    println!(
        "[zing trace-digest] {label} ({:.1} KB log: {})",
        file_bytes as f64 / 1024.0,
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("transcript.jsonl")
    );
    println!(
        "  Steps: {} user turn(s), {} model call(s), {} tool result(s)",
        summary.user_turns, summary.planner_calls, summary.tool_steps
    );
    println!(
        "  Tokens: input={} | cache_read={} | output={} | peak_turn_ctx={}",
        summary.input_tokens,
        summary.cache_read_tokens,
        summary.output_tokens,
        summary.peak_turn_context
    );

    if !summary.models.is_empty() {
        let m_str = summary
            .models
            .iter()
            .map(|(m, c)| format!("{m} ({c}x)"))
            .collect::<Vec<_>>()
            .join(", ");
        println!("  Models: {m_str}");
    }

    if !summary.tool_counts.is_empty() {
        let mut tc_vec: Vec<(&String, &usize)> = summary.tool_counts.iter().collect();
        tc_vec.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let tc_str = tc_vec
            .into_iter()
            .take(8)
            .map(|(t, c)| format!("{t}={c}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!("  Tools: {tc_str}");
    }

    if !summary.heavy_steps.is_empty() {
        println!(
            "  Largest tool/step payloads (top {}):",
            top_n.min(summary.heavy_steps.len())
        );
        for (bytes, idx, desc) in summary.heavy_steps.iter().take(top_n) {
            println!(
                "    step #{idx:<4} {:>6.1} KB  {desc}",
                *bytes as f64 / 1024.0
            );
        }
    }

    if summary.issues.is_empty() {
        println!("  Issues: 0 errors / permission denials");
    } else {
        println!("  Issues ({}):", summary.issues.len());
        for iss in summary.issues.iter().take(8) {
            println!("    - {iss}");
        }
    }

    ExitCode::SUCCESS
}

fn get_obj_field<'a>(entries: &'a [(String, JsonVal)], key: &str) -> Option<&'a JsonVal> {
    entries
        .iter()
        .find_map(|(k, v)| if k == key { Some(v) } else { None })
}

fn get_str<'a>(entries: &'a [(String, JsonVal)], key: &str) -> Option<&'a str> {
    match get_obj_field(entries, key)? {
        JsonVal::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn get_u64(entries: &[(String, JsonVal)], key: &str) -> u64 {
    match get_obj_field(entries, key) {
        Some(JsonVal::Num(n)) if *n >= 0.0 => *n as u64,
        _ => 0,
    }
}

fn extract_tool_preview(args_val: Option<&JsonVal>) -> String {
    let Some(JsonVal::Obj(fields)) = args_val else {
        return String::new();
    };
    for key in [
        "Path",
        "CommandLine",
        "toolSummary",
        "query",
        "Role",
        "Description",
    ] {
        if let Some(s) = get_str(fields, key) {
            let clean = s.trim_matches('"').trim();
            if !clean.is_empty() {
                let single_line = clean.lines().next().unwrap_or(clean).trim();
                return if single_line.chars().count() <= 58 {
                    single_line.to_string()
                } else {
                    let mut cut: String = single_line.chars().take(57).collect();
                    cut.push('…');
                    cut
                };
            }
        }
    }
    String::new()
}

fn analyze_transcript_lines<I>(lines: I) -> TraceSummary
where
    I: IntoIterator<Item = String>,
{
    let mut sum = TraceSummary::default();
    let mut pending_tools: std::collections::VecDeque<PendingToolCall> =
        std::collections::VecDeque::new();

    for raw in lines {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(JsonVal::Obj(fields)) = parse_mini_json(trimmed) else {
            continue;
        };

        let step_idx = get_u64(&fields, "step_index") as usize;
        let step_type = get_str(&fields, "type").unwrap_or("");
        let status = get_str(&fields, "status").unwrap_or("DONE");

        match step_type {
            "USER_INPUT" => {
                sum.user_turns += 1;
            }
            "PLANNER_RESPONSE" => {
                sum.planner_calls += 1;
                let inp = get_u64(&fields, "input_tokens");
                let cache = get_u64(&fields, "cache_read_tokens");
                let out = get_u64(&fields, "output_tokens");
                sum.input_tokens = sum.input_tokens.saturating_add(inp);
                sum.cache_read_tokens = sum.cache_read_tokens.saturating_add(cache);
                sum.output_tokens = sum.output_tokens.saturating_add(out);
                let turn_ctx = inp.saturating_add(cache);
                if turn_ctx > sum.peak_turn_context {
                    sum.peak_turn_context = turn_ctx;
                }
                if let Some(m) = get_str(&fields, "model").filter(|s| !s.is_empty()) {
                    *sum.models.entry(m.to_string()).or_insert(0) += 1;
                }
                if let Some(JsonVal::Arr(tcs)) = get_obj_field(&fields, "tool_calls") {
                    for tc in tcs {
                        if let JsonVal::Obj(tc_fields) = tc {
                            let tname = get_str(tc_fields, "name").unwrap_or("tool").to_string();
                            let preview = extract_tool_preview(get_obj_field(tc_fields, "args"));
                            *sum.tool_counts.entry(tname.clone()).or_insert(0) += 1;
                            pending_tools.push_back(PendingToolCall {
                                name: tname,
                                preview,
                            });
                        }
                    }
                }
            }
            "GENERIC" => {
                sum.tool_steps += 1;
                let paired = pending_tools.pop_front();
                let content = get_str(&fields, "content").unwrap_or("");
                let byte_len = content.len().max(trimmed.len());
                let label = match paired {
                    Some(ref pt) if !pt.preview.is_empty() => {
                        format!("{} ({})", pt.name, pt.preview)
                    }
                    Some(ref pt) => pt.name.clone(),
                    None => "tool_output".to_string(),
                };
                sum.heavy_steps.push((byte_len, step_idx, label.clone()));

                let exit_nonzero = match get_obj_field(&fields, "exit_code") {
                    Some(JsonVal::Num(n)) => (*n as i64) != 0,
                    _ => false,
                };
                let low = content.to_ascii_lowercase();
                if status == "ERROR" || status == "CANCELED" {
                    sum.issues
                        .push(format!("step #{step_idx} [{status}] {label}"));
                } else if low.contains("permission denied")
                    || low.contains("tool execution was canceled")
                    || low.contains("soft-denied")
                    || low.contains("timed out waiting for permission")
                {
                    sum.issues
                        .push(format!("step #{step_idx} [PERMISSION/CANCEL] {label}"));
                } else if exit_nonzero && sum.issues.len() < 12 {
                    sum.issues
                        .push(format!("step #{step_idx} [NONZERO_EXIT] {label}"));
                }
            }
            _ => {}
        }
    }

    sum.heavy_steps.sort_by_key(|a| std::cmp::Reverse(a.0));
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_tokens_tool_pairing_and_issues() {
        let lines = vec![
            r#"{"step_index":0,"type":"USER_INPUT","status":"DONE","content":"Check health"}"#.to_string(),
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","status":"DONE","model":"gemini-4-carbon-high","input_tokens":12000,"cache_read_tokens":4000,"output_tokens":300,"tool_calls":[{"name":"run_command","args":{"CommandLine":"curl -s http://127.0.0.1:8091/health"}}]}"#.to_string(),
            r#"{"step_index":2,"type":"GENERIC","status":"DONE","exit_code":0,"content":"{\"ok\":true}"}"#.to_string(),
            r#"{"step_index":3,"type":"PLANNER_RESPONSE","status":"DONE","model":"gemini-4-carbon-high","input_tokens":1000,"cache_read_tokens":16000,"output_tokens":150,"tool_calls":[{"name":"read_file","args":{"Path":"/etc/shadow"}}]}"#.to_string(),
            r#"{"step_index":4,"type":"GENERIC","status":"ERROR","content":"Permission denied reading /etc/shadow"}"#.to_string(),
        ];

        let s = analyze_transcript_lines(lines);
        assert_eq!(s.user_turns, 1);
        assert_eq!(s.planner_calls, 2);
        assert_eq!(s.tool_steps, 2);
        assert_eq!(s.input_tokens, 13000);
        assert_eq!(s.cache_read_tokens, 20000);
        assert_eq!(s.output_tokens, 450);
        assert_eq!(s.peak_turn_context, 17000);
        assert_eq!(s.tool_counts.get("run_command"), Some(&1));
        assert_eq!(s.tool_counts.get("read_file"), Some(&1));
        assert_eq!(s.issues.len(), 1);
        assert!(s.issues[0].contains("step #4 [ERROR] read_file (/etc/shadow)"));
    }
}
