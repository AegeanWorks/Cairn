//! The language server (`cairn-rs lsp`, ADR-750).
//!
//! A minimal LSP server over stdin/stdout JSON-RPC 2.0 with `Content-Length`
//! framing. It answers `initialize` (full document sync, formatting), tracks
//! open documents through `textDocument/didOpen`, `didChange` (full-text
//! changes) and `didClose`, publishes diagnostics from the same pipeline as
//! `check` (`E####` codes with the fix appended to the message) and serves
//! `textDocument/formatting` with a full-document edit. `shutdown`/`exit` end
//! the loop: exit code 0 after a shutdown, 1 for an exit without one.

use crate::diagnostics::{json_string, Diagnostic};
use std::io::{BufRead, Write};

/// JSON-RPC protocol version and LSP error code for unknown methods.
const METHOD_NOT_FOUND: i64 = -32601;

/// A small JSON value: enough for JSON-RPC requests and responses.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries.iter().find(|(name, _)| name == key).map(|(_, value)| value),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(text) => Some(text),
            _ => None,
        }
    }

    fn render(&self) -> String {
        match self {
            Json::Null => "null".to_string(),
            Json::Bool(true) => "true".to_string(),
            Json::Bool(false) => "false".to_string(),
            Json::Number(raw) => raw.clone(),
            Json::String(text) => json_string(text),
            Json::Array(items) => {
                let parts: Vec<String> = items.iter().map(Json::render).collect();
                format!("[{}]", parts.join(","))
            }
            Json::Object(entries) => {
                let parts: Vec<String> = entries
                    .iter()
                    .map(|(key, value)| format!("{}:{}", json_string(key), value.render()))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self { bytes: text.as_bytes(), pos: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Option<Json> {
        self.skip_whitespace();
        match self.peek()? {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(Json::String),
            b't' => self.literal("true", Json::Bool(true)),
            b'f' => self.literal("false", Json::Bool(false)),
            b'n' => self.literal("null", Json::Null),
            _ => self.parse_number(),
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Option<Json> {
        if self.bytes[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            Some(value)
        } else {
            None
        }
    }

    fn parse_number(&mut self) -> Option<Json> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while matches!(self.peek(), Some(b'0'..=b'9') | Some(b'.') | Some(b'e') | Some(b'E') | Some(b'+') | Some(b'-')) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        let raw = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        Some(Json::Number(raw.to_string()))
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let slice = self.bytes.get(self.pos..self.pos + 4)?;
        let text = std::str::from_utf8(slice).ok()?;
        let value = u16::from_str_radix(text, 16).ok()?;
        self.pos += 4;
        Some(value)
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.peek() != Some(b'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        let mut start = self.pos;
        loop {
            let byte = *self.bytes.get(self.pos)?;
            match byte {
                b'"' => {
                    out.push_str(std::str::from_utf8(&self.bytes[start..self.pos]).ok()?);
                    self.pos += 1;
                    return Some(out);
                }
                b'\\' => {
                    out.push_str(std::str::from_utf8(&self.bytes[start..self.pos]).ok()?);
                    self.pos += 1;
                    let escape = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..0xDC00).contains(&code) {
                                if self.bytes.get(self.pos) != Some(&b'\\') || self.bytes.get(self.pos + 1) != Some(&b'u') {
                                    return None;
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..0xE000).contains(&low) {
                                    return None;
                                }
                                let combined = 0x10000 + (((code as u32) - 0xD800) << 10) + ((low as u32) - 0xDC00);
                                out.push(char::from_u32(combined)?);
                            } else {
                                out.push(char::from_u32(code as u32)?);
                            }
                        }
                        _ => return None,
                    }
                    start = self.pos;
                }
                _ => self.pos += 1,
            }
        }
    }

    fn parse_array(&mut self) -> Option<Json> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_whitespace();
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(Json::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_object(&mut self) -> Option<Json> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(Json::Object(entries));
        }
        loop {
            self.skip_whitespace();
            let key = self.parse_string()?;
            self.skip_whitespace();
            if self.peek() != Some(b':') {
                return None;
            }
            self.pos += 1;
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_whitespace();
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Some(Json::Object(entries));
                }
                _ => return None,
            }
        }
    }
}

/// Parse one JSON document; anything malformed answers `None`.
pub fn parse_json(text: &str) -> Option<Json> {
    let mut parser = Parser::new(text);
    let value = parser.parse_value()?;
    parser.skip_whitespace();
    (parser.pos == parser.bytes.len()).then_some(value)
}

/// Decode a `file://` URI to a path: percent escapes are decoded and, on
/// Windows, the leading slash before a drive letter is dropped.
pub fn uri_to_path(uri: &str) -> String {
    let body = uri.strip_prefix("file://").unwrap_or(uri);
    let decoded = percent_decode(body);
    #[cfg(windows)]
    {
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
            return decoded[1..].to_string();
        }
    }
    decoded
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Read one `Content-Length` framed message; `None` at end of input or on a
/// malformed header.
fn read_message<R: BufRead>(input: &mut R) -> std::io::Result<Option<String>> {
    let mut header = Vec::new();
    loop {
        let mut byte = [0u8; 1];
        if input.read(&mut byte)? == 0 {
            return Ok(None);
        }
        header.push(byte[0]);
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
        if header.len() > 16 * 1024 {
            return Ok(None);
        }
    }
    let text = String::from_utf8_lossy(&header);
    let mut length: Option<usize> = None;
    for line in text.split("\r\n") {
        if let Some((key, value)) = line.split_once(':') {
            if key.trim().eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let Some(length) = length else {
        return Ok(None);
    };
    if length > 64 * 1024 * 1024 {
        return Ok(None);
    }
    let mut body = vec![0u8; length];
    input.read_exact(&mut body)?;
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}

fn write_message<W: Write>(output: &mut W, body: &str) -> std::io::Result<()> {
    write!(output, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    output.flush()
}

fn respond<W: Write>(output: &mut W, id: &Json, result: &str) -> std::io::Result<()> {
    write_message(output, &format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{}}}", id.render(), result))
}

fn respond_error<W: Write>(output: &mut W, id: &Json, code: i64, message: &str) -> std::io::Result<()> {
    write_message(
        output,
        &format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":{},\"message\":{}}}}}",
            id.render(),
            code,
            json_string(message)
        ),
    )
}

fn publish<W: Write>(output: &mut W, uri: &str, items: &[Diagnostic]) -> std::io::Result<()> {
    let rendered: Vec<String> = items
        .iter()
        .map(|item| {
            let start_line = item.span.line.saturating_sub(1);
            let start_character = item.span.column.saturating_sub(1);
            let end_line = item.span.end_line.saturating_sub(1).max(start_line);
            let end_character = item.span.end_column.saturating_sub(1);
            let severity = if item.severity == "warning" { 2 } else { 1 };
            let message = if item.fix.is_empty() {
                item.message.clone()
            } else {
                format!("{}\nfix: {}", item.message, item.fix)
            };
            format!(
                "{{\"range\":{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}},\"severity\":{},\"code\":{},\"source\":\"cairn\",\"message\":{}}}",
                start_line, start_character, end_line, end_character, severity, json_string(&item.code), json_string(&message)
            )
        })
        .collect();
    let body = format!(
        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":{},\"diagnostics\":[{}]}}}}",
        json_string(uri),
        rendered.join(",")
    );
    write_message(output, &body)
}

/// The end-of-document position of `text` as (line, character), counting
/// characters on the final line.
fn end_position(text: &str) -> (usize, usize) {
    let parts: Vec<&str> = text.split('\n').collect();
    let last = parts.len().saturating_sub(1);
    let characters = parts.last().map_or(0, |line| line.chars().count());
    (last, characters)
}

fn document_uri(params: &Json) -> Option<&str> {
    params.get("textDocument")?.get("uri")?.as_str()
}

/// Serve LSP messages until `exit` or end of input. Answers the process exit
/// code: 0 for an exit after `shutdown`, 1 otherwise.
pub fn serve<R: BufRead, W: Write>(mut input: R, mut output: W) -> std::io::Result<i32> {
    let mut documents: Vec<(String, String)> = Vec::new();
    let mut shutdown = false;
    loop {
        let Some(body) = read_message(&mut input)? else {
            return Ok(if shutdown { 0 } else { 1 });
        };
        let Some(message) = parse_json(&body) else {
            continue;
        };
        let method = message.get("method").and_then(Json::as_str).unwrap_or("").to_string();
        let id = message.get("id").cloned();
        let params = message.get("params").cloned().unwrap_or(Json::Null);
        match method.as_str() {
            "initialize" => {
                let result = format!(
                    "{{\"capabilities\":{{\"textDocumentSync\":1,\"documentFormattingProvider\":true}},\"serverInfo\":{{\"name\":\"cairn-rs\",\"version\":{}}}}}",
                    json_string(crate::version::VERSION)
                );
                if let Some(id) = &id {
                    respond(&mut output, id, &result)?;
                }
            }
            "initialized" => {}
            "shutdown" => {
                shutdown = true;
                if let Some(id) = &id {
                    respond(&mut output, id, "null")?;
                }
            }
            "exit" => return Ok(if shutdown { 0 } else { 1 }),
            "textDocument/didOpen" => {
                let Some(text_document) = params.get("textDocument") else { continue };
                let (Some(uri), Some(text)) = (
                    text_document.get("uri").and_then(Json::as_str),
                    text_document.get("text").and_then(Json::as_str),
                ) else {
                    continue;
                };
                let path = uri_to_path(uri);
                let diagnostics: Vec<Diagnostic> = crate::cli::diagnose(text, &path)
                    .into_iter()
                    .filter(|item| item.path == path || item.path.is_empty())
                    .collect();
                documents.retain(|(known, _)| known != uri);
                documents.push((uri.to_string(), text.to_string()));
                publish(&mut output, uri, &diagnostics)?;
            }
            "textDocument/didChange" => {
                let Some(uri) = document_uri(&params) else { continue };
                let Some(changes) = params.get("contentChanges").and_then(|value| match value {
                    Json::Array(items) => Some(items),
                    _ => None,
                }) else {
                    continue;
                };
                let Some(text) = changes.last().and_then(|change| change.get("text")).and_then(Json::as_str) else {
                    continue;
                };
                let path = uri_to_path(uri);
                let diagnostics: Vec<Diagnostic> = crate::cli::diagnose(text, &path)
                    .into_iter()
                    .filter(|item| item.path == path || item.path.is_empty())
                    .collect();
                if let Some(entry) = documents.iter_mut().find(|(known, _)| known == uri) {
                    entry.1 = text.to_string();
                } else {
                    documents.push((uri.to_string(), text.to_string()));
                }
                publish(&mut output, uri, &diagnostics)?;
            }
            "textDocument/didClose" => {
                let Some(uri) = document_uri(&params) else { continue };
                documents.retain(|(known, _)| known != uri);
                publish(&mut output, uri, &[])?;
            }
            "textDocument/formatting" => {
                let Some(uri) = document_uri(&params) else {
                    if let Some(id) = &id {
                        respond(&mut output, id, "[]")?;
                    }
                    continue;
                };
                let path_string = uri_to_path(uri);
                let source = documents.iter().find(|(known, _)| known == uri).map(|(_, text)| text.clone());
                let edit = match source {
                    Some(text) => match crate::format::format_source(&text, &path_string) {
                        Ok(formatted) if formatted != text => {
                            let (line, character) = end_position(&text);
                            Some(format!(
                                "[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":{},\"character\":{}}}}},\"newText\":{}}}]",
                                line,
                                character,
                                json_string(&formatted)
                            ))
                        }
                        _ => None,
                    },
                    None => None,
                };
                if let Some(id) = &id {
                    respond(&mut output, id, edit.as_deref().unwrap_or("[]"))?;
                }
            }
            _ => {
                if let Some(id) = &id {
                    respond_error(&mut output, id, METHOD_NOT_FOUND, &format!("method not found: {method}"))?;
                }
            }
        }
    }
}
