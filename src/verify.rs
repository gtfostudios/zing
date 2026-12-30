//! One-shot parallel verification gate (`zing verify`).
//!
//! Detects changed files via `git status --porcelain`, maps extensions to `.zing.toml` commands
//! (or smart zero-config defaults), runs selected checks concurrently, and emits a folded
//! pass/fail scorecard.

use crate::ai;
use crate::check;
use crate::config::{self, ZingConfig};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, ExitCode};

#[derive(Default)]
struct ChangedBuckets {
    php: Vec<String>,
    phtml: Vec<String>,
    rust: Vec<String>,
    sql: Vec<String>,
    js: Vec<String>,
    skill: Vec<String>,
    total: usize,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut diff_mode = true;
    let mut raw_mode = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut max_bytes: usize = 4096;
    let mut dir = ".".to_string();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--diff" => diff_mode = true,
            "--all" => diff_mode = false,
            "--raw" => raw_mode = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("verify", msg, None);
                        } else {
                            eprintln!("zing verify: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "--max-bytes" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = n.max(256);
                } else {
                    if ai_early {
                        ai::eprint_err("verify", "--max-bytes requires an integer", None);
                    } else {
                        eprintln!("zing verify: --max-bytes requires an integer");
                    }
                    return ExitCode::from(2);
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing verify [--diff | --all] [--raw] [--max-bytes <N>] [--ai] [--top <N>] [dir]"
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                if ai_early {
                    ai::eprint_err(
                        "verify",
                        &format!("unknown option '{other}'"),
                        Some("run 'zing verify --help'"),
                    );
                } else {
                    eprintln!("zing verify: unknown option '{other}'");
                }
                return ExitCode::from(2);
            }
            other => dir = other.to_string(),
        }
        i += 1;
    }

    let mode_label = if diff_mode { "diff" } else { "all" };
    let project_dir = Path::new(&dir);
    let cfg = config::load_project_config(project_dir);
    let files = collect_files(project_dir, diff_mode);
    if diff_mode && files.is_empty() && cfg.verify_always.is_empty() {
        if as_ai {
            let mut out = String::new();
            ai::write_header(
                &mut out,
                "verify",
                &[
                    ("mode", mode_label.to_string()),
                    ("files", "0".to_string()),
                    ("total", "0".to_string()),
                    ("pass", "0".to_string()),
                    ("fail", "0".to_string()),
                    ("ms", "0".to_string()),
                ],
            );
            print!("{out}");
        } else {
            println!("zing verify: no changed files");
        }
        return ExitCode::SUCCESS;
    }

    let buckets = classify_files(&files);
    let cmds = build_commands(project_dir, &cfg, &buckets);
    if cmds.is_empty() {
        if as_ai {
            let mut out = String::new();
            ai::write_header(
                &mut out,
                "verify",
                &[
                    ("mode", mode_label.to_string()),
                    ("files", buckets.total.to_string()),
                    ("total", "0".to_string()),
                    ("pass", "0".to_string()),
                    ("fail", "0".to_string()),
                    ("ms", "0".to_string()),
                ],
            );
            print!("{out}");
        } else {
            println!(
                "zing verify: {} file(s) changed, no matching checks configured",
                buckets.total
            );
        }
        return ExitCode::SUCCESS;
    }

    let mut check_args = vec!["--max-bytes".to_string(), max_bytes.to_string()];
    if raw_mode {
        check_args.push("--raw".to_string());
    }
    if as_ai {
        check_args.push("--ai".to_string());
        if let Some(n) = top {
            check_args.push("--top".to_string());
            check_args.push(n.to_string());
        }
    }

    // Run commands inside target project directory when not "."
    if project_dir != Path::new(".") {
        let dir_q = shell_quote(&project_dir.display().to_string());
        for cmd in cmds {
            check_args.push(format!("cd {dir_q} && {cmd}"));
        }
    } else {
        check_args.extend(cmds);
    }

    if as_ai {
        check::run_named(
            &check_args,
            "verify",
            &[
                ("mode", mode_label.to_string()),
                ("files", buckets.total.to_string()),
            ],
        )
    } else {
        check::run(&check_args)
    }
}

fn collect_files(dir: &Path, diff_mode: bool) -> Vec<String> {
    let args: &[&str] = if diff_mode {
        &["status", "--porcelain", "-uall"]
    } else {
        &["ls-files"]
    };
    let Ok(out) = Command::new("git").arg("-C").arg(dir).args(args).output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut files = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rel = if diff_mode {
            let status = line.get(0..2).unwrap_or("");
            if status.contains('D') {
                continue;
            }
            let raw = line.get(3..).unwrap_or("").trim();
            let raw = raw.rsplit(" -> ").next().unwrap_or(raw).trim_matches('"');
            raw
        } else {
            trimmed
        };
        if !rel.is_empty() && dir.join(rel).is_file() {
            files.push(rel.to_string());
        }
    }
    files
}

fn classify_files(files: &[String]) -> ChangedBuckets {
    let mut b = ChangedBuckets::default();
    for f in files {
        b.total += 1;
        let low = f.to_ascii_lowercase();
        if f.ends_with("SKILL.md") {
            b.skill.push(f.clone());
        } else if low.ends_with(".phtml") {
            b.phtml.push(f.clone());
        } else if low.ends_with(".php") {
            b.php.push(f.clone());
        } else if low.ends_with(".rs") || low.ends_with("/cargo.toml") || low == "cargo.toml" {
            b.rust.push(f.clone());
        } else if low.ends_with(".sql") {
            b.sql.push(f.clone());
        } else if low.ends_with(".js")
            || low.ends_with(".ts")
            || low.ends_with(".jsx")
            || low.ends_with(".tsx")
            || low.ends_with(".css")
        {
            b.js.push(f.clone());
        }
    }
    b
}

fn expand_cmd(template: &str, files: &[String]) -> String {
    if template.contains("{files}") {
        let joined = files
            .iter()
            .map(|f| shell_quote(f))
            .collect::<Vec<_>>()
            .join(" ");
        template.replace("{files}", &joined)
    } else {
        template.to_string()
    }
}

fn build_commands(dir: &Path, cfg: &ZingConfig, b: &ChangedBuckets) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut push = |cmd: String| {
        if !cmd.trim().is_empty() && seen.insert(cmd.clone()) {
            out.push(cmd);
        }
    };

    // Always-run repo checks
    for c in &cfg.verify_always {
        push(c.clone());
    }

    // PHP
    if !b.php.is_empty() {
        if !cfg.verify_php.is_empty() {
            for c in &cfg.verify_php {
                push(expand_cmd(c, &b.php));
            }
        } else {
            for f in b.php.iter().take(12) {
                push(format!("php -l {}", shell_quote(f)));
            }
            push("zing code-audit --diff .".to_string());
        }
    }

    // PHTML
    if !b.phtml.is_empty() {
        if !cfg.verify_phtml.is_empty() {
            for c in &cfg.verify_phtml {
                push(expand_cmd(c, &b.phtml));
            }
        } else {
            for f in b.phtml.iter().take(12) {
                push(format!("php -l {}", shell_quote(f)));
            }
            push("zing code-audit --diff .".to_string());
        }
    }

    // Rust
    if !b.rust.is_empty() {
        if !cfg.verify_rust.is_empty() {
            for c in &cfg.verify_rust {
                push(expand_cmd(c, &b.rust));
            }
        } else if dir.join("Cargo.toml").is_file() {
            push("cargo check --quiet".to_string());
            push("cargo test --quiet".to_string());
        } else {
            push("zing code-audit --diff .".to_string());
        }
        let cargo_changed = b.rust.iter().any(|f| {
            let low = f.to_ascii_lowercase();
            low == "cargo.toml" || low.ends_with("/cargo.toml")
        });
        if cargo_changed && config::user_config_dir().is_some_and(|d| d.join("libs.toml").is_file())
        {
            if cfg.public {
                push("zing libs check --public .".to_string());
            } else {
                push("zing libs check .".to_string());
            }
        }
    }

    // SQL
    if !b.sql.is_empty() {
        if !cfg.verify_sql.is_empty() {
            for c in &cfg.verify_sql {
                push(expand_cmd(c, &b.sql));
            }
        } else {
            push(expand_cmd("zing sql-lint {files}", &b.sql));
        }
    }

    // JS / TS / CSS
    if !b.js.is_empty() {
        if !cfg.verify_js.is_empty() {
            for c in &cfg.verify_js {
                push(expand_cmd(c, &b.js));
            }
        } else {
            push("zing code-audit --diff .".to_string());
        }
    }

    // Skills
    if !b.skill.is_empty() {
        if !cfg.verify_skill.is_empty() {
            for c in &cfg.verify_skill {
                push(expand_cmd(c, &b.skill));
            }
        } else {
            push(expand_cmd(
                "zing skill-audit --strict --telegraphic {files}",
                &b.skill,
            ));
        }
    }

    // Collapse `php -l 'a.php' 'b.php'` loops safely: PHP CLI only lints 1 file per call
    // unless wrapped in a tiny loop; rewrite multi-file `php -l f1 f2` cleanly.
    out.into_iter()
        .map(|cmd| {
            if cmd.starts_with("php -l ") && cmd.matches("' '").count() > 0 {
                let rest = &cmd["php -l ".len()..];
                format!("for f in {rest}; do php -l \"$f\" || exit 1; done")
            } else {
                cmd
            }
        })
        .collect()
}

pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_extensions_and_dedups_commands() {
        let files = vec![
            "app/Controllers/Home.php".to_string(),
            "app/Views/home/index.phtml".to_string(),
            "db/001.sql".to_string(),
            "skills/demo/SKILL.md".to_string(),
        ];
        let b = classify_files(&files);
        assert_eq!(b.php.len(), 1);
        assert_eq!(b.phtml.len(), 1);
        assert_eq!(b.sql.len(), 1);
        assert_eq!(b.skill.len(), 1);

        let cfg = ZingConfig {
            verify_php: vec![
                "php -l {files}".to_string(),
                "zing code-audit --diff .".to_string(),
            ],
            verify_phtml: vec![
                "php -l {files}".to_string(),
                "zing code-audit --diff .".to_string(),
            ],
            ..ZingConfig::default()
        };
        let cmds = build_commands(Path::new("/tmp/nope"), &cfg, &b);
        assert!(cmds.iter().any(|c| c == "zing code-audit --diff ."));
        assert_eq!(
            cmds.iter()
                .filter(|c| *c == "zing code-audit --diff .")
                .count(),
            1
        );
        assert!(cmds.iter().any(|c| c.contains("zing sql-lint")));
        assert!(cmds.iter().any(|c| c.contains("zing skill-audit")));
    }

    #[test]
    fn wraps_multi_file_php_lint_into_loop() {
        let b = ChangedBuckets {
            php: vec!["a.php".to_string(), "b.php".to_string()],
            total: 2,
            ..ChangedBuckets::default()
        };
        let cfg = ZingConfig {
            verify_php: vec!["php -l {files}".to_string()],
            ..ZingConfig::default()
        };
        let cmds = build_commands(Path::new("/tmp/nope"), &cfg, &b);
        assert_eq!(cmds.len(), 1);
        assert!(cmds[0].starts_with("for f in "));
        assert!(cmds[0].contains("php -l \"$f\""));
    }
}
