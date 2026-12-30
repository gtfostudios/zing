# Command Reference

All 24 `zing` subcommands, their key flags, and practical examples.

Most inspection, query, and audit subcommands (`map`, `impact`, `check`, `verify`, `kb`, `libs`, `code-audit`, `skill-audit`, `sql-lint`, `sec-audit`, `plugins`, `env-audit`, `flutter-audit`, `snap`, and `tools`) also accept `--ai` and `--top <N>` (`0` = all) for compact `@zing` + `#section[shown/total]` TSV output with zero ANSI chrome.

## Core Navigation and Token-Saving Commands

### `zing map`
Prints a compact symbol outline (line numbers, structs, enums, classes, functions, methods) for files over 500 lines so agents read only the lines they need. Pass `--slice` to extract matched symbol bodies directly in the same turn (default `--max-bytes 4096`).

```bash
zing map src/skill_audit.rs
zing map --grep "parse" src/skill_audit.rs
zing map --grep "parse|audit" --slice --max-bytes 4096 src/skill_audit.rs
```

### `zing slice`
Extracts the exact brace/indent-balanced line-numbered body of one or more symbols without dumping the whole file.

```bash
zing slice src/skill_audit.rs audit_skill_file
zing slice -C 2 src/hook.rs:maybe_rewrite_rtk src/verify.rs:build_commands
```

### `zing impact`
Finds every definition, route, schema/migration, caller, test, and doc referencing a symbol in one call. Pass `-C <N>` for verbatim surrounding lines or `--slice` to pull deduplicated enclosing symbol bodies (falling back to tight hit windows on functions over 60 lines).

```bash
zing impact discover_inventory .
zing impact discover_inventory --slice .
zing impact UserService . --also ../sibling-repo
```

### `zing batch`
Runs multiple read-only `zing` queries (`map`, `slice`, `impact`, `diff-context`, `snap`) concurrently in-process from positional arguments, `--file`, or newline-delimited stdin, folding all output under a single fair-share `--max-bytes` ceiling (default `8192`). Small items keep 100% of their output while oversized items split the remaining budget at line boundaries. Rejects write/shell commands with zero script VM.

```bash
zing batch "map --grep parse --slice src/hook.rs" "impact discover_inventory --slice ."
zing batch --max-bytes 6144 <<'EOF'
map --grep "run_captured" --slice src/map.rs
diff-context --staged
EOF
```

### `zing check`
Runs two or more shell commands in parallel. Emits a single `PASS` line when green; strips ANSI escape codes, progress bars, and duplicate lines when red.

```bash
zing check "cargo clippy --all-targets -- -D warnings" "cargo test" "zing code-audit --diff ."
```

### `zing verify`
Auto-detects changed files, runs mapped `.zing.toml` (or built-in) checks in parallel, and emits a folded scorecard. Auto-runs `zing libs check` when `Cargo.toml` changes and `libs.toml` exists.

```bash
zing verify --diff .
zing verify --all .
```

### `zing wait`
Exponential-backoff TCP/HTTP readiness poller that replaces brittle `sleep` loops.

```bash
zing wait --tcp 127.0.0.1:8080 --timeout 30
zing wait --http http://127.0.0.1:8080/health --expect 2xx
```

### `zing offload`
Config-driven remote build offloader (`offload.toml` / `.zing.toml`) with secret/cache excludes and automatic local fallback.

```bash
zing offload --dry-run .
zing offload --cmd "cargo test --workspace" --pull target/release/app .
```

### `zing kb`
Token-lean Markdown knowledge-base index with pluggable `backend_cmd` delegation (`ZING_KB_SOURCES`, `ZING_KB_INDEX`), built-in identifier-aware BM25 fallback, freshness TTLs, and zero-LLM-token transcript harvesting (folds subagents and `/swarm` workers, filters cards carrying `source_conv`).

```bash
zing kb search "http framing"
zing kb get protocols/http-notes --section "Landmines"
zing kb harvest --days 7 --limit 20
zing kb --builtin status
```

### `zing libs`
Local public/private library registry (`libs.toml`), capability search, and anti-leak dependency checker (`--public` or `.zing.toml` `public = true`).

```bash
zing libs list --tier public
zing libs search zstd
zing libs check --public .
```

### `zing diff-context`
Prints `git diff` hunks annotated with exact `Lstart-Lend` line numbers and the enclosing function or class signature.

```bash
zing diff-context
zing diff-context --staged
```

### `zing snap`
Prints a compact git status, branch, recent commits, and workspace summary. Pass `--hook` to output Antigravity `SessionStart` JSON.

```bash
zing snap
zing snap --hook
```

### `zing trace-digest`
Reads Antigravity `transcript.jsonl` logs and breaks down which tool calls burned the most tokens, caused cache busts (with reason attribution), or returned errors.

```bash
zing trace-digest /path/to/transcript.jsonl
zing trace-digest --fleet --days 1 --top 15
```

### `zing hook`, `zing tools`, and `zing update`
- `zing hook <session-start|pre-invocation|pre-tool-use|post-tool-use|stop>`: sub-2ms lifecycle hooks (dirty micro-pulse, mid-turn context gauge with once-per-crossing `bucket 2` model nudge, quote-aware `rtk` rewrite skipping `rg` `-A`/`-B`/`-C` context calls, single-shot `>24 KB` code / `>20 KB` step-log / `>36 KB` 15s burst unbounded read guard, and concurrency-safe `post-tool-use` + `stop` uncommitted-edit guard scoped to the current conversation's edited files).
- `zing tools [--check]`: lists built-in companion CLIs plus user `tools.toml` entries and optionally checks GitHub release tags.
- `zing update [--check | --apply]`: checks cached release tags and applies SHA-256-verified standalone updates without overwriting package-manager installs.

## Antigravity Plugin and Skill Commands

### `zing plugins`
Scans all 5 Antigravity customization layers (workspace `.agents/`, global `~/.gemini/config/`, installed marketplace plugins, built-ins, and MCP configs) and flags duplicate skill names or stacked `SessionStart` hooks.

```bash
zing plugins
```

### `zing env-audit`
Runs a 5-layer workspace audit in one shot: detected languages, installed companion CLIs (with copy-paste `apt`/`dnf`/`pacman`/`brew`/`winget`/`cargo` install commands for missing ones), build caches, active plugins, and recommended skills.

```bash
zing env-audit .
```

### `zing skill-audit`
Audits `SKILL.md` files for Tier-1/Tier-2 token budgets, broken local links, filler prose (`--telegraphic`), plugin collisions (`--doctor`), lossless compression checks (`--diff`), and private-info leak detection (`--public`).

```bash
zing skill-audit --strict --telegraphic skills/
zing skill-audit --strict --telegraphic --public skills/
zing skill-audit --doctor
zing skill-audit --diff /tmp/before.md path/to/SKILL.md
```

## Static Auditors and Stack Helpers

### `zing code-audit`
Deterministic anti-pattern and best-practice scanner across 15 languages and frameworks, with `--diff` mode for changed-hunk gates.

```bash
zing code-audit --diff .
zing code-audit .
```

### `zing sql-lint`
Lints SQL files and database migrations for `snake_case` naming, InnoDB/`utf8mb4`, SQLite `WAL`/`STRICT`, `DECIMAL` money columns (flagging `FLOAT`/`DOUBLE`), and ESR index conventions.

```bash
zing sql-lint migrations/001_init.sql
```

### `zing sec-audit`
Runs installed zero-sudo security scanners (`gitleaks`, `osv-scanner`, `cargo-audit`, `cargo-deny`) plus optional custom `.zing.toml` probes in parallel.

```bash
zing sec-audit --diff
zing sec-audit
```

### `zing php`
Pure-Rust PHP OOP symbol indexer and helper search (`docs/php-registry.json`) with zero PHP runtime required.

```bash
zing php index .
zing php search AuthController
```

### `zing flutter-audit`
Static Flutter and Dart UI/layout auditor supporting custom `--rules` files.

```bash
zing flutter-audit .
zing flutter-audit --rules .zing-flutter-rules.toml .
```
