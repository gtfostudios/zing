use crate::ai;
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

const DEFAULT_MAX_BYTES: usize = 2400;
const DEFAULT_SLICE_MAX_BYTES: usize = 4096;
const MAX_SIG_CHARS: usize = 88;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lang {
    Php,
    Rust,
    Go,
    CCpp,
    JsTs,
    KotlinJava,
    Python,
    Sql,
    Shell,
    Css,
    Markdown,
    Generic,
}

pub(crate) fn detect_lang(path: &Path) -> Lang {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("php" | "phtml") => Lang::Php,
        Some("rs") => Lang::Rust,
        Some("go") => Lang::Go,
        Some("c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx") => Lang::CCpp,
        Some("js" | "ts" | "jsx" | "tsx" | "mjs" | "cjs") => Lang::JsTs,
        Some("kt" | "kts" | "java") => Lang::KotlinJava,
        Some("py") => Lang::Python,
        Some("sql") => Lang::Sql,
        Some("sh" | "bash" | "zsh") => Lang::Shell,
        Some("css" | "scss") => Lang::Css,
        Some("md" | "markdown") => Lang::Markdown,
        _ => Lang::Generic,
    }
}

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
    let ai_early = ai::has_ai_flag(args);
    let err_out = |msg: &str, hint: Option<&str>| -> (ExitCode, String) {
        if ai_early {
            (
                ExitCode::from(2),
                format!("{}\n", ai::format_err("map", msg, hint)),
            )
        } else {
            (ExitCode::from(2), format!("zing map: {msg}\n"))
        }
    };

    let mut grep_terms: Vec<String> = Vec::new();
    let mut show_range = false;
    let mut slice_mode = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut context_lines: usize = 0;
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut explicit_max_bytes = false;
    let mut files: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--grep" | "-g" => {
                i += 1;
                if let Some(val) = args.get(i) {
                    grep_terms.push(val.to_string());
                } else {
                    return err_out("--grep requires a value", Some("pass --grep <substr>"));
                }
            }
            "--range" => show_range = true,
            "--slice" => slice_mode = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => return err_out(msg, None),
                }
            }
            "--context" | "-C" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    context_lines = val.min(20);
                } else {
                    return err_out("--context requires an integer", None);
                }
            }
            "--max-bytes" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = val.max(256);
                    explicit_max_bytes = true;
                } else {
                    return err_out("--max-bytes requires an integer", None);
                }
            }
            "-h" | "--help" => {
                return (
                    ExitCode::SUCCESS,
                    "Usage: zing map [--grep <a|b>...] [--range] [--slice] [-C|--context <N>] [--max-bytes <N>] [--ai] [--top <N>] <file...>\n".to_string(),
                );
            }
            other if other.starts_with('-') => {
                return err_out(
                    &format!("unknown option '{other}'"),
                    Some("run 'zing map --help'"),
                );
            }
            other => files.push(other.to_string()),
        }
        i += 1;
    }

    if files.is_empty() {
        return err_out("specify at least one file", Some("zing map --ai <file>"));
    }

    let raw_grep = if grep_terms.is_empty() {
        None
    } else {
        Some(grep_terms.join("|"))
    };

    if as_ai {
        return render_ai_map(&files, raw_grep.as_deref(), top);
    }

    if slice_mode && !explicit_max_bytes {
        max_bytes = DEFAULT_SLICE_MAX_BYTES;
    }

    let mut out = String::new();
    let mut any_err = false;
    let mut truncated = false;

    for file in &files {
        if out.len() >= max_bytes {
            truncated = true;
            break;
        }
        let path = Path::new(file);
        match fs::read_to_string(path) {
            Ok(content) => {
                let lang = detect_lang(path);
                let lines: Vec<&str> = content.lines().collect();
                let total_lines = lines.len();
                let symbols = extract_symbols(&content, lang, raw_grep.as_deref());
                if slice_mode {
                    if symbols.is_empty() {
                        let miss_msg = if let Some(pat) = raw_grep.as_deref() {
                            format!(
                                "{file} ({total_lines} lines)\n  (no symbols matched '{pat}'; try 'rg -n' for body/constant matches or omit --grep)\n"
                            )
                        } else {
                            format!("{file} ({total_lines} lines)\n  (no symbols matched)\n")
                        };
                        append_capped(&mut out, &miss_msg, max_bytes, &mut truncated);
                        continue;
                    }
                    // Deduplicate identical or nested symbol intervals so outer + inner matches do not repeat code.
                    let mut ranges: Vec<(usize, usize)> = Vec::new();
                    for (line_no, _indent, _sig) in symbols {
                        let end_line = find_block_end(&content, lang, line_no).min(total_lines);
                        let s_line = line_no.saturating_sub(context_lines).max(1);
                        let e_line = (end_line + context_lines).min(total_lines).max(s_line);
                        if !ranges.iter().any(|&(rs, re)| s_line >= rs && e_line <= re) {
                            ranges.push((s_line, e_line));
                        }
                    }
                    for (s_line, e_line) in ranges {
                        let hdr = format!("=== {file}:L{s_line}-L{e_line} ===\n");
                        if !append_capped(&mut out, &hdr, max_bytes, &mut truncated) {
                            break;
                        }
                        for ln in s_line..=e_line {
                            let row = format!("{ln:>5}: {}\n", lines[ln - 1]);
                            if !append_capped(&mut out, &row, max_bytes, &mut truncated) {
                                break;
                            }
                        }
                        if truncated {
                            break;
                        }
                    }
                } else {
                    let header = format!("{file} ({total_lines} lines)\n");
                    append_capped(&mut out, &header, max_bytes, &mut truncated);
                    if truncated {
                        break;
                    }
                    if symbols.is_empty() {
                        let miss_msg = if let Some(pat) = raw_grep.as_deref() {
                            format!(
                                "  (no symbols matched '{pat}'; try 'rg -n' for body/constant matches or omit --grep)\n"
                            )
                        } else {
                            "  (no symbols matched)\n".to_string()
                        };
                        append_capped(&mut out, &miss_msg, max_bytes, &mut truncated);
                    } else {
                        for (line_no, indent, sig) in symbols {
                            let pad = if indent > 0 { "  " } else { "" };
                            let entry = if show_range {
                                let end_line = find_block_end(&content, lang, line_no);
                                if end_line > line_no {
                                    format!("L{line_no}-L{end_line}: {pad}{sig}\n")
                                } else {
                                    format!("L{line_no}: {pad}{sig}\n")
                                }
                            } else {
                                format!("L{line_no}: {pad}{sig}\n")
                            };
                            if !append_capped(&mut out, &entry, max_bytes, &mut truncated) {
                                break;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                any_err = true;
                let msg = format!("{file}: error: {e}\n");
                append_capped(&mut out, &msg, max_bytes, &mut truncated);
            }
        }
    }

    if truncated {
        if slice_mode {
            out.push_str(&format!(
                "... [capped at {max_bytes}B; pass --grep <term> or --max-bytes <N>]\n"
            ));
        } else {
            out.push_str("... [truncated; pass --grep <term> or --max-bytes <N>]\n");
        }
    }

    let code = if any_err {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    };
    (code, out)
}

fn render_ai_map(files: &[String], grep: Option<&str>, top: Option<usize>) -> (ExitCode, String) {
    struct AiSym {
        file: String,
        line: usize,
        end: usize,
        sig: String,
    }

    let mut rows: Vec<AiSym> = Vec::new();
    let mut total_lines = 0usize;
    let mut read_errs = 0usize;

    for file in files {
        let path = Path::new(file);
        match fs::read_to_string(path) {
            Ok(content) => {
                let lang = detect_lang(path);
                let file_lines = content.lines().count();
                total_lines += file_lines;
                for (line_no, _indent, sig) in extract_symbols(&content, lang, grep) {
                    let end_line =
                        find_block_end(&content, lang, line_no).min(file_lines.max(line_no));
                    rows.push(AiSym {
                        file: file.clone(),
                        line: line_no,
                        end: end_line,
                        sig,
                    });
                }
            }
            Err(e) => {
                read_errs += 1;
                ai::eprint_err("map", &format!("failed reading {file}: {e}"), None);
            }
        }
    }

    let total = rows.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);

    let mut scalars = vec![
        ("files", files.len().to_string()),
        ("symbols", total.to_string()),
        ("lines", total_lines.to_string()),
    ];
    if let Some(pat) = grep {
        scalars.push(("grep", pat.to_string()));
    }
    if read_errs > 0 {
        scalars.push(("errs", read_errs.to_string()));
    }

    let mut out = String::with_capacity(128 + shown * 80);
    ai::write_header(&mut out, "map", &scalars);
    if total > 0 {
        ai::write_section(
            &mut out,
            "symbols",
            shown,
            total,
            None,
            &["file", "line", "end", "sig"],
        );
        for r in rows.iter().take(shown) {
            let line_s = r.line.to_string();
            let end_s = r.end.to_string();
            ai::write_row(
                &mut out,
                &[
                    (&r.file, ai::PATH_CAP),
                    (&line_s, 0),
                    (&end_s, 0),
                    (&r.sig, ai::TEXT_CAP),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total} | --grep <substr>"),
        );
    }

    let code = if read_errs > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    };
    (code, out)
}

/// Find the 1-indexed closing line for a symbol starting at `start_line` using
/// brace balancing for C-like languages or indentation depth for Python/Shell/Markdown.
pub(crate) fn find_block_end(content: &str, lang: Lang, start_line: usize) -> usize {
    let lines: Vec<&str> = content.lines().collect();
    if start_line == 0 || start_line > lines.len() {
        return start_line;
    }
    let start_idx = start_line - 1;

    if matches!(lang, Lang::Python) {
        let base_indent =
            lines[start_idx].len() - lines[start_idx].trim_start_matches([' ', '\t']).len();
        let mut last_non_empty = start_line;
        for (offset, line) in lines[start_idx + 1..].iter().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            if indent <= base_indent {
                break;
            }
            last_non_empty = start_idx + 1 + offset + 1;
        }
        return last_non_empty;
    }

    if matches!(lang, Lang::Markdown) {
        let hdr_level = lines[start_idx].bytes().take_while(|&b| b == b'#').count();
        for (offset, line) in lines[start_idx + 1..].iter().enumerate() {
            if line.starts_with('#') {
                let lvl = line.bytes().take_while(|&b| b == b'#').count();
                if lvl <= hdr_level {
                    return start_idx + offset + 1;
                }
            }
        }
        return lines.len();
    }

    if !matches!(
        lang,
        Lang::Php
            | Lang::Rust
            | Lang::Go
            | Lang::CCpp
            | Lang::JsTs
            | Lang::KotlinJava
            | Lang::Css
            | Lang::Shell
            | Lang::Generic
    ) {
        return start_line;
    }

    let mut depth: i32 = 0;
    let mut saw_open = false;
    let mut in_block_comment = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for (offset, line) in lines[start_idx..].iter().enumerate() {
        let cur_line_no = start_line + offset;
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if in_block_comment {
                if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    in_block_comment = false;
                    i += 2;
                    continue;
                }
                i += 1;
                continue;
            }
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if in_single {
                if b == b'\\' {
                    escaped = true;
                } else if b == b'\'' {
                    in_single = false;
                }
                i += 1;
                continue;
            }
            if in_double {
                if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_double = false;
                }
                i += 1;
                continue;
            }
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                break;
            }
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                in_block_comment = true;
                i += 2;
                continue;
            }
            if b == b'#' && lang == Lang::Shell {
                break;
            }
            match b {
                b'\'' if lang == Lang::Rust => {
                    // Skip Rust lifetimes ('a, 'static) cleanly; only consume char literals ('x' or '\n')
                    if i + 2 < bytes.len() && bytes[i + 2] == b'\'' {
                        i += 3;
                        continue;
                    } else if i + 3 < bytes.len() && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\''
                    {
                        i += 4;
                        continue;
                    }
                }
                b'\'' => in_single = true,
                b'"' => in_double = true,
                b'{' => {
                    depth += 1;
                    saw_open = true;
                }
                b'}' => {
                    if saw_open {
                        depth -= 1;
                        if depth == 0 {
                            return cur_line_no;
                        }
                    }
                }
                b';' if !saw_open => {
                    return cur_line_no;
                }
                _ => {}
            }
            i += 1;
        }
        // Avoid runaway scans on malformed/declaration-only headers without braces
        if !saw_open && offset >= 8 {
            return start_line;
        }
    }
    lines.len()
}

fn append_capped(out: &mut String, chunk: &str, max_bytes: usize, truncated: &mut bool) -> bool {
    if out.len() + chunk.len() > max_bytes {
        *truncated = true;
        false
    } else {
        out.push_str(chunk);
        true
    }
}

fn clean_sig(s: &str) -> String {
    let trimmed = s.trim();
    // Strip trailing opening brace and inline trailing comment cleanly
    let trimmed = trimmed.trim_end_matches('{').trim_end();
    if trimmed.chars().count() <= MAX_SIG_CHARS {
        trimmed.to_string()
    } else {
        let mut cut: String = trimmed.chars().take(MAX_SIG_CHARS - 1).collect();
        cut.push('…');
        cut
    }
}

pub(crate) fn extract_symbols(
    content: &str,
    lang: Lang,
    grep: Option<&str>,
) -> Vec<(usize, usize, String)> {
    let grep_terms: Vec<String> = grep
        .map(|raw| {
            raw.split('|')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let include_macros = !grep_terms.is_empty();
    let mut results = Vec::new();
    let mut in_block_comment = false;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Basic /* ... */ comment skipping for C-like languages
        if matches!(
            lang,
            Lang::Php
                | Lang::Rust
                | Lang::Go
                | Lang::CCpp
                | Lang::JsTs
                | Lang::KotlinJava
                | Lang::Css
        ) {
            if in_block_comment {
                if trimmed.contains("*/") {
                    in_block_comment = false;
                }
                continue;
            }
            if trimmed.starts_with("/*") {
                if !trimmed.contains("*/") {
                    in_block_comment = true;
                }
                continue;
            }
            if trimmed.starts_with("//") || trimmed.starts_with('*') {
                continue;
            }
        }

        let leading_spaces = raw_line.len() - raw_line.trim_start_matches([' ', '\t']).len();
        let matched = match lang {
            Lang::Php => match_php(trimmed),
            Lang::Rust => match_rust(trimmed),
            Lang::Go => match_go(trimmed, leading_spaces),
            Lang::CCpp => match_c_cpp(trimmed, leading_spaces, include_macros),
            Lang::JsTs => match_js_ts(trimmed, leading_spaces),
            Lang::KotlinJava => match_kotlin_java(trimmed),
            Lang::Python => match_python(trimmed),
            Lang::Sql => match_sql(trimmed),
            Lang::Shell => match_shell(trimmed),
            Lang::Css => match_css(trimmed),
            Lang::Markdown => match_markdown(trimmed),
            Lang::Generic => match_php(trimmed) || match_rust(trimmed) || match_python(trimmed),
        };

        if matched {
            let sig = clean_sig(trimmed);
            if !grep_terms.is_empty() {
                let sig_low = sig.to_ascii_lowercase();
                if !grep_terms.iter().any(|t| sig_low.contains(t.as_str())) {
                    continue;
                }
            }
            results.push((line_no, leading_spaces, sig));
        }
    }

    results
}

fn starts_with_word(s: &str, word: &str) -> bool {
    if let Some(rest) = s.strip_prefix(word) {
        rest.is_empty()
            || rest.starts_with(' ')
            || rest.starts_with('\t')
            || rest.starts_with('(')
            || rest.starts_with('<')
            || rest.starts_with(':')
    } else {
        false
    }
}

fn strip_modifiers<'a>(mut s: &'a str, mods: &[&str]) -> &'a str {
    loop {
        let mut changed = false;
        for m in mods {
            if let Some(rest) = s.strip_prefix(m) {
                if rest.starts_with(' ') || rest.starts_with('\t') {
                    s = rest.trim_start();
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            return s;
        }
    }
}

fn match_php(t: &str) -> bool {
    if starts_with_word(t, "namespace") {
        return true;
    }
    let core = strip_modifiers(
        t,
        &[
            "public",
            "protected",
            "private",
            "static",
            "abstract",
            "final",
            "readonly",
        ],
    );
    if starts_with_word(core, "class")
        || starts_with_word(core, "interface")
        || starts_with_word(core, "trait")
        || starts_with_word(core, "enum")
        || starts_with_word(core, "function")
    {
        return true;
    }
    // PHTML landmarks (major sections / dialogs / scripts with IDs)
    if (t.starts_with("<section ") || t.starts_with("<dialog ") || t.starts_with("<form "))
        && t.contains("id=")
    {
        return true;
    }
    false
}

fn match_rust(t: &str) -> bool {
    let mut s = t;
    if let Some(rest) = s.strip_prefix("pub") {
        if rest.starts_with('(') {
            if let Some(close) = rest.find(')') {
                s = rest[close + 1..].trim_start();
            }
        } else if rest.starts_with(' ') || rest.starts_with('\t') {
            s = rest.trim_start();
        }
    }
    let core = strip_modifiers(s, &["async", "unsafe", "const", "extern"]);
    starts_with_word(core, "fn")
        || starts_with_word(core, "struct")
        || starts_with_word(core, "enum")
        || starts_with_word(core, "trait")
        || starts_with_word(core, "impl")
        || starts_with_word(core, "mod")
        || starts_with_word(core, "type")
        || (starts_with_word(s, "const") && s.contains(':'))
        || (starts_with_word(s, "static") && s.contains(':'))
}

fn match_go(t: &str, indent: usize) -> bool {
    if starts_with_word(t, "package") || starts_with_word(t, "func") || starts_with_word(t, "type")
    {
        return true;
    }
    if indent == 0 && (starts_with_word(t, "const") || starts_with_word(t, "var")) {
        return t.contains('(') || t.contains('=');
    }
    false
}

fn match_c_cpp(t: &str, indent: usize, include_macros: bool) -> bool {
    if t.starts_with('#') {
        if !include_macros {
            return false;
        }
        if let Some(rest) = t.strip_prefix("#define ") {
            let sym = rest.split([' ', '\t', '(']).next().unwrap_or("");
            return !sym.is_empty()
                && (rest.starts_with(&format!("{sym}("))
                    || sym
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'));
        }
        return false;
    }
    if starts_with_word(t, "namespace")
        || starts_with_word(t, "class")
        || starts_with_word(t, "struct")
        || starts_with_word(t, "enum")
        || starts_with_word(t, "union")
        || starts_with_word(t, "template")
    {
        return !t.ends_with(';');
    }
    // C/C++ function definition/declaration heuristic (avoids control-flow statements)
    if t.contains('(')
        && !t.starts_with(['.', '?', ':', '=', ',', '{', '}'])
        && !t.ends_with(';')
        && (indent == 0 || t.contains("::") || t.ends_with('{'))
    {
        let core = strip_modifiers(
            t,
            &[
                "static",
                "inline",
                "extern",
                "virtual",
                "constexpr",
                "consteval",
                "const",
                "volatile",
                "unsigned",
                "signed",
                "struct",
                "enum",
                "class",
                "friend",
                "explicit",
                "CURL_EXTERN",
            ],
        );
        let first = core.split(['(', ' ', '\t', '<', '*']).next().unwrap_or("");
        if matches!(
            first,
            "if" | "for"
                | "while"
                | "switch"
                | "catch"
                | "return"
                | "else"
                | "do"
                | "sizeof"
                | "typedef"
        ) {
            return false;
        }
        // Require `ret_type name(` or C++ `Class::Method(` or constructor/destructor
        let before_paren = core.split('(').next().unwrap_or("").trim();
        if before_paren.is_empty() || before_paren.contains('=') {
            return false;
        }
        let tokens: Vec<&str> = before_paren.split_whitespace().collect();
        let last = tokens.last().unwrap_or(&"").trim_start_matches(['*', '&']);
        let valid_name = !last.is_empty()
            && last
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':' || b == b'~');
        if valid_name
            && (tokens.len() >= 2 || before_paren.contains("::") || last.starts_with('~'))
            && (t.ends_with('{')
                || (indent == 0
                    && (t.ends_with(')')
                        || t.ends_with("const")
                        || t.ends_with("override")
                        || t.ends_with(','))))
        {
            return true;
        }
    }
    false
}

fn match_js_ts(t: &str, indent: usize) -> bool {
    let core = strip_modifiers(
        t,
        &[
            "export",
            "default",
            "declare",
            "abstract",
            "async",
            "public",
            "private",
            "protected",
            "static",
            "readonly",
        ],
    );
    if starts_with_word(core, "function")
        || starts_with_word(core, "class")
        || starts_with_word(core, "interface")
        || starts_with_word(core, "type")
        || starts_with_word(core, "enum")
    {
        return true;
    }
    // Arrow function / function expression assignment at top-level or exported
    if (indent == 0 || t.starts_with("export "))
        && (starts_with_word(core, "const")
            || starts_with_word(core, "let")
            || starts_with_word(core, "var"))
        && (core.contains("=>") || core.contains("= function"))
    {
        return true;
    }
    // Indented class method: `foo(bar) {` (avoid control flow keywords)
    if indent > 0 && t.ends_with('{') && t.contains('(') && t.contains(')') {
        let first = core.split(['(', ' ', '<']).next().unwrap_or("");
        if !first.is_empty()
            && first
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            && !matches!(
                first,
                "if" | "for" | "while" | "switch" | "catch" | "return" | "else" | "try"
            )
        {
            return true;
        }
    }
    false
}

fn match_kotlin_java(t: &str) -> bool {
    if starts_with_word(t, "package") {
        return true;
    }
    let core = strip_modifiers(
        t,
        &[
            "public",
            "private",
            "protected",
            "internal",
            "open",
            "final",
            "abstract",
            "sealed",
            "data",
            "enum",
            "annotation",
            "inner",
            "override",
            "suspend",
            "inline",
            "static",
            "synchronized",
            "companion",
        ],
    );
    starts_with_word(core, "class")
        || starts_with_word(core, "interface")
        || starts_with_word(core, "object")
        || starts_with_word(core, "fun")
}

fn match_python(t: &str) -> bool {
    if t.starts_with('#') {
        return false;
    }
    let core = strip_modifiers(t, &["async"]);
    starts_with_word(core, "def") || starts_with_word(core, "class")
}

fn match_sql(t: &str) -> bool {
    let up = t.to_ascii_uppercase();
    up.starts_with("CREATE TABLE")
        || up.starts_with("CREATE OR REPLACE")
        || up.starts_with("CREATE INDEX")
        || up.starts_with("CREATE UNIQUE INDEX")
        || up.starts_with("CREATE VIEW")
        || up.starts_with("CREATE TRIGGER")
        || up.starts_with("ALTER TABLE")
}

fn match_shell(t: &str) -> bool {
    if t.starts_with('#') {
        return false;
    }
    if starts_with_word(t, "function") {
        return true;
    }
    if let Some((name, rest)) = t.split_once("()") {
        let name = name.trim();
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            && (rest.trim().starts_with('{') || rest.trim().is_empty())
    } else {
        false
    }
}

fn match_css(t: &str) -> bool {
    t.starts_with("@layer ")
        || t.starts_with("@theme")
        || t.starts_with("@keyframes ")
        || t.starts_with(":root")
        || t.starts_with("[data-theme")
}

fn match_markdown(t: &str) -> bool {
    t.starts_with("# ") || t.starts_with("## ") || t.starts_with("### ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn php_symbols_extracted() {
        let src = r#"<?php
namespace App\Controllers;

/*
 * public function fakeInComment() {}
 */
final class AdminController extends Controller {
    public function index(): void {
        // nothing
    }
    private static function helper($x): bool {
        return true;
    }
}
"#;
        let syms = extract_symbols(src, Lang::Php, None);
        assert_eq!(syms.len(), 4);
        assert_eq!(syms[0].0, 2);
        assert!(syms[1].2.contains("class AdminController"));
        assert!(syms[2].2.contains("public function index"));
        assert!(syms[3].2.contains("private static function helper"));
    }

    #[test]
    fn rust_symbols_and_grep() {
        let src = r#"
pub struct Config {
    pub port: u16,
}

impl Config {
    pub(crate) async fn load_auth() -> Self { todo!() }
    fn other() {}
}
"#;
        let all = extract_symbols(src, Lang::Rust, None);
        assert_eq!(all.len(), 4);
        let filtered = extract_symbols(src, Lang::Rust, Some("auth"));
        assert_eq!(filtered.len(), 1);
        assert!(filtered[0].2.contains("load_auth"));
    }

    #[test]
    fn js_and_python_symbols() {
        let js = "export async function fetchData() {\n  if (x) {\n  }\n}\nexport const handler = async (req) => {\n};\n";
        let syms = extract_symbols(js, Lang::JsTs, None);
        assert_eq!(syms.len(), 2);

        let py = "class Worker:\n    async def run(self):\n        pass\n";
        let psyms = extract_symbols(py, Lang::Python, None);
        assert_eq!(psyms.len(), 2);
    }

    #[test]
    fn grep_supports_pipe_alternation() {
        let src = r#"
pub struct Config {
    pub port: u16,
}

impl Config {
    pub(crate) async fn load_auth() -> Self { todo!() }
    fn other() {}
}
"#;
        let both = extract_symbols(src, Lang::Rust, Some("load_auth|config"));
        assert_eq!(both.len(), 3);
        let trimmed = extract_symbols(src, Lang::Rust, Some("|auth|"));
        assert_eq!(trimmed.len(), 1);
        assert!(trimmed[0].2.contains("load_auth"));
    }

    #[test]
    fn go_and_c_cpp_symbols_extracted() {
        let go = "package detect\n\ntype Rule struct {\n  ID string\n}\n\nfunc (s *Scanner) Scan(data []byte) error {\n  return nil\n}\n";
        let gsyms = extract_symbols(go, Lang::Go, None);
        assert_eq!(gsyms.len(), 3);
        assert!(gsyms[1].2.contains("type Rule struct"));
        assert!(gsyms[2].2.contains("func (s *Scanner) Scan"));

        let c = "#define MAX_BUF 4096\nstatic CURLcode transfer(struct Curl_easy *data)\n{\n  if(data) {\n    return 0;\n  }\n}\n";
        let csyms = extract_symbols(c, Lang::CCpp, None);
        assert!(!csyms.iter().any(|s| s.2.contains("#define MAX_BUF")));
        assert!(csyms.iter().any(|s| s.2.contains("CURLcode transfer")));
        let c_macro = extract_symbols(c, Lang::CCpp, Some("max_buf"));
        assert_eq!(c_macro.len(), 1);
        assert!(c_macro[0].2.contains("#define MAX_BUF"));

        let cpp = "namespace ninja {\nstruct State {\n  int count;\n};\nclass Builder {\n  bool Build(const char *path) {\n    return true;\n  }\n};\n}\n";
        let cppsyms = extract_symbols(cpp, Lang::CCpp, None);
        assert!(cppsyms.iter().any(|s| s.2.contains("namespace ninja")));
        assert!(cppsyms.iter().any(|s| s.2.contains("struct State")));
        assert!(cppsyms.iter().any(|s| s.2.contains("class Builder")));
        assert!(cppsyms
            .iter()
            .any(|s| s.2.contains("Build(const char *path)")));
    }

    #[test]
    fn map_slice_extracts_matched_bodies_in_one_call() {
        let tmp = std::env::temp_dir().join("zing-map-slice-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("demo.rs");
        fs::write(
            &file,
            "pub fn alpha() -> u32 {\n    let x = 1;\n    x + 1\n}\n\npub fn beta() -> u32 {\n    42\n}\n\npub fn gamma() -> u32 {\n    99\n}\n",
        )
        .unwrap();

        let args = vec![
            "--grep".to_string(),
            "alpha|gamma".to_string(),
            "--slice".to_string(),
            file.display().to_string(),
        ];
        let (code, out) = run_captured(&args);
        assert_eq!(code, ExitCode::SUCCESS);
        assert!(out.contains("demo.rs:L1-L4 ==="));
        assert!(out.contains("    2:     let x = 1;"));
        assert!(out.contains("demo.rs:L10-L12 ==="));
        assert!(out.contains("   11:     99"));
        assert!(!out.contains("42"));

        // Tight byte budget caps output cleanly
        let capped_args = vec![
            "--slice".to_string(),
            "--max-bytes".to_string(),
            "256".to_string(),
            file.display().to_string(),
        ];
        let (cap_code, cap_out) = run_captured(&capped_args);
        assert_eq!(cap_code, ExitCode::SUCCESS);
        assert!(cap_out.contains("capped at 256B"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn map_ai_emits_tsv_omission_and_empty_receipts() {
        let tmp = std::env::temp_dir().join("zing-map-ai-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("demo.rs");
        fs::write(
            &file,
            "pub fn alpha() -> u32 {\n    1\n}\n\npub fn beta() -> u32 {\n    2\n}\n\npub fn gamma() -> u32 {\n    3\n}\n",
        )
        .unwrap();

        let (code, out) = run_captured(&[
            "--ai".to_string(),
            "--top".to_string(),
            "2".to_string(),
            file.display().to_string(),
        ]);
        assert_eq!(code, ExitCode::SUCCESS);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 5);
        assert!(lines[0].starts_with("@zing cmd=map files=1 symbols=3 "));
        assert_eq!(lines[1], "#symbols[2/3]\tfile\tline\tend\tsig");
        assert_eq!(lines[2].split('\t').count(), 4);
        assert!(lines[2].contains("pub fn alpha()"));
        assert_eq!(lines[4], "> omitted=1 next=\"--top 3 | --grep <substr>\"");

        // --top 0 returns all symbols with no omission receipt
        let (code_all, out_all) = run_captured(&[
            "--ai".to_string(),
            "--top".to_string(),
            "0".to_string(),
            file.display().to_string(),
        ]);
        assert_eq!(code_all, ExitCode::SUCCESS);
        assert!(out_all.contains("#symbols[3/3]\tfile\tline\tend\tsig"));
        assert!(!out_all.contains("> omitted="));

        // 0 matched symbols emits affirmative 1-line receipt
        let (code_empty, out_empty) = run_captured(&[
            "--ai".to_string(),
            "--grep".to_string(),
            "does_not_exist".to_string(),
            file.display().to_string(),
        ]);
        assert_eq!(code_empty, ExitCode::SUCCESS);
        assert_eq!(out_empty.lines().count(), 1);
        assert!(out_empty.contains("@zing cmd=map files=1 symbols=0 "));

        // Parse error in --ai mode emits !err zing:
        let (code_err, out_err) = run_captured(&["--ai".to_string()]);
        assert_eq!(code_err, ExitCode::from(2));
        assert!(out_err.starts_with("!err zing: map: "));

        let _ = fs::remove_dir_all(&tmp);
    }
}
