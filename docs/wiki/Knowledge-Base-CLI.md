# zing kb

`zing kb` indexes and searches local Markdown knowledge bases with identifier-aware BM25 scoring, YAML frontmatter TTL checks, link verification, and zero-LLM-token transcript harvesting. It ships inside the `core` Cargo feature and supports both an external `backend_cmd` binary and a built-in engine with zero extra dependencies.

## Synopsis

```sh
zing kb [--builtin] [--config <kb.toml>] [--ai] [--top <N>] <subcommand> [args...]
```

## Common Examples

Search your configured Markdown sources, filter by category or tag, and inspect token-bounded output for agents:

```sh
zing kb search "http framing"
zing kb search --cat standards --tag tls --limit 5 "cipher"
zing kb search --ai --top 10 "pcr_policy"
```

Preview a document's Level-0 card (summary and section line ranges) and fetch a single section without loading the entire file:

```sh
zing kb peek protocols/http-notes
zing kb get protocols/http-notes --section "Landmines"
zing kb get protocols/http-notes --full
```

Check backend status, tags, broken relative refs, and expired frontmatter TTLs:

```sh
zing kb --builtin status
zing kb tags --ai
zing kb refs protocols/http-notes
zing kb stale --days 90
```

Scan recent Antigravity conversation transcripts and artifacts for uncaptured research topics without spending LLM tokens:

```sh
zing kb harvest --days 7 --limit 20
zing kb harvest --days 14 --min-web 1 --all --json
```

## Global Flags

Global flags can appear before or after the subcommand name because `zing kb` extracts them before forwarding the remaining arguments.

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--builtin` | off | Skip `backend_cmd` delegation and run the built-in Markdown BM25 engine. |
| `--config <FILE>` | auto | Override `kb.toml` path (`~` expanded). |
| `--ai` | off | Emit `@zing` + `#section[shown/total]` TSV output on supported subcommands; also bypasses `backend_cmd`. |
| `--top <N>` | `15` | Row cap for `--ai` tables (`0` prints all rows). |

### Config File Resolution and Environment Variables

`zing kb` locates `kb.toml` in this order:

1. `--config <FILE>`
2. `$ZING_KB_CONFIG`
3. `<user_config_dir>/kb.toml` (`$ZING_CONFIG_DIR/kb.toml`, `$XDG_CONFIG_HOME/zing/kb.toml`, `~/Library/Application Support/zing/kb.toml` on macOS, `%APPDATA%\zing\kb.toml` on Windows, or `~/.config/zing/kb.toml` on Unix)

If the resolved `kb.toml` does not exist or cannot be read, `zing kb` proceeds with an empty source list, no external backend, no index path, and a 180-day default TTL.

Example `kb.toml`:

```toml
sources = ["~/docs/kb", "~/docs/standards"]
backend_cmd = "my-kb-backend"
index_path = "~/.cache/zing/kb.idx"
default_ttl_days = 180
```

| Key | Type | Default | Notes |
| :--- | :--- | :--- | :--- |
| `sources` (alias `source`) | string array or string | `[]` | Markdown directories scanned recursively (`~` expanded, deduplicated). |
| `backend_cmd` | string | unset | External indexer command (supports quoted args and backslash escapes). |
| `index_path` | string | `<user_cache_dir>/kb.idx` | Passed to `backend_cmd` as `ZING_KB_INDEX` (set when `kb.toml` is loaded). |
| `default_ttl_days` | integer | `180` | Fallback freshness TTL in days (clamped to at least `1`). |

Environment variables read or exported by `zing kb`:

| Variable | Direction | Notes |
| :--- | :--- | :--- |
| `ZING_KB_CONFIG` | read and exported | Overrides default `kb.toml` location when `--config` is omitted; exported to `backend_cmd`. |
| `ZING_KB_SOURCES` | exported | OS path-joined list of `sources` (`:` on Unix, `;` on Windows) passed to `backend_cmd` when non-empty. |
| `ZING_KB_INDEX` | exported | Configured or default `index_path` passed to `backend_cmd`. |
| `ZING_BRAIN_DIR` | read | Overrides conversation brain directory discovery for `harvest` when `--brain-dir` is omitted. |

## Subcommands and Options

| Subcommand | Flags and Arguments | `--ai` | Purpose |
| :--- | :--- | :--- | :--- |
| `index` | None | yes | Count docs, sections, and unique tags in built-in mode (or delegate to `backend_cmd`). |
| `status` | None | yes | Show active mode, config path, backend, index path, sources, and counts. |
| `tags` | None | yes | List categories and tags sorted by doc count descending, then name. |
| `search` | `[--tag <T>] [--cat <C>] [--os <O>] [--limit <N>] [--stale-only] <query...>` | yes | Rank matching docs with identifier-aware BM25 (default `--limit 10`). |
| `peek` | `<id>` | no | Print Level-0 card with metadata, summary, refs, and `##`/`###` section line ranges. |
| `get` | `<id> [--section <name> \| --full]` | no | Print body if `<= 400` est. tokens (or `--full`), matching section(s), or Level-0 card. |
| `refs` | `<id>` | yes | Check existence of frontmatter `refs` and local Markdown links (`[ok]` / `[missing]`). |
| `stale` | `[--days <N>]` | yes | List docs past TTL or missing a valid `verified_at` date. |
| `harvest` | `[--days <N>] [--min-web <N>] [--limit <N>] [--all] [--include-captured] [--json] [--brain-dir <dir>]` | yes | Extract recent research candidates from transcripts and artifacts (0 LLM tokens). |

### `search` Details

- `--limit <N>` requires a positive integer (clamped to at least `1`). In `--ai` mode, `--top <N>` takes precedence; if `--top` is omitted, an explicit `--limit` is used; otherwise the default cap is `15`.
- `--os <O>` keeps documents whose frontmatter omits `os`, so OS-agnostic docs still appear alongside matching OS docs.
- Passing filters with an empty query (for example `zing kb search --cat standards`) returns all matching candidates with score `1.00`.

### `harvest` Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--days <N>` | `7` | Lookback window in days (clamped to at least `1`). |
| `--min-web <N>` | `2` (`1` with `--all`) | Minimum unique `search_web` queries to keep a conversation that has no artifacts. |
| `--limit <N>` | `30` | Maximum items printed in text or `--json` mode (clamped to at least `1`). |
| `--all` | off | Include transient artifacts (`ticket_*`, `ticket-*`, `*_verification.md`, `*-verification.md`, `learning_proposal.md`, `task.md`) and lower default `--min-web` to `1`. |
| `--include-captured` | off | Include conversations already referenced by `source_conv` or `source_convs` in KB frontmatter. |
| `--json` | off | Emit JSON summary (outputs up to 6 queries per item; text mode prints up to 4 with `(+N more)`). |
| `--brain-dir <dir>` | auto | Explicit conversation brain root (`~` expanded). |

When `--brain-dir` and `ZING_BRAIN_DIR` are unset, `harvest` picks the first existing directory from `~/.gemini/antigravity-cli/brain`, `~/.gemini/antigravity/brain`, and `~/.gemini/antigravity-ide/brain`.

## How It Works

### Pluggable `backend_cmd` vs Built-In Engine

When `backend_cmd` is set in `kb.toml`, `zing kb` spawns it with the forwarded subcommand and args plus `ZING_KB_SOURCES`, `ZING_KB_INDEX`, and `ZING_KB_CONFIG` in the environment. Delegation is skipped in three cases:

1. `--builtin` is passed.
2. `--ai` is passed (so output always conforms to the `@zing` wire contract).
3. The subcommand is `harvest` (always runs locally against conversation logs).

If spawning `backend_cmd` fails with `NotFound`, `zing kb` prints a notice to stderr and falls back to the built-in BM25 engine. Any other spawn failure prints an error and exits `1` without falling back. When `backend_cmd` runs successfully, its exit code (clamped to `0..=255`) is returned unchanged.

### Frontmatter, Sections, and TTL Freshness

The built-in engine recursively walks each directory in `sources`, skipping `.git`, `target`, `node_modules`, and `.hg`. It indexes all `*.md` files except `README.md` (case-insensitive). Each document ID is the path relative to its source root with forward slashes and no trailing `.md`.

YAML frontmatter between opening and closing `---` lines supports plain or quoted scalars, inline `[a, b]` arrays, multi-line `- item` lists, and folded/block scalars (`>-`, `>`, `|-`, `|`). Recognized keys are `title`, `category`, `tags`, `os`, `verified_at` (`YYYY-MM-DD`), `freshness_days`, `summary`, `refs`, `source_conv`, and `source_convs`. When omitted, `title` falls back to the first `# ` heading (then `id`), `category` falls back to the first path segment (or `general`), `freshness_days` falls back to `default_ttl_days`, and `summary` falls back to the first prose line outside code fences (truncated to 160 chars).

Section parsing extracts `## ` and `### ` headings while ignoring fenced code blocks (` ``` ` and `~~~`). Token counts are estimated as `bytes.div_ceil(4)`. Relative Markdown links (`[label](target)`) inside the body are appended to `refs` alongside frontmatter `refs`, skipping `http://`, `https://`, and `mailto:` links and stripping `#anchor` fragments.

Freshness uses `verified_at` compared against the current UTC day via Gregorian day arithmetic:

- Missing or unparseable `verified_at`: `[UNVERIFIED]` (always treated as stale).
- Age `<=` TTL: `[FRESH <N>d]`.
- Age `>` TTL: `[STALE <N>d > <TTL>d]`.

### Identifier-Aware BM25 Scoring

The built-in scorer uses BM25 with `k1 = 1.2` and `b = 0.75`. Tokens keep alphanumeric characters plus `_` and `-`, emit the full identifier (when length `>= 2`), and also split on `_` and `-` so searching `pcr_policy` matches both `pcr_policy` and `pcr` or `policy`.

Field term weights are `3.0` for `title` and `tags`, `2.0` for `category`, `summary`, and section headings, and `1.0` for body text. Full lowercase query substring bonuses add `+2.0` for `title`, `+2.5` for `id`, and `+2.5` for an exact tag match.

### Zero-Token `harvest` Transcript Scanner

`harvest` reads each recent conversation directory's top-level `*.md` artifacts (ignoring dotfiles) and streams `.system_generated/logs/transcript.jsonl` line by line:

- Extracts the first `USER_INPUT` prompt (stripping `<USER_REQUEST>` tags, truncated to 110 chars).
- Collects unique `search_web` query strings (unescaping double-encoded JSON literals, truncated to 100 chars).
- Reads artifact byte size and the first `# ` heading within the first 20 lines (truncated to 80 chars).
- Scans for `conversationId` and `conversation_id` 36-char UUID references, walks parent chains with cycle protection, and folds subagent and swarm worker counts, web queries, artifacts, and latest mtime into the root parent conversation.
- Deduplicates against `source_conv` and `source_convs` in configured KB docs using either the full UUID (lowercased) or its 8-character prefix.

A conversation is kept if it has at least one non-filtered artifact or at least `min_web` unique web queries.

## Behavior and Edge Cases

- `zing kb index` in built-in mode scans files in memory and prints doc, section, and tag counts; it does not write an index file to disk. Persistent storage belongs to `backend_cmd`.
- Document lookup (`peek`, `get`, `refs`) strips any trailing `.md`, normalizes `\` to `/`, and checks exact ID match, then `/<id>` suffix match, then case-insensitive exact match.
- `zing kb get` auto-prints the full document when estimated tokens are `<= 400`. Above that limit it prints the Level-0 card unless `--section <name>` or `--full` is given.
- `zing kb get --section <name>` performs a case-insensitive substring match and prints every matching section in order.
- `peek` and `get` do not emit `@zing` TSV output even when `--ai` is passed, though `--ai` still prevents `backend_cmd` delegation.
- `refs` checks relative paths against the document's parent directory first and then the current working directory. It exits `0` even when entries report `[missing]`.
- `stale` exits `0` even when stale or unverified documents are found.

### Exit Codes

| Code | Condition |
| :--- | :--- |
| `0` | Success, including 0 search hits, missing refs, stale docs listed, and `--help`. |
| `1` | Doc not found (`peek`, `get`, `refs`), no matching section (`get --section`), missing brain directory (`harvest`), or non-`NotFound` spawn failure for `backend_cmd`. |
| `2` | Missing or unknown subcommand, missing or invalid flag value, unknown `harvest` option, or `core` Cargo feature disabled. |

When `backend_cmd` runs, `zing kb` passes through the backend's exit code clamped to `0..=255`.

## See Also

- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Library Registry CLI|Library-Registry-CLI]]
- [[Trace Digest and Token Profiling|Trace-Digest-and-Token-Profiling]]
- [[Troubleshooting and FAQ|Troubleshooting-and-FAQ]]
