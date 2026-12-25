use std::fs;
use std::path::Path;
use std::process::ExitCode;

const DEFAULT_MAX_BYTES: usize = 4096;
const MAX_SIG_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lang {
    Php,
    Rust,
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
    let mut grep: Option<String> = None;
    let mut max_bytes = DEFAULT_MAX_BYTES;
    let mut files: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--grep" | "-g" => {
                i += 1;
                if let Some(val) = args.get(i) {
                    grep = Some(val.to_ascii_lowercase());
                } else {
                    eprintln!("zing map: --grep requires a value");
                    return ExitCode::from(2);
                }
            }
            "--max-bytes" => {
                i += 1;
                if let Some(val) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    max_bytes = val.max(256);
                } else {
                    eprintln!("zing map: --max-bytes requires an integer");
                    return ExitCode::from(2);
                }
            }
            "-h" | "--help" => {
                eprintln!("Usage: zing map [--grep <substr>] [--max-bytes <N>] <file...>");
                return ExitCode::SUCCESS;
            }
            other => files.push(other.to_string()),
        }
        i += 1;
    }

    if files.is_empty() {
        eprintln!("zing map: specify at least one file");
        return ExitCode::from(2);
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
                let total_lines = content.lines().count();
                let header = format!("{file} ({total_lines} lines)\n");
                append_capped(&mut out, &header, max_bytes, &mut truncated);
                if truncated {
                    break;
                }
                let symbols = extract_symbols(&content, lang, grep.as_deref());
                if symbols.is_empty() {
                    append_capped(
                        &mut out,
                        "  (no symbols matched)\n",
                        max_bytes,
                        &mut truncated,
                    );
                } else {
                    for (line_no, indent, sig) in symbols {
                        let pad = if indent > 0 { "  " } else { "" };
                        let entry = format!("L{line_no}: {pad}{sig}\n");
                        if !append_capped(&mut out, &entry, max_bytes, &mut truncated) {
                            break;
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
        out.push_str("... [truncated; pass --grep <term> or --max-bytes <N>]\n");
    }

    print!("{out}");
    if any_err {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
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
            Lang::Php | Lang::Rust | Lang::JsTs | Lang::KotlinJava | Lang::Css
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
            if let Some(needle) = grep {
                if !sig.to_ascii_lowercase().contains(needle) {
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
}
