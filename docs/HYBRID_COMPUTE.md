# The Hybrid Compute Manifesto (`zing` + Antigravity)

> **Thesis:** Treat a frontier LLM like the engine of a hybrid vehicle — high power for intent, architecture, trade-offs, and ambiguity, never left idling to do mechanical work that a zero-copy native binary finishes in 2 milliseconds at a fraction of the energy, latency, and token cost.

---

## Why Hybrid Beats Pure-LLM Loops

In a multi-turn coding session, **context bloat is quadratic**: 4 KB of raw compiler logs, unbounded file dumps, or repeated `rg` spam injected at Turn 5 is re-processed on Turns 6, 7, 8 … Turn 120. Even with KV-cache hits, redundant tokens burn real GPU compute, electricity, datacenter cooling water, and wall-clock latency.

Modern agent harnesses already give us a smart transmission:

- **Planner / Executor routing** (e.g., Antigravity **Orchestrator** pairing a reasoning planner with a fast executor, plus explicit `Low`/`Medium`/`High`/`XHigh` effort scaling)
- **Progressive Disclosure** (Tier-1 router descriptions, Tier-2 imperative `SKILL.md` bodies, Tier-3 `references/` and `scripts/`)
- **Context Isolation** (read-only subagents and staged parallel workflows)
- **Lifecycle Hooks** (`SessionStart`, `PreInvocation`, `PreToolUse`)

`zing` adds the **zero-copy electric drivetrain** that works *with* those primitives — never fighting the harness, never blocking normal work, and staying out of the way on tiny jobs.

---

## The 7 Articles of Hybrid Compute

1. **Article I — The Hybrid Split (Intent vs. Mechanics)**
   Use the LLM for *intent, architecture, ambiguity, trade-offs, and synthesis*. Delegate *mapping, slicing, blast-radius search, diffing, linting, building, remote offloading, readiness polling, and log folding* to compiled local native CLIs.

2. **Article II — Sub-10ms Zero-Copy Local Tax**
   Every lifecycle hook or per-turn helper must be a compiled native binary (never Python/Node/Bash loops) using zero-copy byte scanning and reused buffers. Hybrid coding must feel *faster* than brute-force prompting, never slower.

3. **Article III — The 3-Session Promotion Rule**
   Any shell, SSH, `rsync`, or ad-hoc script pipeline authored across 3 or more sessions (automatically surfaced by `zing trace-digest --fleet`) should be promoted into a deterministic, tested native CLI subcommand with dry-run safety.

4. **Article IV — Default Bounded Output (`≤4 KB` Byte Budget)**
   Every agent-facing CLI defaults to ANSI-stripped, deduplicated, structured summaries capped at `≤4 KB`, with `--raw` opt-in when full detail is needed. Never firehose raw build logs or giant dumps into model context.

5. **Article V — Context Compounding & Isolation**
   Every byte added early is re-billed on every turn that follows. Use `zing map` / `zing slice` for unfamiliar large files (`>500` lines), and isolate broad read-only explorations (`≥4` unfamiliar files) inside read-only subagents so raw reads never pollute the main trajectory.

6. **Article VI — KV-Cache Preservation**
   Never inject volatile counters or timestamps into early prompt prefixes. Run startup orientation once (`SessionStart` micro-pulse — `0` tokens when clean), debounce turn notices (`invocationNum == 0`, human-only `metadata.user_markdown` sending **0 model tokens**), and `/compact` or split sessions before crossing 120k–200k tokens.

7. **Article VII — Measured Fuel Economy (Break-Even Discipline)**
   Prose rules decay; LLMs revert to raw shell habits without gentle mechanical defaults and measurement. Enforce high-yield defaults quietly via hooks, honor strict break-even thresholds so tiny jobs pay **zero extra tax**, and track progress with `zing trace-digest --fleet`.

---

## Job-Size Break-Even Matrix

Every tool, hook, and delegation layer carries a fixed overhead cost. Never spin up a heavy mechanism to roll three metres out of a driveway:

| Job Size | Examples | Recommended Hybrid Path | Skip (Net Loss) |
| :--- | :--- | :--- | :--- |
| **Tiny** | Pure Q&A, 1–2 small files (`≤500L`), `<10s` check | `0`-token `SessionStart` (if clean), direct `read_file` / `edit_file`, local check | Subagent spawn, `zing offload`, `rtk` rewrite on tiny outputs (`git status`, `ls`, `php -l`), `zing map` on short files |
| **Medium** | 3–10 files, feature/bugfix, unfamiliar `>500L` files, `≥2` checks | Orchestrator (plan once → fast executor), `zing map`/`slice`, `zing verify --diff`, `rtk` rewrite on verbose diffs/tests | Switching models mid-session (busts KV cache) |
| **Heavy** | Multi-repo refactor, large C/C++/Go/Rust rewrite, release build, long session | `research` subagents / parallel workflows, `zing impact`, `zing offload`, `zing wait`, 0-token `user_markdown` gauge at 120k/200k | Unbounded full-file `read_file` on giant source files, raw `sleep` polling, uncompacted 400k+ contexts |

---

## Working *With* Antigravity (`zing hook`)

Add `zing hook` to `~/.gemini/config/hooks.json` (zero extra plugins or MCP tool bloat):

```json
{
  "zing-hybrid": {
    "enabled": true,
    "SessionStart": [
      { "type": "command", "command": "zing hook session-start", "timeout": 3 }
    ],
    "PreInvocation": [
      { "type": "command", "command": "zing hook pre-invocation", "timeout": 2 }
    ],
    "PreToolUse": [
      {
        "matcher": "run_command|read_file",
        "hooks": [{ "type": "command", "command": "zing hook pre-tool-use", "timeout": 2 }]
      }
    ]
  }
}
```

- **`session-start`**: Emits `{}` (0 tokens) when clean or non-git; emits a ~25-token single-line dirty summary only when uncommitted work exists.
- **`pre-invocation`**: Byte-scans `"invocationNum":0` in `<1ms` (mid-turn tool loops skip immediately with `{}`). When context crosses 120k or 200k tokens, emits `metadata.user_markdown` with an empty `systemMessage` (`""`) — reminding the human to `/compact` while sending **0 bytes to the model**.
- **`pre-tool-use`**:
  - `run_command`: Verbose-only allowlist (`cargo test/check/clippy/build`, unbounded `git diff/log`, unbounded `rg`, `gradlew`, `docker logs`, `bun test`, `pytest`, `phpstan`, `phpunit`, `ruff check`, `gh pr/run/issue`) rewrites cleanly to `rtk <cmd>`. Rejects pipes, redirects, compound chains, SSH, `sudo`, and tiny commands.
  - `read_file`: Allows bounded slice reads, configs, markdown, and files `≤35 KB` untouched. Only trips once on an unbounded read of a `>35 KB` code file — embedding a compact `zing map` in the message and allowing the exact same path on retry so it never traps an agent.
- **Instant kill-switches**: `ZING_HOOK_RAW=1` (disables rewrites/read-guard) or `ZING_HOOK_DISABLE=1` (bypasses all `zing hook` events cleanly for A/B benchmarking).

---

## Constructive Findings for Agent Runtime Teams

Measurements across 50 real multi-turn engineering sessions surfaced three low-risk harness improvements that would amplify hybrid efficiency even further:

1. **Allow `PostToolUse` hooks to inspect/fold stdout directly.** Today `PostToolUse` cannot read original command output (`overwriteResult` blindly replaces it), forcing output compression into `PreToolUse` command rewrites plus a per-rewrite notice header.
2. **Surface lightweight context-health nudges natively.** Over half (`54.6%`) of uncached input tokens in real sessions came from mid-session KV-cache busts on 100k–500k contexts (mostly after `>5m` idle TTL). A built-in UI-only gauge nudging `/compact` before an idle break avoids massive prefills without spending model tokens.
3. **Include `~/.local/bin` in non-interactive `run_command` `$PATH`.** Many modern native accelerators (`rtk`, `fd`, `uv`, `ruff`) install into `~/.local/bin`; omitting it silently forces agents back onto verbose legacy shell defaults.

See [BENCHMARKS.md](../BENCHMARKS.md) for micro-benchmarks and reproducible 4-language (Python, Go, C++, C) headless A/B token & runtime comparisons.
