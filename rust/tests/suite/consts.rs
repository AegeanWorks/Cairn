//! P2 M4: top-level integer constants folded at compile time (ADR-396).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-consts-{}-{}", std::process::id(), name));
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
fn constants_fold_and_substitute() {
    assert_eq!(
        run_source(
            "fold",
            "const BASE: i64 = 40;\n\
            const LIMIT: i64 = BASE + 2;\n\
            const MASK: u8 = 255;\n\
            const BIG: u64 = 18446744073709551615;\n\
            fn main() -> i64 {\n\
                print(LIMIT);\n\
                var total: i64 = 0;\n\
                var i: i64 = 0;\n\
                while i < LIMIT - 39 {\n\
                    total = total + i;\n\
                    i = i + 1;\n\
                }\n\
                print(total);\n\
                print(MASK as i64);\n\
                print(BIG as i64);\n\
                return 0;\n\
            }",
        ),
        "42\n3\n255\n-1\n"
    );
}

#[test]
fn duplicate_constant_is_refused() {
    let error = diagnostic_of("const A: i64 = 1;\nconst A: i64 = 2;\nfn main() -> i64 { return 0; }");
    assert_eq!(error.code, "E3039");
    assert!(error.message.contains("defined twice"), "{}", error.message);
}

#[test]
fn non_constant_expression_is_refused() {
    let error = diagnostic_of(
        "fn f() -> i64 { return 1; }\nconst A: i64 = f();\nfn main() -> i64 { return 0; }",
    );
    assert_eq!(error.code, "E3039");
    assert!(error.message.contains("not a constant expression"), "{}", error.message);
}

#[test]
fn assigning_a_constant_is_refused() {
    let error = diagnostic_of("const A: i64 = 1;\nfn main() -> i64 { A = 2; return 0; }");
    assert_eq!(error.code, "E3039");
    assert!(error.message.contains("is a constant"), "{}", error.message);
}

#[test]
fn out_of_range_constant_is_refused() {
    let error = diagnostic_of("const A: u8 = 300;\nfn main() -> i64 { return 0; }");
    assert_eq!(error.code, "E3039");
    assert!(error.message.contains("does not fit"), "{}", error.message);
}
