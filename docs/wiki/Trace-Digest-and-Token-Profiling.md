# Trace Digest and Token Profiling

Use `zing trace-digest` (alias: `tracedigest`) to profile Antigravity `transcript_full.jsonl` or `transcript.jsonl` logs at `0` LLM tokens. It streams 50 MB+ logs line by line using a reusable `Vec<u8>` buffer and raw byte-slice scanning, avoiding JSON AST allocations for large tool payloads. Requires Cargo feature `audit` (enabled by default).

## Synopsis

```sh
zing trace-digest [--list | --fleet [--days <N>] [--json]] [--top <N>] [--brain-dir <dir>] [conv_id_prefix | latest | /path/to/transcript.jsonl]
```

## Common Examples

Profile the most recently modified conversation transcript:
```sh
zing trace-digest latest
```

Profile a specific conversation by ID prefix and show the top 10 largest step payloads:
```sh
zing trace-digest --top 10 a1b2c3d4
```

Profile a transcript file directly from disk:
```sh
zing trace-digest /path/to/transcript.jsonl
```

List the 12 heaviest conversation directories by disk usage:
```sh
zing trace-digest --list
```

Aggregate 7-day fleet telemetry, KV cache-bust causes, `rtk` savings, and 3-Session Rule candidates as JSON:
```sh
zing trace-digest --fleet --days 7 --json
```

## Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--list`, `-l` | `false` | Scans conversation dirs in parallel (up to 8 threads, depth 3) and prints total GB plus heaviest dirs. Default limit is `12` unless `--top` is set. |
| `--fleet` | `false` | Aggregates multi-turn sessions (`planner_calls >= 2`) across recent transcripts in parallel (up to 8 threads). |
| `--days <N>` | `7` | Fleet lookback window in days based on transcript `mtime`. Pass `0` to include all transcripts. |
| `--json` | `false` | Emits single-line JSON in `--fleet` mode. Ignored in single-transcript and `--list` modes. |
| `--top <N>` | `5` (`12` for `--list`) | Clamped to `1..=50`. Controls heaviest steps in single mode, rows in `--list`, and candidates in `--fleet` (`min 5`). |
| `--brain-dir <dir>` | auto | Overrides brain root lookup. Default search order: `~/.gemini/antigravity-cli/brain`, `~/.gemini/antigravity/brain`, `~/.gemini/antigravity-ide/brain`. |
| `[target]` | `latest` | Accepts `latest`, an exact or prefix conversation ID, or a direct file path to a `.jsonl` transcript. |

For each conversation directory, `trace-digest` picks `.system_generated/logs/transcript_full.jsonl` first and falls back to `transcript.jsonl`.

## What It Reports

### Single-Transcript Mode

- Step counts: user turns (`USER_INPUT`), model calls (`PLANNER_RESPONSE`), and tool results (`GENERIC`).
- Token totals: uncached `input_tokens`, `cache_read_tokens`, `output_tokens`, and `peak_turn_context` (`input_tokens + cache_read_tokens`).
- Speed metrics: `llm` latency (`p50`, `p90`, `avg`) measured strictly from a tool-calling `PLANNER_RESPONSE` to its first `GENERIC` result (capped at `180s`, avoiding human idle time on text replies), plus `active` minutes.
- Models and tools: model usage counts and top 8 tools by call count.
- Largest payloads: top `N` tool/step byte sizes paired with tool name and truncated command or path preview.
- Issues: `ERROR` or `CANCELED` tool steps, content matches for `permission denied`, `tool execution was canceled`, `soft-denied`, or `timed out waiting for permission`, and up to 12 `NONZERO_EXIT` entries.

### Fleet Mode (`--fleet`)

Adds cross-session aggregates across all multi-turn transcripts in the window:

- Context distribution: `turn1` (`p50`, `p90`) and `peak` (`p25`, `p50`, `p75`, `p90`, `max`).
- Cycle latency: `cycle` (`p50`, `avg`) between consecutive `PLANNER_RESPONSE` timestamps `<=180s`, plus total `active` hours.
- Hybrid adoption: fraction of `run_command` calls referencing `zing` or `rtk` (note: internal matching also checks two hardcoded companion prefixes in source), duplicate exact reads (`path:StartLine:EndLine`), and `edit_file` error rate.
- `rtk` savings: invokes `rtk gain --daily --format json` and sums daily stats on or after the cutoff UTC date. Set `ZING_NO_RTK_STATS=1` to skip shelling out to `rtk`.
- Zing ROI counters: bounded vs total `read_file` calls, `read_guard` denials (`code`, `burst`, `steplog`), `stop_guard` nudges, bucket-2 context guard nudges (`ctx_b2`), `rtk` hook rewrites, and `--ai` adoption across genuine `zing <subcmd>` calls.
- 3-Session Rule candidates: command families appearing in `>=3` distinct sessions (excluding already-wrapped or built-in commands like `zing`, `rtk`, `rg`, `fd`, `git`, `echo`, `cd`, `export`, `set`).

Note: `zing trace-digest` does not currently implement an `--ai` flag; use `--fleet --json` for machine-readable output.

## KV Cache-Bust Detection and Reasons

A `PLANNER_RESPONSE` after turn 1 counts as a cache-bust event when all three hold:

- `prev_ctx > 15_000` (previous turn had enough context to cache)
- `input_tokens > 10_000` (meaningful uncached prompt cost)
- `cache_read_tokens < 0.8 * prev_ctx` (less than 80% of prior context came from cache)

Each bust event is classified in strict priority order:

| Reason | Condition | Meaning |
| :--- | :--- | :--- |
| `model_switch` | `curr_model != prev_model` (both non-empty) | Switching models invalidates the KV prefix cache. |
| `ctx_drop` | `turn_ctx < 0.7 * prev_ctx` | Compaction (for example `/compact`) or history truncation shrank context. |
| `idle_gap` | `>=300` seconds between `curr_ts` and `prev_ts` | Five-minute or longer idle gap caused cache TTL expiry. |
| `prefix_shift` | Valid timestamps, `<300s` gap | Same model and similar context size, yet cache missed (tool/system/rule prefix changed). |
| `unknown` | Missing `created_at`/`timestamp` | Cannot distinguish idle expiry from prefix mutation. |

Both event counts and summed uncached `input_tokens` are reported per reason in text and `--fleet --json` output.

## Exit Codes and Edge Cases

- Exit codes: `0` success (including 0 matching transcripts in `--fleet`), `1` missing brain dir, no matching conversation ID, or unreadable transcript file, `2` unknown flag or invalid `--top`/`--days`/`--brain-dir` argument.
- Parallel tool calls: only the first `GENERIC` result after a tool-calling `PLANNER_RESPONSE` records an `llm` latency sample so parallel batches do not inflate tail latency.
- Timestamp parsing: uses a zero-dependency UTC ISO-8601 parser (`YYYY-MM-DDTHH:MM:SS...`). Timezone offsets other than `Z` are ignored when computing seconds.
- Single-turn sessions: `--fleet` skips transcripts with fewer than `2` `PLANNER_RESPONSE` steps.

## See Also

- [[Home]]
- [[Antigravity-Hooks-and-Statusline]]
- [[Plugins-Env-Audit-and-Skills]]
- [[Configuration-and-AI-Output]]
- [[Troubleshooting-and-FAQ]]
