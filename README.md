# zing

A fast, zero-dependency Rust CLI and skill pack built to work alongside Antigravity (and any other AI coding agent), adding local code intelligence, parallel check folding, and static audits that cut wasted turns and token spend before prompts ever reach the LLM.

`zing` compiles to a single 1.2 MB native binary with zero external crates (`[dependencies]` is empty), runs most commands in 2 to 13 ms using 12 to 15 MiB of RAM, and ships 21 audited engineering skills plus native Antigravity plugin awareness.

**Current status:** Pre-1.0 (`v0.1.0`) | **License:** [MIT](LICENSE)

[Hybrid Compute](docs/HYBRID_COMPUTE.md) | [vs. Code Mode](docs/HYBRID_VS_CODE_MODE.md) | [Commands](COMMANDS.md) | [Benchmarks](BENCHMARKS.md) | [Install](INSTALL.md) | [Security](SECURITY.md) | [Roadmap](TODO.md) | [Changelog](CHANGELOG.md)

---

## Why We Built It

When an AI coding agent works on a real repository, it burns most of its time and token budget on mechanical lookup work instead of writing code:

- **Dumping whole files to find one function:** Reading a 2,761-line file puts ~23,600 tokens into chat. Because every follow-up turn re-sends the full conversation, one careless read early in a 30-turn session quietly costs 500,000+ wasted tokens and forces compaction way too early.
- **Multi-turn grep hunts:** Before changing a function, route, or database column, the agent burns 4 to 6 turns searching for callers and still misses migrations, tests, or sibling repos.
- **Noisy build and test logs:** Raw linter and test output floods chat with ANSI color codes, progress spinners, and hundreds of passing lines instead of just the errors that failed.
- **Paying LLM tokens for deterministic checks:** Catching leaked secrets, bad SQL column types, anti-patterns, or bloated skill files should happen locally in milliseconds for $0.
- **Silent plugin and skill clashes:** Stacking marketplace plugins with local skills can duplicate tools or run redundant startup hooks.

Antigravity already handles live context compaction (`/compact`, `/context`, `/btw`), progressive skill loading, and single-plugin manifest validation. `zing` fills the local pre-prompt layer in pure Rust before tokens ever hit the model. Recent independent benchmarks back up this split: controlled studies report **5x to 28x** lower cost for CLI-first local scaffolding over heavy MCP tool catalogs ([arXiv:2608.08654](https://arxiv.org/abs/2608.08654), [arXiv:2610.30157](https://arxiv.org/abs/2610.30157)), while warning that ad-hoc code-execution wrappers add security surface ([arXiv:2602.15945](https://arxiv.org/abs/2602.15945)) and overhead on simple tasks. See [Hybrid Compute vs. Code Mode](docs/HYBRID_VS_CODE_MODE.md) for the full literature review and citations.

---

## Fast, Tiny, and Zero-Dependency

Measured on a 4-core ARM64 server (Cortex-A76) against standard multi-turn agent loops and Python/Node linter stacks on the `zing` repository itself:

| Workflow / Metric | Typical Agent / Script Stack | `zing` (Zero-Dep Rust) | Result |
| :--- | ---: | ---: | :--- |
| **Locate a function in a 2,761-line file** | ~23,600 tokens (full file read) | **2.1 ms, 76 lines (`zing map`)** | **95.7% fewer tokens** |
| **Cross-repo blast-radius check** | 4 to 6 search turns | **10.4 ms, 1 call (`zing impact`)** | **Replaces 4 to 6 turns** |
| **Repo-wide static anti-pattern audit** | 150 to 500 ms+ (Python/Node) | **10.8 ms (`zing code-audit`)** | **14x to 45x faster, $0 tokens** |
| **Audit 20 skill files for bloat & leaks** | Manual review or LLM pass | **2.7 ms (`zing skill-audit`)** | **Instant, deterministic** |
| **Workspace + CLI + plugin discovery** | 5+ exploration turns | **12.5 ms (`zing env-audit`)** | **1 shot vs 5+ turns** |
| **Parallel test & lint folding** | Sequential, raw ANSI logs | **2x to 4x faster (`zing check`)** | **~90% smaller output** |
| **Binary Size / Peak RAM** | 50+ MB runtime / 80 to 200 MB RAM | **1.2 MB binary / 12 to 15 MiB RSS** | **Zero crates.io deps** |

*(One honest trade-off: `zing map` and `zing impact` use fast heuristic scanners rather than a full compiler AST or language server. They trade deep cross-file type resolution for 2 to 10 ms startup and zero project setup. When you need full type checking, run your compiler or LSP through `zing check`.)*

Full timing breakdowns and reproduction commands live in [BENCHMARKS.md](BENCHMARKS.md).

---

## Commands at a Glance

| Command | Purpose |
| :--- | :--- |
| `zing map <file>` | Prints a compact table of contents (line numbers, optional `--range`, signatures) or extracts matched symbol bodies directly in 1 turn (`--slice`, `-C <N>`) across Rust, PHP, Go, C/C++, JS/TS, Python, Kotlin/Java, SQL, Shell, CSS, and Markdown (`--grep "a\|b"`, `--max-bytes`). |
| `zing slice <file> <sym>` | Extracts the exact brace/indent-balanced line-numbered body of symbols (single-file or multi-file `<f1>:<s1> <f2>:<s2>`) in one bounded call (`--context`, `--max-bytes`). |
| `zing impact <name>` | Shows definitions, routes, schemas, callers, tests, and docs in 1 call (`-C <N>` verbatim context ranges, `--slice` enclosing symbol bodies, `--also <repo>` for sibling repos; parallel fallback). |
| `zing batch [q1] [q2...]` | Runs multiple read-only queries (`map`, `slice`, `impact`, `diff-context`, `snap`) concurrently in-process from args, `--file`, or stdin under one fair-share byte budget (`--max-bytes 8192`) with zero shell eval or script VM. |
| `zing check "c1" "c2"` | Runs tests and linters in parallel; prints a 1-line `PASS` when green and folds ANSI noise with UTF-8 50/50 head+tail truncation + full-log spillback when red. |
| `zing verify --diff` | Detects changed files, runs mapped `.zing.toml` (or built-in) checks in parallel, and emits a folded pass/fail scorecard. |
| `zing wait` | Exponential-backoff TCP/HTTP readiness poller (`--tcp host:port` / `--http http://url`), replacing brittle `sleep` loops. |
| `zing offload` | Config-driven remote build offloader (`~/.config/zing/offload.toml` / `.zing.toml`) with mandatory secret/cache `rsync` excludes and automatic local fallback. |
| `zing kb` | Token-lean Markdown knowledge-base index (pluggable `backend_cmd`, built-in identifier-aware BM25 fallback, freshness TTLs, and 0-LLM-token `harvest` transcript scanner). |
| `zing libs` | Dual-tier local library registry (`libs.toml`), capability search, and anti-leak dependency checker (`--public` / `.zing.toml` `public = true`). |
| `zing hook <event>` | Sub-2ms Antigravity lifecycle hooks (`session-start` micro-pulse, context gauge, verbose-only `rtk` rewrite, single-shot `>24 KB` code / `>20 KB` step-log / `>36 KB` 15s burst read guard, concurrency-safe `post-tool-use` + `stop` uncommitted-edit guard, detached 24h update check, passive missed-tool tracker). |
| `zing tools [--check]` | Lists built-in companion CLIs (`rg`, `fd`, `ast-grep`, `jaq`, `rtk`, `dust`, `procs`, `tokei`, `papz`, `squiz`) plus user entries from `~/.config/zing/tools.toml` (pass `--check` to query GitHub release tags). |
| `zing update [--check \| --apply]` | Checks `HEAD /releases/latest` (zero REST API limits), detects `apt`/`homebrew`/`standalone`, shows the right upgrade command, and applies SHA-256-verified standalone `.deb` updates without overwriting package-manager binaries. |
| `zing diff-context` | Prints `git diff` hunks with exact line numbers and the enclosing function or class name. |
| `zing code-audit` | Scans changed hunks (`--diff`) or whole repos for common bugs and anti-patterns across 15 stacks. |
| `zing sql-lint <file>` | Checks SQL and migrations for naming rules, legacy engines, or float/double money columns. |
| `zing sec-audit --diff` | Runs `gitleaks`, `osv-scanner`, `cargo-audit`/`cargo-deny`, and optional `.zing.toml` probes in parallel. |
| `zing plugins` | Lists Antigravity plugins, skills, hooks, and MCP servers across all 5 discovery layers and flags duplicates. |
| `zing env-audit` | Scans languages, companion CLIs (with copy-paste install hints), build caches, active plugins, and needed skills in 1 shot. |
| `zing skill-audit` | Checks `SKILL.md` files for token bloat, oversized inline scripts (`>20L`), broken links, plugin collisions (`--doctor`), and private-info leaks (`--public`). |
| `zing snap` | Prints a compact git and workspace summary (`--hook` emits 0-token `{}` when clean and a 1-line pulse when dirty). |
| `zing trace-digest` | Zero-copy `transcript.jsonl` profiler with `--fleet [--days N] [--json]`, KV cache-bust reason attribution (`model_switch`, `ctx_drop`, `idle_gap`, `prefix_shift`), and 3-Session Rule candidates. |
| `zing php` | Pure-Rust symbol index and helper lookup for PHP OOP projects without booting PHP. |
| `zing flutter-audit` | Fast static check for Flutter and Dart layout and UI issues (supports custom `--rules`). |

Full flags, options, and examples live in [COMMANDS.md](COMMANDS.md).

## Agent-Compact Output (`--ai`)

All 15 inspection, query, and audit commands (`map`, `impact`, `check`, `verify`, `kb`, `libs`, `code-audit`, `skill-audit`, `sql-lint`, `sec-audit`, `plugins`, `env-audit`, `flutter-audit`, `snap`, and `tools`) support `--ai` (with optional `--top <N>`, where `0` returns all rows). Default human output and `--json` stay untouched.

`--ai` emits a strict 4-prefix wire format with zero ANSI escape codes:

- `@zing cmd=<subcmd> ...` single-line scalar header with counts and units (emitted even on 0 hits or 0 findings).
- `#<section>[shown/total]\tc1\tc2...` schema-once TSV header (tab before the first column name) followed by single-line-sanitized rows (tabs, newlines, and control bytes collapse to spaces; empty cells emit `-`; long values use 60/40 `head~tail` middle-truncation).
- `> omitted=<N> next="..."` explicit receipt whenever rows are capped.
- `!err zing: ...` single-line error format on `stderr`.

```text
$ zing map --ai --top 3 src/ai.rs
@zing cmd=map files=1 symbols=28 lines=396
#symbols[3/28]	file	line	end	sig
src/ai.rs	16	16	pub const DEFAULT_TOP: usize = 15;
src/ai.rs	19	19	pub const PATH_CAP: usize = 72;
src/ai.rs	22	22	pub const TEXT_CAP: usize = 96;
> omitted=25 next="--top 28 | --grep <substr>"
```

## Break-Even Scope

- **Small repos (`<20` files or `<5k` LOC):** Use `rg -n` and native bounded file reads directly; skip `zing map`, `zing slice`, and `zing impact` (extra pre-read turns cost more than reading small files directly).
- **Large files & multi-repo trees (`>500L` / cross-repo):** Use `zing map --grep "a|b"`, `zing slice <f1>:<s1> <f2>:<s2>`, and `zing impact -C 2`.
- **Every repo size:** Use `zing check`, `zing verify --diff`, `zing trace-digest`, `zing skill-audit`, and `zing hook` for pre-history output folding and telemetry.

---

## Examples

Locate functions in a 2,761-line file in 2.1 ms without dumping the file into chat:

```text
$ zing map src/skill_audit.rs
src/skill_audit.rs (2761 lines)
L78: enum Severity
L84: struct Finding
L99: pub fn run(args: &[String]) -> ExitCode
L355: fn is_managed_skill_dir(dir: &Path) -> bool
L407: fn audit_skill_file(
```

Check everything a refactor touches in one 10 ms call:

```text
$ zing impact discover_inventory .
[zing impact] 'discover_inventory' -> 6 hit(s) across 3 file(s) (1 root)

[DEFINITIONS & ROUTES] (1)
  src/plugins.rs:L72  pub fn discover_inventory(workspace: &Path) -> PluginInventory {

[CALLERS & REFERENCES] (5)
  src/env_audit.rs:L2    use crate::plugins::discover_inventory;
  src/env_audit.rs:L225  let plugin_inv = discover_inventory(&root);
  src/skill_audit.rs:L2  use crate::plugins::discover_inventory;
```

Run multiple checks in parallel without flooding chat:

```bash
zing check "cargo clippy --all-targets -- -D warnings" "cargo test" "zing code-audit --diff ."
```

---

## Quickstart

### Install via APT (Debian / Ubuntu, `arm64` & `amd64`)

```bash
curl -fsSL https://apt.gtfostudios.com/gtfo-archive-keyring.gpg \
  | sudo tee /usr/share/keyrings/gtfo-archive-keyring.gpg >/dev/null
sudo tee /etc/apt/sources.list.d/gtfo.sources >/dev/null <<'EOF'
Types: deb
URIs: https://apt.gtfostudios.com/
Suites: stable
Components: main
Signed-By: /usr/share/keyrings/gtfo-archive-keyring.gpg
EOF
sudo chmod 0644 /usr/share/keyrings/gtfo-archive-keyring.gpg /etc/apt/sources.list.d/gtfo.sources
sudo apt-get update && sudo apt-get install -y zing
```

Prebuilt `.deb` and `.rpm` packages (`arm64` and `amd64`) are also attached to [GitHub Releases](https://github.com/gtfostudios/zing/releases).

### Build from Source (with Skills)

```bash
git clone https://github.com/gtfostudios/zing.git zing
cd zing
bash install.sh
```

`install.sh` compiles `zing` with zero crates.io downloads, installs it to `~/.local/bin/zing` (or `/usr/local/bin/zing` as root), links non-conflicting skills into `~/.gemini/config/skills/`, and checks which companion fast CLIs (`rg`, `fd`, `ast-grep`, `jaq`, `rtk`, `dust`, `procs`, `tokei`) are already installed.

- **Binary only:** run `bash install.sh --no-skills`.
- **Antigravity plugin:** the repository includes a root [plugin.json](plugin.json) ready to load directly.
- **Other editors and agents:** `zing` is a standalone CLI binary that works with Claude Code, Cursor, Codex, or any plain terminal.

See [INSTALL.md](INSTALL.md) for custom Cargo feature profiles (`--features core`) and optional `.zing.toml` / blocklist setup.

---

## Included Skills (20 Audited Skills)

All 20 skills under [skills/](skills) pass `zing skill-audit --strict --telegraphic --public`:

- **Core:** `zing`, `code-auditor`, `effort-routing`, `env-auditor`, `skill-architect`
- **Backend:** `rust-standards`, `php-standards`, `python-standards`, `go-standards`, `cpp-standards`, `sql-database-standards`
- **Web and Server:** `web-bun-standards`, `typescript-react-standards`, `linux-web-hardening`, `shell-systemd-standards`
- **Mobile:** `flutter-dart-standards`, `android-kotlin-standards`, `android-tv-standards`, `android-auto-standards`, `swift-apple-standards`

---

## Help Us Test and Improve It

`zing` is **pre-1.0 (`v0.1.0`)**. If you run into a language whose symbols `zing map` misses, a noisy test runner that `zing check` should fold cleaner, or a plugin layout `zing plugins` doesn't detect yet, please open an issue with:

1. Output of `zing --version` and your OS / architecture.
2. The exact command you ran and a minimal sample file or diff.

For security or leak-detection issues, see [SECURITY.md](SECURITY.md). Licensed under the [MIT License](LICENSE).
