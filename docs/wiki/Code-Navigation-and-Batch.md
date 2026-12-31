# Code Navigation and Batch

Five read-only commands built for large files, cross-repo refactors, and single-turn discovery: `zing map` (alias `outline`), `zing slice`, `zing impact` (alias `blast`), `zing batch`, and `zing diff-context` (alias `diffcontext`). All five belong to the default `core` Cargo feature; binaries built without `--features core` print a rebuild hint and exit `2`.

On small repositories (under 20 files or 5,000 lines), plain `rg -n` and bounded file reads are faster and simpler. Reach for these commands when exploring unfamiliar 500-plus line files, tracing shared contracts across sibling repos, or collapsing several read-only lookups into one call.

## Heuristic Scanner Trade-Offs

`map`, `slice`, `impact --slice`, and `diff-context` share a zero-dependency line scanner in `src/map.rs` instead of a compiler AST or tree-sitter grammar. It runs fast with no external index, at the cost of a few known limits:

- Multi-line declarations that span more than 8 lines without an opening `{` stop scanning, so `find_block_end` returns `start_line`.
- Comment skipping handles `//` and `/* ... */` in C-like languages, not raw strings or heredocs containing fake braces or keywords.
- C and C++ `#define` macros are skipped during outline scans unless `--grep` is passed.
- Long signatures truncate at 88 characters (`…`) in `map`, and `impact` snippets truncate at 130 characters.

Supported extensions map to language profiles: `php`/`phtml`, `rs`, `go`, `c`/`h`/`cc`/`cpp`/`cxx`/`hpp`/`hh`/`hxx`, `js`/`ts`/`jsx`/`tsx`/`mjs`/`cjs`, `kt`/`kts`/`java`, `py`, `sql`, `sh`/`bash`/`zsh`, `css`/`scss`, and `md`/`markdown`. Unknown extensions use a generic fallback matching PHP, Rust, and Python syntax.

Block endings use brace balancing for C-like languages, Shell, CSS, and Generic (skipping comments, strings, and Rust lifetimes like `'a`), indentation depth for Python, and equal-or-higher `#` heading depth for Markdown. SQL statements return only their start line.

---

## `zing map` (`outline`)

Prints a compact line-numbered symbol outline for one or more files, or extracts full symbol bodies with `--slice`.

### Synopsis

```sh
zing map [--grep <a|b>...] [--range] [--slice] [-C|--context <N>] [--max-bytes <N>] [--ai] [--top <N>] <file...>
```

### Common Examples

Outline every symbol in a large Rust or PHP file:
```sh
zing map src/server.rs
```

Filter to matching symbols with pipe alternation and show start-to-end line ranges:
```sh
zing map --grep "auth|session" --range src/server.rs
```

Extract matching symbol bodies with 2 lines of surrounding context in one call:
```sh
zing map --grep "load_config|reload" --slice -C 2 src/config.rs
```

Emit compact TSV output for scripts or agents with no row cap:
```sh
zing map --ai --top 0 src/server.rs src/router.rs
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `-g, --grep <a\|b>` | none | Repeatable. Values join with `\|` for case-insensitive substring matching against signatures only. Enables `#define` matching for C/C++. |
| `--range` | `false` | Print `L<start>-L<end>:` when a symbol spans multiple lines. |
| `--slice` | `false` | Emit full line-numbered symbol bodies (`=== <file>:L<start>-L<end> ===`), deduplicating nested intervals. Raises default `--max-bytes` to `4096`. |
| `-C, --context <N>` | `0` | Lines of context before and after each sliced body (clamped `0..=20`). Applies to `--slice` only. |
| `--max-bytes <N>` | `2400` (`4096` with `--slice`) | Hard output byte ceiling (minimum `256`). Ignored in `--ai` mode. |
| `--ai` | `false` | TSV mode with `@zing cmd=map` header, `#symbols[shown/total]` table (`file`, `line`, `end`, `sig`), and omission receipt. |
| `--top <N>` | `15` | Max rows in `--ai` mode (`0` shows all rows). |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### Behavior and Edge Cases

- `--ai` only renders the symbol table; it ignores `--slice`, `--range`, `-C`, and `--max-bytes`. When zero symbols match in `--ai` mode, stdout contains a single header line with `symbols=0`.
- PHP/PHTML outlines include `<section`, `<dialog`, and `<form` tags carrying an `id=` attribute. CSS outlines include `@layer`, `@theme`, `@keyframes`, `:root`, and `[data-theme`.
- Human mode stops adding files or rows at `--max-bytes` and appends a truncation hint (`... [capped at <N>B; ...]` or `... [truncated; ...]`). Unlike `zing check`, `map` writes no spill log.
- Exits `0` on success (including zero matches), `1` if any file cannot be read, and `2` on invalid or missing arguments. Errors with `--ai` print `!err zing: map: ...` to stderr.

---

## `zing slice`

Extracts the exact line-numbered body of one or more named symbols from a single file, or across multiple files using `<file>:<symbol>` pairs.

### Synopsis

```sh
zing slice [--max-bytes <N>] [--context <N>] <file> <symbol...>
zing slice [--max-bytes <N>] [--context <N>] <file1>:<sym1> [<file2>:<sym2>...]
```

### Common Examples

Extract one function body by exact symbol name:
```sh
zing slice src/config.rs load_project_config
```

Pull multiple symbols from the same file with 3 context lines:
```sh
zing slice -C 3 src/router.rs parse_route dispatch
```

Batch symbols across multiple files in one invocation:
```sh
zing slice src/auth.rs:verify_token src/session.rs:refresh
```

Raise the byte ceiling for a long function:
```sh
zing slice --max-bytes 6000 src/parser.rs parse_expr
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--max-bytes <N>` | `2500` | Hard output byte ceiling (minimum `256`). |
| `-C, --context <N>` | `0` | Extra lines before and after each matched block (clamped `0..=20`). |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### Behavior and Edge Cases

- Batch `<file>:<symbol>` mode activates only when every positional argument splits on the last `:` into an existing file path and a non-empty symbol name. Mixing `<file>:<sym>` with plain `<file> <sym>` falls back to single-file mode.
- Matching is case-insensitive and prefers whole ASCII identifier word matches before falling back to substring matches. Querying `run` picks `fn run(` instead of `fn run_audit(`.
- Duplicate `(file, start, end)` spans are emitted once. If some symbols match and others miss, stdout includes the matched bodies plus `[zing slice] missed '<q>' in <file>` if budget remains, and exits `0`.
- When zero symbols match, `slice` exits `1` and prints up to 25 available symbol hints per file (capped at 1,600 bytes per file).
- `zing slice` has no `--ai` or `--top` flags; passing them exits `2`.

---

## `zing impact` (`blast`)

Maps the blast radius of a symbol, HTTP route, or database table across one workspace and optional sibling repositories. Hits are sorted into five buckets: `DEFINITIONS & ROUTES` (`def`), `SCHEMAS & MIGRATIONS` (`schema`), `CALLERS & REFERENCES` (`caller`), `TESTS` (`test`), and `SPECS & SKILLS` (`spec`).

### Synopsis

```sh
zing impact [--also <dir>...] [-C|--context <0..5>] [--slice] [--max-hits <N>] [--max-bytes <N>] [--ai] [--top <N>] <symbol|route|table> [project_dir]
```

### Common Examples

Check references to a function across the current repo:
```sh
zing impact verify_token
```

Include a sibling API repo and inline each caller's enclosing function body:
```sh
zing impact --also /path/to/api-server --slice /v1/orders
```

Show 2 verbatim context lines around each hit for safe editing:
```sh
zing impact -C 2 user_sessions /path/to/repo
```

Use environment-configured sibling repos with TSV output:
```sh
ZING_IMPACT_REPOS="/path/to/backend:/path/to/web" zing impact --ai --top 30 OrderSync
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `-a, --also <dir>` | none | Repeatable sibling directory to scan concurrently with `[project_dir]`. |
| `-C, --context <N>` | `0` | Verbatim un-trimmed surrounding lines per hit (clamped `0..=5`), merged per file. |
| `--slice` | `false` | Expand each hit to its enclosing symbol body (merged per file). Raises default `--max-bytes` to `4096`. |
| `--max-hits <N>` | `40` | Maximum hits printed in human mode (clamped `5..=500`). |
| `--max-bytes <N>` | `3200` (`4096` with `--slice`) | Hard output byte ceiling in human mode (minimum `512`). |
| `--ai` | `false` | Bucket-sorted TSV output (`bucket`, `file`, `line`, `snippet`) with omission receipt. |
| `--top <N>` | `15` | Max rows in `--ai` mode (`0` shows all rows). |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### Environment Variables

| Variable | Notes |
| :--- | :--- |
| `ZING_IMPACT_REPOS` | Colon-separated extra directories appended to `--also`. On Windows, prefer `--also` so drive letters like `C:\` do not split on `:`. |

### Behavior and Edge Cases

- Search is fixed-string and smart-case (case-insensitive unless the query contains an ASCII uppercase letter). Non-existent roots are skipped silently; valid roots are canonicalized and deduplicated. Multi-root searches run concurrently and prefix display paths with `<root_basename>/`.
- `impact` shells out to `rg` when installed (`--max-filesize=2M`, skipping `.git`, `target`, `node_modules`, `vendor`, `build`, top-level `private/`, `storage/`, `tmp/`, `reports/`, `public/uploads/`, `public/assets/uploads/`, `*.min.js`, and `output.css`). If `rg` is missing or rejects flags, it falls back to a parallel pure-Rust byte scanner (up to 8 threads for 16 or more files) that skips files over 2 MB, NUL-byte binaries in the first 512 bytes, `*.min.js`, `output.css`, and directories `.git`, `target`, `node_modules`, `build`, `.gradle`, `.dart_tool`, `.idea`, `vendor`, `__pycache__`, `.ruff_cache`, plus top-level `private`, `storage`, `tmp`, `reports`, and `public/uploads`.
- In human mode, `CALLERS & REFERENCES` caps at 4 hits per file and summarizes the rest as `(+N more caller line(s) in file)` so one noisy file does not hide other callers. `--ai` mode skips this 4-per-file cap and emits sorted hits up to `--top`.
- With `--slice`, enclosing symbols spanning 60 lines or more fall back to hit line plus or minus 4 lines labeled `(in: <sig>)`. Unenclosed hits also use plus or minus 4 lines. If both `--slice` and `-C` are passed, `--slice` wins.
- Route definitions are recognized by `->get(`, `->post(`, `->put(`, `->delete(`, `router->`, `.route(`, `url ==`, `@get(`, and `@post(` on the matching line.
- `--ai` ignores `--slice`, `-C`, `--max-hits`, and `--max-bytes`. Zero hits emit a single header line with `hits=0 files=0` and exit `0`.
- Exits `0` on success (including zero hits) and `2` on invalid flags, empty query, or no valid search directories.

---

## `zing batch`

Runs up to 32 read-only `zing` queries concurrently in-process under a single fair-share byte budget. It never spawns a shell or script interpreter.

### Synopsis

```sh
zing batch [--max-bytes <N>] [--file <path>] [query1] [query2 ...]
```

### Common Examples

Run a map and an impact lookup together in one call:
```sh
zing batch "map --grep auth src/server.rs" "impact verify_token"
```

Read newline-delimited queries from stdin (comments and optional `zing ` prefixes are ignored):
```sh
zing batch --max-bytes 12000 <<'EOF'
# Discovery pass
zing snap
map --range src/config.rs
diff-context --staged
EOF
```

Load a reusable query list from a file:
```sh
zing batch --file queries.txt
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--max-bytes <N>` | `8192` | Shared UTF-8 byte ceiling across all outputs (minimum `512`). |
| `-f, --file <path>` | none | Read newline-delimited queries from a file when no positional queries are passed. |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### Allowed Commands and Fair-Share Budget

Only these read-only subcommands are accepted: `map` (`outline`), `slice`, `impact` (`blast`), `diff-context` (`diffcontext`), and `snap` (`snapshot`). Any other command (such as `check`, `verify`, `offload`, or arbitrary shell text) is rejected in place with `[batch] rejected non-read-only command '<cmd>'`.

The budget allocator subtracts header overhead first, then grants full output to every query that fits inside the current equal share. Remaining bytes are redistributed evenly across oversized queries (with a floor of 128 bytes per item) and truncated on UTF-8 newline boundaries with a `... [batch capped at XB/YB; re-run item or raise --max-bytes]` footer.

### Behavior and Edge Cases

- Input precedence: positional queries override `--file`, and `--file` overrides `stdin`. Blank lines, `#` comment lines, and a leading `zing ` prefix are stripped.
- Query tokenization supports single quotes, double quotes with backslash escapes, and unquoted backslash escapes. Unbalanced quotes or a trailing backslash fail only that item rather than crashing the batch.
- A single query executes inline; two or more execute concurrently with `std::thread::scope`. Results always print in input order.
- Maximum batch size is 32 queries. There are no `--ai` or `--top` flags on `batch` itself (individual queries like `map --ai` or `impact --ai` can still pass `--ai`).
- Exits `0` if every query exits `0`, `1` if any query fails or is rejected (per-item rejection status `2` collapses into overall exit code `1`), and `2` on batch-level errors (unknown option, empty query list, or over 32 queries).

---

## `zing diff-context` (`diffcontext`)

Wraps `git diff --no-color --no-ext-diff` and annotates every changed hunk with its new-file `L<start>-L<end>` range, enclosing function or class signature from `zing::map`, and right-aligned new-file line numbers.

### Synopsis

```sh
zing diff-context [--staged] [--rev <rev>] [--unified <N>] [--max-lines <N>] [project_dir] [-- <paths...>]
```

### Common Examples

Review unstaged working-tree edits with enclosing signatures:
```sh
zing diff-context
```

Inspect staged changes before committing:
```sh
zing diff-context --staged
```

Compare against a commit or branch with 5 lines of context:
```sh
zing diff-context --rev HEAD~1 -U 5
```

Scope output to specific files in another repository:
```sh
zing diff-context --max-lines 400 /path/to/repo -- src/auth.rs src/router.rs
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--staged, --cached` | `false` | Diff staged index changes. Symbol lookup reads from `git show :<path>` and falls back to the working-tree file. |
| `--rev <rev>` | none | Pass a git revision or range to `git diff`. |
| `-U, --unified <N>` | `3` | Unified context lines per hunk (maximum `20`). |
| `--max-lines <N>` | `280` | Max formatted body lines before omitting remaining hunks (minimum `30`). |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### Behavior and Edge Cases

- The first positional argument that names an existing directory becomes the git working directory (default `.`). Additional positional arguments or anything after `--` are passed to `git diff` as pathspecs.
- Added and context lines carry 5-digit new-file line numbers (`+   15:` and `    14:`); deleted lines show `-     :`. New and deleted files emit `--- <file> (new file) ---` or `--- <file> (deleted file) ---`.
- Enclosing signature resolution picks the last symbol starting at or before the hunk's start line, falling back to git's `@@ ... @@ <ctx>` header text and then `top-level`.
- When output reaches `--max-lines`, remaining hunks are skipped and a footer reports the omitted hunk count.
- A clean diff prints `[zing diff-context] clean (0 diff hunks)` and exits `0`. There are no `--ai` or `--top` flags.
- Exits `0` on success, `1` if `git` fails to launch or exits non-zero, and `2` on invalid or missing options.

---

## See Also

- [[Home]]
- [[Getting Started|Getting-Started]]
- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Checks, Verify, Wait, and Offload|Checks-Verify-Wait-and-Offload]]
- [[Trace Digest and Token Profiling|Trace-Digest-and-Token-Profiling]]
