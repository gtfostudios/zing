# Configuration and AI Output

`zing` works with zero configuration. Optional TOML files let you wire repo-specific security probes, verification gates, remote build offload targets, and custom companion CLIs, while Cargo feature flags trim the binary and `--ai` enforces a compact 4-prefix wire protocol for AI agents.

## Minimal Working Setup

Copy the example config into a repository root as `.zing.toml`:

```toml
# Optional static security probes run by `zing sec-audit`
probe_cmd = "my-framework probe --static"
guest_probe_cmd = "my-framework probe --all --role guest"

# Extra directories scanned by `zing env-audit` when suggesting skills
skills_catalog = ["~/my-org-skills"]

# Custom private-term blocklist for `zing skill-audit --public`
blocklist_file = "~/.config/zing/public-blocklist.txt"

# Enforce public-leak checks by default in `zing libs check`
public = true

[verify]
rust = ["cargo fmt --check", "cargo test"]
always = ["zing code-audit --diff ."]
```

## Config File Precedence

`src/config.rs` resolves platform directories with these overrides first:

- Config dir: `$ZING_CONFIG_DIR`, then `%APPDATA%\zing` (Windows), `$XDG_CONFIG_HOME/zing`, `~/Library/Application Support/zing` (macOS), or `~/.config/zing` (Unix)
- Cache dir: `$ZING_CACHE_DIR`, then `%LOCALAPPDATA%\zing\cache` (Windows), `$XDG_CACHE_HOME/zing`, `~/Library/Caches/zing` (macOS), or `~/.cache/zing` (Unix)
- Data dir: `$ZING_DATA_DIR`, then `%LOCALAPPDATA%\zing\data` (Windows), `$XDG_DATA_HOME/zing`, `~/Library/Application Support/zing` (macOS), or `~/.local/share/zing` (Unix)

Project configuration loads in three layers (later layers override earlier ones):

1. User-global `<config_dir>/config.toml` (top-level keys) and `<config_dir>/offload.toml` (parsed with default section `[offload]`).
2. Repo-local `.zing.toml` in the target project directory.
3. Offload environment variables: `ZING_OFFLOAD_HOST`, `ZING_OFFLOAD_ROOT`, and `ZING_OFFLOAD_ENV_PREFIX`.

`zing` uses a lightweight zero-dependency TOML parser supporting flat `key = value` pairs, single/double-quoted strings, booleans (`true`/`false`), string arrays, `#` inline comments, and simple `[section]` headers. Nested tables and multiline arrays are not supported.

## `.zing.toml` and `config.toml` Reference

| Key | Section | Type | Notes |
| :--- | :--- | :--- | :--- |
| `probe_cmd` | top-level | string | Static route or framework check run by `zing sec-audit` |
| `guest_probe_cmd` | top-level | string | Unauthenticated leak check run by `zing sec-audit --guest-probe` |
| `blocklist_file` | top-level | string | Path to custom blocklist file (supports `~/` and `~\` expansion) |
| `public` | top-level | bool | Marks repo public so `zing libs check` enforces public-leak rules |
| `skills_catalog` / `skills_catalogs` | top-level | string array | Extra skill catalog dirs scanned by `zing env-audit` (deduplicated) |
| `verify_php` / `php` | top-level / `[verify]` | string array | Commands for changed `.php` files (`{files}` placeholder supported) |
| `verify_phtml` / `phtml` | top-level / `[verify]` | string array | Commands for changed `.phtml` files |
| `verify_rust` / `rust` | top-level / `[verify]` | string array | Commands for changed Rust files |
| `verify_sql` / `sql` | top-level / `[verify]` | string array | Commands for changed SQL/migration files |
| `verify_js` / `js` | top-level / `[verify]` | string array | Commands for changed JS/TS files |
| `verify_skill` / `skill` | top-level / `[verify]` | string array | Commands for changed skill files |
| `verify_always` / `always` | top-level / `[verify]` | string array | Commands run on every `zing verify` invocation |

Note: `load_public_blocklist()` reads `--blocklist <file>`, `$ZING_PUBLIC_BLOCKLIST`, and `<config_dir>/public-blocklist.txt` (each line holds one case-insensitive term; `#` starts a comment). It does not auto-read `blocklist_file` from `.zing.toml` unless passed explicitly on the CLI or via env var.

## `~/.config/zing/offload.toml`

`offload.toml` sets default section `[offload]`, so keys work with or without the `[offload]` header. Inside `.zing.toml`, place them under `[offload]` or use the flat `offload_*` aliases.

```toml
host = "builder@build-host"
remote_root = "/home/builder/offload"
env_prefix = "PATH=\"$HOME/.cargo/bin:$PATH\""
default_cmd = "cargo build --release"
pull_paths = ["target/release/app"]
cargo_jobs = 16
gradle_workers = 8
extra_excludes = ["dist/", "tmp/"]
```

| Key (`[offload]`) | Flat Alias | Type | Notes |
| :--- | :--- | :--- | :--- |
| `host` | `offload_host` | string | SSH destination (overridden by `ZING_OFFLOAD_HOST`) |
| `remote_root` | `offload_root` | string | Remote build root directory (overridden by `ZING_OFFLOAD_ROOT`) |
| `env_prefix` | `offload_env_prefix` | string | Exported before remote command (overridden by `ZING_OFFLOAD_ENV_PREFIX`) |
| `cmd` / `default_cmd` | `offload_cmd` | string | Default build command when `--cmd` is omitted |
| `pull` / `pull_paths` | `offload_pull` | string array | Relative artifact paths copied back after remote success |
| `extra_excludes` | `offload_excludes` | string array | Extra `rsync --exclude` patterns appended to mandatory excludes |
| `cargo_jobs` | none | u32 (`>=1`) | Caps Cargo `-j` parallelism when auto-detecting Rust build command |
| `gradle_workers` | none | u32 (`>=1`) | Caps Gradle `--max-workers` when auto-detecting Gradle command |

## `~/.config/zing/tools.toml`

Register extra companion CLIs under `[tool.<name>]` sections so `zing tools` lists them, `zing tools --check` checks their latest GitHub release tags, and `zing env-audit` includes them:

```toml
[tool.bat]
bin = "bat"
repo = "sharkdp/bat"
replaces = ["cat"]
install = "sudo apt-get install -y bat"
when = "Syntax-highlighted file viewer"
```

| Key | Default | Notes |
| :--- | :--- | :--- |
| `bin` | `<name>` | Executable name looked up on `PATH` |
| `repo` | none | GitHub `owner/repo` checked by `zing tools --check` |
| `replaces` | `[]` | Lowercased legacy command names tracked by passive miss detection |
| `install` | none | Copy-paste install hint printed when missing |
| `when` | none | Short description of when to prefer this tool |

Separate tool configs for `kb.toml` and `libs.toml` are documented in [[Knowledge Base CLI|Knowledge-Base-CLI]] and [[Library Registry CLI|Library-Registry-CLI]].

## Cargo Feature Flags

Default features in `Cargo.toml` enable `core`, `audit`, `php`, and `flutter`. Disabled subcommands exit with code `2` and print the required feature flag (using `!err zing:` on `stderr` when `--ai` is passed).

| Feature | Subcommands Enabled |
| :--- | :--- |
| (always on) | `plugins` (alias `plugin-audit`) |
| `core` | `map`, `slice`, `impact`, `batch`, `diff-context`, `check`, `verify`, `wait`, `offload`, `kb`, `libs`, `snap`, `hook` |
| `audit` | `trace-digest`, `code-audit`, `sql-lint`, `skill-audit`, `env-audit`, `sec-audit` |
| `core` or `audit` | `tools`, `update` |
| `core` and `audit` | `statusline` (alias `status-line`) |
| `php` | `php` |
| `flutter` | `flutter-audit` |

## Agent-Compact Wire Format (`--ai` and `--top`)

Fifteen inspection, query, and audit commands accept `--ai` and optional `--top <N>` (`--top 0` disables row capping; default is `15` rows):

`map`, `impact`, `check`, `verify`, `kb`, `libs`, `code-audit`, `skill-audit`, `sql-lint`, `sec-audit`, `plugins`, `env-audit`, `flutter-audit`, `snap`, `tools`.

Default human output and `--json` stay unchanged. Under `--ai`, stdout contains zero ANSI escape codes and follows a strict 4-prefix grammar implemented in `src/ai.rs`:

1. `@zing cmd=<subcmd> k=v ...` single-line scalar header with counts and units, always emitted even on 0 hits or 0 findings. Multi-word scalar values are quoted with inner double quotes replaced by single quotes.
2. `#<section>[<shown>/<total>]\tcol1\tcol2...` schema-once TSV header (literal tab before the first column name), followed by single-line rows. Optional metadata may appear inside the brackets before `]`.
3. `> omitted=<N> next="<hint>"` receipt emitted only when `omitted > 0`.
4. `!err zing: <subcmd>: <cause> [hint: ...]` single-line error written to `stderr` (omitting `<subcmd>: ` for top-level unknown subcommand errors).

Example:

```text
$ zing map --ai --top 3 src/ai.rs
@zing cmd=map files=1 symbols=28 lines=396
#symbols[3/28]	file	line	end	sig
src/ai.rs	16	16	pub const DEFAULT_TOP: usize = 15;
src/ai.rs	19	19	pub const PATH_CAP: usize = 72;
src/ai.rs	22	22	pub const TEXT_CAP: usize = 96;
> omitted=25 next="--top 28 | --grep <substr>"
```

### Sanitization and Truncation Rules

`src/ai.rs` applies these constants and transformations to every cell:

| Constant | Value | Applied To |
| :--- | ---: | :--- |
| `DEFAULT_TOP` | `15` | Default row limit when `--top` is omitted |
| `PATH_CAP` | `72` | File path and binary path cells |
| `TEXT_CAP` | `96` | Snippets, messages, summaries, and signatures |
| `CMD_CAP` | `96` | Command-line cells in `check` |

- ANSI CSI (`ESC[...X`) and OSC (`ESC]...BEL` or `ESC]...ESC\`) sequences are stripped.
- Tabs, carriage returns, newlines, and control characters collapse to a single ASCII space; outer whitespace is trimmed.
- Empty or whitespace-only cells emit `-`.
- Strings exceeding their character cap first compact leading absolute paths longer than 12 chars before the final slash (`/a/b/.../bin` becomes `.../bin`). If still over budget, UTF-8-safe 60/40 middle-truncation keeps the first 60% and last 40% joined by `~`.
- Header scalars cap at `64` chars, error causes at `200` chars, and hints at `120` chars.
- Finite floats format to 1 or 2 decimals (`NaN` and `Inf` become `0.0` or `0.00`).

## See Also

- [[Getting Started|Getting-Started]]
- [[Knowledge Base CLI|Knowledge-Base-CLI]]
- [[Library Registry CLI|Library-Registry-CLI]]
- [[Checks, Verify, Wait, and Offload|Checks-Verify-Wait-and-Offload]]
- [[Troubleshooting and FAQ|Troubleshooting-and-FAQ]]
