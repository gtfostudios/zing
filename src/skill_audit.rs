use crate::ai;
use crate::config::load_public_blocklist;
use crate::plugins::discover_inventory;
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

// Tier-1 (frontmatter description — paid on EVERY turn): target <=55 tokens (~220c), warn >65 (~260c), error >95 (~380c)
const DESC_WARN_CHARS: usize = 260;
const DESC_ERROR_CHARS: usize = 380;

// Tier-2 (SKILL.md body — paid on trigger): default warn >180L / >1800t; --telegraphic warn >120L / >1100t
const LINES_WARN: usize = 180;
const LINES_TELEGRAPHIC_WARN: usize = 120;
const LINES_ERROR: usize = 300;
const BODY_TOKENS_WARN: usize = 1800;
const BODY_TOKENS_TELEGRAPHIC_WARN: usize = 1100;

/// Built-in Antigravity skills that custom skills must NEVER shadow or duplicate.
const BUILTIN_AGY_SKILLS: &[&str] = &[
    "agy-customizations",
    "antigravity-guide",
    "antigravity_guide",
    "automation",
    "conversations",
    "document-deliverables",
    "document_deliverables",
    "generative-ui",
    "generative_ui",
    "mcp-app-development",
    "memory",
    "migrate-agent-settings",
    "migrate-workflows",
    "native-swarm",
    "native_swarm",
    "native_swarm_coordination",
    "native_swarm_sizing",
    "permissioned-github",
    "plugin",
    "run-workflow",
    "swarm",
    "swarm-monitor",
    "swarm_monitor",
    "swarm-narrator",
    "swarm_narrator",
    "swarm-pane",
    "swarm_pane",
    "theme",
    "ui-plugin-navigation",
];

/// Conversational filler phrases (STE100 / telegraphic violations) checked via `--telegraphic`.
const PROSE_FILLER: &[&str] = &[
    "you should ",
    "make sure to ",
    "remember to ",
    "it is important ",
    "it's important ",
    "please ensure ",
    "in order to ",
    "this helps ensure",
    "be sure to ",
];

/// Universal infrastructure/host tokens forbidden in `--public` skills.
/// Org/user-specific names are loaded from `--blocklist <file>`, `$ZING_PUBLIC_BLOCKLIST`,
/// or `~/.config/zing/public-blocklist.txt` (never hardcoded).
const UNIVERSAL_PRIVATE_LEAK_TOKENS: &[&str] = &[
    "/var/www/",
    "~/.ssh/",
    concat!("-----begin ", "openssh private key-----"),
    concat!("-----begin ", "rsa private key-----"),
    concat!("-----begin ", "ec private key-----"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Severity {
    Error,
    Warn,
}

#[derive(Debug)]
struct Finding {
    severity: Severity,
    message: String,
}

struct SkillReport {
    path: PathBuf,
    name: String,
    managed: bool,
    lines: usize,
    desc_chars: usize,
    body_tokens: usize,
    findings: Vec<Finding>,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut strict = false;
    let mut telegraphic = false;
    let mut public_mode = false;
    let mut blocklist_arg: Option<PathBuf> = None;
    let mut check_git = false;
    let mut diff_before: Option<PathBuf> = None;
    let mut verify_split: Option<(PathBuf, PathBuf, PathBuf)> = None;
    let mut skip_managed = false;
    let mut quiet_pass = false;
    let mut doctor_mode = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut targets: Vec<PathBuf> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--strict" => strict = true,
            "--telegraphic" => telegraphic = true,
            "--public" => public_mode = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("skill-audit", msg, None);
                        } else {
                            eprintln!("zing skill-audit: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "--blocklist" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    blocklist_arg = Some(PathBuf::from(p));
                } else {
                    if ai_early {
                        ai::eprint_err("skill-audit", "--blocklist requires a file path", None);
                    } else {
                        eprintln!("zing skill-audit: --blocklist requires a file path");
                    }
                    return ExitCode::from(2);
                }
            }
            "--check-git" => check_git = true,
            "--doctor" => doctor_mode = true,
            "--diff" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    diff_before = Some(PathBuf::from(p));
                } else {
                    if ai_early {
                        ai::eprint_err("skill-audit", "--diff requires <before_SKILL.md>", None);
                    } else {
                        eprintln!("zing skill-audit: --diff requires <before_SKILL.md>");
                    }
                    return ExitCode::from(2);
                }
            }
            "--verify-split" => {
                if i + 3 >= args.len() {
                    if ai_early {
                        ai::eprint_err(
                            "skill-audit",
                            "--verify-split requires 3 paths: <original.md> <public.md> <private.md>",
                            None,
                        );
                    } else {
                        eprintln!(
                            "zing skill-audit: --verify-split requires 3 paths: <original.md> <public.md> <private.md>"
                        );
                    }
                    return ExitCode::from(2);
                }
                verify_split = Some((
                    PathBuf::from(&args[i + 1]),
                    PathBuf::from(&args[i + 2]),
                    PathBuf::from(&args[i + 3]),
                ));
                i += 3;
            }
            "--skip-managed" => skip_managed = true,
            "--issues-only" | "-q" => quiet_pass = true,
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing skill-audit [--strict] [--telegraphic] [--public] [--blocklist <file>] [--check-git] [--diff <before.md>] [--verify-split <orig.md> <pub.md> <priv.md>] [--doctor [workspace]] [--skip-managed] [--issues-only] [--ai] [--top <N>] [dir_or_SKILL.md...]"
                );
                return ExitCode::SUCCESS;
            }
            other => targets.push(PathBuf::from(other)),
        }
        i += 1
    }

    let custom_blocklist = if public_mode {
        load_public_blocklist(blocklist_arg.as_deref())
    } else {
        Vec::new()
    };

    if let Some((orig, pub_p, priv_p)) = verify_split {
        return run_verify_split(
            &orig,
            &pub_p,
            &priv_p,
            strict,
            telegraphic,
            public_mode,
            &custom_blocklist,
        );
    }

    if doctor_mode {
        let ws = targets
            .first()
            .cloned()
            .unwrap_or_else(|| PathBuf::from("."));
        return run_doctor(&ws, strict, as_ai, top);
    }

    if diff_before.is_some() && targets.len() != 1 {
        if as_ai {
            ai::eprint_err(
                "skill-audit",
                "--diff <before.md> requires exactly 1 target SKILL.md or skill directory",
                None,
            );
        } else {
            eprintln!("zing skill-audit: --diff <before.md> requires exactly 1 target SKILL.md or skill directory");
        }
        return ExitCode::from(2);
    }

    if targets.is_empty() {
        if let Ok(home) = env::var("HOME") {
            let global = PathBuf::from(home).join(".gemini/config/skills");
            if global.is_dir() {
                targets.push(global);
            }
        }
        let local = PathBuf::from(".agents/skills");
        if local.is_dir() {
            targets.push(local);
        }
    }

    let skill_files = collect_skill_files(&targets, skip_managed);
    if skill_files.is_empty() {
        if as_ai {
            ai::eprint_err(
                "skill-audit",
                "no SKILL.md files found",
                Some("pass a skills directory or SKILL.md path"),
            );
        } else {
            eprintln!("zing skill-audit: no SKILL.md files found");
        }
        return ExitCode::from(2);
    }

    let before_override = match &diff_before {
        Some(p) => match fs::read_to_string(p) {
            Ok(s) => Some(s),
            Err(e) => {
                if as_ai {
                    ai::eprint_err(
                        "skill-audit",
                        &format!("failed reading {}: {e}", p.display()),
                        None,
                    );
                } else {
                    eprintln!("zing skill-audit: failed reading {}: {e}", p.display());
                }
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    let mut reports: Vec<SkillReport> = skill_files
        .into_iter()
        .map(|(p, managed)| {
            audit_skill_file(
                &p,
                managed,
                telegraphic,
                public_mode,
                &custom_blocklist,
                check_git,
                before_override.as_deref(),
            )
        })
        .collect();

    reports.sort_by(|a, b| {
        let ae = a
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count();
        let be = b
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count();
        let aw = a
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Warn)
            .count();
        let bw = b
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Warn)
            .count();
        be.cmp(&ae)
            .then_with(|| bw.cmp(&aw))
            .then_with(|| b.body_tokens.cmp(&a.body_tokens))
            .then_with(|| a.name.cmp(&b.name))
    });

    if as_ai {
        let (out, fail_skills, warn_skills) = render_skills_ai(&reports, quiet_pass, top);
        print!("{out}");
        return if fail_skills > 0 || (strict && warn_skills > 0) {
            ExitCode::from(1)
        } else {
            ExitCode::SUCCESS
        };
    }

    let mut total_desc_chars = 0usize;
    let mut total_lines = 0usize;
    let mut total_body_tokens = 0usize;
    let mut pass_count = 0usize;
    let mut warn_skills = 0usize;
    let mut fail_skills = 0usize;

    for r in &reports {
        total_desc_chars += r.desc_chars;
        total_lines += r.lines;
        total_body_tokens += r.body_tokens;
        let errs = r
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count();
        let warns = r
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Warn)
            .count();

        let tag = if r.managed { " [managed]" } else { "" };
        let t1_tok = r.desc_chars.div_ceil(4);
        if errs > 0 {
            fail_skills += 1;
            println!(
                "FAIL {:<28} {:>3}L (~{:>4}t body) | {:>3}c (~{:>2}t) desc{} ({})",
                r.name,
                r.lines,
                r.body_tokens,
                r.desc_chars,
                t1_tok,
                tag,
                r.path.display()
            );
        } else if warns > 0 {
            warn_skills += 1;
            println!(
                "WARN {:<28} {:>3}L (~{:>4}t body) | {:>3}c (~{:>2}t) desc{} ({})",
                r.name,
                r.lines,
                r.body_tokens,
                r.desc_chars,
                t1_tok,
                tag,
                r.path.display()
            );
        } else {
            pass_count += 1;
            if !quiet_pass {
                println!(
                    "PASS {:<28} {:>3}L (~{:>4}t body) | {:>3}c (~{:>2}t) desc{}",
                    r.name, r.lines, r.body_tokens, r.desc_chars, t1_tok, tag
                );
            }
        }

        for f in &r.findings {
            let sev = match f.severity {
                Severity::Error => "ERROR",
                Severity::Warn => "WARN",
            };
            println!("  [{sev}] {}", f.message);
        }
    }

    let est_desc_tokens = total_desc_chars.div_ceil(4);
    println!(
        "---\nAudited {} skills ({} PASS, {} WARN, {} FAIL) | Tier-1 always-on: {}c (~{} tok/turn) | Tier-2 total: {}L (~{} tok)",
        reports.len(),
        pass_count,
        warn_skills,
        fail_skills,
        total_desc_chars,
        est_desc_tokens,
        total_lines,
        total_body_tokens
    );

    if fail_skills > 0 || (strict && warn_skills > 0) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn render_skills_ai(
    reports: &[SkillReport],
    quiet_pass: bool,
    top: Option<usize>,
) -> (String, usize, usize) {
    let mut total_desc_chars = 0usize;
    let mut total_body_tokens = 0usize;
    let mut pass_count = 0usize;
    let mut warn_skills = 0usize;
    let mut fail_skills = 0usize;
    let mut all_findings: Vec<(&str, &str, &str)> = Vec::new();
    let mut visible_skills: Vec<(&SkillReport, &str, usize, usize)> = Vec::new();

    for r in reports {
        total_desc_chars += r.desc_chars;
        total_body_tokens += r.body_tokens;
        let errs = r
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count();
        let warns = r
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Warn)
            .count();
        let status = if errs > 0 {
            fail_skills += 1;
            "fail"
        } else if warns > 0 {
            warn_skills += 1;
            "warn"
        } else {
            pass_count += 1;
            "pass"
        };
        if !(quiet_pass && status == "pass") {
            visible_skills.push((r, status, errs, warns));
        }
        for f in &r.findings {
            let sev = match f.severity {
                Severity::Error => "error",
                Severity::Warn => "warn",
            };
            all_findings.push((r.name.as_str(), sev, f.message.as_str()));
        }
    }

    let est_desc_tokens = total_desc_chars.div_ceil(4);
    let mut out = String::with_capacity(256 + visible_skills.len().min(32) * 80);
    ai::write_header(
        &mut out,
        "skill-audit",
        &[
            ("skills", reports.len().to_string()),
            ("pass", pass_count.to_string()),
            ("warn", warn_skills.to_string()),
            ("fail", fail_skills.to_string()),
            ("findings", all_findings.len().to_string()),
            ("t1_tok", est_desc_tokens.to_string()),
            ("t2_tok", total_body_tokens.to_string()),
        ],
    );

    if !visible_skills.is_empty() {
        let total = visible_skills.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(
            &mut out,
            "skills",
            shown,
            total,
            None,
            &[
                "status", "name", "lines", "body_tok", "desc_tok", "errs", "warns",
            ],
        );
        for &(r, status, errs, warns) in visible_skills.iter().take(shown) {
            let lines_s = r.lines.to_string();
            let body_s = r.body_tokens.to_string();
            let desc_s = r.desc_chars.div_ceil(4).to_string();
            let errs_s = errs.to_string();
            let warns_s = warns.to_string();
            ai::write_row(
                &mut out,
                &[
                    (status, 0),
                    (&r.name, 40),
                    (&lines_s, 0),
                    (&body_s, 0),
                    (&desc_s, 0),
                    (&errs_s, 0),
                    (&warns_s, 0),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total} | --issues-only"),
        );
    }

    if !all_findings.is_empty() {
        let total = all_findings.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(
            &mut out,
            "findings",
            shown,
            total,
            None,
            &["skill", "sev", "msg"],
        );
        for &(skill, sev, msg) in all_findings.iter().take(shown) {
            ai::write_row(&mut out, &[(skill, 40), (sev, 0), (msg, ai::TEXT_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }

    (out, fail_skills, warn_skills)
}

fn is_managed_skill_dir(dir: &Path) -> bool {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            if let Some(n) = e.file_name().to_str() {
                if n.starts_with(".managed-by-") {
                    return true;
                }
            }
        }
    }
    false
}

fn collect_skill_files(targets: &[PathBuf], skip_managed: bool) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    for t in targets {
        if t.is_file() {
            let managed = t.parent().map(is_managed_skill_dir).unwrap_or(false);
            if !(skip_managed && managed) {
                out.push((t.clone(), managed));
            }
            continue;
        }
        let direct = t.join("SKILL.md");
        if direct.is_file() {
            let managed = is_managed_skill_dir(t);
            if !(skip_managed && managed) {
                out.push((direct, managed));
            }
            continue;
        }
        if let Ok(entries) = fs::read_dir(t) {
            let mut subdirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            subdirs.sort();
            for sub in subdirs {
                let sk = sub.join("SKILL.md");
                if sk.is_file() {
                    let managed = is_managed_skill_dir(&sub);
                    if !(skip_managed && managed) {
                        out.push((sk, managed));
                    }
                }
            }
        }
    }
    out
}

fn audit_skill_file(
    path: &Path,
    managed: bool,
    check_telegraphic: bool,
    check_public: bool,
    custom_blocklist: &[String],
    check_git: bool,
    diff_before: Option<&str>,
) -> SkillReport {
    let folder_name = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();

    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            return SkillReport {
                path: path.to_path_buf(),
                name: folder_name,
                managed,
                lines: 0,
                desc_chars: 0,
                body_tokens: 0,
                findings: vec![Finding {
                    severity: Severity::Error,
                    message: format!("Read error: {e}"),
                }],
            };
        }
    };

    let lines = content.lines().count();
    let mut findings = Vec::new();

    // 1. Parse YAML frontmatter
    let (fm_name, fm_desc, body) = match parse_frontmatter(&content) {
        Some(parsed) => parsed,
        None => {
            findings.push(Finding {
                severity: Severity::Error,
                message: "Missing valid YAML frontmatter (--- ... ---)".to_string(),
            });
            (String::new(), String::new(), content.as_str())
        }
    };

    let body_tokens = body.len().div_ceil(4);

    let name = if fm_name.is_empty() {
        findings.push(Finding {
            severity: Severity::Error,
            message: "Missing 'name:' in frontmatter".to_string(),
        });
        folder_name.clone()
    } else {
        if !fm_name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            findings.push(Finding {
                severity: Severity::Error,
                message: format!(
                    "Frontmatter name '{fm_name}' must be lowercase hyphenated ([a-z0-9-]+)"
                ),
            });
        }
        let is_canonical_skill_md = path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|f| f == "SKILL.md");
        if is_canonical_skill_md && fm_name != folder_name {
            findings.push(Finding {
                severity: Severity::Error,
                message: format!(
                    "Frontmatter name '{fm_name}' does not match directory '{folder_name}' (causes silent routing/shadow bugs)"
                ),
            });
        }
        let is_builtin_dir = path
            .to_string_lossy()
            .contains("antigravity-cli/builtin/skills");
        if !is_builtin_dir && BUILTIN_AGY_SKILLS.contains(&fm_name.as_str()) {
            findings.push(Finding {
                severity: Severity::Error,
                message: format!(
                    "Skill '{fm_name}' shadows a built-in Antigravity skill (do not reinvent built-in agy skills)"
                ),
            });
        }
        fm_name
    };

    // 2. Tier-1 router frontmatter checks
    let desc_chars = fm_desc.chars().count();
    if fm_desc.is_empty() {
        findings.push(Finding {
            severity: Severity::Error,
            message: "Missing 'description:' in frontmatter".to_string(),
        });
    } else {
        if desc_chars > DESC_ERROR_CHARS {
            findings.push(Finding {
                severity: Severity::Error,
                message: format!(
                    "Tier-1 description is {desc_chars}c (~{}t; max {DESC_ERROR_CHARS}c, target <=240c / ~60t)",
                    desc_chars.div_ceil(4)
                ),
            });
        } else if desc_chars > DESC_WARN_CHARS {
            findings.push(Finding {
                severity: Severity::Warn,
                message: format!(
                    "Tier-1 description is {desc_chars}c (~{}t; target <=240c / ~60t, paid every turn)",
                    desc_chars.div_ceil(4)
                ),
            });
        } else if desc_chars < 40 {
            findings.push(Finding {
                severity: Severity::Warn,
                message: format!(
                    "Tier-1 description too short ({desc_chars}c); state domain + trigger + boundary"
                ),
            });
        }

        let dlow = fm_desc.to_ascii_lowercase();
        let has_trigger = dlow.contains("when ")
            || dlow.contains("trigger")
            || dlow.contains("use to ")
            || dlow.contains("use for ")
            || dlow.contains("activate")
            || dlow.contains("load ")
            || dlow.contains("only for");
        if !has_trigger {
            findings.push(Finding {
                severity: Severity::Warn,
                message:
                    "Tier-1 description lacks explicit trigger ('Trigger ONLY when...' / 'Use when...')"
                        .to_string(),
            });
        }

        let has_boundary = dlow.contains("only")
            || dlow.contains("never")
            || dlow.contains("skip")
            || dlow.contains("do not")
            || dlow.contains("don't")
            || dlow.contains("not for")
            || dlow.contains("defer ");
        if !has_boundary {
            findings.push(Finding {
                severity: Severity::Warn,
                message:
                    "Tier-1 description lacks negative boundary ('ONLY' / 'never' / 'skip' / 'defer')"
                        .to_string(),
            });
        }
    }

    // 3. Tier-2 body size & progressive disclosure checks
    let line_warn = if check_telegraphic {
        LINES_TELEGRAPHIC_WARN
    } else {
        LINES_WARN
    };
    let tok_warn = if check_telegraphic {
        BODY_TOKENS_TELEGRAPHIC_WARN
    } else {
        BODY_TOKENS_WARN
    };
    if lines > LINES_ERROR {
        findings.push(Finding {
            severity: Severity::Error,
            message: format!(
                "Tier-2 body is {lines}L (~{body_tokens}t; max {LINES_ERROR}L); offload lookup tables/recipes to references/*.md"
            ),
        });
    } else if lines > line_warn || body_tokens > tok_warn {
        findings.push(Finding {
            severity: Severity::Warn,
            message: format!(
                "Tier-2 body is {lines}L (~{body_tokens}t; warn >{line_warn}L / >{tok_warn}t); offload lookup tables/recipes to references/"
            ),
        });
    }

    // 4. Anti-wheel-reinvention checks (retired legacy MCP wrappers)
    for retired in [
        "agy-fast_fast",
        "batch_search",
        "apply_edits",
        "read_slices",
        "quick_outline",
    ] {
        if body.contains(retired) && name != "skill-architect" {
            findings.push(Finding {
                severity: Severity::Error,
                message: format!(
                    "References retired MCP tool '{retired}' (use native agent tools + zing)"
                ),
            });
        }
    }

    if body.contains("grep -r ") || body.contains("grep -rn ") {
        findings.push(Finding {
            severity: Severity::Warn,
            message: "Instructs recursive 'grep -r'; prefer 'rg' (ripgrep)".to_string(),
        });
    }

    // 4b. Hybrid Compute Constitution check: flag oversized inline shell/python blocks (>20L)
    if check_telegraphic {
        for (lang, block_lines) in find_oversized_script_blocks(body, 20) {
            findings.push(Finding {
                severity: Severity::Warn,
                message: format!(
                    "Inline fenced '{lang}' block is {block_lines} lines (>20L); offload to a Rust CLI subcommand or Tier-3 scripts/ file"
                ),
            });
        }
    }

    // 5. Optional STE100 / telegraphic prose-fat lint (--telegraphic)
    if check_telegraphic {
        let lower_body = strip_fenced_blocks(body).to_ascii_lowercase();
        let mut hits = Vec::new();
        for phrase in PROSE_FILLER {
            if lower_body.contains(phrase) {
                hits.push(phrase.trim());
            }
        }
        if !hits.is_empty() {
            findings.push(Finding {
                severity: Severity::Warn,
                message: format!(
                    "STE100 conversational filler detected ({}); rewrite as direct imperatives",
                    hits.join(", ")
                ),
            });
        }
    }

    // 6. Relative markdown link existence check
    if let Some(skill_dir) = path.parent() {
        check_relative_links(body, skill_dir, &mut findings);

        // 6b. Public zero-leakage firewall (--public) across entire skill package
        if check_public {
            let pkg_text = load_skill_package_text(skill_dir, &content);
            let leaks = find_private_leaks(&pkg_text, custom_blocklist);
            if !leaks.is_empty() {
                findings.push(Finding {
                    severity: Severity::Error,
                    message: format!(
                        "Public leak firewall blocked private identifier(s): {}",
                        leaks.join(", ")
                    ),
                });
            }
        }

        // 7. Lossless technical-literal preservation check (--diff <before> or --check-git)
        let before_src = if let Some(explicit) = diff_before {
            Some(explicit.to_string())
        } else if check_git {
            read_git_head_content(path)
        } else {
            None
        };

        if let Some(before_text) = before_src {
            let combined_after = load_skill_package_text(skill_dir, &content);
            let lost = find_lost_technical_literals(&before_text, &combined_after);
            if !lost.is_empty() {
                let preview: Vec<String> = lost.iter().take(12).map(|s| format!("`{s}`")).collect();
                let suffix = if lost.len() > 12 {
                    format!(" (+{} more)", lost.len() - 12)
                } else {
                    String::new()
                };
                findings.push(Finding {
                    severity: Severity::Warn,
                    message: format!(
                        "Lossless guardrail: {} technical literal(s) from previous version missing in SKILL.md + references/: {}{suffix}",
                        lost.len(),
                        preview.join(", ")
                    ),
                });
            }
        }
    }

    SkillReport {
        path: path.to_path_buf(),
        name,
        managed,
        lines,
        desc_chars,
        body_tokens,
        findings,
    }
}

/// Concatenate SKILL.md + all text files under references/, scripts/, examples/, resources/
/// so literals relocated via Tier-3 progressive disclosure count as preserved.
fn load_skill_package_text(skill_dir: &Path, main_content: &str) -> String {
    let mut all = String::with_capacity(main_content.len() * 2);
    all.push_str(main_content);
    for sub in ["references", "scripts", "examples", "resources"] {
        let dir = skill_dir.join(sub);
        if dir.is_dir() {
            append_dir_texts(&dir, &mut all);
        }
    }
    all
}

fn append_dir_texts(dir: &Path, out: &mut String) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                append_dir_texts(&p, out);
            } else if let Ok(txt) = fs::read_to_string(&p) {
                out.push('\n');
                out.push_str(&txt);
            }
        }
    }
}

fn read_git_head_content(path: &Path) -> Option<String> {
    let canon = fs::canonicalize(path).ok()?;
    let parent = canon.parent()?;
    let top_out = Command::new("git")
        .arg("-C")
        .arg(parent)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !top_out.status.success() {
        return None;
    }
    let repo_root = PathBuf::from(String::from_utf8_lossy(&top_out.stdout).trim());
    let rel = canon.strip_prefix(&repo_root).ok()?;
    let spec = format!("HEAD:{}", rel.to_string_lossy());
    let show_out = Command::new("git")
        .arg("-C")
        .arg(&repo_root)
        .args(["show", &spec])
        .output()
        .ok()?;
    if show_out.status.success() {
        Some(String::from_utf8_lossy(&show_out.stdout).to_string())
    } else {
        None
    }
}

/// Extract concrete technical literals from `before` (body only, skipping YAML frontmatter)
/// and report any that vanish completely from `after_package` (SKILL.md + references/ + scripts/).
fn find_lost_technical_literals(before_full: &str, after_package: &str) -> Vec<String> {
    let before_body = parse_frontmatter(before_full)
        .map(|(_, _, b)| b)
        .unwrap_or(before_full);

    let literals = extract_technical_literals(before_body);
    literals
        .into_iter()
        .filter(|lit| !after_package.contains(lit.as_str()))
        .collect()
}

fn extract_technical_literals(body: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();

    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            continue;
        }
        // 1. Inline backticked spans (`...`)
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                let start = i + 1;
                if let Some(end_rel) = line[start..].find('`') {
                    let span = line[start..start + end_rel].trim();
                    if is_technical_span(span) {
                        set.insert(span.to_string());
                    }
                    i = start + end_rel + 1;
                    continue;
                }
            }
            i += 1;
        }

        // 2. Un-backticked hard tokens: octal modes (0640/0750), ports (:8092), IPs (192.168.x.y), abs paths
        for raw_tok in line.split_whitespace() {
            let tok = raw_tok.trim_matches(|c: char| {
                matches!(
                    c,
                    '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '"' | '\'' | '`'
                )
            });
            let tok = tok.trim_end_matches('.');
            let flag_tok = tok.split('=').next().unwrap_or(tok);
            if is_octal_mode(tok)
                || is_port_token(tok)
                || is_ipv4_or_host_port(tok)
                || is_abs_tech_path(tok)
            {
                set.insert(tok.to_string());
            } else if is_cli_long_flag(flag_tok) {
                set.insert(flag_tok.to_string());
            }
        }
    }

    set
}

fn is_cli_long_flag(t: &str) -> bool {
    t.starts_with("--")
        && t.len() >= 4
        && t.as_bytes()[2].is_ascii_alphanumeric()
        && t[2..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_technical_span(span: &str) -> bool {
    if span.len() < 2 || span.len() > 80 {
        return false;
    }
    // Skip generic placeholders / wildcards
    if span.contains('<')
        || span.contains('>')
        || span.contains("...")
        || matches!(span, "foo" | "bar" | "baz" | "example" | "true" | "false")
    {
        return false;
    }
    // Must look technical: path, flag, code identifier, port, assignment, SQL/CLI command, or snake/camel/kebab token
    let has_tech_punct = span.contains('/')
        || span.contains('_')
        || span.contains("::")
        || span.contains("--")
        || span.contains('=')
        || span.contains(':')
        || span.contains('.')
        || span.starts_with('$')
        || span.starts_with('@');
    let has_camel_or_digit = span.chars().any(|c| c.is_ascii_digit())
        || (span.chars().any(|c| c.is_ascii_uppercase())
            && span.chars().any(|c| c.is_ascii_lowercase())
            && !span.contains(' '));
    let word_count = span.split_whitespace().count();

    (has_tech_punct || has_camel_or_digit) && word_count <= 6
}

fn is_octal_mode(t: &str) -> bool {
    t.len() == 4 && t.starts_with('0') && t.bytes().all(|b| (b'0'..=b'7').contains(&b))
}

fn is_port_token(t: &str) -> bool {
    if let Some(num) = t.strip_prefix(':') {
        (2..=5).contains(&num.len()) && num.bytes().all(|b| b.is_ascii_digit())
    } else {
        false
    }
}

fn is_ipv4_or_host_port(t: &str) -> bool {
    let host = t.split(':').next().unwrap_or(t);
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn is_abs_tech_path(t: &str) -> bool {
    (t.starts_with("/var/")
        || t.starts_with("/home/")
        || t.starts_with("/etc/")
        || t.starts_with("/usr/")
        || t.starts_with("/run/"))
        && !t.contains('<')
        && !t.contains('*')
        && !t.contains('{')
}

fn strip_fenced_blocks(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut in_fence = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Detect inline fenced shell/python blocks exceeding `max_lines` inside SKILL.md bodies.
fn find_oversized_script_blocks(body: &str, max_lines: usize) -> Vec<(String, usize)> {
    let mut hits = Vec::new();
    let mut in_fence = false;
    let mut fence_lang = String::new();
    let mut count = 0usize;

    for line in body.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("```") {
            if !in_fence {
                in_fence = true;
                fence_lang = rest
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                count = 0;
            } else {
                if count > max_lines
                    && matches!(
                        fence_lang.as_str(),
                        "sh" | "bash" | "zsh" | "shell" | "python" | "py" | "python3"
                    )
                {
                    hits.push((fence_lang.clone(), count));
                }
                in_fence = false;
                fence_lang.clear();
                count = 0;
            }
            continue;
        }
        if in_fence {
            count += 1;
        }
    }
    hits
}

fn parse_frontmatter(content: &str) -> Option<(String, String, &str)> {
    let trimmed = content.trim_start_matches('\u{feff}');
    let rest = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))?;
    let end_idx = rest.find("\n---")?;
    let yaml = &rest[..end_idx];
    let after_delim = &rest[end_idx + 4..];
    let body = after_delim
        .strip_prefix('\n')
        .or_else(|| after_delim.strip_prefix("\r\n"))
        .unwrap_or(after_delim);

    let mut name = String::new();
    let mut desc = String::new();
    let mut in_desc_block = false;

    for raw in yaml.lines() {
        let t = raw.trim();
        if in_desc_block {
            if raw.starts_with(' ') || raw.starts_with('\t') {
                if !desc.is_empty() {
                    desc.push(' ');
                }
                desc.push_str(t);
                continue;
            } else {
                in_desc_block = false;
            }
        }

        if let Some(val) = t.strip_prefix("name:") {
            name = val.trim().trim_matches(['"', '\'']).to_string();
        } else if let Some(val) = t.strip_prefix("description:") {
            let v = val.trim();
            if v == ">-" || v == ">" || v == "|" || v == "|-" || v.is_empty() {
                in_desc_block = true;
            } else {
                desc = v.trim_matches(['"', '\'']).to_string();
            }
        }
    }

    Some((name, desc, body))
}

fn check_relative_links(body: &str, skill_dir: &Path, findings: &mut Vec<Finding>) {
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let stripped = strip_inline_code(line);
        let mut search = stripped.as_str();
        while let Some(idx) = search.find("](") {
            let after = &search[idx + 2..];
            let Some(close) = after.find(')') else {
                break;
            };
            let target = after[..close].trim();
            search = &after[close + 1..];

            if target.is_empty()
                || target.starts_with('#')
                || target.contains("://")
                || target.starts_with("mailto:")
                || target.contains('<')
                || target.contains('{')
                || target.contains('*')
            {
                continue;
            }
            let clean = target.split('#').next().unwrap_or(target);
            if clean.is_empty() {
                continue;
            }
            let resolved = skill_dir.join(clean);
            if !resolved.exists() {
                findings.push(Finding {
                    severity: Severity::Error,
                    message: format!("Broken relative link target: '{clean}'"),
                });
            }
        }
    }
}

fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_tick = false;
    for c in line.chars() {
        if c == '`' {
            in_tick = !in_tick;
        } else if !in_tick {
            out.push(c);
        }
    }
    out
}

fn find_private_leaks(pkg_text: &str, custom_blocklist: &[String]) -> Vec<String> {
    let mut found = BTreeSet::new();
    let lower = pkg_text.to_ascii_lowercase();

    for tok in UNIVERSAL_PRIVATE_LEAK_TOKENS {
        if lower.contains(tok) {
            found.insert((*tok).to_string());
        }
    }
    for tok in custom_blocklist {
        if !tok.is_empty() && lower.contains(tok.as_str()) {
            found.insert(tok.clone());
        }
    }

    // Check for RFC1918 LAN IPv4 addresses (192.168.x.y, 10.x.y.z, 172.16..31.x.y)
    for raw in pkg_text.split(|c: char| !c.is_ascii_digit() && c != '.') {
        let cand = raw.trim_matches('.');
        if is_rfc1918_ipv4(cand) {
            found.insert(cand.to_string());
        }
    }

    found.into_iter().collect()
}

fn is_rfc1918_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    let Ok(a) = parts[0].parse::<u8>() else {
        return false;
    };
    let Ok(b) = parts[1].parse::<u8>() else {
        return false;
    };
    if parts[2].parse::<u8>().is_err() || parts[3].parse::<u8>().is_err() {
        return false;
    }
    (a == 192 && b == 168) || a == 10 || (a == 172 && (16..=31).contains(&b))
}

const AGY_BUDGET_TOKENS: usize = 20_000;
const TRIGGER_STOPWORDS: &[&str] = &[
    "trigger",
    "only",
    "when",
    "editing",
    "creating",
    "writing",
    "updating",
    "auditing",
    "running",
    "using",
    "working",
    "building",
    "testing",
    "reviewing",
    "inspecting",
    "files",
    "file",
    "code",
    "standards",
    "standard",
    "module",
    "modules",
    "service",
    "services",
    "project",
    "projects",
    "changes",
    "tasks",
    "task",
    "work",
    "rules",
    "before",
    "after",
    "across",
    "inside",
    "for",
    "with",
    "and",
    "the",
    "or",
    "in",
    "to",
    "of",
    "on",
    "via",
    "from",
    "into",
    "that",
    "this",
    "any",
    "all",
];

fn positive_trigger_keywords(desc: &str) -> BTreeSet<String> {
    let low = desc.to_ascii_lowercase();
    let positive = low
        .split("; skip")
        .next()
        .unwrap_or(&low)
        .split("; never")
        .next()
        .unwrap_or(&low);
    let mut set = BTreeSet::new();
    for tok in positive.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_') {
        let clean = tok.trim_matches(|c: char| c == '-' || c == '_');
        if clean.len() >= 3 && !TRIGGER_STOPWORDS.contains(&clean) {
            set.insert(clean.to_string());
        }
    }
    set
}

fn find_dead_workspace_refs(root: &Path, body: &str, check_scripts: bool) -> Vec<String> {
    let mut missing = BTreeSet::new();
    for raw in body.split_whitespace() {
        let tok = raw
            .trim_start_matches(['`', '"', '\'', '(', '['])
            .trim_end_matches(['.', '`', '"', '\'', ')', ']', ',', ';', ':']);
        if tok.contains('<') || tok.contains('>') || tok.contains('*') || tok.contains('{') {
            continue;
        }
        if tok.starts_with(".agents/skills/") && !tok.ends_with('/') && !root.join(tok).exists() {
            missing.insert(tok.to_string());
        }
    }
    if check_scripts {
        let runners = ["python3 ", "bash ", "sh ", "php ", "node ", "bun "];
        for line in body.lines() {
            for r in runners {
                let mut rest = line;
                while let Some(idx) = rest.find(r) {
                    let after = &rest[idx + r.len()..];
                    if let Some(arg) = after.split_whitespace().next() {
                        let clean = arg
                            .trim_start_matches(['`', '"', '\'', '(', '['])
                            .trim_end_matches(['.', '`', '"', '\'', ')', ']', ',', ';', ':']);
                        if (clean.starts_with("scripts/")
                            || clean.starts_with("bin/")
                            || clean.starts_with("tests/"))
                            && !clean.contains('<')
                            && !clean.contains('*')
                            && !clean.contains('{')
                            && !root.join(clean).exists()
                        {
                            missing.insert(clean.to_string());
                        }
                    }
                    rest = after;
                }
            }
        }
    }
    missing.into_iter().collect()
}

fn run_doctor(workspace: &Path, strict: bool, as_ai: bool, top: Option<usize>) -> ExitCode {
    let root = fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let local_dir = root.join(".agents/skills");
    let global_dir = env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".gemini/config/skills"));

    // (name, desc, body, is_local, is_managed)
    let mut active: Vec<(String, String, String, bool, bool)> = Vec::new();
    let mut seen = BTreeSet::new();

    if let Ok(entries) = fs::read_dir(&local_dir) {
        let mut subs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        subs.sort();
        for sub in subs {
            let sk = sub.join("SKILL.md");
            if sub.is_dir() && sk.is_file() {
                if let Ok(txt) = fs::read_to_string(&sk) {
                    let fallback = sub
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let (nm, desc, body) = match parse_frontmatter(&txt) {
                        Some((n, d, b)) => {
                            (if n.is_empty() { fallback } else { n }, d, b.to_string())
                        }
                        None => (fallback, String::new(), txt),
                    };
                    seen.insert(nm.clone());
                    let managed = is_managed_skill_dir(&sub);
                    active.push((nm, desc, body, true, managed));
                }
            }
        }
    }

    if let Some(gd) = global_dir {
        if let Ok(entries) = fs::read_dir(&gd) {
            let mut subs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            subs.sort();
            for sub in subs {
                let sk = sub.join("SKILL.md");
                if sub.is_dir() && sk.is_file() {
                    if let Ok(txt) = fs::read_to_string(&sk) {
                        let fallback = sub
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("unknown")
                            .to_string();
                        let (nm, desc, body) = match parse_frontmatter(&txt) {
                            Some((n, d, b)) => {
                                (if n.is_empty() { fallback } else { n }, d, b.to_string())
                            }
                            None => (fallback, String::new(), txt),
                        };
                        if !seen.contains(&nm) {
                            seen.insert(nm.clone());
                            active.push((nm, desc, body, false, false));
                        }
                    }
                }
            }
        }
    }

    let mut errs: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();

    let router_tokens: usize = active
        .iter()
        .map(|(nm, desc, ..)| (nm.len() + desc.len()).div_ceil(4) + 14)
        .sum();
    let pct = (router_tokens as f64 * 100.0) / (AGY_BUDGET_TOKENS as f64);
    if router_tokens > 19_000 {
        errs.push(format!(
            "Active skill router budget {router_tokens}t / 20000t ({pct:.1}%) risks immediate description eviction"
        ));
    } else if router_tokens > 14_000 {
        warns.push(format!(
            "Active skill router budget {router_tokens}t / 20000t ({pct:.1}%) exceeds 70% threshold"
        ));
    }

    let mut rules_bytes = 0usize;
    let mut ws_agents_bullets = BTreeSet::new();
    let ws_agents = root.join("AGENTS.md");
    if let Ok(raw_agents) = fs::read_to_string(&ws_agents) {
        rules_bytes += raw_agents.len();
        if raw_agents.len() > 12_288 {
            warns.push(format!(
                "Workspace AGENTS.md is {} bytes (>12 KB lean target)",
                raw_agents.len()
            ));
        }
        for ln in raw_agents.lines() {
            let s = ln.trim();
            if s.len() >= 65 && (s.starts_with('-') || s.starts_with('*')) {
                ws_agents_bullets.insert(s.to_string());
            }
        }
    }
    if let Ok(home) = env::var("HOME") {
        if let Ok(meta) = fs::metadata(PathBuf::from(home).join(".gemini/config/AGENTS.md")) {
            rules_bytes += meta.len() as usize;
        }
    }
    let rules_tokens = rules_bytes.div_ceil(4);
    if rules_tokens > 18_000 {
        warns.push(format!(
            "Combined AGENTS.md rules ~{rules_tokens}t / 20000t approaches 20k ceiling"
        ));
    }

    for (nm, _desc, body, is_local, is_managed) in &active {
        if !*is_local {
            continue;
        }
        for dead in find_dead_workspace_refs(&root, body, !*is_managed) {
            warns.push(format!("{nm}: missing referenced workspace file '{dead}'"));
        }
        if !ws_agents_bullets.is_empty() {
            let dup_cnt = body
                .lines()
                .filter(|ln| ws_agents_bullets.contains(ln.trim()))
                .count();
            if dup_cnt >= 2 {
                warns.push(format!(
                    "{nm}: {dup_cnt} long directive bullets duplicate workspace AGENTS.md verbatim"
                ));
            }
        }
    }

    // Helper script syntax check (.py / .sh) + official Antigravity hooks.json validation + binary checks
    errs.extend(check_helper_scripts_compile(&local_dir));
    let ws_hooks = root.join(".agents/hooks.json");
    if ws_hooks.is_file() {
        errs.extend(validate_agy_hooks_file(&ws_hooks, ".agents/hooks.json"));
        warns.extend(check_hook_commands_executable(
            &ws_hooks,
            ".agents/hooks.json",
        ));
    }
    if let Ok(home) = env::var("HOME") {
        let g_hooks = PathBuf::from(home).join(".gemini/config/hooks.json");
        if g_hooks.is_file() {
            errs.extend(validate_agy_hooks_file(
                &g_hooks,
                "~/.gemini/config/hooks.json",
            ));
            warns.extend(check_hook_commands_executable(
                &g_hooks,
                "~/.gemini/config/hooks.json",
            ));
        }
    }

    // Custom agents (.agents/agents/*.md + ~/.gemini/config/agents/*.md) validation
    let mut ws_agent_cnt = 0usize;
    let mut global_agent_cnt = 0usize;
    let mut active_agent_tokens = 0usize;
    validate_custom_agents_dir(
        &root.join(".agents/agents"),
        ".agents/agents",
        &mut ws_agent_cnt,
        &mut active_agent_tokens,
        &mut errs,
        &mut warns,
    );
    if let Ok(home) = env::var("HOME") {
        validate_custom_agents_dir(
            &PathBuf::from(&home).join(".gemini/config/agents"),
            "~/.gemini/config/agents",
            &mut global_agent_cnt,
            &mut active_agent_tokens,
            &mut errs,
            &mut warns,
        );
    }

    // Discovery manifests (.agents/{skills,plugins,rules,agents}.json + global)
    for mf in ["skills.json", "plugins.json", "rules.json", "agents.json"] {
        let ws_mf = root.join(".agents").join(mf);
        if ws_mf.is_file() {
            validate_discovery_manifest(
                &ws_mf,
                &root,
                &format!(".agents/{mf}"),
                &mut errs,
                &mut warns,
            );
        }
        if let Ok(home) = env::var("HOME") {
            let g_base = PathBuf::from(&home).join(".gemini/config");
            let g_mf = g_base.join(mf);
            if g_mf.is_file() {
                validate_discovery_manifest(
                    &g_mf,
                    &g_base,
                    &format!("~/.gemini/config/{mf}"),
                    &mut errs,
                    &mut warns,
                );
            }
        }
    }

    // CLI settings.json inline-secret hygiene & brain/ transcript storage meter
    let mut brain_summary: Option<String> = None;
    if let Ok(home) = env::var("HOME") {
        let settings_path = PathBuf::from(&home).join(".gemini/antigravity-cli/settings.json");
        if settings_path.is_file() {
            audit_cli_settings_hygiene(&settings_path, &mut errs, &mut warns);
        }
        let brain_dir = PathBuf::from(&home).join(".gemini/antigravity-cli/brain");
        if brain_dir.is_dir() {
            let (conv_cnt, total_bytes) = measure_brain_storage(&brain_dir);
            let mb = total_bytes as f64 / (1024.0 * 1024.0);
            let gb = mb / 1024.0;
            let tip = if gb >= 1.0 {
                " — tip: `agy conversations compact --dry-run`"
            } else {
                ""
            };
            brain_summary = Some(if gb >= 1.0 {
                format!("{conv_cnt} conversations ({gb:.2} GB{tip})")
            } else {
                format!("{conv_cnt} conversations ({mb:.1} MB)")
            });
            let warn_mb: f64 = env::var("ZING_BRAIN_WARN_MB")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4096.0);
            if mb >= warn_mb {
                warns.push(format!(
                    "~/.gemini/antigravity-cli/brain uses {gb:.2} GB across {conv_cnt} conversations; run `agy conversations compact` or `agy conversations clean --hidden --older-than 7d --dry-run` / `agy conversations clean --older-than 30d --keep-recent 50 --dry-run`"
                ));
            }
        }
    }

    let kw_sets: Vec<(&str, BTreeSet<String>)> = active
        .iter()
        .filter(|(_, d, ..)| !d.is_empty())
        .map(|(n, d, ..)| (n.as_str(), positive_trigger_keywords(d)))
        .collect();
    for (idx, (n1, s1)) in kw_sets.iter().enumerate() {
        if s1.len() < 4 {
            continue;
        }
        for (n2, s2) in &kw_sets[idx + 1..] {
            if s2.len() < 4 {
                continue;
            }
            let inter: Vec<&String> = s1.intersection(s2).collect();
            let union_len = s1.union(s2).count();
            let jacc = if union_len > 0 {
                inter.len() as f64 / union_len as f64
            } else {
                0.0
            };
            if inter.len() >= 4 && jacc >= 0.55 {
                let shared = inter
                    .into_iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                warns.push(format!(
                    "Router trigger overlap ({:.0}%) between '{n1}' and '{n2}' on: {shared}",
                    jacc * 100.0
                ));
            }
        }
    }

    let inv = crate::plugins::discover_inventory(&root);
    let mcp_count = inv.mcp_servers.len();
    let mcp_est_tokens = inv.estimated_mcp_budget_tokens();
    // AGY 1.6.7+: subagent:false agents are omitted from the system prompt and 20,000t budget.
    let combined_custom_tokens = router_tokens + active_agent_tokens + mcp_est_tokens;
    let agent_note = if active_agent_tokens > 0 {
        format!(" + active agents (~{active_agent_tokens}t)")
    } else {
        String::new()
    };
    if (mcp_count > 0 || active_agent_tokens > 0)
        && combined_custom_tokens > 19_000
        && router_tokens <= 19_000
    {
        errs.push(format!(
            "Combined skill ({router_tokens}t){agent_note} + {mcp_count} MCP servers (~{mcp_est_tokens}t est.) = ~{combined_custom_tokens}t / 20000t risks skill eviction (skills evict before MCP tools)"
        ));
    } else if (mcp_count > 0 || active_agent_tokens > 0)
        && combined_custom_tokens > 14_000
        && router_tokens <= 14_000
    {
        warns.push(format!(
            "Combined skill ({router_tokens}t){agent_note} + {mcp_count} MCP servers (~{mcp_est_tokens}t est.) = ~{combined_custom_tokens}t / 20000t exceeds 70% threshold (skills evict before MCP tools)"
        ));
    }
    warns.extend(inv.mcp_runtime_warnings());

    // Check Antigravity plugin/skill collisions & duplicate SessionStart hooks
    let plugin_inv = discover_inventory(workspace);
    for (sk_name, origins) in &plugin_inv.duplicate_skills {
        warns.push(format!(
            "Plugin/skill name collision for '{sk_name}': {}",
            origins.join(" vs ")
        ));
    }
    if plugin_inv.session_start_hooks.len() > 1 {
        warns.push(format!(
            "Multiple SessionStart hooks active ({}) — may double-inject workspace context",
            plugin_inv.session_start_hooks.len()
        ));
    }

    if as_ai {
        let mut issues: Vec<(&str, &str)> = Vec::with_capacity(errs.len() + warns.len());
        for e in &errs {
            issues.push(("error", e.as_str()));
        }
        for w in &warns {
            issues.push(("warn", w.as_str()));
        }
        let total = issues.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        let mut out = String::new();
        ai::write_header(
            &mut out,
            "skill-audit",
            &[
                ("mode", "doctor".to_string()),
                ("skills", active.len().to_string()),
                ("mcps", mcp_count.to_string()),
                ("router_tok", router_tokens.to_string()),
                ("router_pct", format!("{}%", ai::round1(pct))),
                ("rules_tok", rules_tokens.to_string()),
                ("errors", errs.len().to_string()),
                ("warns", warns.len().to_string()),
            ],
        );
        if total > 0 {
            ai::write_section(&mut out, "issues", shown, total, None, &["sev", "msg"]);
            for &(sev, msg) in issues.iter().take(shown) {
                ai::write_row(&mut out, &[(sev, 0), (msg, ai::TEXT_CAP)]);
            }
            ai::write_omitted(
                &mut out,
                total.saturating_sub(shown),
                &format!("--top {total}"),
            );
        }
        print!("{out}");
        return if !errs.is_empty() || (strict && !warns.is_empty()) {
            ExitCode::from(1)
        } else {
            ExitCode::SUCCESS
        };
    }

    let local_cnt = active.iter().filter(|(.., loc, _)| *loc).count();
    let global_cnt = active.len() - local_cnt;
    println!("[zing skill-audit --doctor] Workspace: {}", root.display());
    println!(
        "  Active skills: {} ({} workspace, {} global)",
        active.len(),
        local_cnt,
        global_cnt
    );
    if mcp_count > 0 {
        println!(
            "  MCP servers: {} (~{} tok est. in shared 20k budget; skills evict before MCP)",
            mcp_count, mcp_est_tokens
        );
    }
    if ws_agent_cnt + global_agent_cnt > 0 {
        println!(
            "  Custom agents: {} ({} workspace, {} global)",
            ws_agent_cnt + global_agent_cnt,
            ws_agent_cnt,
            global_agent_cnt
        );
    }
    println!(
        "  Tier-1 customization budget: ~{} / {} tok ({:.1}%)",
        router_tokens, AGY_BUDGET_TOKENS, pct
    );
    println!(
        "  Combined AGENTS.md rules budget: ~{} / {} tok ({} bytes)",
        rules_tokens, AGY_BUDGET_TOKENS, rules_bytes
    );
    if let Some(ref bs) = brain_summary {
        println!("  CLI brain storage: {bs}");
    }

    for e in &errs {
        println!("  [ERROR] {e}");
    }
    for w in &warns {
        println!("  [WARN] {w}");
    }
    if errs.is_empty() && warns.is_empty() {
        println!("  Status: HEALTHY (0 dead paths, scripts compile, hooks valid, 0 trigger collisions, budgets lean)");
    }

    if !errs.is_empty() || (strict && !warns.is_empty()) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn resolve_skill_md_path(p: &Path) -> PathBuf {
    if p.is_dir() {
        p.join("SKILL.md")
    } else {
        p.to_path_buf()
    }
}

fn run_verify_split(
    orig_arg: &Path,
    pub_arg: &Path,
    priv_arg: &Path,
    strict: bool,
    telegraphic: bool,
    public_mode: bool,
    custom_blocklist: &[String],
) -> ExitCode {
    let orig_sk = resolve_skill_md_path(orig_arg);
    let pub_sk = resolve_skill_md_path(pub_arg);
    let priv_sk = resolve_skill_md_path(priv_arg);

    for (lbl, p) in [
        ("original", &orig_sk),
        ("public", &pub_sk),
        ("private", &priv_sk),
    ] {
        if !p.is_file() {
            eprintln!(
                "zing skill-audit: --verify-split {lbl} file not found: {}",
                p.display()
            );
            return ExitCode::from(2);
        }
    }

    let pub_rep = audit_skill_file(
        &pub_sk,
        false,
        telegraphic,
        public_mode,
        custom_blocklist,
        false,
        None,
    );
    let priv_rep = audit_skill_file(&priv_sk, false, telegraphic, false, &[], false, None);

    let orig_txt = match fs::read_to_string(&orig_sk) {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "zing skill-audit: failed reading {}: {e}",
                orig_sk.display()
            );
            return ExitCode::from(2);
        }
    };
    let pub_txt = fs::read_to_string(&pub_sk).unwrap_or_default();
    let priv_txt = fs::read_to_string(&priv_sk).unwrap_or_default();

    let mut split_errs: Vec<String> = Vec::new();
    let mut split_warns: Vec<String> = Vec::new();

    if pub_rep.name == priv_rep.name {
        split_errs.push(format!(
            "Public and private skills share identical frontmatter name '{}' (one will shadow the other)",
            pub_rep.name
        ));
    }

    let pub_desc = parse_frontmatter(&pub_txt)
        .map(|(_, d, _)| d)
        .unwrap_or_default();
    let priv_desc = parse_frontmatter(&priv_txt)
        .map(|(_, d, _)| d)
        .unwrap_or_default();
    let s_pub = positive_trigger_keywords(&pub_desc);
    let s_priv = positive_trigger_keywords(&priv_desc);
    if s_pub.len() >= 4 && s_priv.len() >= 4 {
        let inter: Vec<&String> = s_pub.intersection(&s_priv).collect();
        let union_len = s_pub.union(&s_priv).count();
        let jacc = if union_len > 0 {
            inter.len() as f64 / union_len as f64
        } else {
            0.0
        };
        if inter.len() >= 4 && jacc >= 0.55 {
            let shared = inter
                .into_iter()
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            split_warns.push(format!(
                "Router trigger overlap ({:.0}%) between '{}' and '{}' on: {shared} (narrow private description to repo/org-specific cues)",
                jacc * 100.0, pub_rep.name, priv_rep.name
            ));
        }
    }

    let pub_dir = pub_sk.parent().unwrap_or_else(|| Path::new("."));
    let priv_dir = priv_sk.parent().unwrap_or_else(|| Path::new("."));
    let combined_pkg = format!(
        "{}\n{}",
        load_skill_package_text(pub_dir, &pub_txt),
        load_skill_package_text(priv_dir, &priv_txt)
    );
    let orig_body = parse_frontmatter(&orig_txt)
        .map(|(_, _, b)| b)
        .unwrap_or(orig_txt.as_str());
    let orig_lits = extract_technical_literals(orig_body);
    let missing: Vec<String> = orig_lits
        .iter()
        .filter(|lit| !combined_pkg.contains(lit.as_str()))
        .cloned()
        .collect();
    if !missing.is_empty() {
        let preview: Vec<String> = missing.iter().take(12).map(|s| format!("`{s}`")).collect();
        let suffix = if missing.len() > 12 {
            format!(" (+{} more)", missing.len() - 12)
        } else {
            String::new()
        };
        split_errs.push(format!(
            "Lossless split violation: {} technical literal(s) from original skill missing across '{}' + '{}': {}{suffix}",
            missing.len(),
            pub_rep.name,
            priv_rep.name,
            preview.join(", ")
        ));
    }

    let mut has_err = !split_errs.is_empty();
    let mut has_warn = !split_warns.is_empty();
    for rep in [&pub_rep, &priv_rep] {
        let e_cnt = rep
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count();
        let w_cnt = rep
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Warn)
            .count();
        if e_cnt > 0 {
            has_err = true;
        }
        if w_cnt > 0 {
            has_warn = true;
        }
        let status = if e_cnt > 0 {
            "FAIL"
        } else if w_cnt > 0 {
            "WARN"
        } else {
            "PASS"
        };
        println!(
            "{status:<4} {:<29} {:>3}L (~{:>4}t body) | {:>3}c (~{:>2}t) desc",
            rep.name,
            rep.lines,
            rep.body_tokens,
            rep.desc_chars,
            rep.desc_chars.div_ceil(4)
        );
        for f in &rep.findings {
            let tag = match f.severity {
                Severity::Error => "ERROR",
                Severity::Warn => "WARN",
            };
            println!("  [{tag}] {}", f.message);
        }
    }
    for e in &split_errs {
        println!("  [ERROR] {e}");
    }
    for w in &split_warns {
        println!("  [WARN] {w}");
    }

    if !(has_err || (strict && has_warn)) {
        println!(
            "PASS verify-split: 100% lossless ({} technical literals preserved across '{}' + '{}')",
            orig_lits.len(),
            pub_rep.name,
            priv_rep.name
        );
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn check_helper_scripts_compile(skills_dir: &Path) -> Vec<String> {
    let mut errs = Vec::new();
    let Ok(entries) = fs::read_dir(skills_dir) else {
        return errs;
    };
    let mut py_files: Vec<(String, PathBuf)> = Vec::new();
    let mut sh_files: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let sub = entry.path();
        let sdir = sub.join("scripts");
        if !sub.is_dir() || !sdir.is_dir() {
            continue;
        }
        let skill_name = sub
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("skill")
            .to_string();
        collect_script_files(&sdir, &skill_name, &mut py_files, &mut sh_files);
    }
    for (skill_name, p) in py_files {
        if let Ok(out) = std::process::Command::new("python3")
            .args(["-m", "py_compile", &p.to_string_lossy()])
            .output()
        {
            if !out.status.success() {
                let msg = String::from_utf8_lossy(&out.stderr);
                let first = msg.lines().last().unwrap_or("syntax error").trim();
                errs.push(format!(
                    "{skill_name}: Python syntax error in '{}': {first}",
                    p.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("script.py")
                ));
            }
        }
    }
    for (skill_name, p) in sh_files {
        if let Ok(out) = std::process::Command::new("bash")
            .args(["-n", &p.to_string_lossy()])
            .output()
        {
            if !out.status.success() {
                let msg = String::from_utf8_lossy(&out.stderr);
                let first = msg.lines().next().unwrap_or("syntax error").trim();
                errs.push(format!(
                    "{skill_name}: Bash syntax error in '{}': {first}",
                    p.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("script.sh")
                ));
            }
        }
    }
    errs
}

fn collect_script_files(
    dir: &Path,
    skill_name: &str,
    py_files: &mut Vec<(String, PathBuf)>,
    sh_files: &mut Vec<(String, PathBuf)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_script_files(&p, skill_name, py_files, sh_files);
        } else if p.is_file() {
            match p.extension().and_then(|s| s.to_str()) {
                Some("py") => py_files.push((skill_name.to_string(), p)),
                Some("sh") => sh_files.push((skill_name.to_string(), p)),
                _ => {}
            }
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum JsonVal {
    Obj(Vec<(String, JsonVal)>),
    Arr(Vec<JsonVal>),
    Str(String),
    Bool(bool),
    Num(f64),
    Null,
}

struct MiniJsonParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> MiniJsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.src.len()
            && matches!(self.src[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn parse_val(&mut self) -> Result<JsonVal, String> {
        self.skip_ws();
        let Some(&b) = self.src.get(self.pos) else {
            return Err("unexpected end of JSON".to_string());
        };
        match b {
            b'{' => self.parse_obj(),
            b'[' => self.parse_arr(),
            b'"' => self.parse_str().map(JsonVal::Str),
            b't' if self.src[self.pos..].starts_with(b"true") => {
                self.pos += 4;
                Ok(JsonVal::Bool(true))
            }
            b'f' if self.src[self.pos..].starts_with(b"false") => {
                self.pos += 5;
                Ok(JsonVal::Bool(false))
            }
            b'n' if self.src[self.pos..].starts_with(b"null") => {
                self.pos += 4;
                Ok(JsonVal::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_num(),
            _ => Err(format!(
                "unexpected byte '{}' at offset {}",
                b as char, self.pos
            )),
        }
    }

    fn parse_str(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut out = Vec::new();
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            self.pos += 1;
            match b {
                b'"' => {
                    return String::from_utf8(out).map_err(|e| format!("invalid UTF-8: {e}"));
                }
                b'\\' => {
                    let Some(&esc) = self.src.get(self.pos) else {
                        return Err("unterminated escape".to_string());
                    };
                    self.pos += 1;
                    match esc {
                        b'"' | b'\\' | b'/' => out.push(esc),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            if self.pos + 4 > self.src.len() {
                                return Err("short \\uXXXX escape".to_string());
                            }
                            let hex = std::str::from_utf8(&self.src[self.pos..self.pos + 4])
                                .map_err(|_| "invalid hex escape".to_string())?;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| "invalid hex escape".to_string())?;
                            self.pos += 4;
                            if let Some(ch) = char::from_u32(code) {
                                let mut buf = [0u8; 4];
                                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                            }
                        }
                        _ => return Err(format!("invalid escape '\\{}'", esc as char)),
                    }
                }
                c if c < 0x20 => return Err("unescaped control char in string".to_string()),
                c => out.push(c),
            }
        }
        Err("unterminated string".to_string())
    }

    fn parse_num(&mut self) -> Result<JsonVal, String> {
        let start = self.pos;
        if self.src.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        while self.pos < self.src.len()
            && matches!(
                self.src[self.pos],
                b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
            )
        {
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.src[start..self.pos])
            .map_err(|_| "invalid number".to_string())?;
        let n: f64 = s.parse().map_err(|_| format!("invalid number '{s}'"))?;
        Ok(JsonVal::Num(n))
    }

    fn parse_arr(&mut self) -> Result<JsonVal, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.src.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(JsonVal::Arr(items));
        }
        loop {
            items.push(self.parse_val()?);
            self.skip_ws();
            match self.src.get(self.pos) {
                Some(&b',') => self.pos += 1,
                Some(&b']') => {
                    self.pos += 1;
                    return Ok(JsonVal::Arr(items));
                }
                _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
            }
        }
    }

    fn parse_obj(&mut self) -> Result<JsonVal, String> {
        self.pos += 1;
        let mut pairs = Vec::new();
        self.skip_ws();
        if self.src.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(JsonVal::Obj(pairs));
        }
        loop {
            self.skip_ws();
            if self.src.get(self.pos) != Some(&b'"') {
                return Err(format!("expected object key string at offset {}", self.pos));
            }
            let key = self.parse_str()?;
            self.skip_ws();
            if self.src.get(self.pos) != Some(&b':') {
                return Err(format!("expected ':' after key '{key}'"));
            }
            self.pos += 1;
            let val = self.parse_val()?;
            pairs.push((key, val));
            self.skip_ws();
            match self.src.get(self.pos) {
                Some(&b',') => self.pos += 1,
                Some(&b'}') => {
                    self.pos += 1;
                    return Ok(JsonVal::Obj(pairs));
                }
                _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
            }
        }
    }
}

pub(crate) fn parse_mini_json(src: &str) -> Result<JsonVal, String> {
    let mut p = MiniJsonParser {
        src: src.as_bytes(),
        pos: 0,
    };
    let val = p.parse_val()?;
    p.skip_ws();
    if p.pos != p.src.len() {
        return Err(format!("trailing characters at offset {}", p.pos));
    }
    Ok(val)
}

fn validate_agy_hooks_json_str(raw: &str, label: &str) -> Vec<String> {
    const GROUPED: &[&str] = &["PreToolUse", "PostToolUse"];
    const FLAT: &[&str] = &["SessionStart", "PreInvocation", "PostInvocation", "Stop"];
    const PORTABLE_SCHEMA_1_1: &str = "https://agent-plugins.org/schemas/1.1.0/hooks.schema.json";
    const PORTABLE_EVENTS: &[&str] = &[
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "Stop",
    ];

    let doc = match parse_mini_json(raw) {
        Ok(v) => v,
        Err(e) => return vec![format!("{label}: invalid JSON ({e})")],
    };
    let JsonVal::Obj(top_entries) = doc else {
        return vec![format!(
            "{label}: top-level JSON value must be a non-empty object mapping '<hook-name>' -> event config"
        )];
    };
    if top_entries.is_empty() {
        return vec![format!("{label}: top-level hooks object is empty")];
    }

    let schema_str = top_entries.iter().find_map(|(k, v)| {
        if k == "$schema" {
            if let JsonVal::Str(s) = v {
                return Some(s.as_str());
            }
        }
        None
    });
    if let Some(schema) = schema_str {
        if schema == PORTABLE_SCHEMA_1_1 {
            let mut errs = Vec::new();
            let mut saw_hooks = false;
            for (k, v) in &top_entries {
                match k.as_str() {
                    "$schema" | "extensions" => {}
                    "hooks" => {
                        saw_hooks = true;
                        let JsonVal::Obj(ev_map) = v else {
                            errs.push(format!("{label}.hooks must be an event map object"));
                            continue;
                        };
                        for (ev, handlers) in ev_map {
                            if !PORTABLE_EVENTS.contains(&ev.as_str()) {
                                errs.push(format!(
                                    "{label}.hooks: unknown portable 1.1.0 event '{ev}' (valid: PostToolUse, PreToolUse, SessionStart, Stop, UserPromptSubmit)"
                                ));
                                continue;
                            }
                            let JsonVal::Arr(items) = handlers else {
                                errs.push(format!("{label}.hooks.{ev} must be a list of handlers"));
                                continue;
                            };
                            for (idx, h) in items.iter().enumerate() {
                                let ctx = format!("{label}.hooks.{ev}[{idx}]");
                                let JsonVal::Obj(fields) = h else {
                                    errs.push(format!("{ctx} must be a handler object"));
                                    continue;
                                };
                                let mut has_cmd = false;
                                for (hk, hv) in fields {
                                    match hk.as_str() {
                                        "command" => match hv {
                                            JsonVal::Str(s) if !s.trim().is_empty() => {
                                                has_cmd = true
                                            }
                                            _ => errs.push(format!(
                                                "{ctx}: 'command' must be a non-empty string"
                                            )),
                                        },
                                        "args" => match hv {
                                            JsonVal::Arr(arr)
                                                if arr
                                                    .iter()
                                                    .all(|x| matches!(x, JsonVal::Str(_))) => {}
                                            _ => errs.push(format!(
                                                "{ctx}: 'args' must be an array of strings"
                                            )),
                                        },
                                        "extensions" => {
                                            if !matches!(hv, JsonVal::Obj(_)) {
                                                errs.push(format!(
                                                    "{ctx}: 'extensions' must be an object"
                                                ));
                                            }
                                        }
                                        "matcher" => errs.push(format!(
                                            "{ctx}: portable 1.1.0 hooks do not support 'matcher'"
                                        )),
                                        _ => {}
                                    }
                                }
                                if !has_cmd {
                                    errs.push(format!(
                                        "{ctx}: missing required non-empty 'command' string"
                                    ));
                                }
                            }
                        }
                    }
                    other => errs.push(format!(
                        "{label}: unexpected top-level key '{other}' in Agent Plugins 1.1.0 hooks.json"
                    )),
                }
            }
            if !saw_hooks {
                errs.push(format!(
                    "{label}: Agent Plugins 1.1.0 hooks.json requires top-level 'hooks' object"
                ));
            }
            return errs;
        }
    }

    let mut errs = Vec::new();
    let check_handler = |h: &JsonVal, ctx: &str, errs: &mut Vec<String>| {
        let JsonVal::Obj(fields) = h else {
            errs.push(format!("{ctx} must be a handler object"));
            return;
        };
        let mut has_cmd = false;
        for (k, v) in fields {
            match k.as_str() {
                "type" => {
                    if v != &JsonVal::Str("command".to_string()) {
                        errs.push(format!(
                            "{ctx}: unsupported hook type (only 'command' is supported)"
                        ));
                    }
                }
                "command" => match v {
                    JsonVal::Str(s) if !s.trim().is_empty() => has_cmd = true,
                    _ => errs.push(format!("{ctx}: 'command' must be a non-empty string")),
                },
                "timeout" => match v {
                    JsonVal::Num(n) if *n > 0.0 => {}
                    _ => errs.push(format!("{ctx}: 'timeout' must be a positive integer")),
                },
                _ => {}
            }
        }
        if !has_cmd {
            errs.push(format!(
                "{ctx}: missing required non-empty 'command' string"
            ));
        }
    };

    for (hook_name, spec) in &top_entries {
        if matches!(hook_name.as_str(), "entries" | "exclude" | "inherits") {
            errs.push(format!(
                "{label}: top-level '{hook_name}' is a path-manifest key not supported by hooks.json (hooks.json maps '<hook-name>' -> event config; share hooks via plugins instead)"
            ));
            continue;
        }
        let JsonVal::Obj(spec_fields) = spec else {
            errs.push(format!(
                "{label}['{hook_name}']: must map to an event configuration object"
            ));
            continue;
        };
        if hook_name == "hooks"
            && spec_fields
                .iter()
                .any(|(k, _)| GROUPED.contains(&k.as_str()) || FLAT.contains(&k.as_str()))
        {
            errs.push(format!(
                "{label}: top-level 'hooks' wrapper detected; Antigravity maps top-level '<hook-name>' -> {{'<Event>': [...]}}, not a Claude/Codex top-level 'hooks' key"
            ));
            continue;
        }
        for (ev, val) in spec_fields {
            if ev == "enabled" {
                if !matches!(val, JsonVal::Bool(_)) {
                    errs.push(format!("{label}['{hook_name}'].enabled must be a boolean"));
                }
                continue;
            }
            let is_grouped = GROUPED.contains(&ev.as_str());
            let is_flat = FLAT.contains(&ev.as_str());
            if !is_grouped && !is_flat {
                errs.push(format!(
                    "{label}['{hook_name}']: unknown event '{ev}' (valid: PostInvocation, PostToolUse, PreInvocation, PreToolUse, SessionStart, Stop)"
                ));
                continue;
            }
            let JsonVal::Arr(items) = val else {
                errs.push(format!("{label}['{hook_name}'].{ev} must be a list"));
                continue;
            };
            if is_grouped {
                for (idx, grp) in items.iter().enumerate() {
                    let ctx = format!("{label}['{hook_name}'].{ev}[{idx}]");
                    let JsonVal::Obj(g_fields) = grp else {
                        errs.push(format!(
                            "{ctx} requires a grouped object with a non-empty 'hooks' list"
                        ));
                        continue;
                    };
                    let mut hooks_arr: Option<&Vec<JsonVal>> = None;
                    for (gk, gv) in g_fields {
                        if gk == "matcher" && !matches!(gv, JsonVal::Str(_)) {
                            errs.push(format!("{ctx}.matcher must be a string"));
                        } else if gk == "hooks" {
                            if let JsonVal::Arr(a) = gv {
                                hooks_arr = Some(a);
                            }
                        }
                    }
                    match hooks_arr {
                        Some(arr) if !arr.is_empty() => {
                            for (h_idx, h) in arr.iter().enumerate() {
                                check_handler(h, &format!("{ctx}.hooks[{h_idx}]"), &mut errs);
                            }
                        }
                        _ => errs.push(format!("{ctx} requires a non-empty 'hooks' list")),
                    }
                }
            } else {
                for (idx, h) in items.iter().enumerate() {
                    let ctx = format!("{label}['{hook_name}'].{ev}[{idx}]");
                    if let JsonVal::Obj(hf) = h {
                        let has_hooks = hf.iter().any(|(k, _)| k == "hooks");
                        let has_cmd = hf.iter().any(|(k, _)| k == "command");
                        if has_hooks && !has_cmd {
                            errs.push(format!(
                                "{ctx}: {ev} takes flat handler objects directly, not matcher/hooks groups"
                            ));
                            continue;
                        }
                    }
                    check_handler(h, &ctx, &mut errs);
                }
            }
        }
    }
    errs
}

fn validate_agy_hooks_file(path: &Path, label: &str) -> Vec<String> {
    match fs::read_to_string(path) {
        Ok(raw) => validate_agy_hooks_json_str(&raw, label),
        Err(e) => vec![format!("{label}: failed to read ({e})")],
    }
}

/// Verify that hook `"command"` executables resolve on disk or `PATH` so hooks do not fail open silently.
fn check_hook_commands_executable(path: &Path, label: &str) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    check_hook_commands_in_json_str(&raw, label, command_binary_exists)
}

fn check_hook_commands_in_json_str<F>(raw: &str, label: &str, exists: F) -> Vec<String>
where
    F: Fn(&str) -> bool,
{
    let Ok(JsonVal::Obj(top_entries)) = parse_mini_json(raw) else {
        return Vec::new();
    };
    let mut warns = Vec::new();
    let mut check_handler = |h: &JsonVal, hook_name: &str| {
        if let JsonVal::Obj(fields) = h {
            for (k, v) in fields {
                if k == "command" {
                    if let JsonVal::Str(cmd) = v {
                        if let Some(bin) = extract_command_executable(cmd) {
                            if !exists(&bin) {
                                warns.push(format!(
                                    "{label}['{hook_name}']: hook executable '{bin}' not found on disk or PATH (hook will fail open silently)"
                                ));
                            }
                        }
                    }
                }
            }
        }
    };

    for (hook_name, spec) in &top_entries {
        let JsonVal::Obj(spec_fields) = spec else {
            continue;
        };
        for (ev, val) in spec_fields {
            if ev == "enabled" {
                continue;
            }
            let JsonVal::Arr(items) = val else {
                continue;
            };
            for item in items {
                if let JsonVal::Obj(fields) = item {
                    if let Some((_, JsonVal::Arr(inner))) =
                        fields.iter().find(|(k, _)| k == "hooks")
                    {
                        for h in inner {
                            check_handler(h, hook_name);
                        }
                    } else {
                        check_handler(item, hook_name);
                    }
                }
            }
        }
    }
    warns
}

/// Extract the leading executable token from a hook shell command, skipping leading `env`/`KEY=VAL`.
fn extract_command_executable(cmd: &str) -> Option<String> {
    for raw_tok in cmd.split_whitespace() {
        let tok = raw_tok.trim_matches(['"', '\'']);
        if tok.is_empty() {
            continue;
        }
        if tok == "env" {
            continue;
        }
        if tok.contains('=') && !tok.starts_with('/') && !tok.starts_with('.') {
            continue;
        }
        // Ignore pure shell builtins / subshell wrappers
        if matches!(tok, "if" | "true" | "false" | ":" | "test" | "[" | "(") {
            return None;
        }
        return Some(tok.to_string());
    }
    None
}

fn command_binary_exists(bin: &str) -> bool {
    let expanded = if let Some(rest) = bin.strip_prefix("~/") {
        env::var("HOME")
            .map(|h| format!("{h}/{rest}"))
            .unwrap_or_else(|_| bin.to_string())
    } else if bin.contains("$HOME") {
        env::var("HOME")
            .map(|h| bin.replace("$HOME", &h))
            .unwrap_or_else(|_| bin.to_string())
    } else {
        bin.to_string()
    };

    if expanded.contains('/') || expanded.contains('\\') {
        return Path::new(&expanded).is_file();
    }
    if let Some(path_os) = env::var_os("PATH") {
        for dir in env::split_paths(&path_os) {
            if dir.join(&expanded).is_file() {
                return true;
            }
            if cfg!(windows) && dir.join(format!("{expanded}.exe")).is_file() {
                return true;
            }
        }
    }
    if let Ok(home) = env::var("HOME") {
        let h = PathBuf::from(home);
        for extra in [".local/bin", ".cargo/bin", ".gemini/antigravity-cli/bin"] {
            if h.join(extra).join(&expanded).is_file() {
                return true;
            }
        }
    }
    false
}

const VALID_AGY_AGENT_TOOLS: &[&str] = &[
    "ask_question",
    "call_mcp_tool",
    "define_subagent",
    "edit_file",
    "finish",
    "generate_image",
    "invoke_subagent",
    "list_resources",
    "manage_subagents",
    "manage_task",
    "post_message",
    "read_board",
    "read_file",
    "read_resource",
    "run_command",
    "run_workflow",
    "schedule",
    "search_marketplace",
    "search_web",
    "send_message",
    "swarm",
    "swarm_wait",
    "update_steps",
    "write_file",
];

fn is_valid_agy_tool_name(tool: &str) -> bool {
    VALID_AGY_AGENT_TOOLS.contains(&tool)
        || tool.starts_with("mcp_")
        || tool.starts_with("browser_")
}

fn validate_custom_agent_str(
    raw: &str,
    label: &str,
    errs: &mut Vec<String>,
    warns: &mut Vec<String>,
) -> usize {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        errs.push(format!("{label}: missing YAML frontmatter (--- ... ---)"));
        return 0;
    };
    let Some((yaml, _body)) = rest
        .split_once("\n---")
        .map(|(y, after)| (y, after.trim_start_matches(['\r', '\n'])))
    else {
        errs.push(format!("{label}: unterminated YAML frontmatter"));
        return 0;
    };

    let mut name = String::new();
    let mut desc_buf = String::new();
    let mut has_desc = false;
    let mut subagent_enabled = true;
    let mut exclude_defaults = false;
    let mut saw_tools_key = false;
    let mut in_tools_list = false;
    let mut in_desc_fold = false;
    let mut tools: Vec<String> = Vec::new();

    for line in yaml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if in_desc_fold {
            if indented {
                if !trimmed.is_empty() {
                    has_desc = true;
                    if !desc_buf.is_empty() {
                        desc_buf.push(' ');
                    }
                    desc_buf.push_str(trimmed);
                }
                continue;
            }
            in_desc_fold = false;
        }
        if in_tools_list {
            if indented && trimmed.starts_with('-') {
                let item = trimmed[1..].trim().trim_matches(['"', '\'']);
                if !item.is_empty() {
                    tools.push(item.to_string());
                }
                continue;
            }
            if indented {
                continue;
            }
            in_tools_list = false;
        }
        if indented {
            continue;
        }

        let Some((k, v_raw)) = trimmed.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v_raw.trim();
        match key {
            "name" => name = val.trim_matches(['"', '\'']).to_string(),
            "description" => {
                if matches!(val, "" | ">-" | ">" | "|" | "|-") {
                    in_desc_fold = true;
                } else {
                    let clean = val.trim_matches(['"', '\'']);
                    if !clean.is_empty() {
                        has_desc = true;
                        desc_buf.push_str(clean);
                    }
                }
            }
            "subagent" => subagent_enabled = val == "true",
            "mainAgent" => {
                if !matches!(val, "true" | "false") {
                    errs.push(format!(
                        "{label}: 'mainAgent' must be boolean true or false"
                    ));
                }
            }
            "excludeDefaultComponents" => exclude_defaults = val == "true",
            "model" => {
                let m = val.trim_matches(['"', '\'']);
                if !m.is_empty() && !matches!(m, "inherit" | "flash_lite" | "flash" | "pro") {
                    warns.push(format!(
                        "{label}: unusual agent model '{m}' (expected inherit, flash_lite, flash, or pro)"
                    ));
                }
            }
            "commandExecutionPolicy" => {
                let p = val.trim_matches(['"', '\'']);
                if !p.is_empty() && !matches!(p, "off" | "auto" | "eager" | "sandbox") {
                    errs.push(format!(
                        "{label}: invalid commandExecutionPolicy '{p}' (valid: off, auto, eager, sandbox)"
                    ));
                }
            }
            "tools" => {
                saw_tools_key = true;
                if val.is_empty() {
                    in_tools_list = true;
                } else if val.starts_with('[') && val.ends_with(']') {
                    let inner = &val[1..val.len() - 1];
                    for part in inner.split(',') {
                        let t = part.trim().trim_matches(['"', '\'']);
                        if !t.is_empty() {
                            tools.push(t.to_string());
                        }
                    }
                } else {
                    errs.push(format!("{label}: 'tools' must be a YAML list"));
                }
            }
            _ => {}
        }
    }

    if name.is_empty() {
        errs.push(format!("{label}: missing required 'name' in frontmatter"));
    } else if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        errs.push(format!(
            "{label}: agent name '{name}' must use lowercase [a-z0-9_-]+"
        ));
    }
    if !has_desc {
        errs.push(format!(
            "{label}: missing required 'description' in frontmatter"
        ));
    }

    for t in &tools {
        if !is_valid_agy_tool_name(t) {
            errs.push(format!(
                "{label}: unknown or retired tool '{t}' in tools list (unmapped tool names can hang Antigravity subagents)"
            ));
        }
    }

    if exclude_defaults
        && subagent_enabled
        && (!saw_tools_key || !tools.iter().any(|t| t == "send_message"))
    {
        warns.push(format!(
            "{label}: excludeDefaultComponents: true with subagent: true omits 'send_message' (subagent cannot reply unless 'send_message' is in tools or 'subagent: false' is set)"
        ));
    }
    // Return system-prompt router token estimate only when subagent is enabled (AGY 1.6.7+).
    if subagent_enabled {
        (name.len() + desc_buf.len()).div_ceil(4) + 8
    } else {
        0
    }
}

fn validate_custom_agents_dir(
    dir: &Path,
    label_prefix: &str,
    count: &mut usize,
    active_tokens: &mut usize,
    errs: &mut Vec<String>,
    warns: &mut Vec<String>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let candidate = if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("md") {
            Some(p)
        } else if p.is_dir() && p.join("agent.md").is_file() {
            Some(p.join("agent.md"))
        } else {
            None
        };
        if let Some(md_path) = candidate {
            *count += 1;
            let fname = md_path
                .strip_prefix(dir)
                .unwrap_or(&md_path)
                .to_string_lossy();
            let lbl = format!("{label_prefix}/{fname}");
            match fs::read_to_string(&md_path) {
                Ok(raw) => {
                    *active_tokens += validate_custom_agent_str(&raw, &lbl, errs, warns);
                }
                Err(e) => errs.push(format!("{lbl}: failed reading file ({e})")),
            }
        }
    }
}

fn resolve_manifest_path(raw_p: &str, base_dir: &Path) -> PathBuf {
    if raw_p == "~" {
        if let Ok(h) = env::var("HOME") {
            return PathBuf::from(h);
        }
    } else if let Some(rest) = raw_p.strip_prefix("~/") {
        if let Ok(h) = env::var("HOME") {
            return PathBuf::from(h).join(rest);
        }
    }
    let p = Path::new(raw_p);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

fn validate_discovery_manifest(
    path: &Path,
    base_dir: &Path,
    label: &str,
    errs: &mut Vec<String>,
    warns: &mut Vec<String>,
) {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            errs.push(format!("{label}: failed to read ({e})"));
            return;
        }
    };
    let doc = match parse_mini_json(&raw) {
        Ok(v) => v,
        Err(e) => {
            errs.push(format!("{label}: invalid JSON ({e})"));
            return;
        }
    };
    let JsonVal::Obj(top) = doc else {
        errs.push(format!("{label}: top-level JSON must be an object"));
        return;
    };

    for (k, v) in &top {
        match k.as_str() {
            "entries" | "inherits" => {
                let JsonVal::Arr(arr) = v else {
                    errs.push(format!("{label}.{k} must be an array"));
                    continue;
                };
                for (idx, item) in arr.iter().enumerate() {
                    let ctx = format!("{label}.{k}[{idx}]");
                    let JsonVal::Obj(fields) = item else {
                        errs.push(format!("{ctx} must be an object"));
                        continue;
                    };
                    let mut saw_path = false;
                    for (fk, fv) in fields {
                        match fk.as_str() {
                            "path" => {
                                if let JsonVal::Str(ps) = fv {
                                    if !ps.trim().is_empty() {
                                        saw_path = true;
                                        let resolved = resolve_manifest_path(ps.trim(), base_dir);
                                        if !resolved.exists() {
                                            warns.push(format!(
                                                "{ctx}.path does not exist: {}",
                                                resolved.display()
                                            ));
                                        }
                                    }
                                }
                            }
                            "include_only" | "exclude" => {
                                let JsonVal::Arr(list) = fv else {
                                    errs.push(format!("{ctx}.{fk} must be an array of strings"));
                                    continue;
                                };
                                for entry in list {
                                    if let JsonVal::Str(pat) = entry {
                                        if pat.contains('*') || pat.contains('?') {
                                            warns.push(format!(
                                                "{ctx}.{fk}: wildcard '{pat}' is not supported by Antigravity discovery manifests"
                                            ));
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if !saw_path {
                        errs.push(format!("{ctx}: missing required non-empty 'path' string"));
                    }
                }
            }
            "exclude" => {
                if let JsonVal::Arr(list) = v {
                    for entry in list {
                        if let JsonVal::Str(pat) = entry {
                            if pat.contains('*') || pat.contains('?') {
                                warns.push(format!(
                                    "{label}.exclude: wildcard '{pat}' is not supported by Antigravity discovery manifests"
                                ));
                            }
                        }
                    }
                } else {
                    errs.push(format!("{label}.exclude must be an array of strings"));
                }
            }
            other => warns.push(format!("{label}: unrecognized top-level field '{other}'")),
        }
    }
}

fn contains_inline_secret_pattern(rule: &str) -> bool {
    let low = rule.to_ascii_lowercase();
    if low.contains("x-auth-key")
        || low.contains("authorization: bearer ")
        || low.contains("authorization:\"bearer ")
        || low.contains("cf_api_token=")
        || low.contains("api_key=")
        || low.contains("apikey=")
    {
        return true;
    }
    for prefix in [
        "ghp_",
        "github_pat_",
        "sk-ant-",
        "sk-proj-",
        "xoxb-",
        "xoxp-",
    ] {
        if low.contains(prefix) {
            return true;
        }
    }
    rule.contains("AIzaSy")
}

fn audit_cli_settings_hygiene(
    settings_path: &Path,
    errs: &mut Vec<String>,
    warns: &mut Vec<String>,
) {
    let Ok(raw) = fs::read_to_string(settings_path) else {
        return;
    };
    audit_cli_settings_hygiene_str(&raw, errs, warns);
}

fn audit_cli_settings_hygiene_str(raw: &str, errs: &mut Vec<String>, warns: &mut Vec<String>) {
    let Ok(JsonVal::Obj(top)) = parse_mini_json(raw) else {
        return;
    };
    // Guard against invalid schema keys (e.g. `terminalTitle`) that make AGY quarantine settings.json.
    for (k, v) in &top {
        if k == "terminalTitle" {
            errs.push(
                "~/.gemini/antigravity-cli/settings.json: invalid key 'terminalTitle' causes Antigravity CLI to quarantine settings.json; use 'title' instead".to_string(),
            );
        } else if k == "statusLine" || k == "title" {
            match v {
                JsonVal::Bool(_) => warns.push(format!(
                    "~/.gemini/antigravity-cli/settings.json: '{k}' should be an object ({{\"type\":\"command\",\"command\":\"...\"}}), not a boolean"
                )),
                JsonVal::Obj(obj) => {
                    let enabled = obj
                        .iter()
                        .find(|(fk, _)| fk == "enabled")
                        .and_then(|(_, fv)| match fv {
                            JsonVal::Bool(b) => Some(*b),
                            _ => None,
                        })
                        .unwrap_or(true);
                    let empty_cmd = obj
                        .iter()
                        .find(|(fk, _)| fk == "command")
                        .is_none_or(|(_, fv)| match fv {
                            JsonVal::Str(s) => s.trim().is_empty(),
                            _ => true,
                        });
                    if enabled && empty_cmd {
                        warns.push(format!(
                            "~/.gemini/antigravity-cli/settings.json: '{k}' has an empty 'command' (remove the block or set enabled: false)"
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    let Some((_, JsonVal::Obj(perms))) = top.iter().find(|(k, _)| k == "permissions") else {
        return;
    };
    for (bucket, val) in perms {
        if !matches!(bucket.as_str(), "allow" | "deny" | "ask") {
            continue;
        }
        let JsonVal::Arr(rules) = val else {
            continue;
        };
        if bucket == "allow" && rules.len() > 200 {
            warns.push(format!(
                "~/.gemini/antigravity-cli/settings.json: permissions.allow has {} entries; consider consolidating exact commands into prefix rules",
                rules.len()
            ));
        }
        for (idx, item) in rules.iter().enumerate() {
            if let JsonVal::Str(s) = item {
                if contains_inline_secret_pattern(s) {
                    errs.push(format!(
                        "~/.gemini/antigravity-cli/settings.json: permissions.{bucket}[{idx}] contains an inline API key/token pattern (scrub secret from allowlist)"
                    ));
                }
            }
        }
    }
}

fn dir_bytes_shallow(dir: &Path, depth_left: u8) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_file() {
            if let Ok(m) = entry.metadata() {
                sum = sum.saturating_add(m.len());
            }
        } else if ft.is_dir() && depth_left > 0 {
            sum = sum.saturating_add(dir_bytes_shallow(&entry.path(), depth_left - 1));
        }
    }
    sum
}

fn measure_brain_storage(brain_dir: &Path) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(brain_dir) else {
        return (0, 0);
    };
    let mut convs = 0usize;
    let mut bytes = 0u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            convs += 1;
            bytes = bytes.saturating_add(dir_bytes_shallow(&entry.path(), 3));
        }
    }
    (convs, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_folded_and_inline_frontmatter() {
        let doc = "---\nname: my-skill\ndescription: >-\n  Trigger ONLY when testing\n  folded YAML.\n---\n# Body\n";
        let (n, d, b) = parse_frontmatter(doc).expect("valid frontmatter");
        assert_eq!(n, "my-skill");
        assert_eq!(d, "Trigger ONLY when testing folded YAML.");
        assert_eq!(b, "# Body\n");
    }

    #[test]
    fn detects_builtin_shadow_and_telegraphic_filler() {
        let tmp = std::env::temp_dir().join("agy-test-run-workflow");
        let _ = fs::create_dir_all(&tmp);
        let sk = tmp.join("SKILL.md");
        fs::write(
            &sk,
            "---\nname: run-workflow\ndescription: Trigger ONLY when testing; never load otherwise.\n---\nYou should make sure to run tests.\n",
        )
        .unwrap();
        let rep = audit_skill_file(&sk, false, true, false, &[], false, None);
        let _ = fs::remove_dir_all(&tmp);
        assert!(rep
            .findings
            .iter()
            .any(|f| f.message.contains("shadows a built-in")));
        assert!(rep
            .findings
            .iter()
            .any(|f| f.message.contains("STE100 conversational filler")));
    }

    #[test]
    fn lossless_guardrail_catches_dropped_invariants_and_allows_relocated_refs() {
        let before = "---\nname: demo\ndescription: Trigger ONLY when testing; skip otherwise.\n---\nRun as `svc-app` with `ProtectHome=true`, chmod 0640 on 198.51.100.59:8092.\n";
        // Case 1: ProtectHome=true moved to references/, 0640 dropped!
        let after_missing =
            "Run as `svc-app` on 198.51.100.59:8092.\nSee references: ProtectHome=true\n";
        let lost = find_lost_technical_literals(before, after_missing);
        assert_eq!(lost, vec!["0640".to_string()]);

        // Case 2: All literals preserved across SKILL.md + references/
        let after_all = "Run as `svc-app` (0640) on 198.51.100.59:8092.\nRef: ProtectHome=true\n";
        let lost_none = find_lost_technical_literals(before, after_all);
        assert!(lost_none.is_empty());
    }

    #[test]
    fn public_leak_firewall_blocks_lan_ips_and_custom_blocklist_terms() {
        let custom = vec!["internal-corp".to_string(), "svc-secret".to_string()];
        let clean = "Run `ruff check` and `zing sql-lint` on migration files.\n";
        assert!(find_private_leaks(clean, &custom).is_empty());

        let dirty = "Connect to 192.168.1.11 as internal-corp or svc-secret in /var/www/app.\n";
        let leaks = find_private_leaks(dirty, &custom);
        assert!(leaks.iter().any(|l| l.contains("192.168.1.11")));
        assert!(leaks.iter().any(|l| l == "internal-corp"));
        assert!(leaks.iter().any(|l| l == "svc-secret"));
        assert!(leaks.iter().any(|l| l == "/var/www/"));
    }

    #[test]
    fn doctor_helpers_detect_dead_scripts_and_trigger_collisions() {
        let tmp = std::env::temp_dir().join("agy-doctor-test");
        let _ = fs::create_dir_all(&tmp);
        let dead = find_dead_workspace_refs(
            &tmp,
            "Run `python3 scripts/missing_check.py` and `.agents/skills/foo/bar.py`.",
            true,
        );
        let _ = fs::remove_dir_all(&tmp);
        assert!(dead.contains(&"scripts/missing_check.py".to_string()));
        assert!(dead.contains(&".agents/skills/foo/bar.py".to_string()));

        let k1 = positive_trigger_keywords(
            "MariaDB SQLite SQL migrations and snake_case indexes. Trigger ONLY when altering SQL tables; skip for UI.",
        );
        let k2 = positive_trigger_keywords(
            "MariaDB SQLite SQL migrations and snake_case indexes. Trigger ONLY when tuning SQL tables; skip for CSS.",
        );
        let inter = k1.intersection(&k2).count();
        let union = k1.union(&k2).count();
        assert!(inter >= 4 && (inter as f64 / union as f64) >= 0.55);
    }

    #[test]
    fn validates_antigravity_hooks_json_schema() {
        let valid = r#"{
            "lint-gate": {
                "PostToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "./scripts/lint.sh", "timeout": 10}]}]
            },
            "boot-snap": {
                "enabled": true,
                "SessionStart": [{"command": "zing snap --hook"}]
            }
        }"#;
        assert!(validate_agy_hooks_json_str(valid, ".agents/hooks.json").is_empty());

        let wrong_wrapper = r#"{"hooks": {"PostToolUse": []}}"#;
        let errs = validate_agy_hooks_json_str(wrong_wrapper, ".agents/hooks.json");
        assert!(errs.iter().any(|e| e.contains("top-level 'hooks' wrapper")));

        let flat_grouped_mixup =
            r#"{"bad": {"SessionStart": [{"matcher": "*", "hooks": [{"command": "echo ok"}]}]}}"#;
        let errs2 = validate_agy_hooks_json_str(flat_grouped_mixup, ".agents/hooks.json");
        assert!(errs2
            .iter()
            .any(|e| e.contains("takes flat handler objects")));

        let manifest_keys = r#"{"entries": [{"path": "./a"}], "inherits": []}"#;
        let errs3 = validate_agy_hooks_json_str(manifest_keys, ".agents/hooks.json");
        assert!(errs3.iter().any(|e| e.contains("path-manifest key")));
    }

    #[test]
    fn audits_cli_settings_title_and_statusline_schema() {
        let mut errs = Vec::new();
        let mut warns = Vec::new();
        audit_cli_settings_hygiene_str(
            r#"{"terminalTitle":{"type":"command","command":"zing statusline --title"},"statusLine":{"type":"command","command":""},"title":true}"#,
            &mut errs,
            &mut warns,
        );
        assert!(errs.iter().any(|e| e.contains("terminalTitle")));
        assert!(warns
            .iter()
            .any(|w| w.contains("'statusLine' has an empty")));
        assert!(warns
            .iter()
            .any(|w| w.contains("'title' should be an object")));

        let mut errs_ok = Vec::new();
        let mut warns_ok = Vec::new();
        audit_cli_settings_hygiene_str(
            r#"{"statusLine":{"type":"command","command":"zing statusline"},"title":{"type":"command","command":"zing statusline --title"}}"#,
            &mut errs_ok,
            &mut warns_ok,
        );
        assert!(errs_ok.is_empty());
        assert!(warns_ok.is_empty());
    }

    #[test]
    fn custom_agent_budget_excludes_subagent_false() {
        let mut errs = Vec::new();
        let mut warns = Vec::new();
        let active = validate_custom_agent_str(
            "---\nname: helper\ndescription: Helps audit code quickly.\nsubagent: true\n---\nBody\n",
            "helper.md",
            &mut errs,
            &mut warns,
        );
        let omitted = validate_custom_agent_str(
            "---\nname: main-only\ndescription: Runs only as main agent.\nsubagent: false\n---\nBody\n",
            "main-only.md",
            &mut errs,
            &mut warns,
        );
        assert!(errs.is_empty());
        assert!(active > 0);
        assert_eq!(omitted, 0);
    }

    #[test]
    fn checks_hook_command_executables() {
        assert_eq!(
            extract_command_executable("FOO=1 env BAR=2 /usr/local/bin/zing hook session-start"),
            Some("/usr/local/bin/zing".to_string())
        );
        assert_eq!(
            extract_command_executable("if true; then echo ok; fi"),
            None
        );

        let hooks = r#"{
            "boot": {"SessionStart": [{"command": "zing hook session-start"}]},
            "missing": {"PreToolUse": [{"matcher": "run_command", "hooks": [{"command": "/nonexistent/missing-hook --flag"}]}]}
        }"#;
        let warns = check_hook_commands_in_json_str(hooks, "hooks.json", |bin| bin == "zing");
        assert_eq!(warns.len(), 1);
        assert!(warns[0].contains("/nonexistent/missing-hook"));
    }

    #[test]
    fn render_skills_ai_emits_skills_and_findings_tsv_with_omission() {
        let reports = vec![
            SkillReport {
                path: PathBuf::from("skills/a/SKILL.md"),
                name: "alpha".to_string(),
                managed: false,
                lines: 40,
                desc_chars: 120,
                body_tokens: 300,
                findings: vec![Finding {
                    severity: Severity::Error,
                    message: "leaked\ttoken\nhere".to_string(),
                }],
            },
            SkillReport {
                path: PathBuf::from("skills/b/SKILL.md"),
                name: "beta".to_string(),
                managed: false,
                lines: 30,
                desc_chars: 80,
                body_tokens: 200,
                findings: vec![],
            },
        ];
        let (out, fails, warns) = render_skills_ai(&reports, false, Some(1));
        assert_eq!(fails, 1);
        assert_eq!(warns, 0);
        assert!(out.starts_with(
            "@zing cmd=skill-audit skills=2 pass=1 warn=0 fail=1 findings=1 t1_tok=50 t2_tok=500\n"
        ));
        assert!(
            out.contains("#skills[1/2]\tstatus\tname\tlines\tbody_tok\tdesc_tok\terrs\twarns\n")
        );
        assert!(out.contains("fail\talpha\t40\t300\t30\t1\t0\n"));
        assert!(out.contains("> omitted=1 next=\"--top 2 | --issues-only\"\n"));
        assert!(out.contains("#findings[1/1]\tskill\tsev\tmsg\n"));
        assert!(out.contains("alpha\terror\tleaked token here\n"));
    }
}
