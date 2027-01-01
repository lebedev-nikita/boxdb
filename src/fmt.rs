//! Opinionated SQLite and BoxDB SQL formatter.
mod doc;
mod printer;

use crate::sql::{
    lexer::{self, Token, TokenKind, Trivia},
    parser,
};
use crate::{Error, Result};

const LINE_WIDTH: usize = 100;

/// Format SQLite/BoxDB SQL using the canonical BoxDB style.
///
/// Empty or whitespace-only input returns an empty string. Non-empty output
/// ends with a single newline (`\n`). Before returning, the formatted output is
/// re-tokenized and verified to be token- and comment-equivalent to the input.
pub fn format_sql(input: &str) -> Result<String> {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let output = if let Some((preamble, up, down)) = lexer::find_migration_sections(&normalized)? {
        format_migration(preamble, up, down)?
    } else {
        format_script(&normalized)?
    };
    let in_lexed = lexer::tokenize(&normalized)?;
    verify_equivalence(&in_lexed.tokens, &in_lexed.eof_trivia, &output)?;
    Ok(output)
}

fn format_migration(preamble: &str, up: &str, down: &str) -> Result<String> {
    let mut out = String::new();
    let preamble_fmt = format_script(preamble)?;
    if !preamble_fmt.is_empty() {
        out.push_str(&preamble_fmt);
        out.push('\n');
    }
    out.push_str("-- migrate:up\n");
    let up_fmt = format_script(up)?;
    if !up_fmt.is_empty() {
        out.push_str(&up_fmt);
        out.push('\n');
    } else {
        out.push('\n');
    }
    out.push_str("-- migrate:down\n");
    let down_fmt = format_script(down)?;
    if !down_fmt.is_empty() {
        out.push_str(&down_fmt);
    }
    Ok(out)
}

fn format_script(src: &str) -> Result<String> {
    let lexed = lexer::tokenize(src)?;
    if lexed.tokens.iter().all(|t| t.kind == TokenKind::Semi) && lexed.eof_trivia.is_empty() {
        return Ok(String::new());
    }
    let document = parser::Parser::new(lexed.tokens, lexed.eof_trivia).parse_document()?;
    let doc = printer::print_document(&document);
    let mut output = doc::render(&doc, LINE_WIDTH);
    if !output.is_empty() {
        output.push('\n');
    }
    Ok(output)
}

#[derive(Debug, PartialEq, Eq)]
enum SigToken {
    Word(String),
    Exact(TokenKind, String),
    Semi,
}

fn significant_tokens(tokens: &[Token]) -> Vec<SigToken> {
    let mut out = Vec::new();
    for tok in tokens {
        if tok.kind == TokenKind::Semi {
            if !out.is_empty() && !matches!(out.last(), Some(SigToken::Semi)) {
                out.push(SigToken::Semi);
            }
            continue;
        }
        let item = match tok.kind {
            TokenKind::Word => SigToken::Word(tok.text.to_ascii_uppercase()),
            kind => SigToken::Exact(kind, tok.text.clone()),
        };
        out.push(item);
    }
    if matches!(out.last(), Some(SigToken::Semi)) {
        out.pop();
    }
    out
}

fn extract_comments(tokens: &[Token], eof_trivia: &[Trivia]) -> Vec<String> {
    let mut comments = Vec::new();
    for tok in tokens {
        for tr in tok.leading.iter().chain(&tok.trailing) {
            match tr {
                Trivia::LineComment(s) | Trivia::BlockComment(s) => comments.push(s.clone()),
                Trivia::BlankLine => {}
            }
        }
    }
    for tr in eof_trivia {
        match tr {
            Trivia::LineComment(s) | Trivia::BlockComment(s) => comments.push(s.clone()),
            Trivia::BlankLine => {}
        }
    }
    comments
}

fn verify_equivalence(input_tokens: &[Token], input_eof: &[Trivia], output: &str) -> Result<()> {
    let out_lexed = lexer::tokenize(output).map_err(|error| {
        Error::new(format!(
            "internal formatter error: output failed to re-lex: {error}"
        ))
    })?;
    let expected = significant_tokens(input_tokens);
    let actual = significant_tokens(&out_lexed.tokens);
    if expected != actual {
        return Err(Error::new(
            "internal formatter error: formatted output changed SQL tokens".into(),
        ));
    }
    let expected_comments = extract_comments(input_tokens, input_eof);
    let actual_comments = extract_comments(&out_lexed.tokens, &out_lexed.eof_trivia);
    if expected_comments != actual_comments {
        return Err(Error::new(
            "internal formatter error: formatted output changed SQL comments".into(),
        ));
    }
    Ok(())
}
