use crate::{Error, Result};

/// 1-based source line and column coordinate. Line 0 indicates EOF.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Loc {
    pub line: usize,
    pub col: usize,
}

impl Loc {
    pub const fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

/// Structured lexer, parser, or migration section error with source location.
#[derive(Clone, Debug)]
pub struct SyntaxError {
    pub loc: Loc,
    pub message: String,
}

impl SyntaxError {
    pub fn new(loc: Loc, message: impl Into<String>) -> Self {
        Self {
            loc,
            message: message.into(),
        }
    }

    pub fn into_error(self) -> Error {
        if self.loc.line == 0 {
            Error::new(format!("EOF: {}", self.message))
        } else {
            Error::new(format!(
                "{}:{}: {}",
                self.loc.line, self.loc.col, self.message
            ))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trivia {
    LineComment(String),
    BlockComment(String),
    BlankLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Word,
    QuotedIdent,
    StringLiteral,
    BlobLiteral,
    Number,
    Param,
    EmptyBrackets,
    LParen,
    RParen,
    RBracket,
    Comma,
    Semi,
    Dot,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Tilde,
    Pipe,
    Amp,
    Lt,
    Gt,
    Eq,
    Concat,
    NotEq,
    LtEq,
    GtEq,
    Shl,
    Shr,
    EqEq,
    Arrow,
    ArrowText,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub text: String,
    pub line: usize,
    pub col: usize,
    pub adjacent_prev: bool,
    pub leading: Vec<Trivia>,
    pub trailing: Vec<Trivia>,
}

#[derive(Clone, Debug)]
pub struct LexResult {
    pub tokens: Vec<Token>,
    pub eof_trivia: Vec<Trivia>,
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || (!c.is_ascii() && c.is_alphanumeric())
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$' || (!c.is_ascii() && c.is_alphanumeric())
}

fn lex_error(line: usize, col: usize, msg: &str) -> SyntaxError {
    SyntaxError::new(Loc::new(line, col), msg)
}

struct Scanner<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    col: usize,
}

impl<'a> Scanner<'a> {
    fn new(src: &'a str) -> Self {
        Self::new_from(src, 1)
    }

    fn new_from(src: &'a str, start_line: usize) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: start_line,
            col: 1,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn bump_ascii(&mut self) -> u8 {
        let b = self.bytes[self.pos];
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        b
    }

    fn scan_quoted(
        &mut self,
        close: u8,
        allow_escape: bool,
        what: &str,
    ) -> std::result::Result<String, SyntaxError> {
        let start = self.pos;
        let start_line = self.line;
        let start_col = self.col;
        self.bump_ascii();
        while !self.is_eof() {
            let b = self.bytes[self.pos];
            if b == close {
                self.bump_ascii();
                if allow_escape && self.peek_byte() == Some(close) {
                    self.bump_ascii();
                    continue;
                }
                return Ok(self.src[start..self.pos].to_owned());
            }
            self.bump();
        }
        Err(lex_error(
            start_line,
            start_col,
            &format!("unterminated {what}"),
        ))
    }

    fn scan_number(&mut self) -> String {
        let start = self.pos;
        if self.peek_byte() == Some(b'0') && matches!(self.peek_byte_at(1), Some(b'x' | b'X')) {
            self.bump_ascii();
            self.bump_ascii();
            while matches!(
                self.peek_byte(),
                Some(b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F' | b'_')
            ) {
                self.bump_ascii();
            }
            return self.src[start..self.pos].to_owned();
        }
        let mut saw_dot = false;
        if self.peek_byte() == Some(b'.') {
            saw_dot = true;
            self.bump_ascii();
        }
        while matches!(self.peek_byte(), Some(b'0'..=b'9' | b'_')) {
            self.bump_ascii();
        }
        if !saw_dot
            && self.peek_byte() == Some(b'.')
            && matches!(
                self.peek_byte_at(1),
                None | Some(
                    b'0'..=b'9'
                        | b'e'
                        | b'E'
                        | b' '
                        | b'\t'
                        | b'\n'
                        | b'\r'
                        | b')'
                        | b','
                        | b';'
                        | b'+'
                        | b'-'
                        | b'*'
                        | b'/'
                        | b'%'
                        | b'='
                        | b'<'
                        | b'>'
                        | b'!'
                        | b'|'
                        | b'&'
                )
            )
        {
            self.bump_ascii();
            while matches!(self.peek_byte(), Some(b'0'..=b'9' | b'_')) {
                self.bump_ascii();
            }
        }
        if matches!(self.peek_byte(), Some(b'e' | b'E')) {
            let next1 = self.peek_byte_at(1);
            let next2 = self.peek_byte_at(2);
            let has_exp = matches!(next1, Some(b'0'..=b'9'))
                || (matches!(next1, Some(b'+' | b'-')) && matches!(next2, Some(b'0'..=b'9')));
            if has_exp {
                self.bump_ascii();
                if matches!(self.peek_byte(), Some(b'+' | b'-')) {
                    self.bump_ascii();
                }
                while matches!(self.peek_byte(), Some(b'0'..=b'9' | b'_')) {
                    self.bump_ascii();
                }
            }
        }
        self.src[start..self.pos].to_owned()
    }
}

pub fn tokenize(src: &str) -> Result<LexResult> {
    tokenize_from_detailed(src, 1).map_err(SyntaxError::into_error)
}

pub fn tokenize_from_detailed(
    src: &str,
    start_line: usize,
) -> std::result::Result<LexResult, SyntaxError> {
    let mut s = Scanner::new_from(src, start_line);
    let mut tokens: Vec<Token> = Vec::new();
    let mut pending_leading: Vec<Trivia> = Vec::new();

    while !s.is_eof() {
        let mut saw_trivia = false;
        let mut saw_newline = false;
        let mut newline_count = 0usize;

        loop {
            while let Some(ch) = s.peek() {
                if ch == ' ' || ch == '\t' || ch == '\x0c' {
                    saw_trivia = true;
                    s.bump();
                } else if ch == '\n' {
                    saw_trivia = true;
                    saw_newline = true;
                    newline_count += 1;
                    s.bump();
                } else if ch == '\r' {
                    saw_trivia = true;
                    saw_newline = true;
                    newline_count += 1;
                    s.bump();
                    if s.peek_byte() == Some(b'\n') {
                        s.pos += 1;
                    }
                } else {
                    break;
                }
            }

            if newline_count >= 2
                && (!tokens.is_empty() || !pending_leading.is_empty())
                && !matches!(pending_leading.last(), Some(Trivia::BlankLine))
            {
                pending_leading.push(Trivia::BlankLine);
            }
            newline_count = 0;

            if s.peek_byte() == Some(b'-') && s.peek_byte_at(1) == Some(b'-') {
                saw_trivia = true;
                let start = s.pos;
                while let Some(ch) = s.peek() {
                    if ch == '\n' || ch == '\r' {
                        break;
                    }
                    s.bump();
                }
                let comment = s.src[start..s.pos].to_owned();
                if let Some(prev) = tokens.last_mut()
                    && !saw_newline
                {
                    prev.trailing.push(Trivia::LineComment(comment));
                } else {
                    pending_leading.push(Trivia::LineComment(comment));
                }
                continue;
            }

            if s.peek_byte() == Some(b'/') && s.peek_byte_at(1) == Some(b'*') {
                saw_trivia = true;
                let start = s.pos;
                let start_line = s.line;
                let start_col = s.col;
                s.bump_ascii();
                s.bump_ascii();
                let mut closed = false;
                while !s.is_eof() {
                    if s.peek_byte() == Some(b'*') && s.peek_byte_at(1) == Some(b'/') {
                        s.bump_ascii();
                        s.bump_ascii();
                        closed = true;
                        break;
                    }
                    s.bump();
                }
                if !closed {
                    return Err(lex_error(
                        start_line,
                        start_col,
                        "unterminated block comment",
                    ));
                }
                let comment = s.src[start..s.pos].to_owned();
                if let Some(prev) = tokens.last_mut()
                    && !saw_newline
                    && !comment.contains('\n')
                {
                    prev.trailing.push(Trivia::BlockComment(comment));
                } else {
                    pending_leading.push(Trivia::BlockComment(comment));
                }
                continue;
            }

            break;
        }

        if s.is_eof() {
            break;
        }

        let line = s.line;
        let col = s.col;
        let adjacent_prev = !tokens.is_empty() && !saw_trivia;
        let start = s.pos;
        let b = s.bytes[s.pos];

        let (kind, text) = match b {
            b'\'' => (
                TokenKind::StringLiteral,
                s.scan_quoted(b'\'', true, "string literal")?,
            ),
            b'"' => (
                TokenKind::QuotedIdent,
                s.scan_quoted(b'"', true, "quoted identifier")?,
            ),
            b'`' => (
                TokenKind::QuotedIdent,
                s.scan_quoted(b'`', true, "quoted identifier")?,
            ),
            b'[' => {
                if s.peek_byte_at(1) == Some(b']') {
                    s.bump_ascii();
                    s.bump_ascii();
                    (TokenKind::EmptyBrackets, "[]".to_owned())
                } else {
                    (
                        TokenKind::QuotedIdent,
                        s.scan_quoted(b']', false, "bracketed identifier")?,
                    )
                }
            }
            b'x' | b'X' if s.peek_byte_at(1) == Some(b'\'') => {
                s.bump_ascii();
                s.scan_quoted(b'\'', true, "blob literal")?;
                (TokenKind::BlobLiteral, s.src[start..s.pos].to_owned())
            }
            b'0'..=b'9' => (TokenKind::Number, s.scan_number()),
            b'.' if matches!(s.peek_byte_at(1), Some(b'0'..=b'9')) => {
                (TokenKind::Number, s.scan_number())
            }
            b'?' => {
                s.bump_ascii();
                while matches!(s.peek_byte(), Some(b'0'..=b'9')) {
                    s.bump_ascii();
                }
                (TokenKind::Param, s.src[start..s.pos].to_owned())
            }
            b':' | b'@' | b'$' => {
                s.bump_ascii();
                while let Some(ch) = s.peek() {
                    if is_ident_continue(ch) {
                        s.bump();
                    } else {
                        break;
                    }
                }
                if s.pos == start + 1 {
                    return Err(lex_error(line, col, "expected parameter name"));
                }
                (TokenKind::Param, s.src[start..s.pos].to_owned())
            }
            b'(' => {
                s.bump_ascii();
                (TokenKind::LParen, "(".to_owned())
            }
            b')' => {
                s.bump_ascii();
                (TokenKind::RParen, ")".to_owned())
            }
            b']' => {
                s.bump_ascii();
                (TokenKind::RBracket, "]".to_owned())
            }
            b',' => {
                s.bump_ascii();
                (TokenKind::Comma, ",".to_owned())
            }
            b';' => {
                s.bump_ascii();
                (TokenKind::Semi, ";".to_owned())
            }
            b'.' => {
                s.bump_ascii();
                (TokenKind::Dot, ".".to_owned())
            }
            b'+' => {
                s.bump_ascii();
                (TokenKind::Plus, "+".to_owned())
            }
            b'-' => {
                s.bump_ascii();
                if s.peek_byte() == Some(b'>') {
                    s.bump_ascii();
                    if s.peek_byte() == Some(b'>') {
                        s.bump_ascii();
                        (TokenKind::ArrowText, "->>".to_owned())
                    } else {
                        (TokenKind::Arrow, "->".to_owned())
                    }
                } else {
                    (TokenKind::Minus, "-".to_owned())
                }
            }
            b'*' => {
                s.bump_ascii();
                (TokenKind::Star, "*".to_owned())
            }
            b'/' => {
                s.bump_ascii();
                (TokenKind::Slash, "/".to_owned())
            }
            b'%' => {
                s.bump_ascii();
                (TokenKind::Percent, "%".to_owned())
            }
            b'~' => {
                s.bump_ascii();
                (TokenKind::Tilde, "~".to_owned())
            }
            b'|' => {
                s.bump_ascii();
                if s.peek_byte() == Some(b'|') {
                    s.bump_ascii();
                    (TokenKind::Concat, "||".to_owned())
                } else {
                    (TokenKind::Pipe, "|".to_owned())
                }
            }
            b'&' => {
                s.bump_ascii();
                (TokenKind::Amp, "&".to_owned())
            }
            b'<' => {
                s.bump_ascii();
                match s.peek_byte() {
                    Some(b'=') => {
                        s.bump_ascii();
                        (TokenKind::LtEq, "<=".to_owned())
                    }
                    Some(b'>') => {
                        s.bump_ascii();
                        (TokenKind::NotEq, "<>".to_owned())
                    }
                    Some(b'<') => {
                        s.bump_ascii();
                        (TokenKind::Shl, "<<".to_owned())
                    }
                    _ => (TokenKind::Lt, "<".to_owned()),
                }
            }
            b'>' => {
                s.bump_ascii();
                match s.peek_byte() {
                    Some(b'=') => {
                        s.bump_ascii();
                        (TokenKind::GtEq, ">=".to_owned())
                    }
                    Some(b'>') => {
                        s.bump_ascii();
                        (TokenKind::Shr, ">>".to_owned())
                    }
                    _ => (TokenKind::Gt, ">".to_owned()),
                }
            }
            b'=' => {
                s.bump_ascii();
                if s.peek_byte() == Some(b'=') {
                    s.bump_ascii();
                    (TokenKind::EqEq, "==".to_owned())
                } else {
                    (TokenKind::Eq, "=".to_owned())
                }
            }
            b'!' if s.peek_byte_at(1) == Some(b'=') => {
                s.bump_ascii();
                s.bump_ascii();
                (TokenKind::NotEq, "!=".to_owned())
            }
            _ => {
                let ch = s.peek().unwrap();
                if is_ident_start(ch) {
                    s.bump();
                    while let Some(next) = s.peek() {
                        if is_ident_continue(next) {
                            s.bump();
                        } else {
                            break;
                        }
                    }
                    (TokenKind::Word, s.src[start..s.pos].to_owned())
                } else {
                    return Err(lex_error(
                        line,
                        col,
                        &format!("unexpected character '{ch}'"),
                    ));
                }
            }
        };

        tokens.push(Token {
            kind,
            text,
            line,
            col,
            adjacent_prev,
            leading: std::mem::take(&mut pending_leading),
            trailing: Vec::new(),
        });
    }

    Ok(LexResult {
        tokens,
        eof_trivia: pending_leading,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct MigrationSections<'a> {
    pub preamble: &'a str,
    pub up: &'a str,
    pub up_directive_line: usize,
    pub up_start_line: usize,
    pub down: &'a str,
    pub down_directive_line: usize,
    pub down_start_line: usize,
}

/// Split a migration document into `(preamble, up, down)` matching `src/migrations.rs`
/// boundary rules. Returns `Ok(None)` when the document contains no migration directives.
pub fn find_migration_sections(src: &str) -> Result<Option<(&str, &str, &str)>> {
    split_migration_sections(src)
        .map(|opt| opt.map(|s| (s.preamble, s.up, s.down)))
        .map_err(SyntaxError::into_error)
}

/// Split a migration document while preserving 1-based directive and section start line numbers.
pub fn split_migration_sections(
    src: &str,
) -> std::result::Result<Option<MigrationSections<'_>>, SyntaxError> {
    let mut s = Scanner::new(src);
    let mut up_range: Option<(usize, usize, usize, usize)> = None;
    let mut down_range: Option<(usize, usize, usize, usize)> = None;

    while !s.is_eof() {
        let b = s.bytes[s.pos];
        if b == b'-' && s.peek_byte_at(1) == Some(b'-') {
            let line_start = src[..s.pos].rfind('\n').map_or(0, |i| i + 1);
            let comment_start = s.pos;
            let directive_line = s.line;
            while let Some(ch) = s.peek() {
                if ch == '\n' {
                    break;
                }
                s.bump();
            }
            let comment_end = s.pos;
            let line_end = if s.peek_byte() == Some(b'\n') {
                s.pos + 1
            } else {
                s.pos
            };
            let body = src[comment_start + 2..comment_end].trim();
            if body.starts_with("migrate:")
                && src[line_start..comment_start]
                    .chars()
                    .all(char::is_whitespace)
            {
                let section_start = down_range
                    .map(|(_, end, _, _)| end)
                    .or_else(|| up_range.map(|(_, end, _, _)| end))
                    .unwrap_or(0);
                let previous = &src[section_start..line_start];
                if !crate::schema::keyword(previous).is_empty() {
                    let cstr = std::ffi::CString::new(format!("{previous};")).map_err(|e| {
                        lex_error(directive_line, 1, &format!("SQL contains NUL: {e}"))
                    })?;
                    // SAFETY: cstr is alive and NUL-terminated for this call.
                    if unsafe { rusqlite::ffi::sqlite3_complete(cstr.as_ptr()) } == 0 {
                        continue;
                    }
                }
                let next_start_line = if line_end > comment_end {
                    directive_line + 1
                } else {
                    directive_line
                };
                match body {
                    "migrate:up" if up_range.is_none() && down_range.is_none() => {
                        if !crate::schema::keyword(&src[..line_start]).is_empty() {
                            return Err(lex_error(directive_line, 1, "SQL before migrate:up"));
                        }
                        up_range = Some((line_start, line_end, directive_line, next_start_line));
                    }
                    "migrate:down" if up_range.is_some() && down_range.is_none() => {
                        down_range = Some((line_start, line_end, directive_line, next_start_line));
                    }
                    _ => {
                        return Err(lex_error(
                            directive_line,
                            1,
                            "expected exactly one migrate:up followed by migrate:down; directive options are unsupported",
                        ));
                    }
                }
            }
            continue;
        }
        if b == b'/' && s.peek_byte_at(1) == Some(b'*') {
            let start_line = s.line;
            let start_col = s.col;
            s.bump_ascii();
            s.bump_ascii();
            let mut closed = false;
            while !s.is_eof() {
                if s.peek_byte() == Some(b'*') && s.peek_byte_at(1) == Some(b'/') {
                    s.bump_ascii();
                    s.bump_ascii();
                    closed = true;
                    break;
                }
                s.bump();
            }
            if !closed {
                return Err(lex_error(
                    start_line,
                    start_col,
                    "unterminated block comment",
                ));
            }
            continue;
        }
        match b {
            b'\'' => {
                s.scan_quoted(b'\'', true, "string literal")?;
            }
            b'"' => {
                s.scan_quoted(b'"', true, "quoted identifier")?;
            }
            b'`' => {
                s.scan_quoted(b'`', true, "quoted identifier")?;
            }
            b'[' => {
                if s.peek_byte_at(1) == Some(b']') {
                    s.bump_ascii();
                    s.bump_ascii();
                } else {
                    s.scan_quoted(b']', false, "bracketed identifier")?;
                }
            }
            _ => {
                s.bump();
            }
        }
    }

    match (up_range, down_range) {
        (None, None) => Ok(None),
        (Some((_, _, up_dir, _)), None) => Err(lex_error(up_dir, 1, "missing migrate:down")),
        (None, Some((_, _, down_dir, _))) => Err(lex_error(down_dir, 1, "missing migrate:up")),
        (
            Some((up_start, up_end, up_directive_line, up_start_line)),
            Some((down_start, down_end, down_directive_line, down_start_line)),
        ) => Ok(Some(MigrationSections {
            preamble: &src[..up_start],
            up: &src[up_end..down_start],
            up_directive_line,
            up_start_line,
            down: &src[down_end..],
            down_directive_line,
            down_start_line,
        })),
    }
}
