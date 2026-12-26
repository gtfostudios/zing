# Changelog

All notable changes to `zing` are documented in this file.

---

## [Unreleased]

### Added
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
