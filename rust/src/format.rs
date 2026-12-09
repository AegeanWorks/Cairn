//! The canonical formatter (ADR-390, ADR-414): one layout, no options.
//!
//! The formatter is token driven. It re-lexes the source with the compiler's
//! own lexer and re-emits every token under one fixed rule set, so the output
//! is a pure function of the token stream: formatting twice changes nothing,
//! and two programs that differ only in layout form the same text.
//!
//! Comments are not tokens. They survive because every gap between two tokens
//! is scanned for `//` lines and each one is re-emitted on its own line at the
//! indentation current at that point. No comment is ever dropped or reordered.
//!
//! The rules, in full:
//! - four spaces per brace level; `{` opens, `}` closes;
//! - one statement per line, `;` ends a statement outside brackets;
//! - commas break a line inside `match`, `enum` and `struct` blocks only;
//! - a struct literal stays on one line: `P { x: 1, y: 2 }`;
//! - one blank line between top-level declarations;
//! - one space around binary operators and after `,` `;` `:`; none before
//!   `,` `;` `)` `]` `.` or around `..` `..=`;
//! - a unary operator binds to its operand with no space;
//! - calls and indexes hug their bracket: `f(x)`, `a[i]`, `[]u8`, `[4]i64`.

use crate::diagnostics::DiagnosticError;
use crate::lexer::{tokenize, Token};

/// How a `{` block lays its body out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    /// A statement or declaration block: newline after `{`, indent, newline before `}`.
    Plain,
    /// A `match`, `enum` or `struct` body: a comma also breaks the line.
    List,
    /// A struct literal: everything stays on the line, one space inside each brace.
    Literal,
}

/// Format one source text. A source that does not lex is returned as the
/// lexer's diagnostic unchanged.
pub fn format_source(source: &str, path: &str) -> Result<String, DiagnosticError> {
    let tokens = tokenize(source, path)?;
    let mut emitter = Emitter::default();
    let mut gap_start = 0usize;
    let mut previous: Option<String> = None;
    let mut previous_unary = false;
    let mut previous_index_bracket = true;
    let mut pending_list = false;
    let mut pending_control = false;
    let mut in_signature = false;
    let mut index = 0usize;

    while index < tokens.len() {
        let token = &tokens[index];
        if token.kind == "eof" {
            break;
        }
        // A `str` or `bytes` token carries the decoded content, not its
        // spelling: re-encode it, or the formatter would delete the quotes.
        let text = match token.kind {
            "str" | "bytes" => "literal",
            _ => token.text.as_ref(),
        };
        let emitted = match token.kind {
            "str" => format!("\"{}\"", escape(&token.text)),
            "bytes" => format!("b\"{}\"", escape(&token.text)),
            _ => token.text.to_string(),
        };
        if gap_start < token.span.start as usize {
            emit_comments(&mut emitter, &source[gap_start..token.span.start as usize]);
        }
        gap_start = token.span.end as usize;

        // One blank line between top-level declarations.
        if emitter.indent == 0 && emitter.paren == 0 && is_declaration(text) && previous.is_some() {
            emitter.blank();
        }

        if text == "}" {
            match emitter.blocks.pop().unwrap_or(Block::Plain) {
                Block::Literal => emitter.space(),
                _ => {
                    emitter.indent = emitter.indent.saturating_sub(1);
                    emitter.newline();
                }
            }
        }

        let unary = is_unary(text, previous.as_deref());
        if !emitter.line_start
            && need_space(previous.as_deref(), text, previous_unary, previous_index_bracket)
        {
            emitter.space();
        }

        // `{}` stays one token pair: an empty body or an empty declaration.
        if text == "{" && next_text(&tokens, index + 1) == Some("}") {
            emitter.write("{}");
            emitter.blocks.push(block_kind(pending_list, pending_control, in_signature, previous.as_deref()));
            pending_list = false;
            pending_control = false;
            in_signature = false;
            index += 2;
            previous = Some("}".to_string());
            previous_unary = false;
            previous_index_bracket = true;
            close_brace(&mut emitter, next_text(&tokens, index));
            continue;
        }

        emitter.write(&emitted);
        previous_index_bracket = false;

        match text {
            "{" => {
                let kind = block_kind(pending_list, pending_control, in_signature, previous.as_deref());
                emitter.blocks.push(kind);
                pending_list = false;
                pending_control = false;
                in_signature = false;
                if kind == Block::Literal {
                    emitter.space();
                } else {
                    emitter.indent += 1;
                    emitter.newline();
                }
            }
            "}" => close_brace(&mut emitter, next_text(&tokens, index + 1)),
            ";" => {
                if emitter.paren == 0 {
                    emitter.newline();
                }
                pending_list = false;
                pending_control = false;
                in_signature = false;
            }
            "," => {
                if emitter.paren == 0 && emitter.blocks.last().copied() == Some(Block::List) {
                    emitter.newline();
                }
            }
            "(" | "[" => {
                if text == "[" {
                    emitter
                        .index_brackets
                        .push(previous.as_deref().is_some_and(ends_expression));
                }
                emitter.paren += 1;
            }
            ")" => {
                emitter.paren = emitter.paren.saturating_sub(1);
            }
            "]" => {
                emitter.paren = emitter.paren.saturating_sub(1);
                previous_index_bracket = emitter.index_brackets.pop().unwrap_or(true);
            }
            "fn" => in_signature = true,
            "struct" | "enum" => pending_list = true,
            "match" => {
                pending_list = true;
                pending_control = true;
            }
            "if" | "else" | "while" | "for" => pending_control = true,
            _ => {}
        }

        previous_unary = unary;
        previous = Some(text.to_string());
        index += 1;
    }

    if gap_start < source.len() {
        emit_comments(&mut emitter, &source[gap_start..]);
    }
    if !emitter.out.is_empty() {
        emitter.newline();
    }
    Ok(emitter.out)
}

fn block_kind(
    pending_list: bool,
    pending_control: bool,
    in_signature: bool,
    previous: Option<&str>,
) -> Block {
    if pending_list {
        Block::List
    } else if pending_control || in_signature {
        Block::Plain
    } else if previous.is_some_and(ends_expression) {
        Block::Literal
    } else {
        Block::Plain
    }
}

/// After a `}`: continue the line for `,` `;` and `else`, else start a new one.
fn close_brace(emitter: &mut Emitter, next: Option<&str>) {
    match next {
        Some(",") | Some(";") => {}
        Some("else") => emitter.space(),
        _ => emitter.newline(),
    }
}

fn next_text(tokens: &[Token], from: usize) -> Option<&str> {
    tokens.get(from).map(|token| token.text.as_ref())
}

/// Re-encode a decoded string for source: the inverse of the lexer escapes.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn is_declaration(text: &str) -> bool {
    matches!(text, "fn" | "struct" | "enum" | "const" | "extern")
}

fn ends_expression(text: &str) -> bool {
    !matches!(
        text,
        "(" | "[" | "," | ";" | ":" | "=" | "+" | "-" | "*" | "/" | "%" | "==" | "!="
            | "<" | "<=" | ">" | ">=" | "&&" | "||" | "&" | "|" | "^" | "!" | "~" | "<<" | ">>"
            | ".." | "..=" | "->" | "=>" | "{" | "}" | "else" | "in" | "as" | "return"
            | "let" | "var"
    )
}

fn is_unary(text: &str, previous: Option<&str>) -> bool {
    matches!(text, "+" | "-" | "!" | "~" | "*" | "&")
        && previous.map_or(true, |token| !ends_expression(token))
}

fn is_binary(text: &str) -> bool {
    matches!(
        text,
        "=" | "+" | "-" | "*" | "/" | "%" | "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&"
            | "||" | "&" | "|" | "^" | "<<" | ">>" | "as"
    )
}

fn need_space(
    previous: Option<&str>,
    current: &str,
    previous_unary: bool,
    previous_index_bracket: bool,
) -> bool {
    let Some(previous) = previous else { return false };
    if matches!(current, "," | ";" | ")" | "]" | "." | ":") {
        return false;
    }
    if matches!(previous, "(" | "[" | ".") {
        return false;
    }
    if matches!(current, ".." | "..=") || matches!(previous, ".." | "..=") {
        return false;
    }
    if current == "(" || current == "[" {
        return !ends_expression(previous);
    }
    if current == "{" {
        return true;
    }
    if previous == "{" || previous == "}" {
        return false;
    }
    // `[4]i64`, `[]u8`: a non-index bracket hugs the type that follows it.
    if previous == "]" && !previous_index_bracket {
        return false;
    }
    if previous_unary {
        return false;
    }
    if is_binary(previous) || is_binary(current) {
        return true;
    }
    if matches!(previous, "," | ";" | ":" | "->" | "=>") {
        return true;
    }
    true
}

/// Re-emit every `//` line found between two tokens, one per line.
fn emit_comments(emitter: &mut Emitter, gap: &str) {
    for line in gap.split('\n') {
        let trimmed = line.trim();
        if !trimmed.starts_with("//") {
            continue;
        }
        emitter.newline();
        emitter.write(trimmed.trim_end());
        emitter.newline();
    }
}

#[derive(Default)]
struct Emitter {
    out: String,
    indent: usize,
    line_start: bool,
    paren: usize,
    blocks: Vec<Block>,
    index_brackets: Vec<bool>,
}

impl Emitter {
    fn write(&mut self, text: &str) {
        if self.line_start {
            for _ in 0..self.indent {
                self.out.push_str("    ");
            }
            self.line_start = false;
        }
        self.out.push_str(text);
    }

    fn space(&mut self) {
        if !self.line_start && !self.out.ends_with(' ') {
            self.out.push(' ');
        }
    }

    fn newline(&mut self) {
        if self.out.is_empty() {
            self.line_start = true;
            return;
        }
        while self.out.ends_with(' ') {
            self.out.pop();
        }
        if !self.out.ends_with('\n') {
            self.out.push('\n');
        }
        self.line_start = true;
    }

    fn blank(&mut self) {
        if self.out.is_empty() {
            return;
        }
        self.newline();
        if !self.out.ends_with("\n\n") {
            self.out.push('\n');
        }
        self.line_start = true;
    }
}

/// The line-ending normalization every caller reads through.
pub fn normalize(source: &str) -> String {
    source.replace("\r\n", "\n").replace('\r', "\n")
}