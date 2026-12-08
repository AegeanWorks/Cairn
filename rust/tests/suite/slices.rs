//! Safe slices: `[]u8`, `b"..."`, `len`, and the bounds trap.

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-slices-{}-{}", std::process::id(), name));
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

#[test]
fn slice_len_and_static_read_work() {
    assert_eq!(
        run_source("read", "fn main() -> i64 {\n\
            let s: []u8 = b\"abcd\";\n\
            print(slice_len(s));\n\
            print(s[2]);\n\
            return 0;\n\
        }"),
        "4\n99\n"
    );
}

#[test]
fn slice_dynamic_read_works() {
    assert_eq!(
        run_source("dynamic", "fn main() -> i64 {\n\
            let s: []u8 = b\"abcd\";\n\
            var i: i64 = 1;\n\
            print(s[i]);\n\
            return 0;\n\
        }"),
        "98\n"
    );
}

#[test]
fn byte_literal_is_a_slice() {
    assert_eq!(
        run_source("bytes", "fn main() -> i64 {\n\
            let s: []u8 = b\"abc\";\n\
            print(slice_len(s));\n\
            print(s[1]);\n\
            return 0;\n\
        }"),
        "3\n98\n"
    );
}

#[test]
fn slice_out_of_bounds_traps_with_exit_3() {
    let (code, _, stderr) = run_output(
        "oob",
        r#"fn main() -> i64 { let s: []u8 = b"ab"; print(s[2]); return 0; }"#,
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn array_to_slice_works() {
    assert_eq!(
        run_source("array-slice", "fn main() -> i64 {\n\
            var a: [3]u8 = [5, 6, 7];\n\
            let s: []u8 = a[..];\n\
            print(slice_len(s));\n\
            print(s[1]);\n\
            return 0;\n\
        }"),
        "3\n6\n"
    );
}
