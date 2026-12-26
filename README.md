# zing

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-zero%20dependencies-orange.svg)](#building-from-source)
[![Version](https://img.shields.io/badge/version-0.1.0-brightgreen.svg)](CHANGELOG.md)

A fast, lightweight accelerator built to work alongside Antigravity — adding the local code-intelligence, parallel check folding, and static-audit shortcuts that cut wasted time and token spend before prompts ever hit the LLM.

One standalone Rust binary (~1.1 MB, zero external crates), 20 audited agent skills, and native Antigravity plugin awareness.

## Why zing?

When you're coding or refactoring a real codebase, AI agents burn huge amounts of time and tokens on mechanical work:

- **Reading whole files to find one function.** Opening a 2,700-line file dumps ~23,600 tokens into chat. Because every follow-up turn re-sends the conversation, one careless file read early in a 30-turn session quietly costs 500,000+ wasted tokens, slows down every reply, and forces compaction way too early.
- **Multi-turn grep hunts.** Before changing a function, route, or database column, the agent burns turn after turn searching for what might break — and still misses tests, docs, or sibling repos.
- **Noisy test and build logs.** Raw linter and test output floods chat with color codes, progress spinners, and hundreds of passing lines instead of just the few lines that failed.
- **Paying LLM tokens for basic checks.** Catching leaked secrets, bad SQL columns, common code mistakes, or bloated skills shouldn't cost tokens at all.
- **Plugin and skill clashes.** If you already use Antigravity plugins, adding more skills can silently duplicate tools or stack duplicate startup hooks.

zing solves all of this locally in milliseconds for $0.

> **How zing pairs with Antigravity:** Antigravity already handles live context compaction (`/compact`, `/context`, `/btw`), progressive skill loading, and single-plugin manifest checks (`agy plugin validate`). zing fills the missing local layer before tokens ever hit the model — symbol outlines, cross-repo blast radius, parallel error-folded checks, static audits, post-session transcript profiling, and cross-layer plugin conflict detection.

## Commands

| Command | What it does | Measured speed / savings |
| :--- | :--- | :--- |
| `zing map <file>` | Prints a table of contents (line numbers + functions/classes) so your agent reads only the lines it needs. | 7 ms · 2,761 lines → 76 lines (95.7% fewer tokens) |
| `zing impact <name>` | Shows everything a change could touch in 1 call: definitions, schemas, callers, tests, and docs (supports `--also <repo>`). | 15 ms · replaces 4–6 search turns |
| `zing check "cmd1" "cmd2"` | Runs tests and linters in parallel. Quiet 1-line `PASS` when green; strips color/spinner noise and deduplicates errors when red. | 2–4× faster · ~90% smaller output |
| `zing diff-context` | Prints `git diff` hunks with exact line numbers and the enclosing function name. | Stops agents miscounting lines or re-reading files |
| `zing code-audit --diff` | Scans changed code (or a whole repo) for common bugs and anti-patterns across 15 languages/stacks. | 12 ms · zero tokens |
| `zing sql-lint <file>` | Checks SQL and migrations for naming issues, legacy engines, or float/double money columns. | Instant catch before running migrations |
| `zing sec-audit --diff` | Runs secret scans (`gitleaks`), CVE checks (`osv-scanner`, `cargo-audit`/`deny`), and optional project probes in parallel. | Zero-sudo, parallel |
| `zing plugins` | Lists every Antigravity plugin, skill, hook, and MCP server across all 5 discovery layers and flags duplicates or hook conflicts. | Prevents clashing setups |
| `zing env-audit` | Scans a repo in 1 shot: languages, installed fast CLIs (with copy-paste `apt`/`dnf`/`pacman`/`brew`/`winget`/`cargo` install hints for missing ones), build caches, active plugins, and needed skills. | 15 ms vs. 5+ exploration turns |
| `zing skill-audit` | Checks `SKILL.md` files for token bloat, broken links, plugin collisions, and private-info leaks (`--public`). | 17 ms across 19 skills |
| `zing snap` | Prints a compact git and workspace summary (`--hook` outputs Antigravity `SessionStart` JSON). | Fast cold-start context |
| `zing trace-digest` | Reads Antigravity `transcript.jsonl` logs to show which tool calls burned the most tokens. | Pinpoints token leaks fast |
| `zing php` | Instant symbol search and helper lookup for pure-PHP OOP projects without booting PHP. | ~20 ms index, <5 ms search |
| `zing flutter-audit` | Fast static check for Flutter/Dart layout and UI issues (supports custom `--rules` files). | Instant Flutter UI pass |

## Examples

Find where a function lives without dumping 2,700 lines into chat (7 ms):

```text
$ zing map src/skill_audit.rs
src/skill_audit.rs (2761 lines)
L78: enum Severity
L84: struct Finding
L99: pub fn run(args: &[String]) -> ExitCode
L355: fn is_managed_skill_dir(dir: &Path) -> bool
L407: fn audit_skill_file(
...
```

Filter directly with `--grep`:

```bash
zing map --grep "parse" src/skill_audit.rs
```

Check everything a refactor touches in one command (15 ms):

```text
$ zing impact discover_inventory .
[zing impact] 'discover_inventory' -> 6 hit(s) across 3 file(s) (1 root)

[DEFINITIONS & ROUTES] (1)
  src/plugins.rs:L72  pub fn discover_inventory(workspace: &Path) -> PluginInventory {

[CALLERS & REFERENCES] (5)
  src/env_audit.rs:L2    use crate::plugins::discover_inventory;
  src/env_audit.rs:L225  let plugin_inv = discover_inventory(&root);
  src/skill_audit.rs:L2  use crate::plugins::discover_inventory;
  ...
```

Run multiple checks in parallel without flooding chat:

```bash
zing check "cargo clippy --all-targets -- -D warnings" "cargo test" "zing code-audit --diff ."
```

## Installation

```bash
git clone https://github.com/gtfostudios/zing.git zing
cd zing
bash install.sh
```

This builds `zing` (zero downloads from crates.io), installs it to `~/.local/bin/zing` (or `/usr/local/bin/zing` as root), links non-conflicting skills into `~/.gemini/config/skills/`, and checks which companion fast CLIs (`rg`, `fd`, `ast-grep`, `jaq`, `rtk`, `dust`, `procs`, `tokei`) are available on your machine.

- **Binary only:** run `bash install.sh --no-skills`.
- **Antigravity plugin:** the repository includes a root [`plugin.json`](plugin.json) ready to load directly.
- **Other editors/agents:** `zing` is a standalone CLI binary — it works with Claude Code, Cursor, Codex, or any plain terminal.

## Antigravity Plugin Compatibility

zing inspects all 5 places Antigravity loads plugins, skills, hooks, and MCP servers from (workspace `.agents/`, global `~/.gemini/config/`, installed marketplace plugins, built-ins, and MCP configs):

- `install.sh` skips any skill already provided by an installed plugin or your workspace.
- `zing env-audit` detects domains already covered by installed plugins (browser QA, Cloudflare, GitHub, Flutter, etc.) and avoids suggesting competing skills.
- `zing plugins` and `zing skill-audit --doctor` warn about duplicate skill names and stacked `SessionStart` hooks.

## Included Skills

20 lean, audited skills ship under [`skills/`](skills):

- **Core:** `zing`, `code-auditor`, `effort-routing`, `env-auditor`, `skill-architect`
- **Backend:** `rust-standards`, `php-standards`, `python-standards`, `go-standards`, `cpp-standards`, `sql-database-standards`
- **Web & Server:** `web-bun-standards`, `typescript-react-standards`, `linux-web-hardening`, `shell-systemd-standards`
- **Mobile:** `flutter-dart-standards`, `android-kotlin-standards`, `android-tv-standards`, `android-auto-standards`, `swift-apple-standards`

## Configuration

Everything works out of the box with zero configuration. Optional files let you customize behavior per project or machine:

- **Project config (`.zing.toml`):** wire a custom route/framework test into `zing sec-audit` or add extra skill directories. See [`config/zing.example.toml`](config/zing.example.toml).
- **Private blocklist (`~/.config/zing/public-blocklist.txt`):** add personal usernames, hostnames, or internal project names so `zing skill-audit --public` ensures they never leak into public skills (LAN IPs, `/var/www/`, `~/.ssh/`, and private key headers are always blocked automatically). See [`config/public-blocklist.example.txt`](config/public-blocklist.example.txt).

## Building from Source

zing has zero third-party Rust dependencies (`[dependencies]` is empty) and compiles in seconds:

```bash
# Default: all commands (~1.1 MB stripped)
cargo build --release

# Core token-saving commands only (map, impact, diff-context, check, snap, plugins)
cargo build --release --no-default-features --features core

# Lint and test
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## License

Licensed under the [MIT License](LICENSE) — free for everyone (individuals, teams, commercial, and AI companies), provided AS-IS at your own risk.
