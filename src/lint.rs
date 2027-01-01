//! Static and migration linter for BoxDB SQL files.
mod migrations;
mod rules;

use crate::migrations::MigrationFile;
use crate::sql::{lexer, parser};
use crate::{Error, Format, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Diagnostic severity reported by the linter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Error => write!(f, "error"),
            Self::Warning => write!(f, "warning"),
        }
    }
}

/// A single lint finding with optional source coordinates and replacement suggestion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub rule: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// Options controlling lint checks.
#[derive(Clone, Debug)]
pub struct LintOptions {
    /// Optional SQL file, migration directory, or `boxdb-schema` YAML file providing table metadata.
    pub schema: Option<PathBuf>,
    /// Target storage format for compatibility checks.
    pub format: Format,
    /// Verify that every migration has a non-empty, executable `migrate:down` rollback.
    pub check_down: bool,
}

impl Default for LintOptions {
    fn default() -> Self {
        Self {
            schema: None,
            format: Format::Binary,
            check_down: false,
        }
    }
}

/// Summary and full list of diagnostics produced by linting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintReport {
    pub diagnostics: Vec<Diagnostic>,
    pub errors: usize,
    pub warnings: usize,
    pub files: usize,
}

impl LintReport {
    pub fn has_errors(&self) -> bool {
        self.errors > 0
    }

    pub fn is_clean(&self) -> bool {
        self.diagnostics.is_empty()
    }

    pub(crate) fn from_diagnostics(diagnostics: Vec<Diagnostic>, files: usize) -> Self {
        let errors = diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        let warnings = diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count();
        Self {
            diagnostics,
            errors,
            warnings,
            files,
        }
    }

    fn extend(&mut self, other: Self) {
        self.diagnostics.extend(other.diagnostics);
        self.errors += other.errors;
        self.warnings += other.warnings;
        self.files += other.files;
    }
}

/// Tracked schema knowledge (currently `READONLY` columns per main-database table).
#[derive(Clone, Debug, Default)]
pub(crate) struct SchemaContext {
    tables: BTreeMap<String, BTreeSet<String>>,
}

impl SchemaContext {
    pub(crate) fn set_table_readonly(&mut self, table: &str, cols: BTreeSet<String>) {
        self.tables.insert(table.to_ascii_lowercase(), cols);
    }

    pub(crate) fn drop_table(&mut self, table: &str) {
        self.tables.remove(&table.to_ascii_lowercase());
    }

    pub(crate) fn rename_table(&mut self, old: &str, new: &str) {
        if let Some(cols) = self.tables.remove(&old.to_ascii_lowercase()) {
            self.tables.insert(new.to_ascii_lowercase(), cols);
        }
    }

    pub(crate) fn add_readonly_column(&mut self, table: &str, col: &str) {
        self.tables
            .entry(table.to_ascii_lowercase())
            .or_default()
            .insert(col.to_ascii_lowercase());
    }

    pub(crate) fn drop_column(&mut self, table: &str, col: &str) {
        if let Some(cols) = self.tables.get_mut(&table.to_ascii_lowercase()) {
            cols.remove(&col.to_ascii_lowercase());
        }
    }

    pub(crate) fn rename_column(&mut self, table: &str, old: &str, new: &str) {
        if let Some(cols) = self.tables.get_mut(&table.to_ascii_lowercase())
            && cols.remove(&old.to_ascii_lowercase())
        {
            cols.insert(new.to_ascii_lowercase());
        }
    }

    pub(crate) fn readonly_columns(&self, table: &str) -> Vec<String> {
        self.tables
            .get(&table.to_ascii_lowercase())
            .map(|cols| cols.iter().cloned().collect())
            .unwrap_or_default()
    }
}

pub(crate) fn normalize_newlines(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

pub(crate) fn sort_diagnostics(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by(|a, b| {
        (
            a.path.as_deref().unwrap_or(""),
            a.line.unwrap_or(usize::MAX),
            a.column.unwrap_or(usize::MAX),
            a.severity,
            a.rule.as_str(),
            a.message.as_str(),
        )
            .cmp(&(
                b.path.as_deref().unwrap_or(""),
                b.line.unwrap_or(usize::MAX),
                b.column.unwrap_or(usize::MAX),
                b.severity,
                b.rule.as_str(),
                b.message.as_str(),
            ))
    });
}

fn load_schema(options: &LintOptions) -> Result<SchemaContext> {
    let Some(path) = &options.schema else {
        return Ok(SchemaContext::default());
    };
    if !path.exists() {
        return Err(Error::new(format!(
            "schema path not found: {}",
            path.display()
        )));
    }
    let mut ctx = SchemaContext::default();
    if path.is_dir() {
        let mut files = Vec::new();
        collect_sql_files_recursive(path, &mut files)?;
        for file in files {
            let content = normalize_newlines(&fs::read_to_string(&file)?);
            load_schema_sql(&content, &mut ctx);
        }
        return Ok(ctx);
    }
    let content = fs::read_to_string(path)?;
    let is_yaml = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"));
    if is_yaml {
        load_schema_yaml(&content, &mut ctx)?;
    } else {
        load_schema_sql(&normalize_newlines(&content), &mut ctx);
    }
    Ok(ctx)
}

fn load_schema_sql(sql: &str, ctx: &mut SchemaContext) {
    let target = match lexer::split_migration_sections(sql) {
        Ok(Some(sections)) => sections.up,
        Ok(None) => sql,
        Err(_) => return,
    };
    let Ok(lexed) = lexer::tokenize_from_detailed(target, 1) else {
        return;
    };
    let Ok(doc) = parser::Parser::new(lexed.tokens, lexed.eof_trivia).parse_document_detailed()
    else {
        return;
    };
    for node in &doc.statements {
        rules::update_schema_context(&node.stmt, ctx);
    }
}

fn load_schema_yaml(yaml: &str, ctx: &mut SchemaContext) -> Result<()> {
    let doc: serde_json::Value = serde_saphyr::from_str(yaml)?;
    if doc.get("format").and_then(|v| v.as_str()) != Some("boxdb-schema") {
        return Err(Error::new(
            "expected a boxdb-schema YAML document (format: boxdb-schema)".into(),
        ));
    }
    let Some(tables) = doc.get("tables").and_then(|v| v.as_object()) else {
        return Ok(());
    };
    for (table_name, table_val) in tables {
        let mut readonly = BTreeSet::new();
        if let Some(columns) = table_val.get("columns").and_then(|v| v.as_object()) {
            for (col_key, col_val) in columns {
                if let Some(decl) = col_val.as_str()
                    && decl
                        .split_whitespace()
                        .last()
                        .is_some_and(|w| w.eq_ignore_ascii_case("READONLY"))
                {
                    let col_name = col_key.strip_suffix('?').unwrap_or(col_key);
                    readonly.insert(col_name.to_ascii_lowercase());
                }
            }
        }
        ctx.set_table_readonly(table_name, readonly);
    }
    Ok(())
}

fn collect_sql_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            if matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some(".git" | "node_modules" | "target")
            ) {
                continue;
            }
            collect_sql_files_recursive(&path, out)?;
        } else if path.is_file() && path.extension().is_some_and(|ext| ext == "sql") {
            out.push(path);
        }
    }
    Ok(())
}

fn is_migration_filename(name: &str) -> bool {
    let path = Path::new(name);
    if path.extension().is_none_or(|ext| ext != "sql") {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some((version, rest)) = stem.split_once('_') else {
        return false;
    };
    version.len() == 14 && version.bytes().all(|b| b.is_ascii_digit()) && !rest.is_empty()
}

fn has_migration_directive(sql: &str) -> bool {
    sql.lines()
        .any(|line| line.trim_start().starts_with("-- migrate:"))
}

fn is_migration_dir(dir: &Path, options: &LintOptions) -> Result<bool> {
    if options.check_down {
        return Ok(true);
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if !path.is_file() || path.extension().is_none_or(|ext| ext != "sql") {
            continue;
        }
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_migration_filename)
        {
            return Ok(true);
        }
        if let Ok(content) = fs::read_to_string(&path)
            && has_migration_directive(&content)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Lint a single SQL script or migration document without a file path.
pub fn lint_sql(sql: &str, options: &LintOptions) -> Result<LintReport> {
    let schema = load_schema(options)?;
    let mut diagnostics = lint_single_document(sql, None, options, &schema);
    sort_diagnostics(&mut diagnostics);
    Ok(LintReport::from_diagnostics(diagnostics, 1))
}

/// Lint a single SQL script or migration document attributed to `path`.
pub fn lint_sql_named(sql: &str, path: &str, options: &LintOptions) -> Result<LintReport> {
    let schema = load_schema(options)?;
    let mut diagnostics = lint_single_document(sql, Some(path), options, &schema);
    sort_diagnostics(&mut diagnostics);
    Ok(LintReport::from_diagnostics(diagnostics, 1))
}

/// Lint one or more SQL files or directories. Directories detected as migration
/// directories are validated as ordered migration chains in `Database::memory()`.
pub fn lint_paths(paths: &[PathBuf], options: &LintOptions) -> Result<LintReport> {
    let schema = load_schema(options)?;
    let mut report = LintReport::from_diagnostics(Vec::new(), 0);
    for path in paths {
        if !path.exists() {
            return Err(Error::new(format!("path not found: {}", path.display())));
        }
        if path.is_file() {
            let content = fs::read_to_string(path)?;
            let label = path.display().to_string();
            let mut diagnostics = lint_single_document(&content, Some(&label), options, &schema);
            sort_diagnostics(&mut diagnostics);
            report.extend(LintReport::from_diagnostics(diagnostics, 1));
        } else if path.is_dir() {
            lint_dir(path, options, &schema, &mut report)?;
        }
    }
    Ok(report)
}

fn lint_dir(
    dir: &Path,
    options: &LintOptions,
    schema: &SchemaContext,
    report: &mut LintReport,
) -> Result<()> {
    if is_migration_dir(dir, options)? {
        report.extend(migrations::lint_directory(dir, options, schema)?);
        return Ok(());
    }
    let mut entries = fs::read_dir(dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            if matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some(".git" | "node_modules" | "target")
            ) {
                continue;
            }
            lint_dir(&path, options, schema, report)?;
        } else if path.is_file() && path.extension().is_some_and(|ext| ext == "sql") {
            let content = fs::read_to_string(&path)?;
            let label = path.display().to_string();
            let mut diagnostics = lint_single_document(&content, Some(&label), options, schema);
            sort_diagnostics(&mut diagnostics);
            report.extend(LintReport::from_diagnostics(diagnostics, 1));
        }
    }
    Ok(())
}

/// Lint a directory of BoxDB SQL migrations (`VERSION_NAME.sql`), including section checks,
/// forbidden statement checks, static rules, and `Database::memory()` execution.
pub fn lint_migrations(dir: impl AsRef<Path>, options: &LintOptions) -> Result<LintReport> {
    let schema = load_schema(options)?;
    migrations::lint_directory(dir.as_ref(), options, &schema)
}

/// Lint in-memory migration files with the same rules as [`lint_migrations`].
pub fn lint_migration_files(files: &[MigrationFile], options: &LintOptions) -> Result<LintReport> {
    let schema = load_schema(options)?;
    Ok(migrations::lint_files(files, None, options, &schema))
}

fn lint_single_document(
    sql: &str,
    path: Option<&str>,
    options: &LintOptions,
    base_schema: &SchemaContext,
) -> Vec<Diagnostic> {
    let normalized = normalize_newlines(sql);
    let mut diagnostics = Vec::new();
    match lexer::split_migration_sections(&normalized) {
        Ok(Some(sections)) => {
            let mut up_schema = base_schema.clone();
            if let Some(true) = lint_section(
                sections.up,
                sections.up_start_line,
                path,
                options,
                &mut up_schema,
                true,
                &mut diagnostics,
            ) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    rule: "migration-empty-up".into(),
                    message: "empty migrate:up section".into(),
                    path: path.map(str::to_owned),
                    line: Some(sections.up_directive_line),
                    column: Some(1),
                    suggestion: None,
                });
            }
            let mut down_schema = up_schema;
            lint_section(
                sections.down,
                sections.down_start_line,
                path,
                options,
                &mut down_schema,
                true,
                &mut diagnostics,
            );
        }
        Err(err) => {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: "migration-sections".into(),
                message: err.message,
                path: path.map(str::to_owned),
                line: (err.loc.line > 0).then_some(err.loc.line),
                column: (err.loc.col > 0).then_some(err.loc.col),
                suggestion: None,
            });
        }
        Ok(None) => {
            let mut schema = base_schema.clone();
            lint_section(
                &normalized,
                1,
                path,
                options,
                &mut schema,
                false,
                &mut diagnostics,
            );
        }
    }
    diagnostics
}

pub(crate) fn lint_section(
    src: &str,
    start_line: usize,
    path: Option<&str>,
    options: &LintOptions,
    schema: &mut SchemaContext,
    check_migration_forbidden: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<bool> {
    let lexed = match lexer::tokenize_from_detailed(src, start_line) {
        Ok(lexed) => lexed,
        Err(err) => {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: "syntax-error".into(),
                message: err.message,
                path: path.map(str::to_owned),
                line: (err.loc.line > 0).then_some(err.loc.line),
                column: (err.loc.col > 0).then_some(err.loc.col),
                suggestion: None,
            });
            return None;
        }
    };
    let doc = match parser::Parser::new(lexed.tokens, lexed.eof_trivia).parse_document_detailed() {
        Ok(doc) => doc,
        Err(err) => {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                rule: "syntax-error".into(),
                message: err.message,
                path: path.map(str::to_owned),
                line: (err.loc.line > 0).then_some(err.loc.line),
                column: (err.loc.col > 0).then_some(err.loc.col),
                suggestion: None,
            });
            return None;
        }
    };
    let is_empty = doc.statements.is_empty();
    if check_migration_forbidden {
        migrations::check_forbidden_statements(&doc, path, diagnostics);
    }
    rules::check_document(&doc, path, options, schema, diagnostics);
    Some(is_empty)
}
