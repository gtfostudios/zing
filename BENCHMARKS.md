# Benchmarks

All measurements below were collected directly on real code with ground-truth token counts from Antigravity `transcript_full.jsonl` logs, external black-box parity verifiers (`benchmarks/verify_*.py`), and `/usr/bin/time -f %M` peak RSS measurements. Nothing is simulated, estimated, or cherry-picked — including the cases where Vanilla beat Hybrid on smaller tasks and *why*.

---

## Hardware, Build, and Pinned References

- **Machine:** 4-core ARM64 server (Cortex-A76, Linux `aarch64`)
- **Binary:** `/usr/local/bin/zing` (`v0.1.0`, `opt-level = 3`, thin LTO, stripped, **1.6 MB**, **0 external crates**)
- **Model (A/B runs):** `gemini-helium-medium` (identical across Vanilla and Hybrid), plus a bonus `gemini-4-neon-high` vs `Orchestrator (Neon)` comparison on the largest C codebase
- **Method:** 5 consecutive runs per micro-benchmark via `time.perf_counter()` + `/usr/bin/time -f %M` (peak RSS)
- **Pinned Reference Repositories** (shallow-cloned into a local research directory, read-only via `--add-dir`):

| Tier | Language | Upstream Reference | Pinned Commit | External Verifier |
| :--- | :--- | :--- | :--- | :--- |
| **Small (Break-Even)** | Python | [`reorx/httpstat`](https://github.com/reorx/httpstat) (~250L) | `b37cd46` | `benchmarks/verify_httpstat.py` (4 checks) |
| **Medium** | Go | [`gitleaks/gitleaks`](https://github.com/gitleaks/gitleaks) | `5f6ec56` | `benchmarks/verify_gitleaks.py` (6 checks) |
| **Medium-Large** | C++ | [`ninja-build/ninja`](https://github.com/ninja-build/ninja) | `c81aa3f` | `benchmarks/verify_ninja.py` (5 checks) |
| **Large** | C | [`curl/curl`](https://github.com/curl/curl) (200k+ LOC) | `8614f13` | `benchmarks/verify_curl.py` (9 checks) |

---

## 1. Zero-Copy `zing` Micro-Benchmarks (`opt-level = 3`)

| Command | Target | Min Time | Median Time | Peak RSS |
| :--- | :--- | ---: | ---: | ---: |
| `zing map src/skill_audit.rs` | 2,813-line Rust file | 2.47 ms | **2.58 ms** | **2.13 MiB** |
| `zing map detect.go` | 900-line Go file (`gitleaks`) | 2.02 ms | **2.11 ms** | **2.14 MiB** |
| `zing map build.cc` | 1,348-line C++ file (`ninja`) | 2.11 ms | **2.39 ms** | **2.14 MiB** |
| `zing map tool_operate.c` | 2,772-line C file (`curl`) | 1.98 ms | **2.00 ms** | **2.14 MiB** |
| `zing slice src/wait.rs run` | Brace-balanced Rust slice | 1.53 ms | **1.61 ms** | **2.12 MiB** |
| `zing impact discover_inventory` | Full repo symbol impact | 11.15 ms | **12.91 ms** | **14.23 MiB** |
| `zing snap .` | Full git + workspace summary | 10.19 ms | **14.13 ms** | **6.51 MiB** |
| `zing snap --hook` | Micro-pulse (`{}` when clean) | 11.92 ms | **14.22 ms** | **4.55 MiB** |
| `zing hook pre-invocation` | Mid-turn fast-path (`invocationNum=3`) | 2.96 ms | **4.18 ms** | **2.01 MiB** |
| `zing hook pre-tool-use` | `rtk` rewrite (`cargo test`) | 1.76 ms | **2.15 ms** | **2.13 MiB** |
| `zing skill-audit skills/` | 20 bundled `SKILL.md` files | 4.79 ms | **6.67 ms** | **2.26 MiB** |
| `zing code-audit .` | Full repo anti-pattern scan | 17.94 ms | **21.68 ms** | **15.47 MiB** |
| `zing env-audit .` | 5-layer repo + CLI + plugin scan | 21.38 ms | **27.59 ms** | **7.54 MiB** |
| `zing trace-digest --fleet --days 7` | 391 sessions / 18,492 model calls | 1,169.87 ms | **1,483.71 ms** | **10.67 MiB** |

*(Peak RSS on `map`/`slice`/`hook` dropped from ~12–15 MiB to **~2.0–2.1 MiB** after eliminating full AST allocation and switching to zero-copy `&[u8]` scanning.)*

---

## 2. Four-Language Headless Antigravity A/B Benchmarks (Same Model)

Each pair ran identical prompts on `gemini-helium-medium` via `benchmarks/run_ab.py` (`--no-server --output-format json`). Vanilla runs set `ZING_HOOK_DISABLE=1` and `--disable-slash-commands` with zero workspace rules; Hybrid runs enabled `zing hook` + `.zing.toml` + `skills/{zing,rust-standards}/`. Every compiled Rust binary was graded externally (zero self-grading).

| Tier / Repo | Mode | Wall (s) | Turns | Uncached In | Cache Read | Output (Decode) | Peak Ctx | `read_file` B | `run_command` B | Errs | `zing` Calls | Parity |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | :---: |
| **Small** — Python `httpstat` | Vanilla | 67.75 | 7 | 44,232 | 170,592 | 13,051 | 36,035 | 19,193 | 4,113 | 1 | 0 | **4/4** |
| **Small** — Python `httpstat` | Hybrid | 71.83 | 8 | 48,430 | 206,012 | 13,604 | 38,184 | 22,409 | 4,978 | 1 | 1 | **4/4** |
| **Medium** — Go `gitleaks` | Vanilla | 57.04 | 6 | 36,756 | 107,753 | 11,001 | 30,608 | 3,930 | 9,157 | 0 | 0 | **6/6** |
| **Medium** — Go `gitleaks` | Hybrid | 87.25 | 10 | 65,223 | 344,547 | 13,348 | 52,926 | 50,232 | 13,614 | 1 | 0 | **6/6** |
| **Med-Large** — C++ `ninja` | Vanilla | 112.15 | 12 | 67,097 | 399,932 | 22,491 | 55,746 | 34,188 | 25,052 | 3 | 0 | **4/5** *(cycle FAIL)* |
| **Med-Large** — C++ `ninja` | Hybrid | 123.38 | 15 | 82,630 | 619,709 | 23,275 | 62,135 | 44,536 | 27,796 | 3 | 1 | **5/5** |
| **Large** — C `curl` | Vanilla | 75.12 | 8 | 48,549 | 177,234 | 17,837 | 38,303 | 5,136 | 13,112 | 1 | 0 | **9/9** |
| **Large** — C `curl` | Hybrid | 116.77 | 10 | 62,139 | 332,831 | 26,649 | 53,936 | **3,216** (-37%) | 30,322 | 1 | **10** | **9/9** |

*(Note: `rtk` rewrites happen transparently inside `zing hook pre-tool-use` via `overwrite.CommandLine`, so they do not appear in the model's emitted `tool_calls` string in `transcript_full.jsonl`.)*

### Candid Engineering Observations

1. **Break-Even Rule validated on Small (`httpstat`, Python 250L):** Loading `rust-standards/SKILL.md` plus running `cargo clippy` / `cargo fmt` added +4.1s, +1 turn, and +9.5% uncached input when the entire upstream script fit in a single read. On Tiny/Small tasks, skipping extra skills and wrappers is strictly cheaper.
2. **Real gap caught on Medium (`gitleaks`, Go):** Individual Go detector files (`aws.go`, `github.go`, `slack.go`) were each under our 35 KB `read_file` guard, so Hybrid read 5 whole files in parallel (43.2 KB in Turn 2) without ever calling `zing`, while Vanilla used two surgical `rg -n` calls (3.9 KB total). And `cargo test && cargo build --release && cargo clippy` bypassed the initial single-command `rtk` hook — directly triggering our v2 `&&`-chain rewrite upgrade in `src/hook.rs`.
3. **Correctness win on C++ `ninja`:** Hybrid achieved **5/5** external parity (including cycle detection), whereas Vanilla missed cycle detection (**4/5**, exit 0 on a cyclic graph).
4. **Why `curl` Hybrid used `zing` 10× yet still had higher `run_command` bytes:** `zing map --range` + `zing slice` cut `read_file` bytes by **37.4%** (5,136 B → 3,216 B), **but** calling 4 parallel `zing map` + 4 parallel `zing slice` commands emitted 25.8 KB of command output, plus Hybrid ran `cargo fmt --check && cargo clippy --all-targets -- -D warnings` on Turns 6 and 8 (quality gates Vanilla skipped). Tighter default byte caps and selective slicing (not slicing 4 large C functions at once) will push Hybrid below Vanilla on token spend too.

---

## 3. Orchestrator + Hybrid `zing` Multiplier (Large C `curl`)

Comparing **single-model `gemini-4-neon-high` (Vanilla)** against Antigravity's native **`Orchestrator (Neon)`** (`gemini-4-neon-high` planner + `gemini-helium-medium` executor) **paired with Hybrid `zing`** on the exact same 200k+ LOC C `curl` rewrite:

| Run | Model Mix | Wall (s) | Turns | Uncached In | Cache Read | Output (Decode) | Peak Ctx | Parity |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | :---: |
| **Vanilla Neon** | 17× `neon-high` (100% Neon) | 326.61 s | 17 | **95,099** | 780,836 | 47,079 | 80,816 | **9/9** |
| **Hybrid Orchestrator** | 8× `neon-high` + **9× `helium-medium`** | **232.58 s** (**-28.8%**) | 17 | 127,954 *(+34.5%)* | **717,820** (**-8.1%**) | **41,451** (**-12.0%**) | **75,585** (**-6.5%**) | **9/9** |

- **94.0 seconds faster**, **5,628 fewer decode tokens**, **63,016 fewer cache-read tokens**, and **53% of turns offloaded** from flagship Neon High to fast Helium Medium with identical **9/9** external parity.
- **Why `uncached_in` was higher on Orchestrator:** Turn 9 (the single Planner→Executor handoff from Neon to Helium) paid a one-time **46,279-token cold prefill** (`cache_read=0`). On longer multi-phase sessions (30–100+ turns), that single handoff prefill amortizes rapidly while every subsequent execution turn stays on Helium.

---

## 4. Per-Turn Progression: Large C `curl` (`gemini-helium-medium`)

### Vanilla (`curl`, 8 turns, 75.12s, 9/9)
| Turn | Uncached In | Cache Read | Output | Total Ctx | Result B | Δt (s) | Tools / Observation |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| 1 | 14,928 | 0 | 785 | 14,928 | 8,305 | 0.0 | `ls`, 3× targeted `rg -n` over C sources |
| 2 | 3,733 | 14,929 | 360 | 18,662 | 3,816 | 4.0 | 2× `rg -n`, bounded `read_file(http.c)` |
| 3 | 3,685 | 16,613 | 155 | 20,298 | 3,214 | 3.0 | Bounded `read_file(tool_operate.c, http.c)` |
| 4 | 3,225 | 18,249 | 15,292 | 21,474 | 405 | 1.0 | `write_file` ×5 (`Cargo.toml`, `args.rs`, `http.rs`, ...) |
| 5 | 15,397 | 21,472 | 82 | 36,869 | 1,657 | 48.0 | `cargo test && cargo build --release` |
| 6 | 2,638 | 34,820 | 281 | 37,458 | 162 | 2.0 | `edit_file(client.rs)` (1 compile/test fix) |
| 7 | 2,382 | 35,409 | 76 | 37,791 | 1,256 | 2.0 | `cargo test && cargo build --release` (green) |
| 8 | 2,561 | 35,742 | 806 | 38,303 | 0 | 10.0 | Final summary |

### Hybrid + `zing` (`curl`, 10 turns, 116.77s, 9/9)
| Turn | Uncached In | Cache Read | Output | Total Ctx | Result B | Δt (s) | Tools / Observation |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| 1 | 15,377 | 0 | 1,039 | 15,377 | 4,544 | 0.0 | `read_file(SKILL.md)`, `ls`, `zing map --range --grep` |
| 2 | 2,396 | 15,378 | 332 | 17,774 | 11,796 | 5.0 | 4× parallel `zing map --range` |
| 3 | 4,974 | 17,772 | 753 | 22,746 | 14,030 | 2.0 | 4× parallel `zing slice` (surgical, zero full reads) |
| 4 | 6,326 | 22,744 | 16,428 | 29,070 | 475 | 7.0 | `write_file` ×6 (`Cargo.toml`, `args.rs`, ...) |
| 5 | 16,551 | 29,068 | 5,265 | 45,619 | 649 | 55.0 | `edit_file` ×4 (compile polish) |
| 6 | 5,462 | 45,617 | 253 | 51,079 | 2,865 | 18.0 | `cargo clippy -D warnings && cargo test && ...` |
| 7 | 3,209 | 49,030 | 1,042 | 52,239 | 491 | 5.0 | `edit_file` ×3 (clippy fixes) |
| 8 | 3,245 | 50,190 | 118 | 53,435 | 443 | 4.0 | `cargo clippy -D warnings && cargo test && ...` (green) |
| 9 | 2,309 | 51,386 | 220 | 53,695 | 70 | 12.0 | `update_steps` |
| 10 | 2,290 | 51,646 | 1,199 | 53,936 | 0 | 2.0 | Final summary |

---

## 5. Zero-Copy Rust Rewrite Runtime Performance vs. Original Tools

The biggest permanent win of the hybrid model is **runtime efficiency after the rewrite ships**. Every rewritten binary was compiled with zero external crates (`opt-level = 3`, thin LTO, stripped) and timed against the upstream tool on the same ARM64 host (5 consecutive runs, median latency, `/usr/bin/time -f %M` peak RSS):

| Rewritten Tool | Original Tool (Ref) | Ref Latency / RSS | Rust Latency / RSS | Binary Size | Speedup / RAM Win | Parity |
| :--- | :--- | ---: | ---: | ---: | :--- | :---: |
| **`httpstat-rs`** | Python `httpstat.py` | 114.23–164.39 ms / 17.14–17.36 MiB | **3.62 ms / 1.62 MiB** | **0.38 MB** | **32×–44× faster, 11× less RAM** | 4/4 |
| **`leakguard`** | Go `gitleaks` (dir scan) | 8.15–8.56 ms / 16.94–17.01 MiB | **7.90 ms / 10.23 MiB** | **0.44 MB** | **1.03×–1.08× faster, 40% less RAM** | 6/6 |
| **`ninjar`** | C++ `ninja` *(not installed on host)* | — | **1.47 ms / 1.76 MiB** | **0.50 MB** | Sub-2 ms no-op DAG check | 5/5 |
| **`zurl`** | C `/usr/bin/curl` (local HTTP GET) | 15.76–15.83 ms / 11.91–13.77 MiB | **3.64–3.73 ms / 1.76–1.89 MiB** | **0.44 MB** | **4.2×–4.3× faster, 6.5×–7.3× less RAM** | 9/9 |

---

## 6. Reproducing Locally

```bash
# 1. Build release zing (zero crates.io deps)
cargo build --release

# 2. Shallow-clone the 4 pinned upstream references
mkdir -p bench-refs/http bench-refs/security bench-refs/build
git clone --depth 1 https://github.com/reorx/httpstat.git bench-refs/http/httpstat
git clone --depth 1 https://github.com/gitleaks/gitleaks.git bench-refs/security/gitleaks
git clone --depth 1 https://github.com/ninja-build/ninja.git bench-refs/build/ninja
git clone --depth 1 https://github.com/curl/curl.git bench-refs/http/curl

# 3. Run the full Vanilla vs. Hybrid A/B harness + Orchestrator bonus
python3 benchmarks/run_ab.py \
  --research-dir ./research \
  --model gemini-helium-medium \
  --tiers httpstat,gitleaks,ninja,curl \
  --include-orchestrator-bonus \
  --out /tmp/zing-bench-results.json
```

See [docs/HYBRID_COMPUTE.md](docs/HYBRID_COMPUTE.md) for the **7 Articles of Hybrid Compute**, the **Break-Even Matrix**, and constructive Antigravity runtime findings (including `PostToolUse` stdout visibility, Orchestrator handoff KV-cache warming, and `~/.local/bin` `$PATH` discovery).
