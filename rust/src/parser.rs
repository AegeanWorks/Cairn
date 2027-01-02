//! Parser: recursive descent over the token list.
//!
//! Precedence follows C for the operators that exist, so an agent's existing intuition transfers
//! without a table lookup. The grammar has no expression that is also a declaration: `let` and
//! `var` introduce names, and every other expression statement must be a call.

use crate::diagnostics::{fail, DiagnosticError, Span};
use crate::image::FastMap;
use std::mem::ManuallyDrop;
use std::borrow::Cow;
use crate::lexer::{Lexer, Token};
use crate::syntax::{Block, ConstDecl, EnumDecl, Expr, ExternDecl, FieldDecl, Function, MatchArm, Op, Parameter, Program, Stmt, StructDecl, UseDecl, VariantDecl};

/// The smallest i64, spelled as negated `2**63` in source.
pub const INT64_MIN: i128 = -9_223_372_036_854_775_808;

/// Binding power of each binary operator; higher binds tighter.
pub const PRECEDENCE: &[(&str, u8)] = &[
    ("||", 1), ("&&", 2), ("|", 3), ("^", 4), ("&", 5), ("==", 6), ("!=", 6),
    ("<", 7), ("<=", 7), (">", 7), (">=", 7), ("<<", 8), (">>", 8), ("+", 9),
    ("-", 9), ("*", 10), ("/", 10), ("%", 10),
];

/// The unary operators Cairn accepts.
pub const UNARY_OPERATORS: &[&str] = &["-", "!", "~"];

/// The types Cairn 0.2 has: i64, f64 and the 64-bit index type usize.
pub const TYPE_NAMES: &[&str] = &["i64", "f64", "usize", "u8", "u32", "u64", "str"];

fn precedence_op(op: &str) -> Option<(u8, Op)> {
    // Same table as PRECEDENCE, compiled to a length-discriminated jump
    // and returning the interned Op directly so parse_expression matches once.
    match op {
        "||" => Some((1, Op::lit("||"))),
        "&&" => Some((2, Op::lit("&&"))),
        "|" => Some((3, Op::lit("|"))),
        "^" => Some((4, Op::lit("^"))),
        "&" => Some((5, Op::lit("&"))),
        "==" => Some((6, Op::lit("=="))),
        "!=" => Some((6, Op::lit("!="))),
        "<" => Some((7, Op::lit("<"))),
        "<=" => Some((7, Op::lit("<="))),
        ">" => Some((7, Op::lit(">"))),
        ">=" => Some((7, Op::lit(">="))),
        "<<" => Some((8, Op::lit("<<"))),
        ">>" => Some((8, Op::lit(">>"))),
        "+" => Some((9, Op::lit("+"))),
        "-" => Some((9, Op::lit("-"))),
        "*" => Some((10, Op::lit("*"))),
        "/" => Some((10, Op::lit("/"))),
        "%" => Some((10, Op::lit("%"))),
        _ => None,
    }
}

/// Python's `repr` for the simple token texts the grammar deals with.
fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// A cursor over one token list; every parse method consumes what it matches.
pub struct Parser {
    tokens: Vec<ManuallyDrop<Token>>,
    path: String,
    index: usize,
    lexer: Option<Lexer>,
    lex_error: Option<DiagnosticError>,
    streaming: bool,
    absolute: usize,
    eof_at: usize,
    last_span: Span,
    /// Live recursion depth across expressions, unary chains and blocks,
    /// capped so a pathological source raises E2006 instead of exhausting
    /// the thread stack.
    depth: u32,
    /// Struct names declared anywhere in the file, collected before parsing so
    /// a struct is a valid type name in every position.
    declared_structs: FastMap<Cow<'static, str>, ()>,
    /// Type parameters of the generic function being parsed (ADR-738): valid
    /// type names inside its signature and body only.
    type_params: FastMap<Cow<'static, str>, ()>,
    /// Enclosing inline `mod` path while parsing a module body ("a::b::"),
    /// empty at top level (ADR-739): unqualified member type names resolve
    /// against this prefix first.
    module_prefix: String,
    /// Every `use` declaration parsed so far, in source order (ADR-740): the
    /// module alias lookup walks this list by enclosing module scope.
    uses: Vec<UseDecl>,
    /// True while parsing without a prescan: type names not yet declared are
    /// recorded in `pending_types` instead of failing at once.
    deferred_types: bool,
    pending_types: Vec<Cow<'static, str>>,
}

#[derive(Clone, Copy)]
enum SimpleKind {
    Other,
    Ident,
    Keyword,
    LBrace,
    RBrace,
}

/// Skip an escape-free ASCII string body starting after its opening quote.
fn skip_simple_string(bytes: &[u8], mut index: usize) -> Result<usize, ()> {
    let len = bytes.len();
    loop {
        if index >= len || bytes[index] == b'\n' || bytes[index] == b'\\' {
            return Err(());
        }
        if bytes[index] == b'"' {
            return Ok(index + 1);
        }
        if bytes[index] >= 0x80 {
            return Err(());
        }
        index += 1;
    }
}

/// One token from the byte-level shortcut scanner. `Err(())` means the source
/// needs the full lexer: escapes, non-ASCII, exponent floats, oversized
/// numbers, or bytes outside Cairn's alphabet.
fn next_simple_token(bytes: &[u8], mut index: usize) -> Result<Option<(SimpleKind, usize, usize)>, ()> {
    let len = bytes.len();
    loop {
        if index >= len {
            return Ok(None);
        }
        let byte = bytes[index];
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => index += 1,
            b'/' if index + 1 < len && bytes[index + 1] == b'/' => {
                index += 2;
                while index < len && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'"' => {
                let end = skip_simple_string(bytes, index + 1)?;
                return Ok(Some((SimpleKind::Other, end, end)));
            }
            b'b' if index + 1 < len && bytes[index + 1] == b'"' => {
                let end = skip_simple_string(bytes, index + 2)?;
                return Ok(Some((SimpleKind::Other, end, end)));
            }
            b'{' => return Ok(Some((SimpleKind::LBrace, index, index + 1))),
            b'}' => return Ok(Some((SimpleKind::RBrace, index, index + 1))),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = index;
                index += 1;
                while index < len && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_') {
                    index += 1;
                }
                let text = &bytes[start..index];
                let keyword = text == &b"struct"[..] || text == &b"enum"[..] || text == &b"mod"[..];
                let kind = if keyword { SimpleKind::Keyword } else { SimpleKind::Ident };
                return Ok(Some((kind, start, index)));
            }
            b'0'..=b'9' => {
                let start = index;
                index += 1;
                while index < len && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                let significant = bytes[start..index].iter().skip_while(|b| **b == b'0').count();
                if significant > 19 {
                    return Err(());
                }
                if index < len && bytes[index] == b'.'
                    && index + 1 < len && bytes[index + 1].is_ascii_digit()
                {
                    index += 1;
                    while index < len && bytes[index].is_ascii_digit() {
                        index += 1;
                    }
                    if index < len && (bytes[index] == b'e' || bytes[index] == b'E') {
                        return Err(());
                    }
                    if index - start > 40 {
                        return Err(());
                    }
                    return Ok(Some((SimpleKind::Other, start, index)));
                }
                if index < len && (bytes[index] == b'e' || bytes[index] == b'E') {
                    return Err(());
                }
                return Ok(Some((SimpleKind::Other, start, index)));
            }
            0x80..=0xff => return Err(()),
            b'(' | b')' | b':' | b',' | b';' | b'=' | b'+' | b'-' | b'*' | b'/' | b'%'
            | b'<' | b'>' | b'!' | b'&' | b'|' | b'^' | b'~' | b'[' | b']' | b'.' => {
                return Ok(Some((SimpleKind::Other, index, index + 1)));
            }
            _ => return Err(()),
        }
    }
}

fn default_declared_structs() -> FastMap<Cow<'static, str>, ()> {
    let mut map = FastMap::with_capacity_and_hasher(8, Default::default());
    map.insert(Cow::Borrowed("Buf"), ());
    map.insert(Cow::Borrowed("Map"), ());
    // ADR-730: the predeclared outcome enum, a valid type in every position.
    map.insert(Cow::Borrowed("Outcome"), ());
    map
}

/// The byte-level shortcut for `prescan_struct_names`: identical answers on
/// ordinary ASCII sources, false when the full lexer must decide.
fn quick_prescan_struct_names(source: &str, declared: &mut FastMap<Cow<'static, str>, ()>) -> bool {
    let bytes = source.as_bytes();
    // Nested `mod` blocks stack: each entry is the full prefix ("a::b::") and
    // the brace depth of the block that owns it (ADR-739).
    let mut prefixes: Vec<(String, usize)> = Vec::new();
    let mut pending: Option<String> = None;
    let mut depth = 0usize;
    let mut look = match next_simple_token(bytes, 0) {
        Ok(token) => token,
        Err(()) => return false,
    };
    loop {
        let Some((kind, start, end)) = look else { return true };
        let ahead = match next_simple_token(bytes, end) {
            Ok(token) => token,
            Err(()) => return false,
        };
        match kind {
            SimpleKind::LBrace => {
                depth += 1;
                if let Some(name) = pending.take() {
                    let outer = prefixes.last().map(|(prefix, _)| prefix.as_str()).unwrap_or("");
                    prefixes.push((format!("{outer}{name}::"), depth));
                }
            }
            SimpleKind::RBrace => {
                depth = depth.saturating_sub(1);
                if prefixes.last().is_some_and(|(_, mod_depth)| depth < *mod_depth) {
                    prefixes.pop();
                }
            }
            SimpleKind::Keyword => {
                let text = &bytes[start..end];
                if text == &b"mod"[..] {
                    if let Some((SimpleKind::Ident, name_start, name_end)) = ahead {
                        let name = std::str::from_utf8(&bytes[name_start..name_end]).unwrap_or("");
                        if !crate::lexer::is_keyword(name) {
                            pending = Some(name.to_string());
                        }
                    }
                } else if let Some((SimpleKind::Ident, name_start, name_end)) = ahead {
                    let name = std::str::from_utf8(&bytes[name_start..name_end]).unwrap_or("");
                    if !crate::lexer::is_keyword(name) {
                        let prefix = prefixes.last().map(|(prefix, _)| prefix.as_str()).unwrap_or("");
                        declared.insert(Cow::Owned(format!("{prefix}{name}")), ());
                    }
                }
            }
            _ => {}
        }
        look = ahead;
    }
}

/// Pre-scan the source with the streaming lexer for `struct Name` / `enum Name`
/// declarations (tracks `mod` blocks like `collect_struct_names`), so a source
/// with structs or enums can stay on the streaming path. Returns false when the
/// source has a lexical error; the caller then keeps the built-in names, which
/// is what the old materialised-then-fallback path did.
fn prescan_struct_names(lexer: &mut Lexer, declared: &mut FastMap<Cow<'static, str>, ()>) -> bool {
    // Nested `mod` blocks stack: each entry is the full prefix ("a::b::") and
    // the brace depth of the block that owns it (ADR-739).
    let mut prefixes: Vec<(String, usize)> = Vec::new();
    let mut pending: Option<String> = None;
    let mut depth = 0usize;
    let mut look = match lexer.next_token_result() {
        Ok(token) => token,
        Err(_) => return false,
    };
    loop {
        let Some(token) = look else { return true };
        let ahead = match lexer.next_token_result() {
            Ok(token) => token,
            Err(_) => return false,
        };
        if token.is_symbol("{") {
            depth += 1;
            if let Some(name) = pending.take() {
                let outer = prefixes.last().map(|(prefix, _)| prefix.as_str()).unwrap_or("");
                prefixes.push((format!("{outer}{name}::"), depth));
            }
        } else if token.is_symbol("}") {
            depth = depth.saturating_sub(1);
            if prefixes.last().is_some_and(|(_, mod_depth)| depth < *mod_depth) {
                prefixes.pop();
            }
        } else if token.is_keyword("mod")
            && ahead.as_ref().is_some_and(|next| next.kind == "ident")
        {
            pending = Some(ahead.as_ref().unwrap().text.to_string());
        } else if (token.is_keyword("struct") || token.is_keyword("enum"))
            && ahead.as_ref().is_some_and(|next| next.kind == "ident")
        {
            let name = ahead.as_ref().unwrap().text.to_string();
            let prefix = prefixes.last().map(|(prefix, _)| prefix.as_str()).unwrap_or("");
            declared.insert(Cow::Owned(format!("{prefix}{name}")), ());
        }
        look = ahead;
    }
}

/// The nesting cap: a paren's descent costs one unary frame plus the
/// literal's own, so 10,000 nested parens (the deepest pinned test) peaks
/// at 10,001. The cap sits above that and below the debug build's measured
/// stack floor (13,258), so the diagnostic always wins the race with the
/// stack overflow.
const MAX_NESTING_DEPTH: u32 = 12_000;

impl Parser {
    pub fn new(tokens: Vec<Token>, path: &str) -> Self {
        // ManuallyDrop is layout-transparent. Consumed slots are never read again,
        // so taking their contents avoids writing a sentinel back and avoids drop
        // glue over every consumed token at teardown.
        let tokens: Vec<ManuallyDrop<Token>> =
            unsafe { std::mem::transmute(tokens) };
        Self {
            tokens,
            path: path.to_string(),
            index: 0,
            lexer: None,
            lex_error: None,
            streaming: false,
            absolute: 0,
            eof_at: 0,
            last_span: Span::point(0, 1, 1),
            depth: 0,
            declared_structs: default_declared_structs(),
            type_params: FastMap::default(),
            module_prefix: String::new(),
            uses: Vec::new(),
            deferred_types: false,
            pending_types: Vec::new(),
        }
    }

    /// Streaming parser: only a six-token window is ever materialised.
    pub fn from_source(source: &'static str, path: &str) -> Self {
        let mut declared_structs = default_declared_structs();
        if source.contains("struct") || source.contains("enum") {
            let mut names = declared_structs.clone();
            if quick_prescan_struct_names(source, &mut names) {
                declared_structs = names;
            } else {
                let mut names = declared_structs.clone();
                let mut lexer = Lexer::new(source, path);
                if prescan_struct_names(&mut lexer, &mut names) {
                    declared_structs = names;
                }
            }
        }
        Self::from_source_with(source, path, declared_structs, false)
    }

    /// Streaming parser without the struct prescan: a type name that is not yet
    /// declared is resolved after the whole file is parsed.
    fn from_source_deferred(source: &'static str, path: &str) -> Self {
        let declared_structs = default_declared_structs();
        Self::from_source_with(source, path, declared_structs, true)
    }

    fn from_source_with(source: &'static str, path: &str,
                        declared_structs: FastMap<Cow<'static, str>, ()>,
                        deferred_types: bool) -> Self {
        let eof = Token { kind: "eof", text: std::borrow::Cow::Borrowed(""),
                          span: Span::point(0, 1, 1), value: 0 };
        let tokens: Vec<ManuallyDrop<Token>> =
            unsafe { std::mem::transmute(vec![eof; 8]) };
        let mut parser = Self {
            tokens,
            path: path.to_string(),
            index: 0,
            lexer: Some(Lexer::new(source, path)),
            lex_error: None,
            streaming: true,
            absolute: 0,
            eof_at: usize::MAX,
            last_span: Span::point(0, 1, 1),
            depth: 0,
            declared_structs,
            type_params: FastMap::default(),
            module_prefix: String::new(),
            uses: Vec::new(),
            deferred_types,
            pending_types: Vec::new(),
        };
        for k in 0..6 {
            let token = if parser.eof_at != usize::MAX {
                parser.lexer.as_ref().unwrap().eof_token()
            } else {
                match parser.lexer.as_mut().unwrap().next_token_result() {
                    Ok(Some(token)) => token,
                    Ok(None) => {
                        parser.eof_at = k;
                        parser.lexer.as_ref().unwrap().eof_token()
                    }
                    Err(error) => {
                        if parser.lex_error.is_none() { parser.lex_error = Some(error); }
                        parser.eof_at = k;
                        parser.lexer.as_ref().unwrap().eof_token()
                    }
                }
            };
            parser.tokens[k] = ManuallyDrop::new(token);
        }
        parser
    }

    fn slot(&self, offset: usize) -> usize {
        if self.streaming { (self.index + offset) & 7 } else { self.index + offset }
    }

    fn nth(&self, offset: usize) -> Option<&Token> {
        if self.streaming {
            if self.absolute + offset > self.eof_at { return None; }
            Some(&*self.tokens[(self.index + offset) & 7])
        } else {
            self.tokens.get(self.index + offset).map(|value| &**value)
        }
    }

    fn last_kind(&self) -> Option<&'static str> {
        if self.streaming { Some("eof") } else { self.tokens.last().map(|token| token.kind) }
    }

    fn refill(&mut self) {
        if !self.streaming { return; }
        let position = self.absolute + 6;
        if position > self.eof_at { return; }
        let slot = (self.index + 6) & 7;
        let token = match self.lexer.as_mut().unwrap().next_token_result() {
            Ok(Some(token)) => token,
            Ok(None) => {
                self.eof_at = position;
                self.lexer.as_ref().unwrap().eof_token()
            }
            Err(error) => {
                if self.lex_error.is_none() { self.lex_error = Some(error); }
                self.eof_at = position;
                self.lexer.as_ref().unwrap().eof_token()
            }
        };
        self.tokens[slot] = ManuallyDrop::new(token);
    }

    /// Parse top-level functions until end of file.
    pub fn parse_program(&mut self) -> Result<Program, DiagnosticError> {
        if self.last_kind() != Some("eof") {
            let span = self
                .tokens
                .last()
                .map(|token| token.span)
                .unwrap_or_else(|| Span::point(0, 1, 1));
            return Err(fail(
                "E2001",
                "expected a complete token list ending in end of file, found a truncated list",
                "Parse with cairn.parser.parse so the input ends in an 'eof' token.",
                span,
                &self.path,
            ));
        }
        if !self.streaming {
            self.collect_struct_names();
        }
        let mut functions = Vec::new();
        let mut structs = Vec::new();
        let mut enums = Vec::new();
        let mut consts = Vec::new();
        let mut externs = Vec::new();
        let mut private = Vec::new();
        let mut modules = Vec::new();
        let mut first_span: Option<Span> = None;
        let mut last_span: Option<Span> = None;
        while !self.at_end() {
            // `pub` at top level is accepted and changes nothing: every
            // top-level declaration is visible program-wide (ADR-739).
            if self.peek().is_keyword("pub") {
                self.advance();
                if !self.at_declaration_keyword() {
                    return Err(self.expected("a declaration after 'pub'"));
                }
            }
            if self.peek().is_keyword("struct") {
                let declared = self.parse_struct()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                self.declared_structs.insert(declared.name.clone(), ());
                structs.push(declared);
            } else if self.peek().is_keyword("extern") {
                let declared = self.parse_extern()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                externs.push(declared);
            } else if self.peek().is_keyword("const") {
                let declared = self.parse_const()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                consts.push(declared);
            } else if self.peek().is_keyword("enum") {
                let declared = self.parse_enum()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                self.declared_structs.insert(declared.name.clone(), ());
                enums.push(declared);
            } else if self.peek().is_keyword("mod") {
                let mut declared = self.parse_mod(false)?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                for item in &declared.structs {
                    self.declared_structs.insert(item.name.clone(), ());
                }
                for item in &declared.enums {
                    self.declared_structs.insert(item.name.clone(), ());
                }
                functions.extend(declared.functions);
                structs.extend(declared.structs);
                enums.extend(declared.enums);
                consts.extend(declared.consts);
                externs.extend(declared.externs);
                private.extend(declared.private.drain(..));
                modules.extend(declared.modules.drain(..));
            } else if self.peek().is_keyword("fn") {
                let function = self.parse_function()?;
                if first_span.is_none() { first_span = Some(function.span); }
                last_span = Some(function.span);
                functions.push(function);
            } else if self.peek().is_keyword("use") {
                let declared = self.parse_use()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
            } else {
                return Err(self.expected("a function, starting with 'fn'"));
            }
        }
        let span = match (first_span, last_span) {
            (Some(first), Some(last)) => Span::join(first, last),
            _ => self.peek().span,
        };
        Ok(Program { span, functions, structs, enums, consts, externs, private, modules,
                     uses: std::mem::take(&mut self.uses), warnings: Vec::new() })
    }

    /// Whether the current token is a declaration keyword `pub` may introduce
    /// (`fn`, `struct`, `enum`, `const`, `extern` or `mod`); `use` is
    /// deliberately absent while `pub use` re-exports are unsupported.
    fn at_declaration_keyword(&self) -> bool {
        self.peek().is_keyword("fn")
            || self.peek().is_keyword("struct")
            || self.peek().is_keyword("enum")
            || self.peek().is_keyword("const")
            || self.peek().is_keyword("extern")
            || self.peek().is_keyword("mod")
    }

    /// Pre-scan the token list for `struct Name` so the name is a valid type
    /// before its declaration is parsed.
    fn collect_struct_names(&mut self) {
        // A `mod` block prefixes the structs and enums it declares, and nested
        // `mod` blocks stack, so the prescan tracks brace depth per pending
        // module name (ADR-605, ADR-739).
        let mut prefixes: Vec<(String, usize)> = Vec::new();
        let mut pending: Option<String> = None;
        let mut depth = 0usize;
        for index in 0..self.tokens.len().saturating_sub(1) {
            let token = &self.tokens[index];
            if token.is_symbol("{") {
                depth += 1;
                if let Some(name) = pending.take() {
                    let outer = prefixes.last().map(|(prefix, _)| prefix.as_str()).unwrap_or("");
                    prefixes.push((format!("{outer}{name}::"), depth));
                }
                continue;
            }
            if token.is_symbol("}") {
                depth = depth.saturating_sub(1);
                if prefixes.last().is_some_and(|(_, mod_depth)| depth < *mod_depth) {
                    prefixes.pop();
                }
                continue;
            }
            if token.is_keyword("mod") && self.tokens[index + 1].kind == "ident" {
                pending = Some(self.tokens[index + 1].text.to_string());
                continue;
            }
            if (token.is_keyword("struct") || token.is_keyword("enum"))
                && self.tokens[index + 1].kind == "ident"
            {
                let name = self.tokens[index + 1].text.to_string();
                let prefix = prefixes.last().map(|(prefix, _)| prefix.as_str()).unwrap_or("");
                self.declared_structs.insert(Cow::Owned(format!("{prefix}{name}")), ());
            }
        }
    }
    /// `extern fn Name(a: i64, ...) -> i64;`, or without a return type. An
    /// optional string literal before `fn` names the DLL (ADR-613).
    fn parse_extern(&mut self) -> Result<ExternDecl, DiagnosticError> {
        let start = self.expect_keyword("extern")?;
        let dll = if self.peek().kind == "str" {
            Some(self.advance().text.into_owned())
        } else {
            None
        };
        self.expect_keyword("fn")?;
        let name = self.expect_ident("a foreign function name")?;
        self.expect_symbol("(")?;
        let mut parameters = Vec::new();
        if !self.peek().is_symbol(")") {
            parameters.push(self.parse_parameter()?);
            while self.peek().is_symbol(",") {
                self.advance();
                parameters.push(self.parse_parameter()?);
            }
        }
        self.expect_symbol(")")?;
        let return_type = if self.peek().is_symbol("->") {
            self.advance();
            let (_size, type_name) = self.parse_type(false, false)?;
            Some(type_name)
        } else {
            None
        };
        let semi = self.expect_symbol(";")?;
        Ok(ExternDecl {
            span: Span::join(start.span, semi.span),
            dll,
            name: name.text,
            parameters,
            return_type,
        })
    }
    /// `const NAME: T = expr;`, evaluated once by semantic analysis.
    fn parse_const(&mut self) -> Result<ConstDecl, DiagnosticError> {
        let start = self.expect_keyword("const")?;
        let name = self.expect_ident("a constant name")?;
        self.expect_symbol(":")?;
        let (array_size, type_name) = self.parse_type(true, false)?;
        self.expect_symbol("=")?;
        let value = if array_size.is_some() && self.peek().is_symbol("[") {
            self.parse_array_literal()?
        } else {
            self.parse_expression(1)?
        };
        let semi = self.expect_symbol(";")?;
        Ok(ConstDecl {
            span: Span::join(start.span, semi.span),
            name: name.text,
            type_name,
            array_size,
            value,
        })
    }
    /// `enum Name { Variant, Variant(T, ...), ... }`.
    fn parse_enum(&mut self) -> Result<EnumDecl, DiagnosticError> {
        let start = self.expect_keyword("enum")?;
        let name = self.expect_ident("an enum name")?;
        self.expect_symbol("{")?;
        let mut variants = Vec::new();
        while !self.peek().is_symbol("}") && !self.at_end() {
            let variant = self.expect_ident("a variant name")?;
            let mut payload = Vec::new();
            let mut end = variant.span;
            if self.peek().is_symbol("(") {
                self.advance();
                while !self.peek().is_symbol(")") && !self.at_end() {
                    // A payload may be a scalar, f64 or a slice `[]T` (ADR-735).
                    let (_size, type_name) = self.parse_type(false, true)?;
                    payload.push(type_name);
                    if self.peek().is_symbol(",") { self.advance(); } else { break; }
                }
                let close = self.expect_symbol(")")?;
                end = close.span;
            }
            variants.push(VariantDecl {
                span: Span::join(variant.span, end),
                name: variant.text,
                payload,
            });
            if self.peek().is_symbol(",") { self.advance(); } else { break; }
        }
        let close = self.expect_symbol("}")?;
        Ok(EnumDecl {
            span: Span::join(start.span, close.span),
            name: name.text,
            variants,
        })
    }

    /// `match value { Variant(a, b) => { ... } ... }`; always a statement.
    fn parse_match(&mut self) -> Result<Stmt, DiagnosticError> {
        let start = self.expect_keyword("match")?;
        let scrutinee = self.parse_expression(1)?;
        self.expect_symbol("{")?;
        let mut arms = Vec::new();
        while !self.peek().is_symbol("}") && !self.at_end() {
            let variant = self.expect_ident("a variant name")?;
            let mut variant_text = variant.text.clone();
            let mut arm_span = variant.span;
               // A qualified `mod::Variant` pattern, including nested
               // `a::b::Variant` (ADR-610, ADR-739).
               while self.peek().is_symbol(":")
                   && self.nth(1).map(|token| token.is_symbol(":")) == Some(true)
                   && self.nth(2).map(|token| token.kind == "ident") == Some(true)
               {
                   self.advance();
                   self.advance();
                   let member = self.expect_ident("a variant name")?;
                   variant_text = std::borrow::Cow::Owned(format!("{}::{}", variant_text, member.text));
                   arm_span = Span::join(arm_span, member.span);
               }
            if variant_text.contains("::") {
                variant_text = std::borrow::Cow::Owned(self.rewrite_use_prefix(&variant_text));
            }
            let mut bindings = Vec::new();
            if self.peek().is_symbol("(") {
                self.advance();
                while !self.peek().is_symbol(")") && !self.at_end() {
                    let binding = self.expect_ident("a payload binding")?;
                    bindings.push(binding.text);
                    if self.peek().is_symbol(",") { self.advance(); } else { break; }
                }
                let close = self.expect_symbol(")")?;
                arm_span = Span::join(arm_span, close.span);
            }
            self.expect_symbol("=>")?;
            let body = self.parse_block()?;
            let span = Span::join(arm_span, body.span);
            arms.push(MatchArm {
                span,
                variant: variant_text,
                bindings,
                body,
                tag: 0,
                offsets: Vec::new(),
                source_offsets: Vec::new(),
                binding_widths: Vec::new(),
            });
        }
        let close = self.expect_symbol("}")?;
        Ok(Stmt::Match {
            span: Span::join(start.span, close.span),
            scrutinee: Box::new(scrutinee),
            arms,
            tag_slot: -1,
            payload_slots: 0,
        })
    }
    /// `struct Name { field: T, ... }`, fields in declaration order.
    fn parse_struct(&mut self) -> Result<StructDecl, DiagnosticError> {
        let start = self.expect_keyword("struct")?;
        let name = self.expect_ident("a struct name")?;
        self.expect_symbol("{")?;
        let mut fields = Vec::new();
        while !self.peek().is_symbol("}") && !self.at_end() {
            let field = self.expect_ident("a field name")?;
            self.expect_symbol(":")?;
            // A field may be a scalar, f64 or a slice `[]T` (ADR-734).
            let (_size, type_name) = self.parse_type(false, true)?;
            let previous = self.last_span;
            fields.push(FieldDecl {
                span: Span::join(field.span, previous),
                name: field.text,
                type_name,
            });
            if self.peek().is_symbol(",") {
                self.advance();
            } else {
                break;
            }
        }
        let close = self.expect_symbol("}")?;
        Ok(StructDecl {
            span: Span::join(start.span, close.span),
            name: name.text,
            fields,
        })
    }

    /// `mod name { ... }`: declarations inside register under `name::decl`, so a
    /// qualified call `name::decl(...)` resolves like any other function name.
    /// A member marked `pub` is visible outside the module; every other member
    /// (function, constant, struct, enum, extern or nested module) is private
    /// to the module and the modules nested in it (ADR-739). A nested `mod`
    /// block registers under `outer::inner::`. `mark_private` is true when
    /// this module block itself is nested and not `pub`.
    fn parse_mod(&mut self, mark_private: bool) -> Result<Program, DiagnosticError> {
        let start = self.expect_keyword("mod")?;
        let module = self.expect_ident("a module name")?;
        self.expect_symbol("{")?;
        let outer_prefix = self.module_prefix.clone();
        let prefix = format!("{}{}::", outer_prefix, module.text);
        self.module_prefix = prefix.clone();
        let full_name: Cow<'static, str> = Cow::Owned(format!("{}{}", outer_prefix, module.text));
        let mut modules: Vec<(Span, Cow<'static, str>)> = vec![(start.span, full_name.clone())];
        let mut private: Vec<Cow<'static, str>> = Vec::new();
        if mark_private {
            private.push(full_name);
        }
        let mut functions = Vec::new();
        let mut structs = Vec::new();
        let mut enums = Vec::new();
        let mut consts = Vec::new();
        let mut externs = Vec::new();
        let mut first_span: Option<Span> = None;
        let mut last_span: Option<Span> = None;
        while !self.peek().is_symbol("}") {
            if self.at_end() {
                return Err(self.expected("a declaration inside 'mod'"));
            }
            let mut public = false;
            if self.peek().is_keyword("pub") {
                self.advance();
                public = true;
                if !self.at_declaration_keyword() {
                    return Err(self.expected("a declaration after 'pub'"));
                }
            }
            if self.peek().is_keyword("fn") {
                let mut function = self.parse_function()?;
                if first_span.is_none() { first_span = Some(function.span); }
                last_span = Some(function.span);
                function.name = std::borrow::Cow::Owned(format!("{}{}", prefix, function.name));
                if !public { private.push(function.name.clone()); }
                functions.push(function);
            } else if self.peek().is_keyword("const") {
                let mut declared = self.parse_const()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                declared.name = std::borrow::Cow::Owned(format!("{}{}", prefix, declared.name));
                if !public { private.push(declared.name.clone()); }
                consts.push(declared);
            } else if self.peek().is_keyword("struct") {
                let mut declared = self.parse_struct()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                declared.name = std::borrow::Cow::Owned(format!("{}{}", prefix, declared.name));
                if !public { private.push(declared.name.clone()); }
                structs.push(declared);
            } else if self.peek().is_keyword("enum") {
                let mut declared = self.parse_enum()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                declared.name = std::borrow::Cow::Owned(format!("{}{}", prefix, declared.name));
                for variant in &mut declared.variants {
                    variant.name = std::borrow::Cow::Owned(format!("{}{}", prefix, variant.name));
                }
                if !public {
                    private.push(declared.name.clone());
                    for variant in &declared.variants {
                        private.push(variant.name.clone());
                    }
                }
                enums.push(declared);
            } else if self.peek().is_keyword("extern") {
                let mut declared = self.parse_extern()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                declared.name = std::borrow::Cow::Owned(format!("{}{}", prefix, declared.name));
                if !public { private.push(declared.name.clone()); }
                externs.push(declared);
            } else if self.peek().is_keyword("use") {
                // `use` is scoped to this module and the modules nested in it;
                // the declaration list is collected program-wide by the parser
                // and validated in sema (ADR-740).
                if public {
                    return Err(self.expected("a declaration other than 'use' after 'pub'"));
                }
                let declared = self.parse_use()?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
            } else if self.peek().is_keyword("mod") {
                // A nested inline module: `mod a { mod b { ... } }` gives
                // `a::b::member` paths (ADR-739). The nested module itself is
                // private unless marked `pub`.
                let mut declared = self.parse_mod(!public)?;
                if first_span.is_none() { first_span = Some(declared.span); }
                last_span = Some(declared.span);
                for item in &declared.structs {
                    self.declared_structs.insert(item.name.clone(), ());
                }
                for item in &declared.enums {
                    self.declared_structs.insert(item.name.clone(), ());
                }
                functions.extend(declared.functions);
                structs.extend(declared.structs);
                enums.extend(declared.enums);
                consts.extend(declared.consts);
                externs.extend(declared.externs);
                private.extend(declared.private.drain(..));
                modules.extend(declared.modules.drain(..));
            } else {
                return Err(self.expected("a declaration inside 'mod'"));
            }
        }
        self.module_prefix = outer_prefix;
        let close = self.expect_symbol("}")?;
        let span = match (first_span, last_span) {
            (Some(first), Some(last)) => Span::join(Span::join(start.span, close.span), Span::join(first, last)),
            _ => Span::join(start.span, close.span),
        };
        Ok(Program { span, functions, structs, enums, consts, externs, private, modules, uses: Vec::new(), warnings: Vec::new() })
    }

    /// `use path::to::member [as alias];` (ADR-740): the bound name (`alias` or
    /// the last path segment) joins the parser's `declared_structs` so the type
    /// position accepts it; sema validates the target and resolves the alias.
    fn parse_use(&mut self) -> Result<UseDecl, DiagnosticError> {
        let start = self.expect_keyword("use")?;
        let first = self.expect_ident("a name after 'use'")?;
        let mut path = first.text.to_string();
        loop {
            let colon = self.peek().is_symbol(":")
                && self.nth(1).map(|t| t.is_symbol(":")) == Some(true)
                && self.nth(2).map(|t| t.kind == "ident") == Some(true);
            if !colon { break; }
            self.advance();
            self.advance();
            let member = self.expect_ident("a name after '::'")?;
            path.push_str("::");
            path.push_str(&member.text);
        }
        let bound = if self.peek().is_keyword("as") {
            self.advance();
            self.expect_ident("an alias after 'as'")?.text
        } else {
            Cow::Owned(path.rsplit("::").next().unwrap_or(&path).to_string())
        };
        let semi = self.expect_symbol(";")?;
        let module: Cow<'static, str> =
            Cow::Owned(self.module_prefix.trim_end_matches("::").to_string());
        self.declared_structs.insert(bound.clone(), ());
        let declared = UseDecl {
            span: Span::join(start.span, semi.span),
            module,
            path: Cow::Owned(path),
            bound,
        };
        self.uses.push(declared.clone());
        Ok(declared)
    }

    /// Rewrite a qualified name's leading module alias (`g::member` with
    /// `use geo as g;`) to its canonical path using the parser's `use` list in
    /// enclosing-module scope (ADR-740). Local bindings cannot shadow a
    /// qualified path, so this is purely syntactic.
    fn rewrite_use_prefix(&self, name: &str) -> String {
        let Some((first, rest)) = name.split_once("::") else {
            return name.to_string();
        };
        if self.uses.is_empty() {
            return name.to_string();
        }
        let mut scope: Option<&str> = Some(self.module_prefix.trim_end_matches("::"));
        while let Some(module) = scope {
            if let Some(decl) = self.uses.iter().rev()
                .find(|decl| decl.module == module && decl.bound == first)
            {
                return format!("{}::{}", decl.path, rest);
            }
            scope = if module.is_empty() {
                None
            } else {
                match module.rfind("::") {
                    Some(index) => Some(&module[..index]),
                    None => Some(""),
                }
            };
        }
        name.to_string()
    }

    /// `fn name(a: i64, ...) -> i64 { ... }`.
    fn parse_function(&mut self) -> Result<Function, DiagnosticError> {
        let start = self.expect_keyword("fn")?;
        let name = self.expect_ident("a function name")?;
        // `fn name<T, ...>` declares a generic function template (ADR-738):
        // the type parameters are valid type names in its signature and body.
        let mut type_params: Vec<Cow<'static, str>> = Vec::new();
        let mut local_params: FastMap<Cow<'static, str>, ()> = FastMap::default();
        if self.peek().is_symbol("<") {
            self.advance();
            loop {
                let token = self.peek().clone();
                if token.kind != "ident" {
                    return Err(fail(
                        "E2002",
                        "expected a type parameter name",
                        "Write 'fn name<T>(...)' with an identifier such as T.",
                        token.span,
                        &self.path,
                    ));
                }
                if TYPE_NAMES.contains(&token.text.as_ref()) {
                    return Err(fail(
                        "E2002",
                        &format!("'{}' is a scalar type name, not a type parameter", token.text),
                        "Use a distinct identifier such as T; the scalar names are fixed.",
                        token.span,
                        &self.path,
                    ));
                }
                if self.declared_structs.contains_key(token.text.as_ref()) {
                    return Err(fail(
                        "E2002",
                        &format!("type parameter '{}' shadows a declared type", token.text),
                        "Rename the type parameter.",
                        token.span,
                        &self.path,
                    ));
                }
                if local_params.contains_key(token.text.as_ref()) {
                    return Err(fail(
                        "E2002",
                        &format!("type parameter '{}' is declared twice", token.text),
                        "Give each type parameter a distinct name.",
                        token.span,
                        &self.path,
                    ));
                }
                self.advance();
                local_params.insert(token.text.clone(), ());
                type_params.push(token.text);
                if self.peek().is_symbol(",") {
                    self.advance();
                } else {
                    break;
                }
            }
            self.expect_symbol(">")?;
        }
        let previous_params = std::mem::replace(&mut self.type_params, local_params);
        self.expect_symbol("(")?;
        let mut parameters = Vec::new();
        if !self.peek().is_symbol(")") {
            parameters.push(self.parse_parameter()?);
            while self.peek().is_symbol(",") {
                self.advance();
                parameters.push(self.parse_parameter()?);
            }
        }
        self.expect_symbol(")")?;
        self.expect_symbol("->")?;
        let (_size, return_type) = self.parse_type(false, true)?;
        let body = self.parse_block()?;
        self.type_params = previous_params;
        let span = Span::join(start.span, body.span);
        Ok(Function {
            span,
            name: name.text,
            type_params,
            parameters,
            return_type,
            body,
            slots: 0,
        })
    }

    /// One `name: i64` or `name: [N]i64` parameter; an array parameter passes
    /// the caller's array by reference.
    fn parse_parameter(&mut self) -> Result<Parameter, DiagnosticError> {
        let name = self.expect_ident("a parameter name")?;
        self.expect_symbol(":")?;
        let (size, type_name) = self.parse_type(true, true)?;
        let previous = self.last_span;
        Ok(Parameter {
            span: Span::join(name.span, previous),
            name: name.text,
            type_name,
            slot: -1,
            array_size: size,
        })
    }

    /// One type: `i64`, or `[N]i64` where arrays are allowed; answers `(size, name)`.
    /// `fn(T, ...) -> R` (ADR-737): a function-value type. Parameters and the
    /// return type are scalar type names, at most four parameters; the type is
    /// stored canonically as `fn(a,b)->r`. Valid where `allow_slice` is: local,
    /// parameter and return positions (fields and payloads are rejected later
    /// by semantic analysis).
    fn parse_function_type(&mut self, allow: bool) -> Result<(Option<usize>, String), DiagnosticError> {
        let start = self.advance();
        if !allow {
            return Err(fail(
                "E2002",
                "a function type needs a local, parameter or return position",
                "Write 'fn(i64) -> i64' in a declaration.",
                start.span,
                &self.path,
            ));
        }
        self.expect_symbol("(")?;
        let mut parameters: Vec<String> = Vec::new();
        while !self.peek().is_symbol(")") && !self.at_end() {
            let token = self.peek().clone();
            if token.kind != "ident" || !TYPE_NAMES.contains(&token.text.as_ref()) {
                return Err(fail(
                    "E2002",
                    "a function type takes scalar parameter types",
                    "Use i64, f64, usize, u8, u32 or u64.",
                    token.span,
                    &self.path,
                ));
            }
            if parameters.len() == 4 {
                return Err(fail(
                    "E2002",
                    "a function type takes at most four parameters",
                    "Move the extras into a struct or pass fewer values.",
                    token.span,
                    &self.path,
                ));
            }
            self.advance();
            parameters.push(token.text.into_owned());
            if self.peek().is_symbol(",") { self.advance(); } else { break; }
        }
        self.expect_symbol(")")?;
        self.expect_symbol("->")?;
        let ret = self.peek().clone();
        if ret.kind != "ident" || !TYPE_NAMES.contains(&ret.text.as_ref()) {
            return Err(fail(
                "E2002",
                "a function type returns a scalar type",
                "Use i64, f64, usize, u8, u32 or u64.",
                ret.span,
                &self.path,
            ));
        }
        self.advance();
        Ok((None, format!("fn({})->{}", parameters.join(","), ret.text)))
    }

    fn parse_type(&mut self, allow_array: bool, allow_slice: bool) -> Result<(Option<usize>, String), DiagnosticError> {
        if self.peek().kind == "keyword" && self.peek().text == "fn" {
            return self.parse_function_type(allow_slice);
        }
        if self.peek().is_symbol("[") {
            let open_bracket = self.advance();
            if self.peek().is_symbol("]") {
                self.advance();
                let element = self.peek().clone();
                if element.kind == "ident" && self.type_params.contains_key(element.text.as_ref()) {
                    return Err(fail(
                        "E2002",
                        "a type parameter cannot be a slice element type",
                        "Use a concrete scalar: []i64, []f64, []usize, []u8, []u32 or []u64.",
                        element.span,
                        &self.path,
                    ));
                }
                if element.kind != "ident" || !TYPE_NAMES.contains(&element.text.as_ref()) {
                    return Err(self.expected("an element type name"));
                }
                self.advance();
                if !allow_slice {
                    return Err(fail(
                        "E2002",
                        "a slice type needs a local, parameter or return position",
                        "Write '[]u8' in a declaration.",
                        open_bracket.span,
                        &self.path,
                    ));
                }
                return Ok((None, format!("[]{}", element.text)));
            }
            let count = self.peek().clone();
            if count.kind != "int" {
                return Err(self.expected("an array length"));
            }
            self.advance();
            self.expect_symbol("]")?;
            let element = self.peek().clone();
            if element.kind != "ident" || !TYPE_NAMES.contains(&element.text.as_ref()) {
                return Err(self.expected("an element type name"));
            }
            self.advance();
            if !allow_array {
                return Err(fail(
                    "E2002",
                    "an array type needs a local 'let' or 'var' binding",
                    "Arrays bind to locals and to parameters ('a: [N]i64' passes a reference); return types stay 'i64'.",
                    open_bracket.span,
                    &self.path,
                ));
            }
            return Ok((Some(count.value as usize), element.text.into_owned()));
        }
        if self.peek().is_symbol("*") {
            let star = self.advance();
            let element = self.peek().clone();
            if element.kind != "ident" {
                return Err(self.expected("the pointer type '*u8' or '*Struct'"));
            }
            // `*u8`, `*Struct`, or a qualified `*mod::Struct` / `*a::b::Struct`
            // (ADR-732, ADR-739).
            let mut target = element.text.to_string();
            let mut consumed = 1usize;
            loop {
                if self.nth(consumed).map(|t| t.is_symbol(":")) == Some(true)
                    && self.nth(consumed + 1).map(|t| t.is_symbol(":")) == Some(true)
                    && self.nth(consumed + 2).map(|t| t.kind == "ident") == Some(true)
                {
                    let member = self.nth(consumed + 2).unwrap();
                    target = format!("{}::{}", target, member.text);
                    consumed += 3;
                } else {
                    break;
                }
            }
            for _ in 0..consumed {
                self.advance();
            }
            if !allow_array {
                return Err(fail(
                    "E2002",
                    "a pointer type needs a local, parameter or return position",
                    "Write '*u8' or '*StructName' in a declaration.",
                    star.span,
                    &self.path,
                ));
            }
            if target != "u8" && !self.declared_structs.contains_key(target.as_str()) {
                if let Some(qualified) = self.resolve_scoped_type(&target) {
                    target = qualified;
                } else if self.deferred_types {
                    self.pending_types.push(Cow::Owned(target.clone()));
                } else {
                    return Err(fail(
                        "E2002",
                        &format!("unknown type '*{}'", target),
                        "Declare the struct first; '*u8' and '*StructName' are the pointer types.",
                        star.span,
                        &self.path,
                    ));
                }
            }
            return Ok((None, format!("*{}", target)));
        }
        let token = self.peek().clone();
        if token.kind != "ident" {
            return Err(self.expected("a type name"));
        }
        // A qualified `mod::Type` name, including nested `a::b::Type` (ADR-605,
        // ADR-739).
        if self.nth(1).map(|t| t.is_symbol(":")) == Some(true)
            && self.nth(2).map(|t| t.is_symbol(":")) == Some(true)
            && self.nth(3).map(|t| t.kind == "ident") == Some(true)
        {
            let mut qualified = token.text.to_string();
            let mut consumed = 1usize;
            loop {
                if self.nth(consumed).map(|t| t.is_symbol(":")) == Some(true)
                    && self.nth(consumed + 1).map(|t| t.is_symbol(":")) == Some(true)
                    && self.nth(consumed + 2).map(|t| t.kind == "ident") == Some(true)
                {
                    let member = self.nth(consumed + 2).unwrap();
                    qualified = format!("{}::{}", qualified, member.text);
                    consumed += 3;
                } else {
                    break;
                }
            }
            // A module alias prefix (`g::Point` with `use geo as g;`) rewrites
            // to its canonical type name before the declared-name check
            // (ADR-740).
            qualified = self.rewrite_use_prefix(&qualified);
            if !self.declared_structs.contains_key(qualified.as_str()) {
                if self.deferred_types {
                    self.pending_types.push(Cow::Owned(qualified.clone()));
                } else {
                    return Err(fail(
                        "E2002",
                        &format!("unknown type '{}'", qualified),
                        "Declare the struct inside its module first.",
                        token.span,
                        &self.path,
                    ));
                }
            }
            for _ in 0..consumed {
                self.advance();
            }
            return Ok((None, qualified));
        }
        // A struct name (or a generic type parameter of the enclosing function,
        // ADR-738) is a valid type; inside a `mod` block an unqualified member
        // type name resolves to the enclosing module first (ADR-739).
        let scalar = matches!(token.text.as_ref(), "i64" | "f64" | "usize" | "u8" | "u32" | "u64" | "str");
        let mut type_name = token.text.clone();
        if !scalar
            && !self.declared_structs.contains_key(token.text.as_ref())
            && !self.type_params.contains_key(token.text.as_ref())
        {
            match self.resolve_scoped_type(token.text.as_ref()) {
                Some(qualified) => type_name = Cow::Owned(qualified),
                None => {
                    if self.deferred_types {
                        self.pending_types.push(token.text.clone());
                    } else {
                        return Err(fail(
                            "E2002",
                            &format!("unknown type '{}'", token.text),
                            "Cairn has seven types: i64, f64, usize, u8, u32, u64 and str; write one of them.",
                            token.span,
                            &self.path,
                        ));
                    }
                }
            }
        }
        self.advance();
        Ok((None, type_name.into_owned()))
    }

    /// Resolve a bare struct or enum type name against the enclosing inline
    /// module scopes, innermost first (`a::b::Name`, then `a::Name`); answers
    /// None at top level or when no enclosing module declares the type
    /// (ADR-739).
    fn resolve_scoped_type(&self, name: &str) -> Option<String> {
        let mut prefix = self.module_prefix.as_str();
        while !prefix.is_empty() {
            let candidate = format!("{prefix}{name}");
            if self.declared_structs.contains_key(candidate.as_str()) {
                return Some(candidate);
            }
            let trimmed = prefix.trim_end_matches("::");
            prefix = match trimmed.rfind("::") {
                Some(index) => &trimmed[..index + 2],
                None => "",
            };
        }
        None
    }

    /// A `[` elements `]` literal; `[v; N]` expands to N copies evaluated in element order.
    fn parse_array_literal(&mut self) -> Result<Expr, DiagnosticError> {
        let open_bracket = self.expect_symbol("[")?;
        let mut span = open_bracket.span;
        if self.peek().is_symbol("]") {
            let close = self.advance();
            return Ok(Expr::ArrayLiteral {
                span: Span::join(span, close.span),
                elements: Vec::new(),
            });
        }
        let first = self.parse_expression(1)?;
        if self.peek().is_symbol(";") {
            self.advance();
            let count = self.peek().clone();
            if count.kind != "int" {
                return Err(self.expected("an integer fill count"));
            }
            self.advance();
            let close = self.expect_symbol("]")?;
            span = Span::join(span, close.span);
            if count.value > 8 {
                if let Some(value) = fill_literal(&first) {
                    // Codegen emits one uniform-fill loop for large uniform arrays, so keep
                    // a single node instead of cloning the literal once per element.
                    return Ok(Expr::ArrayFill {
                        span,
                        value: Box::new(value),
                        count: count.value as usize,
                    });
                }
            }
            let mut expanded = Vec::new();
            for _ in 0..count.value {
                expanded.push(clone_expression(&first, 1, |what| self.expected(what))?);
            }
            return Ok(Expr::ArrayLiteral { span, elements: expanded });
        }
        let mut elements = vec![first];
        while self.peek().is_symbol(",") {
            self.advance();
            elements.push(self.parse_expression(1)?);
        }
        let close = self.expect_symbol("]")?;
        span = Span::join(span, close.span);
        Ok(Expr::ArrayLiteral { span, elements })
    }

    /// `{ statement* }`.
    fn parse_block(&mut self) -> Result<Block, DiagnosticError> {
        self.enter()?;
        let result = self.parse_block_uncapped();
        self.depth -= 1;
        result
    }

    fn parse_block_uncapped(&mut self) -> Result<Block, DiagnosticError> {
        let start = self.expect_symbol("{")?;
        let mut statements = Vec::new();
        while !self.peek().is_symbol("}") {
            if self.at_end() {
                return Err(self.expected("'}' to close the block"));
            }
            statements.push(self.parse_statement()?);
        }
        let end = self.expect_symbol("}")?;
        Ok(Block {
            span: Span::join(start.span, end.span),
            statements,
        })
    }

    /// Dispatch on the first token of one statement.
    fn parse_statement(&mut self) -> Result<Stmt, DiagnosticError> {
        let token = self.peek();
        let span = token.span;
        match token.kind {
            "keyword" => match token.text.as_ref() {
                "let" | "var" => return self.parse_binding(),
                "if" => return self.parse_if(),
                "while" => return self.parse_while(),
                "for" => return self.parse_for(),
                "match" => return self.parse_match(),
                "return" => return self.parse_return(),
                "break" => {
                    self.advance();
                    let semi = self.expect_symbol(";")?;
                    return Ok(Stmt::Break { span: Span::join(span, semi.span) });
                }
                "continue" => {
                    self.advance();
                    let semi = self.expect_symbol(";")?;
                    return Ok(Stmt::Continue { span: Span::join(span, semi.span) });
                }
                _ => {}
            },
            "symbol" if token.text == "{" => {
                return Ok(Stmt::Block(self.parse_block()?));
            }
            _ => {}
        }
        self.parse_expression_statement()
    }

    /// `let|var name: i64 = expr;` or `let|var name: [N]i64 = literal;`.
    fn parse_binding(&mut self) -> Result<Stmt, DiagnosticError> {
        let keyword = self.advance();
        let name = self.expect_ident("a binding name")?;
        self.expect_symbol(":")?;
        let (size, type_name) = self.parse_type(true, true)?;
        self.expect_symbol("=")?;
        let value = if size.is_some() && self.peek().is_symbol("[") {
            self.parse_array_literal()?
        } else {
            self.parse_expression(1)?
        };
        let semi = self.expect_symbol(";")?;
        Ok(Stmt::Let {
            span: Span::join(keyword.span, semi.span),
            name: name.text,
            mutable: keyword.text == "var",
            value,
            slot: -1,
            array_size: size,
            type_name,
        })
    }

    /// `if expr block [else (if | block)]`.
    fn parse_if(&mut self) -> Result<Stmt, DiagnosticError> {
        let start = self.expect_keyword("if")?;
        let condition = self.parse_expression(1)?;
        let then_block = self.parse_block()?;
        let mut end_span = then_block.span;
        let else_block = if self.peek().is_keyword("else") {
            self.advance();
            let block = if self.peek().is_keyword("if") {
                let nested = self.parse_if()?;
                let span = nested.span();
                Block { span, statements: vec![nested] }
            } else {
                self.parse_block()?
            };
            end_span = block.span;
            Some(Box::new(block))
        } else {
            None
        };
        Ok(Stmt::If {
            span: Span::join(start.span, end_span),
            condition,
            then_block,
            else_block,
        })
    }

    /// `while expr block`.
    fn parse_while(&mut self) -> Result<Stmt, DiagnosticError> {
        let start = self.expect_keyword("while")?;
        let condition = self.parse_expression(1)?;
        let body = self.parse_block()?;
        Ok(Stmt::While {
            span: Span::join(start.span, body.span),
            condition,
            body,
            countdown: false,
        })
    }

    /// `for name in start..end block`, with `..=` for the inclusive upper bound.
    fn parse_for(&mut self) -> Result<Stmt, DiagnosticError> {
        let start = self.expect_keyword("for")?;
        let name = self.expect_ident("a loop variable name")?;
        self.expect_keyword("in")?;
        let lower = self.parse_expression(1)?;
        let token = self.peek().clone();
        let inclusive = if token.is_symbol("..") {
            self.advance();
            false
        } else if token.is_symbol("..=") {
            self.advance();
            true
        } else {
            return Err(fail(
                "E2005",
                "expected '..' or '..=' in the for range",
                "Write 'for i in 0..10 { ... }' or 'for i in 0..=10 { ... }'.",
                token.span,
                &self.path,
            ));
        };
        let upper = self.parse_expression(1)?;
        let body = self.parse_block()?;
        Ok(Stmt::For {
            span: Span::join(start.span, body.span),
            name: name.text,
            start: Box::new(lower),
            end: Box::new(upper),
            inclusive,
            body,
            slot: -1,
        })
    }

    /// `return expr;`.
    fn parse_return(&mut self) -> Result<Stmt, DiagnosticError> {
        let start = self.expect_keyword("return")?;
        let value = self.parse_expression(1)?;
        let semi = self.expect_symbol(";")?;
        Ok(Stmt::Return { span: Span::join(start.span, semi.span), value })
    }

    /// An assignment to a name (or an array element), or a call whose value is discarded.
    fn parse_expression_statement(&mut self) -> Result<Stmt, DiagnosticError> {
        let start_span = self.peek().span;
        // Generated straight-line programs repeat the same assignment shape thousands
        // of times. The general parser builds an intermediate Name expression for the
        // target and re-enters expression parsing twice; this exact six-token shape
        // consumes the tokens directly and builds only the nodes that survive.
        let simple = self.peek().kind == "ident"
            && self.nth(1).is_some_and(|t| t.is_symbol("="))
            && self.nth(2).is_some_and(|t| t.kind == "ident")
            && self.nth(3).is_some_and(|t| t.is_symbol("+"))
            && self.nth(4).is_some_and(|t| t.kind == "int" || t.kind == "ident")
            && self.nth(5).is_some_and(|t| t.is_symbol(";"));
        if simple {
            let name = self.advance();
            self.advance();
            let left = self.advance();
            self.advance();
            let right = self.advance();
            let semi = self.advance();
            let right_node = if right.kind == "int" {
                Expr::IntLiteral { span: right.span, value: right.value as i128 }
            } else {
                Expr::Name { span: right.span, name: right.text, slot: -1 }
            };
            let value = Expr::Binary {span: Span::join(left.span, right.span),
                op: Op::lit("+"),
                children: Box::new(crate::syntax::ExprPair { left: Expr::Name {
                    span: left.span,
                    name: left.text,
                    slot: -1,
                }, right: right_node })};
            return Ok(Stmt::Assign {
                span: Span::join(start_span, semi.span),
                name: name.text,
                value,
                slot: -1,
                index: None,
                field: None,
                temp_slot: None,
                array_size: None,
                float: false,
                elem_size: 8,
                aggregate: 0,
            });
        }
        let expression = self.parse_expression(1)?;
        if self.peek().is_symbol("=") {
            if let Expr::Index { operand, index, .. } = expression {
                // Consume the parsed target so its name and index move into
                // the assignment node instead of being cloned a second time.
                let name = match *operand {
                    Expr::Name { name, .. } => name,
                    other => return Err(fail(
                        "E2003",
                        "only an array element can be index-assigned",
                        "Write 'a[expression] = value;' with `a` a 'var' array.",
                        other.span(),
                        &self.path,
                    )),
                };
                let index = *index;
                self.advance();
                let value = self.parse_expression(1)?;
                let semi = self.expect_symbol(";")?;
                return Ok(Stmt::Assign {
                    span: Span::join(start_span, semi.span),
                    name: name,
                    value,
                    slot: -1,
                    index: Some(Box::new(index)),
                    field: None,
                    temp_slot: None,
                    array_size: None,
                    float: false,
                    elem_size: 8,
                    aggregate: 0,
                });
            }
            if let Expr::Field { span: field_span, operand, name: field_name, .. } = expression {
                let name = match *operand {
                    Expr::Name { name, .. } => name,
                    other => return Err(fail(
                        "E2003",
                        "only a variable field can be assigned",
                        "Write 'p.x = value;' with `p` a 'var' struct.",
                        other.span(),
                        &self.path,
                    )),
                };
                self.advance();
                let value = self.parse_expression(1)?;
                let semi = self.expect_symbol(";")?;
                return Ok(Stmt::Assign {
                    span: Span::join(start_span, semi.span),
                    name,
                    value,
                    slot: -1,
                    index: None,
                    field: Some(Box::new(Expr::Name { span: field_span, name: field_name, slot: -1 })),
                    temp_slot: None,
                    array_size: None,
                    float: false,
                    elem_size: 8,
                    aggregate: 0,
                });
            }
            let name = match expression {
            Expr::Name { name, .. } => name,
                other => return Err(fail(
                    "E2003",
                    "only a variable name can be assigned",
                    "Write 'name = expression;' with a name declared by 'var'.",
                    other.span(),
                    &self.path,
                )),
            };
            self.advance();
            let value = self.parse_expression(1)?;
            let semi = self.expect_symbol(";")?;
            return Ok(Stmt::Assign {
                span: Span::join(start_span, semi.span),
                name: name,
                value,
                slot: -1,
                index: None,
                field: None,
                temp_slot: None,
                array_size: None,
                float: false,
                elem_size: 8,
                aggregate: 0,
            });
        }
        let semi = self.expect_symbol(";")?;
        if !matches!(expression.unwrap_parens(), Expr::Call { .. }) {
            return Err(fail(
                "E2004",
                "this expression has no effect",
                "Assign it to a 'let' or 'var', or call a function instead.",
                expression.span(),
                &self.path,
            ));
        }
        Ok(Stmt::ExprStmt {
            span: Span::join(start_span, semi.span),
            expression,
        })
    }

    /// Precedence climbing: parse operators at least as tight as `minimum`.
    /// The recursion gate shared by expressions, unary chains and blocks: a
    /// pathological source raises E2006 with a fix instead of exhausting the
    /// thread stack (the cap sits below the measured stack floor, so the
    /// diagnostic always wins the race).
    fn enter(&mut self) -> Result<(), DiagnosticError> {
        self.depth += 1;
        if self.depth > MAX_NESTING_DEPTH {
            let span = self.peek().span;
            self.depth -= 1;
            return Err(fail("E2006", "expression nests too deeply",
                "Flatten the expression, or split it across statements.",
                span, &self.path));
        }
        Ok(())
    }

    fn parse_expression(&mut self, minimum: u8) -> Result<Expr, DiagnosticError> {
        self.parse_expression_uncapped(minimum)
    }

    fn parse_expression_uncapped(&mut self, minimum: u8) -> Result<Expr, DiagnosticError> {
        let parsed = self.parse_unary()?;
        let mut left = self.parse_cast_suffix(parsed)?;
        loop {
            // Borrow the token: cloning it allocated a String on every loop
            // iteration, including the final one that finds no operator.
            let next = self.peek();
            if next.kind != "symbol" {
                return Ok(left);
            }
            let Some((power, op)) = precedence_op(&next.text) else {
                return Ok(left);
            };
            if power < minimum {
                return Ok(left);
            }
            self.advance();
            let right = self.parse_expression(power + 1)?;
            left = Expr::Binary {span: Span::join(left.span(), right.span()),
                op: op,
                children: Box::new(crate::syntax::ExprPair { left: left, right: right })};
        }
    }

    /// Zero or more `as f64` / `as i64` suffixes on a unary expression; the
    /// only int/float bridge. `as` binds tighter than every binary operator,
    /// so `a * b as f64` reads `a * (b as f64)`.
    fn parse_cast_suffix(&mut self, mut left: Expr) -> Result<Expr, DiagnosticError> {
        while self.peek().is_keyword("as") {
            let as_token = self.advance();
            let (_, type_name) = self.parse_type(false, false)?;
            if type_name == "str" {
                return Err(fail(
                    "E3055",
                    "a cast cannot produce a str",
                    "Assign the value to a str binding, or build one with the str constructors (ADR-755).",
                    as_token.span,
                    &self.path,
                ));
            }
            let to_float = type_name == "f64";
            left = Expr::Cast {
                span: Span::join(left.span(), as_token.span),
                inner: Box::new(left),
                to_float,
                from_float: false,
                to_width: match type_name.as_str() { "u8" => 1, "u32" => 2, "u64" => 3, _ => 0 },
            };
        }
        Ok(left)
    }

    /// `-x`, `!x`, `~x`, otherwise a primary expression.
    fn parse_unary(&mut self) -> Result<Expr, DiagnosticError> {
        self.enter()?;
        let result = self.parse_unary_uncapped();
        self.depth -= 1;
        result
    }

    fn parse_unary_uncapped(&mut self) -> Result<Expr, DiagnosticError> {
        let unary_op = {
            let next = self.peek();
            if next.kind == "symbol" {
                match next.text.as_ref() {
                    "-" => Some(Op::lit("-")),
                    "!" => Some(Op::lit("!")),
                    "~" => Some(Op::lit("~")),
                    _ => None,
                }
            } else {
                None
            }
        };
        if let Some(op) = unary_op {
            let token = self.advance();
            let operand = self.parse_unary()?;
            let unwrapped = operand.unwrap_parens();
            if op.as_str() == "-" {
                if let Expr::IntLiteral { value, .. } = unwrapped {
                    if *value == -INT64_MIN {
                        return Ok(Expr::IntLiteral {
                            span: Span::join(token.span, operand.span()),
                            value: INT64_MIN,
                        });
                    }
                }
            }
            return Ok(Expr::Unary {
                span: Span::join(token.span, operand.span()),
                op,
                operand: Box::new(operand),
            });
        }
        self.parse_primary()
    }

    /// A primary expression followed by any postfix `?` propagation suffixes
    /// (ADR-730); `?` binds tighter than any operator.
    fn parse_primary(&mut self) -> Result<Expr, DiagnosticError> {
        let mut expression = self.parse_primary_atom()?;
        while self.peek().is_symbol("?") {
            let mark = self.advance();
            let span = Span::join(expression.span(), mark.span);
            expression = Expr::Try { span, inner: Box::new(expression) };
        }
        Ok(expression)
    }

    /// An integer, a string, a name, a call, a parenthesised expression, or `true`/`false`.
    fn parse_primary_atom(&mut self) -> Result<Expr, DiagnosticError> {
        // Take the token out of the cursor: its text can then move straight
        // into the AST node instead of being cloned for every name and string.
        let token = self.advance();
        match token.kind {
            "int" => Ok(Expr::IntLiteral { span: token.span, value: token.value as i128 }),
            "float" => Ok(Expr::FLit { span: token.span, value: f64::from_bits(token.value) }),
            "str" => Ok(Expr::StrLiteral {
                span: token.span,
                text: token.text.into_owned(),
                label: String::new(),
                bytes: false,
            }),
            "bytes" => Ok(Expr::StrLiteral {
                span: token.span,
                text: token.text.into_owned(),
                label: String::new(),
                bytes: true,
            }),
            "keyword" if token.text == "true" || token.text == "false" => {
                let value = if token.text == "true" { 1 } else { 0 };
                Ok(Expr::IntLiteral { span: token.span, value })
            }
            "ident" => {
                // The token text already borrows the leaked source; moving the
                // Cow into the node avoids the allocation an into_owned copy made.
                let name = token.text;
                let span = token.span;
                // Peek once: most identifier expressions are followed by a
                // delimiter or operator, skipping ::, (, [, and . in one check.
                let next_sym = {
                    let next = self.peek();
                    if next.kind == "symbol" && next.text.len() == 1 {
                        next.text.as_bytes()[0]
                    } else {
                        0
                    }
                };
                if next_sym != b':' && next_sym != b'(' && next_sym != b'[' && next_sym != b'.' {
                    return Ok(Expr::Name { span, name, slot: -1 });
                }
                // `mod::member`, and nested `a::b::member` paths (ADR-605,
                // ADR-739): absorb every `:: ident` segment.
                let mut name = name;
                if next_sym == b':' {
                    while self.peek().is_symbol(":")
                        && self.nth(1).is_some_and(|t| t.is_symbol(":"))
                        && self.nth(2).is_some_and(|t| t.kind == "ident")
                    {
                        self.advance();
                        self.advance();
                        let member = self.advance();
                        name = std::borrow::Cow::Owned(format!("{}::{}", name, member.text));
                    }
                }
                // A module alias prefix (`use geo as g; g::member`) rewrites to
                // its canonical path syntactically (ADR-740).
                if name.contains("::") {
                    name = std::borrow::Cow::Owned(self.rewrite_use_prefix(&name));
                }
                let mut primary = if self.peek().is_symbol("(") {
                    self.parse_call(span, name)?
                } else if self.peek().is_symbol("[") {
                    let base = Expr::Name { span, name, slot: -1 };
                    self.parse_index(base)?
                } else {
                    Expr::Name { span, name, slot: -1 }
                };
                // `p.x` binds tighter than any operator; chain it so `a[i].x` works.
                while self.peek().is_symbol(".") {
                    self.advance();
                    let field = self.expect_ident("a field name")?;
                    let span = Span::join(primary.span(), field.span);
                    primary = Expr::Field {
                        span,
                        operand: Box::new(primary),
                        name: field.text,
                        slot: -1,
                        width: 0,
                        float: false,
                        slice: false,
                    };
                }
                Ok(primary)
            }
            _ if token.is_symbol("(") => {
                let span = token.span;
                let inner = self.parse_expression(1)?;
                let close = self.expect_symbol(")")?;
                Ok(Expr::Parens {
                    span: Span::join(span, close.span),
                    inner: Box::new(inner),
                })
            }
            _ => Err(self.expected("an expression")),
        }
    }

    /// An `operand[index]` load; the opening bracket is the current token.
    fn parse_index(&mut self, operand: Expr) -> Result<Expr, DiagnosticError> {
        let operand_span = operand.span();
        self.expect_symbol("[")?;
        if self.peek().is_symbol("..") {
            self.advance();
            let close = self.expect_symbol("]")?;
            let span = Span::join(operand_span, close.span);
            return Ok(Expr::Index {
                span,
                operand: Box::new(operand),
                index: Box::new(Expr::IntLiteral { span, value: 0 }),
                slot: -1,
                size: 0,
                float: false,
                width: 0,
                slice: false,
                slice_all: true,
            });
        }
        let index = self.parse_expression(1)?;
        let close = self.expect_symbol("]")?;
        Ok(Expr::Index {
            span: Span::join(operand_span, close.span),
            operand: Box::new(operand),
            index: Box::new(index),
            slot: -1,
            size: 0,
            float: false,
            width: 0,
            slice: false,
            slice_all: false,
        })
    }

    /// `name(arg, ...)`; the opening parenthesis is already the current token.
    fn parse_call(&mut self, name_span: Span, name: Cow<'static, str>) -> Result<Expr, DiagnosticError> {
        self.expect_symbol("(")?;
        let mut arguments = Vec::new();
        if !self.peek().is_symbol(")") {
            arguments.push(self.parse_expression(1)?);
            while self.peek().is_symbol(",") {
                self.advance();
                arguments.push(self.parse_expression(1)?);
            }
        }
        let close = self.expect_symbol(")")?;
        Ok(Expr::Call {
            span: Span::join(name_span, close.span),
            name,
            arguments,
        })
    }

    /// The current token without consuming it.
    fn peek(&self) -> &Token {
        &*self.tokens[self.index]
    }

    /// Consume and return the current token; `eof` stays put.
    fn advance(&mut self) -> Token {
        let slot = self.index;
        if self.tokens[slot].kind == "eof" {
            let span = self.tokens[slot].span;
            return Token { kind: "eof", text: std::borrow::Cow::Borrowed(""), span, value: 0 };
        }
        let token = unsafe { ManuallyDrop::take(&mut self.tokens[slot]) };
        self.last_span = token.span;
        if self.streaming {
            self.refill();
            self.absolute += 1;
            self.index = (self.index + 1) & 7;
        } else {
            self.index += 1;
        }
        token
    }

    /// Whether the cursor reached the `eof` token.
    fn at_end(&self) -> bool {
        self.peek().kind == "eof"
    }

    /// Consume the given punctuation, or report where it should have been.
    fn expect_symbol(&mut self, text: &str) -> Result<Token, DiagnosticError> {
        if !self.peek().is_symbol(text) {
            return Err(self.expected_quoted(text));
        }
        Ok(self.advance())
    }

    /// Consume the given keyword, or report where it should have been.
    fn expect_keyword(&mut self, text: &str) -> Result<Token, DiagnosticError> {
        if !self.peek().is_keyword(text) {
            return Err(self.expected_quoted(text));
        }
        Ok(self.advance())
    }

    /// Consume an identifier, or report where it should have been.
    fn expect_ident(&mut self, what: &str) -> Result<Token, DiagnosticError> {
        if self.peek().kind != "ident" {
            return Err(self.expected(what));
        }
        Ok(self.advance())
    }

    #[cold]
    #[inline(never)]
    fn expected_quoted(&self, text: &str) -> DiagnosticError {
        self.expected(&format!("'{}'", text))
    }

    /// A positioned `E2001`: what the grammar wanted and what it found instead.
    #[cold]
    #[inline(never)]
    fn expected(&self, what: &str) -> DiagnosticError {
        let token = self.peek();
        let found = if token.kind == "eof" {
            "end of file".to_string()
        } else {
            py_repr(&token.text)
        };
        fail(
            "E2001",
            &format!("expected {}, found {}", what, found),
            &format!("Insert {} here, or remove the token before it.", what),
            token.span,
            &self.path,
        )
    }
}

/// The literal a large `[v; N]` fill repeats, after peeling parentheses
/// and folding a leading minus into the literal.
fn fill_literal(expression: &Expr) -> Option<Expr> {
    match expression.unwrap_parens() {
        Expr::IntLiteral { span, value } => Some(Expr::IntLiteral { span: *span, value: *value }),
        Expr::FLit { span, value } => Some(Expr::FLit { span: *span, value: *value }),
        Expr::Unary { span, op, operand } if op.as_str() == "-" => match operand.unwrap_parens() {
            Expr::IntLiteral { value, .. } => Some(Expr::IntLiteral { span: *span, value: -*value }),
            Expr::FLit { value, .. } => Some(Expr::FLit { span: *span, value: -*value }),
            _ => None,
        },
        _ => None,
    }
}

/// A deep copy of one expression; fill expansion needs one node per element.
fn clone_expression<F>(expression: &Expr, depth: usize, expected: F) -> Result<Expr, DiagnosticError>
where
    F: Fn(&str) -> DiagnosticError + Copy,
{
    if depth > 64 {
        return Err(expected("a fill expression shallower than 64 nested operators"));
    }
    match expression {
            Expr::IntLiteral { .. } | Expr::Name { .. } | Expr::StrLiteral { .. } => {
            Ok(expression.clone())
        }
        Expr::Parens { span, inner } => Ok(Expr::Parens {
            span: *span,
            inner: Box::new(clone_expression(inner, depth + 1, expected)?),
        }),
        Expr::Unary { span, op, operand } => Ok(Expr::Unary {
            span: *span,
            op: op.clone(),
            operand: Box::new(clone_expression(operand, depth + 1, expected)?),
        }),
        Expr::Binary {span, op, children} => { let crate::syntax::ExprPair { left: left, right: right } = &**children; Ok(Expr::Binary {span: *span,
            op: op.clone(),
            children: Box::new(crate::syntax::ExprPair { left: clone_expression(left, depth + 1, expected)?, right: clone_expression(right, depth + 1, expected)? })}) },
        Expr::Call { span, name, arguments } => Ok(Expr::Call {
            span: *span,
            name: name.clone(),
            arguments: arguments
                .iter()
                .map(|argument| clone_expression(argument, depth + 1, expected))
                .collect::<Result<Vec<_>, _>>()?,
        }),
        Expr::FLit { span, value } => Ok(Expr::FLit { span: *span, value: *value }),
        _ => Err(expected("a fill expression the parser can copy")),
    }
}

/// Tokenize and parse one source text.
pub fn parse(source: &str, path: &str) -> Result<Program, DiagnosticError> {
    parse_owned(source.to_string(), path)
}

/// Parse an owned source without copying its contents. Like `parse`, this
/// retains the source for the rest of the process so AST tokens can borrow it.
pub fn parse_owned(source: String, path: &str) -> Result<Program, DiagnosticError> {
    // Leak the normalized source so every identifier token can
    // borrow its spelling with no per-token allocation. The process is one-shot
    // (or, in the differential harness, the leak is bounded by the input size).
    let source: &'static str = Box::leak(source.into_boxed_str());
    let mut parser = Parser::from_source_deferred(source, path);
    let outcome = parser.parse_program();
    if parser.lex_error.is_none() {
        if let Ok(program) = outcome {
            if parser.pending_types.iter()
                .all(|name| parser.declared_structs.contains_key(name.as_ref()))
            {
                return Ok(program);
            }
        }
    }
    parse_exact(source, path)
}

/// The pre-scan parser, used as the exact fallback for diagnostics.
fn parse_exact(source: &'static str, path: &str) -> Result<Program, DiagnosticError> {
    let mut parser = Parser::from_source(source, path);
    let result = parser.parse_program();
    if let Some(error) = parser.lex_error {
        return Err(error);
    }
    result
}
