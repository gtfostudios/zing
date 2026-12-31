# zing Wiki

`zing` v0.1.1 is a zero-dependency Rust CLI and Antigravity skill pack for local code navigation, parallel check folding, lifecycle hooks, and static audits. It runs common lookups in 2 to 13 ms using 2 to 16 MiB of peak RSS, keeps `[dependencies]` empty in `Cargo.toml`, and ships 25 subcommands alongside 21 audited skills in `skills/`.

## Where to Start

| Goal | Wiki Page |
| :--- | :--- |
| Install via APT, `install.sh`, or Cargo, verify the binary, and run a first workflow | [[Getting Started\|Getting-Started]] |
| Configure `.zing.toml`, `offload.toml`, `tools.toml`, Cargo features, and `--ai` wire output | [[Configuration and AI Output\|Configuration-and-AI-Output]] |
| Map symbols, slice bodies, inspect blast radius, diff hunks, and batch queries | [[Code Navigation and Batch\|Code-Navigation-and-Batch]] |
| Run parallel checks, diff-aware verification, readiness waits, and remote offload | [[Checks, Verify, Wait, and Offload\|Checks-Verify-Wait-and-Offload]] |
| Search Markdown knowledge bases, manage TTL freshness, and harvest research logs | [[Knowledge Base CLI\|Knowledge-Base-CLI]] |
| Search local library registries, vendor shared modules, and run leak checks | [[Library Registry CLI\|Library-Registry-CLI]] |
| Wire sub-2ms lifecycle hooks, `rtk` rewrites, read guards, and the CLI statusline | [[Antigravity Hooks and Statusline\|Antigravity-Hooks-and-Statusline]] |
| Audit plugins, toolchains, companion CLIs, `SKILL.md` budgets, and updates | [[Plugins, Env Audit, and Skills\|Plugins-Env-Audit-and-Skills]] |
| Profile `transcript.jsonl` token spend, cache busts, and fleet summaries | [[Trace Digest and Token Profiling\|Trace-Digest-and-Token-Profiling]] |
| Audit source diffs, SQL migrations, and secrets without paying LLM tokens | [[Code, SQL, and Security Audits\|Code-SQL-and-Security-Audits]] |
| Index PHP OOP symbols offline and run static Flutter/Dart UI checks | [[PHP and Flutter Helpers\|PHP-and-Flutter-Helpers]] |
| Fix disabled features, hook latency, `rtk` skips, `kb` backends, and update refusals | [[Troubleshooting and FAQ\|Troubleshooting-and-FAQ]] |

## Deep Reference

These wiki pages focus on practical workflows, exact flags, and operational edge cases. For benchmark receipts, design background, and repository policies, see the main repository files:

- [README](https://github.com/gtfostudios/zing/blob/main/README.md)
- [Commands Reference (`COMMANDS.md`)](https://github.com/gtfostudios/zing/blob/main/COMMANDS.md)
- [Benchmarks (`BENCHMARKS.md`)](https://github.com/gtfostudios/zing/blob/main/BENCHMARKS.md)
- [Install Guide (`INSTALL.md`)](https://github.com/gtfostudios/zing/blob/main/INSTALL.md)
- [Security Policy (`SECURITY.md`)](https://github.com/gtfostudios/zing/blob/main/SECURITY.md)
- [Hybrid Compute (`docs/HYBRID_COMPUTE.md`)](https://github.com/gtfostudios/zing/blob/main/docs/HYBRID_COMPUTE.md)
- [Hybrid Compute vs. Code Mode (`docs/HYBRID_VS_CODE_MODE.md`)](https://github.com/gtfostudios/zing/blob/main/docs/HYBRID_VS_CODE_MODE.md)

## Quick Mental Model

`zing` sits in the local pre-prompt layer before files, logs, or audit findings enter an LLM conversation. It uses fast zero-copy scanners rather than a full compiler AST or language server, trading deep cross-file type resolution for 2 to 13 ms startup and zero project setup.

Skip `map`, `slice`, and `impact` on small repositories (under 20 files or 5,000 lines of code) where `rg -n` and bounded file reads finish in fewer turns. Use `check`, `verify --diff`, `hook`, `trace-digest`, and the static auditors on repositories of any size.

## See Also

- [[Getting Started|Getting-Started]]
- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Troubleshooting and FAQ|Troubleshooting-and-FAQ]]
