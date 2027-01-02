//! Lexer: source text to a flat token list.
//!
//! The token set is deliberately small so an agent can hold all of it at once: one integer type,
//! one keyword per statement form, and only the operators that lower to one instruction. The
//! scanner works on Unicode scalar values so offsets and columns match the Python reference
//! exactly, including its immediate refusal of the first non-ASCII character.

use std::borrow::Cow;

use crate::diagnostics::{fail, DiagnosticError, Span};

/// The fixed keywords of Cairn 0.1.
pub const KEYWORDS: &[&str] = &[
    "fn", "let", "var", "if", "else", "while", "for", "in", "return", "break", "continue",
    "true", "false", "as", "struct", "enum", "match", "const", "extern", "mod", "pub", "use",
];

/// Multi-character symbols, longest first so `..=` wins over `..`.
pub const MULTI_CHAR_SYMBOLS: &[&str] = &[
    "..=", "..", "=>", "->", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>",
];

/// Single-character punctuation and operators.
pub const SINGLE_CHAR_SYMBOLS: &str = "(){}:,;=+-*/%<>!&|^~[].?";

/// The largest literal the scanner admits. `2**63` is allowed so unary minus can fold i64::MIN.
pub const INT64_MAX: i128 = 9_223_372_036_854_775_807;

/// One lexical unit: its kind, its text, its value when it is an integer, and its span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: &'static str,
    pub text: Cow<'static, str>,
    pub span: Span,
    pub value: u64,
}

impl Token {
    /// Whether this is the given punctuation or operator.
    pub fn is_symbol(&self, text: &str) -> bool {
        self.kind == "symbol" && self.text == text
    }

    /// Whether this is the given keyword.
    pub fn is_keyword(&self, text: &str) -> bool {
        self.kind == "keyword" && self.text == text
    }
}

/// Whether an identifier spelling is one of the fixed keywords.
pub(crate) fn is_keyword(text: &str) -> bool {
    matches!(text,
        "fn" | "let" | "var" | "if" | "else" | "while" | "for" | "in"
        | "return" | "break" | "continue" | "true" | "false" | "as" | "struct"
        | "enum" | "match" | "const" | "extern" | "mod" | "pub" | "use")
}

/// A single-pass scanner over source text.
pub struct Lexer {
    source: &'static str,
    path: String,
    offset: usize,
    line: usize,
    column: usize,
}

impl Lexer {
    pub fn new(source: &'static str, path: &str) -> Self {
        Self {
            source,
            path: path.to_string(),
            offset: 0,
            line: 1,
            column: 1,
        }
    }

    /// Every token in order, ending with one `eof` token.
    /// The EOF token at the current source position, for streaming lookahead.
    pub fn eof_token(&self) -> Token {
        Token {
            kind: "eof",
            text: std::borrow::Cow::Borrowed(""),
            span: Span::point(self.offset, self.line, self.column),
            value: 0,
        }
    }

    /// Pull one token on demand, or None at end of source.
    pub fn next_token_result(&mut self) -> Result<Option<Token>, DiagnosticError> {
        self.skip_blank();
        if self.offset >= self.source.len() {
            return Ok(None);
        }
        self.next_token().map(Some)
    }

    pub fn tokenize(mut self) -> Result<Vec<Token>, DiagnosticError> {
        // Long generated sources hold tens of thousands of tokens. Reserving
        // from the byte length avoids the repeated reallocations and copies
        // of a geometrically growing token vector.
        let mut tokens = Vec::with_capacity(self.source.len() / 4);
        loop {
            self.skip_blank();
            if self.offset >= self.source.len() {
                tokens.push(Token {
                    kind: "eof",
                    text: Cow::Borrowed(""),
                    span: Span::point(self.offset, self.line, self.column),
                    value: 0,
                });
                return Ok(tokens);
            }
            tokens.push(self.next_token()?);
        }
    }

    fn byte(&self) -> u8 {
        self.source.as_bytes()[self.offset]
    }

    fn ch(&self) -> char {
        self.byte() as char
    }

    /// Consume whitespace and `//` comments.
    fn skip_blank(&mut self) {
        let bytes = self.source.as_bytes();
        let len = bytes.len();
        let mut offset = self.offset;
        let mut line = self.line;
        let mut column = self.column;
        while offset < len {
            match bytes[offset] {
                b' ' | b'\t' | b'\r' => {
                    offset += 1;
                    column += 1;
                }
                b'\n' => {
                    offset += 1;
                    line += 1;
                    column = 1;
                }
                b'/' if offset + 1 < len && bytes[offset + 1] == b'/' => {
                    offset += 2;
                    column += 2;
                    while offset < len && bytes[offset] != b'\n' {
                        offset += 1;
                        column += 1;
                    }
                }
                _ => break,
            }
        }
        self.offset = offset;
        self.line = line;
        self.column = column;
    }

    /// Move one character forward, keeping the line and column accurate.
    fn advance(&mut self, ch: char) {
        self.advance_byte(ch as u8);
    }

    fn advance_byte(&mut self, byte: u8) {
        self.offset += 1;
        if byte == b'\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
    }

    fn text_from(&self, start: usize) -> Cow<'static, str> {
        Cow::Borrowed(&self.source[start..self.offset])
    }

    /// Scan one token that is not whitespace or a comment.
    fn next_token(&mut self) -> Result<Token, DiagnosticError> {
        let start = Span::point(self.offset, self.line, self.column);
        let bytes = self.source.as_bytes();
        let byte = bytes[self.offset];
        let next = bytes.get(self.offset + 1).copied();
        let symbol: &'static str = match byte {
            b'0'..=b'9' => return self.number(start),
            b'b' if next == Some(b'"') => {
                self.offset += 1;
                self.column += 1;
                let mut token = self.string(start)?;
                token.kind = "bytes";
                return Ok(token);
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => return Ok(self.identifier(start)),
            b'"' => return self.string(start),
            b'(' => "(",
            b')' => ")",
            b'{' => "{",
            b'}' => "}",
            b':' => ":",
            b',' => ",",
            b';' => ";",
            b'+' => "+",
            b'*' => "*",
            b'/' => "/",
            b'%' => "%",
            b'^' => "^",
            b'~' => "~",
            b'[' => "[",
            b']' => "]",
            b'?' => "?",
            b'.' => match next {
                Some(b'.') if bytes.get(self.offset + 2) == Some(&b'=') => "..=",
                Some(b'.') => "..",
                _ => ".",
            },
            b'-' => if next == Some(b'>') { "->" } else { "-" },
            b'=' => match next {
                Some(b'>') => "=>",
                Some(b'=') => "==",
                _ => "=",
            },
            b'!' => if next == Some(b'=') { "!=" } else { "!" },
            b'<' => match next {
                Some(b'=') => "<=",
                Some(b'<') => "<<",
                _ => "<",
            },
            b'>' => match next {
                Some(b'=') => ">=",
                Some(b'>') => ">>",
                _ => ">",
            },
            b'&' => if next == Some(b'&') { "&&" } else { "&" },
            b'|' => if next == Some(b'|') { "||" } else { "|" },
            0x80..=0xFF => {
                let unicode = self.source[self.offset..].chars().next().unwrap();
                return Err(fail(
                    "E1001",
                    &format!("unexpected character '{}'", unicode),
                    "Cairn source is ASCII: use a letter, a digit, or one of (){}:,;=+-*/%<>!&|^~.",
                    Span::new(start.start as usize, start.start as usize + 1,
                              start.line as usize, start.column as usize,
                              start.line as usize, start.column as usize + 1),
                    &self.path,
                ));
            }
            _ => {
                return Err(fail(
                    "E1001",
                    &format!("unexpected character '{}'", byte as char),
                    "Cairn source is ASCII: use a letter, a digit, or one of (){}:,;=+-*/%<>!&|^~.",
                    Span::new(start.start as usize, start.start as usize + 1,
                              start.line as usize, start.column as usize,
                              start.line as usize, start.column as usize + 1),
                    &self.path,
                ));
            }
        };
        let len = symbol.len();
        self.offset += len;
        self.column += len;
        Ok(Token {
            kind: "symbol",
            text: Cow::Borrowed(symbol),
            span: self.span_from(start),
            value: 0,
        })
    }

    /// A quoted literal with `\\\\`, `\\"`, `\\n` and `\\t` escapes; its text is decoded.
    fn string(&mut self, start: Span) -> Result<Token, DiagnosticError> {
        let quote = '"';
        self.advance(quote);
        let bytes = self.source.as_bytes();
        let content_start = self.offset;
        let mut index = content_start;
        loop {
            if index >= bytes.len() || bytes[index] == b'\n' {
                self.offset = index;
                self.column += index - content_start;
                return Err(fail(
                    "E1004",
                    "unterminated string literal",
                    "Close the string with the matching double quote on the same line.",
                    self.span_from(start),
                    &self.path,
                ));
            }
            let byte = bytes[index];
            if byte == b'"' {
                self.offset = index + 1;
                self.column += index - content_start + 1;
                return Ok(Token {
                    kind: "str",
                    text: Cow::Borrowed(&self.source[content_start..index]),
                    span: self.span_from(start),
                    value: 0,
                });
            }
            if byte == b'\\' || byte >= 0x80 {
                break;
            }
            index += 1;
        }
        let mut pieces = String::new();
        loop {
            if self.offset >= self.source.len() || self.byte() == b'\n' {
                return Err(fail(
                    "E1004",
                    "unterminated string literal",
                    "Close the string with the matching double quote on the same line.",
                    self.span_from(start),
                    &self.path,
                ));
            }
            let ch = self.ch();
            if ch == '"' {
                self.advance(ch);
                return Ok(Token {
                    kind: "str",
                    text: Cow::Owned(pieces),
                    span: self.span_from(start),
                    value: 0,
                });
            }
            if ch == '\\' {
                self.advance(ch);
                if self.offset >= self.source.len() {
                    return Err(fail(
                        "E1004",
                        "unterminated string literal",
                        "Close the string with the matching double quote on the same line.",
                        self.span_from(start),
                        &self.path,
                    ));
                }
                let escaped = self.ch();
                let decoded = match escaped {
                    '\\' => Some('\\'),
                    '"' => Some('"'),
                    'n' => Some('\n'),
                    't' => Some('\t'),
                    _ => None,
                };
                let decoded = match decoded {
                    Some(value) => value,
                    None => {
                        return Err(fail(
                            "E1004",
                            &format!("unknown escape sequence '\\{}'", escaped),
                            "Use one of \\\\, \\\", \\n or \\t inside a string literal.",
                            self.span_from(start),
                            &self.path,
                        ));
                    }
                };
                self.advance(escaped);
                pieces.push(decoded);
                continue;
            }
            pieces.push(ch);
            self.advance(ch);
        }
    }

    /// The span between `start` and the current position.
    fn span_from(&self, start: Span) -> Span {
        Span::new(start.start as usize, self.offset, start.line as usize,
                  start.column as usize, self.line as usize, self.column as usize)
    }

    /// An integer literal in decimal, hex (`0x`), octal (`0o`) or binary
    /// (`0b`), or a decimal float literal. `_` separates digits whenever a
    /// digit of the current base follows, so `1_000` and `1_000.5` fold to
    /// the same values their plain spellings produce.
    fn number(&mut self, start: Span) -> Result<Token, DiagnosticError> {
        // A lowercase base prefix right after a leading zero. The first byte
        // after the prefix must already be a digit of that base, so `0x`,
        // `0x_` and `0b2` are diagnostics rather than two tokens.
        let prefix = {
            let bytes = self.source.as_bytes();
            if self.offset + 1 < bytes.len()
                && bytes[self.offset] == b'0'
                && matches!(bytes[self.offset + 1], b'x' | b'o' | b'b')
            {
                Some((bytes[self.offset + 1], bytes.get(self.offset + 2).copied()))
            } else {
                None
            }
        };
        let mut base: u32 = 10;
        if let Some((letter, first)) = prefix {
            let prefix_base = match letter {
                b'x' => 16,
                b'o' => 8,
                _ => 2,
            };
            if !first.map_or(false, |d| Self::digit_value(d, prefix_base) < prefix_base) {
                return Err(fail(
                    "E1006",
                    &format!("a base prefix '0{}' needs its first digit", letter as char),
                    "Write the digits of the value right after the prefix, for example 0xff or 0b1010.",
                    self.span_from(start),
                    &self.path,
                ));
            }
            base = prefix_base;
            self.advance('0');
            self.advance(letter as char);
        }
        let mut value: u64 = 0;
        let mut overflow = false;
        {
            let bytes = self.source.as_bytes();
            let begin = self.offset;
            let mut offset = begin;
            while offset < bytes.len() {
                if bytes[offset] == b'_'
                    && offset + 1 < bytes.len()
                    && Self::digit_value(bytes[offset + 1], base) < base
                {
                    offset += 1;
                    continue;
                }
                let d = Self::digit_value(bytes[offset], base);
                if d >= base {
                    break;
                }
                if !overflow {
                    match value.checked_mul(base as u64).and_then(|v| v.checked_add(d as u64)) {
                        Some(v) => value = v,
                        None => overflow = true,
                    }
                }
                offset += 1;
            }
            self.column += offset - begin;
            self.offset = offset;
        }
        // A float literal: digits '.' digits, with an optional exponent.
        // The '.' must be followed by a digit so the `0..10` range syntax
        // still lexes as one integer and a `..` symbol. Prefixed literals
        // never continue into a float: `0x10.5` is the integer 16 and then
        // a parse error, matching the token split.
        let fractional = base == 10
            && self.offset + 1 < self.source.len()
            && self.byte() == b'.'
            && self.source.as_bytes()[self.offset + 1].is_ascii_digit();
        // An exponent without a fraction (`1e3`) is also a float literal,
        // but only when the exponent really continues with digits: `2e`
        // stays the integer 2 followed by the name `e`.
        let bytes = self.source.as_bytes();
        let exponent_only = base == 10
            && !fractional
            && self.offset < self.source.len()
            && (self.byte() == b'e' || self.byte() == b'E')
            && self.offset + 1 < self.source.len()
            && (bytes[self.offset + 1].is_ascii_digit()
                || ((bytes[self.offset + 1] == b'+' || bytes[self.offset + 1] == b'-')
                    && self.offset + 2 < self.source.len()
                    && bytes[self.offset + 2].is_ascii_digit()));
        if fractional || exponent_only {
            self.advance(self.ch());
            while self.offset < self.source.len() {
                let b = self.byte();
                let next = self.source.as_bytes().get(self.offset + 1).copied();
                if b.is_ascii_digit() || (b == b'_' && next.is_some_and(|n| n.is_ascii_digit())) {
                    self.advance(self.ch());
                } else {
                    break;
                }
            }
            if self.offset < self.source.len()
                && (self.byte() == b'e' || self.byte() == b'E')
            {
                self.advance(self.ch());
                if self.offset < self.source.len()
                    && (self.byte() == b'+' || self.byte() == b'-')
                {
                    self.advance(self.ch());
                }
                if self.offset >= self.source.len() || !self.byte().is_ascii_digit() {
                    return Err(fail(
                        "E1005",
                        "a float exponent needs a digit",
                        "Write the exponent as digits, for example 1.5e3 or 2.0e-2.",
                        self.span_from(start),
                        &self.path,
                    ));
                }
                while self.offset < self.source.len() {
                    let b = self.byte();
                    let next = self.source.as_bytes().get(self.offset + 1).copied();
                    if b.is_ascii_digit() || (b == b'_' && next.is_some_and(|n| n.is_ascii_digit())) {
                        self.advance(self.ch());
                    } else {
                        break;
                    }
                }
            }
            let text = self.text_from(start.start as usize);
            let value: f64 = text.replace('_', "").parse::<f64>().unwrap_or(f64::INFINITY);
            if !value.is_finite() {
                return Err(fail(
                    "E1005",
                    &format!("float literal {} is out of range", text),
                    "Write a finite f64 between about -1.8e308 and 1.8e308.",
                    self.span_from(start),
                    &self.path,
                ));
            }
            return Ok(Token {
                kind: "float",
                text,
                span: self.span_from(start),
                value: value.to_bits(),
            });
        }
        let text = self.text_from(start.start as usize);
        if overflow {
            return Err(fail(
                "E1003",
                &format!("integer literal {} does not fit in 64 bits", text),
                "Write a value between -9223372036854775808 and 18446744073709551615.",
                self.span_from(start),
                &self.path,
            ));
        }
        Ok(Token {
            kind: "int",
            text,
            span: self.span_from(start),
            value,
        })
    }

    /// The numeric value of a digit in the given base, or the base itself
    /// when the byte is not a digit of that base.
    fn digit_value(byte: u8, base: u32) -> u32 {
        let d = match byte {
            b'0'..=b'9' => (byte - b'0') as u32,
            b'a'..=b'f' => (byte - b'a') as u32 + 10,
            b'A'..=b'F' => (byte - b'A') as u32 + 10,
            _ => return base,
        };
        if d < base {
            d
        } else {
            base
        }
    }

    /// A name, or one of the fixed keywords.
    fn identifier(&mut self, start: Span) -> Token {
        {
            let bytes = self.source.as_bytes();
            let begin = self.offset;
            while self.offset < bytes.len() {
                let byte = bytes[self.offset];
                if !(byte.is_ascii_alphanumeric() || byte == b'_') {
                    break;
                }
                self.offset += 1;
            }
            self.column += self.offset - begin;
        }
        let text = self.text_from(start.start as usize);
        let kind = if is_keyword(text.as_ref()) { "keyword" } else { "ident" };
        Token { kind, text, span: self.span_from(start), value: 0 }
    }
}

/// Tokenize one source text.
pub fn tokenize(source: &str, path: &str) -> Result<Vec<Token>, DiagnosticError> {
    Lexer::new(Box::leak(source.to_string().into_boxed_str()), path).tokenize()
}
