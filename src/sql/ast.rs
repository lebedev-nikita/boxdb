use super::lexer::{Loc, TokenKind, Trivia};

/// Remove SQL single-quote delimiters and unescape doubled quotes (`''` -> `'`).
pub fn unquote_string_literal(raw: &str) -> Option<String> {
    let inner = raw.strip_prefix('\'')?.strip_suffix('\'')?;
    Some(inner.replace("''", "'"))
}

/// Remove identifier quotes (`"..."`, `` `...` ``, `[...]`, or `'...'`) and unescape doubled delimiters.
pub fn unquote_ident(raw: &str) -> String {
    if let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return inner.replace("\"\"", "\"");
    }
    if let Some(inner) = raw.strip_prefix('`').and_then(|s| s.strip_suffix('`')) {
        return inner.replace("``", "`");
    }
    if let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return inner.to_owned();
    }
    if let Some(inner) = unquote_string_literal(raw) {
        return inner;
    }
    raw.to_owned()
}

#[derive(Clone, Debug)]
pub struct Name {
    pub text: String,
    pub quoted: bool,
    pub force_upper: bool,
    pub loc: Loc,
    pub leading: Vec<Trivia>,
}

impl Name {
    pub fn plain(text: String, quoted: bool, loc: Loc, leading: Vec<Trivia>) -> Self {
        Self {
            text,
            quoted,
            force_upper: false,
            loc,
            leading,
        }
    }

    pub fn unquoted(&self) -> String {
        if self.quoted {
            unquote_ident(&self.text)
        } else {
            self.text.clone()
        }
    }

    pub fn eq_ident(&self, other: &str) -> bool {
        self.unquoted().eq_ignore_ascii_case(other)
    }
}

#[derive(Clone, Debug)]
pub struct QualifiedName {
    pub parts: Vec<Name>,
}

impl QualifiedName {
    pub fn loc(&self) -> Loc {
        self.parts.first().map(|p| p.loc).unwrap_or_default()
    }

    pub fn last_unquoted(&self) -> String {
        self.parts.last().map(Name::unquoted).unwrap_or_default()
    }

    pub fn schema_unquoted(&self) -> Option<String> {
        if self.parts.len() >= 2 {
            Some(self.parts[0].unquoted())
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct TypeSpec {
    pub name: String,
    pub quoted: bool,
    pub loc: Loc,
    pub args: Option<Vec<TypeArg>>,
    pub trailing_comma: bool,
    pub array_element: Option<Box<TypeSpec>>,
    pub array_suffix_count: usize,
}

#[derive(Clone, Debug)]
pub enum TypeArg {
    Expr {
        expr: Expr,
        leading: Vec<Trivia>,
        trailing: Vec<Trivia>,
    },
}

#[derive(Clone, Debug)]
pub struct Document {
    pub statements: Vec<StmtNode>,
    pub eof_trivia: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub struct StmtNode {
    pub stmt: Statement,
    pub loc: Loc,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub enum Statement {
    CreateTable(CreateTable),
    CreateVirtualTable(CreateVirtualTable),
    AlterTable(AlterTable),
    CreateIndex(CreateIndex),
    CreateView(CreateView),
    CreateTrigger(CreateTrigger),
    Drop(DropStmt),
    Query(Box<Query>),
    Insert(Box<InsertStmt>),
    Update(Box<UpdateStmt>),
    Delete(Box<DeleteStmt>),
    Begin {
        mode: Option<&'static str>,
        has_transaction: bool,
    },
    Commit {
        keyword: &'static str,
        has_transaction: bool,
    },
    Rollback {
        has_transaction: bool,
        has_savepoint_kw: bool,
        to: Option<Name>,
    },
    Savepoint(Name),
    Release {
        has_savepoint_kw: bool,
        name: Name,
    },
    Pragma {
        name: QualifiedName,
        value: PragmaValue,
    },
    Vacuum {
        schema: Option<Name>,
        into: Option<Expr>,
    },
    Attach {
        has_database_kw: bool,
        expr: Expr,
        schema: Name,
    },
    Detach {
        has_database_kw: bool,
        schema: Name,
    },
    Analyze(Option<QualifiedName>),
    Reindex(Option<QualifiedName>),
    Explain {
        query_plan: bool,
        stmt: Box<Statement>,
    },
}

#[derive(Clone, Debug)]
pub enum PragmaValue {
    None,
    Eq(PragmaArg),
    Call(PragmaArg),
}

#[derive(Clone, Debug)]
pub enum PragmaArg {
    Keyword(&'static str),
    RawWord(String),
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub struct CreateTable {
    pub temp_kw: Option<&'static str>,
    pub if_not_exists: bool,
    pub name: QualifiedName,
    pub body: CreateTableBody,
}

#[derive(Clone, Debug)]
pub enum CreateTableBody {
    Columns {
        items: Vec<TableItem>,
        rparen_leading: Vec<Trivia>,
        options: Vec<TableOption>,
    },
    As(Box<Query>),
}

#[derive(Clone, Debug)]
pub enum TableOption {
    Strict,
    WithoutRowid,
}

#[derive(Clone, Debug)]
pub enum TableItem {
    Column(ColumnDef),
    Constraint(TableConstraint),
}

#[derive(Clone, Debug)]
pub struct ColumnDef {
    pub name: Name,
    pub data_type: Option<TypeSpec>,
    pub constraints: Vec<ColumnConstraint>,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub struct ColumnConstraint {
    pub name: Option<Name>,
    pub loc: Loc,
    pub kind: ColumnConstraintKind,
}

#[derive(Clone, Debug)]
pub enum ColumnConstraintKind {
    PrimaryKey {
        order: Option<&'static str>,
        on_conflict: Option<&'static str>,
        autoincrement: bool,
    },
    NotNull {
        on_conflict: Option<&'static str>,
    },
    Null {
        on_conflict: Option<&'static str>,
    },
    Unique {
        on_conflict: Option<&'static str>,
    },
    Check(Expr),
    Default(Expr),
    Collate(Name),
    References(ForeignKeyClause),
    Generated {
        has_prefix: bool,
        expr: Expr,
        storage: Option<&'static str>,
    },
    Readonly,
}

#[derive(Clone, Debug)]
pub struct TableConstraint {
    pub name: Option<Name>,
    pub loc: Loc,
    pub kind: TableConstraintKind,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub enum TableConstraintKind {
    PrimaryKey {
        columns: Vec<IndexedColumn>,
        on_conflict: Option<&'static str>,
    },
    Unique {
        columns: Vec<IndexedColumn>,
        on_conflict: Option<&'static str>,
    },
    Check(Expr),
    ForeignKey {
        columns: Vec<Name>,
        references: ForeignKeyClause,
    },
}

#[derive(Clone, Debug)]
pub struct VirtualArgToken {
    pub kind: TokenKind,
    pub text: String,
    pub adjacent_prev: bool,
}

#[derive(Clone, Debug)]
pub struct CreateVirtualTable {
    pub if_not_exists: bool,
    pub name: QualifiedName,
    pub module: Name,
    pub args: Option<Vec<Vec<VirtualArgToken>>>,
}

#[derive(Clone, Debug)]
pub struct AlterTable {
    pub name: QualifiedName,
    pub action: AlterAction,
}

#[derive(Clone, Debug)]
pub enum AlterAction {
    RenameTo(Name),
    RenameColumn {
        has_column_kw: bool,
        old: Name,
        new: Name,
    },
    AddColumn {
        has_column_kw: bool,
        column: ColumnDef,
    },
    DropColumn {
        has_column_kw: bool,
        column: Name,
    },
}

#[derive(Clone, Debug)]
pub struct CreateIndex {
    pub unique: bool,
    pub if_not_exists: bool,
    pub name: QualifiedName,
    pub table: Name,
    pub columns: Vec<IndexedColumn>,
    pub where_clause: Option<Expr>,
}

#[derive(Clone, Debug)]
pub struct CreateView {
    pub temp_kw: Option<&'static str>,
    pub if_not_exists: bool,
    pub name: QualifiedName,
    pub columns: Vec<Name>,
    pub query: Box<Query>,
}

#[derive(Clone, Debug)]
pub struct CreateTrigger {
    pub temp_kw: Option<&'static str>,
    pub if_not_exists: bool,
    pub name: QualifiedName,
    pub timing: Option<&'static str>,
    pub event: TriggerEvent,
    pub table: QualifiedName,
    pub for_each_row: bool,
    pub when: Option<Expr>,
    pub body: Vec<StmtNode>,
    pub end_leading: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub enum TriggerEvent {
    Delete,
    Insert,
    Update(Vec<Name>),
}

#[derive(Clone, Debug)]
pub struct DropStmt {
    pub object: &'static str,
    pub if_exists: bool,
    pub name: QualifiedName,
}

#[derive(Clone, Debug)]
pub struct IndexedColumn {
    pub expr: Expr,
    pub collate: Option<Name>,
    pub order: Option<&'static str>,
    pub nulls: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub struct ForeignKeyClause {
    pub table: Name,
    pub columns: Vec<Name>,
    pub actions: Vec<FkAction>,
    pub deferrable: Option<Deferrable>,
}

#[derive(Clone, Debug)]
pub enum FkAction {
    OnDelete(&'static str),
    OnUpdate(&'static str),
    Match(Name),
}

#[derive(Clone, Debug)]
pub struct Deferrable {
    pub not: bool,
    pub initially: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub struct Query {
    pub with: Option<WithClause>,
    pub body: SelectCore,
    pub compounds: Vec<(CompoundOp, SelectCore)>,
    pub order_by_leading: Vec<Trivia>,
    pub order_by: Vec<IndexedColumn>,
    pub limit_leading: Vec<Trivia>,
    pub limit: Option<LimitClause>,
}

#[derive(Clone, Debug)]
pub struct WithClause {
    pub recursive: bool,
    pub ctes: Vec<Cte>,
}

#[derive(Clone, Debug)]
pub struct Cte {
    pub name: Name,
    pub columns: Vec<Name>,
    pub materialized: Option<&'static str>,
    pub open_trailing: Vec<Trivia>,
    pub query: Query,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompoundOp {
    Union,
    UnionAll,
    Intersect,
    Except,
}

#[derive(Clone, Debug)]
pub struct ValuesRow {
    pub values: Vec<Expr>,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub enum SelectCore {
    Select(Box<SelectStmt>),
    Values(Vec<ValuesRow>),
}

#[derive(Clone, Debug)]
pub struct SelectStmt {
    pub distinct: Option<&'static str>,
    pub projection: Vec<SelectItem>,
    pub from_leading: Vec<Trivia>,
    pub from: Option<FromClause>,
    pub where_leading: Vec<Trivia>,
    pub where_clause: Option<Expr>,
    pub group_by_leading: Vec<Trivia>,
    pub group_by: Vec<Expr>,
    pub having_leading: Vec<Trivia>,
    pub having: Option<Expr>,
    pub window_leading: Vec<Trivia>,
    pub windows: Vec<(Name, WindowSpec)>,
}

#[derive(Clone, Debug)]
pub struct SelectItem {
    pub kind: SelectItemKind,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

impl SelectItem {
    pub fn has_comments(&self) -> bool {
        self.leading
            .iter()
            .chain(&self.trailing)
            .any(|t| !matches!(t, Trivia::BlankLine))
    }
}

#[derive(Clone, Debug)]
pub enum SelectItemKind {
    Star,
    TableStar(QualifiedName),
    Expr {
        expr: Box<Expr>,
        alias: Option<(bool, Name)>,
    },
}

#[derive(Clone, Debug)]
pub struct FromClause {
    pub first: TableFactor,
    pub joins: Vec<JoinClause>,
}

#[derive(Clone, Debug)]
pub enum TableFactor {
    Table {
        name: QualifiedName,
        alias: Option<(bool, Name)>,
        indexed: Option<IndexedBy>,
    },
    TableFunc {
        name: QualifiedName,
        args: Vec<Expr>,
        alias: Option<(bool, Name)>,
    },
    Subquery {
        query: Box<Query>,
        alias: Option<(bool, Name)>,
    },
    Paren(Box<FromClause>),
}

#[derive(Clone, Debug)]
pub enum IndexedBy {
    Index(Name),
    NotIndexed,
}

#[derive(Clone, Debug)]
pub struct JoinClause {
    pub op: JoinOp,
    pub factor: TableFactor,
    pub constraint: Option<JoinConstraint>,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub enum JoinOp {
    Comma,
    Join {
        natural: bool,
        kind: Option<&'static str>,
    },
}

#[derive(Clone, Debug)]
pub enum JoinConstraint {
    On(Expr),
    Using(Vec<Name>),
}

#[derive(Clone, Debug)]
pub struct LimitClause {
    pub limit: Expr,
    pub offset: Option<OffsetKind>,
}

#[derive(Clone, Debug)]
pub enum OffsetKind {
    Offset(Expr),
    Comma(Expr),
}

#[derive(Clone, Debug)]
pub struct InsertStmt {
    pub with: Option<WithClause>,
    pub verb: &'static str,
    pub target: QualifiedName,
    pub alias: Option<Name>,
    pub columns: Vec<Name>,
    pub source: InsertSource,
    pub on_conflicts: Vec<OnConflict>,
    pub returning_leading: Vec<Trivia>,
    pub returning: Vec<SelectItem>,
}

#[derive(Clone, Debug)]
pub enum InsertSource {
    Values(Vec<ValuesRow>),
    Query(Box<Query>),
    DefaultValues,
}

#[derive(Clone, Debug)]
pub struct OnConflict {
    pub leading: Vec<Trivia>,
    pub target_columns: Option<Vec<IndexedColumn>>,
    pub target_where: Option<Expr>,
    pub action: ConflictAction,
}

#[derive(Clone, Debug)]
pub enum ConflictAction {
    DoNothing,
    DoUpdate {
        assignments: Vec<Assignment>,
        where_clause: Option<Expr>,
    },
}

#[derive(Clone, Debug)]
pub struct Assignment {
    pub target: AssignmentTarget,
    pub value: Expr,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub enum AssignmentTarget {
    Column(Name),
    ColumnList(Vec<Name>),
}

#[derive(Clone, Debug)]
pub struct UpdateStmt {
    pub with: Option<WithClause>,
    pub or_action: Option<&'static str>,
    pub target: TableFactor,
    pub assignments: Vec<Assignment>,
    pub from_leading: Vec<Trivia>,
    pub from: Option<FromClause>,
    pub where_leading: Vec<Trivia>,
    pub where_clause: Option<Expr>,
    pub returning_leading: Vec<Trivia>,
    pub returning: Vec<SelectItem>,
    pub order_by_leading: Vec<Trivia>,
    pub order_by: Vec<IndexedColumn>,
    pub limit_leading: Vec<Trivia>,
    pub limit: Option<LimitClause>,
}

#[derive(Clone, Debug)]
pub struct DeleteStmt {
    pub with: Option<WithClause>,
    pub target: TableFactor,
    pub where_leading: Vec<Trivia>,
    pub where_clause: Option<Expr>,
    pub returning_leading: Vec<Trivia>,
    pub returning: Vec<SelectItem>,
    pub order_by_leading: Vec<Trivia>,
    pub order_by: Vec<IndexedColumn>,
    pub limit_leading: Vec<Trivia>,
    pub limit: Option<LimitClause>,
}

#[derive(Clone, Debug)]
pub struct WindowSpec {
    pub base: Option<Name>,
    pub partition_by: Vec<Expr>,
    pub order_by: Vec<IndexedColumn>,
    pub frame: Option<WindowFrame>,
}

#[derive(Clone, Debug)]
pub struct WindowFrame {
    pub kind: &'static str,
    pub start: FrameBound,
    pub end: Option<FrameBound>,
    pub exclude: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub enum FrameBound {
    UnboundedPreceding,
    Preceding(Expr),
    CurrentRow,
    Following(Expr),
    UnboundedFollowing,
}

#[derive(Clone, Debug)]
pub enum WindowRef {
    Name(Name),
    Spec(Box<WindowSpec>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiteralKind {
    String,
    Blob,
    Number,
    Keyword,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Literal {
        text: String,
        kind: LiteralKind,
    },
    Param {
        text: String,
    },
    Ident(QualifiedName),
    Unary {
        op: &'static str,
        tight: bool,
        expr: Box<Expr>,
    },
    Binary {
        left: Box<Expr>,
        op: String,
        op_loc: Loc,
        right: Box<Expr>,
    },
    Between {
        expr: Box<Expr>,
        not: bool,
        low: Box<Expr>,
        high: Box<Expr>,
    },
    Like {
        expr: Box<Expr>,
        not: bool,
        op: &'static str,
        pattern: Box<Expr>,
        escape: Option<Box<Expr>>,
    },
    In {
        expr: Box<Expr>,
        not: bool,
        target: InTarget,
    },
    Is {
        expr: Box<Expr>,
        not: bool,
        distinct_from: bool,
        right: Box<Expr>,
    },
    NullCheck {
        expr: Box<Expr>,
        op: &'static str,
    },
    Collate {
        expr: Box<Expr>,
        collation: Name,
    },
    Paren(Box<Expr>),
    Tuple(Vec<Expr>),
    Subquery(Box<Query>),
    Exists {
        not: bool,
        query: Box<Query>,
    },
    FunctionCall {
        name: QualifiedName,
        distinct: bool,
        star: bool,
        args: Vec<Expr>,
        order_by: Vec<IndexedColumn>,
        filter: Option<Box<Expr>>,
        over: Option<WindowRef>,
    },
    Cast {
        expr: Box<Expr>,
        data_type: TypeSpec,
        loc: Loc,
    },
    Case {
        operand: Option<Box<Expr>>,
        whens: Vec<(Expr, Expr)>,
        else_expr: Option<Box<Expr>>,
    },
    Raise {
        action: &'static str,
        message: Option<Box<Expr>>,
    },
}

#[derive(Clone, Debug)]
pub enum InTarget {
    List(Vec<Expr>),
    Query(Box<Query>),
    Table(QualifiedName),
}
