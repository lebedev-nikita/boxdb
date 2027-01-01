//! Static AST lint rules for BoxDB idioms, pitfalls, and contracts.
use super::{Diagnostic, LintOptions, SchemaContext, Severity};
use crate::Format;
use crate::sql::{ast::*, lexer::Loc};
use std::collections::{BTreeMap, BTreeSet};

const MAX_TYPE_NESTING: usize = 32;
const DISALLOWED_JSON_FUNCTIONS: &[&str] = &[
    "json_extract",
    "json_set",
    "json_remove",
    "json_replace",
    "json_insert",
    "json_patch",
    "json_each",
    "json_tree",
    "json_type",
    "json_valid",
    "json_array_length",
    "json_error_position",
    "json_pretty",
];

pub(crate) fn update_schema_context(stmt: &Statement, schema: &mut SchemaContext) {
    match stmt {
        Statement::CreateTable(ct) => {
            if !is_main_table(ct.temp_kw, ct.name.schema_unquoted().as_deref()) {
                return;
            }
            let table = ct.name.last_unquoted();
            let mut readonly = BTreeSet::new();
            if let CreateTableBody::Columns { items, .. } = &ct.body {
                for item in items {
                    if let TableItem::Column(col) = item
                        && col
                            .constraints
                            .iter()
                            .any(|c| matches!(c.kind, ColumnConstraintKind::Readonly))
                    {
                        readonly.insert(col.name.unquoted().to_ascii_lowercase());
                    }
                }
            }
            schema.set_table_readonly(&table, readonly);
        }
        Statement::AlterTable(at) => {
            if !is_main_table(None, at.name.schema_unquoted().as_deref()) {
                return;
            }
            let table = at.name.last_unquoted();
            match &at.action {
                AlterAction::RenameTo(new) => {
                    schema.rename_table(&table, &new.unquoted());
                }
                AlterAction::RenameColumn { old, new, .. } => {
                    schema.rename_column(&table, &old.unquoted(), &new.unquoted());
                }
                AlterAction::AddColumn { column, .. } => {
                    if column
                        .constraints
                        .iter()
                        .any(|c| matches!(c.kind, ColumnConstraintKind::Readonly))
                    {
                        schema.add_readonly_column(&table, &column.name.unquoted());
                    }
                }
                AlterAction::DropColumn { column, .. } => {
                    schema.drop_column(&table, &column.unquoted());
                }
            }
        }
        Statement::Drop(drop_stmt)
            if drop_stmt.object == "TABLE"
                && is_main_table(None, drop_stmt.name.schema_unquoted().as_deref()) =>
        {
            schema.drop_table(&drop_stmt.name.last_unquoted());
        }
        _ => {}
    }
}

struct Emitter<'a> {
    path: Option<&'a str>,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Emitter<'a> {
    fn error(
        &mut self,
        rule: &str,
        loc: Loc,
        message: impl Into<String>,
        suggestion: Option<String>,
    ) {
        self.push(Severity::Error, rule, loc, message, suggestion);
    }

    fn warning(
        &mut self,
        rule: &str,
        loc: Loc,
        message: impl Into<String>,
        suggestion: Option<String>,
    ) {
        self.push(Severity::Warning, rule, loc, message, suggestion);
    }

    fn push(
        &mut self,
        severity: Severity,
        rule: &str,
        loc: Loc,
        message: impl Into<String>,
        suggestion: Option<String>,
    ) {
        self.diagnostics.push(Diagnostic {
            severity,
            rule: rule.to_owned(),
            message: message.into(),
            path: self.path.map(str::to_owned),
            line: (loc.line > 0).then_some(loc.line),
            column: (loc.col > 0).then_some(loc.col),
            suggestion,
        });
    }
}

pub(crate) fn check_document(
    doc: &Document,
    path: Option<&str>,
    options: &LintOptions,
    schema: &mut SchemaContext,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut emit = Emitter { path, diagnostics };
    for node in &doc.statements {
        check_statement(&node.stmt, node.loc, options, schema, &mut emit);
        update_schema_context(&node.stmt, schema);
    }
}

fn check_statement(
    stmt: &Statement,
    loc: Loc,
    options: &LintOptions,
    schema: &SchemaContext,
    emit: &mut Emitter<'_>,
) {
    match stmt {
        Statement::CreateTable(ct) => {
            check_reserved_name(ct.name.parts.last(), "table", emit);
            check_create_table(ct, options, emit);
            if let CreateTableBody::As(query) = &ct.body {
                walk_query(query, emit);
            }
        }
        Statement::CreateVirtualTable(cvt) => {
            check_reserved_name(cvt.name.parts.last(), "virtual table", emit);
            if options.format == Format::Readable {
                emit.error(
                    "readable-incompatible",
                    loc,
                    "virtual tables require binary storage; readable storage does not support them",
                    Some("Use --format binary for virtual tables".to_owned()),
                );
            }
        }
        Statement::AlterTable(at) => {
            check_reserved_name(at.name.parts.last(), "table", emit);
            let is_main = is_main_table(None, at.name.schema_unquoted().as_deref());
            match &at.action {
                AlterAction::RenameTo(new) => {
                    check_reserved_name(Some(new), "table", emit);
                }
                AlterAction::RenameColumn { new, .. } => {
                    check_column_name(new, options, emit);
                }
                AlterAction::AddColumn { column, .. } => {
                    check_column_contract(column, is_main, options, &BTreeSet::new(), emit);
                    check_column_idioms(column, is_main, emit);
                    walk_column_exprs(column, emit);
                }
                AlterAction::DropColumn { .. } => {}
            }
        }
        Statement::CreateIndex(ci) => {
            check_reserved_name(ci.name.parts.last(), "index", emit);
            for col in &ci.columns {
                walk_expr(&col.expr, emit);
            }
            if let Some(expr) = &ci.where_clause {
                walk_expr(expr, emit);
            }
        }
        Statement::CreateView(cv) => {
            check_reserved_name(cv.name.parts.last(), "view", emit);
            walk_query(&cv.query, emit);
        }
        Statement::CreateTrigger(ct) => {
            check_reserved_name(ct.name.parts.last(), "trigger", emit);
            if let Some(expr) = &ct.when {
                walk_expr(expr, emit);
            }
            for body_node in &ct.body {
                check_statement(&body_node.stmt, body_node.loc, options, schema, emit);
            }
        }
        Statement::Drop(drop_stmt) => {
            check_reserved_name(
                drop_stmt.name.parts.last(),
                &drop_stmt.object.to_ascii_lowercase(),
                emit,
            );
        }
        Statement::Query(query) => walk_query(query, emit),
        Statement::Insert(ins) => {
            check_reserved_name(ins.target.parts.last(), "table", emit);
            check_readonly_replace(ins, loc, schema, emit);
            if let Some(with) = &ins.with {
                walk_with(with, emit);
            }
            match &ins.source {
                InsertSource::Values(rows) => {
                    for row in rows {
                        for expr in &row.values {
                            walk_expr(expr, emit);
                        }
                    }
                }
                InsertSource::Query(query) => walk_query(query, emit),
                InsertSource::DefaultValues => {}
            }
            for oc in &ins.on_conflicts {
                if let Some(cols) = &oc.target_columns {
                    for col in cols {
                        walk_expr(&col.expr, emit);
                    }
                }
                if let Some(w) = &oc.target_where {
                    walk_expr(w, emit);
                }
                if let ConflictAction::DoUpdate {
                    assignments,
                    where_clause,
                } = &oc.action
                {
                    for assign in assignments {
                        walk_expr(&assign.value, emit);
                    }
                    if let Some(w) = where_clause {
                        walk_expr(w, emit);
                    }
                }
            }
            walk_select_items(&ins.returning, emit);
        }
        Statement::Update(upd) => {
            if let TableFactor::Table { name, .. } = &upd.target {
                check_reserved_name(name.parts.last(), "table", emit);
            }
            if let Some(with) = &upd.with {
                walk_with(with, emit);
            }
            walk_table_factor(&upd.target, emit);
            for assign in &upd.assignments {
                walk_expr(&assign.value, emit);
            }
            if let Some(from) = &upd.from {
                walk_from(from, emit);
            }
            if let Some(w) = &upd.where_clause {
                walk_expr(w, emit);
            }
            walk_select_items(&upd.returning, emit);
            for col in &upd.order_by {
                walk_expr(&col.expr, emit);
            }
            if let Some(limit) = &upd.limit {
                walk_limit(limit, emit);
            }
        }
        Statement::Delete(del) => {
            if let TableFactor::Table { name, .. } = &del.target {
                check_reserved_name(name.parts.last(), "table", emit);
            }
            if let Some(with) = &del.with {
                walk_with(with, emit);
            }
            walk_table_factor(&del.target, emit);
            if let Some(w) = &del.where_clause {
                walk_expr(w, emit);
            }
            walk_select_items(&del.returning, emit);
            for col in &del.order_by {
                walk_expr(&col.expr, emit);
            }
            if let Some(limit) = &del.limit {
                walk_limit(limit, emit);
            }
        }
        Statement::Vacuum {
            into: Some(expr), ..
        } => walk_expr(expr, emit),
        Statement::Attach { expr, .. } => walk_expr(expr, emit),
        Statement::Explain { stmt, .. } => check_statement(stmt, loc, options, schema, emit),
        _ => {}
    }
}

fn check_create_table(ct: &CreateTable, options: &LintOptions, emit: &mut Emitter<'_>) {
    let CreateTableBody::Columns { items, .. } = &ct.body else {
        return;
    };
    let is_main = is_main_table(ct.temp_kw, ct.name.schema_unquoted().as_deref());
    let mut cols: BTreeMap<String, &ColumnDef> = BTreeMap::new();
    let mut readonly_cols: BTreeSet<String> = BTreeSet::new();
    for item in items {
        if let TableItem::Column(col) = item {
            let key = col.name.unquoted().to_ascii_lowercase();
            if col
                .constraints
                .iter()
                .any(|c| matches!(c.kind, ColumnConstraintKind::Readonly))
            {
                readonly_cols.insert(key.clone());
            }
            cols.insert(key, col);
        }
    }
    let mut fk_readonly_conflicts: BTreeSet<String> = BTreeSet::new();
    for item in items {
        if let TableItem::Constraint(tc) = item
            && let TableConstraintKind::ForeignKey {
                columns,
                references,
            } = &tc.kind
            && has_disallowed_readonly_fk_action(references)
        {
            for fk_col in columns {
                let key = fk_col.unquoted().to_ascii_lowercase();
                if readonly_cols.contains(&key) {
                    fk_readonly_conflicts.insert(key);
                    emit.error(
                        "invalid-column-constraint",
                        tc.loc,
                        format!(
                            "READONLY column '{}' cannot use ON UPDATE CASCADE/SET NULL/SET DEFAULT",
                            fk_col.unquoted()
                        ),
                        None,
                    );
                }
            }
        }
    }
    for item in items {
        match item {
            TableItem::Column(col) => {
                check_column_contract(col, is_main, options, &fk_readonly_conflicts, emit);
                check_column_idioms(col, is_main, emit);
                walk_column_exprs(col, emit);
            }
            TableItem::Constraint(tc) => {
                if let TableConstraintKind::Check(expr) = &tc.kind {
                    check_table_check_idioms(expr, tc.loc, &cols, is_main, emit);
                    walk_expr(expr, emit);
                }
            }
        }
    }
}

fn check_reserved_name(name: Option<&Name>, kind: &str, emit: &mut Emitter<'_>) {
    let Some(name) = name else {
        return;
    };
    let unquoted = name.unquoted();
    if unquoted.to_ascii_lowercase().starts_with("__boxdb_") {
        emit.error(
            "reserved-name",
            name.loc,
            format!("{kind} name '{unquoted}' uses reserved '__boxdb_' prefix"),
            None,
        );
    }
}

fn check_column_name(name: &Name, options: &LintOptions, emit: &mut Emitter<'_>) {
    let unquoted = name.unquoted();
    if unquoted.ends_with('?') {
        emit.error(
            "invalid-column-name",
            name.loc,
            format!("column name '{unquoted}' cannot end with '?'"),
            None,
        );
    }
    check_reserved_name(Some(name), "column", emit);
    if options.format == Format::Readable && unquoted.chars().count() > 1000 {
        emit.error(
            "readable-incompatible",
            name.loc,
            format!("column name '{unquoted}' exceeds 1000 characters allowed in readable storage"),
            None,
        );
    }
}

fn check_column_contract(
    col: &ColumnDef,
    is_main: bool,
    options: &LintOptions,
    _fk_readonly_conflicts: &BTreeSet<String>,
    emit: &mut Emitter<'_>,
) {
    let col_name = col.name.unquoted();
    check_column_name(&col.name, options, emit);

    let Some(ty) = &col.data_type else {
        emit.error(
            "missing-column-type",
            col.name.loc,
            format!("column '{col_name}' requires an explicit type (use ANY for dynamic values)"),
            None,
        );
        return;
    };

    let type_ok = validate_type_spec(ty, 0, false, emit);
    let is_array = ty.array_element.is_some() || ty.array_suffix_count > 0;
    let base = normalized_base_type(ty);

    let readonly_loc = col
        .constraints
        .iter()
        .find(|c| matches!(c.kind, ColumnConstraintKind::Readonly))
        .map(|c| c.loc);

    if !is_main {
        if let Some(loc) = readonly_loc {
            emit.error(
                "invalid-column-constraint",
                loc,
                format!("READONLY column '{col_name}' requires a main-database table"),
                None,
            );
        }
        if type_ok && (is_array || is_non_native_logical_type(&base)) {
            emit.error(
                "invalid-column-constraint",
                ty.loc,
                format!(
                    "extended logical type for column '{col_name}' requires a main-database table"
                ),
                None,
            );
        }
    }

    if let Some(ro_loc) = readonly_loc {
        if col
            .constraints
            .iter()
            .any(|c| matches!(c.kind, ColumnConstraintKind::Generated { .. }))
        {
            emit.error(
                "invalid-column-constraint",
                ro_loc,
                format!("generated column '{col_name}' cannot be READONLY"),
                None,
            );
        }
        for c in &col.constraints {
            if let ColumnConstraintKind::References(fk) = &c.kind
                && has_disallowed_readonly_fk_action(fk)
            {
                emit.error(
                    "invalid-column-constraint",
                    c.loc,
                    format!(
                        "READONLY column '{col_name}' cannot use ON UPDATE CASCADE/SET NULL/SET DEFAULT"
                    ),
                    None,
                );
            }
        }
    }

    if type_ok && !is_array && base == "ENUM" {
        for c in &col.constraints {
            if let ColumnConstraintKind::Collate(name) = &c.kind
                && !name.eq_ident("BINARY")
            {
                emit.error(
                    "invalid-column-constraint",
                    c.loc,
                    format!(
                        "ENUM column '{col_name}' requires BINARY collation, got '{}'",
                        name.unquoted()
                    ),
                    Some("COLLATE BINARY".to_owned()),
                );
            }
        }
    }
}

fn has_disallowed_readonly_fk_action(fk: &ForeignKeyClause) -> bool {
    fk.actions.iter().any(|action| {
        matches!(
            action,
            FkAction::OnUpdate("CASCADE" | "SET NULL" | "SET DEFAULT")
        )
    })
}

fn is_non_native_logical_type(base: &str) -> bool {
    matches!(
        base,
        "INT8" | "INT16" | "INT32" | "BOOLEAN" | "BOOL" | "VARCHAR" | "ENUM" | "BYTEA" | "JSON"
    )
}

fn validate_type_spec(ty: &TypeSpec, depth: usize, in_array: bool, emit: &mut Emitter<'_>) -> bool {
    if depth + ty.array_suffix_count > MAX_TYPE_NESTING {
        emit.error(
            "invalid-type-params",
            ty.loc,
            "type nesting exceeds maximum depth of 32",
            None,
        );
        return false;
    }
    if let Some(elem) = &ty.array_element {
        return validate_type_spec(elem, depth + 1, true, emit);
    }
    let elem_in_array = in_array || ty.array_suffix_count > 0;
    let base = normalized_base_type(ty);
    match base.as_str() {
        "ANY" | "SERIAL" => {
            if elem_in_array {
                emit.error(
                    "invalid-type-params",
                    ty.loc,
                    format!("{base} is not supported inside typed arrays"),
                    None,
                );
                return false;
            }
            if ty.args.is_some() {
                emit.error(
                    "invalid-type-params",
                    ty.loc,
                    format!("{base} does not accept type parameters"),
                    None,
                );
                return false;
            }
            true
        }
        "INTEGER" | "INT64" | "INT8" | "INT16" | "INT32" | "UINT8" | "UINT16" | "UINT32"
        | "UINT64" | "REAL" | "DOUBLE" | "BOOLEAN" | "BOOL" | "TEXT" | "BLOB" | "BYTEA"
        | "UUID" | "JSON" | "INSTANT" | "DATE" | "TIME" | "DATETIME" | "INTERVAL" => {
            if ty.args.is_some() {
                emit.error(
                    "invalid-type-params",
                    ty.loc,
                    format!("{base} does not accept type parameters"),
                    None,
                );
                return false;
            }
            true
        }
        "DECIMAL" => validate_decimal_params(ty, emit),
        "VARCHAR" => validate_varchar_params(ty, emit),
        "ENUM" => validate_enum_params(ty, emit),
        other => {
            let suggestion = unsupported_type_suggestion(other);
            let msg = if let Some(s) = suggestion {
                format!("unsupported type '{other}'; use {s}")
            } else {
                format!("unsupported type '{other}'")
            };
            emit.error(
                "unsupported-type",
                ty.loc,
                msg,
                suggestion.map(str::to_owned),
            );
            false
        }
    }
}

fn unsupported_type_suggestion(base: &str) -> Option<&'static str> {
    match base {
        "INT" => Some("INTEGER"),
        "BIGINT" => Some("INT64"),
        "SMALLINT" => Some("INT16"),
        "TINYINT" => Some("INT8"),
        "MEDIUMINT" => Some("INT32"),
        "UNSIGNED BIG INT" => Some("UINT64"),
        "FLOAT" | "FLOAT4" | "FLOAT8" | "DOUBLE PRECISION" => Some("REAL"),
        "CHARACTER VARYING" | "NVARCHAR" | "NCHAR" | "CHAR" | "CHARACTER" | "VARYING CHARACTER"
        | "NATIVE CHARACTER" => Some("VARCHAR(n)"),
        "CLOB" => Some("TEXT"),
        "NUMERIC" => Some("DECIMAL(p, s)"),
        "JSONB" => Some("JSON"),
        "TIMESTAMP" => Some("INSTANT"),
        _ => None,
    }
}

fn validate_decimal_params(ty: &TypeSpec, emit: &mut Emitter<'_>) -> bool {
    let Some(args) = &ty.args else {
        return true;
    };
    if ty.trailing_comma || args.is_empty() || args.len() > 2 {
        emit.error(
            "invalid-type-params",
            ty.loc,
            "DECIMAL expects 1 or 2 parameters: DECIMAL(precision[, scale])",
            None,
        );
        return false;
    }
    let TypeArg::Expr { expr: p_expr, .. } = &args[0];
    let Some(p) = parse_u32_literal(p_expr) else {
        emit.error(
            "invalid-type-params",
            ty.loc,
            "DECIMAL precision must be an integer between 1 and 1000",
            None,
        );
        return false;
    };
    let s = if let Some(TypeArg::Expr { expr: s_expr, .. }) = args.get(1) {
        let Some(s) = parse_u32_literal(s_expr) else {
            emit.error(
                "invalid-type-params",
                ty.loc,
                "DECIMAL scale must be a non-negative integer <= precision",
                None,
            );
            return false;
        };
        s
    } else {
        0
    };
    if p == 0 || p > 1000 || s > p {
        emit.error(
            "invalid-type-params",
            ty.loc,
            format!("invalid DECIMAL({p}, {s}): require 1 <= precision <= 1000 and 0 <= scale <= precision"),
            None,
        );
        return false;
    }
    true
}

fn validate_varchar_params(ty: &TypeSpec, emit: &mut Emitter<'_>) -> bool {
    let Some(args) = &ty.args else {
        return true;
    };
    if ty.trailing_comma || args.len() != 1 {
        emit.error(
            "invalid-type-params",
            ty.loc,
            "VARCHAR expects exactly one positive integer length",
            None,
        );
        return false;
    }
    let TypeArg::Expr { expr, .. } = &args[0];
    match parse_u32_literal(expr) {
        Some(n) if n > 0 => true,
        _ => {
            emit.error(
                "invalid-type-params",
                ty.loc,
                "VARCHAR length must be a positive integer",
                None,
            );
            false
        }
    }
}

fn validate_enum_params(ty: &TypeSpec, emit: &mut Emitter<'_>) -> bool {
    let Some(args) = &ty.args else {
        emit.error(
            "invalid-type-params",
            ty.loc,
            "ENUM requires a nonempty list of unique string literals",
            None,
        );
        return false;
    };
    if ty.trailing_comma || args.is_empty() {
        emit.error(
            "invalid-type-params",
            ty.loc,
            "ENUM requires a nonempty list of unique string literals",
            None,
        );
        return false;
    }
    let mut seen = BTreeSet::new();
    for arg in args {
        let TypeArg::Expr { expr, .. } = arg;
        let Expr::Literal {
            text,
            kind: LiteralKind::String,
            ..
        } = expr
        else {
            emit.error(
                "invalid-type-params",
                ty.loc,
                "ENUM labels must be single-quoted string literals",
                None,
            );
            return false;
        };
        let Some(label) = unquote_string_literal(text) else {
            emit.error(
                "invalid-type-params",
                ty.loc,
                "ENUM labels must be single-quoted string literals",
                None,
            );
            return false;
        };
        if !seen.insert(label.clone()) {
            emit.error(
                "invalid-type-params",
                ty.loc,
                format!("duplicate ENUM label '{label}'"),
                None,
            );
            return false;
        }
    }
    true
}

fn check_readonly_replace(
    ins: &InsertStmt,
    loc: Loc,
    schema: &SchemaContext,
    emit: &mut Emitter<'_>,
) {
    if !matches!(ins.verb, "INSERT OR REPLACE" | "REPLACE") {
        return;
    }
    if !is_main_table(None, ins.target.schema_unquoted().as_deref()) {
        return;
    }
    let table = ins.target.last_unquoted();
    let cols = schema.readonly_columns(&table);
    if cols.is_empty() {
        return;
    }
    emit.warning(
        "readonly-replace",
        loc,
        format!(
            "{} on table '{table}' deletes and reinserts rows, bypassing READONLY column(s): {}",
            ins.verb,
            cols.join(", ")
        ),
        Some("Use INSERT ... ON CONFLICT ... DO UPDATE to preserve READONLY columns".to_owned()),
    );
}

fn walk_column_exprs(col: &ColumnDef, emit: &mut Emitter<'_>) {
    for c in &col.constraints {
        match &c.kind {
            ColumnConstraintKind::Check(expr)
            | ColumnConstraintKind::Default(expr)
            | ColumnConstraintKind::Generated { expr, .. } => walk_expr(expr, emit),
            _ => {}
        }
    }
}

fn walk_with(with: &WithClause, emit: &mut Emitter<'_>) {
    for cte in &with.ctes {
        walk_query(&cte.query, emit);
    }
}

fn walk_query(query: &Query, emit: &mut Emitter<'_>) {
    if let Some(with) = &query.with {
        walk_with(with, emit);
    }
    walk_select_core(&query.body, emit);
    for (_, core) in &query.compounds {
        walk_select_core(core, emit);
    }
    for col in &query.order_by {
        walk_expr(&col.expr, emit);
    }
    if let Some(limit) = &query.limit {
        walk_limit(limit, emit);
    }
}

fn walk_select_core(core: &SelectCore, emit: &mut Emitter<'_>) {
    match core {
        SelectCore::Select(sel) => {
            walk_select_items(&sel.projection, emit);
            if let Some(from) = &sel.from {
                walk_from(from, emit);
            }
            if let Some(w) = &sel.where_clause {
                walk_expr(w, emit);
            }
            for expr in &sel.group_by {
                walk_expr(expr, emit);
            }
            if let Some(h) = &sel.having {
                walk_expr(h, emit);
            }
            for (_, spec) in &sel.windows {
                walk_window_spec(spec, emit);
            }
        }
        SelectCore::Values(rows) => {
            for row in rows {
                for expr in &row.values {
                    walk_expr(expr, emit);
                }
            }
        }
    }
}

fn walk_select_items(items: &[SelectItem], emit: &mut Emitter<'_>) {
    for item in items {
        if let SelectItemKind::Expr { expr, .. } = &item.kind {
            walk_expr(expr, emit);
        }
    }
}

fn walk_from(from: &FromClause, emit: &mut Emitter<'_>) {
    walk_table_factor(&from.first, emit);
    for join in &from.joins {
        walk_table_factor(&join.factor, emit);
        if let Some(JoinConstraint::On(expr)) = &join.constraint {
            walk_expr(expr, emit);
        }
    }
}

fn walk_table_factor(factor: &TableFactor, emit: &mut Emitter<'_>) {
    match factor {
        TableFactor::Table { .. } => {}
        TableFactor::TableFunc { name, args, .. } => {
            check_json_function(name, false, emit);
            for arg in args {
                walk_expr(arg, emit);
            }
        }
        TableFactor::Subquery { query, .. } => walk_query(query, emit),
        TableFactor::Paren(inner) => walk_from(inner, emit),
    }
}

fn walk_limit(limit: &LimitClause, emit: &mut Emitter<'_>) {
    walk_expr(&limit.limit, emit);
    if let Some(OffsetKind::Offset(expr) | OffsetKind::Comma(expr)) = &limit.offset {
        walk_expr(expr, emit);
    }
}

fn walk_window_spec(spec: &WindowSpec, emit: &mut Emitter<'_>) {
    for expr in &spec.partition_by {
        walk_expr(expr, emit);
    }
    for col in &spec.order_by {
        walk_expr(&col.expr, emit);
    }
    if let Some(frame) = &spec.frame {
        for bound in std::iter::once(&frame.start).chain(frame.end.as_ref()) {
            if let FrameBound::Preceding(expr) | FrameBound::Following(expr) = bound {
                walk_expr(expr, emit);
            }
        }
    }
}

fn walk_expr(expr: &Expr, emit: &mut Emitter<'_>) {
    match expr {
        Expr::Literal { .. } | Expr::Param { .. } | Expr::Ident(_) => {}
        Expr::Unary { expr, .. }
        | Expr::NullCheck { expr, .. }
        | Expr::Collate { expr, .. }
        | Expr::Paren(expr) => walk_expr(expr, emit),
        Expr::Binary {
            left,
            op,
            op_loc,
            right,
        } => {
            if op == "->" || op == "->>" {
                emit.error(
                    "unsupported-json",
                    *op_loc,
                    format!(
                        "JSON operator '{op}' is unavailable in BoxDB; parse JSON documents in application code"
                    ),
                    None,
                );
            }
            walk_expr(left, emit);
            walk_expr(right, emit);
        }
        Expr::Between {
            expr, low, high, ..
        } => {
            walk_expr(expr, emit);
            walk_expr(low, emit);
            walk_expr(high, emit);
        }
        Expr::Like {
            expr,
            pattern,
            escape,
            ..
        } => {
            walk_expr(expr, emit);
            walk_expr(pattern, emit);
            if let Some(esc) = escape {
                walk_expr(esc, emit);
            }
        }
        Expr::In { expr, target, .. } => {
            walk_expr(expr, emit);
            match target {
                InTarget::List(items) => {
                    for item in items {
                        walk_expr(item, emit);
                    }
                }
                InTarget::Query(query) => walk_query(query, emit),
                InTarget::Table(_) => {}
            }
        }
        Expr::Is { expr, right, .. } => {
            walk_expr(expr, emit);
            walk_expr(right, emit);
        }
        Expr::Tuple(items) => {
            for item in items {
                walk_expr(item, emit);
            }
        }
        Expr::Subquery(query) | Expr::Exists { query, .. } => walk_query(query, emit),
        Expr::FunctionCall {
            name,
            args,
            order_by,
            filter,
            over,
            ..
        } => {
            check_json_function(name, over.is_some(), emit);
            for arg in args {
                walk_expr(arg, emit);
            }
            for col in order_by {
                walk_expr(&col.expr, emit);
            }
            if let Some(f) = filter {
                walk_expr(f, emit);
            }
            if let Some(WindowRef::Spec(spec)) = over {
                walk_window_spec(spec, emit);
            }
        }
        Expr::Cast {
            expr,
            data_type,
            loc,
        } => {
            check_unsupported_cast(data_type, emit);
            check_decimal_from_real_literal(expr, data_type, *loc, emit);
            walk_expr(expr, emit);
        }
        Expr::Case {
            operand,
            whens,
            else_expr,
        } => {
            if let Some(op) = operand {
                walk_expr(op, emit);
            }
            for (cond, val) in whens {
                walk_expr(cond, emit);
                walk_expr(val, emit);
            }
            if let Some(el) = else_expr {
                walk_expr(el, emit);
            }
        }
        Expr::Raise { message, .. } => {
            if let Some(msg) = message {
                walk_expr(msg, emit);
            }
        }
    }
}

fn check_decimal_from_real_literal(
    expr: &Expr,
    data_type: &TypeSpec,
    loc: Loc,
    emit: &mut Emitter<'_>,
) {
    if data_type.array_element.is_some()
        || data_type.array_suffix_count > 0
        || normalized_base_type(data_type) != "DECIMAL"
    {
        return;
    }
    let Some(signed) = extract_float_literal(expr) else {
        return;
    };
    let suggestion = format!("CAST('{signed}' AS DECIMAL)");
    emit.warning(
        "decimal-from-real-literal",
        loc,
        format!(
            "CAST({signed} AS DECIMAL) passes an approximate REAL literal; pass a string literal instead"
        ),
        Some(suggestion),
    );
}

fn extract_float_literal(expr: &Expr) -> Option<String> {
    match unwrap_parens(expr) {
        Expr::Unary { op: "+", expr, .. } => extract_float_literal(expr),
        Expr::Unary { op: "-", expr, .. } => extract_float_literal(expr).map(|s| format!("-{s}")),
        Expr::Literal {
            text,
            kind: LiteralKind::Number,
            ..
        } if !text.starts_with("0x")
            && !text.starts_with("0X")
            && text.contains(['.', 'e', 'E']) =>
        {
            Some(text.clone())
        }
        _ => None,
    }
}

fn check_json_function(name: &QualifiedName, has_over: bool, emit: &mut Emitter<'_>) {
    if name.parts.len() != 1 {
        return;
    }
    let lower = name.parts[0].unquoted().to_ascii_lowercase();
    if lower.starts_with("jsonb") || DISALLOWED_JSON_FUNCTIONS.contains(&lower.as_str()) {
        emit.error(
            "unsupported-json",
            name.loc(),
            format!(
                "JSON function '{lower}()' is unavailable in BoxDB; parse JSON documents in application code"
            ),
            None,
        );
    } else if has_over && matches!(lower.as_str(), "json_group_array" | "json_group_object") {
        emit.error(
            "unsupported-json",
            name.loc(),
            format!("window form of '{lower}()' is unavailable in BoxDB"),
            None,
        );
    }
}

fn check_unsupported_cast(data_type: &TypeSpec, emit: &mut Emitter<'_>) {
    let raw = if data_type.quoted {
        unquote_ident(&data_type.name)
    } else {
        data_type.name.clone()
    };
    let compact: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    if matches!(
        compact.as_str(),
        "ENUM" | "FLOAT" | "FLOAT4" | "FLOAT8" | "DOUBLEPRECISION" | "CHARACTERVARYING" | "JSONB"
    ) {
        emit.error(
            "unsupported-cast",
            data_type.loc,
            format!("CAST to '{raw}' is not supported in BoxDB"),
            None,
        );
    }
}

fn check_column_idioms(col: &ColumnDef, is_main: bool, emit: &mut Emitter<'_>) {
    let Some(ty) = &col.data_type else {
        return;
    };
    let col_name = col.name.unquoted();
    for constraint in &col.constraints {
        match &constraint.kind {
            ColumnConstraintKind::Default(expr) => {
                check_boolean_literal_default(&col_name, ty, expr, constraint.loc, emit);
            }
            ColumnConstraintKind::Check(expr) => {
                check_column_check_idioms(&col_name, col, ty, expr, constraint.loc, is_main, emit);
            }
            _ => {}
        }
    }
}

fn check_table_check_idioms(
    expr: &Expr,
    loc: Loc,
    cols: &BTreeMap<String, &ColumnDef>,
    is_main: bool,
    emit: &mut Emitter<'_>,
) {
    let inner = strip_nullable_check(expr, None);
    let Some(col_key) = infer_checked_column(inner) else {
        return;
    };
    let Some(col) = cols.get(&col_key.to_ascii_lowercase()) else {
        return;
    };
    let Some(ty) = &col.data_type else {
        return;
    };
    let col_name = col.name.unquoted();
    check_column_check_idioms(&col_name, col, ty, expr, loc, is_main, emit);
}

fn check_boolean_literal_default(
    col_name: &str,
    ty: &TypeSpec,
    expr: &Expr,
    loc: Loc,
    emit: &mut Emitter<'_>,
) {
    if !is_simple_type(ty, &["BOOLEAN", "BOOL"]) {
        return;
    }
    if let Expr::Literal {
        text,
        kind: LiteralKind::Number,
        ..
    } = unwrap_parens(expr)
    {
        let replacement = match text.as_str() {
            "0" => "DEFAULT FALSE",
            "1" => "DEFAULT TRUE",
            _ => return,
        };
        emit.warning(
            "prefer-boolean-literal",
            loc,
            format!("column '{col_name}' is BOOLEAN; use {replacement} instead of DEFAULT {text}"),
            Some(replacement.to_owned()),
        );
    }
}

fn check_column_check_idioms(
    col_name: &str,
    col: &ColumnDef,
    ty: &TypeSpec,
    expr: &Expr,
    loc: Loc,
    is_main: bool,
    emit: &mut Emitter<'_>,
) {
    let inner = strip_nullable_check(expr, Some(col_name));
    let is_pk = col
        .constraints
        .iter()
        .any(|c| matches!(c.kind, ColumnConstraintKind::PrimaryKey { .. }));
    let has_autoincrement = col.constraints.iter().any(|c| {
        matches!(
            c.kind,
            ColumnConstraintKind::PrimaryKey {
                autoincrement: true,
                ..
            }
        )
    });
    let has_non_binary_collate = col.constraints.iter().any(
        |c| matches!(&c.kind, ColumnConstraintKind::Collate(name) if !name.eq_ident("BINARY")),
    );

    if is_main
        && !has_non_binary_collate
        && is_text_or_varchar(ty)
        && let Some(labels) = match_enum_in_list(inner, col_name)
    {
        let suggestion = format!("ENUM({})", labels.join(", "));
        emit.warning(
            "prefer-enum",
            loc,
            format!("column '{col_name}' restricts text values with CHECK; consider {suggestion}"),
            Some(suggestion),
        );
        return;
    }

    if is_main
        && !is_pk
        && is_simple_type(ty, &["INTEGER", "INT64"])
        && match_boolean_in_list(inner, col_name)
    {
        emit.warning(
            "prefer-boolean",
            loc,
            format!("column '{col_name}' restricts integer values to 0/1; consider BOOLEAN"),
            Some("BOOLEAN".to_owned()),
        );
        return;
    }

    if is_main
        && is_simple_type(ty, &["TEXT"])
        && let Some(limit) = match_varchar_length(inner, col_name)
    {
        let suggestion = format!("VARCHAR({limit})");
        emit.warning(
            "prefer-varchar",
            loc,
            format!("column '{col_name}' limits text length with CHECK; consider {suggestion}"),
            Some(suggestion),
        );
        return;
    }

    if !has_autoincrement
        && is_simple_type(ty, &["INTEGER", "INT64"])
        && let Some((lo, hi)) = match_int_bounds(inner, col_name)
    {
        let suggestion = match (lo, hi) {
            (-128, 127) if is_main => Some("INT8"),
            (-32768, 32767) if is_main => Some("INT16"),
            (-2147483648, 2147483647) if is_main => Some("INT32"),
            (0, 255) => Some("UINT8"),
            (0, 65535) => Some("UINT16"),
            (0, 4294967295) => Some("UINT32"),
            _ => None,
        };
        if let Some(type_name) = suggestion {
            emit.warning(
                "prefer-sized-int",
                loc,
                format!(
                    "column '{col_name}' checks exact {type_name} bounds ({lo}..={hi}); consider {type_name}"
                ),
                Some(type_name.to_owned()),
            );
        }
    }
}

fn is_main_table(temp_kw: Option<&str>, schema: Option<&str>) -> bool {
    temp_kw.is_none() && schema.is_none_or(|s| s.eq_ignore_ascii_case("main"))
}

fn normalized_base_type(ty: &TypeSpec) -> String {
    let raw = if ty.quoted {
        unquote_ident(&ty.name)
    } else {
        ty.name.clone()
    };
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
}

fn is_simple_type(ty: &TypeSpec, names: &[&str]) -> bool {
    ty.array_element.is_none()
        && ty.array_suffix_count == 0
        && ty.args.is_none()
        && names.contains(&normalized_base_type(ty).as_str())
}

fn is_text_or_varchar(ty: &TypeSpec) -> bool {
    if ty.array_element.is_some() || ty.array_suffix_count > 0 {
        return false;
    }
    match normalized_base_type(ty).as_str() {
        "TEXT" => ty.args.is_none(),
        "VARCHAR" => !ty.trailing_comma && ty.args.as_deref().is_none_or(valid_varchar_args),
        _ => false,
    }
}

fn valid_varchar_args(args: &[TypeArg]) -> bool {
    if args.len() != 1 {
        return false;
    }
    let TypeArg::Expr { expr, .. } = &args[0];
    matches!(parse_u32_literal(expr), Some(n) if n > 0)
}

fn parse_u32_literal(expr: &Expr) -> Option<u32> {
    match expr {
        Expr::Literal {
            text,
            kind: LiteralKind::Number,
            ..
        } => {
            if text.starts_with("0x")
                || text.starts_with("0X")
                || text.contains(['.', 'e', 'E', '_'])
            {
                return None;
            }
            text.parse::<u32>().ok()
        }
        _ => None,
    }
}

fn eval_int_literal(expr: &Expr) -> Option<i128> {
    match unwrap_parens(expr) {
        Expr::Literal {
            text,
            kind: LiteralKind::Number,
            ..
        } => parse_int_token(text),
        Expr::Unary { op: "+", expr, .. } => eval_int_literal(expr),
        Expr::Unary { op: "-", expr, .. } => eval_int_literal(expr).and_then(|v| v.checked_neg()),
        _ => None,
    }
}

fn parse_int_token(text: &str) -> Option<i128> {
    let cleaned = text.replace('_', "");
    if let Some(hex) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        i128::from_str_radix(hex, 16).ok()
    } else if cleaned.contains(['.', 'e', 'E']) {
        None
    } else {
        cleaned.parse::<i128>().ok()
    }
}

fn unwrap_parens(mut expr: &Expr) -> &Expr {
    while let Expr::Paren(inner) = expr {
        expr = inner;
    }
    expr
}

fn unqualified_ident(expr: &Expr) -> Option<String> {
    match unwrap_parens(expr) {
        Expr::Ident(qname) if qname.parts.len() == 1 => Some(qname.parts[0].unquoted()),
        _ => None,
    }
}

fn match_col_expr(expr: &Expr, col: &str) -> bool {
    unqualified_ident(expr).is_some_and(|name| name.eq_ignore_ascii_case(col))
}

fn match_col_or_binary_collate(expr: &Expr, col: &str) -> bool {
    match unwrap_parens(expr) {
        Expr::Collate { expr, collation } => {
            collation.eq_ident("BINARY") && match_col_expr(expr, col)
        }
        other => match_col_expr(other, col),
    }
}

fn is_col_is_null(expr: &Expr, expected_col: Option<&str>) -> Option<String> {
    let col = match unwrap_parens(expr) {
        Expr::Is {
            expr,
            not: false,
            distinct_from: false,
            right,
        } if matches!(
            unwrap_parens(right),
            Expr::Literal {
                text,
                kind: LiteralKind::Keyword,
                ..
            } if text == "NULL"
        ) =>
        {
            unqualified_ident(expr)?
        }
        Expr::NullCheck { expr, op: "ISNULL" } => unqualified_ident(expr)?,
        _ => return None,
    };
    if expected_col.is_some_and(|exp| !exp.eq_ignore_ascii_case(&col)) {
        return None;
    }
    Some(col)
}

fn strip_nullable_check<'a>(expr: &'a Expr, expected_col: Option<&str>) -> &'a Expr {
    let unwrapped = unwrap_parens(expr);
    if let Expr::Binary {
        left, op, right, ..
    } = unwrapped
        && op == "OR"
    {
        if is_col_is_null(left, expected_col).is_some() {
            return unwrap_parens(right);
        }
        if is_col_is_null(right, expected_col).is_some() {
            return unwrap_parens(left);
        }
    }
    unwrapped
}

fn infer_checked_column(expr: &Expr) -> Option<String> {
    match unwrap_parens(expr) {
        Expr::In {
            expr, not: false, ..
        } => match unwrap_parens(expr) {
            Expr::Collate { expr, .. } => unqualified_ident(expr),
            other => unqualified_ident(other),
        },
        Expr::Between {
            expr, not: false, ..
        } => unqualified_ident(expr),
        Expr::Binary {
            left, op, right, ..
        } if matches!(op.as_str(), "<=" | ">=" | "<" | ">") => {
            match_length_call_any(left).or_else(|| match_length_call_any(right))
        }
        Expr::Binary {
            left, op, right, ..
        } if op == "AND" => infer_cmp_column(left).or_else(|| infer_cmp_column(right)),
        _ => None,
    }
}

fn infer_cmp_column(expr: &Expr) -> Option<String> {
    let Expr::Binary {
        left, op, right, ..
    } = unwrap_parens(expr)
    else {
        return None;
    };
    if !matches!(op.as_str(), "<=" | ">=" | "<" | ">") {
        return None;
    }
    unqualified_ident(left).or_else(|| unqualified_ident(right))
}

fn match_enum_in_list<'a>(expr: &'a Expr, col: &str) -> Option<Vec<&'a str>> {
    let Expr::In {
        expr: lhs,
        not: false,
        target: InTarget::List(items),
    } = unwrap_parens(expr)
    else {
        return None;
    };
    if !match_col_or_binary_collate(lhs, col) || items.is_empty() {
        return None;
    }
    let mut raw_labels = Vec::with_capacity(items.len());
    let mut unique = BTreeSet::new();
    for item in items {
        let Expr::Literal {
            text,
            kind: LiteralKind::String,
            ..
        } = unwrap_parens(item)
        else {
            return None;
        };
        let unquoted = unquote_string_literal(text)?;
        if !unique.insert(unquoted) {
            return None;
        }
        raw_labels.push(text.as_str());
    }
    Some(raw_labels)
}

fn match_boolean_in_list(expr: &Expr, col: &str) -> bool {
    let Expr::In {
        expr: lhs,
        not: false,
        target: InTarget::List(items),
    } = unwrap_parens(expr)
    else {
        return false;
    };
    if !match_col_expr(lhs, col) || items.len() != 2 {
        return false;
    }
    let (Some(a), Some(b)) = (eval_int_literal(&items[0]), eval_int_literal(&items[1])) else {
        return false;
    };
    (a == 0 && b == 1) || (a == 1 && b == 0)
}

fn match_length_call_any(expr: &Expr) -> Option<String> {
    let Expr::FunctionCall {
        name,
        distinct: false,
        star: false,
        args,
        order_by,
        filter: None,
        over: None,
    } = unwrap_parens(expr)
    else {
        return None;
    };
    if name.parts.len() != 1
        || !name.parts[0].eq_ident("length")
        || args.len() != 1
        || !order_by.is_empty()
    {
        return None;
    }
    unqualified_ident(&args[0])
}

fn match_varchar_length(expr: &Expr, col: &str) -> Option<u32> {
    let Expr::Binary {
        left, op, right, ..
    } = unwrap_parens(expr)
    else {
        return None;
    };
    let max_len = if match_length_call_any(left).is_some_and(|c| c.eq_ignore_ascii_case(col)) {
        let n = eval_int_literal(right)?;
        match op.as_str() {
            "<=" => n,
            "<" => n.checked_sub(1)?,
            _ => return None,
        }
    } else if match_length_call_any(right).is_some_and(|c| c.eq_ignore_ascii_case(col)) {
        let n = eval_int_literal(left)?;
        match op.as_str() {
            ">=" => n,
            ">" => n.checked_sub(1)?,
            _ => return None,
        }
    } else {
        return None;
    };
    if max_len < 1 {
        return None;
    }
    u32::try_from(max_len).ok()
}

fn match_int_bounds(expr: &Expr, col: &str) -> Option<(i128, i128)> {
    match unwrap_parens(expr) {
        Expr::Between {
            expr: lhs,
            not: false,
            low,
            high,
        } if match_col_expr(lhs, col) => Some((eval_int_literal(low)?, eval_int_literal(high)?)),
        Expr::Binary {
            left, op, right, ..
        } if op == "AND" => {
            let (mut lo, mut hi) = (None, None);
            for part in [left.as_ref(), right.as_ref()] {
                match match_single_bound(part, col)? {
                    Bound::Lower(n) => lo = Some(n),
                    Bound::Upper(n) => hi = Some(n),
                }
            }
            Some((lo?, hi?))
        }
        _ => None,
    }
}

enum Bound {
    Lower(i128),
    Upper(i128),
}

fn match_single_bound(expr: &Expr, col: &str) -> Option<Bound> {
    let Expr::Binary {
        left, op, right, ..
    } = unwrap_parens(expr)
    else {
        return None;
    };
    if match_col_expr(left, col) {
        let n = eval_int_literal(right)?;
        match op.as_str() {
            ">=" => Some(Bound::Lower(n)),
            ">" => Some(Bound::Lower(n.checked_add(1)?)),
            "<=" => Some(Bound::Upper(n)),
            "<" => Some(Bound::Upper(n.checked_sub(1)?)),
            _ => None,
        }
    } else if match_col_expr(right, col) {
        let n = eval_int_literal(left)?;
        match op.as_str() {
            "<=" => Some(Bound::Lower(n)),
            "<" => Some(Bound::Lower(n.checked_add(1)?)),
            ">=" => Some(Bound::Upper(n)),
            ">" => Some(Bound::Upper(n.checked_sub(1)?)),
            _ => None,
        }
    } else {
        None
    }
}
