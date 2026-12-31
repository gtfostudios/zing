# Code, SQL, and Security Audits

`zing` ships three static audit subcommands under the `audit` Cargo feature (enabled in default builds): `code-audit`, `sql-lint`, and `sec-audit`. They run locally without root privileges, return CI-friendly exit codes, and support compact `--ai` TSV output.

Build note: if you compiled with `--no-default-features`, rebuild with `--features audit` to enable all three commands. Otherwise they exit with code `2` and print a disabled-feature error.

## zing code-audit

`zing code-audit` (alias: `codeaudit`) detects your repository's active stacks, scans source files across multiple threads with a per-file cache, optionally merges `ast-grep` structural findings, and checks against a ratchet baseline. It skips comments, string literals, generated artifacts, and test paths for production-only rules.

### Synopsis

```sh
zing code-audit [OPTIONS] [project_dir]
```

### Common Examples

Audit only uncommitted git diff hunks (plus untracked files) in compact agent format:

```sh
zing code-audit --diff --ai .
```

Scan the whole repository, fail on warnings as well as errors, and list every matching line:

```sh
zing code-audit --strict --all .
```

Restrict checks to specific detected stacks and show errors only:

```sh
zing code-audit --stack rust,python --severity error /path/to/repo
```

Capture existing findings into `.agents/audit-baseline.json` so future runs fail only on new issues:

```sh
zing code-audit --write-baseline .
```

Ignore an existing baseline and bypass the per-file TSV cache for a fresh JSON report:

```sh
zing code-audit --no-baseline --no-cache --json .
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--diff` | off | Restrict findings to `git diff --unified=0 HEAD` hunks (expanded by 2 lines before and after each hunk) plus untracked files in full. Falls back to `git diff --unified=0` if `HEAD` fails. |
| `--stack <s1,s2>` | all detected | Comma-separated filter intersected with auto-detected stacks; does not force-enable undetected stacks. |
| `--severity warn\|error` | `warn` | Setting `error` suppresses warning-level findings from output and exit calculations. |
| `--strict` | off | Exit `1` on warnings as well as errors. |
| `--all` | off | Print all hits per rule instead of the default 3 examples per rule. Under `--ai`, sets effective `--top` to `0` if `--top` is omitted. |
| `--json` | off | Emit a single JSON object containing counts, stacks, `baselinedSuppressed`, and `findings[]`. Ignored if `--ai` is also set. |
| `--ai` | off | Emit compact TSV output (`@zing cmd=code-audit ...` and `#findings[shown/total]`). |
| `--top <N>` | `15` (`--ai`) | Cap rows in `--ai` mode (`0` prints all rows). |
| `--baseline <file>` | `.agents/audit-baseline.json` | Custom path for reading or writing the ratchet baseline JSON file. |
| `--write-baseline` | off | Save fingerprints of all current findings to the baseline file and exit `0` without evaluating pass/fail. |
| `--no-baseline` | off | Ignore any existing baseline file during this run. |
| `--no-cache` | off | Bypass the per-file TSV cache. Also enabled by `ZING_NO_CACHE=1`, `true`, or `yes`. |
| `--include-scaffolding` | off | Include optional Flutter native runner scaffolding directories (`ios/Runner/`, `macos/Runner/`, `linux/runner/`, `windows/runner/`, etc.) and detected scaffolding stacks. |
| `[project_dir]` | `.` | Target directory to audit. |

### Supported Stacks and Rule IDs

Stack detection is shared with `zing env-audit`. Although `env-audit` can also label `php-laravel`, `php-symfony`, `java`, and `kotlin-jvm`, the built-in checks in `code-audit` fire only for the stack keys listed below. When `sgconfig.yml`, `sgconfig.yaml`, `.agents/ast-grep/sgconfig.yml`, or `.agents/ast-grep/sgconfig.yaml` exists, `code-audit` also invokes `ast-grep scan -c <config> --json=compact` (passing changed files explicitly in `--diff` mode when there are 200 or fewer candidates). If `ast-grep` is missing or fails, that pass is silently skipped.

| Stack Key | File Types | Rule IDs and Checks |
| :--- | :--- | :--- |
| `php` | `.php`, `.phtml` | `PHP001` (warn): missing `declare(strict_types=1);` in first 25 lines of class/namespace file (skips tests, `Views/`, `views/`, `config/`). `PHP002` (warn): `json_decode()` without `JSON_THROW_ON_ERROR`. `PHP003` (error): unescaped `$_GET`/`$_POST` in `echo`, `<?=`, or `->query(`. |
| `sql-database` | `.sql` | `SQL001` (error): `ENGINE=MyISAM` or `CHARSET=latin1`. `SQL002` (error): `FLOAT`/`DOUBLE` on financial columns (`price`, `amount`, `balance`, `cost`, `fee`, `payout`, `revenue`). |
| `rust` | `.rs` | `RUST001` (warn, prod): `.unwrap()`. `RUST002` (error): `unsafe {` or `unsafe fn` without `SAFETY:` in preceding 5 lines or same line. `RUST003` (error, prod): `MutexGuard` from `let ... .lock()` potentially held across `.await` (ignores inline chained drops and sibling `else` branches). |
| `go` | `.go` | `GO001` (error, prod): `http.ListenAndServe` / `http.ListenAndServeTLS`. `GO002` (warn, prod): `http.Get`, `http.Post`, or `http.DefaultClient`. `GO003` (warn, prod): `fmt.Errorf` formatting `err)` with `%v`/`%s` instead of `%w`. |
| `python` | `.py` | `PY001` (error): `datetime.utcnow()` or `datetime.utcfromtimestamp()`. `PY002` (error, prod): `shell=True` or `os.system(`. `PY003` (warn): bare `except:`. |
| `cpp` | `.c`, `.cc`, `.cpp`, `.h`, `.hpp` | `CPP001` (error): `strcpy(`, `strcat(`, `sprintf(`, or `gets(`. `CPP002` (warn, prod, non-`.c`): raw `= new ` or `delete ` (ignores `= delete`). |
| `flutter-dart` | `.dart` | `FLUT001` (error): deprecated `WillPopScope`. `FLUT002` (warn): `MediaQuery.of(` reading `.size`, `.padding`, `.viewInsets`, or `.viewPadding`. |
| `android` | `.kt`, `.java` | `AND001` (error, prod): `GlobalScope.launch`, `GlobalScope.async`, or `.fallbackToDestructiveMigration()`. `AND002` (warn): `UnusedMaterial3ScaffoldPaddingParameter`. `AND003` (warn): `BackHandler(enabled = true)` or `BackHandler {`. |
| `android-tv` | `AndroidManifest.xml` | `TV001` (warn): `android.software.leanback` declared without `android:banner`. |
| `android-auto` | `.kt`, `.java` | `AUTO001` (warn): hardcoded `.setMaxItems(6)`. |
| `swift` | `.swift` | `SWIFT001` (warn): `: ObservableObject`, `@Published `, or `@StateObject `. `SWIFT002` (warn, prod): `Task.detached` or `try! `. |
| `web-bun`, `web-spa` | `.ts`, `.tsx`, `.js`, `.jsx`, `.css`, `.html` | `WEB001` (warn): `<div ` or `<span ` with `onClick=`/`onclick=` missing `role=` and `tabindex=`. `WEB002` (error): `dangerouslySetInnerHTML` or `.innerHTML =`. `WEB003` (warn): `100vh` when the file does not mention `100dvh`. |
| `web-spa` (extra) | `.ts`, `.tsx`, `.js`, `.jsx`, `.css`, `.html` | `REACT001` (warn): `fetch(` or `axios.` within 8 lines after `useEffect(` in a file lacking `AbortController`. `REACT002` (warn, prod, `.ts`/`.tsx`): `: any` or ` as any`. |
| `shell-systemd` | `.sh`, `.service` | `SH001` (warn): Bash script (mentions `bash` in first 15 lines) missing `pipefail`. `SH002` (warn): `local var=$(...)` or `export var=$(...)`. `SYS001` (warn): `[Service]` unit missing `NoNewPrivileges=true` or `ProtectSystem=`. |
| `apache-isolation` | `.conf` | `OPS001` (error): `chmod 777` or `www-data ALL=`. |

`php-laravel` and `php-symfony` projects do not trigger the `php` rule key checks unless `php` itself is in the detected stack set. Similarly, `AND001` to `AND003` require the `android` stack key, not `kotlin-jvm` or `java`.

### Baseline Workflow and Inline Ignores

Running `zing code-audit --write-baseline .` writes `.agents/audit-baseline.json` (or the path given to `--baseline`) with `schemaVersion: 1` and a sorted `fingerprints` array. Each fingerprint has the form:

```text
<rule_id>|<rel_path>|<whitespace-normalized snippet capped at 120 chars>
```

Because fingerprints exclude line numbers, inserting lines above legacy code does not break suppression. Modifying the flagged line itself changes its snippet and re-enables the finding.

To suppress a specific line inline, add `code-audit: ignore`, `code-audit:ignore`, `// nolint`, or `# noqa` on that line.

### Behavior and Edge Cases

File enumeration prefers `rg --files --no-messages` for `.gitignore` awareness and falls back to a standard directory walk (depth cap 10, 40,000 file cap). Files over 1,500,000 bytes are skipped, as are generated suffixes (`.min.js`, `.min.css`, `.g.dart`, `.freezed.dart`, `.gr.dart`, `.pb.go`, `.pb.cc`, `.pb.h`, `.lock`, `package-lock.json`, and `*_generated.*`).

The per-file TSV cache lives in your platform user cache directory (`$ZING_CACHE_DIR`, `%LOCALAPPDATA%\zing\cache`, `$XDG_CACHE_HOME/zing`, `~/Library/Caches/zing`, or `~/.cache/zing`) as `code-audit-<hash>.tsv`. It is keyed by canonical repo path, active stacks, and `--include-scaffolding`, and automatically invalidates if the `zing` binary's modification time or size changes. Each file is always scanned in full when populating the cache so entries work across both workspace and `--diff` runs.

Production-only checks (`prod`) skip files under `tests/`, `test/`, `__tests__/`, plus common test filename conventions (`_test.go`, `_test.rs`, `_test.dart`, `_test.py`, `test_*`, `*test.kt`, `*tests.swift`, `*.test.*`, `*.spec.*`). In Rust files, once a line starts with `#[cfg(test)]`, all remaining lines in that file are treated as test code.

Exit codes: `0` when clean, when only warnings exist without `--strict`, or after `--write-baseline` succeeds; `1` when errors exist, when warnings exist with `--strict`, or when baseline writing fails; `2` for invalid flags or a missing target directory.

---

## zing sql-lint

`zing sql-lint` (alias: `sqllint`) checks SQL files and Kotlin Room schema files for `snake_case` naming, legacy MariaDB/MySQL engines and charsets, approximate floating-point money columns, and standalone index prefixes.

### Synopsis

```sh
zing sql-lint [OPTIONS] <file...>
```

### Common Examples

Lint MariaDB migrations with automatic dialect detection:

```sh
zing sql-lint migrations/001_init.sql migrations/002_billing.sql
```

Force the SQLite dialect (accepts `room` as an alias) and fail on warnings:

```sh
zing sql-lint --dialect sqlite --strict db/schema.sql
```

Force MariaDB rules (accepts `mysql` as an alias) in compact `--ai` mode:

```sh
zing sql-lint --dialect mariadb --ai --top 20 migrations/*.sql
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `-d, --dialect auto\|mariadb\|sqlite` | `auto` | `mysql` aliases `mariadb`; `room` aliases `sqlite`. |
| `--strict` | off | Exit `1` on warnings as well as errors. |
| `--ai` | off | Emit compact TSV output (`@zing cmd=sql-lint ...` and `#findings[shown/total]`). |
| `--top <N>` | `15` (`--ai`) | Cap rows in `--ai` mode (`0` prints all rows). |
| `<file...>` | required | One or more SQL or migration file paths. |

### Dialect Detection and Exact Checks

When `--dialect auto` is active, `sql-lint` selects `sqlite` if the file extension is `.kt` or `.kts`, or if lowercased file content contains `pragma `, `rusqlite`, `sqlite`, or `@entity(`. Otherwise it selects `mariadb`.

| Check | Scope | Severity | Rule |
| :--- | :--- | :--- | :--- |
| Forbidden engine | all lines | `ERROR` | Rejects `ENGINE=MYISAM` and `ENGINE = MYISAM` (use `ENGINE=InnoDB`). |
| Forbidden collation | all lines | `ERROR` | Rejects `UTF8MB4_0900_AI_CI` (use `utf8mb4_unicode_ci`). |
| Forbidden charset | all lines | `ERROR` | Rejects `latin1` and legacy 3-byte `utf8` (use `utf8mb4`). |
| Table naming | `CREATE TABLE`, `ALTER TABLE` | `ERROR` | Table name must be ASCII `snake_case` (lowercase start, no trailing `_`, no `__`). |
| Column naming | `CREATE TABLE` body, `ADD COLUMN` | `ERROR` | Column name must be ASCII `snake_case`. |
| Monetary column type | `CREATE TABLE` body, `ADD COLUMN` | `ERROR` | Rejects ` FLOAT` or ` DOUBLE` on columns containing `price`, `amount`, `cost`, `balance`, `subtotal`, or `_`-delimited words `fee`, `tax`, or `total` (use `DECIMAL(p,s)`). |
| Inline key naming | `CREATE TABLE` body | `ERROR` | Names on `INDEX`, `KEY`, `UNIQUE [KEY\|INDEX]`, and `CONSTRAINT` lines must be `snake_case`. |
| Standalone index naming | `CREATE [UNIQUE] INDEX` | `ERROR` | Index name must be `snake_case`. |
| Standalone index prefix | `CREATE [UNIQUE] INDEX` | `WARN` | Non-unique indexes should start with `idx_`. Unique indexes should start with `uq_` (or `idx_`). |
| MariaDB table footer | `CREATE TABLE` (`mariadb` only) | `WARN` | Warns if the block lacks `INNODB` or lacks `UTF8MB4_UNICODE_CI`. Skipped for `sqlite`. |

### Behavior and Edge Cases

Comments starting with `--` or `//` are ignored. Identifiers containing `$`, `{`, or `}` (template variables) or matching SQL keywords are skipped. Schema prefixes such as `` `db`.`table` `` are stripped down to the table name before checking `snake_case`.

Current scope limits to note: `sql-lint` does not yet enforce SQLite `WAL` mode, SQLite `STRICT` table declarations, `idx_`/`uq_` prefixes inside `CREATE TABLE` bodies, or ESR (Equality, Sort, Range) composite index column ordering. It also does not have a `--json` flag; use `--ai` for structured output.

Human output prints `PASS <file>`, `PASS <file> (<W> warnings)`, `FAIL <file> (<E> errors, <W> warnings)`, or `FAIL <file>: <read error>`, followed by indented `L<line> [ERROR|WARN] <message>` lines. Exit codes: `0` when passing (warnings allowed without `--strict`), `1` on errors, unreadable files, or warnings with `--strict`, `2` on invalid flags or no files given.

---

## zing sec-audit

`zing sec-audit` (alias: `secaudit`) fans out independent read-only security scanners in parallel threads without requiring `sudo`. Missing external scanners are reported as `SKIP` rather than failing the run.

### Synopsis

```sh
zing sec-audit [OPTIONS] [project_dir]
```

### Common Examples

Run all available scanners in parallel on the current directory:

```sh
zing sec-audit .
```

Scan only git-tracked uncommitted changes for secrets plus dependency advisories, emitting compact TSV:

```sh
zing sec-audit --diff --ai .
```

Pass a custom static route/security probe command and fail on warnings as well as failures:

```sh
zing sec-audit --probe-cmd "my-app routes --check-auth" --strict /path/to/repo
```

Enable the repo-configured `guest_probe_cmd` from `.zing.toml` and emit JSON:

```sh
zing sec-audit --guest-probe --json .
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--diff` | off | Switches `gitleaks` from `detect --no-git` to `protect` when `.git` exists in `project_dir`. |
| `--probe-cmd <cmd>` | `.zing.toml` `probe_cmd` | Overrides `probe_cmd` from `.zing.toml`. Runs via `sh -c <cmd>` inside `project_dir`. |
| `--guest-probe` | off | Enables `guest_probe_cmd` from `.zing.toml` (there is no CLI flag to override the command string itself). |
| `--strict` | off | Exit `1` on `WARN` statuses as well as `FAIL`. |
| `--json` | off | Emit JSON summary and `checks[]` array. Ignored if `--ai` is also set. |
| `--ai` | off | Emit compact TSV with `#checks[shown/total]` and optional `#details[shown/total]`. |
| `--top <N>` | `15` (`--ai`) | Cap rows per section in `--ai` mode (`0` prints all rows). |
| `[project_dir]` | `.` | Target project directory. |

### Parallel Scanners

`sec-audit` resolves external binaries on `PATH`, then falls back to `~/.local/bin`, `~/.cargo/bin`, `~/.bun/bin`, `/usr/local/bin`, `/usr/bin`, and `/usr/sbin` so non-login shells still find user-installed tools. Results are always sorted in the deterministic order below:

| Check ID | Label | External Tool / Trigger | Behavior |
| :--- | :--- | :--- | :--- |
| `secrets` | `secrets` | `gitleaks` | Always passes `--no-banner --redact --log-level error` so secret values never reach logs or agent context. Uses `protect` with `--diff` when `.git` exists, else `detect --no-git`. |
| `deps_osv` | `deps (osv)` | `osv-scanner` | Runs `osv-scanner scan source -r --format json <dir>`. Exit `128` or `"No package sources found"` reports `SKIP`. Exit `1` reports `FAIL` with up to 6 `GHSA-`/`CVE-`/`RUSTSEC-`/`PYSEC-` IDs. |
| `deps_rust` | `deps (rustsec)` | `cargo-audit` | Runs `cargo-audit audit --file <dir>/Cargo.lock --color never` only when `Cargo.lock` exists and `cargo-deny` is not already covering a `deny.toml`. |
| `policy_rust` | `policy (deny)` | `cargo-deny` | Runs `cargo-deny --color never check advisories` only when `deny.toml` exists in `project_dir`. |
| `routes_static` | `routes (static)` | `--probe-cmd` or `.zing.toml` `probe_cmd` | Executed via `sh -c` in `project_dir`. First stdout line becomes `summary`; next 5 lines become `details`. |
| `routes_guest` | `auth (guest)` | `--guest-probe` + `.zing.toml` `guest_probe_cmd` | Executed via `sh -c` in `project_dir`. Same stdout parsing as `routes_static`. |

### `.zing.toml` Configuration

Configure project-specific probes without flags (see [[Configuration and AI Output|Configuration-and-AI-Output]] for the full file schema):

```toml
probe_cmd = "my-framework probe --static"
guest_probe_cmd = "my-framework probe --all --role guest"
```

### Behavior and Edge Cases

Scanner execution errors (for example, failing to spawn a binary) record `WARN` rather than `FAIL`, so default runs without `--strict` exit `0`. Non-zero exits from `gitleaks`, `osv-scanner` (exit `1`), `cargo-audit`, `cargo-deny`, or custom probes record `FAIL`.

`--no-telemetry` is accepted as a harmless no-op flag for CLI compatibility.

Exit codes: `0` when zero `FAIL` results (and zero `WARN` results if `--strict` is set), `1` on `FAIL` (or `WARN` with `--strict`), `2` on invalid flags or missing directory.

## See Also

- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Checks, Verify, Wait, and Offload|Checks-Verify-Wait-and-Offload]]
- [[PHP and Flutter Helpers|PHP-and-Flutter-Helpers]]
- [[Plugins, Env Audit, and Skills|Plugins-Env-Audit-and-Skills]]
- [[Troubleshooting and FAQ|Troubleshooting-and-FAQ]]
