use crate::ai;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialect {
    Auto,
    MariaDb,
    Sqlite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Severity {
    Error,
    Warn,
}

#[derive(Debug, PartialEq, Eq)]
struct Finding {
    line: usize,
    severity: Severity,
    message: String,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut dialect = Dialect::Auto;
    let mut strict = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;
    let mut files: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dialect" | "-d" => {
                i += 1;
                match args.get(i).map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("auto") => dialect = Dialect::Auto,
                    Some("mariadb" | "mysql") => dialect = Dialect::MariaDb,
                    Some("sqlite" | "room") => dialect = Dialect::Sqlite,
                    _ => {
                        if ai_early {
                            ai::eprint_err(
                                "sql-lint",
                                "--dialect must be auto, mariadb, or sqlite",
                                None,
                            );
                        } else {
                            eprintln!("zing sql-lint: --dialect must be auto, mariadb, or sqlite");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "--strict" => strict = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("sql-lint", msg, None);
                        } else {
                            eprintln!("zing sql-lint: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing sql-lint [--dialect auto|mariadb|sqlite] [--strict] [--ai] [--top <N>] <file...>"
                );
                return ExitCode::SUCCESS;
            }
            other => files.push(other.to_string()),
        }
        i += 1;
    }

    if files.is_empty() {
        if ai_early {
            ai::eprint_err(
                "sql-lint",
                "specify at least one .sql or migration file",
                Some("zing sql-lint --ai <file.sql>"),
            );
        } else {
            eprintln!("zing sql-lint: specify at least one .sql or migration file");
        }
        return ExitCode::from(2);
    }

    if as_ai {
        let mut pass_files = 0usize;
        let mut fail_files = 0usize;
        let mut total_errors = 0usize;
        let mut total_warns = 0usize;
        let mut all_rows: Vec<(String, usize, &'static str, String)> = Vec::new();

        for file in &files {
            let path = Path::new(file);
            let content = match fs::read_to_string(path) {
                Ok(c) => c,
                Err(e) => {
                    fail_files += 1;
                    total_errors += 1;
                    all_rows.push((file.clone(), 0, "error", format!("read failed: {e}")));
                    continue;
                }
            };
            let resolved = resolve_dialect(dialect, path, &content);
            let findings = lint_sql(&content, resolved);
            let errors = findings
                .iter()
                .filter(|f| f.severity == Severity::Error)
                .count();
            let warns = findings
                .iter()
                .filter(|f| f.severity == Severity::Warn)
                .count();
            total_errors += errors;
            total_warns += warns;
            if errors > 0 || (strict && warns > 0) {
                fail_files += 1;
            } else {
                pass_files += 1;
            }
            for f in findings {
                let sev = match f.severity {
                    Severity::Error => "error",
                    Severity::Warn => "warn",
                };
                all_rows.push((file.clone(), f.line, sev, f.message));
            }
        }

        print!(
            "{}",
            render_sql_lint_ai(
                files.len(),
                pass_files,
                fail_files,
                total_errors,
                total_warns,
                &all_rows,
                top,
            )
        );
        return if fail_files > 0 {
            ExitCode::from(1)
        } else {
            ExitCode::SUCCESS
        };
    }

    let mut any_fail = false;

    for file in &files {
        let path = Path::new(file);
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                println!("FAIL {file}: {e}");
                any_fail = true;
                continue;
            }
        };

        let resolved = resolve_dialect(dialect, path, &content);
        let findings = lint_sql(&content, resolved);
        let errors = findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count();
        let warns = findings
            .iter()
            .filter(|f| f.severity == Severity::Warn)
            .count();

        let failed = errors > 0 || (strict && warns > 0);
        if failed {
            any_fail = true;
            println!("FAIL {file} ({errors} errors, {warns} warnings)");
        } else if warns > 0 {
            println!("PASS {file} ({warns} warnings)");
        } else {
            println!("PASS {file}");
        }

        for f in &findings {
            let tag = match f.severity {
                Severity::Error => "ERROR",
                Severity::Warn => "WARN",
            };
            println!("  L{} [{tag}] {}", f.line, f.message);
        }
    }

    if any_fail {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn render_sql_lint_ai(
    files: usize,
    pass: usize,
    fail: usize,
    errors: usize,
    warns: usize,
    rows: &[(String, usize, &'static str, String)],
    top: Option<usize>,
) -> String {
    let total = rows.len();
    let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
    let mut out = String::with_capacity(128 + shown * 96);
    ai::write_header(
        &mut out,
        "sql-lint",
        &[
            ("files", files.to_string()),
            ("pass", pass.to_string()),
            ("fail", fail.to_string()),
            ("errors", errors.to_string()),
            ("warns", warns.to_string()),
        ],
    );
    if total > 0 {
        ai::write_section(
            &mut out,
            "findings",
            shown,
            total,
            None,
            &["file", "line", "sev", "msg"],
        );
        for (file, line, sev, msg) in rows.iter().take(shown) {
            let line_s = line.to_string();
            ai::write_row(
                &mut out,
                &[
                    (file, ai::PATH_CAP),
                    (&line_s, 0),
                    (sev, 0),
                    (msg, ai::TEXT_CAP),
                ],
            );
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    out
}

fn resolve_dialect(requested: Dialect, path: &Path, content: &str) -> Dialect {
    if requested != Dialect::Auto {
        return requested;
    }
    let lower = content.to_ascii_lowercase();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "kt"
        || ext == "kts"
        || lower.contains("pragma ")
        || lower.contains("rusqlite")
        || lower.contains("sqlite")
        || lower.contains("@entity(")
    {
        Dialect::Sqlite
    } else {
        Dialect::MariaDb
    }
}

fn is_snake_case(ident: &str) -> bool {
    if ident.is_empty() {
        return true;
    }
    let bytes = ident.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    if bytes[bytes.len() - 1] == b'_' {
        return false;
    }
    let mut prev_underscore = false;
    for &b in bytes {
        if b == b'_' {
            if prev_underscore {
                return false;
            }
            prev_underscore = true;
        } else if b.is_ascii_lowercase() || b.is_ascii_digit() {
            prev_underscore = false;
        } else {
            return false;
        }
    }
    true
}

fn is_sql_keyword(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "PRIMARY"
            | "UNIQUE"
            | "INDEX"
            | "KEY"
            | "CONSTRAINT"
            | "FOREIGN"
            | "CHECK"
            | "FULLTEXT"
            | "SPATIAL"
            | "ENGINE"
            | "DEFAULT"
            | "CHARSET"
            | "CHARACTER"
            | "COLLATE"
            | "COMMENT"
            | "IF"
            | "NOT"
            | "EXISTS"
            | "NULL"
            | "AUTO_INCREMENT"
            | "AUTOINCREMENT"
            | "REFERENCES"
            | "ON"
            | "DELETE"
            | "UPDATE"
            | "CASCADE"
            | "SET"
            | "RESTRICT"
            | "NO"
            | "ACTION"
            | "ADD"
            | "DROP"
            | "MODIFY"
            | "CHANGE"
            | "COLUMN"
            | "TABLE"
            | "CREATE"
            | "ALTER"
            | "AFTER"
            | "FIRST"
            | "USING"
            | "BTREE"
            | "HASH"
            | "STRICT"
            | "WITHOUT"
            | "ROWID"
            | "SELECT"
            | "INSERT"
            | "VALUES"
            | "WHERE"
            | "FROM"
            | "INTO"
            | "BEGIN"
            | "COMMIT"
            | "END"
            | "AS"
            | "AND"
            | "OR"
    )
}

fn clean_ident(raw: &str) -> Option<String> {
    let s = raw
        .trim()
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '(' | ')' | ',' | ';'));
    if s.is_empty() || s.starts_with('$') || s.contains('{') || s.contains('}') {
        return None;
    }
    // Strip schema prefix like `db`.`table` -> `table`
    let ident = s.rsplit('.').next().unwrap_or(s).trim_matches(['`', '"']);
    if ident.is_empty()
        || !ident
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    if is_sql_keyword(ident) {
        return None;
    }
    Some(ident.to_string())
}

fn is_money_column(col: &str) -> bool {
    let lower = col.to_ascii_lowercase();
    if lower.contains("price")
        || lower.contains("amount")
        || lower.contains("cost")
        || lower.contains("balance")
        || lower.contains("subtotal")
    {
        return true;
    }
    lower
        .split('_')
        .any(|part| matches!(part, "fee" | "tax" | "total"))
}

fn lint_sql(content: &str, dialect: Dialect) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut in_create_table = false;
    let mut create_start_line: usize = 0;
    let mut create_block_buf = String::new();
    let mut paren_depth: i32 = 0;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("--") || trimmed.starts_with("//") {
            continue;
        }
        let upper = trimmed.to_ascii_uppercase();

        // 1. Forbidden MariaDB/MySQL engine/charset/collation patterns
        if upper.contains("ENGINE=MYISAM") || upper.contains("ENGINE = MYISAM") {
            findings.push(Finding {
                line: line_no,
                severity: Severity::Error,
                message: "Use ENGINE=InnoDB instead of MyISAM".to_string(),
            });
        }
        if upper.contains("UTF8MB4_0900_AI_CI") {
            findings.push(Finding {
                line: line_no,
                severity: Severity::Error,
                message: "Use utf8mb4_unicode_ci instead of utf8mb4_0900_ai_ci".to_string(),
            });
        }
        if upper.contains("CHARSET=LATIN1")
            || upper.contains("CHARSET = LATIN1")
            || upper.contains("CHARACTER SET LATIN1")
        {
            findings.push(Finding {
                line: line_no,
                severity: Severity::Error,
                message: "Use utf8mb4 instead of latin1".to_string(),
            });
        }
        if (upper.contains("CHARSET=UTF8") || upper.contains("CHARACTER SET UTF8"))
            && !upper.contains("UTF8MB4")
        {
            findings.push(Finding {
                line: line_no,
                severity: Severity::Error,
                message: "Use utf8mb4 (4-byte) instead of legacy 3-byte utf8".to_string(),
            });
        }

        // 2. Detect CREATE TABLE
        if let Some(pos) = upper.find("CREATE TABLE") {
            let after = trimmed[pos + "CREATE TABLE".len()..].trim_start();
            let mut tokens = after.split_whitespace().peekable();
            if tokens
                .peek()
                .map(|t| t.eq_ignore_ascii_case("IF"))
                .unwrap_or(false)
            {
                tokens.next();
                if tokens
                    .peek()
                    .map(|t| t.eq_ignore_ascii_case("NOT"))
                    .unwrap_or(false)
                {
                    tokens.next();
                }
                if tokens
                    .peek()
                    .map(|t| t.eq_ignore_ascii_case("EXISTS"))
                    .unwrap_or(false)
                {
                    tokens.next();
                }
            }
            if let Some(tbl_tok) = tokens.next() {
                let tbl_tok = tbl_tok.split('(').next().unwrap_or(tbl_tok);
                if let Some(tbl) = clean_ident(tbl_tok) {
                    if !is_snake_case(&tbl) {
                        findings.push(Finding {
                            line: line_no,
                            severity: Severity::Error,
                            message: format!("Table '{tbl}' must be snake_case"),
                        });
                    }
                }
            }
            in_create_table = true;
            create_start_line = line_no;
            create_block_buf.clear();
            create_block_buf.push_str(&upper);
            paren_depth = count_parens(trimmed);
            if paren_depth <= 0 && trimmed.contains(';') {
                check_create_table_footer(
                    &create_block_buf,
                    create_start_line,
                    dialect,
                    &mut findings,
                );
                in_create_table = false;
            }
            continue;
        }

        // 3. Inside CREATE TABLE body
        if in_create_table {
            create_block_buf.push(' ');
            create_block_buf.push_str(&upper);

            // Check column / key lines at paren_depth == 1
            if paren_depth == 1 && !trimmed.starts_with(')') {
                check_ddl_line(trimmed, &upper, line_no, &mut findings);
            }

            paren_depth += count_parens(trimmed);
            if paren_depth <= 0 {
                // Footer might be on this line (e.g. `) ENGINE=InnoDB ...;`)
                check_create_table_footer(
                    &create_block_buf,
                    create_start_line,
                    dialect,
                    &mut findings,
                );
                in_create_table = false;
            }
            continue;
        }

        // 4. ALTER TABLE / ADD COLUMN / CREATE INDEX
        if let Some(pos) = upper.find("ALTER TABLE") {
            let after = trimmed[pos + "ALTER TABLE".len()..].trim_start();
            if let Some(tbl_tok) = after.split_whitespace().next() {
                if let Some(tbl) = clean_ident(tbl_tok) {
                    if !is_snake_case(&tbl) {
                        findings.push(Finding {
                            line: line_no,
                            severity: Severity::Error,
                            message: format!("Table '{tbl}' must be snake_case"),
                        });
                    }
                }
            }
        }
        if let Some(pos) = upper.find("ADD COLUMN") {
            let after = trimmed[pos + "ADD COLUMN".len()..].trim_start();
            let mut toks = after.split_whitespace().peekable();
            if toks
                .peek()
                .map(|t| t.eq_ignore_ascii_case("IF"))
                .unwrap_or(false)
            {
                toks.next();
                toks.next();
                toks.next();
            }
            if let Some(col_tok) = toks.next() {
                if let Some(col) = clean_ident(col_tok) {
                    if !is_snake_case(&col) {
                        findings.push(Finding {
                            line: line_no,
                            severity: Severity::Error,
                            message: format!("Column '{col}' must be snake_case"),
                        });
                    }
                    let rest_upper = after.to_ascii_uppercase();
                    if is_money_column(&col)
                        && (rest_upper.contains(" FLOAT") || rest_upper.contains(" DOUBLE"))
                    {
                        findings.push(Finding {
                            line: line_no,
                            severity: Severity::Error,
                            message: format!(
                                "Use DECIMAL(p,s) instead of FLOAT/DOUBLE for monetary column '{col}'"
                            ),
                        });
                    }
                }
            }
        }
        if let Some(pos) = upper
            .find("CREATE INDEX")
            .or_else(|| upper.find("CREATE UNIQUE INDEX"))
        {
            let is_unique = upper[pos..].starts_with("CREATE UNIQUE");
            let kw_len = if is_unique {
                "CREATE UNIQUE INDEX".len()
            } else {
                "CREATE INDEX".len()
            };
            let after = trimmed[pos + kw_len..].trim_start();
            let mut toks = after.split_whitespace().peekable();
            if toks
                .peek()
                .map(|t| t.eq_ignore_ascii_case("IF"))
                .unwrap_or(false)
            {
                toks.next();
                toks.next();
                toks.next();
            }
            if let Some(idx_tok) = toks.next() {
                if let Some(idx_name) = clean_ident(idx_tok) {
                    if !is_snake_case(&idx_name) {
                        findings.push(Finding {
                            line: line_no,
                            severity: Severity::Error,
                            message: format!("Index '{idx_name}' must be snake_case"),
                        });
                    } else if is_unique
                        && !idx_name.starts_with("uq_")
                        && !idx_name.starts_with("idx_")
                    {
                        findings.push(Finding {
                            line: line_no,
                            severity: Severity::Warn,
                            message: format!("Unique index '{idx_name}' should start with uq_"),
                        });
                    } else if !is_unique && !idx_name.starts_with("idx_") {
                        findings.push(Finding {
                            line: line_no,
                            severity: Severity::Warn,
                            message: format!("Index '{idx_name}' should start with idx_"),
                        });
                    }
                }
            }
        }
    }

    findings
}

fn count_parens(s: &str) -> i32 {
    let mut delta = 0i32;
    let mut in_single = false;
    for b in s.bytes() {
        match b {
            b'\'' => in_single = !in_single,
            b'(' if !in_single => delta += 1,
            b')' if !in_single => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn check_ddl_line(trimmed: &str, upper: &str, line_no: usize, findings: &mut Vec<Finding>) {
    let mut toks = trimmed.split_whitespace();
    let Some(first) = toks.next() else {
        return;
    };
    let first_up = first.to_ascii_uppercase();

    // Index / Constraint lines inside CREATE TABLE
    if matches!(first_up.as_str(), "INDEX" | "KEY" | "UNIQUE" | "CONSTRAINT") {
        let next = match first_up.as_str() {
            "UNIQUE" => {
                let n = toks.next();
                if n.map(|w| w.eq_ignore_ascii_case("KEY") || w.eq_ignore_ascii_case("INDEX"))
                    .unwrap_or(false)
                {
                    toks.next()
                } else {
                    n
                }
            }
            _ => toks.next(),
        };
        if let Some(name_tok) = next {
            let name_tok = name_tok.split('(').next().unwrap_or(name_tok);
            if let Some(name) = clean_ident(name_tok) {
                if !is_snake_case(&name) {
                    findings.push(Finding {
                        line: line_no,
                        severity: Severity::Error,
                        message: format!("Index/constraint '{name}' must be snake_case"),
                    });
                }
            }
        }
        return;
    }

    if matches!(first_up.as_str(), "PRIMARY" | "FOREIGN" | "CHECK") {
        return;
    }

    // Column definition: `<col_name> <TYPE> ...`
    if let Some(col) = clean_ident(first) {
        if !is_snake_case(&col) {
            findings.push(Finding {
                line: line_no,
                severity: Severity::Error,
                message: format!("Column '{col}' must be snake_case"),
            });
        }
        if is_money_column(&col) && (upper.contains(" FLOAT") || upper.contains(" DOUBLE")) {
            findings.push(Finding {
                line: line_no,
                severity: Severity::Error,
                message: format!(
                    "Use DECIMAL(p,s) instead of FLOAT/DOUBLE for monetary column '{col}'"
                ),
            });
        }
    }
}

fn check_create_table_footer(
    block_upper: &str,
    start_line: usize,
    dialect: Dialect,
    findings: &mut Vec<Finding>,
) {
    if dialect != Dialect::MariaDb {
        return;
    }
    if !block_upper.contains("INNODB") {
        findings.push(Finding {
            line: start_line,
            severity: Severity::Warn,
            message: "MariaDB CREATE TABLE should declare ENGINE=InnoDB".to_string(),
        });
    }
    if !block_upper.contains("UTF8MB4_UNICODE_CI") {
        findings.push(Finding {
            line: start_line,
            severity: Severity::Warn,
            message: "MariaDB CREATE TABLE should declare COLLATE=utf8mb4_unicode_ci".to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_mariadb_table_passes() {
        let sql = r#"
CREATE TABLE IF NOT EXISTS user_sessions (
    id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
    user_id INT UNSIGNED NOT NULL,
    total_amount DECIMAL(10,2) NOT NULL DEFAULT 0.00,
    is_active TINYINT(1) NOT NULL DEFAULT 1,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    INDEX idx_user_sessions_user_id (user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
"#;
        let findings = lint_sql(sql, Dialect::MariaDb);
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
    }

    #[test]
    fn catches_camel_case_myisam_and_float_money() {
        let sql = r#"
CREATE TABLE UserOrders (
    orderId INT PRIMARY KEY,
    totalPrice DOUBLE NOT NULL
) ENGINE=MyISAM DEFAULT CHARSET=latin1 COLLATE=utf8mb4_0900_ai_ci;
"#;
        let findings = lint_sql(sql, Dialect::MariaDb);
        let msgs: Vec<&str> = findings.iter().map(|f| f.message.as_str()).collect();
        assert!(msgs.iter().any(|m| m.contains("UserOrders")));
        assert!(msgs.iter().any(|m| m.contains("orderId")));
        assert!(msgs.iter().any(|m| m.contains("totalPrice")));
        assert!(msgs.iter().any(|m| m.contains("DECIMAL")));
        assert!(msgs.iter().any(|m| m.contains("MyISAM")));
        assert!(msgs.iter().any(|m| m.contains("latin1")));
        assert!(msgs.iter().any(|m| m.contains("utf8mb4_0900_ai_ci")));
    }

    #[test]
    fn sqlite_dialect_skips_innodb_warnings() {
        let sql = r#"
CREATE TABLE local_cache (
    id INTEGER PRIMARY KEY,
    cache_key TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX idx_local_cache_key ON local_cache (cache_key);
"#;
        let findings = lint_sql(sql, Dialect::Sqlite);
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
    }

    #[test]
    fn sql_lint_ai_emits_tsv_omission_and_clean_receipt() {
        let clean = render_sql_lint_ai(1, 1, 0, 0, 0, &[], None);
        assert_eq!(
            clean.trim(),
            "@zing cmd=sql-lint files=1 pass=1 fail=0 errors=0 warns=0"
        );

        let rows = vec![
            (
                "migrations/001.sql".to_string(),
                4,
                "error",
                "use DECIMAL\tnot DOUBLE".to_string(),
            ),
            (
                "migrations/001.sql".to_string(),
                8,
                "warn",
                "missing InnoDB".to_string(),
            ),
        ];
        let out = render_sql_lint_ai(1, 0, 1, 1, 1, &rows, Some(1));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines[0],
            "@zing cmd=sql-lint files=1 pass=0 fail=1 errors=1 warns=1"
        );
        assert_eq!(lines[1], "#findings[1/2]\tfile\tline\tsev\tmsg");
        assert_eq!(
            lines[2],
            "migrations/001.sql\t4\terror\tuse DECIMAL not DOUBLE"
        );
        assert_eq!(lines[3], "> omitted=1 next=\"--top 2\"");
    }
}
