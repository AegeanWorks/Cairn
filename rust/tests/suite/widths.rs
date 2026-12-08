//! The 0.2 `usize` index type: bindings, parameters, returns, arrays and casts.
//!
//! `usize` is 64-bit on the only target. In 0.2.0 it is backed by a signed
//! 64-bit slot, so its supported range is 0..i64.max and a negative literal is
//! a diagnostic rather than a wrapped value.

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-widths-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_source(name: &str, source: &str) -> String {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn first_code(name: &str, source: &str) -> String {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("check").arg(&path).arg("--json")
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    let text = String::from_utf8_lossy(&output.stdout);
    let marker = "\"code\": \"";
    text.find(marker)
        .map(|at| text[at + marker.len()..].chars().take_while(|c| *c != '"').collect())
        .unwrap_or_default()
}

#[test]
fn usize_binding_prints_its_value() {
    assert_eq!(
        run_source("binding", "fn main() -> i64 { let n: usize = 42; print(n); return 0; }"),
        "42\n"
    );
}

#[test]
fn usize_parameter_and_return_work() {
    assert_eq!(
        run_source("call", "fn bump(n: usize) -> usize { return n + 1; }\n\
            fn main() -> i64 { print(bump(41)); return 0; }"),
        "42\n"
    );
}

#[test]
fn usize_array_reads_and_writes() {
    assert_eq!(
        run_source("array", "fn main() -> i64 {\n\
            var a: [3]usize = [1, 2, 3];\n\
            a[1] = a[1] + 39;\n\
            print(a[1]);\n\
            return 0;\n\
        }"),
        "41\n"
    );
}

#[test]
fn usize_round_trips_through_a_cast() {
    assert_eq!(
        run_source("cast", "fn main() -> i64 {\n\
            let n: usize = 7;\n\
            print(n as i64);\n\
            let m: usize = 9 as usize;\n\
            print(m);\n\
            return 0;\n\
        }"),
        "7\n9\n"
    );
}

#[test]
fn a_negative_literal_does_not_initialize_usize() {
    assert_eq!(
        first_code("negative", "fn main() -> i64 { let n: usize = -1; return 0; }"),
        "E3022"
    );
}

#[test]
fn a_float_does_not_initialize_usize() {
    assert_eq!(
        first_code("float", "fn main() -> i64 { let n: usize = 1.5; return 0; }"),
        "E3020"
    );
}

#[test]
fn main_must_return_i64() {
    assert_eq!(
        first_code("main", "fn main() -> usize { return 0; }"),
        "E3011"
    );
}