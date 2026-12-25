# `zing`

**`zing` is a fast, lightweight accelerator built to work alongside Antigravity — cutting wasted time and token spend with smart local shortcuts that really should have been built into Antigravity in the first place.**

One tiny Rust binary (`~1.1 MB`, zero external dependencies) + 19 ready-to-use agent skills + native Antigravity plugin support.

---

## The Problem (Especially on Bigger Projects)

When you're vibe coding or refactoring a real codebase, your AI agent burns huge amounts of time and tokens on dumb mechanical stuff:

- **Reading whole files to find one function.** Opening a 2,700-line file dumps ~23,600 tokens into chat. Worse, every follow-up message re-sends the whole conversation — so one careless file read early in a 30-turn session quietly costs **500,000+ wasted tokens**, slows down every reply, and triggers context compaction way too early.
- **5-turn grep hunts.** Before changing a function, route, or database column, the agent burns turn after turn searching for what might break — and still misses tests, docs, or sibling repos.
- **Noisy test & build logs.** Raw linter and test output floods chat with color codes, progress spinners, and hundreds of passing lines instead of just the 3 lines that failed.
- **Paying LLM tokens for basic code checks.** Checking for leaked secrets, bad SQL columns, sloppy AI patterns, or bloated skills shouldn't cost tokens at all.
- **Plugin & skill clashes.** If you already use Antigravity plugins, adding more skills can silently duplicate tools or double-inject startup context.

**`zing` fixes all of this locally in milliseconds for `$0`.**

> **How `zing` fits alongside Antigravity's built-ins:** Antigravity already handles live context compaction (`/compact`, `/context`, `/btw`), progressive skill loading, and single-plugin manifest checks (`agy plugin validate`). `zing` fills the missing local layer *before* tokens ever hit the model — symbol maps, cross-repo blast radius, parallel error-folded test runs, `$0` static code/SQL/security audits, post-session transcript profiling, and cross-layer plugin/skill conflict checks.

---

## What `zing` Actually Does

| Command | Plain-English Job | Real Speed / Savings |
| :--- | :--- | :--- |
| **`zing map <file>`** | Prints a short table of contents (line numbers + function/class names) so your AI only reads the exact lines it needs instead of the whole file. | **7 ms** · turns a 2,761-line file into 76 lines (**95.7% fewer tokens**) |
| **`zing impact <name>`** | Shows everything a change could break in 1 shot — definitions, DB tables, callers, tests, and docs (even across sibling repos with `--also`). | **15 ms** · replaces 4–6 search turns |
| **`zing check "cmd1" "cmd2"`** | Runs tests & linters in parallel. Quiet 1-line `PASS` when green; strips color/spinner spam and deduplicates errors when red. | **2–4× faster** · ~90% smaller output |
| **`zing diff-context`** | Shows your `git diff` with exact line numbers and the function name each change sits inside. | Stops agents miscounting lines or re-reading files |
| **`zing code-audit --diff`** | Scans your changed code (or whole repo) for common bugs & AI slop across 15 languages/stacks. | **12 ms** · `$0` tokens |
| **`zing sql-lint <file>`** | Checks SQL/migrations for bad naming, legacy engines, or `FLOAT`/`DOUBLE` money bugs. | Instant `$0` catch before running migrations |
| **`zing sec-audit --diff`** | Runs secret scans (`gitleaks`), CVE checks (`osv-scanner`, `cargo-audit`/`deny`), and optional project route checks in parallel. | Zero-sudo, parallel |
| **`zing plugins`** | Lists every Antigravity plugin, skill, hook, and MCP server you already have and flags duplicates or hook conflicts. | Prevents clashing setups |
| **`zing env-audit`** | Scans a repo in 1 shot: languages, fast CLIs (with copy-paste `apt`/`dnf`/`pacman`/`brew`/`winget`/`cargo` install hints for missing ones), build caches, active plugins, and needed skills. | **15 ms** vs. 5+ exploration turns |
| **`zing skill-audit`** | Checks your `SKILL.md` files for token bloat, broken links, plugin collisions, and private-info leaks (`--public`). | **17 ms** across 19 skills |
| **`zing snap`** | Prints a tiny git + workspace overview (`--hook` outputs Antigravity `SessionStart` JSON). | Fast cold-start context |
| **`zing trace-digest`** | Reads Antigravity `transcript.jsonl` logs to show you which tool calls are eating the most tokens. | Find your biggest token leaks fast |
| **`zing php`** | Instant symbol search & helper lookup for pure-PHP OOP projects (no PHP boot needed). | ~20 ms registry build, <5 ms search |
| **`zing flutter-audit`** | Fast static check for Flutter/Dart layout & UI issues (supports custom `--rules` files). | Instant Flutter UI pass |

---

## See It in Action

**Find where a function lives without dumping 2,700 lines into chat (`7 ms`):**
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
Need to narrow it down? Add `--grep`:
```bash
zing map --grep "parse" src/skill_audit.rs
```

**Check what a refactor will touch in 1 call (`15 ms`):**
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

**Run multiple checks at once without flooding chat:**
```bash
zing check "cargo clippy --all-targets -- -D warnings" "cargo test" "zing code-audit --diff ."
```

---

## Quick Start

```bash
git clone https://github.com/gtfostudios/zing.git zing
cd zing
bash install.sh
```

That builds `zing` (zero downloads from crates.io), installs it to `~/.local/bin/zing` (or `/usr/local/bin/zing` as root), and links the bundled skills into `~/.gemini/config/skills/`.

- **Want the binary only?** Run `bash install.sh --no-skills`.
- **Want to mount it as an Antigravity plugin?** The repo includes a root [`plugin.json`](plugin.json) pointing straight at [`skills/`](skills).
- **Using Claude Code, Cursor, Codex, or plain terminal?** `zing` is just a regular CLI binary — it works everywhere.

---

## Already Using Antigravity Plugins?

`zing` checks all 5 places Antigravity loads plugins, skills, hooks, and MCP servers from (workspace `.agents/`, global `~/.gemini/config/`, installed marketplace plugins, built-ins, and MCP configs):

- **`install.sh` skips duplicates:** If an installed plugin or your workspace already gives you a skill, `install.sh` leaves it alone.
- **`zing env-audit` respects your plugins:** If you already installed a plugin for browser QA, Cloudflare, GitHub, Flutter, etc., `zing` marks that area covered by your plugin and won't suggest a competing skill.
- **`zing plugins` & `zing skill-audit --doctor` flag clashes:** Warns you if two skills share a name or if two `SessionStart` hooks are stacking duplicate startup context.

---

## Included Skills (`skills/`)

`zing` ships with **19 lean, audited skills** you can use as-is or pick only the ones matching your project:

- **Core:** `zing` (teaches your agent when to reach for `zing`), `code-auditor`, `env-auditor`, `skill-architect`
- **Backend:** `rust-standards`, `php-standards`, `python-standards`, `go-standards`, `cpp-standards`, `sql-database-standards`
- **Web & Server:** `web-bun-standards`, `typescript-react-standards`, `linux-web-hardening`, `shell-systemd-standards`
- **Mobile:** `flutter-dart-standards`, `android-kotlin-standards`, `android-tv-standards`, `android-auto-standards`, `swift-apple-standards`

---

## Optional Config (Zero Setup Required)

Everything works out of the box. If you want to customize it for your own projects:

- **Project config (`.zing.toml`):** Wire a custom route/framework test into `zing sec-audit` or add extra skill folders. See [`config/zing.example.toml`](config/zing.example.toml).
- **Private word blocklist (`~/.config/zing/public-blocklist.txt`):** Add your username, hostnames, or private project names so `zing skill-audit --public` guarantees you never accidentally publish them (it always blocks LAN IPs, `/var/www/`, `~/.ssh/`, and private keys automatically). See [`config/public-blocklist.example.txt`](config/public-blocklist.example.txt).

---

## Build Options

`zing` has **zero third-party Rust dependencies** (`[dependencies]` is empty) and compiles in seconds:

```bash
# Everything (default, ~1.1 MB stripped)
cargo build --release

# Core token-saving commands only (map, impact, diff-context, check, snap, plugins)
cargo build --release --no-default-features --features core

# Run tests & lints
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

---

## License

Licensed under the **[MIT License](LICENSE)** — free for everyone (individuals, teams, commercial, and AI companies), provided AS-IS at your own risk.
