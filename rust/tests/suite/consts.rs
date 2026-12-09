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

/// A table program used by the value and determinism tests.
const TABLE_SOURCE: &str = "\
const TABLE: [4]i64 = [3, 1, 4, 1];
const BYTES: [3]u8 = [65, 66, 67];
const WORDS: [2]u32 = [70000, 2];

fn sum(values: [4]i64) -> i64 {
    var total: i64 = 0;
    var i: i64 = 0;
    while i < 4 {
        total = total + values[i];
        i = i + 1;
    }
    return total;
}

fn main() -> i64 {
    print(sum(TABLE));
    print(TABLE[2]);
    let window: []u8 = BYTES[..];
    print(slice_len(window));
    print(window[1]);
    print(WORDS[0] as i64);
    return 0;
}
";

#[test]
fn constant_tables_live_in_rodata() {
    assert_eq!(run_source("tables", TABLE_SOURCE), "9\n4\n3\n66\n70000\n");
}

#[test]
fn table_layout_is_deterministic() {
    let folder = scratch("deterministic");
    let path = folder.join("program.crn");
    std::fs::write(&path, TABLE_SOURCE).unwrap();
    let compile = |output: std::path::PathBuf| {
        let built = std::process::Command::new(binary())
            .arg("build").arg(&path).arg("-o").arg(&output)
            .output().expect("build the Rust binary before running this test");
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        std::fs::read(&output).unwrap()
    };
    let first = compile(folder.join("first.exe"));
    let second = compile(folder.join("second.exe"));
    assert!(!first.is_empty(), "the linked image is empty");
    assert_eq!(first, second, "two builds of one table program differ");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn table_store_is_refused() {
    let error = diagnostic_of("const T: [2]i64 = [1, 2];\nfn main() -> i64 { T[0] = 5; return 0; }");
    assert_eq!(error.code, "E3040");
}

#[test]
fn table_as_a_scalar_is_refused() {
    let error = diagnostic_of("const T: [2]i64 = [1, 2];\nfn main() -> i64 { print(T); return 0; }");
    assert_eq!(error.code, "E3040");
}

#[test]
fn table_argument_size_must_match() {
    let error = diagnostic_of(concat!(
        "const T: [2]i64 = [1, 2];\n",
        "fn sum(a: [3]i64) -> i64 { return a[0]; }\n",
        "fn main() -> i64 { print(sum(T)); return 0; }",
    ));
    assert_eq!(error.code, "E3018");
}

#[test]
fn non_constant_table_element_is_refused() {
    let error = diagnostic_of(concat!(
        "fn f() -> i64 { return 1; }\n",
        "const T: [2]i64 = [f(), 2];\n",
        "fn main() -> i64 { return 0; }",
    ));
    assert_eq!(error.code, "E3039");
}
