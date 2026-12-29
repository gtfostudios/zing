//! Declarative parallel one-shot query batcher (`zing batch`).
//!
//! Runs multiple read-only `zing` queries (`map`, `slice`, `impact`, `diff-context`, `snap`)
//! concurrently in-process under a single fair-share byte budget, collapsing multi-turn
//! discovery + extraction chains into one call with zero script interpreter or shell eval.

use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::process::ExitCode;
use std::thread;

const DEFAULT_MAX_BYTES: usize = 8192;
const MAX_BATCH_ITEMS: usize = 32;

pub fn run(args: &[String]) -> ExitCode {
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut file_path: Option<String> = None;
    let mut inline_queries: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--max-bytes" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = n.max(512);
                } else {
                    eprintln!("zing batch: --max-bytes requires an integer");
                    return ExitCode::from(2);
                }
            }
            "--file" | "-f" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    file_path = Some(p.clone());
                } else {
                    eprintln!("zing batch: --file requires a path");
                    return ExitCode::from(2);
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing batch [--max-bytes <N>] [--file <path>] [query1] [query2 ...]\n\
                     Reads newline-delimited read-only zing queries from args, --file, or stdin.\n\
                     Allowed commands: map, slice, impact, diff-context, snap."
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("zing batch: unknown option '{other}'");
                return ExitCode::from(2);
            }
            other => inline_queries.push(other.to_string()),
        }
        i += 1;
    }

    let raw_lines: Vec<String> = if !inline_queries.is_empty() {
        inline_queries
    } else if let Some(path) = file_path {
        match fs::read_to_string(&path) {
            Ok(content) => content.lines().map(|l| l.to_string()).collect(),
            Err(e) => {
                eprintln!("zing batch: failed reading '{path}': {e}");
                return ExitCode::from(1);
            }
        }
    } else {
        let mut buf = String::new();
        if let Err(e) = io::stdin().read_to_string(&mut buf) {
            eprintln!("zing batch: failed reading stdin: {e}");
            return ExitCode::from(1);
        }
        buf.lines().map(|l| l.to_string()).collect()
    };

    let queries = parse_query_lines(&raw_lines);
    if queries.is_empty() {
        eprintln!("zing batch: no queries provided (pass positional queries, --file, or stdin)");
        return ExitCode::from(2);
    }
    if queries.len() > MAX_BATCH_ITEMS {
        eprintln!(
            "zing batch: too many queries ({}; max {MAX_BATCH_ITEMS})",
            queries.len()
        );
        return ExitCode::from(2);
    }

    let (code, rendered) = execute_batch(&queries, max_bytes);
    let stdout = io::stdout();
    let mut w = BufWriter::new(stdout.lock());
    let _ = w.write_all(rendered.as_bytes());
    let _ = w.flush();
    code
}

/// Filter comments/blanks and strip optional leading `zing ` prefix from each query line.
fn parse_query_lines(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cleaned = trimmed
            .strip_prefix("zing ")
            .map(str::trim)
            .unwrap_or(trimmed);
        if !cleaned.is_empty() {
            out.push(cleaned.to_string());
        }
    }
    out
}

/// Execute all queries concurrently in-process and assemble under a fair-share byte ceiling.
pub(crate) fn execute_batch(queries: &[String], max_bytes: usize) -> (ExitCode, String) {
    let results: Vec<(String, ExitCode, String)> = if queries.len() == 1 {
        let q = &queries[0];
        let (code, out) = dispatch_readonly_query(q);
        vec![(q.clone(), code, out)]
    } else {
        thread::scope(|s| {
            let handles: Vec<_> = queries
                .iter()
                .map(|q| {
                    s.spawn(move || {
                        let (code, out) = dispatch_readonly_query(q);
                        (q.clone(), code, out)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| {
                        (
                            "<worker>".to_string(),
                            ExitCode::from(1),
                            "[batch] worker thread failed\n".to_string(),
                        )
                    })
                })
                .collect()
        })
    };

    let any_failed = results.iter().any(|(_, code, _)| *code != ExitCode::SUCCESS);
    let rendered = assemble_fair_budget(&results, max_bytes);
    let final_code = if any_failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    };
    (final_code, rendered)
}

/// Dispatch one tokenized query strictly against the read-only in-process allowlist.
fn dispatch_readonly_query(query: &str) -> (ExitCode, String) {
    let Some(tokens) = split_query_words(query) else {
        return (
            ExitCode::from(2),
            "[batch] syntax error: unbalanced quotes in query\n".to_string(),
        );
    };
    if tokens.is_empty() {
        return (ExitCode::from(2), "[batch] empty query\n".to_string());
    }
    let sub = tokens[0].as_str();
    let rest = &tokens[1..];
    match sub {
        "map" | "outline" => crate::map::run_captured(rest),
        "slice" => crate::slice::run_captured(rest),
        "impact" | "blast" => crate::impact::run_captured(rest),
        "diff-context" | "diffcontext" => crate::diff_context::run_captured(rest),
        "snap" | "snapshot" => crate::snap::run_captured(rest),
        other => (
            ExitCode::from(2),
            format!(
                "[batch] rejected non-read-only command '{other}' (allowed: map, slice, impact, diff-context, snap)\n"
            ),
        ),
    }
}

/// Fair-share + surplus-redistribution assembler: small items keep 100% of their output,
/// and oversized items split the remaining byte budget evenly at newline boundaries.
fn assemble_fair_budget(items: &[(String, ExitCode, String)], max_bytes: usize) -> String {
    let n = items.len();
    let top_header = format!("[zing batch] {n} query(ies) (budget {max_bytes}B)\n");
    let headers: Vec<String> = items
        .iter()
        .enumerate()
        .map(|(idx, (q, code, _))| {
            let status = if *code == ExitCode::SUCCESS {
                ""
            } else {
                " [err]"
            };
            format!("\n=== [{}/{n}] {q}{status} ===\n", idx + 1)
        })
        .collect();

    let overhead: usize = top_header.len() + headers.iter().map(String::len).sum::<usize>();
    let mut rem_budget = max_bytes.saturating_sub(overhead);

    // 1. Iteratively grant full size to every item that fits within the current equal share.
    let mut caps: Vec<Option<usize>> = vec![None; n];
    loop {
        let unassigned: usize = caps.iter().filter(|c| c.is_none()).count();
        if unassigned == 0 {
            break;
        }
        let share = rem_budget / unassigned;
        let mut progressed = false;
        for (idx, (_, _, body)) in items.iter().enumerate() {
            if caps[idx].is_none() && body.len() <= share {
                caps[idx] = Some(body.len());
                rem_budget = rem_budget.saturating_sub(body.len());
                progressed = true;
            }
        }
        if !progressed {
            let even = (rem_budget / unassigned).max(128);
            for slot in &mut caps {
                if slot.is_none() {
                    *slot = Some(even);
                }
            }
            break;
        }
    }

    // 2. Render items in original order, truncating only oversized items on clean line boundaries.
    let mut out = String::with_capacity(max_bytes.min(32 * 1024));
    out.push_str(&top_header);
    for (idx, (_, _, body)) in items.iter().enumerate() {
        out.push_str(&headers[idx]);
        let limit = caps[idx].unwrap_or(body.len());
        if body.len() <= limit {
            out.push_str(body);
            if !body.ends_with('\n') && !body.is_empty() {
                out.push('\n');
            }
        } else {
            let truncated = truncate_utf8_line(body, limit);
            out.push_str(truncated);
            if !truncated.ends_with('\n') && !truncated.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!(
                "... [batch capped at {}B/{}B; re-run item or raise --max-bytes]\n",
                truncated.len(),
                body.len()
            ));
        }
    }
    out
}

fn truncate_utf8_line(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    let slice = &s[..cut];
    if let Some(nl) = slice.rfind('\n') {
        if nl > 0 {
            return &s[..=nl];
        }
    }
    slice
}

/// Tokenize one batch line honoring single/double quotes and backslash escapes (zero shell).
fn split_query_words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut in_word = false;

    for ch in line.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            in_word = true;
            continue;
        }
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            Some('"') => match ch {
                '\\' => escaped = true,
                '"' => quote = None,
                other => cur.push(other),
            },
            Some(_) => unreachable!(),
            None => match ch {
                '\\' => {
                    escaped = true;
                    in_word = true;
                }
                '\'' | '"' => {
                    quote = Some(ch);
                    in_word = true;
                }
                c if c.is_whitespace() => {
                    if in_word {
                        words.push(std::mem::take(&mut cur));
                        in_word = false;
                    }
                }
                other => {
                    cur.push(other);
                    in_word = true;
                }
            },
        }
    }

    if quote.is_some() || escaped {
        return None;
    }
    if in_word {
        words.push(cur);
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines_strips_comments_and_zing_prefix() {
        let lines = vec![
            "".to_string(),
            "  # comment".to_string(),
            "zing map --grep \"a|b\" src/main.rs".to_string(),
            "slice src/lib.rs run".to_string(),
        ];
        let parsed = parse_query_lines(&lines);
        assert_eq!(
            parsed,
            vec![
                "map --grep \"a|b\" src/main.rs".to_string(),
                "slice src/lib.rs run".to_string(),
            ]
        );
    }

    #[test]
    fn rejects_non_readonly_commands_and_unbalanced_quotes() {
        let (c1, o1) = dispatch_readonly_query("check 'echo hi'");
        assert_eq!(c1, ExitCode::from(2));
        assert!(o1.contains("rejected non-read-only command 'check'"));

        let (c2, o2) = dispatch_readonly_query("map \"unterminated");
        assert_eq!(c2, ExitCode::from(2));
        assert!(o2.contains("unbalanced quotes"));
    }

    #[test]
    fn runs_multiple_queries_in_parallel_with_fair_budget() {
        let tmp = std::env::temp_dir().join("zing-batch-parallel-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let f1 = tmp.join("a.rs");
        let f2 = tmp.join("b.rs");
        fs::write(
            &f1,
            "pub fn target_fn(v: i32) -> i32 {\n    v * 2\n}\n",
        )
        .unwrap();
        fs::write(
            &f2,
            "pub fn caller() -> i32 {\n    target_fn(21)\n}\n",
        )
        .unwrap();

        let queries = vec![
            format!("map --grep target_fn --slice {}", f1.display()),
            format!("impact target_fn --slice {}", tmp.display()),
        ];
        let (code, out) = execute_batch(&queries, 8192);
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(code, ExitCode::SUCCESS);
        assert!(out.contains("[zing batch] 2 query(ies)"));
        assert!(out.contains("=== [1/2]"));
        assert!(out.contains("=== [2/2]"));
        assert!(out.contains("v * 2"));
        assert!(out.contains("target_fn(21)"));
    }

    #[test]
    fn fair_budget_preserves_small_items_while_capping_large_ones() {
        let small = "ok small\n".to_string();
        let big = "line of output\n".repeat(400); // 6000 bytes
        let items = vec![
            ("q1".to_string(), ExitCode::SUCCESS, small.clone()),
            ("q2".to_string(), ExitCode::SUCCESS, big.clone()),
            ("q3".to_string(), ExitCode::SUCCESS, small.clone()),
            ("q4".to_string(), ExitCode::SUCCESS, big),
        ];
        let rendered = assemble_fair_budget(&items, 1200);
        assert!(rendered.contains("=== [1/4] q1 ===\nok small\n"));
        assert!(rendered.contains("=== [3/4] q3 ===\nok small\n"));
        assert_eq!(rendered.matches("[batch capped at").count(), 2);
    }
}
