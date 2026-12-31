//! Antigravity `transcript.jsonl` / `transcript_full.jsonl` profiler (`zing trace-digest`).
//!
//! Streams 50 MB+ conversation transcripts line-by-line in zero-copy Rust (`0` LLM tokens)
//! reusing a single `Vec<u8>` line buffer and scanning raw byte slices directly (zero AST
//! allocation of giant `content` strings). Supports `--fleet [--days N]` for fuel-economy
//! telemetry and 3-Session Rule promotion candidate discovery across recent conversations.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_TOP_STEPS: usize = 5;
const DEFAULT_LIST_LIMIT: usize = 12;
const DEFAULT_FLEET_DAYS: u64 = 7;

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
    first_turn_ctx: u64,
    peak_turn_context: u64,
    cache_busts: usize,
    cache_bust_tokens: u64,
    bust_model_switch: usize,
    bust_model_switch_tokens: u64,
    bust_ctx_drop: usize,
    bust_ctx_drop_tokens: u64,
    bust_idle_gap: usize,
    bust_idle_gap_tokens: u64,
    bust_prefix_shift: usize,
    bust_prefix_shift_tokens: u64,
    bust_unknown: usize,
    bust_unknown_tokens: u64,
    models: BTreeMap<String, usize>,
    tool_counts: BTreeMap<String, usize>,
    run_cmd_total: usize,
    hybrid_cmd_hits: usize,
    read_calls_total: usize,
    read_calls_bounded: usize,
    dup_exact_reads: usize,
    edit_calls: usize,
    edit_errors: usize,
    read_deny_code: usize,
    read_deny_burst: usize,
    read_deny_steplog: usize,
    stop_guard_nudges: usize,
    ctx_guard_b2: usize,
    rtk_hook_rewrites: usize,
    zing_cli_calls: usize,
    zing_ai_calls: usize,
    cmd_families: BTreeSet<String>,
    llm_latencies_s: Vec<u64>,
    cycle_latencies_s: Vec<u64>,
    active_secs: u64,
    heavy_steps: Vec<(usize, usize, String)>, // (bytes, step_idx, label)
    issues: Vec<String>,
}

#[derive(Default)]
struct TurnState {
    prev_ctx: u64,
    prev_model: String,
    prev_ts: Option<i64>,
    awaiting_first_tool_ts: Option<i64>,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct RtkFleetStats {
    commands: u64,
    input_tokens: u64,
    output_tokens: u64,
    saved_tokens: u64,
}

pub fn run(args: &[String]) -> ExitCode {
    let mut brain_dir: Option<PathBuf> = None;
    let mut top_n = DEFAULT_TOP_STEPS;
    let mut list_mode = false;
    let mut fleet_mode = false;
    let mut fleet_json = false;
    let mut fleet_days = DEFAULT_FLEET_DAYS;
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
            "--days" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<u64>().ok()) {
                    fleet_days = n;
                } else {
                    eprintln!("zing trace-digest: --days requires an integer (0 = all)");
                    return ExitCode::from(2);
                }
            }
            "--list" | "-l" => list_mode = true,
            "--fleet" => fleet_mode = true,
            "--json" => fleet_json = true,
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing trace-digest [--list | --fleet [--days <N>] [--json]] [--top <N>] [--brain-dir <dir>] [conv_id_prefix | latest | /path/to/transcript.jsonl]"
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

    if fleet_mode {
        return run_fleet_digest(&bdir, fleet_days, top_n, fleet_json);
    }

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
    let home = crate::config::user_home_dir()?;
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

    let dirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.is_dir() {
                Some((e.file_name().to_string_lossy().into_owned(), p))
            } else {
                None
            }
        })
        .collect();

    let workers = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(dirs.len().max(1))
        .clamp(1, 8);
    let chunk_size = dirs.len().max(1).div_ceil(workers);

    let mut rows: Vec<(u64, String, bool)> = Vec::with_capacity(dirs.len());
    let per_worker: Vec<Vec<(u64, String, bool)>> = thread::scope(|s| {
        let handles: Vec<_> = dirs
            .chunks(chunk_size)
            .map(|chunk| {
                s.spawn(move || {
                    let mut out = Vec::with_capacity(chunk.len());
                    for (id, p) in chunk {
                        let bytes = conv_dir_bytes(p, 3);
                        let has_tr = pick_transcript_file(p).is_some();
                        out.push((bytes, id.clone(), has_tr));
                    }
                    out
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for w in per_worker {
        rows.extend(w);
    }

    let total_bytes: u64 = rows.iter().map(|r| r.0).sum();
    rows.sort_by_key(|a| std::cmp::Reverse(a.0));

    let stdout = std::io::stdout();
    let mut w = BufWriter::new(stdout.lock());
    let _ = writeln!(
        w,
        "[zing trace-digest --list] {} conversations ({:.2} GB total in {})",
        rows.len(),
        total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        brain_dir.display()
    );
    for (bytes, id, has_tr) in rows.into_iter().take(limit) {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        let tag = if has_tr { "" } else { " (no transcript)" };
        let _ = writeln!(w, "  {id}  {mb:>6.1} MB{tag}");
    }
    let _ = w.flush();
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

fn run_fleet_digest(brain_dir: &Path, days: u64, top_n: usize, json_out: bool) -> ExitCode {
    let Ok(entries) = fs::read_dir(brain_dir) else {
        eprintln!("zing trace-digest: failed reading {}", brain_dir.display());
        return ExitCode::from(1);
    };

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let cutoff = if days == 0 {
        0
    } else {
        now_secs.saturating_sub(days.saturating_mul(86_400))
    };

    let mut targets: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let Some(tp) = pick_transcript_file(&p) else {
            continue;
        };
        if cutoff > 0 {
            let mtime = tp
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if mtime < cutoff {
                continue;
            }
        }
        targets.push(tp);
    }

    if targets.is_empty() {
        println!(
            "[zing trace-digest --fleet] 0 transcripts in last {} day(s) in {}",
            days,
            brain_dir.display()
        );
        return ExitCode::SUCCESS;
    }

    let workers = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(targets.len())
        .clamp(1, 8);
    let chunk_size = targets.len().div_ceil(workers);

    let per_worker: Vec<Vec<TraceSummary>> = thread::scope(|s| {
        let handles: Vec<_> = targets
            .chunks(chunk_size)
            .map(|chunk| {
                s.spawn(move || {
                    let mut summaries = Vec::with_capacity(chunk.len());
                    let mut line_buf = Vec::with_capacity(32 * 1024);
                    for tp in chunk {
                        if let Some(sum) = analyze_transcript_file(tp, &mut line_buf) {
                            if sum.planner_calls >= 2 {
                                summaries.push(sum);
                            }
                        }
                    }
                    summaries
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    let mut sessions: Vec<TraceSummary> = Vec::new();
    for w in per_worker {
        sessions.extend(w);
    }

    let n_sess = sessions.len();
    if n_sess == 0 {
        println!(
            "[zing trace-digest --fleet] 0 multi-turn sessions in last {} day(s)",
            days
        );
        return ExitCode::SUCCESS;
    }

    let mut user_turns = 0usize;
    let mut planner_calls = 0usize;
    let mut in_tok = 0u64;
    let mut cache_tok = 0u64;
    let mut out_tok = 0u64;
    let mut cache_busts = 0usize;
    let mut cache_bust_tok = 0u64;
    let mut bust_model_switch = 0usize;
    let mut bust_model_switch_tok = 0u64;
    let mut bust_ctx_drop = 0usize;
    let mut bust_ctx_drop_tok = 0u64;
    let mut bust_idle_gap = 0usize;
    let mut bust_idle_gap_tok = 0u64;
    let mut bust_prefix_shift = 0usize;
    let mut bust_prefix_shift_tok = 0u64;
    let mut bust_unknown = 0usize;
    let mut bust_unknown_tok = 0u64;
    let mut run_cmds = 0usize;
    let mut hybrid_hits = 0usize;
    let mut read_total = 0usize;
    let mut read_bounded = 0usize;
    let mut dup_reads = 0usize;
    let mut edit_calls = 0usize;
    let mut edit_errs = 0usize;
    let mut read_deny_code = 0usize;
    let mut read_deny_burst = 0usize;
    let mut read_deny_steplog = 0usize;
    let mut stop_guard_nudges = 0usize;
    let mut ctx_guard_b2 = 0usize;
    let mut rtk_hook_rewrites = 0usize;
    let mut zing_cli_calls = 0usize;
    let mut zing_ai_calls = 0usize;

    let mut models: BTreeMap<String, usize> = BTreeMap::new();
    let mut cmd_session_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut turn_lens: Vec<usize> = Vec::with_capacity(n_sess);
    let mut first_ctxs: Vec<u64> = Vec::with_capacity(n_sess);
    let mut peak_ctxs: Vec<u64> = Vec::with_capacity(n_sess);
    let mut all_llm_s: Vec<u64> = Vec::new();
    let mut all_cycle_s: Vec<u64> = Vec::new();
    let mut total_active_secs = 0u64;

    for s in &sessions {
        user_turns += s.user_turns;
        planner_calls += s.planner_calls;
        in_tok += s.input_tokens;
        cache_tok += s.cache_read_tokens;
        out_tok += s.output_tokens;
        cache_busts += s.cache_busts;
        cache_bust_tok += s.cache_bust_tokens;
        bust_model_switch += s.bust_model_switch;
        bust_model_switch_tok += s.bust_model_switch_tokens;
        bust_ctx_drop += s.bust_ctx_drop;
        bust_ctx_drop_tok += s.bust_ctx_drop_tokens;
        bust_idle_gap += s.bust_idle_gap;
        bust_idle_gap_tok += s.bust_idle_gap_tokens;
        bust_prefix_shift += s.bust_prefix_shift;
        bust_prefix_shift_tok += s.bust_prefix_shift_tokens;
        bust_unknown += s.bust_unknown;
        bust_unknown_tok += s.bust_unknown_tokens;
        run_cmds += s.run_cmd_total;
        hybrid_hits += s.hybrid_cmd_hits;
        read_total += s.read_calls_total;
        read_bounded += s.read_calls_bounded;
        dup_reads += s.dup_exact_reads;
        edit_calls += s.edit_calls;
        edit_errs += s.edit_errors;
        read_deny_code += s.read_deny_code;
        read_deny_burst += s.read_deny_burst;
        read_deny_steplog += s.read_deny_steplog;
        stop_guard_nudges += s.stop_guard_nudges;
        ctx_guard_b2 += s.ctx_guard_b2;
        rtk_hook_rewrites += s.rtk_hook_rewrites;
        zing_cli_calls += s.zing_cli_calls;
        zing_ai_calls += s.zing_ai_calls;
        total_active_secs = total_active_secs.saturating_add(s.active_secs);
        all_llm_s.extend_from_slice(&s.llm_latencies_s);
        all_cycle_s.extend_from_slice(&s.cycle_latencies_s);
        turn_lens.push(s.planner_calls);
        if s.first_turn_ctx > 0 {
            first_ctxs.push(s.first_turn_ctx);
        }
        if s.peak_turn_context > 0 {
            peak_ctxs.push(s.peak_turn_context);
        }
        for (m, c) in &s.models {
            *models.entry(m.clone()).or_insert(0) += c;
        }
        for fam in &s.cmd_families {
            *cmd_session_counts.entry(fam.clone()).or_insert(0) += 1;
        }
    }

    turn_lens.sort_unstable();
    first_ctxs.sort_unstable();
    peak_ctxs.sort_unstable();
    all_llm_s.sort_unstable();
    all_cycle_s.sort_unstable();

    let llm_n = all_llm_s.len();
    let llm_p50_s = pct_u64(&all_llm_s, 50);
    let llm_p90_s = pct_u64(&all_llm_s, 90);
    let llm_avg_s = if llm_n > 0 {
        all_llm_s.iter().copied().sum::<u64>() as f64 / llm_n as f64
    } else {
        0.0
    };
    let cycle_p50_s = pct_u64(&all_cycle_s, 50);
    let cycle_avg_s = if !all_cycle_s.is_empty() {
        all_cycle_s.iter().copied().sum::<u64>() as f64 / all_cycle_s.len() as f64
    } else {
        0.0
    };
    let active_hours = total_active_secs as f64 / 3600.0;

    let rtk = query_rtk_fleet_stats(days, cutoff);
    let rtk_savings_pct = if rtk.input_tokens > 0 {
        100.0 * rtk.saved_tokens as f64 / rtk.input_tokens as f64
    } else {
        0.0
    };

    let total_all_in = in_tok.saturating_add(cache_tok).max(1);
    let cache_pct = 100.0 * cache_tok as f64 / total_all_in as f64;
    let hybrid_pct = 100.0 * hybrid_hits as f64 / run_cmds.max(1) as f64;
    let edit_err_pct = 100.0 * edit_errs as f64 / edit_calls.max(1) as f64;
    let bounded_read_pct = 100.0 * read_bounded as f64 / read_total.max(1) as f64;
    let read_deny_total = read_deny_code + read_deny_burst + read_deny_steplog;
    let zing_ai_pct = 100.0 * zing_ai_calls as f64 / zing_cli_calls.max(1) as f64;

    let label_days = if days == 0 {
        "all".to_string()
    } else {
        format!("{days}d")
    };

    // 3-Session Rule Promotion Candidates
    let mut cands: Vec<(String, usize)> = cmd_session_counts
        .into_iter()
        .filter(|(fam, cnt)| *cnt >= 3 && !is_already_hybrid_or_builtin(fam))
        .collect();
    cands.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let stdout = std::io::stdout();
    let mut w = BufWriter::new(stdout.lock());
    if json_out {
        let mut mv: Vec<(&String, &usize)> = models.iter().collect();
        mv.sort_by(|a, b| b.1.cmp(a.1));
        let models_json = mv
            .into_iter()
            .take(8)
            .map(|(m, c)| format!("\"{}\":{c}", crate::snap::json_escape(m)))
            .collect::<Vec<_>>()
            .join(",");
        let cands_json = cands
            .iter()
            .take(top_n.max(5))
            .map(|(f, c)| {
                format!(
                    "{{\"cmd\":\"{}\",\"sessions\":{c}}}",
                    crate::snap::json_escape(f)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let _ = writeln!(
            w,
            "{{\"window\":\"{label_days}\",\"sessions\":{n_sess},\"user_turns\":{user_turns},\"planner_calls\":{planner_calls},\"uncached_in\":{in_tok},\"cache_read\":{cache_tok},\"output_tokens\":{out_tok},\"turn1_ctx_p50\":{},\"turn1_ctx_p90\":{},\"peak_ctx_p25\":{},\"peak_ctx_p50\":{},\"peak_ctx_p75\":{},\"peak_ctx_p90\":{},\"peak_ctx_max\":{},\"cache_busts\":{{\"total\":{cache_busts},\"tokens\":{cache_bust_tok},\"model_switch\":{bust_model_switch},\"model_switch_tokens\":{bust_model_switch_tok},\"ctx_drop\":{bust_ctx_drop},\"ctx_drop_tokens\":{bust_ctx_drop_tok},\"idle_gap\":{bust_idle_gap},\"idle_gap_tokens\":{bust_idle_gap_tok},\"prefix_shift\":{bust_prefix_shift},\"prefix_shift_tokens\":{bust_prefix_shift_tok},\"unknown\":{bust_unknown},\"unknown_tokens\":{bust_unknown_tok}}},\"hybrid_cmds\":{hybrid_hits},\"run_cmds\":{run_cmds},\"dup_reads\":{dup_reads},\"edit_errs\":{edit_errs},\"edit_calls\":{edit_calls},\"models\":{{{models_json}}},\"candidates\":[{cands_json}],\"speed\":{{\"llm_n\":{llm_n},\"llm_p50_s\":{llm_p50_s},\"llm_p90_s\":{llm_p90_s},\"llm_avg_s\":{llm_avg_s:.2},\"cycle_p50_s\":{cycle_p50_s},\"cycle_avg_s\":{cycle_avg_s:.2},\"active_hours\":{active_hours:.2}}},\"rtk_hook\":{{\"commands\":{},\"input_tokens\":{},\"output_tokens\":{},\"saved_tokens\":{},\"savings_pct\":{rtk_savings_pct:.1}}},\"zing_roi\":{{\"reads_bounded\":{read_bounded},\"reads_total\":{read_total},\"read_deny_code\":{read_deny_code},\"read_deny_burst\":{read_deny_burst},\"read_deny_steplog\":{read_deny_steplog},\"stop_guard_nudges\":{stop_guard_nudges},\"ctx_guard_b2\":{ctx_guard_b2},\"rtk_hook_rewrites\":{rtk_hook_rewrites},\"zing_cli_calls\":{zing_cli_calls},\"zing_ai_calls\":{zing_ai_calls}}}}}",
            pct_u64(&first_ctxs, 50),
            pct_u64(&first_ctxs, 90),
            pct_u64(&peak_ctxs, 25),
            pct_u64(&peak_ctxs, 50),
            pct_u64(&peak_ctxs, 75),
            pct_u64(&peak_ctxs, 90),
            peak_ctxs.last().copied().unwrap_or(0),
            rtk.commands,
            rtk.input_tokens,
            rtk.output_tokens,
            rtk.saved_tokens
        );
        let _ = w.flush();
        return ExitCode::SUCCESS;
    }

    let _ = writeln!(
        w,
        "[zing trace-digest --fleet ({label_days})] {n_sess} sessions | {user_turns} user turns | {planner_calls} model calls (avg {:.1}, p50 {}, max {})",
        planner_calls as f64 / n_sess as f64,
        pct_usize(&turn_lens, 50),
        turn_lens.last().copied().unwrap_or(0)
    );
    let _ = writeln!(
        w,
        "  Tokens: uncached={in_tok} ({:.2}%) | cache_read={cache_tok} ({cache_pct:.2}%) | output={out_tok}",
        100.0 * in_tok as f64 / total_all_in as f64
    );
    let _ = writeln!(
        w,
        "  Context: turn1 p50={} p90={} | peak p25={} p50={} p75={} p90={} max={}",
        pct_u64(&first_ctxs, 50),
        pct_u64(&first_ctxs, 90),
        pct_u64(&peak_ctxs, 25),
        pct_u64(&peak_ctxs, 50),
        pct_u64(&peak_ctxs, 75),
        pct_u64(&peak_ctxs, 90),
        peak_ctxs.last().copied().unwrap_or(0)
    );
    let _ = writeln!(
        w,
        "  Speed: llm p50={llm_p50_s}s p90={llm_p90_s}s avg={llm_avg_s:.1}s (n={llm_n}) | cycle p50={cycle_p50_s}s avg={cycle_avg_s:.1}s | active={active_hours:.2}h"
    );
    let _ = writeln!(
        w,
        "  Cache busts: {cache_busts} events ({cache_bust_tok} uncached tok, {:.1}% of uncached)",
        100.0 * cache_bust_tok as f64 / in_tok.max(1) as f64
    );
    let _ = writeln!(
        w,
        "    reasons: model_switch={bust_model_switch} ({bust_model_switch_tok}t), ctx_drop={bust_ctx_drop} ({bust_ctx_drop_tok}t), idle_gap={bust_idle_gap} ({bust_idle_gap_tok}t), prefix_shift={bust_prefix_shift} ({bust_prefix_shift_tok}t), unknown={bust_unknown} ({bust_unknown_tok}t)"
    );
    let _ = writeln!(
        w,
        "  Hybrid: {hybrid_hits}/{run_cmds} run_command ({hybrid_pct:.1}%) | dup_reads={dup_reads} | edit_errs={edit_errs}/{edit_calls} ({edit_err_pct:.1}%)"
    );
    if rtk.commands > 0 {
        let _ = writeln!(
            w,
            "  RTK hook: {} cmds ({} -> {} tok, -{rtk_savings_pct:.1}%, {}t saved)",
            rtk.commands, rtk.input_tokens, rtk.output_tokens, rtk.saved_tokens
        );
    }
    if read_total > 0 || read_deny_total > 0 || stop_guard_nudges > 0 || zing_cli_calls > 0 {
        let _ = writeln!(
            w,
            "  Zing ROI: reads={read_bounded}/{read_total} bounded ({bounded_read_pct:.1}%) | read_guard={read_deny_total} (code={read_deny_code} burst={read_deny_burst} log={read_deny_steplog}) | stop_guard={stop_guard_nudges} | ctx_b2={ctx_guard_b2} | rtk_rewrites={rtk_hook_rewrites} | zing_ai={zing_ai_calls}/{zing_cli_calls} ({zing_ai_pct:.1}%)"
        );
    }

    if !models.is_empty() {
        let mut mv: Vec<(&String, &usize)> = models.iter().collect();
        mv.sort_by(|a, b| b.1.cmp(a.1));
        let m_str = mv
            .into_iter()
            .take(5)
            .map(|(m, c)| {
                format!(
                    "{m}={:.1}%",
                    100.0 * (*c as f64) / planner_calls.max(1) as f64
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(w, "  Models: {m_str}");
    }

    if !cands.is_empty() {
        let _ = writeln!(
            w,
            "  3-Session Rule candidates (repeated across >=3 sessions):"
        );
        for (fam, cnt) in cands.into_iter().take(top_n.max(5)) {
            let _ = writeln!(w, "    - {fam:<22} ({cnt}/{n_sess} sessions)");
        }
    }

    let _ = w.flush();
    ExitCode::SUCCESS
}

fn pct_usize(sorted: &[usize], pct: usize) -> usize {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * pct) / 100;
    sorted[idx]
}

fn pct_u64(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * pct) / 100;
    sorted[idx]
}

fn is_already_hybrid_or_builtin(fam: &str) -> bool {
    let base = fam.split(' ').next().unwrap_or(fam);
    matches!(
        base,
        "zing" | "gfast" | "rtk" | "wa" | "rg" | "fd" | "git" | "echo" | "cd" | "export" | "set"
    )
}

fn digest_transcript_file(path: &Path, label: &str, top_n: usize) -> ExitCode {
    let file_bytes = path.metadata().map(|m| m.len()).unwrap_or(0);
    let mut line_buf = Vec::with_capacity(32 * 1024);
    let Some(summary) = analyze_transcript_file(path, &mut line_buf) else {
        eprintln!("zing trace-digest: failed opening {}", path.display());
        return ExitCode::from(1);
    };

    let stdout = std::io::stdout();
    let mut w = BufWriter::new(stdout.lock());
    let _ = writeln!(
        w,
        "[zing trace-digest] {label} ({:.1} KB log: {})",
        file_bytes as f64 / 1024.0,
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("transcript.jsonl")
    );
    let _ = writeln!(
        w,
        "  Steps: {} user turn(s), {} model call(s), {} tool result(s)",
        summary.user_turns, summary.planner_calls, summary.tool_steps
    );
    let _ = writeln!(
        w,
        "  Tokens: input={} | cache_read={} | output={} | peak_turn_ctx={}",
        summary.input_tokens,
        summary.cache_read_tokens,
        summary.output_tokens,
        summary.peak_turn_context
    );
    if !summary.llm_latencies_s.is_empty() {
        let mut llm = summary.llm_latencies_s.clone();
        llm.sort_unstable();
        let llm_avg = llm.iter().copied().sum::<u64>() as f64 / llm.len() as f64;
        let _ = writeln!(
            w,
            "  Speed: llm p50={}s p90={}s avg={llm_avg:.1}s (n={}) | active={:.1}m",
            pct_u64(&llm, 50),
            pct_u64(&llm, 90),
            llm.len(),
            summary.active_secs as f64 / 60.0
        );
    }
    let _ = writeln!(
        w,
        "  Cache busts: {} events ({} uncached tok) [model_switch={}, ctx_drop={}, idle_gap={}, prefix_shift={}, unknown={}]",
        summary.cache_busts,
        summary.cache_bust_tokens,
        summary.bust_model_switch,
        summary.bust_ctx_drop,
        summary.bust_idle_gap,
        summary.bust_prefix_shift,
        summary.bust_unknown
    );

    if !summary.models.is_empty() {
        let m_str = summary
            .models
            .iter()
            .map(|(m, c)| format!("{m} ({c}x)"))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(w, "  Models: {m_str}");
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
        let _ = writeln!(w, "  Tools: {tc_str}");
    }

    if !summary.heavy_steps.is_empty() {
        let _ = writeln!(
            w,
            "  Largest tool/step payloads (top {}):",
            top_n.min(summary.heavy_steps.len())
        );
        for (bytes, idx, desc) in summary.heavy_steps.iter().take(top_n) {
            let _ = writeln!(
                w,
                "    step #{idx:<4} {:>6.1} KB  {desc}",
                *bytes as f64 / 1024.0
            );
        }
    }

    if summary.issues.is_empty() {
        let _ = writeln!(w, "  Issues: 0 errors / permission denials");
    } else {
        let _ = writeln!(w, "  Issues ({}):", summary.issues.len());
        for iss in summary.issues.iter().take(8) {
            let _ = writeln!(w, "    - {iss}");
        }
    }
    let _ = w.flush();
    ExitCode::SUCCESS
}

fn analyze_transcript_file(path: &Path, line_buf: &mut Vec<u8>) -> Option<TraceSummary> {
    let f = File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(64 * 1024, f);
    let mut sum = TraceSummary::default();
    let mut pending_tools: VecDeque<PendingToolCall> = VecDeque::new();
    let mut seen_reads: BTreeSet<String> = BTreeSet::new();
    let mut state = TurnState::default();

    loop {
        line_buf.clear();
        let n = reader.read_until(b'\n', line_buf).ok()?;
        if n == 0 {
            break;
        }
        process_jsonl_line(
            line_buf,
            &mut sum,
            &mut pending_tools,
            &mut seen_reads,
            &mut state,
        );
    }

    sum.heavy_steps.sort_by_key(|a| std::cmp::Reverse(a.0));
    Some(sum)
}

#[cfg(test)]
fn analyze_transcript_lines<I>(lines: I) -> TraceSummary
where
    I: IntoIterator<Item = String>,
{
    let mut sum = TraceSummary::default();
    let mut pending_tools = VecDeque::new();
    let mut seen_reads = BTreeSet::new();
    let mut state = TurnState::default();
    for l in lines {
        process_jsonl_line(
            l.as_bytes(),
            &mut sum,
            &mut pending_tools,
            &mut seen_reads,
            &mut state,
        );
    }
    sum.heavy_steps.sort_by_key(|a| std::cmp::Reverse(a.0));
    sum
}

/// Zero-dependency ISO-8601 UTC timestamp parser (`YYYY-MM-DDTHH:MM:SS...`) using Hinnant's civil-to-days formula.
fn parse_iso8601_secs(raw: &[u8]) -> Option<i64> {
    if raw.len() < 19 || raw[4] != b'-' || raw[7] != b'-' || (raw[10] != b'T' && raw[10] != b' ') {
        return None;
    }
    let parse_num = |s: &[u8]| -> Option<i64> {
        let mut v = 0i64;
        for &b in s {
            if !b.is_ascii_digit() {
                return None;
            }
            v = v * 10 + i64::from(b - b'0');
        }
        Some(v)
    };
    let y = parse_num(&raw[0..4])?;
    let m = parse_num(&raw[5..7])?;
    let d = parse_num(&raw[8..10])?;
    let hh = parse_num(&raw[11..13])?;
    let mm = parse_num(&raw[14..16])?;
    let ss = parse_num(&raw[17..19])?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = y_adj.div_euclid(400);
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3_600 + mm * 60 + ss)
}

/// Inverse civil-from-days formula (UTC `YYYY-MM-DD`) matching `parse_iso8601_secs`.
fn epoch_secs_to_ymd(secs: u64) -> (i64, u32, u32) {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    if m <= 2 {
        y += 1;
    }
    (y, m, d)
}

fn format_utc_ymd(secs: u64) -> String {
    let (y, m, d) = epoch_secs_to_ymd(secs);
    format!("{y:04}-{m:02}-{d:02}")
}

fn parse_rtk_daily_json(raw: &[u8], min_date: Option<&str>) -> Option<RtkFleetStats> {
    let daily_pos = find_bytes(raw, b"\"daily\"")?;
    let mut i = daily_pos + b"\"daily\"".len();
    while i < raw.len() && raw[i] != b'[' {
        i += 1;
    }
    if i >= raw.len() {
        return None;
    }
    i += 1;

    let mut stats = RtkFleetStats::default();
    while i < raw.len() {
        while i < raw.len() && matches!(raw[i], b' ' | b'\t' | b'\r' | b'\n' | b',') {
            i += 1;
        }
        if i >= raw.len() || raw[i] == b']' {
            break;
        }
        if raw[i] != b'{' {
            return None;
        }
        let end = find_matching_brace(raw, i)?;
        let entry = &raw[i..=end];
        let date_ok = match (
            find_json_str_slice(entry, b"\"date\"").and_then(|d| std::str::from_utf8(d).ok()),
            min_date,
        ) {
            (Some(d), Some(min_d)) => d >= min_d,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if date_ok {
            stats.commands = stats
                .commands
                .saturating_add(find_json_u64(entry, b"\"commands\"").unwrap_or(0));
            stats.input_tokens = stats
                .input_tokens
                .saturating_add(find_json_u64(entry, b"\"input_tokens\"").unwrap_or(0));
            stats.output_tokens = stats
                .output_tokens
                .saturating_add(find_json_u64(entry, b"\"output_tokens\"").unwrap_or(0));
            stats.saved_tokens = stats
                .saved_tokens
                .saturating_add(find_json_u64(entry, b"\"saved_tokens\"").unwrap_or(0));
        }
        i = end + 1;
    }
    Some(stats)
}

fn query_rtk_fleet_stats(days: u64, cutoff_secs: u64) -> RtkFleetStats {
    if cfg!(test) || env::var("ZING_NO_RTK_STATS").ok().as_deref() == Some("1") {
        return RtkFleetStats::default();
    }
    let Ok(out) = std::process::Command::new("rtk")
        .args(["gain", "--daily", "--format", "json"])
        .output()
    else {
        return RtkFleetStats::default();
    };
    if !out.status.success() {
        return RtkFleetStats::default();
    }
    let min_date = if days == 0 {
        None
    } else {
        Some(format_utc_ymd(cutoff_secs))
    };
    parse_rtk_daily_json(&out.stdout, min_date.as_deref()).unwrap_or_default()
}

/// Zero-copy JSONL row scanner: extracts scalar fields and content byte lengths directly from `&[u8]`.
fn process_jsonl_line(
    raw: &[u8],
    sum: &mut TraceSummary,
    pending_tools: &mut VecDeque<PendingToolCall>,
    seen_reads: &mut BTreeSet<String>,
    state: &mut TurnState,
) {
    let line = trim_ascii(raw);
    if line.is_empty() || line[0] != b'{' {
        return;
    }

    let Some(step_type) = find_json_str_slice(line, b"\"type\"") else {
        return;
    };
    let step_idx = find_json_u64(line, b"\"step_index\"").unwrap_or(0) as usize;
    let status = find_json_str_slice(line, b"\"status\"").unwrap_or(b"DONE");

    match step_type {
        b"USER_INPUT" => {
            sum.user_turns += 1;
            state.awaiting_first_tool_ts = None;
        }
        b"CHECKPOINT" => {
            state.awaiting_first_tool_ts = None;
        }
        b"SYSTEM_MESSAGE" => {
            if find_bytes(line, b"Uncommitted changes remain in files you edited").is_some() {
                sum.stop_guard_nudges += 1;
            }
            if find_bytes(line, b"[zing] Context ~").is_some() {
                sum.ctx_guard_b2 += 1;
            }
        }
        b"PLANNER_RESPONSE" => {
            sum.planner_calls += 1;
            state.awaiting_first_tool_ts = None;
            let inp = find_json_u64(line, b"\"input_tokens\"").unwrap_or(0);
            let cache = find_json_u64(line, b"\"cache_read_tokens\"").unwrap_or(0);
            let out = find_json_u64(line, b"\"output_tokens\"").unwrap_or(0);
            sum.input_tokens = sum.input_tokens.saturating_add(inp);
            sum.cache_read_tokens = sum.cache_read_tokens.saturating_add(cache);
            sum.output_tokens = sum.output_tokens.saturating_add(out);

            let curr_model = find_json_str_slice(line, b"\"model\"")
                .filter(|m| !m.is_empty())
                .map(|m| String::from_utf8_lossy(m).into_owned())
                .unwrap_or_default();
            let curr_ts = find_json_str_slice(line, b"\"created_at\"")
                .or_else(|| find_json_str_slice(line, b"\"timestamp\""))
                .and_then(parse_iso8601_secs);

            if let (Some(ct), Some(pt)) = (curr_ts, state.prev_ts) {
                let dt = ct.saturating_sub(pt);
                if (0..=180).contains(&dt) {
                    let dt_u = dt as u64;
                    sum.cycle_latencies_s.push(dt_u);
                    sum.active_secs = sum.active_secs.saturating_add(dt_u);
                }
            }

            let turn_ctx = inp.saturating_add(cache);
            if sum.planner_calls == 1 && turn_ctx > 0 {
                sum.first_turn_ctx = turn_ctx;
            }
            if turn_ctx > sum.peak_turn_context {
                sum.peak_turn_context = turn_ctx;
            }
            if sum.planner_calls > 1
                && state.prev_ctx > 15_000
                && inp > 10_000
                && cache.saturating_mul(10) < state.prev_ctx.saturating_mul(8)
            {
                sum.cache_busts += 1;
                sum.cache_bust_tokens = sum.cache_bust_tokens.saturating_add(inp);
                // Priority order: model switch -> context compaction drop -> idle TTL gap -> prefix shift
                if !state.prev_model.is_empty()
                    && !curr_model.is_empty()
                    && curr_model != state.prev_model
                {
                    sum.bust_model_switch += 1;
                    sum.bust_model_switch_tokens = sum.bust_model_switch_tokens.saturating_add(inp);
                } else if turn_ctx.saturating_mul(10) < state.prev_ctx.saturating_mul(7) {
                    sum.bust_ctx_drop += 1;
                    sum.bust_ctx_drop_tokens = sum.bust_ctx_drop_tokens.saturating_add(inp);
                } else if let (Some(ct), Some(pt)) = (curr_ts, state.prev_ts) {
                    if ct.saturating_sub(pt) >= 300 {
                        sum.bust_idle_gap += 1;
                        sum.bust_idle_gap_tokens = sum.bust_idle_gap_tokens.saturating_add(inp);
                    } else {
                        sum.bust_prefix_shift += 1;
                        sum.bust_prefix_shift_tokens =
                            sum.bust_prefix_shift_tokens.saturating_add(inp);
                    }
                } else {
                    sum.bust_unknown += 1;
                    sum.bust_unknown_tokens = sum.bust_unknown_tokens.saturating_add(inp);
                }
            }
            if turn_ctx > 0 {
                state.prev_ctx = turn_ctx;
            }
            if !curr_model.is_empty() {
                *sum.models.entry(curr_model.clone()).or_insert(0) += 1;
                state.prev_model = curr_model;
            }
            if curr_ts.is_some() {
                state.prev_ts = curr_ts;
            }

            let pending_before = pending_tools.len();
            extract_tool_calls_fast(line, sum, pending_tools, seen_reads);
            // Measure LLM latency strictly on tool-calling turns (avoids counting human idle on text replies).
            if pending_tools.len() > pending_before {
                state.awaiting_first_tool_ts = curr_ts;
            }
        }
        b"GENERIC" => {
            sum.tool_steps += 1;
            if let Some(start_ts) = state.awaiting_first_tool_ts.take() {
                if let Some(gen_ts) = find_json_str_slice(line, b"\"created_at\"")
                    .or_else(|| find_json_str_slice(line, b"\"timestamp\""))
                    .and_then(parse_iso8601_secs)
                {
                    if gen_ts >= start_ts {
                        let dt = (gen_ts - start_ts) as u64;
                        if dt <= 180 {
                            sum.llm_latencies_s.push(dt);
                        }
                    }
                }
            }
            let paired = pending_tools.pop_front();
            let content_slice = find_json_str_slice(line, b"\"content\"").unwrap_or(b"");
            let byte_len = content_slice.len().max(line.len());
            let is_edit = paired.as_ref().is_some_and(|p| p.name == "edit_file");
            let label = match paired {
                Some(ref pt) if !pt.preview.is_empty() => format!("{} ({})", pt.name, pt.preview),
                Some(ref pt) => pt.name.clone(),
                None => "tool_output".to_string(),
            };
            sum.heavy_steps.push((byte_len, step_idx, label.clone()));

            let exit_nonzero = find_json_i64(line, b"\"exit_code\"").is_some_and(|c| c != 0);
            let is_err_status = status == b"ERROR" || status == b"CANCELED";
            if find_bytes(
                content_slice,
                b"A pre-tool hook changed the arguments of this tool call before it ran. Changed: CommandLine.",
            )
            .is_some()
            {
                sum.rtk_hook_rewrites += 1;
            }
            if is_err_status && find_bytes(line, b"tool call denied by pre-tool hook:").is_some() {
                if find_bytes(line, b"(>24 KB) with no StartLine/EndLine").is_some() {
                    sum.read_deny_code += 1;
                } else if find_bytes(line, b"Unbounded read burst reached").is_some() {
                    sum.read_deny_burst += 1;
                } else if find_bytes(line, b"Step output log is ").is_some() {
                    sum.read_deny_steplog += 1;
                }
            }
            if is_edit && (is_err_status || exit_nonzero) {
                sum.edit_errors += 1;
            }

            if is_err_status {
                sum.issues.push(format!(
                    "step #{step_idx} [{}] {label}",
                    String::from_utf8_lossy(status)
                ));
            } else if contains_ascii_ci(content_slice, b"permission denied")
                || contains_ascii_ci(content_slice, b"tool execution was canceled")
                || contains_ascii_ci(content_slice, b"soft-denied")
                || contains_ascii_ci(content_slice, b"timed out waiting for permission")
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

fn extract_tool_calls_fast(
    line: &[u8],
    sum: &mut TraceSummary,
    pending_tools: &mut VecDeque<PendingToolCall>,
    seen_reads: &mut BTreeSet<String>,
) {
    let key = b"\"tool_calls\"";
    let Some(pos) = find_bytes(line, key) else {
        return;
    };
    let mut i = pos + key.len();
    while i < line.len() && line[i] != b'[' {
        i += 1;
    }
    if i >= line.len() {
        return;
    }
    i += 1;

    // Iterate top-level objects inside `"tool_calls":[ ... ]`
    while i < line.len() {
        while i < line.len() && matches!(line[i], b' ' | b'\t' | b'\r' | b'\n' | b',') {
            i += 1;
        }
        if i >= line.len() || line[i] == b']' {
            break;
        }
        if line[i] != b'{' {
            break;
        }
        let Some(obj_end) = find_matching_brace(line, i) else {
            break;
        };
        let obj = &line[i..=obj_end];
        let name_bytes = find_json_str_slice(obj, b"\"name\"").unwrap_or(b"tool");
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        *sum.tool_counts.entry(name.clone()).or_insert(0) += 1;

        let mut preview = String::new();

        if name == "run_command" {
            sum.run_cmd_total += 1;
            if let Some(cmd_raw) = find_json_str_slice(obj, b"\"CommandLine\"") {
                let cmd_s = unescape_json_preview(cmd_raw, 240);
                if contains_hybrid_tool(&cmd_s) {
                    sum.hybrid_cmd_hits += 1;
                }
                let (z_calls, z_ai) = count_zing_cli_calls(&cmd_s);
                sum.zing_cli_calls += z_calls;
                sum.zing_ai_calls += z_ai;
                let fam = classify_cmd_family(&cmd_s);
                sum.cmd_families.insert(fam);
                preview = truncate_chars(&cmd_s, 58);
            }
        } else if name == "read_file" {
            sum.read_calls_total += 1;
            let p_raw = find_json_str_slice(obj, b"\"Path\"").unwrap_or(b"");
            let p_s = unescape_json_preview(p_raw, 180);
            let sl = find_json_u64(obj, b"\"StartLine\"").unwrap_or(0);
            let el = find_json_u64(obj, b"\"EndLine\"").unwrap_or(0);
            if sl > 0 || el > 0 {
                sum.read_calls_bounded += 1;
            }
            let rkey = format!("{p_s}:{sl}:{el}");
            if !p_s.is_empty() && !seen_reads.insert(rkey) {
                sum.dup_exact_reads += 1;
            }
            preview = truncate_chars(&p_s, 58);
        } else if name == "edit_file" {
            sum.edit_calls += 1;
            if let Some(p_raw) = find_json_str_slice(obj, b"\"Path\"") {
                preview = truncate_chars(&unescape_json_preview(p_raw, 80), 58);
            }
        } else {
            for k in [
                b"\"toolSummary\"".as_slice(),
                b"\"query\"",
                b"\"Role\"",
                b"\"Description\"",
            ] {
                if let Some(v) = find_json_str_slice(obj, k) {
                    let s = unescape_json_preview(v, 80);
                    if !s.is_empty() {
                        preview = truncate_chars(&s, 58);
                        break;
                    }
                }
            }
        }

        pending_tools.push_back(PendingToolCall { name, preview });
        i = obj_end + 1;
    }
}

fn contains_hybrid_tool(cmd: &str) -> bool {
    cmd.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|tok| matches!(tok, "zing" | "gfast" | "rtk" | "wa"))
}

/// Counts genuine `zing <subcmd>` invocations and how many passed `--ai`.
fn count_zing_cli_calls(cmd: &str) -> (usize, usize) {
    let mut calls = 0usize;
    let mut ai = 0usize;
    for chunk in cmd
        .split(['\n', ';'])
        .flat_map(|s| s.split("&&"))
        .flat_map(|s| s.split("||"))
    {
        let mut toks = chunk.split_whitespace();
        let mut bin = toks.next();
        while let Some(t) = bin {
            if t.contains('=') && !t.starts_with('-') {
                bin = toks.next();
            } else {
                break;
            }
        }
        let Some(first) = bin else {
            continue;
        };
        let base = first.rsplit('/').next().unwrap_or(first);
        if base != "zing" && base != "gfast" {
            continue;
        }
        let Some(sub) = toks.next() else {
            continue;
        };
        if matches!(
            sub,
            "map"
                | "slice"
                | "impact"
                | "batch"
                | "check"
                | "verify"
                | "wait"
                | "offload"
                | "kb"
                | "libs"
                | "hook"
                | "tools"
                | "update"
                | "diff-context"
                | "code-audit"
                | "sql-lint"
                | "sec-audit"
                | "plugins"
                | "env-audit"
                | "skill-audit"
                | "snap"
                | "trace-digest"
                | "php"
                | "flutter-audit"
                | "statusline"
        ) {
            calls += 1;
            if toks.any(|t| t == "--ai") {
                ai += 1;
            }
        }
    }
    (calls, ai)
}

fn classify_cmd_family(cmd: &str) -> String {
    let mut s = cmd.trim();
    for prefix in ["sudo ", "env "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
        }
    }
    let mut parts = s.split_whitespace();
    let Some(first) = parts.next() else {
        return "other".to_string();
    };
    let base = first.rsplit('/').next().unwrap_or(first);
    if matches!(
        base,
        "git"
            | "cargo"
            | "zing"
            | "wa"
            | "bun"
            | "npm"
            | "php"
            | "python3"
            | "systemctl"
            | "journalctl"
            | "ssh"
            | "docker"
            | "papz"
    ) {
        if let Some(sub) = parts.next() {
            if !sub.starts_with('-') && sub.len() <= 20 {
                return format!("{base} {sub}");
            }
        }
    }
    base.chars().take(22).collect()
}

fn trim_ascii(mut b: &[u8]) -> &[u8] {
    while let Some(&first) = b.first() {
        if first.is_ascii_whitespace() {
            b = &b[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = b.last() {
        if last.is_ascii_whitespace() {
            b = &b[..b.len() - 1];
        } else {
            break;
        }
    }
    b
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn contains_ascii_ci(hay: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() || hay.len() < needle_lower.len() {
        return false;
    }
    hay.windows(needle_lower.len())
        .any(|w| w.eq_ignore_ascii_case(needle_lower))
}

/// Find `"key": "value"` and return raw unescaped bytes of `"value"` with zero allocation.
fn find_json_str_slice<'a>(buf: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut offset = 0usize;
    while offset < buf.len() {
        let rel = find_bytes(&buf[offset..], key)?;
        let pos = offset + rel + key.len();
        let mut i = pos;
        while i < buf.len() && matches!(buf[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i < buf.len() && buf[i] == b':' {
            i += 1;
            while i < buf.len() && matches!(buf[i], b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            if i < buf.len() && buf[i] == b'"' {
                let start = i + 1;
                let mut j = start;
                while j < buf.len() {
                    if buf[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if buf[j] == b'"' {
                        return Some(&buf[start..j]);
                    }
                    j += 1;
                }
                return Some(&buf[start..]);
            }
            return None;
        }
        offset = pos;
    }
    None
}

fn find_json_u64(buf: &[u8], key: &[u8]) -> Option<u64> {
    let mut offset = 0usize;
    while offset < buf.len() {
        let rel = find_bytes(&buf[offset..], key)?;
        let mut i = offset + rel + key.len();
        while i < buf.len() && matches!(buf[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i < buf.len() && buf[i] == b':' {
            i += 1;
            while i < buf.len() && matches!(buf[i], b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            let start = i;
            while i < buf.len() && buf[i].is_ascii_digit() {
                i += 1;
            }
            if i > start {
                return std::str::from_utf8(&buf[start..i])
                    .ok()?
                    .parse::<u64>()
                    .ok();
            }
            return None;
        }
        offset = i;
    }
    None
}

fn find_json_i64(buf: &[u8], key: &[u8]) -> Option<i64> {
    let mut offset = 0usize;
    while offset < buf.len() {
        let rel = find_bytes(&buf[offset..], key)?;
        let mut i = offset + rel + key.len();
        while i < buf.len() && matches!(buf[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i < buf.len() && buf[i] == b':' {
            i += 1;
            while i < buf.len() && matches!(buf[i], b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            let start = i;
            if i < buf.len() && buf[i] == b'-' {
                i += 1;
            }
            let digits = i;
            while i < buf.len() && buf[i].is_ascii_digit() {
                i += 1;
            }
            if i > digits {
                return std::str::from_utf8(&buf[start..i])
                    .ok()?
                    .parse::<i64>()
                    .ok();
            }
            return None;
        }
        offset = i;
    }
    None
}

fn find_matching_brace(buf: &[u8], open_idx: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut i = open_idx;
    while i < buf.len() {
        let b = buf[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
        } else {
            match b {
                b'"' => in_str = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn unescape_json_preview(raw: &[u8], max_bytes: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_bytes));
    let mut i = 0usize;
    while i < raw.len() && out.len() < max_bytes {
        if raw[i] == b'\\' && i + 1 < raw.len() {
            match raw[i + 1] {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'n' => break,
                b'r' => {}
                b't' => out.push(' '),
                other => out.push(other as char),
            }
            i += 2;
        } else {
            out.push(raw[i] as char);
            i += 1;
        }
    }
    out.trim_matches('"').trim().to_string()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let single = s.lines().next().unwrap_or(s).trim();
    if single.chars().count() <= max_chars {
        single.to_string()
    } else {
        let mut cut: String = single.chars().take(max_chars.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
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
        assert_eq!(s.first_turn_ctx, 16000);
        assert_eq!(s.tool_counts.get("run_command"), Some(&1));
        assert_eq!(s.tool_counts.get("read_file"), Some(&1));
        assert_eq!(s.issues.len(), 1);
        assert!(s.issues[0].contains("step #4 [ERROR] read_file (/etc/shadow)"));
    }

    #[test]
    fn fleet_mode_aggregates_and_flags_three_session_candidates() {
        let tmp = env::temp_dir().join("zing-trace-fleet-test");
        let _ = fs::remove_dir_all(&tmp);
        for idx in 0..3 {
            let log_dir = tmp.join(format!("conv-{idx}/.system_generated/logs"));
            fs::create_dir_all(&log_dir).unwrap();
            let tr = "{\"step_index\":0,\"type\":\"USER_INPUT\",\"status\":\"DONE\"}\n\
                 {\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"model\":\"m1\",\"input_tokens\":20000,\"cache_read_tokens\":0,\"output_tokens\":200,\"tool_calls\":[{\"name\":\"run_command\",\"args\":{\"CommandLine\":\"ssh builder cargo build\"}}]}\n\
                 {\"step_index\":2,\"type\":\"GENERIC\",\"status\":\"DONE\",\"exit_code\":0,\"content\":\"ok\"}\n\
                 {\"step_index\":3,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"model\":\"m1\",\"input_tokens\":12000,\"cache_read_tokens\":8000,\"output_tokens\":100,\"tool_calls\":[{\"name\":\"run_command\",\"args\":{\"CommandLine\":\"zing map foo.rs\"}}]}\n\
                 {\"step_index\":4,\"type\":\"GENERIC\",\"status\":\"DONE\",\"exit_code\":0,\"content\":\"L1: fn a\"}\n";
            fs::write(log_dir.join("transcript_full.jsonl"), tr).unwrap();
        }
        let rc = run_fleet_digest(&tmp, 0, 5, false);
        let _ = fs::remove_dir_all(&tmp);
        assert_eq!(rc, ExitCode::SUCCESS);
    }

    #[test]
    fn classifies_all_cache_bust_reasons_and_parses_iso8601() {
        assert_eq!(parse_iso8601_secs(b"1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso8601_secs(b"2026-12-27T10:00:00Z"),
            Some(1798365600)
        );
        assert_eq!(parse_iso8601_secs(b"invalid"), None);

        let lines = vec![
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","model":"m1","created_at":"2026-12-27T10:00:00Z","input_tokens":20000,"cache_read_tokens":0}"#.to_string(),
            r#"{"step_index":2,"type":"PLANNER_RESPONSE","model":"m2","created_at":"2026-12-27T10:00:10Z","input_tokens":22000,"cache_read_tokens":0}"#.to_string(),
            r#"{"step_index":3,"type":"PLANNER_RESPONSE","model":"m2","created_at":"2026-12-27T10:00:20Z","input_tokens":10000,"cache_read_tokens":90000}"#.to_string(),
            r#"{"step_index":4,"type":"PLANNER_RESPONSE","model":"m2","created_at":"2026-12-27T10:00:30Z","input_tokens":45000,"cache_read_tokens":0}"#.to_string(),
            r#"{"step_index":5,"type":"PLANNER_RESPONSE","model":"m2","created_at":"2026-12-27T10:12:30Z","input_tokens":48000,"cache_read_tokens":0}"#.to_string(),
            r#"{"step_index":6,"type":"PLANNER_RESPONSE","model":"m2","created_at":"2026-12-27T10:12:45Z","input_tokens":50000,"cache_read_tokens":0}"#.to_string(),
        ];
        let s = analyze_transcript_lines(lines);
        assert_eq!(s.cache_busts, 4);
        assert_eq!(s.bust_model_switch, 1);
        assert_eq!(s.bust_ctx_drop, 1);
        assert_eq!(s.bust_idle_gap, 1);
        assert_eq!(s.bust_prefix_shift, 1);
        assert_eq!(s.bust_unknown, 0);
    }

    #[test]
    fn ignores_large_new_input_when_cache_hits() {
        let lines = vec![
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","model":"m1","created_at":"2026-12-27T10:00:00Z","input_tokens":30000,"cache_read_tokens":0}"#.to_string(),
            r#"{"step_index":2,"type":"PLANNER_RESPONSE","model":"m1","created_at":"2026-12-27T10:00:10Z","input_tokens":16000,"cache_read_tokens":30000}"#.to_string(),
        ];
        let s = analyze_transcript_lines(lines);
        assert_eq!(s.cache_busts, 0);
    }

    #[test]
    fn tracks_llm_and_cycle_latencies_ignoring_parallel_tools_and_idle_gaps() {
        let lines = vec![
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","model":"m1","created_at":"2026-12-27T10:00:00Z","input_tokens":20000,"cache_read_tokens":0,"tool_calls":[{"name":"read_file","args":{"Path":"a"}},{"name":"read_file","args":{"Path":"b"}}]}"#.to_string(),
            r#"{"step_index":2,"type":"GENERIC","status":"DONE","created_at":"2026-12-27T10:00:04Z","content":"ok"}"#.to_string(),
            r#"{"step_index":3,"type":"GENERIC","status":"DONE","created_at":"2026-12-27T10:00:09Z","content":"ok"}"#.to_string(),
            r#"{"step_index":4,"type":"PLANNER_RESPONSE","model":"m1","created_at":"2026-12-27T10:00:12Z","input_tokens":2000,"cache_read_tokens":20000}"#.to_string(),
            r#"{"step_index":5,"type":"USER_INPUT","created_at":"2026-12-27T10:10:00Z","content":"next"}"#.to_string(),
            r#"{"step_index":6,"type":"PLANNER_RESPONSE","model":"m1","created_at":"2026-12-27T10:10:05Z","input_tokens":2000,"cache_read_tokens":20000,"tool_calls":[{"name":"run_command","args":{"CommandLine":"ls"}}]}"#.to_string(),
            r#"{"step_index":7,"type":"GENERIC","status":"DONE","created_at":"2026-12-27T10:10:11Z","content":"ok"}"#.to_string(),
        ];
        let s = analyze_transcript_lines(lines);
        assert_eq!(s.llm_latencies_s, vec![4, 6]);
        assert_eq!(s.cycle_latencies_s, vec![12]);
        assert_eq!(s.active_secs, 12);
    }

    #[test]
    fn epoch_secs_to_ymd_roundtrips_with_parse_iso8601() {
        assert_eq!(epoch_secs_to_ymd(0), (1970, 1, 1));
        assert_eq!(epoch_secs_to_ymd(1_798_365_600), (2026, 12, 27));
        let leap = parse_iso8601_secs(b"2024-02-29T00:00:00Z").unwrap() as u64;
        assert_eq!(epoch_secs_to_ymd(leap), (2024, 2, 29));
        assert_eq!(format_utc_ymd(leap), "2024-02-29");
    }

    #[test]
    fn parses_rtk_daily_json_and_filters_by_date_window() {
        let sample = br#"{"summary":{"total_commands":73},"daily":[
            {"date":"2026-12-18","commands":2,"input_tokens":533,"output_tokens":501,"saved_tokens":32},
            {"date":"2026-12-21","commands":4,"input_tokens":1941,"output_tokens":91,"saved_tokens":1850},
            {"date":"2026-12-27","commands":44,"input_tokens":21837,"output_tokens":6176,"saved_tokens":15661},
            {"date":"2026-12-28","commands":23,"input_tokens":11493,"output_tokens":4099,"saved_tokens":7394}
        ]}"#;
        let recent = parse_rtk_daily_json(sample, Some("2026-12-27")).unwrap();
        assert_eq!(
            recent,
            RtkFleetStats {
                commands: 67,
                input_tokens: 33_330,
                output_tokens: 10_275,
                saved_tokens: 23_055,
            }
        );
        let all = parse_rtk_daily_json(sample, None).unwrap();
        assert_eq!(all.commands, 73);
        assert_eq!(all.saved_tokens, 24_937);
    }

    #[test]
    fn tracks_zing_hook_roi_and_ai_adoption() {
        let lines = vec![
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","model":"m1","input_tokens":10000,"cache_read_tokens":0,"tool_calls":[{"name":"read_file","args":{"Path":"a.rs","StartLine":1,"EndLine":50}},{"name":"read_file","args":{"Path":"b.rs"}},{"name":"run_command","args":{"CommandLine":"zing kb search --ai \"simd\" && zing libs show dinkydb"}}]}"#.to_string(),
            r#"{"step_index":2,"type":"GENERIC","status":"DONE","content":"ok"}"#.to_string(),
            r#"{"step_index":3,"type":"GENERIC","status":"ERROR","error":"tool call denied by pre-tool hook: File is 30 KB (>24 KB) with no StartLine/EndLine."}"#.to_string(),
            r#"{"step_index":4,"type":"GENERIC","status":"DONE","content":"A pre-tool hook changed the arguments of this tool call before it ran. Changed: CommandLine.\nok"}"#.to_string(),
            r#"{"step_index":5,"type":"SYSTEM_MESSAGE","content":"[zing] Context ~205k. Finish current atomic step."}"#.to_string(),
            r#"{"step_index":6,"type":"SYSTEM_MESSAGE","content":"Uncommitted changes remain in files you edited (src/lib.rs)."}"#.to_string(),
        ];
        let s = analyze_transcript_lines(lines);
        assert_eq!(s.read_calls_total, 2);
        assert_eq!(s.read_calls_bounded, 1);
        assert_eq!(s.read_deny_code, 1);
        assert_eq!(s.read_deny_burst, 0);
        assert_eq!(s.rtk_hook_rewrites, 1);
        assert_eq!(s.ctx_guard_b2, 1);
        assert_eq!(s.stop_guard_nudges, 1);
        assert_eq!(s.zing_cli_calls, 2);
        assert_eq!(s.zing_ai_calls, 1);
    }
}
