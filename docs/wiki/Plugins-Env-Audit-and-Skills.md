# Plugins, Env Audit, Tools, Update, and Skills

Use these commands to inspect installed Antigravity customizations (`zing plugins`), bootstrap projects across 5 discovery layers (`zing env-audit`), lint `SKILL.md` packs and config hygiene (`zing skill-audit`), track companion CLIs (`zing tools`), and check or apply updates (`zing update`).

## Minimal Working Setup

Run these five checks on a repository or skills directory:

```sh
zing plugins --ai /path/to/repo
zing env-audit /path/to/repo
zing skill-audit --strict --telegraphic --public skills/
zing skill-audit --doctor /path/to/repo
zing tools --check
```

Check for a newer `zing` release (uses a 24h cached GitHub redirect check):

```sh
zing update
zing update --apply
```

## `zing plugins` (alias: `plugin-audit`)

Always compiled (no Cargo feature gate). Scans all 5 Antigravity customization layers to surface active plugins, mounted skills, MCP server budget overhead, duplicate skill collisions, and multiple `SessionStart` hooks.

### Synopsis

```sh
zing plugins [--json | --ai] [--top <N>] [project_dir]
```

### Scanned Locations

| Layer | Paths Inspected |
| :--- | :--- |
| Workspace | `.agents/`, `.agent/`, `_agents/`, `_agent/` (`skills/`, `plugins/`, `hooks.json`, `mcp_config.json`), plus root `hooks.json` and `mcp_config.json` |
| Global config | `~/.gemini/config/` (`skills/`, `plugins/`, `hooks.json`, `mcp_config.json`) |
| Marketplace & CLI | `~/.gemini/antigravity-cli/plugins/` (including nested `publisher/plugin-name/`), `builtin/skills/`, `mcp/`, and `settings.json` `enabledPlugins` |

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--json` | `false` | Prints full inventory JSON (`workspace`, `plugins`, `mounted_skills`, `duplicate_skills`, `covered_domains`, `session_start_hooks`). |
| `--ai` | `false` | Prints compact `@zing cmd=plugins` TSV with `#plugins`, `#collisions`, and `#warnings` sections. |
| `--top <N>` | `25` | Caps rows per section in `--ai` mode (`0` returns all). |
| `[project_dir]` | cwd | Workspace root to scan. |

### Budget and Runtime Checks

- MCP budget estimate: assumes `350` tokens per configured MCP server (`EST_TOKENS_PER_MCP_SERVER`) in Antigravity's shared 20k customization budget, where skills are evicted before MCP tools. Emits a warning at `>=6` configured servers.
- Node runtime check: inspects local MCP server `command` values (`node`, `npx`, `agy-node`, or `.js`/`.mjs`/`.cjs` entrypoints) and warns if neither `agy-node` nor `node` exists in `~/.gemini/antigravity-cli/bin` or on `PATH`.
- Collisions and hooks: flags any skill name appearing in more than one layer and warns when more than one `SessionStart` hook is active.
- Always exits `0` on valid invocation (`2` on unknown flag or bad `--top`).

## `zing env-audit` (alias: `envaudit`)

Requires Cargo feature `audit`. Runs a 5-layer discovery audit covering source census (up to `40,000` files, max depth `8`), installed fast CLIs and linters, detected stacks and build-cache advice, active systemd services (Linux), and Antigravity plugin/skill alignment.

### Synopsis

```sh
zing env-audit [--json | --ai] [--top <N>] [--catalog <skills_dir>] [project_dir]
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--json` | `false` | Prints single-line JSON report with `stacks`, `scaffoldingStacks`, `tools`, `missingFastTools`, `installHints`, `contextTools`, `userTools`, `cacheNotes`, `services`, `plugins`, `coveredByPlugins`, `duplicateSkills`, `activeSkills`, `mountRecommended`, `gaps`. |
| `--ai` | `false` | Prints `@zing cmd=env-audit` TSV with `#stacks`, `#skills`, and `#notes` sections. |
| `--top <N>` | `25` | Caps rows per section in `--ai` mode (`0` returns all). |
| `--catalog <dir>` | auto | Extra skill catalog directory (repeatable). Falls back to `$ZING_SKILLS_DIR`, `.zing.toml` `skills_catalog`/`skills_catalogs`, and `<bin_dir>/../share/zing/skills` or `<bin_dir>/skills`. |
| `[project_dir]` | cwd | Target repository directory (exits `2` if not a directory). |

### Notable Detection Details

- Flutter runner separation: boilerplate C++, Swift, and minimal single-file Android runner dirs inside a Flutter project are reported under `scaffoldingStacks` rather than inflating primary stack recommendations unless custom markers (`MethodChannel`, `EventChannel`, `FFI_PLUGIN_EXPORT`, `@Composable`, etc.) are present.
- Framework-specific routing: React/Next/Vue/Svelte/Angular/Astro repos without `bun.lock` classify as `web-spa`; Laravel and Symfony `composer.json` repos classify as `php-laravel` or `php-symfony`.
- Companion install hints: detects host package manager (`brew`, `apt-get`, `dnf`, `pacman`, `zypper`, `apk`, `winget`, `scoop`, `cargo`) and prints copy-paste commands for missing CLIs without auto-installing anything. For `rtk`, it points to `brew install rtk-ai/tap/rtk`, `winget install rtk-ai.rtk`, or `cargo install --git https://github.com/rtk-ai/rtk` because crates.io `rtk` is an unrelated crate.
- Context-gated tools: recommends `papz` on web/PHP repos and `squiz` on PDF/Python repos when absent.
- Build gates: extracts matching script targets (`verify`, `check`, `lint`, `test`, `typecheck`, `build`, `ci`, `stan`, `phpstan`, `audit`, plus `check:a11y`, `check:visual`, `check:ui`) from `Makefile`, `justfile`, `package.json`, and `composer.json`.
- Always skips build/cache/VCS directories including `.git`, `node_modules`, `target`, `vendor`, `build`, `.gradle`, `.dart_tool`, `.venv`, `dist`, `tmp`, and `.agents`.

## `zing skill-audit` (alias: `skillaudit`)

Requires Cargo feature `audit`. Validates `SKILL.md` frontmatter, token budgets, built-in shadowing, relative links, lossless refactoring diffs, public leak firewalls, and full workspace Antigravity health (`--doctor`).

### Synopsis

```sh
zing skill-audit [--strict] [--telegraphic] [--public] [--blocklist <file>] [--check-git] [--diff <before.md>] [--verify-split <orig.md> <pub.md> <priv.md>] [--doctor [workspace]] [--skip-managed] [--issues-only] [--ai] [--top <N>] [dir_or_SKILL.md...]
```

When no paths are passed (and `--doctor` is off), it defaults to `~/.gemini/config/skills` and `.agents/skills` if they exist.

### Common Examples

Audit a public skill pack with strict telegraphic and leak checks:
```sh
zing skill-audit --strict --telegraphic --public skills/
```

Verify a public release using a custom blocklist file:
```sh
zing skill-audit --public --blocklist config/public-blocklist.example.txt skills/
```

Verify no technical literals were lost during a refactor against `HEAD`:
```sh
zing skill-audit --check-git skills/rust-standards/SKILL.md
```

Verify a lossless public/private skill split:
```sh
zing skill-audit --verify-split orig.md pub/SKILL.md priv/SKILL.md --public --strict
```

Run workspace health diagnostics (budgets, `hooks.json`, agents, manifests, `settings.json`, brain storage):
```sh
zing skill-audit --doctor /path/to/repo
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--strict` | `false` | Escalates warnings to exit code `1`. |
| `--telegraphic` | `false` | Tightens body budgets (`>120L` or `>1100t`), flags STE100 conversational filler (`you should `, `make sure to `, `in order to `, etc.), and warns on inline `sh`/`bash`/`python` fenced blocks `>20L`. |
| `--public` | `false` | Runs the leak firewall across `SKILL.md` plus `references/`, `scripts/`, `examples/`, and `resources/`. Blocks universal leaks (`/var/www/`, `~/.ssh/`, OpenSSH/RSA/EC PEM private key headers), RFC 1918 IPv4 addresses, and custom blocklist terms. |
| `--blocklist <file>` | unset | Adds case-insensitive terms (one per line, `#` comments) when `--public` is enabled. Also loads `$ZING_PUBLIC_BLOCKLIST` and `~/.config/zing/public-blocklist.txt`. |
| `--check-git` | `false` | Compares the skill package against `git show HEAD:<rel>` to flag dropped backticked spans, flags, octal modes, ports, IPv4 addresses, and absolute paths. |
| `--diff <before.md>` | unset | Same lossless technical-literal check against an explicit prior file. Requires exactly one target. |
| `--verify-split <o> <p> <r>` | unset | Verifies that `<orig.md>` technical literals all exist across `<pub.md>` + `<priv.md>` packages, that their frontmatter names differ, and checks trigger keyword overlap. |
| `--doctor [workspace]` | `false` | Audits workspace and global Antigravity health (defaults to `.`). |
| `--skip-managed` | `false` | Skips skill directories containing a `.managed-by-*` marker file. |
| `--issues-only`, `-q` | `false` | Hides `PASS` rows in text and `--ai` output. |
| `--ai` | `false` | Emits `@zing cmd=skill-audit` TSV output (`#skills`, `#findings`, or `#issues` in `--doctor` mode). |
| `--top <N>` | `25` | Caps rows per section in `--ai` mode (`0` returns all). |

Config caveat: `config.rs` parses `blocklist_file` in `.zing.toml`, but `skill_audit.rs` currently calls `load_public_blocklist(explicit)` without passing `.zing.toml`'s field. Use `--blocklist`, `$ZING_PUBLIC_BLOCKLIST`, or `~/.config/zing/public-blocklist.txt`.

### Budgets, Built-in Shadows, and Exit Codes

- Tier-1 frontmatter `description` (paid every turn): warn `<40c` or `>260c`, error `>380c`. Must contain an explicit trigger (`when `, `trigger`, `use to `, `use for `, `activate`, `load `, `only for`) and negative boundary (`only`, `never`, `skip`, `do not`, `don't`, `not for`, `defer `).
- Tier-2 `SKILL.md` body: default warn `>180L` or `>1800t`, error `>300L`. With `--telegraphic`: warn `>120L` or `>1100t`.
- Frontmatter `name`: must be lowercase `[a-z0-9-]+`, match its directory name, and never shadow any of the 29 built-in Antigravity skills (`agy-customizations`, `antigravity-guide`, `conversations`, `run-workflow`, `swarm`, `native-swarm`, `permissioned-github`, etc., unless inside `antigravity-cli/builtin/skills`).
- Retired tool check: errors on references to retired MCP wrappers (`agy-fast_fast`, `batch_search`, `apply_edits`, `read_slices`, `quick_outline`) outside `skill-architect`, and warns on `grep -r ` / `grep -rn `.
- `--doctor` checks: combined skill router + active custom agents (`subagent: false` excluded) + MCP estimate (`350t` each) against `20,000t` (warn `>14,000t`, error `>19,000t`); workspace `AGENTS.md` `>12 KB` and combined rules `>18,000t`; dead `.agents/skills/` and script paths; duplicate `AGENTS.md` bullets; `python3 -m py_compile` and `bash -n` on `scripts/`; `hooks.json` schema (native `<hook-name> -> event` and Agent Plugins 1.1.0 `$schema` formats) and executable resolution; custom agent frontmatter and valid tool names; discovery manifests (`skills.json`, `plugins.json`, `rules.json`, `agents.json`); CLI `settings.json` hygiene (`terminalTitle` error, `statusLine`/`title` shape warnings, `permissions.allow >200`, inline secret patterns); brain directory size (`ZING_BRAIN_WARN_MB`, default `4096` MB); and trigger overlap (`>=4` shared keywords and Jaccard `>=0.55`).
- Exit codes: `0` pass (or warnings only without `--strict`), `1` errors (or warnings with `--strict`), `2` usage/missing file error.

## `zing tools` and `zing update`

Compiled when either Cargo feature `core` or `audit` is enabled.

### `zing tools`

```sh
zing tools [--check] [--ai] [--top <N>]
```

Lists the 10 built-in companion CLIs (`rg`, `fd`/`fdfind`, `ast-grep`, `jaq`/`jq`, `rtk`, `dust`, `procs`, `tokei`, `papz`, `squiz`), shows install status and miss counts (when a replacement binary is missing), and loads user-defined `[tool.<name>]` entries from `~/.config/zing/tools.toml`:

```toml
[tool.fastcopy]
bin = "fcp"
repo = "example/fastcopy"
replaces = ["cp"]
install = "brew install example/tap/fastcopy"
when = "Large directory copies"
```

Pass `--check` to query each tool's GitHub `/releases/latest` `Location:` header via `curl -fsSI --max-time 3` (no REST API rate limits). Pass `--ai` for `@zing cmd=tools` TSV output.

### `zing update`

```sh
zing update [--check | --apply | --bg-check]
```

Checks `gtfostudios/zing` via `HEAD /releases/latest` `Location:` header and caches results in `<cache_dir>/update_check.json` (default interval `86400`s, override with `ZING_UPDATE_INTERVAL_SECS`). Detects install method (`apt` via `dpkg -S`, `homebrew` via `/cellar/`, `/homebrew/`, `/linuxbrew/`, otherwise `standalone`).

Safety rules for `--apply`:

- Package-manager guard: refuses to overwrite APT or Homebrew binaries (exit code `2`) and prints `sudo apt-get update && sudo apt-get install --only-upgrade zing` or `brew upgrade zing`.
- Platform guard: standalone auto-apply only runs on Linux `x86_64` (`amd64`) or `aarch64` (`arm64`) with `/usr/bin/dpkg-deb` present (exit code `2` elsewhere).
- Integrity and rollback safety: downloads `zing_<ver>_<arch>.deb` and `SHA256SUMS` into a PID-scoped temp dir next to the binary, verifies SHA-256 via `sha256sum`, extracts with `dpkg-deb -x`, sets mode `0755`, smoke-tests `--version`, and atomically renames into place.

Disable background update checks by setting `ZING_NO_UPDATE_CHECK=1`, `NO_UPDATE_NOTIFIER=1`, `CI=1`, or `ZING_HOOK_DISABLE=1`. Disable missed-tool hints with `ZING_NO_TOOL_HINTS=1`.

## Bundled `skills/` Pack

The repository currently bundles `21` skill directories under `skills/`. Note that `README.md` and `plugin.json` still reference `v0.1.0` while `Cargo.toml` is `v0.1.1`; check `ls -1 skills/` after pulling updates for the exact live count.

| Group | Skills | Extra Tier-3 Dirs |
| :--- | :--- | :--- |
| Core agent & auditing | `zing`, `effort-routing`, `code-auditor`, `env-auditor`, `skill-architect` | `code-auditor` (`references/`, `scripts/`), `env-auditor` (`scripts/`), `skill-architect` (`references/`, `scripts/`) |
| Backend & systems | `rust-standards`, `php-standards`, `python-standards`, `go-standards`, `cpp-standards`, `sql-database-standards`, `shell-systemd-standards`, `linux-web-hardening` | `rust-standards` (`references/`), `sql-database-standards` (`references/`) |
| Web & frontend | `web-bun-standards`, `typescript-react-standards` | Both have `references/` |
| Mobile & Apple | `flutter-dart-standards`, `android-kotlin-standards`, `android-tv-standards`, `android-auto-standards`, `swift-apple-standards`, `papz-mobile` | All except `papz-mobile` have `references/` |

Example config templates live in `config/zing.example.toml` and `config/public-blocklist.example.txt`.

## See Also

- [[Home]]
- [[Configuration-and-AI-Output]]
- [[Antigravity-Hooks-and-Statusline]]
- [[Code-SQL-and-Security-Audits]]
- [[Troubleshooting-and-FAQ]]
