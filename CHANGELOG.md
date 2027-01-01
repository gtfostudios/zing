# Changelog

All notable changes to `zing` are documented in this file.

---

## [Unreleased]

### Added
- **Skills (`skills/papz-mobile/`, `android-kotlin-standards`, `flutter-dart-standards`)**: Added `papz-mobile` live mobile QA automation skill (21 bundled public skills total), promoted `android-kotlin-standards` (Jetpack Compose + Kotlin + Rust JNI with 16KB ELF alignment) as the default Android architecture while making `flutter-dart-standards` opt-in cross-platform UI (iOS/Web/Desktop), and bundled the Mobile Dark Zinc UI reference (`references/mobile-dark-zinc-ui.md`).
- **Agent-compact CLI output (`--ai`, `--top <N>`)**: Added a shared zero-dependency `src/ai.rs` formatter and `#![forbid(unsafe_code)]` crate guard across 15 inspection, query, and audit commands (`map`, `impact`, `check`, `verify`, `kb`, `libs`, `code-audit`, `skill-audit`, `sql-lint`, `sec-audit`, `plugins`, `env-audit`, `flutter-audit`, `snap`, and `tools`). Emits `@zing cmd=...` scalar headers (including 0-item receipts), schema-once `#<section>[shown/total]` TSV tables, bounded defaults (`--top 15`, `0` = all) with 60/40 middle-truncation, explicit `> omitted=N next="..."` receipts, single-line sanitization (zero ANSI), and `!err zing:` stderr errors while leaving human and `--json` output untouched.
- **Concurrency-safe auto-commit guard (`zing hook post-tool-use`, `zing hook stop`)**: Tracks `edit_file`/`write_file` paths per `conversationId` in an `O_APPEND` scratch ledger and checks only those paths read-only (`GIT_OPTIONAL_LOCKS=0`) across owning git repos/worktrees on normal `Stop` (`NO_TOOL_CALL`, `fullyIdle`, `continuationActive == false`), emitting a single continuation nudge if uncommitted edits remain (`{}` / 0 tokens when clean; disable via `ZING_COMMIT_GUARD=0`).
- **Antigravity CLI 1.6.5 status line & terminal title renderer (`zing statusline`)**: Zero-dependency sub-2ms renderer consuming live stdin JSON (including `model.quota_bucket`, `quota`, `context_window.current_usage`, `subagents`, `task_count`, `cost`, and fast git branch/dirty pulse), supporting full, `--stack`, `--title`, `--no-color`, and `--no-git` modes with Orchestrator `150k` dual-cache warning.
- **MCP budget, `agy-node`/`node` fallback & hook executable audits (`zing plugins`, `zing skill-audit --doctor`)**: Reports configured MCP server count and shared 20k customization-budget pressure (flagging that skills evict before MCP tools), verifies `agy-node` / `node` PATH availability for Node-based stdio MCP servers, and warns when `hooks.json` command binaries are missing on disk or `PATH`.
- **Quiet-bucket-1 hook coordination (`zing hook pre-invocation`)**: Automatically defers the soft 120k bucket-1 banner when `ZING_CTX_QUIET_WARN1=1` or when `settings.json` enables `usageIndicators: ["context"]` / an active `statusLine` command, while always preserving the 200k and Orchestrator 150k bucket-2 warnings and model nudge.

---

## [0.1.1] (2026-12-29)

### Added
- **Library mentor registry, starter blueprints, provenance vendoring & hygiene gate (`zing libs`)**: Added `show` (mentor cards with feature profiles, Cargo recipes, and doc refs), `blueprint <daemon|cli|php-ext|parser|mobile>`, `sync <projects_dir>` (hydrates live `Cargo.toml` versions and features from `.zing-lib.toml` manifests), `vendor <lib> --dest <dir> [--as <name>] [--modules a,b]` (stamps `.zing-vendor.toml`), `drift [dir]`, `search --json`, polyglot `bindings` matching, and `check --hygiene` (flags out-of-workspace `../` path deps, hardcoded private LAN CIDRs/IPs, and local user home/webroot paths).
- **Single-turn discovery + extraction and declarative batching**: Added `--slice` (with `-C` context and `--max-bytes 4096` default) to `zing map` and `zing impact` (deduplicated enclosing symbol slices with automatic hit-window fallback on >60-line functions), plus in-process parallel `zing batch` (`map`, `slice`, `impact`, `diff-context`, `snap`) with fair-share surplus-redistribution byte budgeting (`--max-bytes 8192`) and zero shell/script VM.
- **Rolling read-burst guard in `zing hook`**: Added a 15-second cumulative unbounded code-read burst guard (`ZING_READ_BURST_BYTES`, default `36 KB`) alongside the single-file `>24 KB` code and `>20 KB` step-log guards, using append-only records for parallel hook safety and allowing immediate retry.
- **Hybrid Compute vs. Code Mode architecture doc**: Added [docs/HYBRID_VS_CODE_MODE.md](docs/HYBRID_VS_CODE_MODE.md) comparing GTFO Hybrid Compute against Cloudflare Code Mode, Anthropic Programmatic Tool Calling, Block Goose, and 2024 to 2026 academic MCP/CLI benchmarks with full references.
- **Knowledge base (`zing kb`)**: Pluggable Markdown KB indexer (`backend_cmd` delegation with built-in identifier-aware BM25 fallback), 3-level pull funnel (`search`/`peek`/`get --section`/`refs`/`stale`), YAML folded scalar (`>-`/`|`) parsing, and zero-LLM-token `harvest` transcript scanner (folds subagents and `/swarm` workers, filters already-captured `source_conv` entries via `--include-captured` override).
- **Dual-tier library registry (`zing libs`)**: Local `libs.toml` capability search and `check [--public] [--strict]` gate (skips self-recommendations and `[dev-dependencies]` tips while still blocking private deps and `package = "..."` rename aliases in public repos).
- **Cross-OS config/cache/data paths**: Resolves `$ZING_*_DIR`, Windows `%APPDATA%`/`%LOCALAPPDATA%`, macOS `~/Library`, and Linux `$XDG_*` consistently across `kb`, `libs`, `code-audit`, and `tools`.
- **Navigation, verification & offload**: Added `zing slice`, `zing verify --diff` (auto-runs `zing libs check` when `Cargo.toml` changes), `zing wait`, `zing offload`, `zing tools`, and `zing update`.
- **Lifecycle hooks & telemetry**: Added `zing hook` (sub-2ms `session-start`, mid-turn context gauge with once-per-crossing `bucket 2` model nudge, quote-aware `rtk` rewrite bypassing `rg` `-A`/`-B`/`-C` context flags, single-shot unbounded read guard) and `zing trace-digest --fleet` (cache-bust reason attribution, LLM speed, RTK savings stats).
- **Skill (`skills/effort-routing/`):** Dynamic thinking-effort routing rubric (`Low`, `Medium`, `High`, `XHigh`) for Antigravity subagents, staged `run_workflow` pipelines, and `/swarm` workers (20 bundled public skills total).
- **Documentation suite:** Added `BENCHMARKS.md`, `COMMANDS.md`, `INSTALL.md`, `SECURITY.md`, and `TODO.md` alongside a refreshed `README.md`.

---

## [0.1.0] (2026-12-25)

Initial pre-1.0 release.

### Added
- **Zero-dependency Rust CLI (`zing`):** Pure Rust `std` single binary (1.1 to 1.3 MB stripped) with toggleable Cargo features (`core`, `audit`, `php`, `flutter`; all enabled by default).
- **Token-efficiency and navigation commands:**
  - `zing map`: compact symbol and line-number outlines across 10+ languages (`--grep`, `--max-bytes`).
  - `zing impact`: single-call cross-repo blast-radius mapper (`Definitions & Routes`, `Schemas & Migrations`, `Callers & References`, `Tests`, `Specs & Docs`).
  - `zing diff-context`: git diff hunks annotated with exact `Lstart-Lend` ranges and enclosing function/class signatures.
  - `zing check`: parallel command runner with ANSI/spinner stripping, silent `PASS` summaries, and deduplicated failure folding.
  - `zing snap`: compact git/workspace snapshot with Antigravity `SessionStart` hook output (`--hook`).
  - `zing trace-digest`: `transcript.jsonl` token, cache-bust, and tool-error profiler.
- **Antigravity plugin and conflict awareness:**
  - `zing plugins`: discovers installed Antigravity plugins, skills, MCP servers, and `SessionStart` hooks across all 5 customization layers and reports skill name collisions and duplicate hook risks.
  - `zing env-audit`: 5-layer codebase, toolchain, OS-aware companion CLI recommendations (`apt`/`dnf`/`pacman`/`brew`/`winget`/`cargo`), build-cache, service, and plugin-aware skill gap auditor.
  - `zing skill-audit`: enforces Tier-1/Tier-2 token budgets, telegraphic density, lossless literal preservation (`--diff`, `--verify-split`), `--doctor` workspace/plugin checks, and configurable `--public` leak firewalling (`--blocklist` / `~/.config/zing/public-blocklist.txt`).
- **Deterministic static auditors:**
  - `zing code-audit`: 15-stack anti-pattern and best-practice compliance scanner with incremental caching and baseline ratcheting.
  - `zing sql-lint`: `snake_case`, InnoDB/`utf8mb4`, SQLite `WAL`/`STRICT`, financial `DECIMAL` guard, and ESR index naming linter.
  - `zing sec-audit`: parallel zero-sudo security scanner (`gitleaks`, `osv-scanner`, `cargo-audit`, `cargo-deny`, plus optional `.zing.toml` `probe_cmd` / `guest_probe_cmd`).
  - `zing php`: pure-Rust PHP OOP symbol registry (`docs/php-registry.json`), fast search, and changed-hunk anti-reinvention ratchet.
  - `zing flutter-audit`: static Flutter/Dart UI, responsive layout, and custom rule-file auditor.
- **Bundled public skill pack and packaging:**
  - 19 audited engineering and token-efficiency skills under `skills/` (all passing `zing skill-audit --strict --telegraphic --public`).
  - Native Antigravity `plugin.json`, conflict-aware `install.sh`, and commented config templates under `config/`.
