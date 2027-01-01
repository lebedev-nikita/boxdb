use super::ast::*;
use super::lexer::{Loc, SyntaxError, Token, TokenKind, Trivia};
use crate::Result;

type ParseResult<T> = std::result::Result<T, SyntaxError>;

const BUILTIN_TYPES: &[&str] = &[
    "INT",
    "INT8",
    "INT16",
    "INT32",
    "INT64",
    "INTEGER",
    "TINYINT",
    "SMALLINT",
    "MEDIUMINT",
    "BIGINT",
    "UNSIGNED",
    "UINT8",
    "UINT16",
    "UINT32",
    "UINT64",
    "REAL",
    "DOUBLE",
    "PRECISION",
    "FLOAT",
    "FLOAT4",
    "FLOAT8",
    "NUMERIC",
    "DECIMAL",
    "BOOLEAN",
    "BOOL",
    "TEXT",
    "CLOB",
    "CHAR",
    "CHARACTER",
    "VARCHAR",
    "VARYING",
    "NVARCHAR",
    "NCHAR",
    "BLOB",
    "BYTEA",
    "UUID",
    "JSON",
    "JSONB",
    "INSTANT",
    "DATE",
    "TIME",
    "DATETIME",
    "TIMESTAMP",
    "INTERVAL",
    "ENUM",
    "ARRAY",
    "ANY",
    "SERIAL",
];

const RESERVED_ALIAS_WORDS: &[&str] = &[
    "ALL",
    "AND",
    "AS",
    "ASC",
    "BEGIN",
    "BETWEEN",
    "BY",
    "CASE",
    "CHECK",
    "COLLATE",
    "COMMIT",
    "CONFLICT",
    "CONSTRAINT",
    "CROSS",
    "DEFAULT",
    "DELETE",
    "DESC",
    "DISTINCT",
    "DO",
    "ELSE",
    "END",
    "ESCAPE",
    "EXCEPT",
    "EXISTS",
    "FILTER",
    "FOLLOWING",
    "FOR",
    "FOREIGN",
    "FROM",
    "FULL",
    "GLOB",
    "GROUP",
    "GROUPS",
    "HAVING",
    "IN",
    "INDEXED",
    "INNER",
    "INSERT",
    "INTERSECT",
    "INTO",
    "IS",
    "ISNULL",
    "JOIN",
    "LEFT",
    "LIKE",
    "LIMIT",
    "MATCH",
    "NATURAL",
    "NOT",
    "NOTHING",
    "NOTNULL",
    "NULL",
    "NULLS",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "OVER",
    "PARTITION",
    "PRECEDING",
    "PRIMARY",
    "RANGE",
    "REFERENCES",
    "REGEXP",
    "RETURNING",
    "RIGHT",
    "ROLLBACK",
    "ROW",
    "ROWS",
    "SELECT",
    "SET",
    "THEN",
    "TO",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USING",
    "VALUES",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

const STRICTLY_RESERVED_EXPR_KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "GROUP",
    "HAVING",
    "ORDER",
    "LIMIT",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "FULL",
    "CROSS",
    "NATURAL",
    "ON",
    "USING",
    "SET",
    "VALUES",
    "INTO",
    "TABLE",
    "INDEX",
    "VIEW",
    "TRIGGER",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "AND",
    "OR",
    "AS",
    "BY",
    "IN",
    "IS",
    "BETWEEN",
    "CASE",
    "NOT",
    "CREATE",
    "DROP",
    "ALTER",
    "INSERT",
    "UPDATE",
    "DELETE",
    "DEFAULT",
    "PRIMARY",
    "FOREIGN",
    "REFERENCES",
    "CHECK",
    "CONSTRAINT",
    "UNIQUE",
    "DISTINCT",
    "ALL",
    "COMMIT",
    "ROLLBACK",
    "TRANSACTION",
    "ATTACH",
    "DETACH",
    "VACUUM",
    "RETURNING",
];

fn is_constraint_start(tok: &Token) -> bool {
    tok.kind == TokenKind::Word
        && [
            "CONSTRAINT",
            "PRIMARY",
            "NOT",
            "NULL",
            "UNIQUE",
            "CHECK",
            "DEFAULT",
            "COLLATE",
            "REFERENCES",
            "GENERATED",
            "AS",
            "READONLY",
        ]
        .iter()
        .any(|kw| tok.text.eq_ignore_ascii_case(kw))
}

fn is_reserved_alias(word: &str) -> bool {
    RESERVED_ALIAS_WORDS
        .iter()
        .any(|kw| kw.eq_ignore_ascii_case(word))
}

fn is_multiword_type_continuation(words: &[String], next: &str) -> bool {
    let last = words.last().map(String::as_str).unwrap_or("");
    (last.eq_ignore_ascii_case("DOUBLE") && next.eq_ignore_ascii_case("PRECISION"))
        || (last.eq_ignore_ascii_case("CHARACTER") && next.eq_ignore_ascii_case("VARYING"))
        || (last.eq_ignore_ascii_case("UNSIGNED") && next.eq_ignore_ascii_case("BIG"))
        || (last.eq_ignore_ascii_case("BIG") && next.eq_ignore_ascii_case("INT"))
        || (last.eq_ignore_ascii_case("VARYING") && next.eq_ignore_ascii_case("CHARACTER"))
        || (last.eq_ignore_ascii_case("NATIVE") && next.eq_ignore_ascii_case("CHARACTER"))
}

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    eof_trivia: Vec<Trivia>,
    in_trigger: bool,
}

impl Parser {
    pub fn new(tokens: Vec<Token>, eof_trivia: Vec<Trivia>) -> Self {
        Self {
            tokens,
            pos: 0,
            eof_trivia,
            in_trigger: false,
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.pos + offset)
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    fn is_word(&self, kw: &str) -> bool {
        self.peek()
            .is_some_and(|t| t.kind == TokenKind::Word && t.text.eq_ignore_ascii_case(kw))
    }

    fn is_word_at(&self, offset: usize, kw: &str) -> bool {
        self.peek_at(offset)
            .is_some_and(|t| t.kind == TokenKind::Word && t.text.eq_ignore_ascii_case(kw))
    }

    fn is_kind(&self, kind: TokenKind) -> bool {
        self.peek().is_some_and(|t| t.kind == kind)
    }

    fn bump(&mut self) -> Token {
        let tok = self.tokens[self.pos].clone();
        self.pos += 1;
        tok
    }

    fn take_word(&mut self, kw: &str) -> Option<Token> {
        if self.is_word(kw) {
            Some(self.bump())
        } else {
            None
        }
    }

    fn take_kind(&mut self, kind: TokenKind) -> Option<Token> {
        if self.is_kind(kind) {
            Some(self.bump())
        } else {
            None
        }
    }

    fn expect_word(&mut self, kw: &str) -> ParseResult<Token> {
        if let Some(t) = self.take_word(kw) {
            Ok(t)
        } else {
            Err(self.err(&format!("expected {kw}")))
        }
    }

    fn expect_kind(&mut self, kind: TokenKind, label: &str) -> ParseResult<Token> {
        if let Some(t) = self.take_kind(kind) {
            Ok(t)
        } else {
            Err(self.err(&format!("expected {label}")))
        }
    }

    fn prev_trailing(&self) -> Vec<Trivia> {
        if self.pos > 0 {
            self.tokens[self.pos - 1].trailing.clone()
        } else {
            Vec::new()
        }
    }

    fn err(&self, msg: &str) -> SyntaxError {
        if let Some(t) = self.peek() {
            SyntaxError::new(Loc::new(t.line, t.col), format!("{msg}, got '{}'", t.text))
        } else {
            SyntaxError::new(Loc::default(), msg)
        }
    }

    pub fn parse_document(self) -> Result<Document> {
        self.parse_document_detailed()
            .map_err(SyntaxError::into_error)
    }

    pub fn parse_document_detailed(mut self) -> ParseResult<Document> {
        let mut statements = Vec::new();
        while !self.is_eof() {
            let mut skipped_leading = Vec::new();
            while let Some(semi) = self.take_kind(TokenKind::Semi) {
                skipped_leading.extend(semi.leading);
                skipped_leading.extend(semi.trailing);
            }
            if self.is_eof() {
                let mut eof = skipped_leading;
                eof.extend(self.eof_trivia);
                return Ok(Document {
                    statements,
                    eof_trivia: eof,
                });
            }
            let mut node = self.parse_stmt_node()?;
            if !skipped_leading.is_empty() {
                skipped_leading.append(&mut node.leading);
                node.leading = skipped_leading;
            }
            statements.push(node);
        }
        Ok(Document {
            statements,
            eof_trivia: self.eof_trivia,
        })
    }

    fn parse_stmt_node(&mut self) -> ParseResult<StmtNode> {
        let loc = self
            .peek()
            .map(|t| Loc::new(t.line, t.col))
            .unwrap_or_default();
        let leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
        let stmt = self.parse_statement()?;
        let mut trailing = self.prev_trailing();
        if let Some(semi) = self.take_kind(TokenKind::Semi) {
            trailing.extend(semi.leading);
            trailing.extend(semi.trailing);
        }
        Ok(StmtNode {
            stmt,
            loc,
            leading,
            trailing,
        })
    }

    fn parse_statement(&mut self) -> ParseResult<Statement> {
        if self.is_word("EXPLAIN") {
            self.bump();
            let query_plan = if self.take_word("QUERY").is_some() {
                self.expect_word("PLAN")?;
                true
            } else {
                false
            };
            let stmt = self.parse_statement()?;
            return Ok(Statement::Explain {
                query_plan,
                stmt: Box::new(stmt),
            });
        }
        if self.is_word("CREATE") {
            return self.parse_create();
        }
        if self.is_word("ALTER") {
            return Ok(Statement::AlterTable(self.parse_alter_table()?));
        }
        if self.is_word("DROP") {
            return Ok(Statement::Drop(self.parse_drop()?));
        }
        if self.is_word("WITH") || self.is_word("SELECT") || self.is_word("VALUES") {
            return self.parse_with_or_dml();
        }
        if self.is_word("INSERT") || self.is_word("REPLACE") {
            return Ok(Statement::Insert(Box::new(self.parse_insert(None)?)));
        }
        if self.is_word("UPDATE") {
            return Ok(Statement::Update(Box::new(self.parse_update(None)?)));
        }
        if self.is_word("DELETE") {
            return Ok(Statement::Delete(Box::new(self.parse_delete(None)?)));
        }
        if self.take_word("BEGIN").is_some() {
            let mode = ["DEFERRED", "IMMEDIATE", "EXCLUSIVE"]
                .into_iter()
                .find(|kw| self.take_word(kw).is_some());
            let has_transaction = self.take_word("TRANSACTION").is_some();
            return Ok(Statement::Begin {
                mode,
                has_transaction,
            });
        }
        if self.is_word("COMMIT") || self.is_word("END") {
            let kw = if self.take_word("COMMIT").is_some() {
                "COMMIT"
            } else {
                self.bump();
                "END"
            };
            let has_transaction = self.take_word("TRANSACTION").is_some();
            return Ok(Statement::Commit {
                keyword: kw,
                has_transaction,
            });
        }
        if self.take_word("ROLLBACK").is_some() {
            let has_transaction = self.take_word("TRANSACTION").is_some();
            if self.take_word("TO").is_some() {
                let has_savepoint_kw = self.take_word("SAVEPOINT").is_some();
                let name = self.parse_name()?;
                return Ok(Statement::Rollback {
                    has_transaction,
                    has_savepoint_kw,
                    to: Some(name),
                });
            }
            return Ok(Statement::Rollback {
                has_transaction,
                has_savepoint_kw: false,
                to: None,
            });
        }
        if self.take_word("SAVEPOINT").is_some() {
            return Ok(Statement::Savepoint(self.parse_name()?));
        }
        if self.take_word("RELEASE").is_some() {
            let has_savepoint_kw = self.take_word("SAVEPOINT").is_some();
            return Ok(Statement::Release {
                has_savepoint_kw,
                name: self.parse_name()?,
            });
        }
        if self.take_word("PRAGMA").is_some() {
            return self.parse_pragma();
        }
        if self.take_word("VACUUM").is_some() {
            let schema =
                if !self.is_eof() && !self.is_kind(TokenKind::Semi) && !self.is_word("INTO") {
                    Some(self.parse_name()?)
                } else {
                    None
                };
            let into = if self.take_word("INTO").is_some() {
                Some(self.parse_expr()?)
            } else {
                None
            };
            return Ok(Statement::Vacuum { schema, into });
        }
        if self.take_word("ATTACH").is_some() {
            let has_database_kw = self.take_word("DATABASE").is_some();
            let expr = self.parse_expr()?;
            self.expect_word("AS")?;
            let schema = self.parse_name()?;
            return Ok(Statement::Attach {
                has_database_kw,
                expr,
                schema,
            });
        }
        if self.take_word("DETACH").is_some() {
            let has_database_kw = self.take_word("DATABASE").is_some();
            let schema = self.parse_name()?;
            return Ok(Statement::Detach {
                has_database_kw,
                schema,
            });
        }
        if self.take_word("ANALYZE").is_some() {
            let target = if !self.is_eof() && !self.is_kind(TokenKind::Semi) {
                Some(self.parse_qualified_name()?)
            } else {
                None
            };
            return Ok(Statement::Analyze(target));
        }
        if self.take_word("REINDEX").is_some() {
            let target = if !self.is_eof() && !self.is_kind(TokenKind::Semi) {
                Some(self.parse_qualified_name()?)
            } else {
                None
            };
            return Ok(Statement::Reindex(target));
        }
        Err(self.err("unsupported statement"))
    }

    fn parse_pragma(&mut self) -> ParseResult<Statement> {
        let name = self.parse_qualified_name()?;
        let mode_pragma = name.parts.last().is_some_and(|p| {
            [
                "journal_mode",
                "synchronous",
                "locking_mode",
                "temp_store",
                "auto_vacuum",
                "secure_delete",
                "encoding",
                "wal_autocheckpoint",
            ]
            .iter()
            .any(|m| p.text.eq_ignore_ascii_case(m))
        });
        let value = if self.take_kind(TokenKind::Eq).is_some() {
            PragmaValue::Eq(self.parse_pragma_arg(true)?)
        } else if self.take_kind(TokenKind::LParen).is_some() {
            let arg = self.parse_pragma_arg(mode_pragma)?;
            self.expect_kind(TokenKind::RParen, "')'")?;
            PragmaValue::Call(arg)
        } else {
            PragmaValue::None
        };
        Ok(Statement::Pragma { name, value })
    }

    fn parse_pragma_arg(&mut self, preserve_word: bool) -> ParseResult<PragmaArg> {
        if let Some(tok) = self.peek()
            && tok.kind == TokenKind::Word
            && !self
                .peek_at(1)
                .is_some_and(|n| n.kind == TokenKind::LParen || n.kind == TokenKind::Dot)
        {
            let tok = self.bump();
            for kw in ["ON", "OFF", "TRUE", "FALSE"] {
                if tok.text.eq_ignore_ascii_case(kw) {
                    return Ok(PragmaArg::Keyword(kw));
                }
            }
            if preserve_word {
                return Ok(PragmaArg::RawWord(tok.text));
            }
            return Ok(PragmaArg::RawWord(tok.text.to_ascii_lowercase()));
        }
        Ok(PragmaArg::Expr(self.parse_expr()?))
    }

    fn parse_with_or_dml(&mut self) -> ParseResult<Statement> {
        if !self.is_word("WITH") {
            return Ok(Statement::Query(Box::new(self.parse_query(None)?)));
        }
        let with = self.parse_with_clause()?;
        if self.is_word("INSERT") || self.is_word("REPLACE") {
            Ok(Statement::Insert(Box::new(self.parse_insert(Some(with))?)))
        } else if self.is_word("UPDATE") {
            Ok(Statement::Update(Box::new(self.parse_update(Some(with))?)))
        } else if self.is_word("DELETE") {
            Ok(Statement::Delete(Box::new(self.parse_delete(Some(with))?)))
        } else {
            Ok(Statement::Query(Box::new(self.parse_query(Some(with))?)))
        }
    }

    fn parse_name(&mut self) -> ParseResult<Name> {
        let tok = self.peek().ok_or_else(|| self.err("expected identifier"))?;
        match tok.kind {
            TokenKind::Word => {
                let tok = self.bump();
                Ok(Name::plain(
                    tok.text,
                    false,
                    Loc::new(tok.line, tok.col),
                    tok.leading,
                ))
            }
            TokenKind::QuotedIdent | TokenKind::StringLiteral => {
                let tok = self.bump();
                Ok(Name::plain(
                    tok.text,
                    true,
                    Loc::new(tok.line, tok.col),
                    tok.leading,
                ))
            }
            _ => Err(self.err("expected identifier")),
        }
    }

    fn parse_qualified_name(&mut self) -> ParseResult<QualifiedName> {
        let mut parts = vec![self.parse_name()?];
        while self.take_kind(TokenKind::Dot).is_some() {
            parts.push(self.parse_name()?);
        }
        if self.in_trigger
            && parts.len() >= 2
            && !parts[0].quoted
            && (parts[0].text.eq_ignore_ascii_case("NEW")
                || parts[0].text.eq_ignore_ascii_case("OLD"))
        {
            parts[0].force_upper = true;
        }
        Ok(QualifiedName { parts })
    }

    fn parse_create(&mut self) -> ParseResult<Statement> {
        self.expect_word("CREATE")?;
        if self.take_word("VIRTUAL").is_some() {
            return Ok(Statement::CreateVirtualTable(
                self.parse_create_virtual_table()?,
            ));
        }
        let temp_kw = if self.take_word("TEMP").is_some() {
            Some("TEMP")
        } else if self.take_word("TEMPORARY").is_some() {
            Some("TEMPORARY")
        } else {
            None
        };
        if self.take_word("TABLE").is_some() {
            return Ok(Statement::CreateTable(
                self.parse_create_table_rest(temp_kw)?,
            ));
        }
        if self.take_word("VIEW").is_some() {
            return Ok(Statement::CreateView(self.parse_create_view_rest(temp_kw)?));
        }
        if self.take_word("TRIGGER").is_some() {
            return Ok(Statement::CreateTrigger(
                self.parse_create_trigger_rest(temp_kw)?,
            ));
        }
        let unique = self.take_word("UNIQUE").is_some();
        if self.take_word("INDEX").is_some() {
            if temp_kw.is_some() {
                return Err(self.err("INDEX cannot be TEMP"));
            }
            return Ok(Statement::CreateIndex(
                self.parse_create_index_rest(unique)?,
            ));
        }
        Err(self.err("unsupported CREATE statement"))
    }

    fn parse_if_not_exists(&mut self) -> ParseResult<bool> {
        if self.take_word("IF").is_some() {
            self.expect_word("NOT")?;
            self.expect_word("EXISTS")?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn parse_create_table_rest(
        &mut self,
        temp_kw: Option<&'static str>,
    ) -> ParseResult<CreateTable> {
        let if_not_exists = self.parse_if_not_exists()?;
        let name = self.parse_qualified_name()?;
        if self.take_word("AS").is_some() {
            let query = self.parse_query(None)?;
            return Ok(CreateTable {
                temp_kw,
                if_not_exists,
                name,
                body: CreateTableBody::As(Box::new(query)),
            });
        }
        self.expect_kind(TokenKind::LParen, "'('")?;
        let mut items = Vec::new();
        while !self.is_kind(TokenKind::RParen) {
            if self.is_eof() {
                return Err(self.err("unclosed CREATE TABLE column list"));
            }
            let item = if self.is_table_constraint_start() {
                TableItem::Constraint(self.parse_table_constraint()?)
            } else {
                TableItem::Column(self.parse_column_def()?)
            };
            items.push(item);
            let prev_trailing = self.prev_trailing();
            match items.last_mut().unwrap() {
                TableItem::Column(c) => c.trailing.extend(prev_trailing),
                TableItem::Constraint(c) => c.trailing.extend(prev_trailing),
            }
            if let Some(comma) = self.take_kind(TokenKind::Comma) {
                match items.last_mut().unwrap() {
                    TableItem::Column(c) => c.trailing.extend(comma.trailing),
                    TableItem::Constraint(c) => c.trailing.extend(comma.trailing),
                }
            } else {
                break;
            }
        }
        let rparen = self.expect_kind(TokenKind::RParen, "')'")?;
        let mut options = Vec::new();
        if !self.is_eof() && !self.is_kind(TokenKind::Semi) && !self.is_end_keyword_in_trigger() {
            loop {
                if self.take_word("STRICT").is_some() {
                    options.push(TableOption::Strict);
                } else if self.take_word("WITHOUT").is_some() {
                    self.expect_word("ROWID")?;
                    options.push(TableOption::WithoutRowid);
                } else {
                    return Err(self.err("expected table option"));
                }
                if self.take_kind(TokenKind::Comma).is_none() {
                    break;
                }
            }
        }
        Ok(CreateTable {
            temp_kw,
            if_not_exists,
            name,
            body: CreateTableBody::Columns {
                items,
                rparen_leading: rparen.leading,
                options,
            },
        })
    }

    fn is_end_keyword_in_trigger(&self) -> bool {
        self.in_trigger && self.is_word("END")
    }

    fn parse_create_virtual_table(&mut self) -> ParseResult<CreateVirtualTable> {
        self.expect_word("TABLE")?;
        let if_not_exists = self.parse_if_not_exists()?;
        let name = self.parse_qualified_name()?;
        self.expect_word("USING")?;
        let module = self.parse_name()?;
        let args = if self.take_kind(TokenKind::LParen).is_some() {
            let mut groups: Vec<Vec<VirtualArgToken>> = Vec::new();
            let mut current: Vec<VirtualArgToken> = Vec::new();
            let mut depth = 0usize;
            while !self.is_eof() {
                if depth == 0 && self.is_kind(TokenKind::RParen) {
                    break;
                }
                let tok = self.bump();
                if tok.kind == TokenKind::LParen {
                    depth += 1;
                } else if tok.kind == TokenKind::RParen {
                    depth = depth.saturating_sub(1);
                } else if depth == 0 && tok.kind == TokenKind::Comma {
                    groups.push(std::mem::take(&mut current));
                    continue;
                }
                current.push(VirtualArgToken {
                    kind: tok.kind,
                    text: tok.text,
                    adjacent_prev: tok.adjacent_prev,
                });
            }
            if !current.is_empty() {
                groups.push(current);
            }
            self.expect_kind(TokenKind::RParen, "')'")?;
            Some(groups)
        } else {
            None
        };
        Ok(CreateVirtualTable {
            if_not_exists,
            name,
            module,
            args,
        })
    }

    fn parse_alter_table(&mut self) -> ParseResult<AlterTable> {
        self.expect_word("ALTER")?;
        self.expect_word("TABLE")?;
        let name = self.parse_qualified_name()?;
        let action = if self.take_word("RENAME").is_some() {
            if self.take_word("TO").is_some() {
                AlterAction::RenameTo(self.parse_name()?)
            } else {
                let has_column_kw = self.take_word("COLUMN").is_some();
                let old = self.parse_name()?;
                self.expect_word("TO")?;
                let new = self.parse_name()?;
                AlterAction::RenameColumn {
                    has_column_kw,
                    old,
                    new,
                }
            }
        } else if self.take_word("ADD").is_some() {
            let has_column_kw = self.take_word("COLUMN").is_some();
            let column = self.parse_column_def()?;
            AlterAction::AddColumn {
                has_column_kw,
                column,
            }
        } else if self.take_word("DROP").is_some() {
            let has_column_kw = self.take_word("COLUMN").is_some();
            let column = self.parse_name()?;
            AlterAction::DropColumn {
                has_column_kw,
                column,
            }
        } else {
            return Err(self.err("expected ALTER TABLE action"));
        };
        Ok(AlterTable { name, action })
    }

    fn parse_create_index_rest(&mut self, unique: bool) -> ParseResult<CreateIndex> {
        let if_not_exists = self.parse_if_not_exists()?;
        let name = self.parse_qualified_name()?;
        self.expect_word("ON")?;
        let table = self.parse_name()?;
        let columns = self.parse_indexed_column_list()?;
        let where_clause = if self.take_word("WHERE").is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        Ok(CreateIndex {
            unique,
            if_not_exists,
            name,
            table,
            columns,
            where_clause,
        })
    }

    fn parse_create_view_rest(&mut self, temp_kw: Option<&'static str>) -> ParseResult<CreateView> {
        let if_not_exists = self.parse_if_not_exists()?;
        let name = self.parse_qualified_name()?;
        let columns = if self.is_kind(TokenKind::LParen) {
            self.parse_name_list()?
        } else {
            Vec::new()
        };
        self.expect_word("AS")?;
        let query = self.parse_query(None)?;
        Ok(CreateView {
            temp_kw,
            if_not_exists,
            name,
            columns,
            query: Box::new(query),
        })
    }

    fn parse_create_trigger_rest(
        &mut self,
        temp_kw: Option<&'static str>,
    ) -> ParseResult<CreateTrigger> {
        let if_not_exists = self.parse_if_not_exists()?;
        let name = self.parse_qualified_name()?;
        let timing = if self.take_word("BEFORE").is_some() {
            Some("BEFORE")
        } else if self.take_word("AFTER").is_some() {
            Some("AFTER")
        } else if self.take_word("INSTEAD").is_some() {
            self.expect_word("OF")?;
            Some("INSTEAD OF")
        } else {
            None
        };
        let event = if self.take_word("DELETE").is_some() {
            TriggerEvent::Delete
        } else if self.take_word("INSERT").is_some() {
            TriggerEvent::Insert
        } else if self.take_word("UPDATE").is_some() {
            let mut cols = Vec::new();
            if self.take_word("OF").is_some() {
                loop {
                    cols.push(self.parse_name()?);
                    if self.take_kind(TokenKind::Comma).is_none() {
                        break;
                    }
                }
            }
            TriggerEvent::Update(cols)
        } else {
            return Err(self.err("expected DELETE, INSERT, or UPDATE"));
        };
        self.expect_word("ON")?;
        let table = self.parse_qualified_name()?;
        let for_each_row = if self.take_word("FOR").is_some() {
            self.expect_word("EACH")?;
            self.expect_word("ROW")?;
            true
        } else {
            false
        };
        let prev_in_trigger = self.in_trigger;
        self.in_trigger = true;
        let result = (|| -> ParseResult<_> {
            let when = if self.take_word("WHEN").is_some() {
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.expect_word("BEGIN")?;
            let mut body = Vec::new();
            while !self.is_eof() {
                while self.take_kind(TokenKind::Semi).is_some() {}
                if self.is_word("END") {
                    break;
                }
                let node = self.parse_stmt_node()?;
                body.push(node);
            }
            let end_tok = self.expect_word("END")?;
            Ok((when, body, end_tok.leading))
        })();
        self.in_trigger = prev_in_trigger;
        let (when, body, end_leading) = result?;
        Ok(CreateTrigger {
            temp_kw,
            if_not_exists,
            name,
            timing,
            event,
            table,
            for_each_row,
            when,
            body,
            end_leading,
        })
    }

    fn parse_drop(&mut self) -> ParseResult<DropStmt> {
        self.expect_word("DROP")?;
        let object = if self.take_word("TABLE").is_some() {
            "TABLE"
        } else if self.take_word("INDEX").is_some() {
            "INDEX"
        } else if self.take_word("VIEW").is_some() {
            "VIEW"
        } else if self.take_word("TRIGGER").is_some() {
            "TRIGGER"
        } else {
            return Err(self.err("expected TABLE, INDEX, VIEW, or TRIGGER"));
        };
        let if_exists = if self.take_word("IF").is_some() {
            self.expect_word("EXISTS")?;
            true
        } else {
            false
        };
        let name = self.parse_qualified_name()?;
        Ok(DropStmt {
            object,
            if_exists,
            name,
        })
    }

    fn parse_with_clause(&mut self) -> ParseResult<WithClause> {
        self.expect_word("WITH")?;
        let recursive = self.take_word("RECURSIVE").is_some();
        let mut ctes = Vec::new();
        loop {
            let leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
            let name = self.parse_name()?;
            let columns = if self.is_kind(TokenKind::LParen) {
                self.parse_name_list()?
            } else {
                Vec::new()
            };
            self.expect_word("AS")?;
            let materialized = if self.is_word("NOT") && self.is_word_at(1, "MATERIALIZED") {
                self.bump();
                self.bump();
                Some("NOT MATERIALIZED")
            } else if self.take_word("MATERIALIZED").is_some() {
                Some("MATERIALIZED")
            } else {
                None
            };
            let lparen = self.expect_kind(TokenKind::LParen, "'('")?;
            let query = self.parse_query(None)?;
            self.expect_kind(TokenKind::RParen, "')'")?;
            let mut trailing = self.prev_trailing();
            let has_comma = if let Some(comma) = self.take_kind(TokenKind::Comma) {
                trailing.extend(comma.trailing);
                true
            } else {
                false
            };
            ctes.push(Cte {
                name,
                columns,
                materialized,
                open_trailing: lparen.trailing,
                query,
                leading,
                trailing,
            });
            if !has_comma {
                break;
            }
        }
        Ok(WithClause { recursive, ctes })
    }

    fn parse_query(&mut self, pre_with: Option<WithClause>) -> ParseResult<Query> {
        let with = if pre_with.is_some() {
            pre_with
        } else if self.is_word("WITH") {
            Some(self.parse_with_clause()?)
        } else {
            None
        };
        let body = self.parse_select_core()?;
        let mut compounds = Vec::new();
        loop {
            let op = if self.take_word("UNION").is_some() {
                if self.take_word("ALL").is_some() {
                    CompoundOp::UnionAll
                } else {
                    CompoundOp::Union
                }
            } else if self.take_word("INTERSECT").is_some() {
                CompoundOp::Intersect
            } else if self.take_word("EXCEPT").is_some() {
                CompoundOp::Except
            } else {
                break;
            };
            compounds.push((op, self.parse_select_core()?));
        }
        let order_by_leading = if self.is_word("ORDER") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let order_by = self.parse_order_by()?;
        let limit_leading = if self.is_word("LIMIT") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let limit = self.parse_limit()?;
        Ok(Query {
            with,
            body,
            compounds,
            order_by_leading,
            order_by,
            limit_leading,
            limit,
        })
    }

    fn parse_select_core(&mut self) -> ParseResult<SelectCore> {
        if self.take_word("VALUES").is_some() {
            return Ok(SelectCore::Values(self.parse_values_rows()?));
        }
        self.expect_word("SELECT")?;
        let distinct = if self.take_word("DISTINCT").is_some() {
            Some("DISTINCT")
        } else if self.take_word("ALL").is_some() {
            Some("ALL")
        } else {
            None
        };
        let projection = self.parse_select_items()?;
        let from_leading = if self.is_word("FROM") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let from = if self.take_word("FROM").is_some() {
            Some(self.parse_from_clause()?)
        } else {
            None
        };
        let where_leading = if self.is_word("WHERE") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let where_clause = if self.take_word("WHERE").is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let group_by_leading = if self.is_word("GROUP") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut group_by = Vec::new();
        if self.take_word("GROUP").is_some() {
            self.expect_word("BY")?;
            loop {
                group_by.push(self.parse_expr()?);
                if self.take_kind(TokenKind::Comma).is_none() {
                    break;
                }
            }
        }
        let having_leading = if self.is_word("HAVING") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let having = if self.take_word("HAVING").is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let window_leading = if self.is_word("WINDOW") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut windows = Vec::new();
        if self.take_word("WINDOW").is_some() {
            loop {
                let name = self.parse_name()?;
                self.expect_word("AS")?;
                let spec = self.parse_window_spec()?;
                windows.push((name, spec));
                if self.take_kind(TokenKind::Comma).is_none() {
                    break;
                }
            }
        }
        Ok(SelectCore::Select(Box::new(SelectStmt {
            distinct,
            projection,
            from_leading,
            from,
            where_leading,
            where_clause,
            group_by_leading,
            group_by,
            having_leading,
            having,
            window_leading,
            windows,
        })))
    }

    fn parse_select_items(&mut self) -> ParseResult<Vec<SelectItem>> {
        let mut items = Vec::new();
        loop {
            let leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
            let kind = if self.take_kind(TokenKind::Star).is_some() {
                SelectItemKind::Star
            } else {
                let expr = self.parse_expr()?;
                // Handle t.* or schema.t.*
                if self.take_kind(TokenKind::Dot).is_some() {
                    self.expect_kind(TokenKind::Star, "'*'")?;
                    if let Expr::Ident(qname) = expr {
                        SelectItemKind::TableStar(qname)
                    } else {
                        return Err(self.err("expected table qualifier before '.*'"));
                    }
                } else {
                    let alias = self.parse_optional_alias()?;
                    SelectItemKind::Expr {
                        expr: Box::new(expr),
                        alias,
                    }
                }
            };
            let mut trailing = self.prev_trailing();
            if let Some(comma) = self.take_kind(TokenKind::Comma) {
                trailing.extend(comma.trailing);
                items.push(SelectItem {
                    kind,
                    leading,
                    trailing,
                });
            } else {
                items.push(SelectItem {
                    kind,
                    leading,
                    trailing,
                });
                break;
            }
        }
        Ok(items)
    }

    fn parse_optional_alias(&mut self) -> ParseResult<Option<(bool, Name)>> {
        if self.take_word("AS").is_some() {
            return Ok(Some((true, self.parse_name()?)));
        }
        if let Some(tok) = self.peek() {
            match tok.kind {
                TokenKind::Word if !is_reserved_alias(&tok.text) => {
                    return Ok(Some((false, self.parse_name()?)));
                }
                TokenKind::QuotedIdent | TokenKind::StringLiteral => {
                    return Ok(Some((false, self.parse_name()?)));
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn parse_from_clause(&mut self) -> ParseResult<FromClause> {
        let first = self.parse_table_factor()?;
        let mut joins = Vec::new();
        loop {
            let leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
            let op = if self.take_kind(TokenKind::Comma).is_some() {
                JoinOp::Comma
            } else if let Some(op) = self.parse_join_op()? {
                op
            } else {
                break;
            };
            let factor = self.parse_table_factor()?;
            let constraint = if matches!(op, JoinOp::Comma) {
                None
            } else if self.take_word("ON").is_some() {
                Some(JoinConstraint::On(self.parse_expr()?))
            } else if self.take_word("USING").is_some() {
                Some(JoinConstraint::Using(self.parse_name_list()?))
            } else {
                None
            };
            let trailing = self.prev_trailing();
            joins.push(JoinClause {
                op,
                factor,
                constraint,
                leading,
                trailing,
            });
        }
        Ok(FromClause { first, joins })
    }

    fn parse_join_op(&mut self) -> ParseResult<Option<JoinOp>> {
        let natural = self.take_word("NATURAL").is_some();
        let kind = if self.take_word("LEFT").is_some() {
            if self.take_word("OUTER").is_some() {
                Some("LEFT OUTER")
            } else {
                Some("LEFT")
            }
        } else if self.take_word("RIGHT").is_some() {
            if self.take_word("OUTER").is_some() {
                Some("RIGHT OUTER")
            } else {
                Some("RIGHT")
            }
        } else if self.take_word("FULL").is_some() {
            if self.take_word("OUTER").is_some() {
                Some("FULL OUTER")
            } else {
                Some("FULL")
            }
        } else if self.take_word("INNER").is_some() {
            Some("INNER")
        } else if self.take_word("CROSS").is_some() {
            Some("CROSS")
        } else {
            None
        };
        if !natural && kind.is_none() && !self.is_word("JOIN") {
            return Ok(None);
        }
        self.expect_word("JOIN")?;
        Ok(Some(JoinOp::Join { natural, kind }))
    }

    fn parse_table_factor(&mut self) -> ParseResult<TableFactor> {
        if self.take_kind(TokenKind::LParen).is_some() {
            if self.is_word("SELECT") || self.is_word("VALUES") || self.is_word("WITH") {
                let query = self.parse_query(None)?;
                self.expect_kind(TokenKind::RParen, "')'")?;
                let alias = self.parse_optional_alias()?;
                return Ok(TableFactor::Subquery {
                    query: Box::new(query),
                    alias,
                });
            }
            let inner = self.parse_from_clause()?;
            self.expect_kind(TokenKind::RParen, "')'")?;
            return Ok(TableFactor::Paren(Box::new(inner)));
        }
        let name = self.parse_qualified_name()?;
        if self.take_kind(TokenKind::LParen).is_some() {
            let mut args = Vec::new();
            while !self.is_kind(TokenKind::RParen) {
                args.push(self.parse_expr()?);
                if self.take_kind(TokenKind::Comma).is_none() {
                    break;
                }
            }
            self.expect_kind(TokenKind::RParen, "')'")?;
            let alias = self.parse_optional_alias()?;
            return Ok(TableFactor::TableFunc { name, args, alias });
        }
        let alias = self.parse_optional_alias()?;
        let indexed = self.parse_indexed_by()?;
        Ok(TableFactor::Table {
            name,
            alias,
            indexed,
        })
    }

    fn parse_indexed_by(&mut self) -> ParseResult<Option<IndexedBy>> {
        if self.take_word("INDEXED").is_some() {
            self.expect_word("BY")?;
            Ok(Some(IndexedBy::Index(self.parse_name()?)))
        } else if self.is_word("NOT") && self.is_word_at(1, "INDEXED") {
            self.bump();
            self.bump();
            Ok(Some(IndexedBy::NotIndexed))
        } else {
            Ok(None)
        }
    }

    fn parse_order_by(&mut self) -> ParseResult<Vec<IndexedColumn>> {
        if self.take_word("ORDER").is_none() {
            return Ok(Vec::new());
        }
        self.expect_word("BY")?;
        let mut cols = Vec::new();
        loop {
            cols.push(self.parse_indexed_column()?);
            if self.take_kind(TokenKind::Comma).is_none() {
                break;
            }
        }
        Ok(cols)
    }

    fn parse_limit(&mut self) -> ParseResult<Option<LimitClause>> {
        if self.take_word("LIMIT").is_none() {
            return Ok(None);
        }
        let limit = self.parse_expr()?;
        let offset = if self.take_word("OFFSET").is_some() {
            Some(OffsetKind::Offset(self.parse_expr()?))
        } else if self.take_kind(TokenKind::Comma).is_some() {
            Some(OffsetKind::Comma(self.parse_expr()?))
        } else {
            None
        };
        Ok(Some(LimitClause { limit, offset }))
    }

    fn parse_values_rows(&mut self) -> ParseResult<Vec<ValuesRow>> {
        let mut rows = Vec::new();
        loop {
            let leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
            self.expect_kind(TokenKind::LParen, "'('")?;
            let mut values = Vec::new();
            while !self.is_kind(TokenKind::RParen) {
                values.push(self.parse_expr()?);
                if self.take_kind(TokenKind::Comma).is_none() {
                    break;
                }
            }
            self.expect_kind(TokenKind::RParen, "')'")?;
            let mut trailing = self.prev_trailing();
            let has_comma = if let Some(comma) = self.take_kind(TokenKind::Comma) {
                trailing.extend(comma.trailing);
                true
            } else {
                false
            };
            rows.push(ValuesRow {
                values,
                leading,
                trailing,
            });
            if !has_comma {
                break;
            }
        }
        Ok(rows)
    }

    fn parse_insert(&mut self, with: Option<WithClause>) -> ParseResult<InsertStmt> {
        let verb = if self.take_word("REPLACE").is_some() {
            "REPLACE"
        } else {
            self.expect_word("INSERT")?;
            if self.take_word("OR").is_some() {
                if self.take_word("ABORT").is_some() {
                    "INSERT OR ABORT"
                } else if self.take_word("FAIL").is_some() {
                    "INSERT OR FAIL"
                } else if self.take_word("IGNORE").is_some() {
                    "INSERT OR IGNORE"
                } else if self.take_word("REPLACE").is_some() {
                    "INSERT OR REPLACE"
                } else if self.take_word("ROLLBACK").is_some() {
                    "INSERT OR ROLLBACK"
                } else {
                    return Err(self.err("expected conflict verb after INSERT OR"));
                }
            } else {
                "INSERT"
            }
        };
        self.expect_word("INTO")?;
        let target = self.parse_qualified_name()?;
        let alias = if self.take_word("AS").is_some() {
            Some(self.parse_name()?)
        } else {
            None
        };
        let columns = if self.is_kind(TokenKind::LParen) {
            self.parse_name_list()?
        } else {
            Vec::new()
        };
        let source = if self.take_word("VALUES").is_some() {
            InsertSource::Values(self.parse_values_rows()?)
        } else if self.take_word("DEFAULT").is_some() {
            self.expect_word("VALUES")?;
            InsertSource::DefaultValues
        } else {
            InsertSource::Query(Box::new(self.parse_query(None)?))
        };
        let mut on_conflicts = Vec::new();
        while self.is_word("ON") {
            let oc_leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
            self.bump();
            self.expect_word("CONFLICT")?;
            let (target_columns, target_where) = if self.is_kind(TokenKind::LParen) {
                let cols = self.parse_indexed_column_list()?;
                let tw = if self.take_word("WHERE").is_some() {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                (Some(cols), tw)
            } else {
                (None, None)
            };
            self.expect_word("DO")?;
            let action = if self.take_word("NOTHING").is_some() {
                ConflictAction::DoNothing
            } else {
                self.expect_word("UPDATE")?;
                self.expect_word("SET")?;
                let assignments = self.parse_assignments()?;
                let where_clause = if self.take_word("WHERE").is_some() {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                ConflictAction::DoUpdate {
                    assignments,
                    where_clause,
                }
            };
            on_conflicts.push(OnConflict {
                leading: oc_leading,
                target_columns,
                target_where,
                action,
            });
        }
        let returning_leading = if self.is_word("RETURNING") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let returning = if self.take_word("RETURNING").is_some() {
            self.parse_select_items()?
        } else {
            Vec::new()
        };
        Ok(InsertStmt {
            with,
            verb,
            target,
            alias,
            columns,
            source,
            on_conflicts,
            returning_leading,
            returning,
        })
    }

    fn parse_assignments(&mut self) -> ParseResult<Vec<Assignment>> {
        let mut items = Vec::new();
        loop {
            let leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
            let target = if self.is_kind(TokenKind::LParen) {
                AssignmentTarget::ColumnList(self.parse_name_list()?)
            } else {
                AssignmentTarget::Column(self.parse_name()?)
            };
            self.expect_kind(TokenKind::Eq, "'='")?;
            let value = self.parse_expr()?;
            let mut trailing = self.prev_trailing();
            let has_comma = if let Some(comma) = self.take_kind(TokenKind::Comma) {
                trailing.extend(comma.trailing);
                true
            } else {
                false
            };
            items.push(Assignment {
                target,
                value,
                leading,
                trailing,
            });
            if !has_comma {
                break;
            }
        }
        Ok(items)
    }

    fn parse_update(&mut self, with: Option<WithClause>) -> ParseResult<UpdateStmt> {
        self.expect_word("UPDATE")?;
        let or_action = if self.take_word("OR").is_some() {
            if self.take_word("ABORT").is_some() {
                Some("ABORT")
            } else if self.take_word("FAIL").is_some() {
                Some("FAIL")
            } else if self.take_word("IGNORE").is_some() {
                Some("IGNORE")
            } else if self.take_word("REPLACE").is_some() {
                Some("REPLACE")
            } else if self.take_word("ROLLBACK").is_some() {
                Some("ROLLBACK")
            } else {
                return Err(self.err("expected conflict verb after UPDATE OR"));
            }
        } else {
            None
        };
        let target = self.parse_table_factor()?;
        self.expect_word("SET")?;
        let assignments = self.parse_assignments()?;
        let from_leading = if self.is_word("FROM") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let from = if self.take_word("FROM").is_some() {
            Some(self.parse_from_clause()?)
        } else {
            None
        };
        let where_leading = if self.is_word("WHERE") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let where_clause = if self.take_word("WHERE").is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let returning_leading = if self.is_word("RETURNING") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let returning = if self.take_word("RETURNING").is_some() {
            self.parse_select_items()?
        } else {
            Vec::new()
        };
        let order_by_leading = if self.is_word("ORDER") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let order_by = self.parse_order_by()?;
        let limit_leading = if self.is_word("LIMIT") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let limit = self.parse_limit()?;
        Ok(UpdateStmt {
            with,
            or_action,
            target,
            assignments,
            from_leading,
            from,
            where_leading,
            where_clause,
            returning_leading,
            returning,
            order_by_leading,
            order_by,
            limit_leading,
            limit,
        })
    }

    fn parse_delete(&mut self, with: Option<WithClause>) -> ParseResult<DeleteStmt> {
        self.expect_word("DELETE")?;
        self.expect_word("FROM")?;
        let target = self.parse_table_factor()?;
        let where_leading = if self.is_word("WHERE") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let where_clause = if self.take_word("WHERE").is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let returning_leading = if self.is_word("RETURNING") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let returning = if self.take_word("RETURNING").is_some() {
            self.parse_select_items()?
        } else {
            Vec::new()
        };
        let order_by_leading = if self.is_word("ORDER") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let order_by = self.parse_order_by()?;
        let limit_leading = if self.is_word("LIMIT") {
            self.peek().map(|t| t.leading.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let limit = self.parse_limit()?;
        Ok(DeleteStmt {
            with,
            target,
            where_leading,
            where_clause,
            returning_leading,
            returning,
            order_by_leading,
            order_by,
            limit_leading,
            limit,
        })
    }

    fn parse_window_spec(&mut self) -> ParseResult<WindowSpec> {
        self.expect_kind(TokenKind::LParen, "'('")?;
        let base = if !self.is_kind(TokenKind::RParen)
            && !self.is_word("PARTITION")
            && !self.is_word("ORDER")
            && !self.is_word("RANGE")
            && !self.is_word("ROWS")
            && !self.is_word("GROUPS")
        {
            Some(self.parse_name()?)
        } else {
            None
        };
        let mut partition_by = Vec::new();
        if self.take_word("PARTITION").is_some() {
            self.expect_word("BY")?;
            loop {
                partition_by.push(self.parse_expr()?);
                if self.take_kind(TokenKind::Comma).is_none() {
                    break;
                }
            }
        }
        let order_by = self.parse_order_by()?;
        let frame = if self.is_word("RANGE") || self.is_word("ROWS") || self.is_word("GROUPS") {
            let kind = if self.take_word("RANGE").is_some() {
                "RANGE"
            } else if self.take_word("ROWS").is_some() {
                "ROWS"
            } else {
                self.bump();
                "GROUPS"
            };
            let (start, end) = if self.take_word("BETWEEN").is_some() {
                let start = self.parse_frame_bound()?;
                self.expect_word("AND")?;
                let end = self.parse_frame_bound()?;
                (start, Some(end))
            } else {
                (self.parse_frame_bound()?, None)
            };
            let exclude = if self.take_word("EXCLUDE").is_some() {
                if self.take_word("NO").is_some() {
                    self.expect_word("OTHERS")?;
                    Some("NO OTHERS")
                } else if self.take_word("CURRENT").is_some() {
                    self.expect_word("ROW")?;
                    Some("CURRENT ROW")
                } else if self.take_word("GROUP").is_some() {
                    Some("GROUP")
                } else if self.take_word("TIES").is_some() {
                    Some("TIES")
                } else {
                    return Err(self.err("expected EXCLUDE mode"));
                }
            } else {
                None
            };
            Some(WindowFrame {
                kind,
                start,
                end,
                exclude,
            })
        } else {
            None
        };
        self.expect_kind(TokenKind::RParen, "')'")?;
        Ok(WindowSpec {
            base,
            partition_by,
            order_by,
            frame,
        })
    }

    fn parse_frame_bound(&mut self) -> ParseResult<FrameBound> {
        if self.take_word("UNBOUNDED").is_some() {
            if self.take_word("PRECEDING").is_some() {
                Ok(FrameBound::UnboundedPreceding)
            } else {
                self.expect_word("FOLLOWING")?;
                Ok(FrameBound::UnboundedFollowing)
            }
        } else if self.take_word("CURRENT").is_some() {
            self.expect_word("ROW")?;
            Ok(FrameBound::CurrentRow)
        } else {
            let expr = self.parse_expr()?;
            if self.take_word("PRECEDING").is_some() {
                Ok(FrameBound::Preceding(expr))
            } else {
                self.expect_word("FOLLOWING")?;
                Ok(FrameBound::Following(expr))
            }
        }
    }

    fn is_table_constraint_start(&self) -> bool {
        if self.is_word("CONSTRAINT") {
            return true;
        }
        if self.is_word("PRIMARY") && self.is_word_at(1, "KEY") {
            return true;
        }
        if self.is_word("UNIQUE") && self.peek_at(1).is_some_and(|t| t.kind == TokenKind::LParen) {
            return true;
        }
        if self.is_word("CHECK") && self.peek_at(1).is_some_and(|t| t.kind == TokenKind::LParen) {
            return true;
        }
        if self.is_word("FOREIGN") && self.is_word_at(1, "KEY") {
            return true;
        }
        false
    }

    fn parse_column_def(&mut self) -> ParseResult<ColumnDef> {
        let name = self.parse_name()?;
        let leading = name.leading.clone();
        let data_type = if !self.is_eof()
            && !self.is_kind(TokenKind::Comma)
            && !self.is_kind(TokenKind::RParen)
            && !self.is_kind(TokenKind::Semi)
            && !self.is_end_keyword_in_trigger()
            && self.peek().is_some_and(|t| !is_constraint_start(t))
        {
            Some(self.parse_type_spec()?)
        } else {
            None
        };
        let mut constraints = Vec::new();
        while !self.is_eof()
            && !self.is_kind(TokenKind::Comma)
            && !self.is_kind(TokenKind::RParen)
            && !self.is_kind(TokenKind::Semi)
            && !self.is_end_keyword_in_trigger()
        {
            constraints.push(self.parse_column_constraint()?);
        }
        Ok(ColumnDef {
            name,
            data_type,
            constraints,
            leading,
            trailing: Vec::new(),
        })
    }

    fn parse_type_spec(&mut self) -> ParseResult<TypeSpec> {
        let first = self.peek().ok_or_else(|| self.err("expected data type"))?;
        let loc = Loc::new(first.line, first.col);
        let (name, quoted_name) = match first.kind {
            TokenKind::Word => {
                let mut words = vec![self.bump().text];
                while let Some(next) = self.peek() {
                    if next.kind == TokenKind::Word
                        && !is_constraint_start(next)
                        && is_multiword_type_continuation(&words, &next.text)
                    {
                        words.push(self.bump().text);
                    } else {
                        break;
                    }
                }
                let joined = words
                    .iter()
                    .map(|w| {
                        if BUILTIN_TYPES.iter().any(|t| w.eq_ignore_ascii_case(t)) {
                            w.to_ascii_uppercase()
                        } else {
                            w.to_ascii_lowercase()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                (joined, false)
            }
            TokenKind::QuotedIdent | TokenKind::StringLiteral => (self.bump().text, true),
            _ => return Err(self.err("expected data type")),
        };

        if !quoted_name && name == "ARRAY" && self.take_kind(TokenKind::Lt).is_some() {
            let elem = self.parse_type_spec()?;
            self.expect_kind(TokenKind::Gt, "'>'")?;
            let mut array_suffix_count = 0;
            while self.take_kind(TokenKind::EmptyBrackets).is_some() {
                array_suffix_count += 1;
            }
            return Ok(TypeSpec {
                name,
                quoted: false,
                loc,
                args: None,
                trailing_comma: false,
                array_element: Some(Box::new(elem)),
                array_suffix_count,
            });
        }

        let mut trailing_comma = false;
        let args = if self.take_kind(TokenKind::LParen).is_some() {
            let mut args = Vec::new();
            while !self.is_kind(TokenKind::RParen) {
                let arg_leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
                let expr = self.parse_expr()?;
                let mut arg_trailing = self.prev_trailing();
                let has_comma = if let Some(comma) = self.take_kind(TokenKind::Comma) {
                    arg_trailing.extend(comma.trailing);
                    true
                } else {
                    false
                };
                args.push(TypeArg::Expr {
                    expr,
                    leading: arg_leading,
                    trailing: arg_trailing,
                });
                if !has_comma {
                    break;
                }
                if self.is_kind(TokenKind::RParen) {
                    trailing_comma = true;
                }
            }
            self.expect_kind(TokenKind::RParen, "')'")?;
            Some(args)
        } else {
            None
        };

        let mut array_suffix_count = 0;
        while self.take_kind(TokenKind::EmptyBrackets).is_some() {
            array_suffix_count += 1;
        }

        Ok(TypeSpec {
            name,
            quoted: quoted_name,
            loc,
            args,
            trailing_comma,
            array_element: None,
            array_suffix_count,
        })
    }

    fn parse_on_conflict(&mut self) -> ParseResult<Option<&'static str>> {
        if self.take_word("ON").is_none() {
            return Ok(None);
        }
        self.expect_word("CONFLICT")?;
        for kw in ["ROLLBACK", "ABORT", "FAIL", "IGNORE", "REPLACE"] {
            if self.take_word(kw).is_some() {
                return Ok(Some(kw));
            }
        }
        Err(self.err("expected conflict clause"))
    }

    fn parse_column_constraint(&mut self) -> ParseResult<ColumnConstraint> {
        let loc = self
            .peek()
            .map(|t| Loc::new(t.line, t.col))
            .unwrap_or_default();
        let name = if self.take_word("CONSTRAINT").is_some() {
            Some(self.parse_name()?)
        } else {
            None
        };
        let kind = if self.take_word("PRIMARY").is_some() {
            self.expect_word("KEY")?;
            let order = if self.take_word("ASC").is_some() {
                Some("ASC")
            } else if self.take_word("DESC").is_some() {
                Some("DESC")
            } else {
                None
            };
            let on_conflict = self.parse_on_conflict()?;
            let autoincrement = self.take_word("AUTOINCREMENT").is_some();
            ColumnConstraintKind::PrimaryKey {
                order,
                on_conflict,
                autoincrement,
            }
        } else if self.take_word("NOT").is_some() {
            self.expect_word("NULL")?;
            ColumnConstraintKind::NotNull {
                on_conflict: self.parse_on_conflict()?,
            }
        } else if self.take_word("NULL").is_some() {
            ColumnConstraintKind::Null {
                on_conflict: self.parse_on_conflict()?,
            }
        } else if self.take_word("UNIQUE").is_some() {
            ColumnConstraintKind::Unique {
                on_conflict: self.parse_on_conflict()?,
            }
        } else if self.take_word("CHECK").is_some() {
            self.expect_kind(TokenKind::LParen, "'('")?;
            let expr = self.parse_expr()?;
            self.expect_kind(TokenKind::RParen, "')'")?;
            ColumnConstraintKind::Check(expr)
        } else if self.take_word("DEFAULT").is_some() {
            let expr = if self.take_kind(TokenKind::LParen).is_some() {
                let inner = self.parse_expr()?;
                self.expect_kind(TokenKind::RParen, "')'")?;
                Expr::Paren(Box::new(inner))
            } else if self.is_kind(TokenKind::Plus) || self.is_kind(TokenKind::Minus) {
                let tok = self.bump();
                let op = if tok.kind == TokenKind::Plus {
                    "+"
                } else {
                    "-"
                };
                let num = self.parse_primary()?;
                Expr::Unary {
                    op,
                    tight: true,
                    expr: Box::new(num),
                }
            } else {
                self.parse_primary()?
            };
            ColumnConstraintKind::Default(expr)
        } else if self.take_word("COLLATE").is_some() {
            ColumnConstraintKind::Collate(self.parse_name()?)
        } else if self.take_word("REFERENCES").is_some() {
            ColumnConstraintKind::References(self.parse_foreign_key_clause()?)
        } else if self.take_word("GENERATED").is_some() {
            self.expect_word("ALWAYS")?;
            self.expect_word("AS")?;
            self.expect_kind(TokenKind::LParen, "'('")?;
            let expr = self.parse_expr()?;
            self.expect_kind(TokenKind::RParen, "')'")?;
            let storage = if self.take_word("STORED").is_some() {
                Some("STORED")
            } else if self.take_word("VIRTUAL").is_some() {
                Some("VIRTUAL")
            } else {
                None
            };
            ColumnConstraintKind::Generated {
                has_prefix: true,
                expr,
                storage,
            }
        } else if self.take_word("AS").is_some() {
            self.expect_kind(TokenKind::LParen, "'('")?;
            let expr = self.parse_expr()?;
            self.expect_kind(TokenKind::RParen, "')'")?;
            let storage = if self.take_word("STORED").is_some() {
                Some("STORED")
            } else if self.take_word("VIRTUAL").is_some() {
                Some("VIRTUAL")
            } else {
                None
            };
            ColumnConstraintKind::Generated {
                has_prefix: false,
                expr,
                storage,
            }
        } else if self.take_word("READONLY").is_some() {
            ColumnConstraintKind::Readonly
        } else {
            return Err(self.err("expected column constraint"));
        };
        Ok(ColumnConstraint { name, loc, kind })
    }

    fn parse_table_constraint(&mut self) -> ParseResult<TableConstraint> {
        let loc = self
            .peek()
            .map(|t| Loc::new(t.line, t.col))
            .unwrap_or_default();
        let leading = self.peek().map(|t| t.leading.clone()).unwrap_or_default();
        let name = if self.take_word("CONSTRAINT").is_some() {
            Some(self.parse_name()?)
        } else {
            None
        };
        let kind = if self.take_word("PRIMARY").is_some() {
            self.expect_word("KEY")?;
            let columns = self.parse_indexed_column_list()?;
            let on_conflict = self.parse_on_conflict()?;
            TableConstraintKind::PrimaryKey {
                columns,
                on_conflict,
            }
        } else if self.take_word("UNIQUE").is_some() {
            let columns = self.parse_indexed_column_list()?;
            let on_conflict = self.parse_on_conflict()?;
            TableConstraintKind::Unique {
                columns,
                on_conflict,
            }
        } else if self.take_word("CHECK").is_some() {
            self.expect_kind(TokenKind::LParen, "'('")?;
            let expr = self.parse_expr()?;
            self.expect_kind(TokenKind::RParen, "')'")?;
            TableConstraintKind::Check(expr)
        } else if self.take_word("FOREIGN").is_some() {
            self.expect_word("KEY")?;
            let columns = self.parse_name_list()?;
            self.expect_word("REFERENCES")?;
            let references = self.parse_foreign_key_clause()?;
            TableConstraintKind::ForeignKey {
                columns,
                references,
            }
        } else {
            return Err(self.err("expected table constraint"));
        };
        Ok(TableConstraint {
            name,
            loc,
            kind,
            leading,
            trailing: Vec::new(),
        })
    }

    fn parse_name_list(&mut self) -> ParseResult<Vec<Name>> {
        self.expect_kind(TokenKind::LParen, "'('")?;
        let mut names = Vec::new();
        while !self.is_kind(TokenKind::RParen) {
            names.push(self.parse_name()?);
            if self.take_kind(TokenKind::Comma).is_none() {
                break;
            }
        }
        self.expect_kind(TokenKind::RParen, "')'")?;
        Ok(names)
    }

    fn parse_indexed_column(&mut self) -> ParseResult<IndexedColumn> {
        let expr = self.parse_expr()?;
        let collate = if self.take_word("COLLATE").is_some() {
            Some(self.parse_name()?)
        } else {
            None
        };
        let order = if self.take_word("ASC").is_some() {
            Some("ASC")
        } else if self.take_word("DESC").is_some() {
            Some("DESC")
        } else {
            None
        };
        let nulls = if self.take_word("NULLS").is_some() {
            if self.take_word("FIRST").is_some() {
                Some("FIRST")
            } else {
                self.expect_word("LAST")?;
                Some("LAST")
            }
        } else {
            None
        };
        Ok(IndexedColumn {
            expr,
            collate,
            order,
            nulls,
        })
    }

    fn parse_indexed_column_list(&mut self) -> ParseResult<Vec<IndexedColumn>> {
        self.expect_kind(TokenKind::LParen, "'('")?;
        let mut cols = Vec::new();
        while !self.is_kind(TokenKind::RParen) {
            cols.push(self.parse_indexed_column()?);
            if self.take_kind(TokenKind::Comma).is_none() {
                break;
            }
        }
        self.expect_kind(TokenKind::RParen, "')'")?;
        Ok(cols)
    }

    fn parse_foreign_key_clause(&mut self) -> ParseResult<ForeignKeyClause> {
        let table = self.parse_name()?;
        let columns = if self.is_kind(TokenKind::LParen) {
            self.parse_name_list()?
        } else {
            Vec::new()
        };
        let mut actions = Vec::new();
        loop {
            if self.take_word("ON").is_some() {
                if self.take_word("DELETE").is_some() {
                    actions.push(FkAction::OnDelete(self.parse_fk_action()?));
                } else {
                    self.expect_word("UPDATE")?;
                    actions.push(FkAction::OnUpdate(self.parse_fk_action()?));
                }
            } else if self.take_word("MATCH").is_some() {
                actions.push(FkAction::Match(self.parse_name()?));
            } else {
                break;
            }
        }
        let deferrable = if self.is_word("NOT") && self.is_word_at(1, "DEFERRABLE") {
            self.bump();
            self.bump();
            let initially = self.parse_initially()?;
            Some(Deferrable {
                not: true,
                initially,
            })
        } else if self.take_word("DEFERRABLE").is_some() {
            let initially = self.parse_initially()?;
            Some(Deferrable {
                not: false,
                initially,
            })
        } else {
            None
        };
        Ok(ForeignKeyClause {
            table,
            columns,
            actions,
            deferrable,
        })
    }

    fn parse_fk_action(&mut self) -> ParseResult<&'static str> {
        if self.take_word("SET").is_some() {
            if self.take_word("NULL").is_some() {
                Ok("SET NULL")
            } else {
                self.expect_word("DEFAULT")?;
                Ok("SET DEFAULT")
            }
        } else if self.take_word("CASCADE").is_some() {
            Ok("CASCADE")
        } else if self.take_word("RESTRICT").is_some() {
            Ok("RESTRICT")
        } else if self.take_word("NO").is_some() {
            self.expect_word("ACTION")?;
            Ok("NO ACTION")
        } else {
            Err(self.err("expected referential action"))
        }
    }

    fn parse_initially(&mut self) -> ParseResult<Option<&'static str>> {
        if self.take_word("INITIALLY").is_none() {
            return Ok(None);
        }
        if self.take_word("DEFERRED").is_some() {
            Ok(Some("DEFERRED"))
        } else {
            self.expect_word("IMMEDIATE")?;
            Ok(Some("IMMEDIATE"))
        }
    }

    fn parse_expr(&mut self) -> ParseResult<Expr> {
        self.parse_expr_bp(0)
    }

    fn parse_expr_bp(&mut self, min_bp: u8) -> ParseResult<Expr> {
        let mut lhs = self.parse_prefix()?;
        loop {
            if self.peek().is_some() {
                if self.is_word("COLLATE") && 90 >= min_bp {
                    self.bump();
                    let collation = self.parse_name()?;
                    lhs = Expr::Collate {
                        expr: Box::new(lhs),
                        collation,
                    };
                    continue;
                }
                if self.is_word("ISNULL") && 30 >= min_bp {
                    self.bump();
                    lhs = Expr::NullCheck {
                        expr: Box::new(lhs),
                        op: "ISNULL",
                    };
                    continue;
                }
                if self.is_word("NOTNULL") && 30 >= min_bp {
                    self.bump();
                    lhs = Expr::NullCheck {
                        expr: Box::new(lhs),
                        op: "NOTNULL",
                    };
                    continue;
                }
                if self.is_word("NOT") && self.is_word_at(1, "NULL") && 30 >= min_bp {
                    self.bump();
                    self.bump();
                    lhs = Expr::NullCheck {
                        expr: Box::new(lhs),
                        op: "NOT NULL",
                    };
                    continue;
                }
                let is_not = self.is_word("NOT");
                let op_idx = usize::from(is_not);
                if (self.is_word_at(op_idx, "BETWEEN")) && 35 >= min_bp {
                    if is_not {
                        self.bump();
                    }
                    self.bump();
                    let low = self.parse_expr_bp(36)?;
                    self.expect_word("AND")?;
                    let high = self.parse_expr_bp(36)?;
                    lhs = Expr::Between {
                        expr: Box::new(lhs),
                        not: is_not,
                        low: Box::new(low),
                        high: Box::new(high),
                    };
                    continue;
                }
                let like_op = ["LIKE", "GLOB", "MATCH", "REGEXP"]
                    .into_iter()
                    .find(|kw| self.is_word_at(op_idx, kw));
                if let Some(op) = like_op
                    && 35 >= min_bp
                {
                    if is_not {
                        self.bump();
                    }
                    self.bump();
                    let pattern = self.parse_expr_bp(36)?;
                    let escape = if self.take_word("ESCAPE").is_some() {
                        Some(Box::new(self.parse_expr_bp(36)?))
                    } else {
                        None
                    };
                    lhs = Expr::Like {
                        expr: Box::new(lhs),
                        not: is_not,
                        op,
                        pattern: Box::new(pattern),
                        escape,
                    };
                    continue;
                }
                if self.is_word_at(op_idx, "IN") && 35 >= min_bp {
                    if is_not {
                        self.bump();
                    }
                    self.bump();
                    let target = if self.take_kind(TokenKind::LParen).is_some() {
                        if self.is_word("SELECT") || self.is_word("VALUES") || self.is_word("WITH")
                        {
                            let q = self.parse_query(None)?;
                            self.expect_kind(TokenKind::RParen, "')'")?;
                            InTarget::Query(Box::new(q))
                        } else {
                            let mut list = Vec::new();
                            while !self.is_kind(TokenKind::RParen) {
                                list.push(self.parse_expr()?);
                                if self.take_kind(TokenKind::Comma).is_none() {
                                    break;
                                }
                            }
                            self.expect_kind(TokenKind::RParen, "')'")?;
                            InTarget::List(list)
                        }
                    } else {
                        InTarget::Table(self.parse_qualified_name()?)
                    };
                    lhs = Expr::In {
                        expr: Box::new(lhs),
                        not: is_not,
                        target,
                    };
                    continue;
                }
                if self.is_word("IS") && 30 >= min_bp {
                    self.bump();
                    let not = self.take_word("NOT").is_some();
                    let distinct_from = if self.take_word("DISTINCT").is_some() {
                        self.expect_word("FROM")?;
                        true
                    } else {
                        false
                    };
                    let right = self.parse_expr_bp(31)?;
                    lhs = Expr::Is {
                        expr: Box::new(lhs),
                        not,
                        distinct_from,
                        right: Box::new(right),
                    };
                    continue;
                }
            }

            let Some((op, l_bp, r_bp)) = self.infix_op() else {
                break;
            };
            if l_bp < min_bp {
                break;
            }
            let op_tok = self.bump();
            let op_loc = Loc::new(op_tok.line, op_tok.col);
            let rhs = self.parse_expr_bp(r_bp)?;
            lhs = Expr::Binary {
                left: Box::new(lhs),
                op,
                op_loc,
                right: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn infix_op(&self) -> Option<(String, u8, u8)> {
        let tok = self.peek()?;
        Some(match tok.kind {
            TokenKind::Word if tok.text.eq_ignore_ascii_case("OR") => ("OR".into(), 10, 11),
            TokenKind::Word if tok.text.eq_ignore_ascii_case("AND") => ("AND".into(), 20, 21),
            TokenKind::Eq => ("=".into(), 30, 31),
            TokenKind::EqEq => ("==".into(), 30, 31),
            TokenKind::NotEq => (tok.text.clone(), 30, 31),
            TokenKind::Lt => ("<".into(), 35, 36),
            TokenKind::LtEq => ("<=".into(), 35, 36),
            TokenKind::Gt => (">".into(), 35, 36),
            TokenKind::GtEq => (">=".into(), 35, 36),
            TokenKind::Pipe => ("|".into(), 40, 41),
            TokenKind::Amp => ("&".into(), 45, 46),
            TokenKind::Shl => ("<<".into(), 45, 46),
            TokenKind::Shr => (">>".into(), 45, 46),
            TokenKind::Plus => ("+".into(), 50, 51),
            TokenKind::Minus => ("-".into(), 50, 51),
            TokenKind::Star => ("*".into(), 60, 61),
            TokenKind::Slash => ("/".into(), 60, 61),
            TokenKind::Percent => ("%".into(), 60, 61),
            TokenKind::Concat => ("||".into(), 70, 71),
            TokenKind::Arrow => ("->".into(), 70, 71),
            TokenKind::ArrowText => ("->>".into(), 70, 71),
            _ => return None,
        })
    }

    fn parse_prefix(&mut self) -> ParseResult<Expr> {
        let tok = self.peek().ok_or_else(|| self.err("expected expression"))?;
        match tok.kind {
            TokenKind::Plus => {
                self.bump();
                Ok(Expr::Unary {
                    op: "+",
                    tight: true,
                    expr: Box::new(self.parse_expr_bp(80)?),
                })
            }
            TokenKind::Minus => {
                self.bump();
                Ok(Expr::Unary {
                    op: "-",
                    tight: true,
                    expr: Box::new(self.parse_expr_bp(80)?),
                })
            }
            TokenKind::Tilde => {
                self.bump();
                Ok(Expr::Unary {
                    op: "~",
                    tight: true,
                    expr: Box::new(self.parse_expr_bp(80)?),
                })
            }
            TokenKind::Word
                if tok.text.eq_ignore_ascii_case("NOT")
                    && self.is_word_at(1, "EXISTS")
                    && self.peek_at(2).is_some_and(|n| n.kind == TokenKind::LParen) =>
            {
                self.bump();
                self.bump();
                self.expect_kind(TokenKind::LParen, "'('")?;
                let query = self.parse_query(None)?;
                self.expect_kind(TokenKind::RParen, "')'")?;
                Ok(Expr::Exists {
                    not: true,
                    query: Box::new(query),
                })
            }
            TokenKind::Word if tok.text.eq_ignore_ascii_case("NOT") => {
                self.bump();
                Ok(Expr::Unary {
                    op: "NOT",
                    tight: false,
                    expr: Box::new(self.parse_expr_bp(25)?),
                })
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> ParseResult<Expr> {
        let tok = self.peek().ok_or_else(|| self.err("expected expression"))?;
        match tok.kind {
            TokenKind::StringLiteral | TokenKind::BlobLiteral | TokenKind::Number => {
                let tok = self.bump();
                let kind = match tok.kind {
                    TokenKind::StringLiteral => LiteralKind::String,
                    TokenKind::BlobLiteral => LiteralKind::Blob,
                    _ => LiteralKind::Number,
                };
                Ok(Expr::Literal {
                    text: tok.text,
                    kind,
                })
            }
            TokenKind::Param => {
                let tok = self.bump();
                Ok(Expr::Param { text: tok.text })
            }
            TokenKind::LParen => {
                self.bump();
                if self.is_word("SELECT") || self.is_word("VALUES") || self.is_word("WITH") {
                    let query = self.parse_query(None)?;
                    self.expect_kind(TokenKind::RParen, "')'")?;
                    return Ok(Expr::Subquery(Box::new(query)));
                }
                let first = self.parse_expr()?;
                if self.take_kind(TokenKind::Comma).is_some() {
                    let mut items = vec![first];
                    while !self.is_kind(TokenKind::RParen) {
                        items.push(self.parse_expr()?);
                        if self.take_kind(TokenKind::Comma).is_none() {
                            break;
                        }
                    }
                    self.expect_kind(TokenKind::RParen, "')'")?;
                    Ok(Expr::Tuple(items))
                } else {
                    self.expect_kind(TokenKind::RParen, "')'")?;
                    Ok(Expr::Paren(Box::new(first)))
                }
            }
            TokenKind::Word if tok.text.eq_ignore_ascii_case("CASE") => {
                self.bump();
                let operand = if !self.is_word("WHEN") {
                    Some(Box::new(self.parse_expr()?))
                } else {
                    None
                };
                let mut whens = Vec::new();
                while self.take_word("WHEN").is_some() {
                    let cond = self.parse_expr()?;
                    self.expect_word("THEN")?;
                    let val = self.parse_expr()?;
                    whens.push((cond, val));
                }
                let else_expr = if self.take_word("ELSE").is_some() {
                    Some(Box::new(self.parse_expr()?))
                } else {
                    None
                };
                self.expect_word("END")?;
                Ok(Expr::Case {
                    operand,
                    whens,
                    else_expr,
                })
            }
            TokenKind::Word
                if tok.text.eq_ignore_ascii_case("EXISTS")
                    && self.peek_at(1).is_some_and(|n| n.kind == TokenKind::LParen) =>
            {
                self.bump();
                self.expect_kind(TokenKind::LParen, "'('")?;
                let query = self.parse_query(None)?;
                self.expect_kind(TokenKind::RParen, "')'")?;
                Ok(Expr::Exists {
                    not: false,
                    query: Box::new(query),
                })
            }
            TokenKind::Word
                if tok.text.eq_ignore_ascii_case("RAISE")
                    && self.peek_at(1).is_some_and(|n| n.kind == TokenKind::LParen) =>
            {
                self.bump();
                self.expect_kind(TokenKind::LParen, "'('")?;
                let action = ["IGNORE", "ROLLBACK", "ABORT", "FAIL"]
                    .into_iter()
                    .find(|kw| self.take_word(kw).is_some())
                    .ok_or_else(|| self.err("expected RAISE action"))?;
                let message = if action != "IGNORE" {
                    self.expect_kind(TokenKind::Comma, "','")?;
                    Some(Box::new(self.parse_expr()?))
                } else {
                    None
                };
                self.expect_kind(TokenKind::RParen, "')'")?;
                Ok(Expr::Raise { action, message })
            }
            TokenKind::Word
                if [
                    "NULL",
                    "TRUE",
                    "FALSE",
                    "CURRENT_TIME",
                    "CURRENT_DATE",
                    "CURRENT_TIMESTAMP",
                ]
                .iter()
                .any(|kw| tok.text.eq_ignore_ascii_case(kw))
                    && self.peek_at(1).is_none_or(|n| {
                        n.kind != TokenKind::LParen && n.kind != TokenKind::Dot
                    }) =>
            {
                let tok = self.bump();
                Ok(Expr::Literal {
                    text: tok.text.to_ascii_uppercase(),
                    kind: LiteralKind::Keyword,
                })
            }
            TokenKind::Word
                if tok.text.eq_ignore_ascii_case("CAST")
                    && self.peek_at(1).is_some_and(|n| n.kind == TokenKind::LParen) =>
            {
                let cast_tok = self.bump();
                let loc = Loc::new(cast_tok.line, cast_tok.col);
                self.expect_kind(TokenKind::LParen, "'('")?;
                let expr = self.parse_expr()?;
                self.expect_word("AS")?;
                let data_type = self.parse_type_spec()?;
                self.expect_kind(TokenKind::RParen, "')'")?;
                Ok(Expr::Cast {
                    expr: Box::new(expr),
                    data_type,
                    loc,
                })
            }
            TokenKind::Word | TokenKind::QuotedIdent => {
                if tok.kind == TokenKind::Word
                    && STRICTLY_RESERVED_EXPR_KEYWORDS
                        .iter()
                        .any(|kw| tok.text.eq_ignore_ascii_case(kw))
                {
                    return Err(self.err("expected expression"));
                }
                let name = self.parse_qualified_name()?;
                if self.take_kind(TokenKind::LParen).is_some() {
                    let distinct = self.take_word("DISTINCT").is_some();
                    let mut star = false;
                    let mut args = Vec::new();
                    if self.take_kind(TokenKind::Star).is_some() {
                        star = true;
                    } else if !self.is_kind(TokenKind::RParen) {
                        loop {
                            args.push(self.parse_expr()?);
                            if self.take_kind(TokenKind::Comma).is_none() {
                                break;
                            }
                        }
                    }
                    let order_by = self.parse_order_by()?;
                    self.expect_kind(TokenKind::RParen, "')'")?;
                    let filter = if self.take_word("FILTER").is_some() {
                        self.expect_kind(TokenKind::LParen, "'('")?;
                        self.expect_word("WHERE")?;
                        let expr = self.parse_expr()?;
                        self.expect_kind(TokenKind::RParen, "')'")?;
                        Some(Box::new(expr))
                    } else {
                        None
                    };
                    let over = if self.take_word("OVER").is_some() {
                        if self.is_kind(TokenKind::LParen) {
                            Some(WindowRef::Spec(Box::new(self.parse_window_spec()?)))
                        } else {
                            Some(WindowRef::Name(self.parse_name()?))
                        }
                    } else {
                        None
                    };
                    Ok(Expr::FunctionCall {
                        name,
                        distinct,
                        star,
                        args,
                        order_by,
                        filter,
                        over,
                    })
                } else {
                    Ok(Expr::Ident(name))
                }
            }
            _ => Err(self.err("expected expression")),
        }
    }
}
