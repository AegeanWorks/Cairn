//! P4: the Cairn-written core library in `lib/core.crn` (ADR-402).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-core-{}-{}", std::process::id(), name));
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


/// Prepend the shipped core fragment, exactly as the build convention says.
fn run_with_core(name: &str, program: &str) -> String {
    let core = std::fs::read_to_string(root().join("lib").join("core.crn"))
        .expect("lib/core.crn is shipped with the project");
    run_source(name, &format!("{core}\n{program}"))
}

#[test]
fn core_builds_strings_and_numbers() {
    assert_eq!(
        run_with_core(
            "strings",
            "fn main() -> i64 {\n\
                var b: Buf = buf_new(16);\n\
                b = buf_put_str(b, b\"id=\");\n\
                b = buf_put_i64(b, 42);\n\
                let v: []u8 = buf_view(b);\n\
                print(slice_len(v));\n\
                print(v[0]);\n\
                print(v[3]);\n\
                print(v[4]);\n\
                return 0;\n\
            }",
        ),
        "5\n105\n52\n50\n"
    );
}

#[test]
fn core_symbol_table_interns_and_looks_up() {
    assert_eq!(
        run_with_core(
            "symbols",
            "fn main() -> i64 {\n\
                var m: Map = map_new(4);\n\
                m = sym_intern(m, 1, b\"alpha\");\n\
                m = sym_intern(m, 2, b\"beta\");\n\
                print(sym_lookup(m, b\"alpha\"));\n\
                print(sym_lookup(m, b\"beta\"));\n\
                print(sym_lookup(m, b\"gamma\"));\n\
                return 0;\n\
            }",
        ),
        "1\n2\n0\n"
    );
}

#[test]
fn core_formats_negative_numbers() {
    assert_eq!(
        run_with_core(
            "negative",
            "fn main() -> i64 {\n\
                var n: Buf = buf_new(8);\n\
                n = buf_put_i64(n, -7);\n\
                let w: []u8 = buf_view(n);\n\
                print(slice_len(w));\n\
                print(w[0]);\n\
                print(w[1]);\n\
                return 0;\n\
            }",
        ),
        "2\n45\n55\n"
    );
}
