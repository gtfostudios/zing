# Command Reference

All 14 `zing` subcommands, their key flags, and practical examples.

## Core Navigation and Token-Saving Commands

### `zing map`
Prints a compact symbol outline (line numbers, structs, enums, classes, functions, methods) for files over 500 lines so agents read only the lines they need.

```bash
zing map src/skill_audit.rs
zing map --grep "parse" src/skill_audit.rs
zing map --max-bytes 4096 src/code_audit.rs
```

### `zing impact`
Finds every definition, route, schema/migration, caller, test, and doc referencing a symbol in one call.

```bash
zing impact discover_inventory .
zing impact UserService . --also ../sibling-repo
```

### `zing check`
Runs two or more shell commands in parallel. Emits a single `PASS` line when green; strips ANSI escape codes, progress bars, and duplicate lines when red.

```bash
zing check "cargo clippy --all-targets -- -D warnings" "cargo test" "zing code-audit --diff ."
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
Reads Antigravity `transcript.jsonl` logs and breaks down which tool calls burned the most tokens, caused cache busts, or returned errors.

```bash
zing trace-digest /path/to/transcript.jsonl
```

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
