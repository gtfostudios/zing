//! Sub-2ms Antigravity CLI `statusLine` and `terminalTitle` renderer (`zing statusline`).
//!
//! Consumes the live JSON payload piped by Antigravity CLI (`1.6.5+`, including `model.quota_bucket`)
//! and emits a single compact line (full, `--stack`, or plain `--title`). Always fails open with
//! exit code 0 so the CLI's 30-failure circuit breaker never disables the status line.

use crate::skill_audit::{parse_mini_json, JsonVal};
use std::env;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, ExitCode};

const CTX_WARN_1_TOKENS: u64 = 120_000;
const CTX_WARN_2_TOKENS: u64 = 200_000;
const ORCH_CTX_WARN_TOKENS: u64 = 150_000;
const QUOTA_BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenderMode {
    Full,
    Stack,
    Title,
}

#[derive(Debug, Clone, Default)]
struct StatusState {
    cwd: String,
    project_dir: String,
    model_id: String,
    model_display: String,
    quota_bucket: Option<String>,
    agent_state: String,
    cycle_mode: String,
    vcs_type: String,
    sandbox_enabled: bool,
    ctx_used_pct: Option<f64>,
    ctx_tokens: Option<u64>,
    exceeds_200k: bool,
    quota_remaining_frac: Option<f64>,
    quota_reset_secs: Option<u64>,
    running_subagents: usize,
    task_count: usize,
    pending_input_count: usize,
    cost_usd: Option<f64>,
    terminal_width: usize,
}

pub fn run(args: &[String]) -> ExitCode {
    let mut mode = RenderMode::Full;
    let mut use_color = env::var_os("NO_COLOR").is_none();
    let mut include_git = true;

    for arg in args {
        match arg.as_str() {
            "--stack" => mode = RenderMode::Stack,
            "--title" => {
                mode = RenderMode::Title;
                use_color = false;
            }
            "--no-color" | "--plain" => use_color = false,
            "--no-git" => include_git = false,
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing statusline [--stack | --title] [--no-color] [--no-git]\n\
                     Reads Antigravity CLI statusLine/terminalTitle JSON from stdin."
                );
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
    }

    let mut raw = String::new();
    if io::stdin().read_to_string(&mut raw).is_err() || raw.trim().is_empty() {
        return ExitCode::SUCCESS;
    }

    let Some(state) = parse_status_payload(&raw) else {
        return ExitCode::SUCCESS;
    };

    let git = if include_git {
        probe_git_badge(&state)
    } else {
        None
    };

    let line = render_status(&state, git.as_ref(), mode, use_color);
    if !line.is_empty() {
        println!("{line}");
    }
    ExitCode::SUCCESS
}

fn obj_get<'a>(fields: &'a [(String, JsonVal)], key: &str) -> Option<&'a JsonVal> {
    fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn obj_str<'a>(fields: &'a [(String, JsonVal)], key: &str) -> Option<&'a str> {
    match obj_get(fields, key) {
        Some(JsonVal::Str(s)) if !s.is_empty() => Some(s.as_str()),
        _ => None,
    }
}

fn obj_num(fields: &[(String, JsonVal)], key: &str) -> Option<f64> {
    match obj_get(fields, key) {
        Some(JsonVal::Num(n)) => Some(*n),
        _ => None,
    }
}

fn obj_bool(fields: &[(String, JsonVal)], key: &str) -> Option<bool> {
    match obj_get(fields, key) {
        Some(JsonVal::Bool(b)) => Some(*b),
        _ => None,
    }
}

fn parse_status_payload(raw: &str) -> Option<StatusState> {
    // 1. Parse top-level status JSON object
    let Ok(JsonVal::Obj(root)) = parse_mini_json(raw.trim()) else {
        return None;
    };

    let mut st = StatusState {
        cwd: obj_str(&root, "cwd").unwrap_or("").to_string(),
        agent_state: obj_str(&root, "agent_state").unwrap_or("").to_string(),
        cycle_mode: obj_str(&root, "cycle_mode").unwrap_or("").to_string(),
        exceeds_200k: obj_bool(&root, "exceeds_200k_tokens").unwrap_or(false),
        task_count: obj_num(&root, "task_count")
            .map(|n| n.max(0.0) as usize)
            .unwrap_or(0),
        pending_input_count: obj_num(&root, "pending_input_count")
            .map(|n| n.max(0.0) as usize)
            .unwrap_or(0),
        terminal_width: obj_num(&root, "terminal_width")
            .map(|n| n.max(0.0) as usize)
            .unwrap_or(120),
        ..Default::default()
    };

    // 2. Extract workspace, model (incl. agy 1.6.5 model.quota_bucket), vcs, sandbox, cost
    if let Some(JsonVal::Obj(ws)) = obj_get(&root, "workspace") {
        st.project_dir = obj_str(ws, "project_dir")
            .or_else(|| obj_str(ws, "current_dir"))
            .unwrap_or("")
            .to_string();
    }
    if let Some(JsonVal::Obj(model)) = obj_get(&root, "model") {
        st.model_id = obj_str(model, "id").unwrap_or("").to_string();
        st.model_display = obj_str(model, "display_name")
            .or_else(|| obj_str(model, "id"))
            .unwrap_or("")
            .to_string();
        st.quota_bucket = obj_str(model, "quota_bucket").map(str::to_string);
    }
    if let Some(JsonVal::Obj(vcs)) = obj_get(&root, "vcs") {
        st.vcs_type = obj_str(vcs, "type").unwrap_or("").to_string();
    }
    if let Some(JsonVal::Obj(sb)) = obj_get(&root, "sandbox") {
        st.sandbox_enabled = obj_bool(sb, "enabled").unwrap_or(false);
    }
    if let Some(JsonVal::Obj(cost)) = obj_get(&root, "cost") {
        st.cost_usd = obj_num(cost, "total_usd");
    }

    // 3. Extract active context window metrics (prefer live turn current_usage over cumulative total)
    if let Some(JsonVal::Obj(cw)) = obj_get(&root, "context_window") {
        st.ctx_used_pct = obj_num(cw, "used_percentage");
        let cur_tokens = match obj_get(cw, "current_usage") {
            Some(JsonVal::Obj(cu)) => {
                let inp = obj_num(cu, "input_tokens").unwrap_or(0.0);
                let cr = obj_num(cu, "cache_read_input_tokens").unwrap_or(0.0);
                let cc = obj_num(cu, "cache_creation_input_tokens").unwrap_or(0.0);
                let sum = (inp + cr + cc).max(0.0) as u64;
                if sum > 0 {
                    Some(sum)
                } else {
                    None
                }
            }
            _ => None,
        };
        let fallback_tokens = obj_num(cw, "total_input_tokens")
            .filter(|&n| n > 0.0)
            .map(|n| n as u64);
        st.ctx_tokens = cur_tokens.or(fallback_tokens);
    }

    // 4. Resolve active quota bucket (agy 1.6.5 exact match via model.quota_bucket, else first active)
    if let Some(JsonVal::Obj(quota_map)) = obj_get(&root, "quota") {
        let selected = st
            .quota_bucket
            .as_deref()
            .and_then(|bucket| obj_get(quota_map, bucket))
            .and_then(|v| match v {
                JsonVal::Obj(f) => Some(f),
                _ => None,
            })
            .or_else(|| {
                quota_map.iter().find_map(|(_, v)| match v {
                    JsonVal::Obj(f) if !obj_bool(f, "disabled").unwrap_or(false) => Some(f),
                    _ => None,
                })
            });
        if let Some(q) = selected {
            st.quota_remaining_frac = obj_num(q, "remaining_fraction");
            st.quota_reset_secs = obj_num(q, "reset_in_seconds")
                .filter(|&n| n >= 0.0)
                .map(|n| n as u64);
        }
    }

    // 5. Count running subagents
    if let Some(JsonVal::Arr(subs)) = obj_get(&root, "subagents") {
        st.running_subagents = subs
            .iter()
            .filter(|item| match item {
                JsonVal::Obj(f) => obj_str(f, "status") == Some("running"),
                _ => false,
            })
            .count();
    }

    Some(st)
}

#[derive(Debug, Clone)]
struct GitBadge {
    branch: String,
    dirty: usize,
}

fn probe_git_badge(st: &StatusState) -> Option<GitBadge> {
    if !st.vcs_type.is_empty() && st.vcs_type != "git" {
        return None;
    }
    let dir = if !st.project_dir.is_empty() {
        &st.project_dir
    } else if !st.cwd.is_empty() {
        &st.cwd
    } else {
        return None;
    };
    let path = Path::new(dir);
    if !path.is_dir() {
        return None;
    }
    // Single porcelain v2 call matches zing snap (~1-2ms on warm dcache)
    let out = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["status", "--porcelain=v2", "--branch"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let mut branch = String::new();
    let mut dirty = 0usize;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            branch = rest.trim().to_string();
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            dirty += 1;
        }
    }
    if branch.is_empty() {
        branch = "HEAD".to_string();
    }
    Some(GitBadge { branch, dirty })
}

fn is_orchestrator_model(st: &StatusState) -> bool {
    st.model_id.to_ascii_lowercase().contains("orchestrator")
        || st
            .model_display
            .to_ascii_lowercase()
            .contains("orchestrator")
}

fn short_model_name(name: &str, compact: bool) -> String {
    if !compact {
        return name.to_string();
    }
    name.strip_prefix("Gemini ").unwrap_or(name).to_string()
}

fn format_reset_duration(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

fn quota_bar_char(frac: f64) -> char {
    let clamped = frac.clamp(0.0, 1.0);
    let idx = ((clamped * 7.0).round() as usize).min(7);
    QUOTA_BLOCKS[idx]
}

fn paint(text: &str, ansi: &str, use_color: bool) -> String {
    if use_color && !ansi.is_empty() {
        format!("\x1b[{ansi}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

fn render_status(
    st: &StatusState,
    git: Option<&GitBadge>,
    mode: RenderMode,
    use_color: bool,
) -> String {
    // 1. Plain terminal tab title mode
    if mode == RenderMode::Title {
        return render_title(st, git);
    }

    let narrow = st.terminal_width > 0 && st.terminal_width < 92;
    let is_orch = is_orchestrator_model(st);
    let mut parts: Vec<String> = Vec::new();

    // 2. Model & quota (full mode only; --stack defers these to the built-in row)
    if mode == RenderMode::Full {
        if !st.model_display.is_empty() {
            let dot = match st.agent_state.as_str() {
                "working" | "tool_use" => paint("⚡", "36", use_color),
                "error" => paint("✖", "31", use_color),
                "reviewing" => paint("◔", "33", use_color),
                _ => paint("●", "32", use_color),
            };
            let label = short_model_name(&st.model_display, narrow);
            parts.push(format!("{dot} {}", paint(&label, "1", use_color)));
        }

        if let Some(frac) = st.quota_remaining_frac {
            let pct = (frac.clamp(0.0, 1.0) * 100.0).round() as u64;
            let bar = quota_bar_char(frac);
            let reset = st
                .quota_reset_secs
                .map(|s| format!("({})", format_reset_duration(s)))
                .unwrap_or_default();
            let raw_q = format!("{bar} {pct}%{reset}");
            let color = if pct < 20 {
                "31"
            } else if pct < 50 {
                "33"
            } else {
                "32"
            };
            parts.push(paint(&raw_q, color, use_color));
        }
    }

    // 3. Context gauge with Orchestrator 150k dual-cache TTL warning
    if let Some(ctx_seg) = format_ctx_segment(st, is_orch, narrow, use_color) {
        parts.push(ctx_seg);
    }

    // 4. Git branch & dirty count
    if let Some(g) = git {
        let seg = if g.dirty > 0 {
            paint(&format!("{} *{}", g.branch, g.dirty), "33", use_color)
        } else {
            paint(&g.branch, "32", use_color)
        };
        parts.push(seg);
    }

    // 5. Mode, sandbox, subagents, tasks, queued input, and optional cost
    if !st.cycle_mode.is_empty() {
        parts.push(paint(&st.cycle_mode, "35", use_color));
    }
    if st.sandbox_enabled {
        parts.push(paint("sandbox", "36", use_color));
    }
    if st.running_subagents > 0 {
        parts.push(paint(
            &format!("agents:{}", st.running_subagents),
            "36",
            use_color,
        ));
    }
    if st.task_count > 0 {
        parts.push(paint(&format!("bg:{}", st.task_count), "34", use_color));
    }
    if st.pending_input_count > 0 {
        parts.push(paint(
            &format!("queued:{}", st.pending_input_count),
            "33",
            use_color,
        ));
    }
    if !narrow {
        if let Some(usd) = st.cost_usd.filter(|&c| c > 0.0) {
            parts.push(paint(&format!("${usd:.2}"), "2", use_color));
        }
    }

    let sep = paint(" │ ", "2", use_color);
    parts.join(&sep)
}

fn format_ctx_segment(
    st: &StatusState,
    is_orch: bool,
    narrow: bool,
    use_color: bool,
) -> Option<String> {
    if st.ctx_used_pct.is_none() && st.ctx_tokens.is_none() {
        return None;
    }
    let tokens = st.ctx_tokens.unwrap_or(0);
    let pct_val = st.ctx_used_pct.map(|p| p.round().clamp(0.0, 100.0) as u64);

    let is_red = st.exceeds_200k
        || tokens >= CTX_WARN_2_TOKENS
        || (is_orch && tokens >= ORCH_CTX_WARN_TOKENS)
        || pct_val.is_some_and(|p| p >= 80);
    let is_amber = !is_red && (tokens >= CTX_WARN_1_TOKENS || pct_val.is_some_and(|p| p >= 60));

    let mut text = String::from("ctx ");
    if let Some(p) = pct_val {
        text.push_str(&format!("{p}%"));
        if !narrow && tokens >= 1000 {
            text.push_str(&format!(" ({}k)", tokens / 1000));
        }
    } else {
        text.push_str(&format!("{}k", tokens / 1000));
    }

    if is_red && is_orch && tokens >= ORCH_CTX_WARN_TOKENS {
        text.push_str(" /compact!");
    } else if is_red {
        text.push_str(" /compact");
    }

    let color = if is_red {
        "1;31"
    } else if is_amber {
        "33"
    } else {
        "36"
    };
    Some(paint(&text, color, use_color))
}

fn render_title(st: &StatusState, git: Option<&GitBadge>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let dir = if !st.project_dir.is_empty() {
        &st.project_dir
    } else {
        &st.cwd
    };
    if let Some(base) = Path::new(dir).file_name().and_then(|s| s.to_str()) {
        if let Some(g) = git {
            if g.dirty > 0 {
                parts.push(format!("{base} [{} *{}]", g.branch, g.dirty));
            } else {
                parts.push(format!("{base} [{}]", g.branch));
            }
        } else {
            parts.push(base.to_string());
        }
    }
    if !st.model_display.is_empty() {
        parts.push(short_model_name(&st.model_display, true));
    }
    if let Some(p) = st.ctx_used_pct {
        parts.push(format!("ctx {}%", p.round().clamp(0.0, 100.0) as u64));
    }
    if let Some(frac) = st.quota_remaining_frac {
        parts.push(format!(
            "{}%",
            (frac.clamp(0.0, 1.0) * 100.0).round() as u64
        ));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_165: &str = r#"{
        "cwd": "/tmp/demo-app",
        "model": {
            "id": "orchestrator-neon",
            "display_name": "Orchestrator (Neon)",
            "quota_bucket": "neon-weekly"
        },
        "workspace": {
            "current_dir": "/tmp/demo-app",
            "project_dir": "/tmp/demo-app"
        },
        "context_window": {
            "total_input_tokens": 180000,
            "used_percentage": 42.4,
            "current_usage": {
                "input_tokens": 120000,
                "cache_read_input_tokens": 35000,
                "cache_creation_input_tokens": 0
            }
        },
        "exceeds_200k_tokens": false,
        "quota": {
            "flash-weekly": {
                "remaining_fraction": 0.99,
                "reset_in_seconds": 3600
            },
            "neon-weekly": {
                "remaining_fraction": 0.42,
                "reset_in_seconds": 10800
            }
        },
        "agent_state": "working",
        "cycle_mode": "plan",
        "subagents": [
            {"name": "a", "role": "research", "status": "running"},
            {"name": "b", "role": "qa", "status": "completed"}
        ],
        "task_count": 1,
        "terminal_width": 120,
        "cost": {"total_usd": 0.37}
    }"#;

    #[test]
    fn resolves_exact_quota_bucket_and_orchestrator_150k_warning() {
        let st = parse_status_payload(SAMPLE_165).expect("valid payload");
        assert_eq!(st.quota_bucket.as_deref(), Some("neon-weekly"));
        assert!((st.quota_remaining_frac.unwrap() - 0.42).abs() < 1e-6);
        assert_eq!(st.ctx_tokens, Some(155_000));
        assert_eq!(st.running_subagents, 1);

        let git = GitBadge {
            branch: "main".to_string(),
            dirty: 2,
        };
        let full = render_status(&st, Some(&git), RenderMode::Full, false);
        assert!(full.contains("Orchestrator (Neon)"), "got: {full}");
        assert!(full.contains("42%(3h)"), "got: {full}");
        assert!(full.contains("ctx 42% (155k) /compact!"), "got: {full}");
        assert!(full.contains("main *2"), "got: {full}");
        assert!(full.contains("agents:1"), "got: {full}");
        assert!(full.contains("$0.37"), "got: {full}");
    }

    #[test]
    fn stack_mode_omits_model_and_quota_and_title_is_plain() {
        let st = parse_status_payload(SAMPLE_165).expect("valid payload");
        let git = GitBadge {
            branch: "main".to_string(),
            dirty: 0,
        };
        let stacked = render_status(&st, Some(&git), RenderMode::Stack, false);
        assert!(!stacked.contains("Orchestrator (Neon)"));
        assert!(!stacked.contains("42%(3h)"));
        assert!(stacked.contains("ctx 42% (155k) /compact!"));

        let title = render_status(&st, Some(&git), RenderMode::Title, true);
        assert!(
            !title.contains('\x1b'),
            "title must not contain ANSI escapes"
        );
        assert_eq!(
            title,
            "demo-app [main] · Orchestrator (Neon) · ctx 42% · 42%"
        );
    }

    #[test]
    fn falls_back_to_first_enabled_quota_bucket_when_quota_bucket_missing() {
        let raw = r#"{
            "model": {"id": "gemini-flash", "display_name": "Gemini Flash"},
            "quota": {
                "disabled-bucket": {"remaining_fraction": 0.10, "disabled": true},
                "active-bucket": {"remaining_fraction": 0.85, "reset_in_seconds": 1800}
            },
            "terminal_width": 80
        }"#;
        let st = parse_status_payload(raw).expect("valid payload");
        let out = render_status(&st, None, RenderMode::Full, false);
        assert!(
            out.contains("Flash"),
            "narrow mode trims Gemini prefix: {out}"
        );
        assert!(out.contains("85%(30m)"), "got: {out}");
    }
}
