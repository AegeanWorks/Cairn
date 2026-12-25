//! P7: the test runner (ADR-390, ADR-415).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-test-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_tests(name: &str, source: &str) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    let path = folder.join("tests.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("test").arg(&path)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn test_command_runs_every_test_function() {
    let (code, stdout, stderr) = run_tests(
        "pass",
        "fn test_alpha() -> i64 {\n    if 1 + 1 != 2 { return 1; }\n    return 0;\n}\n\
         fn test_beta() -> i64 {\n    if 2 * 3 != 6 { return 1; }\n    return 0;\n}\n",
    );
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(stdout, "ok test_alpha\nok test_beta\nfailed 0 of 2\n");
}

#[test]
fn test_command_reports_a_failing_test() {
    let (code, stdout, _) = run_tests(
        "fail",
        "fn test_alpha() -> i64 { return 0; }\nfn test_bad() -> i64 { return 7; }\n",
    );
    assert_eq!(code, Some(1));
    assert!(stdout.contains("ok test_alpha\n"), "stdout: {stdout}");
    assert!(stdout.contains("FAIL test_bad\n"), "stdout: {stdout}");
    assert!(stdout.ends_with("failed 1 of 2\n"), "stdout: {stdout}");
}

#[test]
fn test_command_rejects_a_test_with_parameters() {
    let (code, _, stderr) = run_tests(
        "contract",
        "fn test_wide(value: i64) -> i64 { return value; }\n",
    );
    assert_eq!(code, Some(2));
    assert!(stderr.contains("must take no parameters"), "stderr: {stderr}");
}

#[test]
fn test_command_refuses_a_file_that_defines_main() {
    let (code, _, stderr) = run_tests(
        "main",
        "fn main() -> i64 { return 0; }\nfn test_one() -> i64 { return 0; }\n",
    );
    assert_eq!(code, Some(2));
    assert!(stderr.contains("must not define main"), "stderr: {stderr}");
}

#[test]
fn test_command_reports_a_file_without_tests() {
    let (code, _, stderr) = run_tests("empty", "fn helper() -> i64 { return 1; }\n");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("no tests"), "stderr: {stderr}");
}

#[test]
fn test_command_expands_imports() {
    let folder = scratch("import");
    let path = folder.join("tests.crn");
    std::fs::write(folder.join("library.crn"), "fn answer() -> i64 { return 42; }\n").unwrap();
    std::fs::write(&path, "import \"library.crn\";\nfn test_answer() -> i64 { return answer() - 42; }\n").unwrap();
    let output = std::process::Command::new(binary()).arg("test").arg(&path).output().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "ok test_answer\nfailed 0 of 1\n");
}

#[test]
fn test_command_does_not_count_an_early_stop_as_a_result() {
    // A trap exits with 3 and exit(0) with 0; neither is a number of failures.
    for (name, body, code) in [
        ("trap", "var zero: i64 = 0; return 1 / zero;", 3),
        ("exit", "exit(0); return 1;", 0),
    ] {
        let source = format!("fn test_stops() -> i64 {{ {body} }}\nfn test_unreached() -> i64 {{ return 1; }}\n");
        let (status, stdout, stderr) = run_tests(name, &source);
        assert_eq!(status, Some(1), "{name}: {stdout}{stderr}");
        assert!(!stdout.contains("failed "), "{name}: {stdout}");
        assert!(stderr.contains(&format!("stopped with exit code {code}")), "{name}: {stderr}");
    }
}
