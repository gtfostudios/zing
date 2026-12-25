---
name: zing
description: >-
  On-demand zero-dep Rust `zing` CLI for >500-line symbol maps, impact, diff-context, parallel
  checks, plugin audits, and SQL/skill lint. Trigger ONLY when native tools need `zing`; skip small reads.
---

# `zing` — Native-Agent-First + On-Demand Token Accelerator

**BLUF**: Use native agent tools first (`read_file`, `edit_file`, subagents). Call `zing` on demand for >500-line symbol maps, blast-radius impact, parallel multi-check folding, plugin conflict detection, and deterministic static audits.

## Routing Matrix (`IF / THEN`)

| Condition | Command |
| :--- | :--- |
| File ≤500 lines or known slice | Native `read_file` (batch independent reads in parallel) |
| Unfamiliar file **>500 lines** | `zing map [--grep <term>] <file...>` → targeted `read_file(StartLine, EndLine)` |
| Shared contract / cross-repo blast radius | `zing impact [--also <repo>...] <symbol\|route\|table> [dir]` |
| Line-numbered + signature-anchored diff | `zing diff-context [--staged] [--rev <rev>] [dir] [-- <paths...>]` |
| 2+ independent lint/test commands | `zing check "<cmd1>" "<cmd2>" ...` (parallel; silent on `PASS`, folded stderr on `FAIL`) |
| Changed-hunk or workspace anti-slop scan | `zing code-audit [--diff] [dir]` |
| Migration or `.sql` schema file | `zing sql-lint [--dialect sqlite\|mariadb] [--strict] <file...>` |
| Pure-PHP OOP helper search / ratchet | `zing php search <query>` · `zing php get <Sym>` · `zing php check --diff` |
| Antigravity plugin & skill conflict audit | `zing plugins [dir]` · `zing env-audit [dir]` |
| `SKILL.md` / hooks / public-leak audit | `zing skill-audit [--strict] [--telegraphic] [--public] [--doctor [dir]] [path...]` |
| Security scan (secrets, OSV, RustSec) | `zing sec-audit [--diff] [dir]` |
| Transcript token / cache-bust profiler | `zing trace-digest [--list] [--top <N>] [conv_id \| latest]` |
| Cold repo overview | `zing snap [dir]` (on demand only) |

## Companion Fast CLIs (Use When Installed; Fall Back Cleanly)
Run `zing env-audit` once per machine/workspace to see what is installed (and get copy-paste OS install hints for any missing ones):
- **Search**: `rg` over `grep` · `fd` over `find` · `ast-grep` for structural AST queries
- **Data & Logs**: `jaq` (or `jq`) for JSON slicing · `rtk` for noisy single-command shell output (`zing check` for 2+ parallel commands)
- **System & Stats**: `dust` over `du` · `procs` over `ps` · `tokei` for instant LOC/language counts

## Hard Rules
- **STOP condition**: Once `zing map` or `rg` locates target lines, read **only** those slices—never dump whole >500-line files.
- **Zero conflict with installed plugins**: Run `zing plugins` or `zing env-audit` before mounting new skills so installed Antigravity plugins are never shadowed or duplicated.
- **NEVER** wrap a single simple shell command in `zing check` or replace native `read_file`/`edit_file` with shell redirects.
