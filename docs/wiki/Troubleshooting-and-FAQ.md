# Troubleshooting and FAQ

Common errors, silent skips, exit codes, and when to skip `zing` commands altogether. Every behavior below reflects the current v0.1.1 source code.

## Quick Diagnostics

Run these read-only checks first when something behaves unexpectedly:

```sh
zing --version
zing plugins .
zing env-audit .
zing tools --check
zing offload --dry-run .
zing kb status --builtin
```

## Subcommand Exits with Code 2 ("requires Cargo feature")

Minimal builds compiled with `--no-default-features --features core` disable `audit`, `php`, `flutter-audit`, and `statusline` (`statusline` requires both `core` and `audit`; `tools` and `update` require `core` or `audit`; `plugins` is always compiled in). Invoking a disabled subcommand exits with code `2`:

```text
zing: subcommand 'code-audit' requires Cargo feature 'audit' (rebuild with --features audit)
```

With `--ai`, the same error prints as `!err zing: code-audit: requires Cargo feature 'audit' [hint: rebuild with --features audit]` on `stderr`. Rebuild with default features (`cargo build --release`) or add the missing feature flag.

## Hook Latency, Debugging, and Kill Switch

`zing hook` fails open (`{}` or `{"decision":"allow"}`) on parse or I/O errors so hooks do not block agent turns. Set these environment variables to inspect or bypass hook behavior:

| Variable | Effect |
| :--- | :--- |
| `ZING_HOOK_DISABLE=1` | Disables all hook output immediately (returns empty `{}` or `allow`) |
| `ZING_HOOK_RAW=1` | Disables `pre-tool-use` rewrites and read guards while keeping telemetry/hooks raw |
| `ZING_COMMIT_GUARD=0` | Disables the `stop` uncommitted-edit nudge |
| `ZING_CTX_WARN_1` / `ZING_CTX_WARN_2` | Overrides context token warning thresholds (defaults: `120000` / `200000`) |
| `ZING_ORCH_CTX_WARN` | Overrides Orchestrator context warning threshold (default: `150000`) |
| `ZING_CTX_QUIET_WARN1=1` | Suppresses the soft 120k warning while keeping the higher warning |
| `ZING_READ_BURST_BYTES` | Overrides the 15-second burst read-guard cap (default: `98304` bytes / 96 KB; `0` disables) |

On `pre-invocation`, mid-turn invocations skip off-stride gauge checks (`MID_TURN_GAUGE_STRIDE = 8`) for sub-millisecond fast paths. Unbounded single-shot `read_file` denials fire once per path above 24 KB for code or 20 KB for step logs; re-running the read bypasses the single-shot guard. The cumulative burst guard only applies to files at or above 12 KB so tiny modules never trigger a retry turn.

## Why Did `rtk` Not Rewrite My Shell Command?

`zing hook pre-tool-use` rewrites commands to `rtk <cmd>` only when `rtk` is found (at `/usr/local/bin/rtk` or on `PATH`) and the command matches a strict allowlist designed to avoid breaking pipes or hiding short output. Rewrites are skipped when:

- The command contains `|`, `>`, `<`, `||`, `;`, `$(`, backticks, `<<`, or `\r`.
- A `&&` chain exceeds 6 segments, or a multiline block exceeds 12 lines.
- A segment starts with `rtk `, `zing `, `sudo `, `ssh `, `rsync `, `scp `, `bash `, `sh `, or other excluded wrapper prefixes in `src/hook.rs`.
- Output is already small: `git status`, `git diff --stat`, `git diff --name-only`, `git log -n 5`, `cargo test --quiet`, `cargo test --message-format=short`, `rg -c`, `rg -l`, `rg -m`, `rg -A/-B/-C`, single-file `rg`, or `ls` on directories with fewer than 25 entries.

Only verbose targets (`cargo test|check|clippy|build`, `git diff|log`, `rg`, large `ls`, `./gradlew`, `docker logs`, `bun test`, `pytest`, `phpstan`, `phpunit`, `ruff check`, and `gh pr|run|issue`) qualify for rewriting.

## `zing kb` Uses the Built-In Engine Instead of `backend_cmd`

In `src/kb.rs`, `zing kb` delegates to `backend_cmd` from `kb.toml` only when both `--builtin` and `--ai` are absent. Two intentional bypasses exist:

- `zing kb harvest` always runs locally against transcript files and bypasses `backend_cmd`.
- Passing `--ai` always switches to the built-in zero-dependency Markdown BM25 engine so `zing` can guarantee the 4-prefix `--ai` wire format.

If `backend_cmd` is configured but the executable is missing (`ErrorKind::NotFound`), `zing kb` prints a notice to `stderr` and falls back to the built-in engine. Any other spawn error prints `zing kb: failed to run backend '<prog>': <err>` and exits with code `1` without falling back. Pass `--builtin` explicitly when testing or comparing local BM25 indexing.

## `zing offload` Builds Locally or Fails in `rsync`

`zing offload` runs the build locally when any of these hold:

- You passed `--local`.
- Either `host` or `remote_root` is missing from `offload.toml`, `.zing.toml`, and `ZING_OFFLOAD_*`.
- `ssh_reachable` detects the remote host is offline.

Run `zing offload --dry-run .` to inspect the resolved mode (`REMOTE` or `LOCAL (fallback)`), remote path, `env_prefix`, command, and full exclude list. When `rsync` runs remotely, `zing offload` always passes `-az --delete` plus mandatory excludes (`.git/`, `target/`, `build/`, `.gradle/`, `.dart_tool/`, `node_modules/`, `private/`, `config/config.php`, `.env`, `.env.*`, `*.jks`, `*.keystore`, `keystore.properties`, `*.p12`, `*.pem`) that cannot be overridden. If remote `mkdir -p` or `rsync` fails, the command prints `OFFLOAD FAIL` and exits with code `1` rather than silently overwriting local state.

## `zing update --apply` Refuses to Overwrite the Binary

`zing update` detects how the running binary was installed:

- `homebrew` if the canonical path contains `/cellar/`, `/homebrew/`, or `/linuxbrew/`.
- `apt` on Linux when `dpkg -S <canonical_exe>` succeeds.
- `standalone` otherwise.

For `apt` and `homebrew` installs, `zing update --apply` refuses to replace the binary and exits with code `2`, printing the package-manager upgrade command (for APT: `sudo apt-get update && sudo apt-get install --only-upgrade zing`). Automatic standalone `--apply` is supported only on Linux when `dpkg-deb` is available and the CPU architecture matches a published release artifact.

## `zing skill-audit --public` Flags Unexpected Leaks

`--public` always checks universal patterns (RFC 1918 LAN IPv4 addresses, `/var/www/` style web roots, SSH config paths, and OpenSSH/RSA/EC private key headers) plus case-insensitive terms loaded from:

1. `--blocklist <file>`
2. `$ZING_PUBLIC_BLOCKLIST`
3. `<config_dir>/public-blocklist.txt`

Comment lines starting with `#` and trailing `#` comments are stripped. Note that setting `blocklist_file` in `.zing.toml` is parsed by `src/config.rs` but not automatically merged into `skill-audit --public`; pass `--blocklist <file>` or set `ZING_PUBLIC_BLOCKLIST` to guarantee enforcement in CI.

## When Should I Skip `zing map`, `slice`, or `impact`?

Skip navigation commands on small repositories (under 20 files or 5,000 lines of code) and small files (under 500 lines). On tiny codebases, calling `zing map` and then `zing slice` adds an extra round-trip compared to `rg -n` plus a bounded file read. The same applies to `zing impact` when a simple `rg -n` fits cleanly in one turn.

Reserve `map`, `slice`, `impact`, and `batch` for large files, unfamiliar repositories, and cross-repo refactors. Also note that `map` and `impact` use fast heuristic scanners rather than a full compiler AST or LSP; run your compiler or type checker through `zing check` for semantic verification.

## See Also

- [[Getting Started|Getting-Started]]
- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Antigravity Hooks and Statusline|Antigravity-Hooks-and-Statusline]]
- [[Knowledge Base CLI|Knowledge-Base-CLI]]
- [[Checks, Verify, Wait, and Offload|Checks-Verify-Wait-and-Offload]]
