//! P5: `extern fn` imports of Win32 functions with scalar arguments (ADR-403).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-externs-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_output(name: &str, source: &str) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn run_source(name: &str, source: &str) -> String {
    let (code, stdout, stderr) = run_output(name, source);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    stdout
}


/// Analyze one inline program and return its first diagnostic.
fn diagnostic_of(source: &str) -> cairn_rs::diagnostics::Diagnostic {
    match cairn_rs::parser::parse(source, "<test>")
        .and_then(|mut program| cairn_rs::sema::analyze(&mut program, "<test>").map(|_| program))
    {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].clone(),
    }
}

#[test]
fn extern_calls_marshal_scalar_arguments() {
    // GetLastError is deterministic once SetLastError has run, so this pins the
    // argument register and the shadow space at once.
    assert_eq!(
        run_source(
            "last-error",
            "extern fn SetLastError(code: i64);\n\
            extern fn GetLastError() -> i64;\n\
            fn main() -> i64 {\n\
                SetLastError(1234);\n\
                print(GetLastError());\n\
                SetLastError(7);\n\
                print(GetLastError());\n\
                return 0;\n\
            }",
        ),
        "1234\n7\n"
    );
}

#[test]
fn extern_without_arguments_returns_a_value() {
    assert_eq!(
        run_source(
            "pid",
            "extern fn GetCurrentProcessId() -> i64;\n\
            fn main() -> i64 {\n\
                let id: i64 = GetCurrentProcessId();\n\
                if id > 0 {\n\
                    print(1);\n\
                }\n\
                return 0;\n\
            }",
        ),
        "1\n"
    );
}

#[test]
fn extern_arity_is_checked() {
    let error = diagnostic_of(concat!(
        "extern fn GetLastError() -> i64;\n",
        "fn main() -> i64 { return GetLastError(1); }",
    ));
    assert_eq!(error.code, "E3004");
}

#[test]
fn void_extern_cannot_initialize_a_binding() {
    let error = diagnostic_of(concat!(
        "extern fn SetLastError(code: i64);\n",
        "fn main() -> i64 { let x: i64 = SetLastError(1); return x; }",
    ));
    assert_eq!(error.code, "E3042");
}

#[test]
fn extern_with_too_many_parameters_is_refused() {
    let error = diagnostic_of(concat!(
        "extern fn Wide(a: i64, b: i64, c: i64, d: i64, e: i64) -> i64;\n",
        "fn main() -> i64 { return 0; }",
    ));
    assert_eq!(error.code, "E3042");
}
