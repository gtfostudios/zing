---
name: zing
description: >-
  On-demand zero-dep Rust `zing` CLI for >500L symbol maps/slices, impact, parallel verify,
  offload, wait, hooks, and audits. Trigger ONLY when native tools need `zing`; skip small reads.
---

# `zing` — Native-Agent-First + Zero-Copy Token Accelerator

**BLUF**: Use native agent tools first (`read_file`, `edit_file`, subagents). Call `zing` on demand for `>500L` maps/slices, blast-radius impact, parallel verification, remote build offloading, readiness polling, hooks, and static audits.

## Routing Matrix (`IF / THEN`)

| Condition | Command |
| :--- | :--- |
| File `≤500L` or known slice | Native `read_file` (batch independent reads in parallel) |
| Known keyword or error string | `rg -n` directly (never run blind `zing map` ahead of `rg`) |
| Unfamiliar file **>500L** (no grep term yet) | `zing map --grep "a\|b" [--range\|--slice] <file1> [file2...]` → targeted `read_file` |
| Known symbol in large file(s) | `zing slice [-C <N>] <file> <sym...>` or `<f1>:<s1> <f2>:<s2>` |
| Shared contract / cross-repo blast radius | `zing impact [-C 2\|--slice] [--also <repo>...] <symbol\|route\|table> [dir]` |
| Multi-query read plan in 1 turn | `zing batch [--max-bytes 8192] "map --grep a --slice f" "impact foo --slice ."` |
| Line-numbered + signature-anchored diff | `zing diff-context [--staged] [--rev <rev>] [dir] [-- <paths...>]` |
| 2+ independent lint/test commands | `zing check "cargo fmt --check" "cargo clippy --all-targets -- -D warnings && cargo test"` |
| End-of-task verification (`≥2` checks) | `zing verify --diff [dir]` (auto-maps changed extensions via `.zing.toml`) |
| Service readiness polling (never `sleep`) | `zing wait <--tcp host:port \| --http http://url> [--expect 200\|2xx]` |
| Heavy remote build / cross-compile | `zing offload [--dry-run] [--local] [--cmd <shell>] [--pull <rel>] [dir]` |
| Distilled KB lookup / 0-tok log harvest | `zing kb <search\|peek\|get\|stale\|harvest> [--builtin] [args]` |
| Library registry & public-leak dep gate | `zing libs <list\|search\|check [--public]> [dir]` |
| Changed-hunk or workspace anti-slop scan | `zing code-audit [--diff] [dir]` |
| Migration or `.sql` schema file | `zing sql-lint [--dialect sqlite\|mariadb] [--strict] <file...>` |
| Pure-PHP OOP helper search / ratchet | `zing php search <query>` · `zing php get <Sym>` · `zing php check --diff` |
| Antigravity plugin & skill conflict audit | `zing plugins [dir]` · `zing env-audit [dir]` |
| `SKILL.md` / hooks / public-leak audit | `zing skill-audit [--strict] [--telegraphic] [--public] [--doctor [dir]] [path...]` |
| Security scan (secrets, OSV, RustSec) | `zing sec-audit [--diff] [dir]` |
| Transcript / fuel-economy / 3-Session audit | `zing trace-digest [--list \| --fleet [--days <N>]] [conv_id \| latest]` |
| Antigravity hooks (sub-2ms, fail-open) | `zing hook <session-start\|pre-invocation\|pre-tool-use\|post-tool-use\|stop>` |
| Companion tools & 24h update check | `zing tools [--check]` · `zing update [--check \| --apply]` |
| Cold repo overview | `zing snap [--hook] [dir]` (`--hook` emits `{}` when clean) |

## Companion Fast CLIs
`rg` over `grep` · `fd` over `find` · `ast-grep` for AST queries · `jaq` (or `jq`) for JSON · `rtk` for verbose single commands (`zing check` for 2+ parallel commands) · `dust` over `du` · `procs` over `ps` · `tokei` for LOC stats · `papz` over Playwright/Puppeteer · `squiz` for PDF/OCR.

## Hard Rules (Break-Even Discipline)
- **STOP condition**: Once `rg -n` or `zing map --grep`/`slice` locates target lines, read **only** those slices — never run blind parallel full-file maps or dump whole `>500L` files.
- **Skip on Tiny/Small jobs**: Do NOT run `zing map`, `zing slice`, `zing impact`, `zing offload`, or subagents on small repos (`<20` files or `<5k` LOC) or `<10s` checks — `rg -n` + native `read_file` finishes in fewer turns; reserve `zing impact` for large/multi-repo trees.
- **Kill-switches**: `ZING_HOOK_RAW=1` (skip rewrites/read-guard) · `ZING_COMMIT_GUARD=0` (skip `post-tool-use`/`stop` commit guard) · `ZING_HOOK_DISABLE=1` (bypass all `zing hook` events) · `ZING_NO_UPDATE_CHECK=1` (silence 24h GitHub update check).
- **NEVER** replace native `read_file`/`edit_file` with shell redirects or duplicate installed plugin tools.
