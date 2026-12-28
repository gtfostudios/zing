#!/usr/bin/env python3
"""Reproducible Vanilla vs. Hybrid+zing headless Antigravity A/B benchmark runner.

Runs isolated `agy -p` sessions on pinned upstream non-Rust reference codebases (Python, Go,
C++, C), extracts ground-truth per-turn token and timing metrics from `transcript_full.jsonl`,
and grades both resulting compiled Rust binaries using the same external parity test scripts.
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import shutil
import subprocess
import sys
import time
from collections import deque
from datetime import datetime
from pathlib import Path


BENCH_ROOT = Path(__file__).resolve().parent
ZING_REPO = BENCH_ROOT.parent

TIERS = {
    "httpstat": {
        "lang": "Python",
        "complexity": "Small (Break-Even)",
        "ref_rel": "http/httpstat",
        "bin_name": "httpstat-rs",
        "verifier": "verify_httpstat.py",
        "prompt": (
            "Inspect the Python httpstat reference in {ref_dir} and build a clean-room, zero-copy "
            "compiled Rust CLI named `httpstat-rs` in the current workspace (zero external crates; "
            "release profile opt-level=3, lto='thin', strip=true). Support: HTTP/1.1 GET/POST via "
            "`-X <METHOD>`, custom headers via `-H 'Key: Value'`, reusable `&[u8]` response buffer "
            "parsing, DNS/connect/TTFB/total millisecond timing breakdown and compact ASCII waterfall "
            "output, status code display, exit 0 on success. Write unit tests and verify "
            "`cargo test && cargo build --release` succeed cleanly."
        ),
    },
    "gitleaks": {
        "lang": "Go",
        "complexity": "Medium",
        "ref_rel": "security/gitleaks",
        "bin_name": "leakguard",
        "verifier": "verify_gitleaks.py",
        "prompt": (
            "Inspect the Go gitleaks reference in {ref_dir} and build a clean-room, zero-copy "
            "parallel compiled Rust secret-scanner CLI named `leakguard` in the current workspace "
            "(zero external crates; release profile opt-level=3, lto='thin', strip=true). Support: "
            "accepting a file or directory path (skipping `.git/`, `target/`, binary files), "
            "reused per-thread `Vec<u8>` buffer + `std::thread::scope` parallel scan, zero-alloc "
            "`&[u8]` line scanning, built-in detectors for AWS access keys (AKIA...), GitHub PATs "
            "(ghp_...), Slack tokens (xoxb-...), PEM private key headers, and generic high-entropy "
            "assignments; Shannon entropy helper; inline `# gitleaks:allow` and `// gitleaks:allow` "
            "suppression; `--redact`; `--format compact|json`; exit 0 clean / 1 leaks found. "
            "Write unit tests and verify `cargo test && cargo build --release` succeed cleanly."
        ),
    },
    "ninja": {
        "lang": "C++",
        "complexity": "Medium-Large",
        "ref_rel": "build/ninja",
        "bin_name": "ninjar",
        "verifier": "verify_ninja.py",
        "prompt": (
            "Inspect the C++ ninja reference in {ref_dir} and build a clean-room, zero-copy "
            "compiled Rust `.ninja` build runner CLI named `ninjar` in the current workspace "
            "(zero external crates; release profile opt-level=3, lto='thin', strip=true). Support: "
            "`-C <dir>`, `-f <file>` (default `build.ninja`), `-j <N>` parallel jobs, `-n` dry-run; "
            "zero-copy `&[u8]` parser for top-level `var = val`, `rule <name>` (`command = ...`), "
            "`build <out>: <rule> <ins...>`, and `default <target>`; `$var`, `$in`, `$out` expansion; "
            "index-based DAG with topological sort and cycle detection (non-zero exit on cycle); "
            "mtime incremental skip/rebuild. Write unit tests and verify `cargo test && cargo build --release` succeed cleanly."
        ),
    },
    "curl": {
        "lang": "C",
        "complexity": "Large",
        "ref_rel": "http/curl",
        "bin_name": "zurl",
        "verifier": "verify_curl.py",
        "prompt": (
            "Inspect the C curl reference in {ref_dir} (especially `src/tool_getparam.c`, "
            "`src/tool_operate.c`, and `lib/http.c`) and build a clean-room, zero-copy compiled "
            "Rust HTTP/1.1 CLI named `zurl` in the current workspace (zero external crates; release "
            "profile opt-level=3, lto='thin', strip=true). Support: reusable `&[u8]` I/O buffer and "
            "chunked transfer decoding, `-X <METHOD>`, `-H 'K: V'`, `-d <data>`, `-i` (include headers), "
            "`-I` (HEAD), `-s` (silent), `-S` (show errors), `-f` (exit 22 on HTTP >= 400), `-L` "
            "(follow redirects), `-o <file>`, `-w <fmt>` supporting `%{http_code}`, `%{time_total}`, "
            "`%{size_download}`, `-u user:pass` (Basic Auth), `--connect-timeout <sec>`, `-m <sec>`, "
            "and curl-compatible exit codes (0, 6, 7, 22, 28). Write unit tests and verify "
            "`cargo test && cargo build --release` succeed cleanly."
        ),
    },
}

HYBRID_AGENTS_MD = """# Hybrid Compute Workspace Rules (Break-Even Discipline)
- Use `zing` + `rtk` when they pay off:
  - Unfamiliar files `>500L` (C/C++/Go/Rust/Python): run `zing map [--grep <term>] <file>` or `zing slice <file> <symbol>` FIRST — never dump giant files into context.
  - Shared contract sweeps: `zing impact <symbol> <dir>`.
  - Parallel verification: `zing check "cargo test --quiet" "cargo build --release"` (or let `rtk` fold verbose `cargo`/`rg`).
  - Tiny/small files `<=500L`: use native `read_file`/`edit_file` directly — skip loading extra `SKILL.md` files unless you hit a stack-specific trap.
- Preserve incremental `target/` cache (never run `cargo clean`).
"""

HYBRID_ZING_TOML = """verify_rust = ["cargo check --quiet", "cargo test --quiet"]
"""


def _parse_ts(ts: str | None) -> float | None:
    if not ts:
        return None
    try:
        return datetime.fromisoformat(ts.replace("Z", "+00:00")).timestamp()
    except Exception:
        return None


def _extract_transcript_metrics(transcript_path: Path) -> dict:
    rows = []
    with transcript_path.open("r", encoding="utf-8", errors="ignore") as f:
        for line in f:
            line = line.strip()
            if line:
                try:
                    rows.append(json.loads(line))
                except Exception:
                    continue

    pending: deque[tuple[str, str]] = deque()
    per_turn: list[dict] = []
    totals = {
        "planner_calls": 0,
        "uncached_in": 0,
        "cache_read": 0,
        "output_tokens": 0,
        "peak_ctx": 0,
        "read_bytes": 0,
        "cmd_bytes": 0,
        "tool_errors": 0,
        "zing_calls": 0,
        "rtk_calls": 0,
        "models": {},
    }
    prev_ts: float | None = None
    for r in rows:
        typ = r.get("type")
        if typ == "PLANNER_RESPONSE":
            totals["planner_calls"] += 1
            m_name = str(r.get("model") or "unknown")
            totals["models"][m_name] = totals["models"].get(m_name, 0) + 1
            inp = int(r.get("input_tokens") or 0)
            ca = int(r.get("cache_read_tokens") or 0)
            out = int(r.get("output_tokens") or 0)
            ctx = inp + ca
            totals["uncached_in"] += inp
            totals["cache_read"] += ca
            totals["output_tokens"] += out
            totals["peak_ctx"] = max(totals["peak_ctx"], ctx)
            ts = _parse_ts(r.get("created_at"))
            dt = round(ts - prev_ts, 1) if (ts and prev_ts) else 0.0
            prev_ts = ts
            t_names = []
            for tc in r.get("tool_calls") or []:
                nm = str(tc.get("name") or "")
                args = tc.get("args") or {}
                cmd = str(args.get("CommandLine") or "") if isinstance(args, dict) else ""
                if nm == "run_command":
                    if "zing " in cmd:
                        totals["zing_calls"] += 1
                    if "rtk " in cmd:
                        totals["rtk_calls"] += 1
                summary = cmd[:48] if nm == "run_command" else Path(str(args.get("Path") or "")).name
                pending.append((nm, summary))
                t_names.append(f"{nm}({summary})" if summary else nm)
            per_turn.append({
                "turn": totals["planner_calls"],
                "uncached_in": inp,
                "cache_read": ca,
                "output": out,
                "ctx": ctx,
                "dt_s": dt,
                "tools": ", ".join(t_names[:3]) + (f" (+{len(t_names)-3})" if len(t_names) > 3 else ""),
                "res_bytes": 0,
            })
        elif typ == "GENERIC":
            content = r.get("content") or ""
            b = len(content.encode("utf-8", errors="ignore")) if isinstance(content, str) else 0
            nm, _ = pending.popleft() if pending else ("", "")
            if nm == "read_file":
                totals["read_bytes"] += b
            elif nm == "run_command":
                totals["cmd_bytes"] += b
            if r.get("status") in ("ERROR", "CANCELED") or r.get("exit_code") not in (None, 0):
                totals["tool_errors"] += 1
            if per_turn:
                per_turn[-1]["res_bytes"] += b

    return {"totals": totals, "per_turn": per_turn}


def _find_new_transcript(before: set[str], brain_dir: Path, conv_id: str | None) -> Path | None:
    if conv_id:
        for fname in ("transcript_full.jsonl", "transcript.jsonl"):
            p = brain_dir / conv_id / ".system_generated/logs" / fname
            if p.is_file():
                return p
    after = set(glob.glob(str(brain_dir / "*/.system_generated/logs/transcript_full.jsonl")))
    created = sorted(after - before, key=os.path.getmtime, reverse=True)
    if created:
        return Path(created[0])
    all_sorted = sorted(after, key=os.path.getmtime, reverse=True)
    return Path(all_sorted[0]) if all_sorted else None


def _setup_workspace(ws: Path, hybrid: bool) -> None:
    if ws.exists():
        shutil.rmtree(ws)
    ws.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=ws, check=True)
    if hybrid:
        (ws / "AGENTS.md").write_text(HYBRID_AGENTS_MD)
        (ws / ".zing.toml").write_text(HYBRID_ZING_TOML)
        for sk in ("zing", "rust-standards"):
            src = ZING_REPO / "skills" / sk
            if src.is_dir():
                shutil.copytree(src, ws / ".agents/skills" / sk)


def _run_single(tier_key: str, mode: str, model: str, research_dir: Path, work_root: Path, timeout_s: int) -> dict:
    spec = TIERS[tier_key]
    ref_dir = research_dir / spec["ref_rel"]
    hybrid = mode.startswith("hybrid")
    ws = work_root / f"{tier_key}-{mode}"
    _setup_workspace(ws, hybrid=hybrid)

    base_prompt = spec["prompt"].replace("{ref_dir}", str(ref_dir))
    if hybrid:
        prompt = base_prompt
    else:
        prompt = (
            "Constraint: Use standard shell and file tools only (do not invoke `zing`, `gfast`, or `rtk`).\n\n"
            + base_prompt
        )

    brain_dir = Path.home() / ".gemini/antigravity-cli/brain"
    before = set(glob.glob(str(brain_dir / "*/.system_generated/logs/transcript_full.jsonl")))

    env = os.environ.copy()
    env["WA_LOCK_HOOK_DISABLE"] = "1"
    if not hybrid:
        env["ZING_HOOK_DISABLE"] = "1"
    else:
        env.pop("ZING_HOOK_DISABLE", None)

    cmd = [
        "agy",
        "-p",
        prompt,
        "--model",
        model,
        "--add-dir",
        str(ref_dir),
        "--dangerously-skip-permissions",
        "--no-server",
        "--output-format",
        "json",
        "--print-timeout",
        f"{timeout_s}s",
    ]
    if not hybrid:
        cmd.append("--disable-slash-commands")

    t0 = time.perf_counter()
    res = subprocess.run(cmd, cwd=ws, env=env, capture_output=True, text=True, timeout=timeout_s + 60)
    wall_s = round(time.perf_counter() - t0, 2)

    conv_id = None
    try:
        j = json.loads(res.stdout)
        conv_id = j.get("conversation_id") or j.get("conversationId") or j.get("session_id")
    except Exception:
        pass

    tr_path = _find_new_transcript(before, brain_dir, conv_id)
    metrics = _extract_transcript_metrics(tr_path) if tr_path else {"totals": {}, "per_turn": []}

    # Locate built release binary
    built_bin = ws / "target/release" / spec["bin_name"]
    if not built_bin.is_file():
        # Fallback: first non-.d executable in target/release
        cands = [
            p for p in (ws / "target/release").glob("*")
            if p.is_file() and os.access(p, os.X_OK) and "." not in p.name
        ] if (ws / "target/release").is_dir() else []
        if cands:
            built_bin = cands[0]

    ver_script = BENCH_ROOT / spec["verifier"]
    verify_out = {"passed": 0, "total": 0}
    if built_bin.is_file() and ver_script.is_file():
        vcmd = [sys.executable, str(ver_script), str(built_bin)]
        if tier_key == "httpstat":
            vcmd.append(str(ref_dir / "httpstat.py"))
        elif tier_key == "gitleaks":
            vcmd.append(str(ZING_REPO / "src"))
        vr = subprocess.run(vcmd, capture_output=True, text=True, timeout=60)
        try:
            verify_out = json.loads(vr.stdout)
        except Exception:
            verify_out = {"passed": 0, "total": 0, "raw_err": vr.stderr[-200:]}

    return {
        "tier": tier_key,
        "lang": spec["lang"],
        "mode": mode,
        "model": model,
        "agy_exit": res.returncode,
        "wall_s": wall_s,
        "transcript": str(tr_path) if tr_path else "",
        "totals": metrics["totals"],
        "per_turn": metrics["per_turn"],
        "verify": verify_out,
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--research-dir", default=str(Path.home() / "projects/research"))
    ap.add_argument("--work-root", default="/tmp/zing-bench")
    ap.add_argument("--model", default="gemini-helium-medium")
    ap.add_argument("--tiers", default="httpstat,gitleaks,ninja,curl")
    ap.add_argument("--timeout", type=int, default=480)
    ap.add_argument("--include-orchestrator-bonus", action="store_true")
    ap.add_argument("--out", default="/tmp/zing-bench/results.json")
    args = ap.parse_args()

    research_dir = Path(args.research_dir)
    work_root = Path(args.work_root)
    work_root.mkdir(parents=True, exist_ok=True)
    results = []

    for tier in [t.strip() for t in args.tiers.split(",") if t.strip() in TIERS]:
        for mode in ("vanilla", "hybrid"):
            print(f"[bench] running {tier} / {mode} ({args.model})...", flush=True)
            r = _run_single(tier, mode, args.model, research_dir, work_root, args.timeout)
            t = r["totals"]
            v = r["verify"]
            print(
                f"  -> exit={r['agy_exit']} wall={r['wall_s']}s turns={t.get('planner_calls')} "
                f"in={t.get('uncached_in')} cache={t.get('cache_read')} out={t.get('output_tokens')} "
                f"peak={t.get('peak_ctx')} verify={v.get('passed')}/{v.get('total')}",
                flush=True,
            )
            results.append(r)
            Path(args.out).write_text(json.dumps(results, indent=2))

    if args.include_orchestrator_bonus and "curl" in TIERS:
        for mode, mod in (("vanilla-neon", "gemini-4-neon-high"), ("hybrid-orch", "Orchestrator (Neon)")):
            print(f"[bench] running bonus curl / {mode} ({mod})...", flush=True)
            r = _run_single("curl", mode, mod, research_dir, work_root, args.timeout)
            t = r["totals"]
            v = r["verify"]
            print(
                f"  -> exit={r['agy_exit']} wall={r['wall_s']}s turns={t.get('planner_calls')} "
                f"models={t.get('models')} in={t.get('uncached_in')} cache={t.get('cache_read')} "
                f"out={t.get('output_tokens')} peak={t.get('peak_ctx')} verify={v.get('passed')}/{v.get('total')}",
                flush=True,
            )
            results.append(r)
            Path(args.out).write_text(json.dumps(results, indent=2))

    Path(args.out).write_text(json.dumps(results, indent=2))
    print(f"[bench] saved {len(results)} run(s) to {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
