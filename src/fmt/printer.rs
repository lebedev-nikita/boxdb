use super::doc::Doc;
use crate::sql::ast::*;
use crate::sql::lexer::{TokenKind, Trivia};

const BUILTIN_COLLATIONS: &[&str] = &["BINARY", "NOCASE", "RTRIM"];

pub fn print_leading_trivia(trivia: &[Trivia], allow_leading_blank: bool) -> (Doc, bool) {
    let mut parts = Vec::new();
    let mut had_blank = false;
    let mut wrote_any = false;
    for tr in trivia {
        match tr {
            Trivia::BlankLine => {
                if allow_leading_blank || wrote_any {
                    had_blank = true;
                }
            }
            Trivia::LineComment(text) | Trivia::BlockComment(text) => {
                if wrote_any {
                    parts.push(Doc::HardLine);
                    if had_blank {
                        parts.push(Doc::HardLine);
                    }
                } else if allow_leading_blank && had_blank {
                    parts.push(Doc::HardLine);
                }
                parts.push(Doc::text(text.clone()));
                had_blank = false;
                wrote_any = true;
            }
        }
    }
    if wrote_any {
        parts.push(Doc::HardLine);
        if had_blank {
            parts.push(Doc::HardLine);
        }
        (
            Doc::concat(parts),
            allow_leading_blank && matches!(trivia.first(), Some(Trivia::BlankLine)),
        )
    } else {
        (Doc::Empty, had_blank)
    }
}

pub fn print_eof_trivia(trivia: &[Trivia], after_content: bool) -> Doc {
    let mut parts = Vec::new();
    let mut pending_blank = false;
    let mut wrote_any = false;
    for tr in trivia {
        match tr {
            Trivia::BlankLine => {
                if after_content || wrote_any {
                    pending_blank = true;
                }
            }
            Trivia::LineComment(text) | Trivia::BlockComment(text) => {
                if after_content || wrote_any {
                    parts.push(Doc::HardLine);
                    if pending_blank {
                        parts.push(Doc::HardLine);
                    }
                }
                parts.push(Doc::text(text.clone()));
                pending_blank = false;
                wrote_any = true;
            }
        }
    }
    Doc::concat(parts)
}

fn print_trailing_suffix(trivia: &[Trivia]) -> Doc {
    let mut comments = Vec::new();
    let mut breaks = false;
    for tr in trivia {
        match tr {
            Trivia::LineComment(s) => {
                breaks = true;
                comments.push(s.as_str());
            }
            Trivia::BlockComment(s) => comments.push(s.as_str()),
            Trivia::BlankLine => {}
        }
    }
    if comments.is_empty() {
        Doc::Empty
    } else {
        Doc::line_suffix(Doc::text(format!(" {}", comments.join(" "))), breaks)
    }
}

pub fn print_document(doc: &Document) -> Doc {
    let mut parts = vec![print_stmt_list(&doc.statements)];
    let has_content = !doc.statements.is_empty();
    parts.push(print_eof_trivia(&doc.eof_trivia, has_content));
    Doc::concat(parts)
}

fn print_stmt_list(stmts: &[StmtNode]) -> Doc {
    let mut parts = Vec::new();
    for (i, node) in stmts.iter().enumerate() {
        let has_leading_comments = node.leading.iter().any(|t| !matches!(t, Trivia::BlankLine));
        let has_leading_blank = matches!(node.leading.first(), Some(Trivia::BlankLine));
        if i > 0 {
            parts.push(Doc::HardLine);
            if has_leading_blank
                || (!has_leading_comments
                    && (is_multiline(&node.stmt) || is_multiline(&stmts[i - 1].stmt)))
            {
                parts.push(Doc::HardLine);
            }
        }
        let (lead_doc, _) = print_leading_trivia(&node.leading, false);
        parts.push(lead_doc);
        parts.push(print_statement(&node.stmt));
        parts.push(Doc::text(";"));
        parts.push(print_trailing_suffix(&node.trailing));
    }
    Doc::concat(parts)
}

fn has_comments(trivia: &[Trivia]) -> bool {
    trivia.iter().any(|t| !matches!(t, Trivia::BlankLine))
}

fn is_multiline(stmt: &Statement) -> bool {
    match stmt {
        Statement::CreateTable(_) | Statement::CreateView(_) | Statement::CreateTrigger(_) => true,
        Statement::CreateIndex(idx) => idx.columns.len() > 2 || idx.where_clause.is_some(),
        Statement::Query(q) => !is_simple_query(q),
        Statement::Insert(ins) => {
            ins.with.is_some()
                || !matches!(&ins.source, InsertSource::Values(rows) if rows.len() == 1 && !has_comments(&rows[0].leading) && !has_comments(&rows[0].trailing))
                || !ins.on_conflicts.is_empty()
                || !ins.returning.is_empty()
                || has_comments(&ins.returning_leading)
        }
        Statement::Update(upd) => {
            upd.with.is_some()
                || upd.from.is_some()
                || !upd.returning.is_empty()
                || upd.assignments.len() > 1
                || upd
                    .assignments
                    .iter()
                    .any(|a| has_comments(&a.leading) || has_comments(&a.trailing))
                || has_comments(&upd.from_leading)
                || has_comments(&upd.where_leading)
                || has_comments(&upd.returning_leading)
                || has_comments(&upd.order_by_leading)
                || has_comments(&upd.limit_leading)
        }
        Statement::Delete(del) => {
            del.with.is_some()
                || !del.returning.is_empty()
                || has_comments(&del.where_leading)
                || has_comments(&del.returning_leading)
                || has_comments(&del.order_by_leading)
                || has_comments(&del.limit_leading)
        }
        Statement::Explain { stmt, .. } => is_multiline(stmt),
        _ => false,
    }
}

fn is_simple_query(q: &Query) -> bool {
    if q.with.is_some()
        || !q.compounds.is_empty()
        || has_comments(&q.order_by_leading)
        || has_comments(&q.limit_leading)
    {
        return false;
    }
    match &q.body {
        SelectCore::Select(sel) => {
            sel.group_by.is_empty()
                && sel.having.is_none()
                && sel.windows.is_empty()
                && !has_comments(&sel.from_leading)
                && !has_comments(&sel.where_leading)
                && !has_comments(&sel.group_by_leading)
                && !has_comments(&sel.having_leading)
                && !has_comments(&sel.window_leading)
                && sel.from.as_ref().is_none_or(|f| f.joins.is_empty())
                && sel.projection.iter().all(|p| !p.has_comments())
        }
        SelectCore::Values(rows) => {
            rows.len() <= 1
                && rows
                    .iter()
                    .all(|r| !has_comments(&r.leading) && !has_comments(&r.trailing))
        }
    }
}

fn print_statement(stmt: &Statement) -> Doc {
    match stmt {
        Statement::CreateTable(ct) => print_create_table(ct),
        Statement::CreateVirtualTable(vt) => print_create_virtual_table(vt),
        Statement::AlterTable(at) => print_alter_table(at),
        Statement::CreateIndex(idx) => print_create_index(idx),
        Statement::CreateView(v) => print_create_view(v),
        Statement::CreateTrigger(t) => print_create_trigger(t),
        Statement::Drop(d) => print_drop(d),
        Statement::Query(q) => print_query(q),
        Statement::Insert(ins) => print_insert(ins),
        Statement::Update(upd) => print_update(upd),
        Statement::Delete(del) => print_delete(del),
        Statement::Begin {
            mode,
            has_transaction,
        } => {
            let mut parts = vec![Doc::text("BEGIN")];
            if let Some(m) = mode {
                parts.push(Doc::text(" "));
                parts.push(Doc::text(*m));
            }
            if *has_transaction {
                parts.push(Doc::text(" TRANSACTION"));
            }
            Doc::concat(parts)
        }
        Statement::Commit {
            keyword,
            has_transaction,
        } => {
            let mut parts = vec![Doc::text(*keyword)];
            if *has_transaction {
                parts.push(Doc::text(" TRANSACTION"));
            }
            Doc::concat(parts)
        }
        Statement::Rollback {
            has_transaction,
            has_savepoint_kw,
            to,
        } => {
            let mut parts = vec![Doc::text("ROLLBACK")];
            if *has_transaction {
                parts.push(Doc::text(" TRANSACTION"));
            }
            if let Some(name) = to {
                parts.push(Doc::text(" TO"));
                if *has_savepoint_kw {
                    parts.push(Doc::text(" SAVEPOINT"));
                }
                parts.push(Doc::text(" "));
                parts.push(print_name(name));
            }
            Doc::concat(parts)
        }
        Statement::Savepoint(name) => Doc::concat([Doc::text("SAVEPOINT "), print_name(name)]),
        Statement::Release {
            has_savepoint_kw,
            name,
        } => Doc::concat([
            Doc::text(if *has_savepoint_kw {
                "RELEASE SAVEPOINT "
            } else {
                "RELEASE "
            }),
            print_name(name),
        ]),
        Statement::Pragma { name, value } => {
            let mut parts = vec![Doc::text("PRAGMA "), print_qualified_name(name)];
            match value {
                PragmaValue::None => {}
                PragmaValue::Eq(arg) => {
                    parts.push(Doc::text(" = "));
                    parts.push(print_pragma_arg(arg));
                }
                PragmaValue::Call(arg) => {
                    parts.push(Doc::text("("));
                    parts.push(print_pragma_arg(arg));
                    parts.push(Doc::text(")"));
                }
            }
            Doc::concat(parts)
        }
        Statement::Vacuum { schema, into } => {
            let mut parts = vec![Doc::text("VACUUM")];
            if let Some(s) = schema {
                parts.push(Doc::text(" "));
                parts.push(print_name(s));
            }
            if let Some(expr) = into {
                parts.push(Doc::text(" INTO "));
                parts.push(print_expr(expr));
            }
            Doc::concat(parts)
        }
        Statement::Attach {
            has_database_kw,
            expr,
            schema,
        } => Doc::concat([
            Doc::text(if *has_database_kw {
                "ATTACH DATABASE "
            } else {
                "ATTACH "
            }),
            print_expr(expr),
            Doc::text(" AS "),
            print_name(schema),
        ]),
        Statement::Detach {
            has_database_kw,
            schema,
        } => Doc::concat([
            Doc::text(if *has_database_kw {
                "DETACH DATABASE "
            } else {
                "DETACH "
            }),
            print_name(schema),
        ]),
        Statement::Analyze(target) => {
            if let Some(name) = target {
                Doc::concat([Doc::text("ANALYZE "), print_qualified_name(name)])
            } else {
                Doc::text("ANALYZE")
            }
        }
        Statement::Reindex(target) => {
            if let Some(name) = target {
                Doc::concat([Doc::text("REINDEX "), print_qualified_name(name)])
            } else {
                Doc::text("REINDEX")
            }
        }
        Statement::Explain { query_plan, stmt } => Doc::concat([
            Doc::text(if *query_plan {
                "EXPLAIN QUERY PLAN "
            } else {
                "EXPLAIN "
            }),
            print_statement(stmt),
        ]),
    }
}

fn print_pragma_arg(arg: &PragmaArg) -> Doc {
    match arg {
        PragmaArg::Keyword(kw) => Doc::text(*kw),
        PragmaArg::RawWord(w) => Doc::text(w.clone()),
        PragmaArg::Expr(e) => print_expr(e),
    }
}

fn print_name(name: &Name) -> Doc {
    if name.quoted {
        Doc::text(name.text.clone())
    } else if name.force_upper {
        Doc::text(name.text.to_ascii_uppercase())
    } else {
        Doc::text(name.text.to_ascii_lowercase())
    }
}

fn print_collation(name: &Name) -> Doc {
    if !name.quoted
        && BUILTIN_COLLATIONS
            .iter()
            .any(|c| name.text.eq_ignore_ascii_case(c))
    {
        Doc::text(name.text.to_ascii_uppercase())
    } else {
        print_name(name)
    }
}

fn print_qualified_name(qname: &QualifiedName) -> Doc {
    let mut parts = Vec::new();
    for (i, part) in qname.parts.iter().enumerate() {
        if i > 0 {
            parts.push(Doc::text("."));
        }
        parts.push(print_name(part));
    }
    Doc::concat(parts)
}

fn print_alias(alias: &Option<(bool, Name)>) -> Doc {
    match alias {
        None => Doc::Empty,
        Some((true, name)) => Doc::concat([Doc::text(" AS "), print_name(name)]),
        Some((false, name)) => Doc::concat([Doc::text(" "), print_name(name)]),
    }
}

fn print_create_table(ct: &CreateTable) -> Doc {
    let mut header = vec![Doc::text("CREATE")];
    if let Some(temp) = ct.temp_kw {
        header.push(Doc::text(" "));
        header.push(Doc::text(temp));
    }
    header.push(Doc::text(" TABLE "));
    if ct.if_not_exists {
        header.push(Doc::text("IF NOT EXISTS "));
    }
    header.push(print_qualified_name(&ct.name));

    match &ct.body {
        CreateTableBody::As(query) => {
            header.push(Doc::text(" AS"));
            header.push(Doc::HardLine);
            header.push(print_query(query));
            Doc::concat(header)
        }
        CreateTableBody::Columns {
            items,
            rparen_leading,
            options,
        } => {
            header.push(Doc::text(" ("));
            let mut body = Vec::new();
            for (i, item) in items.iter().enumerate() {
                body.push(Doc::HardLine);
                let (leading, trailing) = match item {
                    TableItem::Column(c) => (&c.leading, &c.trailing),
                    TableItem::Constraint(c) => (&c.leading, &c.trailing),
                };
                let (lead_doc, lead_blank) = print_leading_trivia(leading, i > 0);
                if i > 0 && lead_blank && matches!(lead_doc, Doc::Empty) {
                    body.push(Doc::HardLine);
                }
                body.push(lead_doc);
                match item {
                    TableItem::Column(col) => body.push(print_column_def(col)),
                    TableItem::Constraint(c) => body.push(print_table_constraint(c)),
                }
                if i + 1 < items.len() {
                    body.push(Doc::text(","));
                }
                body.push(print_trailing_suffix(trailing));
            }
            if !rparen_leading.is_empty() {
                let (lead_doc, lead_blank) =
                    print_leading_trivia(rparen_leading, !items.is_empty());
                if !matches!(lead_doc, Doc::Empty) {
                    body.push(Doc::HardLine);
                    if lead_blank {
                        body.push(Doc::HardLine);
                    }
                    body.push(print_eof_trivia(rparen_leading, false));
                }
            }
            let mut out = vec![Doc::concat(header)];
            if !items.is_empty()
                || rparen_leading
                    .iter()
                    .any(|t| !matches!(t, Trivia::BlankLine))
            {
                out.push(Doc::indent(Doc::concat(body)));
                out.push(Doc::HardLine);
            }
            out.push(Doc::text(")"));
            for (i, opt) in options.iter().enumerate() {
                out.push(Doc::text(if i == 0 { " " } else { ", " }));
                out.push(Doc::text(match opt {
                    TableOption::Strict => "STRICT",
                    TableOption::WithoutRowid => "WITHOUT ROWID",
                }));
            }
            Doc::concat(out)
        }
    }
}

fn print_create_virtual_table(vt: &CreateVirtualTable) -> Doc {
    let mut parts = vec![Doc::text("CREATE VIRTUAL TABLE ")];
    if vt.if_not_exists {
        parts.push(Doc::text("IF NOT EXISTS "));
    }
    parts.push(print_qualified_name(&vt.name));
    parts.push(Doc::text(" USING "));
    parts.push(print_name(&vt.module));
    if let Some(groups) = &vt.args {
        parts.push(Doc::text("("));
        for (gi, group) in groups.iter().enumerate() {
            if gi > 0 {
                parts.push(Doc::text(", "));
            }
            parts.push(print_virtual_arg_tokens(group));
        }
        parts.push(Doc::text(")"));
    }
    Doc::concat(parts)
}

fn print_virtual_arg_tokens(tokens: &[VirtualArgToken]) -> Doc {
    let mut out = String::new();
    for (i, tok) in tokens.iter().enumerate() {
        let text = match tok.kind {
            TokenKind::Word => tok.text.to_ascii_lowercase(),
            _ => tok.text.clone(),
        };
        if i > 0 {
            let prev = &tokens[i - 1];
            let eq_space = tok.kind == TokenKind::Eq || prev.kind == TokenKind::Eq;
            let tight = !eq_space
                && (tok.adjacent_prev
                    || matches!(
                        tok.kind,
                        TokenKind::RParen | TokenKind::Comma | TokenKind::Dot
                    )
                    || matches!(prev.kind, TokenKind::LParen | TokenKind::Dot));
            if !tight {
                out.push(' ');
            }
        }
        out.push_str(&text);
    }
    Doc::text(out)
}

fn print_alter_table(at: &AlterTable) -> Doc {
    let action = match &at.action {
        AlterAction::RenameTo(new) => Doc::concat([Doc::text("RENAME TO "), print_name(new)]),
        AlterAction::RenameColumn {
            has_column_kw,
            old,
            new,
        } => Doc::concat([
            Doc::text(if *has_column_kw {
                "RENAME COLUMN "
            } else {
                "RENAME "
            }),
            print_name(old),
            Doc::text(" TO "),
            print_name(new),
        ]),
        AlterAction::AddColumn {
            has_column_kw,
            column,
        } => Doc::concat([
            Doc::text(if *has_column_kw {
                "ADD COLUMN "
            } else {
                "ADD "
            }),
            print_column_def(column),
        ]),
        AlterAction::DropColumn {
            has_column_kw,
            column,
        } => Doc::concat([
            Doc::text(if *has_column_kw {
                "DROP COLUMN "
            } else {
                "DROP "
            }),
            print_name(column),
        ]),
    };
    Doc::group(Doc::concat([
        Doc::text("ALTER TABLE "),
        print_qualified_name(&at.name),
        Doc::indent(Doc::concat([Doc::SoftLineOrSpace, action])),
    ]))
}

fn print_create_index(idx: &CreateIndex) -> Doc {
    let mut header = vec![Doc::text("CREATE ")];
    if idx.unique {
        header.push(Doc::text("UNIQUE "));
    }
    header.push(Doc::text("INDEX "));
    if idx.if_not_exists {
        header.push(Doc::text("IF NOT EXISTS "));
    }
    header.push(print_qualified_name(&idx.name));

    let mut rest = vec![
        Doc::SoftLineOrSpace,
        Doc::text("ON "),
        print_name(&idx.table),
        Doc::text("("),
        print_indexed_columns(&idx.columns),
        Doc::text(")"),
    ];
    if let Some(w) = &idx.where_clause {
        rest.push(Doc::SoftLineOrSpace);
        rest.push(Doc::text("WHERE "));
        rest.push(print_expr(w));
    }
    Doc::group(Doc::concat([
        Doc::concat(header),
        Doc::indent(Doc::concat(rest)),
    ]))
}

fn print_create_view(v: &CreateView) -> Doc {
    let mut parts = vec![Doc::text("CREATE")];
    if let Some(temp) = v.temp_kw {
        parts.push(Doc::text(" "));
        parts.push(Doc::text(temp));
    }
    parts.push(Doc::text(" VIEW "));
    if v.if_not_exists {
        parts.push(Doc::text("IF NOT EXISTS "));
    }
    parts.push(print_qualified_name(&v.name));
    if !v.columns.is_empty() {
        parts.push(Doc::text(" ("));
        for (i, col) in v.columns.iter().enumerate() {
            if i > 0 {
                parts.push(Doc::text(", "));
            }
            parts.push(print_name(col));
        }
        parts.push(Doc::text(")"));
    }
    parts.push(Doc::text(" AS"));
    parts.push(Doc::HardLine);
    parts.push(print_query(&v.query));
    Doc::concat(parts)
}

fn print_create_trigger(t: &CreateTrigger) -> Doc {
    let mut parts = vec![Doc::text("CREATE")];
    if let Some(temp) = t.temp_kw {
        parts.push(Doc::text(" "));
        parts.push(Doc::text(temp));
    }
    parts.push(Doc::text(" TRIGGER "));
    if t.if_not_exists {
        parts.push(Doc::text("IF NOT EXISTS "));
    }
    parts.push(print_qualified_name(&t.name));
    parts.push(Doc::HardLine);
    if let Some(timing) = t.timing {
        parts.push(Doc::text(timing));
        parts.push(Doc::text(" "));
    }
    match &t.event {
        TriggerEvent::Delete => parts.push(Doc::text("DELETE")),
        TriggerEvent::Insert => parts.push(Doc::text("INSERT")),
        TriggerEvent::Update(cols) => {
            parts.push(Doc::text("UPDATE"));
            if !cols.is_empty() {
                parts.push(Doc::text(" OF "));
                for (i, col) in cols.iter().enumerate() {
                    if i > 0 {
                        parts.push(Doc::text(", "));
                    }
                    parts.push(print_name(col));
                }
            }
        }
    }
    parts.push(Doc::text(" ON "));
    parts.push(print_qualified_name(&t.table));
    if t.for_each_row {
        parts.push(Doc::HardLine);
        parts.push(Doc::text("FOR EACH ROW"));
    }
    if let Some(when) = &t.when {
        parts.push(Doc::HardLine);
        parts.push(Doc::text("WHEN "));
        parts.push(print_expr(when));
    }
    parts.push(Doc::HardLine);
    parts.push(Doc::text("BEGIN"));
    let mut body = Vec::new();
    if !t.body.is_empty() {
        body.push(Doc::HardLine);
        body.push(print_stmt_list(&t.body));
    }
    if !t.end_leading.is_empty() {
        let (lead_doc, _) = print_leading_trivia(&t.end_leading, false);
        if !matches!(lead_doc, Doc::Empty) {
            body.push(Doc::HardLine);
            body.push(print_eof_trivia(&t.end_leading, false));
        }
    }
    parts.push(Doc::indent(Doc::concat(body)));
    parts.push(Doc::HardLine);
    parts.push(Doc::text("END"));
    Doc::concat(parts)
}

fn print_drop(d: &DropStmt) -> Doc {
    let mut parts = vec![Doc::text("DROP "), Doc::text(d.object), Doc::text(" ")];
    if d.if_exists {
        parts.push(Doc::text("IF EXISTS "));
    }
    parts.push(print_qualified_name(&d.name));
    Doc::concat(parts)
}

fn print_with_clause(with: &WithClause) -> Doc {
    let has_cte_leading = with.ctes.iter().any(|c| has_comments(&c.leading));
    let mut parts = vec![Doc::text(if with.recursive {
        "WITH RECURSIVE"
    } else {
        "WITH"
    })];
    let mut cte_docs = Vec::new();
    for (i, cte) in with.ctes.iter().enumerate() {
        if has_cte_leading || i > 0 {
            cte_docs.push(Doc::HardLine);
        }
        let (lead_doc, _) = print_leading_trivia(&cte.leading, false);
        cte_docs.push(lead_doc);
        cte_docs.push(print_name(&cte.name));
        if !cte.columns.is_empty() {
            cte_docs.push(Doc::text(" ("));
            for (ci, col) in cte.columns.iter().enumerate() {
                if ci > 0 {
                    cte_docs.push(Doc::text(", "));
                }
                cte_docs.push(print_name(col));
            }
            cte_docs.push(Doc::text(")"));
        }
        cte_docs.push(Doc::text(" AS "));
        if let Some(mat) = cte.materialized {
            cte_docs.push(Doc::text(mat));
            cte_docs.push(Doc::text(" "));
        }
        cte_docs.push(Doc::text("("));
        cte_docs.push(print_trailing_suffix(&cte.open_trailing));
        cte_docs.push(Doc::indent(Doc::concat([
            Doc::HardLine,
            print_query(&cte.query),
        ])));
        cte_docs.push(Doc::HardLine);
        cte_docs.push(Doc::text(")"));
        if i + 1 < with.ctes.len() {
            cte_docs.push(Doc::text(","));
        }
        cte_docs.push(print_trailing_suffix(&cte.trailing));
    }
    if has_cte_leading {
        parts.push(Doc::indent(Doc::concat(cte_docs)));
    } else {
        parts.push(Doc::text(" "));
        parts.push(Doc::concat(cte_docs));
    }
    parts.push(Doc::HardLine);
    Doc::concat(parts)
}

fn print_query(q: &Query) -> Doc {
    let mut parts = Vec::new();
    let simple = is_simple_query(q);
    if let Some(with) = &q.with {
        parts.push(print_with_clause(with));
    }

    parts.push(print_select_core(&q.body, simple));
    for (op, core) in &q.compounds {
        parts.push(Doc::HardLine);
        parts.push(Doc::text(match op {
            CompoundOp::Union => "UNION",
            CompoundOp::UnionAll => "UNION ALL",
            CompoundOp::Intersect => "INTERSECT",
            CompoundOp::Except => "EXCEPT",
        }));
        parts.push(Doc::HardLine);
        parts.push(print_select_core(core, false));
    }
    if !q.order_by.is_empty() {
        parts.push(if simple {
            Doc::SoftLineOrSpace
        } else {
            Doc::HardLine
        });
        let (lead_doc, _) = print_leading_trivia(&q.order_by_leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("ORDER BY "));
        parts.push(print_indexed_columns(&q.order_by));
    }
    if let Some(lim) = &q.limit {
        parts.push(if simple {
            Doc::SoftLineOrSpace
        } else {
            Doc::HardLine
        });
        let (lead_doc, _) = print_leading_trivia(&q.limit_leading, false);
        parts.push(lead_doc);
        parts.push(print_limit(lim));
    }
    if simple {
        Doc::group(Doc::concat(parts))
    } else {
        Doc::concat(parts)
    }
}

fn print_values_rows(rows: &[ValuesRow]) -> Doc {
    let mut parts = vec![Doc::text("VALUES")];
    if rows.len() == 1 && !has_comments(&rows[0].leading) && !has_comments(&rows[0].trailing) {
        parts.push(Doc::text(" "));
        parts.push(print_expr_tuple(&rows[0].values));
    } else {
        let mut body = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            body.push(Doc::HardLine);
            let (lead_doc, _) = print_leading_trivia(&row.leading, false);
            body.push(lead_doc);
            body.push(print_expr_tuple(&row.values));
            if i + 1 < rows.len() {
                body.push(Doc::text(","));
            }
            body.push(print_trailing_suffix(&row.trailing));
        }
        parts.push(Doc::indent(Doc::concat(body)));
    }
    Doc::concat(parts)
}

fn print_select_core(core: &SelectCore, simple: bool) -> Doc {
    match core {
        SelectCore::Values(rows) => print_values_rows(rows),
        SelectCore::Select(sel) => {
            let sep = if simple {
                Doc::SoftLineOrSpace
            } else {
                Doc::HardLine
            };
            let mut parts = vec![Doc::text("SELECT")];
            if let Some(d) = sel.distinct {
                parts.push(Doc::text(" "));
                parts.push(Doc::text(d));
            }
            if simple {
                let mut proj = Vec::new();
                for (i, item) in sel.projection.iter().enumerate() {
                    if i > 0 {
                        proj.push(Doc::text(","));
                        proj.push(Doc::SoftLineOrSpace);
                    }
                    proj.push(print_select_item(item));
                }
                parts.push(Doc::indent(Doc::concat([
                    Doc::SoftLineOrSpace,
                    Doc::concat(proj),
                ])));
            } else {
                let mut proj = Vec::new();
                for (i, item) in sel.projection.iter().enumerate() {
                    if i > 0 {
                        proj.push(Doc::HardLine);
                    }
                    let (lead_doc, _) = print_leading_trivia(&item.leading, false);
                    proj.push(lead_doc);
                    proj.push(print_select_item(item));
                    if i + 1 < sel.projection.len() {
                        proj.push(Doc::text(","));
                    }
                    proj.push(print_trailing_suffix(&item.trailing));
                }
                if sel.projection.len() == 1 && !sel.projection[0].has_comments() {
                    parts.push(Doc::text(" "));
                    parts.push(Doc::concat(proj));
                } else {
                    parts.push(Doc::indent(Doc::concat([Doc::HardLine, Doc::concat(proj)])));
                }
            }
            if let Some(from) = &sel.from {
                parts.push(sep.clone());
                let (lead_doc, _) = print_leading_trivia(&sel.from_leading, false);
                parts.push(lead_doc);
                parts.push(print_from_clause(from, simple));
            }
            if let Some(w) = &sel.where_clause {
                parts.push(sep.clone());
                let (lead_doc, _) = print_leading_trivia(&sel.where_leading, false);
                parts.push(lead_doc);
                parts.push(Doc::text("WHERE "));
                parts.push(print_where_expr(w, simple));
            }
            if !sel.group_by.is_empty() {
                parts.push(Doc::HardLine);
                let (lead_doc, _) = print_leading_trivia(&sel.group_by_leading, false);
                parts.push(lead_doc);
                parts.push(Doc::text("GROUP BY "));
                for (i, expr) in sel.group_by.iter().enumerate() {
                    if i > 0 {
                        parts.push(Doc::text(", "));
                    }
                    parts.push(print_expr(expr));
                }
            }
            if let Some(h) = &sel.having {
                parts.push(Doc::HardLine);
                let (lead_doc, _) = print_leading_trivia(&sel.having_leading, false);
                parts.push(lead_doc);
                parts.push(Doc::text("HAVING "));
                parts.push(print_where_expr(h, false));
            }
            if !sel.windows.is_empty() {
                parts.push(Doc::HardLine);
                let (lead_doc, _) = print_leading_trivia(&sel.window_leading, false);
                parts.push(lead_doc);
                parts.push(Doc::text("WINDOW "));
                for (i, (name, spec)) in sel.windows.iter().enumerate() {
                    if i > 0 {
                        parts.push(Doc::text(", "));
                    }
                    parts.push(print_name(name));
                    parts.push(Doc::text(" AS "));
                    parts.push(print_window_spec(spec));
                }
            }
            Doc::concat(parts)
        }
    }
}

fn print_select_item(item: &SelectItem) -> Doc {
    match &item.kind {
        SelectItemKind::Star => Doc::text("*"),
        SelectItemKind::TableStar(q) => Doc::concat([print_qualified_name(q), Doc::text(".*")]),
        SelectItemKind::Expr { expr, alias } => Doc::concat([print_expr(expr), print_alias(alias)]),
    }
}

fn print_from_clause(from: &FromClause, _simple: bool) -> Doc {
    let mut parts = vec![Doc::text("FROM "), print_table_factor(&from.first)];
    for join in &from.joins {
        match &join.op {
            JoinOp::Comma => {
                if has_comments(&join.leading) {
                    parts.push(Doc::text(","));
                    parts.push(Doc::HardLine);
                    let (lead_doc, _) = print_leading_trivia(&join.leading, false);
                    parts.push(lead_doc);
                } else {
                    parts.push(Doc::text(", "));
                }
                parts.push(print_table_factor(&join.factor));
            }
            JoinOp::Join { natural, kind } => {
                parts.push(Doc::HardLine);
                let (lead_doc, _) = print_leading_trivia(&join.leading, false);
                parts.push(lead_doc);
                if *natural {
                    parts.push(Doc::text("NATURAL "));
                }
                if let Some(k) = kind {
                    parts.push(Doc::text(*k));
                    parts.push(Doc::text(" "));
                }
                parts.push(Doc::text("JOIN "));
                parts.push(print_table_factor(&join.factor));
            }
        }
        match &join.constraint {
            Some(JoinConstraint::On(expr)) => {
                parts.push(Doc::text(" ON "));
                parts.push(print_expr(expr));
            }
            Some(JoinConstraint::Using(cols)) => {
                parts.push(Doc::text(" USING ("));
                for (i, c) in cols.iter().enumerate() {
                    if i > 0 {
                        parts.push(Doc::text(", "));
                    }
                    parts.push(print_name(c));
                }
                parts.push(Doc::text(")"));
            }
            None => {}
        }
        parts.push(print_trailing_suffix(&join.trailing));
    }
    Doc::concat(parts)
}

fn print_table_factor(factor: &TableFactor) -> Doc {
    match factor {
        TableFactor::Table {
            name,
            alias,
            indexed,
        } => {
            let mut parts = vec![print_qualified_name(name), print_alias(alias)];
            match indexed {
                Some(IndexedBy::Index(idx)) => {
                    parts.push(Doc::text(" INDEXED BY "));
                    parts.push(print_name(idx));
                }
                Some(IndexedBy::NotIndexed) => {
                    parts.push(Doc::text(" NOT INDEXED"));
                }
                None => {}
            }
            Doc::concat(parts)
        }
        TableFactor::TableFunc { name, args, alias } => {
            let mut items = Vec::new();
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    items.push(Doc::text(", "));
                }
                items.push(print_expr(arg));
            }
            Doc::concat([
                print_qualified_name(name),
                Doc::text("("),
                Doc::concat(items),
                Doc::text(")"),
                print_alias(alias),
            ])
        }
        TableFactor::Subquery { query, alias } => Doc::concat([
            Doc::text("("),
            Doc::indent(Doc::concat([Doc::HardLine, print_query(query)])),
            Doc::HardLine,
            Doc::text(")"),
            print_alias(alias),
        ]),
        TableFactor::Paren(from) => Doc::concat([
            Doc::text("("),
            print_from_clause(from, false),
            Doc::text(")"),
        ]),
    }
}

fn print_limit(lim: &LimitClause) -> Doc {
    let mut parts = vec![Doc::text("LIMIT "), print_expr(&lim.limit)];
    match &lim.offset {
        Some(OffsetKind::Offset(e)) => {
            parts.push(Doc::text(" OFFSET "));
            parts.push(print_expr(e));
        }
        Some(OffsetKind::Comma(e)) => {
            parts.push(Doc::text(", "));
            parts.push(print_expr(e));
        }
        None => {}
    }
    Doc::concat(parts)
}

fn print_insert(ins: &InsertStmt) -> Doc {
    let simple = ins.with.is_none()
        && matches!(&ins.source, InsertSource::Values(rows) if rows.len() == 1 && !has_comments(&rows[0].leading) && !has_comments(&rows[0].trailing))
        && ins.on_conflicts.is_empty()
        && ins.returning.is_empty()
        && !has_comments(&ins.returning_leading);
    let mut parts = Vec::new();
    if let Some(with) = &ins.with {
        parts.push(print_with_clause(with));
    }
    let mut head = vec![
        Doc::text(ins.verb),
        Doc::text(" INTO "),
        print_qualified_name(&ins.target),
    ];
    if let Some(alias) = &ins.alias {
        head.push(Doc::text(" AS "));
        head.push(print_name(alias));
    }
    if !ins.columns.is_empty() {
        head.push(Doc::text(" ("));
        for (i, col) in ins.columns.iter().enumerate() {
            if i > 0 {
                head.push(Doc::text(", "));
            }
            head.push(print_name(col));
        }
        head.push(Doc::text(")"));
    }
    let sep = if simple {
        Doc::SoftLineOrSpace
    } else {
        Doc::HardLine
    };
    parts.push(Doc::concat(head));
    match &ins.source {
        InsertSource::DefaultValues => {
            parts.push(Doc::text(" DEFAULT VALUES"));
        }
        InsertSource::Query(q) => {
            parts.push(Doc::HardLine);
            parts.push(print_query(q));
        }
        InsertSource::Values(rows) => {
            parts.push(sep.clone());
            parts.push(print_values_rows(rows));
        }
    }
    for oc in &ins.on_conflicts {
        parts.push(Doc::HardLine);
        let (lead_doc, _) = print_leading_trivia(&oc.leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("ON CONFLICT"));
        if let Some(cols) = &oc.target_columns {
            parts.push(Doc::text(" ("));
            parts.push(print_indexed_columns(cols));
            parts.push(Doc::text(")"));
        }
        if let Some(tw) = &oc.target_where {
            parts.push(Doc::text(" WHERE "));
            parts.push(print_expr(tw));
        }
        match &oc.action {
            ConflictAction::DoNothing => parts.push(Doc::text(" DO NOTHING")),
            ConflictAction::DoUpdate {
                assignments,
                where_clause,
            } => {
                parts.push(Doc::HardLine);
                parts.push(Doc::text("DO UPDATE SET"));
                parts.push(print_assignments(assignments, false));
                if let Some(w) = where_clause {
                    parts.push(Doc::HardLine);
                    parts.push(Doc::text("WHERE "));
                    parts.push(print_expr(w));
                }
            }
        }
    }
    if !ins.returning.is_empty() {
        parts.push(Doc::HardLine);
        let (lead_doc, _) = print_leading_trivia(&ins.returning_leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("RETURNING "));
        parts.push(print_select_items_inline(&ins.returning));
    }
    if simple {
        Doc::group(Doc::concat(parts))
    } else {
        Doc::concat(parts)
    }
}

fn print_assignments(assignments: &[Assignment], simple: bool) -> Doc {
    if simple
        && assignments.len() == 1
        && !has_comments(&assignments[0].leading)
        && !has_comments(&assignments[0].trailing)
    {
        return Doc::concat([Doc::text(" "), print_assignment(&assignments[0])]);
    }
    let mut items = Vec::new();
    for (i, a) in assignments.iter().enumerate() {
        items.push(if simple {
            Doc::SoftLineOrSpace
        } else {
            Doc::HardLine
        });
        let (lead_doc, _) = print_leading_trivia(&a.leading, false);
        items.push(lead_doc);
        items.push(print_assignment(a));
        if i + 1 < assignments.len() {
            items.push(Doc::text(","));
        }
        items.push(print_trailing_suffix(&a.trailing));
    }
    Doc::indent(Doc::concat(items))
}

fn print_assignment(a: &Assignment) -> Doc {
    let target = match &a.target {
        AssignmentTarget::Column(name) => print_name(name),
        AssignmentTarget::ColumnList(names) => {
            let mut list = Vec::new();
            for (i, name) in names.iter().enumerate() {
                if i > 0 {
                    list.push(Doc::text(", "));
                }
                list.push(print_name(name));
            }
            Doc::concat([Doc::text("("), Doc::concat(list), Doc::text(")")])
        }
    };
    Doc::concat([target, Doc::text(" = "), print_expr(&a.value)])
}

fn print_update(upd: &UpdateStmt) -> Doc {
    let simple = upd.with.is_none()
        && upd.from.is_none()
        && upd.returning.is_empty()
        && upd.assignments.len() == 1
        && !has_comments(&upd.assignments[0].leading)
        && !has_comments(&upd.assignments[0].trailing)
        && !has_comments(&upd.from_leading)
        && !has_comments(&upd.where_leading)
        && !has_comments(&upd.returning_leading)
        && !has_comments(&upd.order_by_leading)
        && !has_comments(&upd.limit_leading);
    let sep = if simple {
        Doc::SoftLineOrSpace
    } else {
        Doc::HardLine
    };
    let mut parts = Vec::new();
    if let Some(with) = &upd.with {
        parts.push(print_with_clause(with));
    }
    parts.push(Doc::text("UPDATE "));
    if let Some(or) = upd.or_action {
        parts.push(Doc::text("OR "));
        parts.push(Doc::text(or));
        parts.push(Doc::text(" "));
    }
    parts.push(print_table_factor(&upd.target));
    parts.push(sep.clone());
    parts.push(Doc::text("SET"));
    parts.push(print_assignments(&upd.assignments, simple));
    if let Some(from) = &upd.from {
        parts.push(Doc::HardLine);
        let (lead_doc, _) = print_leading_trivia(&upd.from_leading, false);
        parts.push(lead_doc);
        parts.push(print_from_clause(from, false));
    }
    if let Some(w) = &upd.where_clause {
        parts.push(sep.clone());
        let (lead_doc, _) = print_leading_trivia(&upd.where_leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("WHERE "));
        parts.push(print_where_expr(w, simple));
    }
    if !upd.returning.is_empty() {
        parts.push(Doc::HardLine);
        let (lead_doc, _) = print_leading_trivia(&upd.returning_leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("RETURNING "));
        parts.push(print_select_items_inline(&upd.returning));
    }
    if !upd.order_by.is_empty() {
        parts.push(sep.clone());
        let (lead_doc, _) = print_leading_trivia(&upd.order_by_leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("ORDER BY "));
        parts.push(print_indexed_columns(&upd.order_by));
    }
    if let Some(lim) = &upd.limit {
        parts.push(sep);
        let (lead_doc, _) = print_leading_trivia(&upd.limit_leading, false);
        parts.push(lead_doc);
        parts.push(print_limit(lim));
    }
    if simple {
        Doc::group(Doc::concat(parts))
    } else {
        Doc::concat(parts)
    }
}

fn print_delete(del: &DeleteStmt) -> Doc {
    let simple = del.with.is_none()
        && del.returning.is_empty()
        && !has_comments(&del.where_leading)
        && !has_comments(&del.returning_leading)
        && !has_comments(&del.order_by_leading)
        && !has_comments(&del.limit_leading);
    let sep = if simple {
        Doc::SoftLineOrSpace
    } else {
        Doc::HardLine
    };
    let mut parts = Vec::new();
    if let Some(with) = &del.with {
        parts.push(print_with_clause(with));
    }
    parts.push(Doc::text("DELETE FROM "));
    parts.push(print_table_factor(&del.target));
    if let Some(w) = &del.where_clause {
        parts.push(sep.clone());
        let (lead_doc, _) = print_leading_trivia(&del.where_leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("WHERE "));
        parts.push(print_where_expr(w, simple));
    }
    if !del.returning.is_empty() {
        parts.push(Doc::HardLine);
        let (lead_doc, _) = print_leading_trivia(&del.returning_leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("RETURNING "));
        parts.push(print_select_items_inline(&del.returning));
    }
    if !del.order_by.is_empty() {
        parts.push(sep.clone());
        let (lead_doc, _) = print_leading_trivia(&del.order_by_leading, false);
        parts.push(lead_doc);
        parts.push(Doc::text("ORDER BY "));
        parts.push(print_indexed_columns(&del.order_by));
    }
    if let Some(lim) = &del.limit {
        parts.push(sep);
        let (lead_doc, _) = print_leading_trivia(&del.limit_leading, false);
        parts.push(lead_doc);
        parts.push(print_limit(lim));
    }
    if simple {
        Doc::group(Doc::concat(parts))
    } else {
        Doc::concat(parts)
    }
}

fn print_select_items_inline(items: &[SelectItem]) -> Doc {
    let mut parts = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            parts.push(Doc::text(", "));
        }
        parts.push(print_select_item(item));
    }
    Doc::concat(parts)
}

fn print_column_def(col: &ColumnDef) -> Doc {
    let mut parts = vec![print_name(&col.name)];
    if let Some(ty) = &col.data_type {
        parts.push(Doc::text(" "));
        parts.push(print_type_spec(ty));
    }
    for c in &col.constraints {
        parts.push(Doc::text(" "));
        parts.push(print_column_constraint(c));
    }
    Doc::concat(parts)
}

fn print_type_spec(ty: &TypeSpec) -> Doc {
    let mut parts = vec![Doc::text(ty.name.clone())];
    if let Some(elem) = &ty.array_element {
        parts.push(Doc::text("<"));
        parts.push(print_type_spec(elem));
        parts.push(Doc::text(">"));
    } else if let Some(args) = &ty.args {
        let mut inner = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                inner.push(Doc::SoftLineOrSpace);
            }
            match arg {
                TypeArg::Expr {
                    expr,
                    leading,
                    trailing,
                } => {
                    let (lead_doc, _) = print_leading_trivia(leading, false);
                    inner.push(lead_doc);
                    inner.push(print_expr(expr));
                    if i + 1 < args.len() {
                        inner.push(Doc::text(","));
                    }
                    inner.push(print_trailing_suffix(trailing));
                }
            }
        }
        parts.push(Doc::group(Doc::concat([
            Doc::text("("),
            Doc::indent(Doc::concat([Doc::SoftLine, Doc::concat(inner)])),
            Doc::SoftLine,
            Doc::text(")"),
        ])));
    }
    for _ in 0..ty.array_suffix_count {
        parts.push(Doc::text("[]"));
    }
    Doc::concat(parts)
}

fn print_column_constraint(c: &ColumnConstraint) -> Doc {
    let mut parts = Vec::new();
    if let Some(name) = &c.name {
        parts.push(Doc::text("CONSTRAINT "));
        parts.push(print_name(name));
        parts.push(Doc::text(" "));
    }
    match &c.kind {
        ColumnConstraintKind::PrimaryKey {
            order,
            on_conflict,
            autoincrement,
        } => {
            parts.push(Doc::text("PRIMARY KEY"));
            if let Some(o) = order {
                parts.push(Doc::text(" "));
                parts.push(Doc::text(*o));
            }
            if let Some(oc) = on_conflict {
                parts.push(Doc::text(" ON CONFLICT "));
                parts.push(Doc::text(*oc));
            }
            if *autoincrement {
                parts.push(Doc::text(" AUTOINCREMENT"));
            }
        }
        ColumnConstraintKind::NotNull { on_conflict } => {
            parts.push(Doc::text("NOT NULL"));
            if let Some(oc) = on_conflict {
                parts.push(Doc::text(" ON CONFLICT "));
                parts.push(Doc::text(*oc));
            }
        }
        ColumnConstraintKind::Null { on_conflict } => {
            parts.push(Doc::text("NULL"));
            if let Some(oc) = on_conflict {
                parts.push(Doc::text(" ON CONFLICT "));
                parts.push(Doc::text(*oc));
            }
        }
        ColumnConstraintKind::Unique { on_conflict } => {
            parts.push(Doc::text("UNIQUE"));
            if let Some(oc) = on_conflict {
                parts.push(Doc::text(" ON CONFLICT "));
                parts.push(Doc::text(*oc));
            }
        }
        ColumnConstraintKind::Check(expr) => {
            parts.push(Doc::text("CHECK ("));
            parts.push(print_expr(expr));
            parts.push(Doc::text(")"));
        }
        ColumnConstraintKind::Default(expr) => {
            parts.push(Doc::text("DEFAULT "));
            parts.push(print_expr(expr));
        }
        ColumnConstraintKind::Collate(name) => {
            parts.push(Doc::text("COLLATE "));
            parts.push(print_collation(name));
        }
        ColumnConstraintKind::References(fk) => {
            parts.push(Doc::text("REFERENCES "));
            parts.push(print_fk_clause(fk));
        }
        ColumnConstraintKind::Generated {
            has_prefix,
            expr,
            storage,
        } => {
            if *has_prefix {
                parts.push(Doc::text("GENERATED ALWAYS "));
            }
            parts.push(Doc::text("AS ("));
            parts.push(print_expr(expr));
            parts.push(Doc::text(")"));
            if let Some(s) = storage {
                parts.push(Doc::text(" "));
                parts.push(Doc::text(*s));
            }
        }
        ColumnConstraintKind::Readonly => {
            parts.push(Doc::text("READONLY"));
        }
    }
    Doc::concat(parts)
}

fn print_table_constraint(c: &TableConstraint) -> Doc {
    let mut parts = Vec::new();
    if let Some(name) = &c.name {
        parts.push(Doc::text("CONSTRAINT "));
        parts.push(print_name(name));
        parts.push(Doc::text(" "));
    }
    match &c.kind {
        TableConstraintKind::PrimaryKey {
            columns,
            on_conflict,
        } => {
            parts.push(Doc::text("PRIMARY KEY ("));
            parts.push(print_indexed_columns(columns));
            parts.push(Doc::text(")"));
            if let Some(oc) = on_conflict {
                parts.push(Doc::text(" ON CONFLICT "));
                parts.push(Doc::text(*oc));
            }
        }
        TableConstraintKind::Unique {
            columns,
            on_conflict,
        } => {
            parts.push(Doc::text("UNIQUE ("));
            parts.push(print_indexed_columns(columns));
            parts.push(Doc::text(")"));
            if let Some(oc) = on_conflict {
                parts.push(Doc::text(" ON CONFLICT "));
                parts.push(Doc::text(*oc));
            }
        }
        TableConstraintKind::Check(expr) => {
            parts.push(Doc::text("CHECK ("));
            parts.push(print_expr(expr));
            parts.push(Doc::text(")"));
        }
        TableConstraintKind::ForeignKey {
            columns,
            references,
        } => {
            parts.push(Doc::text("FOREIGN KEY ("));
            for (i, col) in columns.iter().enumerate() {
                if i > 0 {
                    parts.push(Doc::text(", "));
                }
                parts.push(print_name(col));
            }
            parts.push(Doc::text(") REFERENCES "));
            parts.push(print_fk_clause(references));
        }
    }
    Doc::concat(parts)
}

fn print_indexed_columns(cols: &[IndexedColumn]) -> Doc {
    let mut parts = Vec::new();
    for (i, col) in cols.iter().enumerate() {
        if i > 0 {
            parts.push(Doc::text(", "));
        }
        parts.push(print_expr(&col.expr));
        if let Some(c) = &col.collate {
            parts.push(Doc::text(" COLLATE "));
            parts.push(print_collation(c));
        }
        if let Some(o) = col.order {
            parts.push(Doc::text(" "));
            parts.push(Doc::text(o));
        }
        if let Some(n) = col.nulls {
            parts.push(Doc::text(" NULLS "));
            parts.push(Doc::text(n));
        }
    }
    Doc::concat(parts)
}

fn print_fk_clause(fk: &ForeignKeyClause) -> Doc {
    let mut parts = vec![print_name(&fk.table)];
    if !fk.columns.is_empty() {
        parts.push(Doc::text("("));
        for (i, col) in fk.columns.iter().enumerate() {
            if i > 0 {
                parts.push(Doc::text(", "));
            }
            parts.push(print_name(col));
        }
        parts.push(Doc::text(")"));
    }
    for action in &fk.actions {
        match action {
            FkAction::OnDelete(a) => {
                parts.push(Doc::text(" ON DELETE "));
                parts.push(Doc::text(*a));
            }
            FkAction::OnUpdate(a) => {
                parts.push(Doc::text(" ON UPDATE "));
                parts.push(Doc::text(*a));
            }
            FkAction::Match(m) => {
                parts.push(Doc::text(" MATCH "));
                parts.push(print_name(m));
            }
        }
    }
    if let Some(def) = &fk.deferrable {
        parts.push(Doc::text(if def.not {
            " NOT DEFERRABLE"
        } else {
            " DEFERRABLE"
        }));
        if let Some(init) = def.initially {
            parts.push(Doc::text(" INITIALLY "));
            parts.push(Doc::text(init));
        }
    }
    Doc::concat(parts)
}

fn print_window_spec(spec: &WindowSpec) -> Doc {
    let mut parts = Vec::new();
    if let Some(base) = &spec.base {
        parts.push(print_name(base));
    }
    if !spec.partition_by.is_empty() {
        if !parts.is_empty() {
            parts.push(Doc::SoftLineOrSpace);
        }
        parts.push(Doc::text("PARTITION BY "));
        for (i, expr) in spec.partition_by.iter().enumerate() {
            if i > 0 {
                parts.push(Doc::text(", "));
            }
            parts.push(print_expr(expr));
        }
    }
    if !spec.order_by.is_empty() {
        if !parts.is_empty() {
            parts.push(Doc::SoftLineOrSpace);
        }
        parts.push(Doc::text("ORDER BY "));
        parts.push(print_indexed_columns(&spec.order_by));
    }
    if let Some(frame) = &spec.frame {
        if !parts.is_empty() {
            parts.push(Doc::SoftLineOrSpace);
        }
        parts.push(Doc::text(frame.kind));
        if let Some(end) = &frame.end {
            parts.push(Doc::text(" BETWEEN "));
            parts.push(print_frame_bound(&frame.start));
            parts.push(Doc::text(" AND "));
            parts.push(print_frame_bound(end));
        } else {
            parts.push(Doc::text(" "));
            parts.push(print_frame_bound(&frame.start));
        }
        if let Some(excl) = frame.exclude {
            parts.push(Doc::text(" EXCLUDE "));
            parts.push(Doc::text(excl));
        }
    }
    Doc::group(Doc::concat([
        Doc::text("("),
        Doc::indent(Doc::concat([Doc::SoftLine, Doc::concat(parts)])),
        Doc::SoftLine,
        Doc::text(")"),
    ]))
}

fn print_frame_bound(b: &FrameBound) -> Doc {
    match b {
        FrameBound::UnboundedPreceding => Doc::text("UNBOUNDED PRECEDING"),
        FrameBound::Preceding(e) => Doc::concat([print_expr(e), Doc::text(" PRECEDING")]),
        FrameBound::CurrentRow => Doc::text("CURRENT ROW"),
        FrameBound::Following(e) => Doc::concat([print_expr(e), Doc::text(" FOLLOWING")]),
        FrameBound::UnboundedFollowing => Doc::text("UNBOUNDED FOLLOWING"),
    }
}

fn print_where_expr(expr: &Expr, simple: bool) -> Doc {
    if simple {
        return print_expr(expr);
    }
    match expr {
        Expr::Binary {
            left, op, right, ..
        } if op == "AND" || op == "OR" => Doc::group(Doc::concat([
            print_where_expr(left, false),
            Doc::SoftLineOrSpace,
            Doc::text(op.clone()),
            Doc::text(" "),
            print_expr(right),
        ])),
        _ => print_expr(expr),
    }
}

fn print_expr_tuple(items: &[Expr]) -> Doc {
    let mut inner = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            inner.push(Doc::text(","));
            inner.push(Doc::SoftLineOrSpace);
        }
        inner.push(print_expr(item));
    }
    Doc::group(Doc::concat([
        Doc::text("("),
        Doc::indent(Doc::concat([Doc::SoftLine, Doc::concat(inner)])),
        Doc::SoftLine,
        Doc::text(")"),
    ]))
}

fn print_expr(expr: &Expr) -> Doc {
    match expr {
        Expr::Literal { text, .. } | Expr::Param { text } => Doc::text(text.clone()),
        Expr::Ident(qname) => print_qualified_name(qname),
        Expr::Unary {
            op, tight, expr, ..
        } => {
            if *tight {
                let needs_space = *op == "-" && starts_with_minus(expr);
                Doc::concat([
                    Doc::text(*op),
                    if needs_space {
                        Doc::text(" ")
                    } else {
                        Doc::Empty
                    },
                    print_expr(expr),
                ])
            } else {
                Doc::concat([Doc::text(*op), Doc::text(" "), print_expr(expr)])
            }
        }
        Expr::Binary {
            left, op, right, ..
        } => Doc::concat([
            print_expr(left),
            Doc::text(" "),
            Doc::text(op.clone()),
            Doc::text(" "),
            print_expr(right),
        ]),
        Expr::Between {
            expr,
            not,
            low,
            high,
        } => Doc::concat([
            print_expr(expr),
            Doc::text(if *not { " NOT BETWEEN " } else { " BETWEEN " }),
            print_expr(low),
            Doc::text(" AND "),
            print_expr(high),
        ]),
        Expr::Like {
            expr,
            not,
            op,
            pattern,
            escape,
        } => {
            let mut parts = vec![
                print_expr(expr),
                Doc::text(if *not { " NOT " } else { " " }),
                Doc::text(*op),
                Doc::text(" "),
                print_expr(pattern),
            ];
            if let Some(esc) = escape {
                parts.push(Doc::text(" ESCAPE "));
                parts.push(print_expr(esc));
            }
            Doc::concat(parts)
        }
        Expr::In { expr, not, target } => {
            let mut parts = vec![
                print_expr(expr),
                Doc::text(if *not { " NOT IN " } else { " IN " }),
            ];
            match target {
                InTarget::List(list) => {
                    parts.push(print_expr_tuple(list));
                }
                InTarget::Query(q) => {
                    parts.push(Doc::text("("));
                    parts.push(Doc::indent(Doc::concat([Doc::HardLine, print_query(q)])));
                    parts.push(Doc::HardLine);
                    parts.push(Doc::text(")"));
                }
                InTarget::Table(t) => parts.push(print_qualified_name(t)),
            }
            Doc::concat(parts)
        }
        Expr::Is {
            expr,
            not,
            distinct_from,
            right,
        } => {
            let mut op = String::from(" IS");
            if *not {
                op.push_str(" NOT");
            }
            if *distinct_from {
                op.push_str(" DISTINCT FROM");
            }
            op.push(' ');
            Doc::concat([print_expr(expr), Doc::text(op), print_expr(right)])
        }
        Expr::NullCheck { expr, op } => {
            Doc::concat([print_expr(expr), Doc::text(" "), Doc::text(*op)])
        }
        Expr::Collate { expr, collation } => Doc::concat([
            print_expr(expr),
            Doc::text(" COLLATE "),
            print_collation(collation),
        ]),
        Expr::Paren(inner) => Doc::concat([Doc::text("("), print_expr(inner), Doc::text(")")]),
        Expr::Tuple(items) => print_expr_tuple(items),
        Expr::Subquery(q) => Doc::group(Doc::concat([
            Doc::text("("),
            Doc::indent(Doc::concat([Doc::SoftLine, print_query(q)])),
            Doc::SoftLine,
            Doc::text(")"),
        ])),
        Expr::Exists { not, query } => Doc::group(Doc::concat([
            Doc::text(if *not { "NOT EXISTS (" } else { "EXISTS (" }),
            Doc::indent(Doc::concat([Doc::SoftLine, print_query(query)])),
            Doc::SoftLine,
            Doc::text(")"),
        ])),
        Expr::FunctionCall {
            name,
            distinct,
            star,
            args,
            order_by,
            filter,
            over,
        } => {
            let mut inner = Vec::new();
            if *distinct {
                inner.push(Doc::text("DISTINCT "));
            }
            if *star {
                inner.push(Doc::text("*"));
            } else {
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        inner.push(Doc::text(", "));
                    }
                    inner.push(print_expr(arg));
                }
            }
            if !order_by.is_empty() {
                inner.push(Doc::text(" ORDER BY "));
                inner.push(print_indexed_columns(order_by));
            }
            let mut parts = vec![
                print_qualified_name(name),
                Doc::text("("),
                Doc::concat(inner),
                Doc::text(")"),
            ];
            if let Some(f) = filter {
                parts.push(Doc::text(" FILTER (WHERE "));
                parts.push(print_expr(f));
                parts.push(Doc::text(")"));
            }
            if let Some(ov) = over {
                parts.push(Doc::text(" OVER "));
                match ov {
                    WindowRef::Name(n) => parts.push(print_name(n)),
                    WindowRef::Spec(s) => parts.push(print_window_spec(s)),
                }
            }
            Doc::concat(parts)
        }
        Expr::Cast {
            expr, data_type, ..
        } => Doc::concat([
            Doc::text("CAST("),
            print_expr(expr),
            Doc::text(" AS "),
            print_type_spec(data_type),
            Doc::text(")"),
        ]),
        Expr::Case {
            operand,
            whens,
            else_expr,
        } => {
            let mut inner = Vec::new();
            for (cond, val) in whens {
                inner.push(Doc::SoftLineOrSpace);
                inner.push(Doc::text("WHEN "));
                inner.push(print_expr(cond));
                inner.push(Doc::text(" THEN "));
                inner.push(print_expr(val));
            }
            if let Some(el) = else_expr {
                inner.push(Doc::SoftLineOrSpace);
                inner.push(Doc::text("ELSE "));
                inner.push(print_expr(el));
            }
            let mut head = vec![Doc::text("CASE")];
            if let Some(op) = operand {
                head.push(Doc::text(" "));
                head.push(print_expr(op));
            }
            Doc::group(Doc::concat([
                Doc::concat(head),
                Doc::indent(Doc::concat(inner)),
                Doc::SoftLineOrSpace,
                Doc::text("END"),
            ]))
        }
        Expr::Raise { action, message } => {
            let mut parts = vec![Doc::text("RAISE("), Doc::text(*action)];
            if let Some(msg) = message {
                parts.push(Doc::text(", "));
                parts.push(print_expr(msg));
            }
            parts.push(Doc::text(")"));
            Doc::concat(parts)
        }
    }
}

fn starts_with_minus(expr: &Expr) -> bool {
    matches!(expr, Expr::Unary { op: "-", .. })
}
