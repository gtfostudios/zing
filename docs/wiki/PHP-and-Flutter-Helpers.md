# PHP and Flutter Helpers

`zing` includes two stack-specific helper commands guarded by their own default-enabled Cargo features: `zing php` (`--features php`) for PHP OOP symbol indexing and anti-reinvention checks, and `zing flutter-audit` (`--features flutter`) for static Flutter/Dart UI and layout checks.

Build note: if you compiled with `--no-default-features`, enable `--features php` and/or `--features flutter` explicitly. Calling a disabled subcommand exits with code `2`.

## zing php

`zing php` scans `app/Core/`, `app/Middleware/`, and `app/Services/` directly in Rust with zero PHP runtime boot. It builds a JSON symbol registry, searches docblock tags and signatures, inspects individual classes or methods, and flags raw PHP calls that bypass canonical app helpers.

Unlike most other `zing` commands, `zing php` does not implement `--ai` or `--top`. Use `--json` when calling it from scripts or tools.

### Synopsis

```sh
zing php <registry|list|search|get|check> [OPTIONS] [ARGS]
```

Subcommand aliases: `registry` (`index`, `build`), `list` (`ls`), `search` (`find`, `q`), `get` (`show`, `info`), `check` (`lint`).

### Common Examples

Regenerate `docs/php-registry.json` from the current PHP workspace:

```sh
zing php registry
```

List core, helper, and middleware symbols filtered to one category:

```sh
zing php list --cat storage
```

Search by keyword or replaced PHP builtin (matches `@wa-replaces` docblock annotations):

```sh
zing php search move_uploaded_file
```

Inspect one class, method, or global helper with line numbers and guardrails:

```sh
zing php get FileStore::storeUpload
```

Check staged PHP hunks for raw anti-patterns and fail on warnings as well as errors:

```sh
zing php check --staged --strict
```

### Subcommands and Options

| Subcommand | Options | Notes |
| :--- | :--- | :--- |
| `registry` | `[--root <dir>] [--out <path>] [--quiet\|-q] [<root>]` | Writes `docs/php-registry.json` (or `--out`) with `schema_version: 1`. First positional arg sets root if `--root` is omitted. |
| `list` | `[--root <dir>] [--cat\|--category <cat>] [--scope <scope>] [--json]` | Default `--scope` is `default` (`core` + `helper` + `middleware`; excludes `service` unless `--scope services` or `--scope all`). Text output truncates summaries at 92 chars and shows up to 10 method names per class. |
| `search` | `[--root <dir>] [--scope <scope>] [--limit\|-n <N>] [--json] <query...>` | Default `--scope` is `all`. Default `--limit` is `15` (clamped `1..=100`). All terms must match (`AND` semantics). |
| `get` | `[--root <dir>] [--json] <Class\|Class::method\|function>` | Strips leading `\` and trailing `()`. Case-insensitive match on short name or FQCN. |
| `check` | `[--diff \| --staged\|--cached] [--root <dir>] [--strict] [--json] [paths...]` | Scans git-added PHP lines (`--diff`/`--staged`), explicit files/dirs, or defaults to `app/Controllers`, `app/Services`, `app/Models`. |

Valid `--scope` values are `default` (`core`, `helper`, `middleware`), `core`, `helper`/`helpers`, `middleware`, `service`/`services`, and `all`. When `--root` is omitted, `zing php` uses the current directory if `app/Core`, `app/Services`, or `src` exists, otherwise `.`.

### Workspace Layout and Docblock Tags

`zing php` walks three directories relative to `--root`:

| Directory | Assigned `scope` | Scan Behavior |
| :--- | :--- | :--- |
| `app/Core/` | `core` (`helper` for `app/Core/helpers.php`) | Skips `app/Core/Components/`. Global functions in `helpers.php` are recorded as `kind: "function"`. |
| `app/Middleware/` | `middleware` | Indexes `class`, `interface`, `trait`, and `enum` declarations. |
| `app/Services/` | `service` | Same type declarations; excluded from `list` default scope, included in `search` default scope. |

Only `public` methods are indexed (excluding `__*` magic methods), except on `App\Core\Controller` where `protected` methods are also included. Method and function signatures collect up to 19 lines.

Supported docblock tags on classes, methods, and global helpers:

```php
/**
 * Safe atomic filesystem and upload helper.
 * @wa-category storage
 * @wa-replaces move_uploaded_file, $_FILES, ZipArchive::extractTo
 * @wa-avoid Never trust client filename extensions.
 */
```

If `@wa-category` is omitted, `zing php` infers a category from the symbol name, path, or scope (`cache`, `storage`, `http`, `security`, `media`, `dates`, `json`, `format`, `html`, `validation`, `process`, `queue`, `db`, `routing`, `mail`, `logging`, `middleware`, `service`, or `core`).

### JSON Registry Format (`schema_version: 1`)

`zing php registry`, `zing php list --json`, and `zing php get --json` emit this envelope:

```json
{
  "schema_version": 1,
  "symbols": [
    {
      "scope": "core",
      "kind": "class",
      "name": "FileStore",
      "fqcn": "App\\Core\\FileStore",
      "file": "app/Core/FileStore.php",
      "line": 12,
      "category": "storage",
      "summary": "Safe atomic filesystem and upload helper.",
      "replaces": ["move_uploaded_file", "ZipArchive::extractTo"],
      "avoid": ["Never trust client filename extensions."],
      "methods": [
        {
          "name": "storeUpload",
          "visibility": "public",
          "static": true,
          "line": 48,
          "signature": "public static function storeUpload(array $file): string",
          "summary": "Validate and persist an uploaded file.",
          "replaces": ["move_uploaded_file"],
          "avoid": []
        }
      ]
    }
  ]
}
```

Global functions in `app/Core/helpers.php` include a `"signature"` field on the symbol object and an empty `"methods"` array.

`zing php search --json` emits a flat JSON array of hits (not the `schema_version` envelope), each with `symbol`, `scope`, `category`, `file`, `line`, `signature`, `summary`, `replaces`, `avoid`, and `score`. Ranking boosts `core` and `helper` hits by `+35`, `middleware` by `+20`, and method hits by `+5`.

### Anti-Reinvention Rules (`zing php check`)

`zing php check` scans only `.php` files and skips `app/Core/` (the canonical helper implementations), `tests/`, and `public/skills/`. Comment lines and trailing `// ...` comments (outside `://`) are ignored.

| Rule ID | Severity | Pattern | Suggested Replacement |
| :--- | :--- | :--- | :--- |
| `raw-upload` | `error` | `move_uploaded_file(` | `App\Core\FileStore::storeUpload()` or `FileStore::storeImage()` |
| `unsafe-zip-extract` | `error` | `->extractTo(` | `App\Core\FileStore::extractZipSafely()` |
| `raw-readfile` | `warn` | bare `readfile(` | `App\Core\FileStreamer::stream()`/`download()` or `Controller::streamPrivateFile()` |
| `raw-range-stream` | `warn` | `HTTP_RANGE` | `App\Core\FileStreamer::stream()` or `streamAbsolute()` |
| `raw-curl` | `warn` | bare `curl_init(` | `App\Core\HttpClient::get()`/`postJson()`/`request()`/`fetchPublic()` |
| `raw-shell-exec` | `warn` | bare `shell_exec(`, `passthru(`, `system(` (when line lacks `function `) | `App\Core\Process::run([$bin, ...], timeoutSeconds: ...)` |
| `raw-openssl-encrypt` | `warn` | bare `openssl_encrypt(` | `App\Core\Crypto::encrypt()`/`decrypt()` |
| `raw-apcu` | `warn` | bare `apcu_fetch(` or `apcu_store(` | `App\Core\Cache::get()`/`set()`/`remember()`/`forgetPrefix()` |
| `raw-gd-decode` | `warn` | `imagecreatefrom` | `App\Core\FileStore::storeImage()` or `App\Core\ImageCompressor::compress()` |

Note on `check --diff` and `--staged`: only added `+` lines from `git diff -U0 -- *.php` are inspected.

### Behavior and Edge Cases

`zing php get Class::method --json` returns the full matching class entry in the `symbols` array rather than filtering `methods` to the single requested method.

Option flags that take values (`--root`, `--out`, `--cat`, `--scope`, `--limit`) do not emit a parse error if the value is omitted at the end of the command line; `search` and `get` exit `2` only when their required positional query/target is missing.

Exit codes: `0` on success (or warnings without `--strict` in `check`); `1` on `registry` write failure, missing symbol/method in `get`, or errors (and warnings under `--strict`) in `check`; `2` on unknown subcommands/options or missing required arguments.

---

## zing flutter-audit

`zing flutter-audit` (alias: `flutteraudit`) scans Dart UI files for hardcoded wide widths, missing text overflow guards, ad-hoc search fields, cramped mobile controls, and malformed inline override comments.

### Synopsis

```sh
zing flutter-audit [OPTIONS] [dir_or_file...]
```

### Common Examples

Audit the default UI directory (`lib/ui/`, else `lib/`, else `.`):

```sh
zing flutter-audit
```

Scan only changed and untracked `.dart` files with `--info` rules enabled:

```sh
zing flutter-audit --diff --info
```

Emit compact agent TSV capped at 25 findings and fail on warnings:

```sh
zing flutter-audit --strict --ai --top 25 lib/
```

Print every finding as JSON for CI or editor tooling:

```sh
zing flutter-audit --all --json lib/ui/
```

### Options

| Flag | Default | Notes |
| :--- | :--- | :--- |
| `--diff` | off | Restrict scanned files to `git diff --name-only HEAD` plus untracked `.dart` files. Filtering is per file, not per hunk. |
| `--info` | off | Include `INFO`-level rules (`FL-TYPE-FLOOR`, `FL-SMALL-TAP-TARGET`). |
| `--strict` | off | Exit `1` on `WARN` findings as well as `ERROR`. |
| `--all` | off | Remove the per-rule display cap in text mode (`5`). Under `--ai`, sets effective `--top` to `0` if `--top` is omitted. |
| `--top <N>` | `15` (`--ai`), `5` per rule (text) | In `--ai` mode caps total rows (`0` prints all). When `N > 0`, also sets the per-rule example cap in text mode. |
| `--json` | off | Emit JSON with `filesScanned`, `elapsedMs`, `errors`, `warns`, `infos`, `overrides`, and `findings[]`. Ignored if `--ai` is also set. |
| `--ai` | off | Emit compact TSV (`@zing cmd=flutter-audit ...` and `#findings[shown/total]`). |
| `--rules <file>` | none | Reserved flag. Currently verifies that `<file>` exists (exits `2` if missing) without loading external rules. |
| `[dir_or_file...]` | `lib/ui`, `lib`, or `.` | Target Dart files or directories. |

### Built-In Rules

All 10 rules are compiled into `zing`:

| Rule ID | Severity | Trigger and Window Heuristic |
| :--- | :--- | :--- |
| `FL-RAW-SEARCH-FIELD` | `ERROR` | `TextField(` or `TextFormField(` (outside `standard_search_bar.dart`) with `hintText:` containing `search`, `AppIcons.search`, or `Icons.search` in the next 14 lines. |
| `FL-FIXED-WIDE-WIDTH` | `ERROR` (`>= 420`) / `WARN` (`>= 340`) | Literal `width:` >= `340` lacking `maxWidth`, `minWidth`, `MediaQuery`, or `constraints` on the line and lacking `ConstrainedBox`/`BoxConstraints` within -3 to +2 lines. |
| `FL-NEGATIVE-POSITIONED` | `WARN` | `top:`, `bottom:`, `left:`, or `right:` <= `-16` with `Positioned(` in the preceding 4 lines. |
| `FL-LARGE-UNBOUNDED-TEXT` | `WARN` | `fontSize:` >= `20` lacking `emoji`, `icon`, `overflow`, or `maxLines` within -6 to +6 lines. |
| `FL-ROW-ACTION-SQUEEZE` | `WARN` | `AppActionButton(` with `Row(` in the preceding 18 lines, lacking `isCompact`, `isMobile`, `isNarrow`, `< 600`, or `< 520` before it and lacking `expand: true` in the next 10 lines. |
| `FL-WIDE-DIALOG-INSET` | `WARN` | `insetPadding:` with `horizontal:` >= `24` within 0 to +2 lines and no ternary `?`. |
| `FL-HANDLE-NO-ELLIPSIS` | `WARN` | `Text(` containing `.handle` or `displayName` (not `RichText`) lacking `overflow:` or `maxLines:` in the next 7 lines. |
| `FL-TYPE-FLOOR` | `INFO` (`--info`) | `0 < fontSize < 10.5` lacking `'live'`, `"live"`, or `badge` within -4 to +4 lines. |
| `FL-SMALL-TAP-TARGET` | `INFO` (`--info`) | `AppIconActionButton(` with `size:` < `28` within 0 to +5 lines. |
| `FL-INVALID-OVERRIDE` | `ERROR` | `ui-audit: ignore` comment without an `FL-` rule ID or with a reason shorter than 8 characters. |

### Inline Override Syntax

Place an override comment on the flagged line or the line immediately above it. Include an `FL-` rule ID and a reason of at least 8 characters:

```dart
// ui-audit: ignore FL-FIXED-WIDE-WIDTH -- desktop rail guarded by isWide
SizedBox(width: 480, child: RailPanel()),
```

The parser strips a leading em dash, `--`, or `-` before checking the 8-character minimum length on the reason. Bare `// ui-audit: ignore` comments and short reasons emit `FL-INVALID-OVERRIDE` as an error.

### Status of `--rules <file>`

In `v0.1.1`, `--rules <file>` is reserved for future external rule-file loading. It checks only that the supplied path exists on disk (returning exit code `2` if missing or omitted) and does not yet parse TOML or JSON rules files; only the 10 built-in rules above run.

### Behavior and Edge Cases

Directory walking skips `.git`, `.dart_tool`, `build`, `android`, `ios`, `linux`, `macos`, `windows`, `web`, `test`, `node_modules`, and any dot-directory, plus generated `*.g.dart` and `*.freezed.dart` files. Full-line comments (`//`, `///`, `*`) are skipped for widget rules, but still inspected for `ui-audit: ignore` overrides.

Note the overlap with [[Code, SQL, and Security Audits|Code-SQL-and-Security-Audits]]: `zing code-audit` checks Flutter API migrations (`WillPopScope` and `MediaQuery.of`), while `zing flutter-audit` checks responsive layout and custom widget guardrails.

Exit codes: `0` when zero errors (and zero warnings if `--strict` is off); `1` on errors (or warnings with `--strict`); `2` on unknown flags, invalid `--top`, or missing `--rules` file.

## See Also

- [[Code, SQL, and Security Audits|Code-SQL-and-Security-Audits]]
- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Checks, Verify, Wait, and Offload|Checks-Verify-Wait-and-Offload]]
- [[Plugins, Env Audit, and Skills|Plugins-Env-Audit-and-Skills]]
- [[Troubleshooting and FAQ|Troubleshooting-and-FAQ]]
