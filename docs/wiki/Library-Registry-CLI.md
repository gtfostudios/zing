# zing libs

`zing libs` manages a dual-tier (`public` and `private`) library registry in `libs.toml`, prints agent-ready mentor cards and stack blueprints, vendors source snapshots with provenance tracking, detects drift and floating git dependencies, and enforces public-repo leak and hygiene gates. It is compiled under the `core` Cargo feature.

## Synopsis

```sh
zing libs [--config <libs.toml>] [--ai] [--top <N>] <subcommand> [args...]
```

## Common Examples

List public libraries or search by capability, synonym, or replaced crate:

```sh
zing libs list --tier public
zing libs list --lang php --ai
zing libs search --json zstd
zing libs search --ai constant-time
```

Inspect a library's mentor card or print a starter stack blueprint for a new project:

```sh
zing libs show beta-zip --lang rust --profile lean
zing libs blueprint daemon
```

Auto-generate `libs.toml` from per-library `.zing-lib.toml` manifests and sibling `Cargo.toml` files:

```sh
zing libs sync ~/projects --dry-run
zing libs sync ~/projects --out ~/.config/zing/libs.toml
```

Vendor a subset of modules with provenance tracking and check for drift or floating git deps:

```sh
zing libs vendor beta-zip --dest vendor/beta-zip --modules codec,reader
zing libs drift . --ai
```

Enforce public-repo dependency boundaries, replacement tips, and path/IP hygiene checks:

```sh
zing libs check --public .
zing libs check --public --hygiene --strict --ai .
```

## Global Flags

Global flags can appear before or after the subcommand name.

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--config <FILE>` | auto | Override `libs.toml` path (`~` expanded). |
| `--ai` | off | Emit `@zing` + `#section[shown/total]` TSV output on supported subcommands. |
| `--top <N>` | `15` | Row cap for `--ai` tables (`0` prints all rows). |

Config path resolution order: `--config <FILE>`, then `$ZING_LIBS_CONFIG`, then `<user_config_dir>/libs.toml` (`$ZING_CONFIG_DIR/libs.toml`, `$XDG_CONFIG_HOME/zing/libs.toml`, `~/Library/Application Support/zing/libs.toml` on macOS, `%APPDATA%\zing\libs.toml` on Windows, or `~/.config/zing/libs.toml` on Unix). If `libs.toml` is missing or unreadable, `zing libs` runs with an empty registry rather than exiting with an error.

## Subcommands and Options

| Subcommand | Flags and Arguments | `--ai` | Purpose |
| :--- | :--- | :--- | :--- |
| `list` | `[--tier public\|private] [--lang <l>]` | yes | List registered libraries, optionally filtered by tier or language/binding. |
| `search` | `[--json] <query...>` | yes | Substring search across metadata, synonyms, and replaced crates. |
| `show` | `<lib> [--lang <l>] [--profile <p>]` | no | Print mentor card with verified features, profiles, recipes, and `docs_refs`. |
| `blueprint` | `<daemon\|cli\|php-ext\|parser\|mobile>` | no | Print matching libraries and guardrails for a target app architecture. |
| `sync` | `<projects_dir> [--out <file>] [--dry-run]` | no | Generate `libs.toml` from `.zing-lib.toml` manifests and sibling `Cargo.toml`. |
| `vendor` | `<lib> --dest <dir> [--as <name>] [--modules a,b]` | no | Copy `src/` `.rs` files and `Cargo.toml`, writing `.zing-vendor.toml`. |
| `drift` | `[dir]` | yes | Detect vendored-copy edits, upstream updates, and floating git dependencies. |
| `check` | `[--public] [--strict] [--hygiene] [project_dir]` | yes | Block private deps in public repos, emit replacement tips, and check hygiene. |

## Config Schemas

### Registry File (`libs.toml`)

Each library is declared as a `[[lib]]` block. Any other `[section]` header ends the current `[[lib]]` block. Omitted `tier` defaults to `"private"` and omitted `lang` defaults to `"rust"`.

```toml
[[lib]]
name = "beta-zip"
tier = "public"
lang = "rust"
version = "0.2.0"
path = "~/libs/beta-zip"
bindings = ["rust", "cli"]
features = ["codec", "simd"]
capabilities = ["zstd", "archive"]
synonyms = ["compression", "tar"]
replaces = ["zip"]
docs_refs = ["docs/format.md"]
notes = "Bounded archive reader"
```

### Per-Library Manifest (`.zing-lib.toml`)

Place `.zing-lib.toml` inside a library directory so `sync` and `show` pick up profiles and copy-paste recipes:

```toml
name = "beta-zip"
tier = "public"
lang = "rust"
bindings = ["rust", "php"]
capabilities = [
  "zstd",
  "archive",
]
synonyms = ["compression"]
replaces = ["zip"]
docs_refs = ["docs/format.md"]
notes = "Bounded archive reader"

[profiles]
lean = ["codec"]
fast = { features = ["codec", "simd"], notes = "SIMD enabled" }

[recipes]
rust = """
beta-zip = { version = "0.2", features = ["codec"] }
"""
```

When a sibling `Cargo.toml` exists, `sync` and `show` hydrate `version` from `[package]` or `[workspace.package]`, populate `name` if blank, and replace `features` with every key under `[features]` except `default`. In `[profiles]`, inline-table `notes` are parsed out and ignored; only the `features` array is printed by `show`.

### Vendor Provenance (`.zing-vendor.toml`)

`zing libs vendor` writes `.zing-vendor.toml` inside `--dest` recording `upstream`, `upstream_version`, `upstream_rev` (`git rev-parse --short HEAD` or `"unknown"`), `upstream_path`, optional `modules`, and a `[files]` table mapping each copied `"src/<rel>"` path to its 16-hex-character FNV-1a 64-bit hash.

## How It Works

### Dual-Tier Search, Mentor Cards, and Blueprints

`list --lang <l>` matches both `lib.lang` and any entry in `lib.bindings` (case-insensitive). `search` scores each library by counting how many query terms match anywhere across `name`, `tier`, `lang`, `bindings`, `features`, `capabilities`, `synonyms`, `replaces`, and `notes`, sorted by score descending then name ascending. If both `--ai` and `--json` are passed to `search`, `--ai` takes precedence. In `--json` mode, each object includes `name`, `tier`, `lang`, `version`, `path`, `features`, `capabilities`, and `notes` (omitting `bindings`, `synonyms`, `replaces`, and `docs_refs`).

`show` matches normalized crate names (`-` and `_` treated equally, case-insensitive). When no `[recipes]` entry exists for a Rust library, it prints a fallback `name = { path = "..." }` snippet (using `../<name>` if `path` is unset).

`blueprint` matches libraries where `capabilities`, `synonyms`, or `lang` (substring) hit these tag hints:

| Kind | Tag Hints |
| :--- | :--- |
| `daemon` | `ct-eq`, `cidr`, `ssrf`, `rate-limit`, `zstd`, `json`, `embedded-db`, `toml`, `sandbox` |
| `cli` | `zstd`, `json`, `image`, `simd`, `toml`, `ct-eq` |
| `php-ext` | `zend-abi`, `php85`, `zstd`, `json`, `ct-eq`, `cidr` |
| `parser` | `json`, `xml`, `mime`, `markdown`, `rss`, `zstd` |
| `mobile` | `strongbox`, `ota-updater`, `embedded-db`, `markdown`, `image` |

### `sync`, `vendor`, and `drift`

`sync` scans `<projects_dir>` up to depth `3` (skipping `.git`, `target`, `node_modules`, `dist`, `build`, `retired`, and `research`) for `.zing-lib.toml`. It seeds existing `libs.toml` entries first (hydrating `version` and `features` from sibling `Cargo.toml` when `path` exists; for Rust entries `features` is overwritten even if empty), then merges discovered `.zing-lib.toml` files on top. Rendered output places `public` entries first and `private` entries second, sorted alphabetically by name within each tier.

`vendor` walks `<lib.path>/src` up to depth `4` for `.rs` files. Passing `--modules a,b` keeps `src/lib.rs` plus files matching `<m>.rs` or `<m>/*.rs`. If `--as <name>` is given, it replaces the first `name = "<lib.name>"` line in the copied `Cargo.toml`.

`drift` scans `[dir]` (default `.`) up to depth `4` for `.zing-vendor.toml` (skipping `.git`, `target`, `node_modules`, `dist`, `build`, `retired`, and `research`) and re-hashes recorded files with FNV-1a 64-bit against both the local snapshot (`local_edits`) and upstream (`upstream_edits`, preferring the current `libs.toml` path over `upstream_path`). Missing files are not counted as edits. It also scans `Cargo.toml` manifests (depth `<= 4`, skipping `.git`, `target`, `node_modules`, `dist`, `build`, and `retired`, not `research`) for lines containing `git =` without `tag =` or `rev =`, reporting them as `FLOATING-GIT`.

### Public Leak Gate and Hygiene Checks (`check`)

Public mode activates when `--public` is passed or when `.zing.toml` in `project_dir` sets `public = true`. `check` walks `project_dir` up to depth `4` (skipping `.git`, `target`, `node_modules`, `dist`, `build`, and `retired`) and parses `[dependencies]`, `[dev-dependencies]`, `[build-dependencies]`, `[workspace.dependencies]`, and target-scoped equivalents. It also resolves Cargo rename aliases (`alias = { package = "real-name", ... }`).

- `ERROR [public-leak]`: Active in public mode across all dependency sections, including `dev-dependencies`. Triggers if a dependency matches a `tier = "private"` library by name (case-insensitive, `-` or `_`) or has a `path` containing a path segment equal to `lib.name`.
- `TIP [<tier>]`: Emitted for non-dev dependencies whose name matches any entry in a library's `replaces` list (case-insensitive). Suppressed for private libraries in public mode, for a library depending on its own replaced crate, and for vendored copies whose `.zing-vendor.toml` names that `upstream`.
- `ERROR [external-path-dep]`: With `--hygiene` in public mode, flags any `path` dependency resolving outside the canonical `project_dir`.
- `ERROR [hygiene-path]`: With `--hygiene` (public or private), scans `.rs`, `.md`, `.toml`, `.sh`, `.php`, `.kt`, and `.dart` files up to depth `5` (skipping `Cargo.lock`) for `/home/`, `/users/`, or `/var/www/` followed by an alphanumeric segment, ignoring generic placeholders such as `/home/<user>`, `/home/user`, `/home/dev`, `/users/you`, `/var/www/html`, `/var/www/app`, and `/var/www/example`.
- `ERROR [hygiene-lan-ip]`: With `--hygiene` outside `tests/` files, flags non-generic RFC 1918 `192.168/16` subnet literals whose third octet is neither `0` nor `1`, ignoring lines containing `rfc 1918`, `rfc1918`, `bogon`, `is_private`, or generic documentation examples.

## Behavior and Edge Cases

- `drift` always exits `0`, even when vendored drift or floating git dependencies are reported. Check stdout (or the `drifted=` / `floating=` scalars in `--ai` mode) in CI scripts.
- In `check --hygiene`, scanning of a `.rs` file stops at the first line whose trimmed text equals `#[cfg(test)]`. Any code placed after that line is skipped.
- In `check`, any argument other than `--public`, `--strict`, or `--hygiene` sets `project_dir` (last one wins).
- `show`, `blueprint`, `sync`, and `vendor` do not emit `@zing` TSV output when `--ai` is passed.
- `vendor` overwrites matching destination files in place without prompting and requires `lib.path` to be set in `libs.toml`.

### Exit Codes

| Code | Condition |
| :--- | :--- |
| `0` | Success (`list`, `search`, `blueprint`, `drift`, clean `check`, `--help`). |
| `1` | `check` found errors (or tips with `--strict`), library not found (`show`, `vendor`), missing local `path` (`vendor`), or file write failure (`sync`, `vendor`). |
| `2` | Missing or unknown subcommand, missing/invalid flag value, missing required positional argument, unknown `blueprint` kind, or `core` Cargo feature disabled. |

## See Also

- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Knowledge Base CLI|Knowledge-Base-CLI]]
- [[Checks, Verify, Wait, and Offload|Checks-Verify-Wait-and-Offload]]
- [[Code, SQL, and Security Audits|Code-SQL-and-Security-Audits]]
- [[Troubleshooting and FAQ|Troubleshooting-and-FAQ]]
