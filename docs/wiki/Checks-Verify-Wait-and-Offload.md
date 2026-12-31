# Checks, Verify, Wait, and Offload

Four execution commands for running verification gates, waiting on services, and offloading heavy builds: `zing check` (alias `checks`), `zing verify`, `zing wait`, and `zing offload`. All four belong to the default `core` Cargo feature; binaries built without `--features core` print a rebuild hint and exit `2`.

---

## `zing check` (`checks`)

Runs shell commands concurrently via `sh -c`, discards output from passing commands, and folds ANSI codes, progress spinners, and repeated diagnostics on failures into a bounded report.

### Synopsis

```sh
zing check [--max-bytes <N>] [--max-lines <N>] [--raw] [--ai] [--top <N>] <cmd1> [cmd2 ...]
```

### Common Examples

Run build and lint checks in parallel:
```sh
zing check "cargo check --quiet" "cargo test --quiet" "cargo clippy -- -D warnings"
```

Keep raw compiler output when debugging a tricky error:
```sh
zing check --raw --max-lines 80 "cargo test --lib"
```

Emit compact TSV pass/fail output for scripts or agents:
```sh
zing check --ai "php -l src/index.php" "zing sql-lint db/001.sql"
```

Raise the total output cap when several commands fail at once:
```sh
zing check --max-bytes 12000 "make lint" "make test"
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--max-bytes <N>` | `4096` | Total UTF-8 byte ceiling across all outputs in human mode (minimum `256`). |
| `--max-lines <N>` | `30` | Max diagnostic lines per failing command (minimum `5`). |
| `--raw` | `false` | Skip progress folding and deduplication; print the first `--max-lines` lines per failure. |
| `--ai` | `false` | TSV mode with `@zing cmd=check`, `#checks[shown/total]`, and `#errors[shown/total]` on failure. |
| `--top <N>` | `15` | Max rows in `--ai` mode (`0` shows all rows). |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### Behavior and Edge Cases

- Every command runs in its own thread, and results print in the original argument order. Passing commands print `PASS (<ms>ms) <cmd>`. Failing commands print `FAIL [<code>] (<ms>ms) <cmd>` with stderr followed by stdout.
- Folding strips ANSI CSI/OSC escape codes and collapses `\r` spinner overwrites to the last non-empty segment. It drops blank lines and boilerplate from Cargo, Go, Gradle, CMake, and pytest (`Compiling `, `Checking `, `Downloading `, `test ... ok`, `UP-TO-DATE`, ` PASSED`, and similar lines).
- When a failure contains high-priority markers (`error`, `error[`, `fail`, `failed`, `panic`, `panicked at`, `traceback `, `assertionerror`, `exception:`, `fatal:`, `warning:`, `--> `, `E   `, or `file.ext:12:`), folding keeps each marker plus up to 3 trailing context lines and drops the rest. Identical trimmed lines are deduplicated with `(xN)`.
- In human mode, if combined output exceeds `--max-bytes`, `check` writes the full output to `<temp_dir>/zing-check-<pid>.log` and emits a 50/50 head-and-tail UTF-8-safe truncation referencing that spill log. `--ai` mode does not apply `--max-bytes` or write a spill file; it bounds output via `--top` and fixed column widths (96 chars for `cmd` and `detail`/`msg`).
- Unknown flags are intentionally treated as command strings so commands starting with `-` pass through. Check typos carefully when invoking flags.
- Spawning uses `sh -c`. On Windows without `sh` on `PATH`, commands fail with `spawn error`.
- Exits `0` if every command succeeds, `1` if any command fails, panics, or fails to spawn, and `2` when no commands are passed or a flag value is invalid.

---

## `zing verify`

Detects changed (or all tracked) files via git, maps extensions to `.zing.toml` commands or built-in defaults, deduplicates the command list, and runs everything through `zing check`.

### Synopsis

```sh
zing verify [--diff | --all] [--raw] [--max-bytes <N>] [--ai] [--top <N>] [dir]
```

### Common Examples

Run checks mapped to current git working-tree changes:
```sh
zing verify --diff
```

Verify every git-tracked file in a repository:
```sh
zing verify --all /path/to/repo
```

Emit a compact agent scorecard:
```sh
zing verify --diff --ai
```

Show unfiltered failure output with a larger byte ceiling:
```sh
zing verify --diff --raw --max-bytes 8192
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--diff` | `true` | Inspect `git -C <dir> status --porcelain -uall` (skips deleted files; uses destination path on renames). |
| `--all` | `false` | Inspect all files returned by `git -C <dir> ls-files`. |
| `--raw` | `false` | Forwarded to `zing check`. |
| `--max-bytes <N>` | `4096` | Forwarded to `zing check` (minimum `256`). |
| `--ai` | `false` | Forwarded to `zing check` with `cmd=verify`, `mode=`, and `files=` header scalars. |
| `--top <N>` | `15` | Forwarded to `zing check` (`0` shows all rows). |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### File Buckets and Zero-Config Defaults

Each file matches the first applicable bucket below. Default commands apply only when the corresponding `[verify]` list in `.zing.toml` (or user config) is empty:

| Bucket | Match Rule | Config Key | Zero-Config Default |
| :--- | :--- | :--- | :--- |
| `skill` | Ends with `SKILL.md` (case-sensitive) | `[verify].skill` (`verify_skill`) | `zing skill-audit --strict --telegraphic {files}` |
| `phtml` | `.phtml` | `[verify].phtml` (`verify_phtml`) | `php -l` (first 12 files) + `zing code-audit --diff .` |
| `php` | `.php` | `[verify].php` (`verify_php`) | `php -l` (first 12 files) + `zing code-audit --diff .` |
| `rust` | `.rs` or `Cargo.toml` | `[verify].rust` (`verify_rust`) | `cargo check --quiet` + `cargo test --quiet` (if `<dir>/Cargo.toml` exists), else `zing code-audit --diff .` |
| `sql` | `.sql` | `[verify].sql` (`verify_sql`) | `zing sql-lint {files}` |
| `js` | `.js`, `.ts`, `.jsx`, `.tsx`, `.css` | `[verify].js` (`verify_js`) | `zing code-audit --diff .` |

Example `.zing.toml` override (`{files}` expands to shell-quoted paths):

```toml
public = true

[verify]
always = ["cargo fmt --check"]
php = ["php -l {files}", "zing code-audit --diff ."]
rust = ["cargo check --quiet", "cargo test --quiet"]
```

### Behavior and Edge Cases

- When `Cargo.toml` changes and `<user_config_dir>/libs.toml` exists, `verify` appends `zing libs check --public .` (if `public = true`) or `zing libs check .`.
- Multi-file `php -l 'a.php' 'b.php'` commands are automatically rewritten into `for f in ...; do php -l "$f" || exit 1; done` because PHP CLI only lints one file per invocation.
- Default `php` and `phtml` lints only cover the first 12 files per bucket. Define `[verify].php` with `{files}` to lint larger batches.
- When `[dir]` is not `.`, every command is wrapped as `cd '<dir>' && <cmd>`.
- Non-git directories yield zero discovered files because git failures are swallowed silently.
- `verify` does not accept `--max-lines`; it inherits `zing check`'s default of 30 lines per failure.
- When no files changed (and `[verify].always` is empty) or no changed files match a rule, `verify` prints a short notice (or a 1-line `--ai` header with `total=0`) and exits `0`.
- Exits `0` on pass or nothing to run, `1` if any check fails, and `2` on invalid flags.

---

## `zing wait`

Polls a TCP port or plain HTTP URL with exponential backoff until ready or timed out. Built on Rust's standard library to replace `sleep` loops.

### Synopsis

```sh
zing wait <--tcp host:port | --http http://url> [--expect 200|2xx|3xx] [--timeout <sec>] [--interval-ms <ms>]
```

### Common Examples

Wait for a local database TCP socket to accept connections:
```sh
zing wait --tcp 127.0.0.1:5432 --timeout 15
```

Wait for an HTTP health endpoint to return any 2xx status:
```sh
zing wait --http http://127.0.0.1:8080/health --expect 2xx --timeout 20
```

Wait for an IPv6 loopback endpoint with a custom initial poll interval:
```sh
zing wait --http http://[::1]:8080/ready --expect 200 --interval-ms 50
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--tcp <host:port>` | none | Attempt a TCP connect with `min(remaining, 1500ms)` timeout. |
| `--http <http://url>` | none | Send `GET <path> HTTP/1.1` with `Connection: close` and check the response status line. |
| `--expect <code\|class>` | `200` | Case-insensitive: `2xx` (`200..=299`), `3xx` (`300..=399`), `ok` or `any` (`200..=399`), or exact status code. |
| `--timeout <sec>` | `10` | Total wall-clock timeout in seconds (clamped `1..=300`). |
| `--interval-ms <ms>` | `25` | Initial sleep between failed probes in milliseconds (clamped `10..=2000`). |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### Behavior and Edge Cases

- Backoff doubles after each failed probe and caps at `250` ms. Note one quirk: setting `--interval-ms` above `250` (for example `1000`) sleeps `1000` ms after the first failure, then clamps down to `250` ms on subsequent attempts.
- Only plain `http://` URLs are supported because `zing` carries zero TLS crates. Passing `https://` records `only http:// URLs are supported (no TLS crate in zero-dep zing)` and retries until `--timeout` expires, exiting `1` instead of failing fast with `2`.
- HTTP reads only the first 256 bytes of the response to parse the status line.
- Unrecognized `--expect` strings silently fall back to checking status `200`.
- If both `--tcp` and `--http` are passed, the last one wins.
- Output is `READY (<ms>ms) <target>` (with `(HTTP <code>)` for HTTP) or `TIMEOUT (<ms>ms) <target>: <last_err>`. There are no `--ai` or `--top` flags.
- Exits `0` when ready, `1` on timeout, and `2` on missing or invalid options.

---

## `zing offload`

Syncs a project over `rsync` to a configured remote SSH build host, runs the build under `nice -n 10`, optionally pulls requested artifacts back, and falls back to running locally when offline or unconfigured. Contains zero hardcoded hosts, IPs, or usernames.

### Synopsis

```sh
zing offload [--local] [--dry-run] [--raw] [--cmd <shell>] [--pull <rel>] [--target <name>] [dir]
```

### Common Examples

Preview mode, remote path, command, and excludes without connecting:
```sh
zing offload --dry-run
```

Run a remote release build and pull back the compiled binary:
```sh
zing offload --cmd "cargo build --release" --pull target/release/myapp
```

Force the same build locally without touching SSH:
```sh
zing offload --local --cmd "cargo test --quiet"
```

Build a repo directory under a custom remote folder name with raw failure logs:
```sh
zing offload --target demo-app --raw /path/to/repo
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--local` | `false` | Skip SSH/rsync and run the build command locally. |
| `--dry-run` | `false` | Print resolved mode, remote path, env prefix, command, excludes, and pull list without running. |
| `--raw` | `false` | Skip `zing check`-style folding on failure output (default folds to 30 lines). |
| `--cmd <shell>` | auto-detected | Override the build command. |
| `--pull <rel>` | none | Repeatable relative artifact path to `rsync` back after a successful remote build. |
| `--target <name>` | directory basename | Override the remote subdirectory name under `remote_root`. |
| `-h, --help` | none | Print usage to stderr and exit `0`. |

### Configuration and Environment Precedence

Later layers override earlier ones:

1. `<user_config_dir>/config.toml` (`~/.config/zing/config.toml` on Linux, `~/Library/Application Support/zing/config.toml` on macOS, `%APPDATA%\zing\config.toml` on Windows, or `$ZING_CONFIG_DIR`).
2. `<user_config_dir>/offload.toml` (defaults to the `[offload]` section).
3. `<dir>/.zing.toml`.
4. Environment variables: `ZING_OFFLOAD_HOST`, `ZING_OFFLOAD_ROOT`, and `ZING_OFFLOAD_ENV_PREFIX`.

Example `~/.config/zing/offload.toml`:

```toml
host = "builder@buildbox.example.com"
remote_root = "/srv/offload"
env_prefix = "PATH=\"$HOME/.cargo/bin:$PATH\""
cargo_jobs = 16
gradle_workers = 8
extra_excludes = ["dist/", "*.log"]
```

All `[offload]` keys also work flat as `offload_<key>` (aliases: `remote_root` or `offload_root`, `cmd` or `default_cmd` or `offload_cmd`, `pull` or `pull_paths` or `offload_pull`, `extra_excludes` or `offload_excludes`).

### Mandatory Excludes and Default Commands

These 15 `rsync` excludes are always applied and cannot be removed by config:

`.git/`, `target/`, `build/`, `.gradle/`, `.dart_tool/`, `node_modules/`, `private/`, `config/config.php`, `.env`, `.env.*`, `*.jks`, `*.keystore`, `keystore.properties`, `*.p12`, `*.pem`.

When neither `--cmd` nor `offload.cmd` is set, `offload` checks the project root in order:

- `Cargo.toml`: `cargo build --release` (appending ` -j <cargo_jobs>` if set).
- `build.gradle.kts` or `build.gradle`: `./gradlew assembleDebug` (appending ` --max-workers=<gradle_workers>` if set).
- `pubspec.yaml`: `flutter build apk`.
- Otherwise: `echo 'no default build file detected; pass --cmd'`.

### Behavior and Edge Cases

- Sync runs `rsync -az --delete` to `<host>:<remote_root>/<target>/`. Files on the remote copy that do not exist locally (and are not excluded) are deleted, so keep `remote_root` dedicated to offload builds.
- SSH always uses `-o BatchMode=yes`, requiring key-based authentication without interactive prompts. The reachability check uses `ConnectTimeout=2`.
- `--dry-run` skips the SSH reachability check and prints `mode=REMOTE` whenever both `host` and `remote_root` are configured.
- Local fallback triggers automatically when `--local` is passed, `host` or `remote_root` is missing, or the 2-second SSH probe fails.
- `env_prefix` is exported before the remote command because non-interactive SSH skips `.bashrc`.
- Pull-back runs only after a remote build succeeds and creates missing local parent directories. A failed artifact pull prints `OFFLOAD WARN: failed pulling artifact <rel>` and still exits `0`.
- There are no `--ai`, `--top`, `--max-lines`, or `--max-bytes` flags on `offload`.
- Exits `0` on success or `--dry-run`, `1` on `mkdir`, `rsync`, or build failure, and `2` on invalid or missing options.

---

## See Also

- [[Home]]
- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Code Navigation and Batch|Code-Navigation-and-Batch]]
- [[Code, SQL, and Security Audits|Code-SQL-and-Security-Audits]]
- [[Library Registry CLI|Library-Registry-CLI]]
- [[Troubleshooting and FAQ|Troubleshooting-and-FAQ]]
