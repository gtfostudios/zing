#!/usr/bin/env python3
"""Zero-token Tier-1 scientific replay evaluator for zing upgrades.

Replays real historical Antigravity transcripts (no LLM calls) to measure:
  - fail-corpus : head-only vs 50/50 vs 20/80 truncation on real failing run_command logs
  - loop-replay : deterministic doom-loop confusion matrix (TP / FP / counterfactual tokens)
  - bust-fixtures: labeled ground-truth tests + wall/RSS check for trace-digest attribution
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import statistics
import subprocess
import tempfile
import time
from collections import Counter
from pathlib import Path

DEFAULT_BRAIN = Path.home() / ".gemini/antigravity-cli/brain"
ZING_BIN = Path("/usr/local/bin/zing")
ERROR_PATTERNS = re.compile(
    r"(error\[E\d+\]|(?i:\bfatal error\b)|(?i:\btraceback\b)|(?i:\bassertionerror\b)|"
    r"(?i:\bexception\b)|(?i:\bpanicked at\b)|\bFAILED\b|\bFAIL\b|(?i:\berror:)|"
    r"(?i:\bcommand not found\b)|(?i:\bpermission denied\b)|(?i:\bsyntaxerror\b))"
)


def iter_recent_transcripts(brain_dir: Path, days: int) -> list[Path]:
    cutoff = time.time() - days * 86400 if days > 0 else 0.0
    out: list[Path] = []
    for p in brain_dir.glob("*/.system_generated/logs/transcript_full.jsonl"):
        try:
            if days == 0 or p.stat().st_mtime >= cutoff:
                out.append(p)
        except OSError:
            pass
    return sorted(out)


def find_root_error_anchor(text: str) -> str | None:
    lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
    if not lines:
        return None
    # Prefer the last diagnostic line matching a known failure signature
    for ln in reversed(lines):
        if ERROR_PATTERNS.search(ln):
            return ln
    return lines[-1]


def trunc_head_only(text: str, max_bytes: int) -> str:
    raw = text.encode("utf-8", errors="replace")
    if len(raw) <= max_bytes:
        return text
    marker = b"\n... [output capped]\n"
    cut = max(0, max_bytes - len(marker))
    return raw[:cut].decode("utf-8", errors="ignore") + marker.decode("utf-8")


def trunc_head_tail(text: str, max_bytes: int, head_pct: int) -> str:
    raw = text.encode("utf-8", errors="replace")
    if len(raw) <= max_bytes:
        return text
    marker_tpl = f"\n... [{len(raw)}B truncated] ...\n".encode("utf-8")
    avail = max(0, max_bytes - len(marker_tpl))
    head_b = (avail * head_pct) // 100
    tail_b = avail - head_b
    head = raw[:head_b].decode("utf-8", errors="ignore")
    tail = raw[len(raw) - tail_b :].decode("utf-8", errors="ignore") if tail_b > 0 else ""
    return head + marker_tpl.decode("utf-8") + tail


def pct(vals: list[int], p: int) -> int:
    if not vals:
        return 0
    s = sorted(vals)
    idx = min(len(s) - 1, (len(s) * p) // 100)
    return s[idx]


def cmd_fail_corpus(brain_dir: Path, days: int, max_bytes: int) -> int:
    files = iter_recent_transcripts(brain_dir, days)
    dumps: list[tuple[str, str, str]] = []  # (conv8, cmd_snip, full_text)
    for p in files:
        conv8 = p.parents[2].name[:8]
        pending: list[tuple[str, str]] = []
        with p.open("r", encoding="utf-8", errors="ignore") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    r = json.loads(line)
                except Exception:
                    continue
                tp = r.get("type")
                if tp == "PLANNER_RESPONSE":
                    pending = [
                        (str(tc.get("name") or ""), str((tc.get("args") or {}).get("CommandLine") or ""))
                        for tc in (r.get("tool_calls") or [])
                    ]
                elif tp == "GENERIC" and pending:
                    nm, cl = pending.pop(0)
                    if nm != "run_command":
                        continue
                    rc = r.get("exit_code")
                    if rc in (None, 0):
                        continue
                    content = str(r.get("content") or "")
                    if len(content.encode("utf-8", errors="replace")) <= 500:
                        continue
                    # Extract body after "Command output:" when present
                    if "Command output:" in content:
                        body = content.split("Command output:", 1)[1].strip()
                    else:
                        body = content.strip()
                    if len(body.encode("utf-8", errors="replace")) > 500:
                        dumps.append((conv8, cl[:80].replace("\n", " "), body))

    n = len(dumps)
    over_cap = [d for d in dumps if len(d[2].encode("utf-8", errors="replace")) > max_bytes]
    print(f"[fail-corpus ({days}d)] transcripts={len(files)} | failing_dumps(>500B)={n} | exceeding_{max_bytes}B={len(over_cap)}")
    if n == 0:
        return 1

    policies = [
        ("raw", lambda s: s),
        ("head_only", lambda s: trunc_head_only(s, max_bytes)),
        ("split_50_50", lambda s: trunc_head_tail(s, max_bytes, 50)),
        ("split_20_80", lambda s: trunc_head_tail(s, max_bytes, 20)),
    ]

    for subset_name, subset in (("ALL (>500B)", dumps), (f"OVER CAP (>{max_bytes}B)", over_cap)):
        if not subset:
            continue
        print(f"\n  Subset: {subset_name} (n={len(subset)})")
        print(f"  {'Policy':<14} {'ErrSurvive':>12} {'p50_B':>8} {'p90_B':>8} {'Total_KB':>10}")
        for pname, fn in policies:
            kept = 0
            sizes: list[int] = []
            for _conv, _cmd, body in subset:
                anchor = find_root_error_anchor(body)
                out = fn(body)
                sizes.append(len(out.encode("utf-8", errors="replace")))
                if anchor and anchor in out:
                    kept += 1
            print(
                f"  {pname:<14} {kept:>4}/{len(subset):<4} ({100.0*kept/len(subset):5.1f}%) "
                f"{pct(sizes,50):>7} {pct(sizes,90):>7} {sum(sizes)/1024.0:>9.1f}"
            )
    return 0


def norm_args_hash(tool: str, args: dict) -> tuple[str, str]:
    # Ignore volatile metadata while preserving target path/lines/command
    cleaned = {k: v for k, v in sorted(args.items()) if k not in ("toolSummary", "WaitMsBeforeAsync", "NotificationTimeoutSeconds")}
    raw = json.dumps({"t": tool, "a": cleaned}, sort_keys=True, separators=(",", ":"))
    h = hashlib.blake2b(raw.encode("utf-8", errors="ignore"), digest_size=8).hexdigest()
    preview = str(args.get("CommandLine") or args.get("Path") or "")[:90].replace("\n", " ")
    return h, f"{tool}({preview})"


def cmd_loop_replay(brain_dir: Path, days: int) -> int:
    files = iter_recent_transcripts(brain_dir, days)
    print(f"[loop-replay ({days}d)] scanning {len(files)} transcripts...")

    for threshold in (3, 4, 5):
        triggers: list[tuple[str, int, str, str, int, int]] = []  # (conv8, turn, kind, preview, rem_turns, rem_ca_tok)
        for p in files:
            conv8 = p.parents[2].name[:8]
            rows = []
            with p.open("r", encoding="utf-8", errors="ignore") as f:
                for line in f:
                    line = line.strip()
                    if line:
                        try:
                            rows.append(json.loads(line))
                        except Exception:
                            pass
            # Gather planner turns with hashes
            planner_turns = []
            for r in rows:
                if r.get("type") != "PLANNER_RESPONSE":
                    continue
                tcs = r.get("tool_calls") or []
                ca = int(r.get("cache_read_tokens") or 0) + int(r.get("input_tokens") or 0)
                planner_turns.append((tcs, ca))

            ring: list[str] = []
            fired_keys: set[str] = set()
            for idx, (tcs, _ca) in enumerate(planner_turns):
                for tc in tcs:
                    nm = str(tc.get("name") or "")
                    args = tc.get("args") or {}
                    if nm in ("edit_file", "write_file"):
                        ring.clear()
                        continue
                    h, prev = norm_args_hash(nm, args)
                    ring.append(h)
                    if len(ring) > 12:
                        ring.pop(0)
                    # Consecutive identical (tool, args)
                    if len(ring) >= threshold and len(set(ring[-threshold:])) == 1:
                        key = f"eq:{h}"
                        if key not in fired_keys:
                            fired_keys.add(key)
                            rem_t = len(planner_turns) - idx - 1
                            rem_tok = sum(x[1] for x in planner_turns[idx + 1 :])
                            triggers.append((conv8, idx + 1, f"repeat_x{threshold}", prev, rem_t, rem_tok))
                    # 2-step cycle A->B->A->B->A->B (3 cycles = 6 entries)
                    elif len(ring) >= 6:
                        a, b = ring[-6], ring[-5]
                        if a != b and ring[-6:] == [a, b, a, b, a, b]:
                            key = f"cyc:{a}:{b}"
                            if key not in fired_keys:
                                fired_keys.add(key)
                                rem_t = len(planner_turns) - idx - 1
                                rem_tok = sum(x[1] for x in planner_turns[idx + 1 :])
                                triggers.append((conv8, idx + 1, "cycle_ABx3", prev, rem_t, rem_tok))

        kind_counts = Counter(t[2] for t in triggers)
        tot_rem_tok = sum(t[5] for t in triggers)
        print(
            f"\n  Threshold N={threshold}: {len(triggers)} triggers across "
            f"{len({t[0] for t in triggers})} sessions | kinds={dict(kind_counts)} | "
            f"downstream_ctx_tok={tot_rem_tok:,}"
        )
        for conv8, trn, kind, prev, rem_t, rem_tok in triggers[:20]:
            print(f"    [{conv8}] T{trn:03d} {kind:<10} rem_turns={rem_t:3d} rem_tok={rem_tok:9,d} | {prev}")
        if len(triggers) > 20:
            print(f"    ... (+{len(triggers) - 20} more)")
    return 0


def cmd_bust_fixtures(zing_bin: Path, brain_dir: Path, days: int) -> int:
    def row(step, typ, model, inp, ca, ts):
        return json.dumps(
            {
                "step_index": step,
                "type": typ,
                "status": "DONE",
                "model": model,
                "created_at": ts,
                "input_tokens": inp,
                "cache_read_tokens": ca,
                "output_tokens": 100,
                "tool_calls": [],
            }
        )

    cases = [
        (
            "model_switch",
            [
                row(1, "PLANNER_RESPONSE", "model-a", 20000, 0, "2026-12-27T10:00:00Z"),
                row(2, "PLANNER_RESPONSE", "model-b", 22000, 0, "2026-12-27T10:00:10Z"),
            ],
            "model_switch=1",
        ),
        (
            "ctx_drop",
            [
                row(1, "PLANNER_RESPONSE", "model-a", 10000, 90000, "2026-12-27T10:00:00Z"),
                row(2, "PLANNER_RESPONSE", "model-a", 45000, 0, "2026-12-27T10:00:20Z"),
            ],
            "ctx_drop=1",
        ),
        (
            "idle_gap",
            [
                row(1, "PLANNER_RESPONSE", "model-a", 20000, 10000, "2026-12-27T10:00:00Z"),
                row(2, "PLANNER_RESPONSE", "model-a", 32000, 0, "2026-12-27T10:12:00Z"),
            ],
            "idle_gap=1",
        ),
        (
            "prefix_shift",
            [
                row(1, "PLANNER_RESPONSE", "model-a", 20000, 10000, "2026-12-27T10:00:00Z"),
                row(2, "PLANNER_RESPONSE", "model-a", 32000, 0, "2026-12-27T10:00:25Z"),
            ],
            "prefix_shift=1",
        ),
        (
            "no_bust",
            [
                row(1, "PLANNER_RESPONSE", "model-a", 20000, 0, "2026-12-27T10:00:00Z"),
                row(2, "PLANNER_RESPONSE", "model-a", 2000, 20000, "2026-12-27T10:00:05Z"),
            ],
            "Cache busts: 0 events",
        ),
        (
            "large_read_full_cache_hit",
            [
                row(1, "PLANNER_RESPONSE", "model-a", 30000, 0, "2026-12-27T10:00:00Z"),
                row(2, "PLANNER_RESPONSE", "model-a", 16000, 30000, "2026-12-27T10:00:10Z"),
            ],
            "Cache busts: 0 events",
        ),
    ]

    passed = 0
    with tempfile.TemporaryDirectory(prefix="zing-bust-fix-") as td:
        for name, lines, expect in cases:
            fp = Path(td) / f"{name}.jsonl"
            fp.write_text("\n".join(lines) + "\n")
            p = subprocess.run([str(zing_bin), "trace-digest", str(fp)], text=True, capture_output=True)
            ok = p.returncode == 0 and expect in p.stdout
            if ok:
                passed += 1
            print(f"  [{'PASS' if ok else 'FAIL'}] {name}: expect {expect!r}")
            if not ok:
                print("    stdout:", p.stdout.strip())

    # 3-run wall & peak RSS check on --fleet
    times_ms = []
    rss_kb = []
    fleet_out = ""
    for _ in range(3):
        t0 = time.perf_counter()
        p = subprocess.run(
            ["/usr/bin/time", "-f", "%M", str(zing_bin), "trace-digest", "--fleet", "--days", str(days), "--brain-dir", str(brain_dir)],
            text=True,
            capture_output=True,
        )
        times_ms.append((time.perf_counter() - t0) * 1000.0)
        fleet_out = p.stdout
        nums = [int(ln.strip()) for ln in p.stderr.splitlines() if ln.strip().isdigit()]
        if nums:
            rss_kb.append(nums[-1])

    print(f"\n[bust-fixtures] {passed}/{len(cases)} passed")
    print(
        f"[fleet perf ({days}d)] median={statistics.median(times_ms):.1f}ms | "
        f"median_rss={(statistics.median(rss_kb)/1024.0 if rss_kb else 0):.2f} MiB"
    )
    print(fleet_out.strip())
    return 0 if passed == len(cases) else 1


def main() -> int:
    ap = argparse.ArgumentParser(description="Tier-1 zero-token replay evals for zing.")
    ap.add_argument("--brain-dir", type=Path, default=DEFAULT_BRAIN)
    ap.add_argument("--zing-bin", type=Path, default=ZING_BIN)
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_fail = sub.add_parser("fail-corpus")
    p_fail.add_argument("--days", type=int, default=30)
    p_fail.add_argument("--max-bytes", type=int, default=4096)

    p_loop = sub.add_parser("loop-replay")
    p_loop.add_argument("--days", type=int, default=30)

    p_bust = sub.add_parser("bust-fixtures")
    p_bust.add_argument("--days", type=int, default=7)

    args = ap.parse_args()
    if args.cmd == "fail-corpus":
        return cmd_fail_corpus(args.brain_dir, args.days, args.max_bytes)
    if args.cmd == "loop-replay":
        return cmd_loop_replay(args.brain_dir, args.days)
    if args.cmd == "bust-fixtures":
        return cmd_bust_fixtures(args.zing_bin, args.brain_dir, args.days)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
