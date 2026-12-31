# Antigravity Hooks and Statusline

Use `zing hook`, `zing snap`, and `zing statusline` to wire low-overhead Antigravity CLI lifecycle hooks, workspace snapshots, and a compact terminal status line. Every hook fails open (`{}` or `{"decision":"allow"}`) with exit code `0`, and `zing statusline` always exits `0` so the CLI's 30-failure circuit breaker never disables your bar.

## Minimal Working Setup

Run these commands directly to test each subcommand from a shell:

```sh
zing snap
zing snap --ai --top 10
echo '{"workspacePaths":["/path/to/repo"]}' | zing hook session-start
echo '{"cwd":"/path/to/repo","model":{"id":"gemini-4-neon","display_name":"Gemini 4 Neon","quota_bucket":"neon-weekly"},"context_window":{"used_percentage":42,"current_usage":{"input_tokens":120000,"cache_read_input_tokens":35000}},"quota":{"neon-weekly":{"remaining_fraction":0.64,"reset_in_seconds":7200}}}' | zing statusline --no-color
```

Wire the hooks in `~/.gemini/config/hooks.json` (or workspace `.agents/hooks.json`):

```json
{
  "zing-hooks": {
    "SessionStart": [{ "command": "zing hook session-start" }],
    "PreInvocation": [{ "command": "zing hook pre-invocation" }],
    "PreToolUse": [
      {
        "matcher": "read_file|run_command",
        "hooks": [{ "type": "command", "command": "zing hook pre-tool-use" }]
      }
    ],
    "PostToolUse": [
      {
        "matcher": "edit_file|write_file",
        "hooks": [{ "type": "command", "command": "zing hook post-tool-use" }]
      }
    ],
    "Stop": [{ "command": "zing hook stop" }]
  }
}
```

Enable the status line and plain terminal title in `~/.gemini/antigravity-cli/settings.json`:

```json
{
  "statusLine": { "type": "command", "command": "zing statusline" },
  "title": { "type": "command", "command": "zing statusline --title" }
}
```

Notice the key name is `title`, not `terminalTitle`. Antigravity CLI quarantines `settings.json` on unrecognized keys.

## `zing hook`

`zing hook` requires the Cargo `core` feature (enabled by default). It reads one camelCase protojson event payload from `stdin` and prints one JSON object to `stdout`.

### Synopsis

```sh
zing hook <session-start|pre-invocation|pre-tool-use|post-tool-use|stop>
```

### Lifecycle Events and JSON Contracts

| Event | Trigger Scope | Output When Quiet | Output When Active |
| :--- | :--- | :--- | :--- |
| `session-start` | First turn in workspace | `{}` (clean or non-git) | `{"injectSteps":[{"systemMessage":{"systemMessage":"[zing snap] ..."}}]}` |
| `pre-invocation` | `invocationNum == 0`, or every 8th mid-turn call | `{}` | `injectSteps` with `metadata.user_markdown` (plus `systemMessage` at bucket 2) |
| `pre-tool-use` | `run_command` and `read_file` | `{"decision":"allow"}` | `{"decision":"allow","overwrite":{"CommandLine":"rtk ..."}}` or `{"decision":"deny","reason":"..."}` |
| `post-tool-use` | Successful `edit_file` / `write_file` | `{}` | `{}` (appends path to per-conversation ledger) |
| `stop` | Normal idle completion | `{}` | `{"decision":"continue","reason":"Uncommitted changes remain..."}` |

Unknown subcommands print `{}` and exit `0`. Passing `ZING_HOOK_DISABLE=1` short-circuits all events immediately (`{"decision":"allow"}` for `pre-tool-use`, `{}` for all other events).

### `pre-invocation` Context Gauge and Background Notices

To keep mid-turn tool loops cheap, `pre-invocation` returns `{}` unless `invocationNum` is absent/`0` or a multiple of `8` (`MID_TURN_GAUGE_STRIDE`). At turn start (`invocationNum == 0`), it also checks cached update notices and missed-tool hints (`>=3` uses of a legacy command whose companion binary is missing) and spawns a detached `zing update --bg-check` at most once every 24 hours.

Context size is read by reverse-seeking the last `16 KB` of `transcriptPath` and summing `input_tokens + cache_read_tokens` from the newest `PLANNER_RESPONSE` line. Only the JSON `"model"` field is inspected for `orchestrator` or `flash-worker`, so prose mentioning "orchestrator" does not trigger the lower threshold.

| Threshold | Env Override | Default | Behavior |
| :--- | :--- | :--- | :--- |
| Bucket 1 (soft) | `ZING_CTX_WARN_1` | `120000` | Emits `metadata.user_markdown` only (0 model tokens). Suppressed when a live `statusLine` or `usageIndicators: ["context"]` is configured in `settings.json`, or when `ZING_CTX_QUIET_WARN1=1`. |
| Bucket 2 (standard) | `ZING_CTX_WARN_2` | `200000` | Always emits both `user_markdown` and a once-per-crossing `systemMessage` asking the model to advise `/compact`. |
| Bucket 2 (Orchestrator) | `ZING_ORCH_CTX_WARN` | `150000` | Triggers bucket 2 earlier for `orchestrator` and `flash-worker` models because dual-cache TTL busts spike above 150k. |
| Hysteresis reset | Constant (`CTX_RESET_BELOW`) | `80000` | Dropping below 80k (for example after `/compact`) resets saved bucket state to `0`. |

State is stored under `<artifactDirectoryPath>/scratch/.zing_ctx_state` (or `<temp_dir>/.zing_ctx_state_<conv8>` when `artifactDirectoryPath` is absent).

### `pre-tool-use` Read Guard

Bounded reads specifying `StartLine` or `EndLine` always pass immediately. Exempt files always pass: `SKILL.md`, `AGENTS.md`, `GEMINI.md`, `.env*`, and any file whose extension is not in the guarded code list (`.rs`, `.php`, `.phtml`, `.c`, `.h`, `.cc`, `.cpp`, `.hpp`, `.go`, `.js`, `.ts`, `.jsx`, `.tsx`, `.py`, `.kt`, `.java`, `.css`, `.scss`).

| Guard | Threshold | Window / Floor | On Trigger |
| :--- | :--- | :--- | :--- |
| Single code file | `>24 KB` (`24 * 1024`) | Per path, once per conversation | Denies once with a compact symbol map hint (capped at `1800` bytes). Re-running the same path forces a full read. |
| Step output log | `>20 KB` (`20 * 1024`) | Paths matching `/.system_generated/steps/.../output.txt` | Denies once and suggests `rg` or bounded tail reads. Retry is allowed. |
| Parallel read burst | `>96 KB` (`ZING_READ_BURST_BYTES`) | `15s` rolling window, `>=12 KB` per-file floor | Denies once with symbol map hint when cumulative unbounded code reads cross the cap. Files `<12 KB` are never burst-denied. Set `ZING_READ_BURST_BYTES=0` to disable. |

Warned paths are recorded in `.zing_read_warned` and burst entries in `.zing_read_burst` using `O_APPEND` (pruned once `.zing_read_burst` exceeds 48 lines). Set `ZING_HOOK_RAW=1` to bypass both the read guard and `rtk` rewriting without disabling other hooks.

### `pre-tool-use` Pure-Rust `rtk` Rewrite Rules

When `rtk` is installed at `/usr/local/bin/rtk` or on `PATH`, `pre-tool-use` passively tracks missed companion tools and rewrites noisy `run_command` segments via `overwrite.CommandLine`. It fails open (`allow`, unmodified) on any command containing `|`, `>`, `<`, `||`, `;`, `$(`, `` ` ``, `<<`, or `\r`.

- Single-line `&&` chains: supports 1 to 6 unquoted segments (unbalanced quotes fail open) and tracks `cd <dir>` state across segments.
- Multiline blocks: supports up to 12 non-empty lines. Passes `#` comments, `set ...`, and `export ...` lines through untouched, and fails open on trailing `\` continuations, `{`, `}`, or shell control-flow keywords (`if`, `then`, `elif`, `else`, `fi`, `for`, `while`, `until`, `do`, `done`, `case`, `esac`, `function`).
- Skipped prefixes: commands starting with `rtk `, `zing `, `sudo `, `ssh `, `rsync `, `scp `, `bash `, or `sh ` are never rewritten.

| Command | Rewritten When | Skipped When |
| :--- | :--- | :--- |
| `cargo test\|check\|clippy\|build` | Default | `--message-format`, `-q`, or `--quiet` is present |
| `git diff\|log` | Default | `--name-only`, `--name-status`, `--stat`, `--shortstat`, or `-n <= 10` is present |
| `rg ...` | Multi-file or directory search | `-c`, `--count`, `-l`, `--files-with-matches`, `--files`, `-m`, `-A`, `-B`, `-C` (and long forms), or a single explicit target file |
| `ls ...` | Long listing (`-l`, `-la`, `-lh`, etc.) on a directory with `>25` entries | Non-long listing or directory with `<=25` entries |
| Other verbose CLIs | `./gradlew `, `gradlew `, `docker logs`, `bun test`, `pytest`, `phpstan `, `phpunit `, `ruff check`, `gh pr\|run\|issue` | Never skipped unless blocked by a shell safety rule above |

Note: `src/hook.rs` header comments mention a `>48 KB` burst guard, but the compiled constant `DEFAULT_UNBOUNDED_BURST_BYTES` is `96 * 1024` (96 KB).

### `post-tool-use` and `stop` Concurrency-Safe Commit Guard

To avoid nagging one agent about another agent's dirty files in a shared repo, `post-tool-use` records only successful `edit_file` and `write_file` paths (skipping failed calls, `.git/` paths, and writes inside `artifactDirectoryPath`) into `<artifactDirectoryPath>/scratch/.zing_touched_files` using `O_APPEND`.

`stop` runs only when `terminationReason` is empty or `"NO_TOOL_CALL"`, `continuationActive` is not `true`, and `fullyIdle` is not `false`. It groups recorded paths by their owning git root (supporting multi-repo turns and `.git` worktree files), runs read-only `git status --porcelain=v1 -uall -z -- <paths>` with `GIT_OPTIONAL_LOCKS=0` to avoid `.git/index.lock` contention, deletes the ledger so future Q&A turns do not re-nag, and emits `{"decision":"continue","reason":"..."}` listing up to 12 dirty files per repo if any remain uncommitted.

Disable both hooks by setting `ZING_COMMIT_GUARD` to `0`, `false`, `off`, or `no`.

### Environment Variables (`zing hook`)

| Variable | Default | Effect |
| :--- | :--- | :--- |
| `ZING_HOOK_DISABLE` | unset | Set to `1` to bypass all hooks (and silence hook update/tool hints). |
| `ZING_HOOK_RAW` | unset | Set to `1` to bypass `pre-tool-use` read guard and `rtk` rewrites. |
| `ZING_CTX_WARN_1` | `120000` | Soft bucket-1 context warning token threshold. |
| `ZING_CTX_WARN_2` | `200000` | Hard bucket-2 context warning token threshold (non-Orchestrator). |
| `ZING_ORCH_CTX_WARN` | `150000` | Hard bucket-2 context warning threshold for Orchestrator / `flash-worker` models. |
| `ZING_CTX_QUIET_WARN1` | auto | `1`/`true` suppresses bucket-1 notice; `0`/`false` forces it even with a live status line. |
| `ZING_READ_BURST_BYTES` | `98304` | Rolling 15s unbounded code-read cap in bytes (`0` disables burst guard). |
| `ZING_COMMIT_GUARD` | enabled | `0`, `false`, `off`, or `no` disables `post-tool-use` ledger and `stop` guard. |

## `zing snap` (alias: `snapshot`)

`zing snap` prints a compact workspace and git state summary using one `git status --porcelain=v2 --branch` call (plus `git log -n 3 --oneline` in parallel for full snapshots). Requires Cargo feature `core`.

### Synopsis

```sh
zing snap [--hook] [--full] [--max-bytes <N>] [--ai] [--top <N>] [dir]
```

### Common Examples

Print a full snapshot of the current directory:
```sh
zing snap
```

Emit compact TSV output with dirty paths capped at 15 rows:
```sh
zing snap --ai --top 15 /path/to/repo
```

Run in `SessionStart` hook micro-pulse mode (reads `workspacePaths[0]` from stdin if no `dir` is given):
```sh
echo '{"workspacePaths":["/path/to/repo"]}' | zing snap --hook
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--hook` | `false` | Wraps output in `injectSteps` JSON. Emits `{}` (0 tokens) on clean or non-git dirs unless `--full` is set. |
| `--full` | `false` | With `--hook`, sends the full multi-line snapshot (git, recent 3 commits, dirs, manifests) instead of the 1-line micro-pulse. |
| `--max-bytes <N>` | `1400` | Byte cap for text snapshots (minimum floor `256`). Truncates at a UTF-8 boundary with `... [capped]`. |
| `--ai` | `false` | Emits `@zing cmd=snap` TSV header and optional `#dirty[shown/total]` section. Ignored when `--hook` is set. |
| `--top <N>` | `25` | Caps `#dirty` rows in `--ai` mode (`0` returns all). |
| `[dir]` | cwd (or stdin) | Target directory. In `--hook` mode without `[dir]`, extracts `workspacePaths[0]` from stdin JSON. |

In micro-pulse mode, dirty trees emit `[zing snap] <branch> | <N> dirty: <top1>:<c1>, ...` (up to 4 top-level path groups plus `+<more>`). Full snapshots show up to 6 path groups, 3 recent commits (each trimmed to 78 chars), up to 14 top-level dirs (skipping dotfiles, `node_modules`, `target`, `vendor`, `tmp`), and detected manifests (`package.json`, `Cargo.toml`, `composer.json`, `build.gradle.kts`).

Passing `--hook` inside `zing batch` fails with exit code `2`. Note that non-`--ai` unknown flags starting with `-` are treated as a directory path by the parser; use `--ai` for strict flag errors.

## `zing statusline` (alias: `status-line`)

`zing statusline` reads the Antigravity CLI `statusLine` or `title` JSON payload (`1.6.5+`, including `model.quota_bucket`) from `stdin` and prints one formatted line. Compiled only when both Cargo features `core` and `audit` are enabled.

### Synopsis

```sh
zing statusline [--stack | --title] [--no-color] [--no-git]
```

### Common Examples

Render the default single-line status bar with ANSI color:
```sh
cat status.json | zing statusline
```

Stack below Antigravity's built-in model/quota row (omits model dot, model name, and quota bar):
```sh
cat status.json | zing statusline --stack
```

Emit a plain, ANSI-free terminal tab title without spawning `git`:
```sh
cat status.json | zing statusline --title --no-git
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--stack` | `false` | Omits model indicator and quota percentage/bar so they are not duplicated under the built-in row. |
| `--title` | `false` | Outputs plain terminal title (`repo [branch *N]`, short model name, `ctx P%`, `Q%`) separated by Unicode middot (`U+00B7`). Implies `--no-color`. |
| `--no-color`, `--plain` | follows `NO_COLOR` | Disables ANSI escape sequences. Automatically disabled when `NO_COLOR` is set in the environment. |
| `--no-git` | `false` | Skips the `git status --porcelain=v2 --branch` probe. |

### Behavior and Thresholds

- Quota bucket resolution: matches `model.quota_bucket` directly inside the `quota` map; if missing, falls back to the first bucket where `disabled` is not `true`. Renders an 8-level block bar (`▁` to `█`), percentage, and reset duration (`s`, `m`, `h`, `d`). Colored red `<20%`, amber `<50%`, green `>=50%`.
- Context window: prefers `context_window.current_usage` (`input_tokens + cache_read_input_tokens + cache_creation_input_tokens`) over `total_input_tokens`. Flags amber at `>=120k` or `>=60%`, red with `/compact` at `>=200k`, `>=80%`, or `exceeds_200k_tokens: true`, and red with `/compact!` at `>=150k` when the model ID or display name contains `orchestrator`.
- Narrow terminals (`terminal_width < 92`): strips the `"Gemini "` prefix from model names, drops the `(<N>k)` token count beside percentage, and hides `cost.total_usd`.
- Agent state dot: `⚡` for `working`/`tool_use`, `✖` for `error`, `◔` for `reviewing`, `●` otherwise.
- Extra badges: renders `cycle_mode`, `sandbox`, `agents:<N>` (running subagents), `bg:<N>` (`task_count`), `queued:<N>` (`pending_input_count`), and `$<usd>` when `>0`.
- Error handling: invalid, empty, or unreadable stdin prints nothing and exits `0`. Unknown flags are ignored silently.

## See Also

- [[Home]]
- [[Configuration-and-AI-Output]]
- [[Plugins-Env-Audit-and-Skills]]
- [[Trace-Digest-and-Token-Profiling]]
- [[Troubleshooting-and-FAQ]]
