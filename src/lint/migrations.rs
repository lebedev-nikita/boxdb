//! Migration directory linting and in-memory execution verification.
use super::{
    Diagnostic, LintOptions, LintReport, SchemaContext, Severity, lint_section, normalize_newlines,
    sort_diagnostics,
};
use crate::migrations::MigrationFile;
use crate::sql::{
    ast::{Document, Statement},
    lexer::{self, Loc},
};
use crate::{Database, Format, Result};
use std::fs;
use std::path::Path;

pub(crate) fn check_forbidden_statements(
    doc: &Document,
    path: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for node in &doc.statements {
        check_forbidden_stmt(&node.stmt, node.loc, path, diagnostics);
    }
}

fn check_forbidden_stmt(
    stmt: &Statement,
    loc: Loc,
    path: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let keyword = match stmt {
        Statement::Begin { .. } => Some("BEGIN"),
        Statement::Commit { keyword, .. } => Some(*keyword),
        Statement::Rollback { .. } => Some("ROLLBACK"),
        Statement::Savepoint(_) => Some("SAVEPOINT"),
        Statement::Release { .. } => Some("RELEASE"),
        Statement::Pragma { .. } => Some("PRAGMA"),
        Statement::Vacuum { .. } => Some("VACUUM"),
        Statement::Attach { .. } => Some("ATTACH"),
        Statement::Detach { .. } => Some("DETACH"),
        Statement::Explain { stmt, .. } => {
            check_forbidden_stmt(stmt, loc, path, diagnostics);
            None
        }
        _ => None,
    };
    if let Some(kw) = keyword {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            rule: "migration-forbidden-statement".into(),
            message: format!(
                "{kw} is not allowed inside a migration; BoxDB manages the connection and transaction"
            ),
            path: path.map(str::to_owned),
            line: (loc.line > 0).then_some(loc.line),
            column: (loc.col > 0).then_some(loc.col),
            suggestion: None,
        });
    }
}

pub(crate) fn lint_directory(
    dir: &Path,
    options: &LintOptions,
    schema: &SchemaContext,
) -> Result<LintReport> {
    let mut entries = fs::read_dir(dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.path();
        if !path.is_file() || path.extension().is_none_or(|ext| ext != "sql") {
            continue;
        }
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| crate::Error::new("invalid migration filename".into()))?
            .to_owned();
        files.push(MigrationFile {
            filename,
            sql: fs::read_to_string(&path)?,
        });
    }
    Ok(lint_files(&files, Some(dir), options, schema))
}

struct ParsedMigration {
    version: String,
    label: String,
    up_sql: String,
    up_start_line: usize,
    down_sql: String,
    down_start_line: usize,
    up_has_errors: bool,
    up_has_readable_error: bool,
    down_empty: bool,
    down_has_errors: bool,
}

fn parse_version(filename: &str) -> Option<String> {
    if filename.contains(['/', '\\']) {
        return None;
    }
    let path = Path::new(filename);
    if path.extension().is_none_or(|ext| ext != "sql") {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let (version, name) = stem.split_once('_')?;
    if version.len() != 14 || !version.bytes().all(|b| b.is_ascii_digit()) || name.is_empty() {
        return None;
    }
    Some(version.to_owned())
}

pub(crate) fn lint_files(
    files: &[MigrationFile],
    base_dir: Option<&Path>,
    options: &LintOptions,
    base_schema: &SchemaContext,
) -> LintReport {
    let mut diagnostics = Vec::new();
    let mut valid = Vec::new();
    for file in files {
        let label = match base_dir {
            Some(dir) => dir.join(&file.filename).display().to_string(),
            None => file.filename.clone(),
        };
        let Some(version) = parse_version(&file.filename) else {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: "migration-filename".into(),
                message: format!(
                    "expected VERSION_NAME.sql with a 14-digit version, got '{}'",
                    file.filename
                ),
                path: Some(label),
                line: None,
                column: None,
                suggestion: None,
            });
            continue;
        };
        valid.push((version, label, normalize_newlines(&file.sql)));
    }
    valid.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut has_duplicates = false;
    for pair in valid.windows(2) {
        if pair[0].0 == pair[1].0 {
            has_duplicates = true;
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: "migration-duplicate-version".into(),
                message: format!("duplicate migration version: {}", pair[0].0),
                path: Some(pair[1].1.clone()),
                line: None,
                column: None,
                suggestion: None,
            });
        }
    }

    let mut schema = base_schema.clone();
    let mut parsed = Vec::with_capacity(valid.len());
    for (version, label, sql) in valid {
        let sections = match lexer::split_migration_sections(&sql) {
            Ok(Some(s)) => s,
            Ok(None) => {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    rule: "migration-sections".into(),
                    message: "missing -- migrate:up and -- migrate:down sections".into(),
                    path: Some(label),
                    line: Some(1),
                    column: Some(1),
                    suggestion: None,
                });
                continue;
            }
            Err(err) => {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    rule: "migration-sections".into(),
                    message: err.message,
                    path: Some(label),
                    line: (err.loc.line > 0).then_some(err.loc.line),
                    column: (err.loc.col > 0).then_some(err.loc.col),
                    suggestion: None,
                });
                continue;
            }
        };

        let before_up = diagnostics.len();
        let up_empty = lint_section(
            sections.up,
            sections.up_start_line,
            Some(&label),
            options,
            &mut schema,
            true,
            &mut diagnostics,
        );
        if up_empty == Some(true) {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: "migration-empty-up".into(),
                message: "empty migrate:up section".into(),
                path: Some(label.clone()),
                line: Some(sections.up_directive_line),
                column: Some(1),
                suggestion: None,
            });
        }
        let up_slice = &diagnostics[before_up..];
        let up_has_errors = up_slice.iter().any(|d| d.severity == Severity::Error);
        let up_has_readable_error = up_slice
            .iter()
            .any(|d| d.severity == Severity::Error && d.rule == "readable-incompatible");

        let before_down = diagnostics.len();
        let mut down_schema = schema.clone();
        let down_empty_opt = lint_section(
            sections.down,
            sections.down_start_line,
            Some(&label),
            options,
            &mut down_schema,
            true,
            &mut diagnostics,
        );
        let down_empty = down_empty_opt == Some(true);
        if options.check_down && down_empty {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: "migration-down".into(),
                message: "empty migrate:down section; cannot roll back".into(),
                path: Some(label.clone()),
                line: Some(sections.down_directive_line),
                column: Some(1),
                suggestion: None,
            });
        }
        let down_has_errors = diagnostics[before_down..]
            .iter()
            .any(|d| d.severity == Severity::Error);

        parsed.push(ParsedMigration {
            version,
            label,
            up_sql: sections.up.to_owned(),
            up_start_line: sections.up_start_line,
            down_sql: sections.down.to_owned(),
            down_start_line: sections.down_start_line,
            up_has_errors,
            up_has_readable_error,
            down_empty,
            down_has_errors,
        });
    }

    if !has_duplicates && !parsed.is_empty() {
        run_in_memory_chain(&parsed, options, &mut diagnostics);
    }

    sort_diagnostics(&mut diagnostics);
    LintReport::from_diagnostics(diagnostics, files.len())
}

fn run_in_memory_chain(
    migrations: &[ParsedMigration],
    options: &LintOptions,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut db = Database::memory();
    let mut all_up_ok = true;
    for mig in migrations {
        if mig.up_has_errors {
            all_up_ok = false;
            break;
        }
        if execute_section(
            &mut db,
            &mig.up_sql,
            mig.up_start_line,
            &mig.label,
            "migration-up",
            &format!("migration {} up failed", mig.version),
            diagnostics,
        )
        .is_err()
        {
            all_up_ok = false;
            break;
        }
        if options.format == Format::Readable
            && !mig.up_has_readable_error
            && let Err(err) = db.verify_readable()
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: "readable-incompatible".into(),
                message: format!(
                    "migration {} is incompatible with readable format: {err}",
                    mig.version
                ),
                path: Some(mig.label.clone()),
                line: Some(mig.up_start_line),
                column: Some(1),
                suggestion: None,
            });
            all_up_ok = false;
            break;
        }
    }

    if all_up_ok && options.check_down {
        for mig in migrations.iter().rev() {
            if mig.down_empty || mig.down_has_errors {
                break;
            }
            if execute_section(
                &mut db,
                &mig.down_sql,
                mig.down_start_line,
                &mig.label,
                "migration-down",
                &format!("migration {} down failed", mig.version),
                diagnostics,
            )
            .is_err()
            {
                break;
            }
        }
    }
}

fn execute_section(
    db: &mut Database,
    sql: &str,
    section_start_line: usize,
    path: &str,
    rule: &str,
    context: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> std::result::Result<(), ()> {
    let stmts = match crate::split(sql) {
        Ok(s) => s,
        Err(err) => {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: rule.to_owned(),
                message: format!("{context}: {err}"),
                path: Some(path.to_owned()),
                line: Some(section_start_line),
                column: Some(1),
                suggestion: None,
            });
            return Err(());
        }
    };
    if let Err(err) = db.execute("BEGIN IMMEDIATE") {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            rule: rule.to_owned(),
            message: format!("{context}: {err}"),
            path: Some(path.to_owned()),
            line: Some(section_start_line),
            column: Some(1),
            suggestion: None,
        });
        return Err(());
    }
    for stmt in stmts {
        if crate::schema::keyword(stmt).is_empty() {
            continue;
        }
        if let Err(err) = db.execute(stmt) {
            if db.in_transaction() {
                let _ = db.execute("ROLLBACK");
            }
            let loc = stmt_start_loc(sql, stmt, section_start_line);
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: rule.to_owned(),
                message: format!("{context}: {err}"),
                path: Some(path.to_owned()),
                line: Some(loc.line),
                column: Some(loc.col),
                suggestion: None,
            });
            return Err(());
        }
    }
    if let Err(err) = db.execute("COMMIT") {
        if db.in_transaction() {
            let _ = db.execute("ROLLBACK");
        }
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            rule: rule.to_owned(),
            message: format!("{context}: {err}"),
            path: Some(path.to_owned()),
            line: Some(section_start_line),
            column: Some(1),
            suggestion: None,
        });
        return Err(());
    }
    Ok(())
}

fn stmt_start_loc(section: &str, stmt: &str, section_start_line: usize) -> Loc {
    let base_ptr = section.as_ptr() as usize;
    let stmt_ptr = stmt.as_ptr() as usize;
    let mut offset = stmt_ptr.saturating_sub(base_ptr).min(section.len());
    let bytes = section.as_bytes();
    while offset < bytes.len() {
        let b = bytes[offset];
        if b.is_ascii_whitespace() {
            offset += 1;
        } else if b == b'-' && bytes.get(offset + 1) == Some(&b'-') {
            offset += 2;
            while offset < bytes.len() && bytes[offset] != b'\n' {
                offset += 1;
            }
        } else if b == b'/' && bytes.get(offset + 1) == Some(&b'*') {
            offset += 2;
            while offset + 1 < bytes.len() && !(bytes[offset] == b'*' && bytes[offset + 1] == b'/')
            {
                offset += 1;
            }
            offset = (offset + 2).min(bytes.len());
        } else {
            break;
        }
    }
    let prefix = &section[..offset];
    let newlines = prefix.bytes().filter(|&b| b == b'\n').count();
    let line = section_start_line + newlines;
    let col = prefix.rfind('\n').map_or(prefix.chars().count(), |idx| {
        prefix[idx + 1..].chars().count()
    }) + 1;
    Loc::new(line, col)
}
