//! Surgical symbol body slicer (`zing slice`).
//!
//! Extracts the exact line-numbered body of one or more symbols using `map::extract_symbols`
//! and `map::find_block_end`, collapsing multi-slice `read_file` loops into one bounded call.

use crate::map::{detect_lang, extract_symbols, find_block_end};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

const DEFAULT_MAX_BYTES: usize = 2500;

pub fn run(args: &[String]) -> ExitCode {
    let (code, out) = run_captured(args);
    if code == ExitCode::from(2) {
        eprint!("{out}");
    } else {
        let stdout = io::stdout();
        let mut w = BufWriter::new(stdout.lock());
        let _ = w.write_all(out.as_bytes());
        let _ = w.flush();
    }
    code
}

pub(crate) fn run_captured(args: &[String]) -> (ExitCode, String) {
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut context_lines: usize = 0;
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--max-bytes" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = n.max(256);
                } else {
                    return (
                        ExitCode::from(2),
                        "zing slice: --max-bytes requires an integer\n".to_string(),
                    );
                }
            }
            "--context" | "-C" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    context_lines = n.min(20);
                } else {
                    return (
                        ExitCode::from(2),
                        "zing slice: --context requires an integer\n".to_string(),
                    );
                }
            }
            "-h" | "--help" => {
                return (
                    ExitCode::SUCCESS,
                    "Usage: zing slice [--max-bytes <N>] [--context <N>] <file> <symbol...> | <file1>:<sym1> [<file2>:<sym2>...]\n".to_string(),
                );
            }
            other if other.starts_with('-') => {
                return (
                    ExitCode::from(2),
                    format!("zing slice: unknown option '{other}'\n"),
                );
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }

    if positional.is_empty() {
        return (
            ExitCode::from(2),
            "zing slice: specify <file> <symbol...> or <file1>:<sym1> [...]\n".to_string(),
        );
    }

    let targets: Vec<(String, String)> = if let Some(batch) = parse_batch_targets(&positional) {
        batch
    } else if positional.len() >= 2 {
        let file = positional[0].clone();
        positional[1..]
            .iter()
            .map(|sym| (file.clone(), sym.clone()))
            .collect()
    } else {
        return (
            ExitCode::from(2),
            "zing slice: specify <file> and at least one <symbol>\n".to_string(),
        );
    };

    let (rendered, any_matched, truncated, hint_out) =
        slice_targets(&targets, max_bytes, context_lines);

    if !any_matched {
        return (ExitCode::from(1), hint_out);
    }

    let mut out = rendered;
    if !hint_out.is_empty() {
        out.push_str(&hint_out);
    }
    if truncated {
        out.push_str(&format!(
            "... [capped at {max_bytes}B; pass --max-bytes <N> or read_file(StartLine,EndLine)]\n"
        ));
    }
    (ExitCode::SUCCESS, out)
}

/// Detect multi-file batch mode when every positional arg is `<existing_file>:<symbol>`.
fn parse_batch_targets(positional: &[String]) -> Option<Vec<(String, String)>> {
    let mut parsed = Vec::with_capacity(positional.len());
    for arg in positional {
        let (file, sym) = arg.rsplit_once(':')?;
        if file.is_empty() || sym.is_empty() || !Path::new(file).is_file() {
            return None;
        }
        parsed.push((file.to_string(), sym.to_string()));
    }
    Some(parsed)
}

type SymbolList = Vec<(usize, usize, String)>;
type CachedFile = (String, crate::map::Lang, SymbolList);

fn slice_targets(
    targets: &[(String, String)],
    max_bytes: usize,
    context_lines: usize,
) -> (String, bool, bool, String) {
    let mut file_cache: BTreeMap<String, CachedFile> = BTreeMap::new();
    let mut matched: Vec<(String, usize, usize)> = Vec::new();
    let mut unmatched: Vec<(String, String)> = Vec::new();
    let mut hint_out = String::new();

    for (file_path, query) in targets {
        if !file_cache.contains_key(file_path) {
            let path = Path::new(file_path);
            let content = match fs::read_to_string(path) {
                Ok(c) => c,
                Err(e) => {
                    hint_out.push_str(&format!("[zing slice] failed reading {file_path}: {e}\n"));
                    unmatched.push((file_path.clone(), query.clone()));
                    continue;
                }
            };
            let lang = detect_lang(path);
            let all_symbols = extract_symbols(&content, lang, None);
            file_cache.insert(file_path.clone(), (content, lang, all_symbols));
        }

        let Some((content, lang, all_symbols)) = file_cache.get(file_path) else {
            continue;
        };
        let total_lines = content.lines().count();
        let q_low = query.to_ascii_lowercase();
        let hits = find_matching_symbols(all_symbols, &q_low);
        if hits.is_empty() {
            unmatched.push((file_path.clone(), query.clone()));
            continue;
        }
        for (start, _indent, _sig) in hits {
            let end = find_block_end(content, *lang, start).min(total_lines);
            if !matched
                .iter()
                .any(|(f, s, e)| f == file_path && *s == start && *e == end)
            {
                matched.push((file_path.clone(), start, end));
            }
        }
    }

    if matched.is_empty() {
        let mut by_file: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (f, q) in &unmatched {
            by_file.entry(f.as_str()).or_default().push(q.as_str());
        }
        for (file_path, qs) in by_file {
            let Some((content, _lang, all_symbols)) = file_cache.get(file_path) else {
                continue;
            };
            let line_count = content.lines().count();
            hint_out.push_str(&format!(
                "[zing slice] no symbol matching {qs:?} in {file_path} ({line_count} lines). Hints:\n"
            ));
            let mut hint_bytes = 0usize;
            for (ln, indent, sig) in all_symbols.iter().take(25) {
                let pad = if *indent > 0 { "  " } else { "" };
                let entry = format!("  L{ln}: {pad}{sig}\n");
                if hint_bytes + entry.len() > 1600 {
                    hint_out.push_str(&format!(
                        "  ... [pass zing map --grep <term> {file_path}]\n"
                    ));
                    break;
                }
                hint_bytes += entry.len();
                hint_out.push_str(&entry);
            }
        }
        return (String::new(), false, false, hint_out);
    }

    let mut out = String::new();
    let mut truncated = false;
    for (file_path, start, end) in matched {
        let Some((content, _lang, _all_symbols)) = file_cache.get(&file_path) else {
            continue;
        };
        let lines: Vec<&str> = content.lines().collect();
        let s_line = start.saturating_sub(context_lines).max(1);
        let e_line = (end + context_lines).min(lines.len());
        let hdr = format!("=== {file_path}:L{s_line}-L{e_line} ===\n");
        if out.len() + hdr.len() > max_bytes {
            truncated = true;
            break;
        }
        out.push_str(&hdr);
        for ln in s_line..=e_line {
            let row = format!("{ln:>5}: {}\n", lines[ln - 1]);
            if out.len() + row.len() > max_bytes {
                truncated = true;
                break;
            }
            out.push_str(&row);
        }
        if truncated {
            break;
        }
    }

    for (f, q) in &unmatched {
        if out.len() + f.len() + q.len() + 32 <= max_bytes {
            hint_out.push_str(&format!("[zing slice] missed '{q}' in {f}\n"));
        }
    }

    (out, true, truncated, hint_out)
}

/// Prefer exact identifier word match over broad substring match so `run` matches `fn run(` before `fn run_audit(`.
fn find_matching_symbols(
    symbols: &[(usize, usize, String)],
    q_low: &str,
) -> Vec<(usize, usize, String)> {
    let mut exact = Vec::new();
    let mut sub = Vec::new();
    for item in symbols {
        let sig_low = item.2.to_ascii_lowercase();
        if contains_ident(&sig_low, q_low) {
            exact.push(item.clone());
        } else if sig_low.contains(q_low) {
            sub.push(item.clone());
        }
    }
    if !exact.is_empty() {
        exact
    } else {
        sub
    }
}

fn contains_ident(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let hb = hay.as_bytes();
    let nb = needle.as_bytes();
    let mut pos = 0;
    while let Some(rel) = hay[pos..].find(needle) {
        let start = pos + rel;
        let end = start + nb.len();
        let left_ok = start == 0 || !is_ident_byte(hb[start - 1]);
        let right_ok = end == hb.len() || !is_ident_byte(hb[end]);
        if left_ok && right_ok {
            return true;
        }
        pos = start + 1;
        if pos >= hay.len() {
            break;
        }
    }
    false
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Lang;

    #[test]
    fn slices_rust_function_with_lifetime() {
        let src = "pub fn first<'a>(s: &'a str) -> &'a str {\n    let brace = '{';\n    let _ = brace;\n    s\n}\n\npub fn second() -> usize {\n    42\n}\n";
        let syms = extract_symbols(src, Lang::Rust, None);
        let hit = find_matching_symbols(&syms, "first");
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].0, 1);
        assert_eq!(find_block_end(src, Lang::Rust, hit[0].0), 5);
    }

    #[test]
    fn slices_php_and_python_and_js() {
        let php =
            "class Demo {\n    public function save(): void {\n        echo \"}\";\n    }\n}\n";
        let ps = extract_symbols(php, Lang::Php, None);
        let ph = find_matching_symbols(&ps, "save");
        assert_eq!(ph.len(), 1);
        assert_eq!(find_block_end(php, Lang::Php, ph[0].0), 4);

        let py = "class Worker:\n    def run(self):\n        x = 1\n        return x\n\ndef other():\n    pass\n";
        let pys = extract_symbols(py, Lang::Python, None);
        let pyh = find_matching_symbols(&pys, "run");
        assert_eq!(pyh.len(), 1);
        assert_eq!(find_block_end(py, Lang::Python, pyh[0].0), 4);

        let js = "export async function load(url) {\n  return fetch(url);\n}\nexport function end() {}\n";
        let jss = extract_symbols(js, Lang::JsTs, None);
        let jsh = find_matching_symbols(&jss, "load");
        assert_eq!(jsh.len(), 1);
        assert_eq!(find_block_end(js, Lang::JsTs, jsh[0].0), 3);
    }

    #[test]
    fn slices_go_and_c_cpp() {
        let go = "package p\nfunc (d *Detector) Check(b []byte) bool {\n  return len(b) > 0\n}\n";
        let gs = extract_symbols(go, Lang::Go, None);
        let gh = find_matching_symbols(&gs, "check");
        assert_eq!(gh.len(), 1);
        assert_eq!(find_block_end(go, Lang::Go, gh[0].0), 4);

        let c = "static int transfer(void *p)\n{\n  if(p) {\n    return 1;\n  }\n  return 0;\n}\n";
        let cs = extract_symbols(c, Lang::CCpp, None);
        let ch = find_matching_symbols(&cs, "transfer");
        assert_eq!(ch.len(), 1);
        assert_eq!(find_block_end(c, Lang::CCpp, ch[0].0), 7);
    }

    #[test]
    fn slices_multiple_files_via_colon_batch() {
        let tmp = std::env::temp_dir().join("zing-slice-batch-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let f1 = tmp.join("alpha.rs");
        let f2 = tmp.join("beta.rs");
        fs::write(&f1, "pub fn alpha() -> u32 {\n    7\n}\n").unwrap();
        fs::write(
            &f2,
            "pub fn beta() -> u32 {\n    if true {\n        9\n    } else {\n        0\n    }\n}\n",
        )
        .unwrap();

        let args = vec![
            format!("{}:alpha", f1.display()),
            format!("{}:beta", f2.display()),
        ];
        let parsed = parse_batch_targets(&args).expect("batch syntax should parse");
        let (out, matched, truncated, _hints) = slice_targets(&parsed, DEFAULT_MAX_BYTES, 0);
        let _ = fs::remove_dir_all(&tmp);

        assert!(matched);
        assert!(!truncated);
        assert!(out.contains("alpha.rs:L1-L3"));
        assert!(out.contains("beta.rs:L1-L7"));
        assert!(out.contains("    7"));
        assert!(out.contains("        9"));
    }
}
