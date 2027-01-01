#![forbid(unsafe_code)]

mod ai;
#[cfg(any(feature = "core", feature = "audit"))]
mod config;
mod plugins;
#[cfg(any(feature = "core", feature = "audit"))]
mod tools;

#[cfg(feature = "core")]
mod batch;
#[cfg(feature = "core")]
mod check;
#[cfg(feature = "core")]
mod diff_context;
#[cfg(feature = "core")]
mod hook;
#[cfg(feature = "core")]
mod impact;
#[cfg(feature = "core")]
mod kb;
#[cfg(feature = "core")]
mod libs;
#[cfg(feature = "core")]
mod map;
#[cfg(feature = "core")]
mod offload;
#[cfg(feature = "core")]
mod slice;
#[cfg(feature = "core")]
mod snap;
#[cfg(all(feature = "core", feature = "audit"))]
mod statusline;
#[cfg(feature = "core")]
mod verify;
#[cfg(feature = "core")]
mod wait;

#[cfg(feature = "audit")]
mod code_audit;
#[cfg(feature = "audit")]
mod env_audit;
#[cfg(feature = "audit")]
mod sec_audit;
#[cfg(feature = "audit")]
mod skill_audit;
#[cfg(feature = "audit")]
mod sql_lint;
#[cfg(feature = "audit")]
mod trace_digest;

#[cfg(feature = "php")]
mod php_registry;

#[cfg(feature = "flutter")]
mod flutter_audit;

use std::env;
use std::process::ExitCode;

fn print_usage() {
    eprintln!(
        "\
zing {} — zero-dependency Rust CLI for AI agent token efficiency & static audits

USAGE:
  zing map [--grep <substr>] [--range] [--slice] [-C <N>] [--max-bytes <N>] [--ai] [--top <N>] <file...>
  zing slice [--max-bytes <N>] [--context <N>] <file> <symbol...>
  zing impact [--also <dir>...] [-C <N>] [--slice] [--max-hits <N>] [--max-bytes <N>] [--ai] [--top <N>] <symbol|route|table> [project_dir]
  zing batch [--max-bytes <N>] [--file <path>] [query1] [query2 ...]
  zing diff-context [--staged] [--rev <rev>] [--unified <N>] [--max-lines <N>] [project_dir] [-- <paths...>]
  zing check [--max-bytes <N>] [--max-lines <N>] [--raw] [--ai] [--top <N>] <cmd1> [cmd2 ...]
  zing verify [--diff | --all] [--raw] [--max-bytes <N>] [--ai] [--top <N>] [dir]
  zing wait <--tcp host:port | --http http://url> [--expect 200|2xx] [--timeout <sec>]
  zing offload [--local] [--dry-run] [--raw] [--cmd <shell>] [--pull <rel>] [--target <name>] [dir]
  zing kb <index|search|tags|peek|get|refs|stale|status|harvest> [--builtin] [--config <file>] [--ai] [--top <N>] [args...]
  zing libs <list|search|show|blueprint|sync|vendor|drift|check> [--config <file>] [--ai] [--top <N>] [args...]
  zing snap [--hook] [--full] [--max-bytes <N>] [--ai] [--top <N>] [dir]
  zing repos [--all] [--ai] [--top <N>] [parent_dir]
  zing statusline [--stack | --title] [--no-color] [--no-git]
  zing hook <session-start|pre-invocation|pre-tool-use|post-tool-use|stop>
  zing tools [--check] [--ai] [--top <N>]
  zing update [--check | --apply]
  zing trace-digest [--list | --fleet [--days <N>]] [--top <N>] [--brain-dir <dir>] [conv_id_prefix | latest]
  zing plugins [--json | --ai] [--top <N>] [project_dir]
  zing env-audit [--json | --ai] [--top <N>] [--catalog <skills_dir>] [project_dir]
  zing code-audit [--diff] [--stack <s1,s2>] [--severity warn|error] [--strict] [--all] [--json | --ai] [--top <N>] [--write-baseline] [--no-baseline] [project_dir]
  zing sql-lint [--dialect auto|mariadb|sqlite] [--strict] [--ai] [--top <N>] <file...>
  zing skill-audit [--strict] [--telegraphic] [--public] [--blocklist <file>] [--check-git] [--diff <before.md>] [--verify-split <orig.md> <pub.md> <priv.md>] [--doctor [dir]] [--ai] [--top <N>] [dir_or_SKILL.md...]
  zing sec-audit [--diff] [--probe-cmd <cmd>] [--guest-probe] [--strict] [--json | --ai] [--top <N>] [project_dir]
  zing php <registry|list|search|get|check> [args...]
  zing flutter-audit [--diff] [--info] [--strict] [--all] [--top N] [--json | --ai] [--rules <file>] [dir_or_file...]

SUBCOMMANDS:
  map           Print compact symbol map (or --slice bodies) with line numbers for large files
  slice         Extract exact line-numbered symbol body (brace/indent balanced)
  impact        Map cross-repo blast radius (Definitions, Schemas, Callers, Tests, Specs; --slice)
  batch         Run read-only map/slice/impact/diff-context/snap queries in parallel under 1 byte cap
  diff-context  Format git diff hunks with exact L<start>-L<end> ranges and enclosing signatures
  check         Run shell commands in parallel; fold ANSI/progress noise into deduplicated errors
  verify        Auto-detect changed files and run mapped checks in parallel (1-shot scorecard)
  wait          Exponential-backoff TCP/HTTP readiness poller (replaces sleep loops)
  offload       Config-driven remote build offloader with secret/cache excludes and local fallback
  kb            Token-lean Markdown knowledge-base index (pluggable backend_cmd, BM25, 0-tok harvest)
  libs          Library registry, mentor cards, stack blueprints, vendoring, drift & leak/hygiene checks
  snap          Print workspace/git snapshot (--hook emits 0-token micro-pulse when clean)
  repos         Parallel scan of sibling git repos (dirty, ahead/behind, no-upstream, no-remote)
  statusline    Sub-2ms Antigravity CLI statusLine/title renderer (quota_bucket + ctx + git)
  hook          Sub-2ms Antigravity lifecycle hooks (session-start, pre-invocation, pre-tool-use, post-tool-use, stop)
  tools         List built-in companion CLIs and user tools.toml entries (--check checks releases)
  update        Check 24h cached GitHub release tag and show upgrade command (--apply standalone only)
  trace-digest  Profile transcript.jsonl tokens, --fleet fuel economy & 3-Session Rule candidates
  plugins       Inspect installed Antigravity plugins, skills, hooks, MCP servers & conflicts
  env-audit     Run 5-layer codebase, toolchain, cache, service, plugin & skill gap audit
  code-audit    Audit workspace or git diff against stack best-practice & anti-slop rules
  sql-lint      Enforce snake_case, InnoDB/utf8mb4, DECIMAL money, and index naming on SQL/migrations
  skill-audit   Audit SKILL.md files, hooks, token budgets, plugin collisions & public-leak rules
  sec-audit     Parallel zero-sudo security audit (secrets, OSV, RustSec, optional route probe)
  php           Pure-PHP OOP symbol registry, fast search, and anti-reinvention check
  flutter-audit Fast static Flutter/Dart UI, responsive layout, and rule-file auditor",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(not(all(
    feature = "core",
    feature = "audit",
    feature = "php",
    feature = "flutter"
)))]
fn feature_disabled(cmd: &str, feat: &str) -> ExitCode {
    if env::args().any(|a| a == "--ai") {
        ai::eprint_err(
            cmd,
            &format!("requires Cargo feature '{feat}'"),
            Some(&format!("rebuild with --features {feat}")),
        );
    } else {
        eprintln!(
            "zing: subcommand '{cmd}' requires Cargo feature '{feat}' (rebuild with --features {feat})"
        );
    }
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return ExitCode::from(2);
    }

    match args[0].as_str() {
        "plugins" | "plugin-audit" => plugins::run(&args[1..]),
        "map" | "outline" => {
            #[cfg(feature = "core")]
            {
                map::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("map", "core")
            }
        }
        "slice" => {
            #[cfg(feature = "core")]
            {
                slice::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("slice", "core")
            }
        }
        "impact" | "blast" => {
            #[cfg(feature = "core")]
            {
                impact::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("impact", "core")
            }
        }
        "batch" => {
            #[cfg(feature = "core")]
            {
                batch::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("batch", "core")
            }
        }
        "diff-context" | "diffcontext" => {
            #[cfg(feature = "core")]
            {
                diff_context::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("diff-context", "core")
            }
        }
        "check" | "checks" => {
            #[cfg(feature = "core")]
            {
                check::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("check", "core")
            }
        }
        "verify" => {
            #[cfg(feature = "core")]
            {
                verify::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("verify", "core")
            }
        }
        "wait" => {
            #[cfg(feature = "core")]
            {
                wait::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("wait", "core")
            }
        }
        "offload" => {
            #[cfg(feature = "core")]
            {
                offload::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("offload", "core")
            }
        }
        "kb" => {
            #[cfg(feature = "core")]
            {
                kb::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("kb", "core")
            }
        }
        "libs" => {
            #[cfg(feature = "core")]
            {
                libs::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("libs", "core")
            }
        }
        "snap" | "snapshot" => {
            #[cfg(feature = "core")]
            {
                snap::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("snap", "core")
            }
        }
        "repos" => {
            #[cfg(feature = "core")]
            {
                snap::run_repos(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("repos", "core")
            }
        }
        "statusline" | "status-line" => {
            #[cfg(all(feature = "core", feature = "audit"))]
            {
                statusline::run(&args[1..])
            }
            #[cfg(not(all(feature = "core", feature = "audit")))]
            {
                feature_disabled("statusline", "core")
            }
        }
        "hook" => {
            #[cfg(feature = "core")]
            {
                hook::run(&args[1..])
            }
            #[cfg(not(feature = "core"))]
            {
                feature_disabled("hook", "core")
            }
        }
        "tools" => {
            #[cfg(any(feature = "core", feature = "audit"))]
            {
                tools::run_tools(&args[1..])
            }
            #[cfg(not(any(feature = "core", feature = "audit")))]
            {
                feature_disabled("tools", "core")
            }
        }
        "update" => {
            #[cfg(any(feature = "core", feature = "audit"))]
            {
                tools::run_update(&args[1..])
            }
            #[cfg(not(any(feature = "core", feature = "audit")))]
            {
                feature_disabled("update", "core")
            }
        }
        "trace-digest" | "tracedigest" => {
            #[cfg(feature = "audit")]
            {
                trace_digest::run(&args[1..])
            }
            #[cfg(not(feature = "audit"))]
            {
                feature_disabled("trace-digest", "audit")
            }
        }
        "code-audit" | "codeaudit" => {
            #[cfg(feature = "audit")]
            {
                code_audit::run(&args[1..])
            }
            #[cfg(not(feature = "audit"))]
            {
                feature_disabled("code-audit", "audit")
            }
        }
        "sql-lint" | "sqllint" => {
            #[cfg(feature = "audit")]
            {
                sql_lint::run(&args[1..])
            }
            #[cfg(not(feature = "audit"))]
            {
                feature_disabled("sql-lint", "audit")
            }
        }
        "skill-audit" | "skillaudit" => {
            #[cfg(feature = "audit")]
            {
                skill_audit::run(&args[1..])
            }
            #[cfg(not(feature = "audit"))]
            {
                feature_disabled("skill-audit", "audit")
            }
        }
        "env-audit" | "envaudit" => {
            #[cfg(feature = "audit")]
            {
                env_audit::run(&args[1..])
            }
            #[cfg(not(feature = "audit"))]
            {
                feature_disabled("env-audit", "audit")
            }
        }
        "sec-audit" | "secaudit" => {
            #[cfg(feature = "audit")]
            {
                sec_audit::run(&args[1..])
            }
            #[cfg(not(feature = "audit"))]
            {
                feature_disabled("sec-audit", "audit")
            }
        }
        "php" => {
            #[cfg(feature = "php")]
            {
                php_registry::run(&args[1..])
            }
            #[cfg(not(feature = "php"))]
            {
                feature_disabled("php", "php")
            }
        }
        "flutter-audit" | "flutteraudit" => {
            #[cfg(feature = "flutter")]
            {
                flutter_audit::run(&args[1..])
            }
            #[cfg(not(feature = "flutter"))]
            {
                feature_disabled("flutter-audit", "flutter")
            }
        }
        "-h" | "--help" | "help" => {
            print_usage();
            ExitCode::SUCCESS
        }
        "-V" | "--version" | "version" => {
            println!("zing {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        other => {
            if ai::has_ai_flag(&args[1..]) {
                ai::eprint_err(
                    "",
                    &format!("unknown subcommand '{other}'"),
                    Some("run 'zing --help'"),
                );
            } else {
                eprintln!("zing: unknown subcommand '{other}'");
                print_usage();
            }
            ExitCode::from(2)
        }
    }
}
