# Roadmap and Open Items (`TODO.md`)

`zing` is currently **pre-1.0 (`v0.1.0`)**. All 14 commands and 20 bundled skills are working and tested with zero external dependencies.

## Near-Term (Toward `v0.2.0`)

- **Prebuilt release binaries:** Publish GitHub Release archives for Linux (`x86_64`, `aarch64`) and macOS (`arm64`) so users can install without a local Rust toolchain.
- **Broader `zing map` language coverage:** Add cleaner symbol extraction for Zig, Elixir, Ruby, C#, and Kotlin DSL blocks.
- **Smarter `zing check` error folding:** Add dedicated concise formatters for `pytest`, `vitest`, `go test`, and `gradle` stack traces.
- **x86_64 and macOS benchmarks:** Add multi-architecture timing tables alongside the ARM64 runs in [BENCHMARKS.md](BENCHMARKS.md).

## Medium-Term (Toward `1.0.0`)

- **Configurable `code-audit` rules:** Allow projects to toggle or extend anti-pattern rules cleanly in `.zing.toml`.
- **Cross-agent plugin discovery:** Extend `zing plugins` beyond Antigravity to optionally inspect Claude Code and Cursor skill/MCP directories.
- **JSON output mode:** Standardize `--json` across all 14 commands for easy CI and editor scripting.

## Intentionally Out of Scope

- **Adding third-party crates or LLM API calls:** `zing` stays a zero-dependency, offline, deterministic Rust binary.
- **Replacing full compilers or LSP servers:** Use `zing map` and `zing impact` for 2 to 10 ms navigation, and run `rustc`/`tsc`/`php -l` through `zing check` for deep type checking.
