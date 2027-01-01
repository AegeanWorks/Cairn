//! M6c: the language server (`cairn-rs lsp`, ADR-750).

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn frame(message: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{}", message.len(), message)
}

fn session(messages: &[String]) -> (Option<i32>, Vec<String>, String) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let folder = std::env::temp_dir().join(format!(
        "cairn-lsp-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::create_dir_all(&folder);
    let mut child = Command::new(binary())
        .arg("lsp")
        .current_dir(&folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("build the Rust binary before running this test");
    {
        let stdin = child.stdin.as_mut().unwrap();
        for message in messages {
            stdin.write_all(frame(message).as_bytes()).unwrap();
        }
    }
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let mut bodies = Vec::new();
    let mut rest = stdout.as_str();
    while let Some(header_at) = rest.find("Content-Length: ") {
        let after = &rest[header_at + "Content-Length: ".len()..];
        let header_end = after.find("\r\n\r\n").expect("header terminator");
        let length: usize = after[..header_end].trim().parse().expect("content length");
        let body_start = header_at + "Content-Length: ".len() + header_end + 4;
        let body = &rest[body_start..body_start + length];
        bodies.push(body.to_string());
        rest = &rest[body_start + length..];
    }
    (output.status.code(), bodies, stderr)
}

const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#;
const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#;
const SHUTDOWN: &str = r#"{"jsonrpc":"2.0","id":9,"method":"shutdown"}"#;
const EXIT: &str = r#"{"jsonrpc":"2.0","method":"exit"}"#;

fn message(text: &str) -> String {
    cairn_rs::diagnostics::json_string(text)
}

#[test]
fn initialize_advertises_diagnostics_and_formatting() {
    let (code, bodies, stderr) = session(&[
        INIT.to_string(),
        INITIALIZED.to_string(),
        SHUTDOWN.to_string(),
        EXIT.to_string(),
    ]);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    assert!(bodies[0].contains("\"id\":1"), "{}", bodies[0]);
    assert!(bodies[0].contains("\"textDocumentSync\":1"), "{}", bodies[0]);
    assert!(bodies[0].contains("\"documentFormattingProvider\":true"), "{}", bodies[0]);
    assert!(bodies[0].contains("\"name\":\"cairn-rs\""), "{}", bodies[0]);
    assert_eq!(bodies[1], "{\"jsonrpc\":\"2.0\",\"id\":9,\"result\":null}");
}

#[test]
fn exit_without_shutdown_answers_one() {
    let (code, _bodies, stderr) = session(&[INIT.to_string(), EXIT.to_string()]);
    assert_eq!(code, Some(1), "stderr: {stderr}");
}

#[test]
fn did_open_publishes_a_diagnostic_with_range_fix_and_code() {
    let bad = "fn main() -> i64 {\n    print(atomic_load(5, 0));\n    return 0;\n}\n";
    let open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"file:///work/bad.crn","languageId":"cairn","version":1,"text":{}}}}}}}"#,
        message(bad)
    );
    let (code, bodies, stderr) = session(&[
        INIT.to_string(),
        open,
        SHUTDOWN.to_string(),
        EXIT.to_string(),
    ]);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(bodies.len(), 3, "{bodies:?}");
    let publish = &bodies[1];
    assert!(publish.contains("\"method\":\"textDocument/publishDiagnostics\""), "{publish}");
    assert!(publish.contains("\"uri\":\"file:///work/bad.crn\""), "{publish}");
    assert!(publish.contains("\"code\":\"E3020\""), "{publish}");
    assert!(publish.contains("\"severity\":1"), "{publish}");
    assert!(publish.contains("\"source\":\"cairn\""), "{publish}");
    assert!(publish.contains("\"start\":{\"line\":1,\"character\":"), "{publish}");
    assert!(publish.contains("fix: Pass a []u8 binding"), "{publish}");
}

#[test]
fn did_change_republishes_clean_diagnostics() {
    let bad = "fn main() -> i64 {\n    print(atomic_load(5, 0));\n    return 0;\n}\n";
    let good = "fn main() -> i64 {\n    return 0;\n}\n";
    let messages = vec![
        INIT.to_string(),
        format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"file:///work/change.crn","languageId":"cairn","version":1,"text":{}}}}}}}"#,
            message(bad)
        ),
        format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"file:///work/change.crn","version":2}},"contentChanges":[{{"text":{}}}]}}}}"#,
            message(good)
        ),
        SHUTDOWN.to_string(),
        EXIT.to_string(),
    ];
    let (code, bodies, stderr) = session(&messages);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(bodies.len(), 4, "{bodies:?}");
    assert!(bodies[1].contains("\"code\":\"E3020\""), "{}", bodies[1]);
    assert!(bodies[2].contains("\"method\":\"textDocument/publishDiagnostics\""), "{}", bodies[2]);
    assert!(bodies[2].contains("\"diagnostics\":[]"), "{}", bodies[2]);
}

#[test]
fn did_close_clears_diagnostics() {
    let bad = "fn main() -> i64 {\n    print(atomic_load(5, 0));\n    return 0;\n}\n";
    let messages = vec![
        INIT.to_string(),
        format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"file:///work/close.crn","languageId":"cairn","version":1,"text":{}}}}}}}"#,
            message(bad)
        ),
        r#"{"jsonrpc":"2.0","method":"textDocument/didClose","params":{"textDocument":{"uri":"file:///work/close.crn"}}}"#.to_string(),
        SHUTDOWN.to_string(),
        EXIT.to_string(),
    ];
    let (code, bodies, stderr) = session(&messages);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(bodies.len(), 4, "{bodies:?}");
    assert!(bodies[2].contains("\"diagnostics\":[]"), "{}", bodies[2]);
}

#[test]
fn formatting_returns_a_full_document_edit() {
    let raw = "fn main()->i64{return 0;}\n";
    let expected = cairn_rs::format::format_source(raw, "/work/fmt.crn").expect("raw source formats");
    assert_ne!(expected, raw);
    let messages = vec![
        INIT.to_string(),
        format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"file:///work/fmt.crn","languageId":"cairn","version":1,"text":{}}}}}}}"#,
            message(raw)
        ),
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/formatting","params":{"textDocument":{"uri":"file:///work/fmt.crn"},"options":{"tabSize":4,"insertSpaces":true}}}"#.to_string(),
        SHUTDOWN.to_string(),
        EXIT.to_string(),
    ];
    let (code, bodies, stderr) = session(&messages);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(bodies.len(), 4, "{bodies:?}");
    let edit = &bodies[2];
    assert!(edit.contains("\"id\":2"), "{edit}");
    assert!(edit.contains("\"newText\":"), "{edit}");
    assert!(edit.contains(&cairn_rs::diagnostics::json_string(&expected)), "{edit}");
    assert!(edit.contains("\"start\":{\"line\":0,\"character\":0}"), "{edit}");
    // A second formatting request on a canonical document answers an empty edit list.
    let canonical = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"file:///work/fmt.crn","version":2}},"contentChanges":[{{"text":{}}}]}}}}"#,
        message(&expected)
    );
    let messages = vec![
        INIT.to_string(),
        format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"file:///work/fmt.crn","languageId":"cairn","version":1,"text":{}}}}}}}"#,
            message(&expected)
        ),
        canonical,
        r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/formatting","params":{"textDocument":{"uri":"file:///work/fmt.crn"},"options":{"tabSize":4,"insertSpaces":true}}}"#.to_string(),
        SHUTDOWN.to_string(),
        EXIT.to_string(),
    ];
    let (code, bodies, stderr) = session(&messages);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    let response = bodies.iter().find(|body| body.contains("\"id\":3")).expect("formatting response");
    assert!(response.contains("\"result\":[]"), "{response}");
}

#[test]
fn unknown_requests_get_method_not_found_and_notifications_are_ignored() {
    let messages = vec![
        INIT.to_string(),
        r#"{"jsonrpc":"2.0","method":"workspace/didChangeConfiguration","params":{"settings":{}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":5,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///work/x.crn"},"position":{"line":0,"character":0}}}"#.to_string(),
        SHUTDOWN.to_string(),
        EXIT.to_string(),
    ];
    let (code, bodies, stderr) = session(&messages);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(bodies.len(), 3, "no response for the unknown notification: {bodies:?}");
    assert!(bodies[1].contains("\"id\":5"), "{}", bodies[1]);
    assert!(bodies[1].contains("\"code\":-32601"), "{}", bodies[1]);
    assert!(bodies[1].contains("method not found"), "{}", bodies[1]);
}

#[test]
fn a_file_uri_decodes_to_a_platform_path() {
    assert_eq!(cairn_rs::lsp::uri_to_path("file:///work/bad.crn"), "/work/bad.crn");
    assert_eq!(cairn_rs::lsp::uri_to_path("file:///work/my%20file.crn"), "/work/my file.crn");
    #[cfg(windows)]
    assert_eq!(cairn_rs::lsp::uri_to_path("file:///C:/work/bad.crn"), "C:/work/bad.crn");
}
