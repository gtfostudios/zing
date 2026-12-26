# Benchmarks

Every timing and memory number below was measured directly on real code with the release build of `zing` (`opt-level = "s"`, thin LTO, stripped, zero external crates).

## Test Hardware and Build

- **Machine:** 4-core ARM64 server (Cortex-A76, Linux `aarch64`)
- **Binary:** `/usr/local/bin/zing` (`1.2 MB` stripped, zero crates.io dependencies)
- **Target Repo:** The `zing` repository itself (16 Rust source files, 20 bundled `SKILL.md` files, largest file `src/skill_audit.rs` at 2,761 lines)
- **Method:** 5 consecutive runs per command via Python `time.perf_counter()` and `resource.getrusage(RUSAGE_CHILDREN)`

## Measured Execution Time and Peak RAM

| Command | Target | Min Time | Median Time | Peak RSS |
| :--- | :--- | ---: | ---: | ---: |
| `zing map src/skill_audit.rs` | 2,761-line Rust file | 2.1 ms | **2.1 ms** | **12.3 MiB** |
| `zing skill-audit skills/` | 20 bundled skills | 2.5 ms | **2.7 ms** | **15.4 MiB** |
| `zing snap .` | Git + workspace summary | 8.5 ms | **9.7 ms** | **15.4 MiB** |
| `zing impact discover_inventory .` | Full repo symbol impact | 10.0 ms | **10.4 ms** | **15.4 MiB** |
| `zing code-audit .` | Full repo anti-pattern scan | 9.9 ms | **10.8 ms** | **15.4 MiB** |
| `zing env-audit .` | 5-layer repo + CLI + plugin scan | 12.2 ms | **12.5 ms** | **15.4 MiB** |

## Token and Turn Savings

| Task | Without `zing` | With `zing` | Savings |
| :--- | :--- | :--- | :--- |
| **Inspect a 2,761-line file** | Read full file (~23,600 tokens, re-sent every turn) | `zing map` prints 76 lines (~1,000 tokens), then read only target slice | **95.7% fewer tokens** |
| **Pre-refactor impact sweep** | 4 to 6 sequential `rg`/search turns | 1 call to `zing impact <sym> --also <sibling>` | **4 to 6 turns saved** |
| **Run 3 linters/tests** | Sequential runs + raw ANSI progress bars | `zing check "c1" "c2" "c3"` in parallel | **2x to 4x faster, ~90% smaller output** |
| **Cold-start repo orientation** | 5+ turns listing files, tools, plugins | 1 call to `zing env-audit` + `zing snap` | **5+ turns saved** |

## Why It Is Faster Than Python or Node Tooling

- **No interpreter boot:** Starting Python 3 or Node.js alone costs 30 to 120 ms and 30 to 80 MB of RAM before a single file is opened. `zing` finishes scanning 20 skill files in 2.7 ms total.
- **Zero dependency bloat:** With `[dependencies]` empty in `Cargo.toml`, `zing` compiles in seconds from a clean checkout with zero network access and ships as a single 1.2 MB binary.

## Honest Trade-Offs

- **Heuristic scanning vs full compiler AST:** `zing map` and `zing impact` do not invoke `rustc`, `tsc`, or an LSP server. They can miss dynamically generated symbols or complex macro expansions, trading deep semantic type resolution for 2 to 10 ms execution with zero project configuration.
- **External security tools:** `zing sec-audit` orchestrates installed scanners (`gitleaks`, `osv-scanner`, `cargo-audit`, `cargo-deny`) in parallel rather than reimplementing vulnerability databases.

## Reproducing Locally

```bash
cargo build --release
ls -lh target/release/zing

# Time zing map on a large file
time ./target/release/zing map src/skill_audit.rs >/dev/null

# Time zing skill-audit across all bundled skills
time ./target/release/zing skill-audit skills >/dev/null

# Time full-repo code-audit
time ./target/release/zing code-audit . >/dev/null
```
